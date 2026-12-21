//! Keeps `ssh -D` and `tor` child processes alive (restart with back-off) and
//! publishes their local SOCKS port on the upstream runtime state.
use crate::config::Kind;
use crate::pool::{Pool, UpstreamRt};
use crate::{debug, info, warn};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn build_command(up: &UpstreamRt, port: u16) -> std::io::Result<Command> {
    let c = &up.cfg;
    match c.kind {
        Kind::Ssh => {
            let mut cmd = Command::new(c.bin.as_deref().unwrap_or("ssh"));
            cmd.args(["-N", "-D", &format!("127.0.0.1:{port}")])
                .args(["-o", "ExitOnForwardFailure=yes"])
                .args(["-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"])
                .args(["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=accept-new"]);
            if let Some(p) = c.ssh_port {
                cmd.args(["-p", &p.to_string()]);
            }
            if let Some(i) = &c.identity {
                cmd.args(["-i", i]);
            }
            cmd.args(&c.args).arg(c.host.as_deref().unwrap_or_default());
            Ok(cmd)
        }
        Kind::Tor => {
            let dir = std::env::temp_dir().join(format!("toonel-rs-{}-{}", std::process::id(), c.name));
            std::fs::create_dir_all(dir.join("data"))?;
            let rc = format!(
                "SocksPort 127.0.0.1:{port}\nDataDirectory {}\nExitNodes {{{}}}\nStrictNodes 1\nAvoidDiskWrites 1\nLog notice stderr\n",
                dir.join("data").display(),
                c.location.to_ascii_lowercase()
            );
            let rcpath = dir.join("torrc");
            std::fs::write(&rcpath, rc)?;
            let mut cmd = Command::new(c.bin.as_deref().unwrap_or("tor"));
            cmd.arg("-f").arg(rcpath).args(&c.args);
            Ok(cmd)
        }
        _ => Err(std::io::Error::other("not a managed upstream")),
    }
}

fn run(up: Arc<UpstreamRt>, stop: Arc<AtomicBool>) {
    let mut backoff = Duration::from_secs(2);
    while !stop.load(Relaxed) {
        let started = Instant::now();
        let port = match free_port() {
            Ok(p) => p,
            Err(e) => {
                warn!("'{}': cannot allocate a local port: {e}", up.cfg.name);
                thread::sleep(backoff);
                continue;
            }
        };
        let spawned: std::io::Result<Child> = build_command(&up, port).and_then(|mut cmd| {
            cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()
        });
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("cannot start {:?} process: {e}", up.cfg.kind);
                warn!("'{}': {msg}", up.cfg.name);
                if let Ok(mut l) = up.last_error.lock() {
                    *l = msg;
                }
                sleep_unless_stopped(&stop, Duration::from_secs(30));
                continue;
            }
        };
        info!("'{}' [{}]: started {:?} child pid {} on 127.0.0.1:{port}", up.cfg.name, up.cfg.location, up.cfg.kind, child.id());
        up.managed_port.store(port, Relaxed);
        if let Some(err) = child.stderr.take() {
            let name = up.cfg.name.clone();
            let up2 = up.clone();
            thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    debug!("[{name}] {line}");
                    let l = line.to_ascii_lowercase();
                    if l.contains("permission denied") || l.contains("[err]") || l.contains("[warn]") || l.contains("could not resolve") || l.contains("connection refused") {
                        if let Ok(mut e) = up2.last_error.lock() {
                            *e = line;
                        }
                    }
                }
            });
        }
        loop {
            if stop.load(Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                up.managed_port.store(0, Relaxed);
                return;
            }
            match child.try_wait() {
                Ok(Some(st)) => {
                    warn!("'{}': child exited ({st})", up.cfg.name);
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(300)),
                Err(_) => break,
            }
        }
        up.managed_port.store(0, Relaxed);
        up.healthy.store(false, Relaxed);
        // Reset back-off if the child had been stable for a while.
        backoff = if started.elapsed() > Duration::from_secs(60) { Duration::from_secs(2) } else { (backoff * 2).min(Duration::from_secs(60)) };
        sleep_unless_stopped(&stop, backoff);
    }
}

fn sleep_unless_stopped(stop: &AtomicBool, d: Duration) {
    let until = Instant::now() + d;
    while Instant::now() < until && !stop.load(Relaxed) {
        thread::sleep(Duration::from_millis(200));
    }
}

pub fn start_all(pool: &Pool, stop: &Arc<AtomicBool>) -> Vec<JoinHandle<()>> {
    pool.upstreams
        .iter()
        .filter(|u| matches!(u.cfg.kind, Kind::Ssh | Kind::Tor))
        .cloned()
        .map(|u| {
            let stop = stop.clone();
            thread::spawn(move || run(u, stop))
        })
        .collect()
}
