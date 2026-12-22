use crate::config::{Config, Kind};
use crate::httpproxy::{self, Request};
use crate::pool::{self, Pool};
use crate::relay::relay;
use crate::util::norm_loc;
use crate::{debug, info, socks, supervisor, warn, webui};
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub struct Handle {
    pub proxy_addr: SocketAddr,
    pub web_addr: Option<SocketAddr>,
    pub map_addrs: Vec<SocketAddr>,
    pub pool: Arc<Pool>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    wake: Vec<SocketAddr>,
}

impl Handle {
    /// Stop listeners, kill managed child processes, join threads.
    pub fn stop(self) {
        self.stop.store(true, Relaxed);
        for a in &self.wake {
            let _ = TcpStream::connect_timeout(a, Duration::from_millis(500));
        }
        for t in self.threads {
            let _ = t.join();
        }
    }
}

fn wake_addr(a: SocketAddr) -> SocketAddr {
    if a.ip().is_unspecified() {
        SocketAddr::new(if a.is_ipv4() { IpAddr::from([127, 0, 0, 1]) } else { IpAddr::from([0, 0, 0, 0, 0, 0, 0, 1]) }, a.port())
    } else {
        a
    }
}

fn accept_loop<F>(l: TcpListener, stop: Arc<AtomicBool>, active: Arc<AtomicUsize>, max: usize, f: Arc<F>)
where
    F: Fn(TcpStream) + Send + Sync + 'static,
{
    for conn in l.incoming() {
        if stop.load(Relaxed) {
            break;
        }
        let s = match conn {
            Ok(s) => s,
            Err(_) => {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        if active.fetch_add(1, Relaxed) >= max {
            active.fetch_sub(1, Relaxed);
            continue; // over the limit: drop the connection
        }
        let (f, active) = (f.clone(), active.clone());
        let spawned = thread::Builder::new().stack_size(512 * 1024).spawn(move || {
            f(s);
            active.fetch_sub(1, Relaxed);
        });
        if spawned.is_err() {
            warn!("could not spawn connection thread");
        }
    }
}

fn bind(addr: &str, what: &str) -> io::Result<TcpListener> {
    let l = TcpListener::bind(addr).map_err(|e| io::Error::new(e.kind(), format!("cannot bind {what} on {addr}: {e}")))?;
    if let Ok(a) = l.local_addr() {
        if !a.ip().is_loopback() {
            warn!("{what} is listening on {a}, which is not loopback: anyone who can reach it can use your tunnels");
        }
    }
    Ok(l)
}

fn http_err_for(e: &pool::PoolError) -> u16 {
    match e.socks_code {
        4 | 6 => 504,
        1 | 2 => 503,
        _ => 502,
    }
}

fn handle_proxy_client(mut c: TcpStream, pool: &Pool) -> io::Result<()> {
    c.set_nodelay(true).ok();
    c.set_read_timeout(Some(Duration::from_secs(15)))?;
    c.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut first = [0u8; 1];
    if c.peek(&mut first)? == 0 {
        return Ok(());
    }
    if first[0] == 5 {
        let t = socks::server_accept(&mut c)?;
        let loc = t.hint.as_deref().and_then(norm_loc);
        match pool.connect(loc.as_deref(), &t.host, t.port) {
            Ok((up, rt)) => {
                socks::server_reply(&mut c, 0)?;
                c.set_read_timeout(None)?;
                relay(&c, &up, &rt);
                Ok(())
            }
            Err(e) => {
                let _ = socks::server_reply(&mut c, e.socks_code);
                debug!("socks {}:{} failed: {e}", t.host, t.port);
                Ok(())
            }
        }
    } else {
        match httpproxy::read_request(&mut c)? {
            Request::Connect { host, port, hint, leftover } => {
                let loc = hint.as_deref().and_then(norm_loc);
                match pool.connect(loc.as_deref(), &host, port) {
                    Ok((mut up, rt)) => {
                        c.write_all(httpproxy::OK_CONNECT)?;
                        c.set_read_timeout(None)?;
                        if !leftover.is_empty() {
                            up.write_all(&leftover)?;
                        }
                        relay(&c, &up, &rt);
                    }
                    Err(e) => {
                        let _ = c.write_all(&httpproxy::error_response(http_err_for(&e), &e.to_string()));
                    }
                }
                Ok(())
            }
            Request::Forward { host, port, hint, head } => {
                let loc = hint.as_deref().and_then(norm_loc);
                match pool.connect(loc.as_deref(), &host, port) {
                    Ok((mut up, rt)) => {
                        up.write_all(&head)?;
                        c.set_read_timeout(None)?;
                        relay(&c, &up, &rt);
                    }
                    Err(e) => {
                        let _ = c.write_all(&httpproxy::error_response(http_err_for(&e), &e.to_string()));
                    }
                }
                Ok(())
            }
            Request::Local => {
                let body = "toonel-rs proxy port. Use it as an HTTP or SOCKS5 proxy; status UI is on the web port.\n";
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                Ok(())
            }
        }
    }
}

pub fn start(cfg: Config) -> io::Result<Handle> {
    let stop = Arc::new(AtomicBool::new(false));
    let pool = Arc::new(Pool::new(&cfg));
    let active = Arc::new(AtomicUsize::new(0));
    let max = cfg.general.max_connections;

    // Bind everything first so configuration errors surface before any child process starts.
    let proxy_l = bind(&cfg.general.listen, "proxy")?;
    let proxy_addr = proxy_l.local_addr()?;
    let web_l = match &cfg.general.web {
        Some(a) => Some(bind(a, "web UI")?),
        None => None,
    };
    let web_addr = web_l.as_ref().and_then(|l| l.local_addr().ok());
    let mut map_ls = vec![];
    for m in &cfg.maps {
        map_ls.push((bind(&m.local, "port mapping")?, m.clone()));
    }
    let map_addrs: Vec<SocketAddr> = map_ls.iter().filter_map(|(l, _)| l.local_addr().ok()).collect();

    let mut threads = supervisor::start_all(&pool, &stop);
    threads.extend(pool::spawn_health(pool.clone(), stop.clone()));
    threads.extend(crate::freelist::spawn(pool.clone(), &cfg.sources, stop.clone()));
    let mut wake = vec![wake_addr(proxy_addr)];

    {
        let (p, s, a) = (pool.clone(), stop.clone(), active.clone());
        let f = Arc::new(move |c: TcpStream| {
            if let Err(e) = handle_proxy_client(c, &p) {
                debug!("client error: {e}");
            }
        });
        threads.push(thread::spawn(move || accept_loop(proxy_l, s, a, max, f)));
    }
    if let (Some(l), Some(a)) = (web_l, web_addr) {
        wake.push(wake_addr(a));
        let (p, s, ac) = (pool.clone(), stop.clone(), Arc::new(AtomicUsize::new(0)));
        let shown = display_proxy(proxy_addr);
        let f = Arc::new(move |c: TcpStream| webui::handle(c, p.clone(), &shown));
        threads.push(thread::spawn(move || accept_loop(l, s, ac, 32, f)));
    }
    for (l, m) in map_ls {
        wake.push(wake_addr(l.local_addr()?));
        let (p, s, a) = (pool.clone(), stop.clone(), active.clone());
        info!("port mapping {} -> {}:{} via {}", m.local, m.host, m.port, m.location.as_deref().unwrap_or("auto"));
        let f = Arc::new(move |c: TcpStream| {
            c.set_nodelay(true).ok();
            match p.connect(m.location.as_deref(), &m.host, m.port) {
                Ok((up, rt)) => relay(&c, &up, &rt),
                Err(e) => debug!("mapping {} failed: {e}", m.local),
            }
        });
        threads.push(thread::spawn(move || accept_loop(l, s, a, max, f)));
    }

    let n_managed = pool.upstreams.iter().filter(|u| matches!(u.cfg.kind, Kind::Ssh | Kind::Tor)).count();
    info!("proxy (SOCKS5 + HTTP) on {proxy_addr}; {} upstream(s), {} managed child process(es)", pool.upstreams.len(), n_managed);
    if let Some(w) = web_addr {
        info!("status UI on http://{w}/");
    }
    Ok(Handle { proxy_addr, web_addr, map_addrs, pool, stop, threads, wake })
}

/// Address a person should type into their app: 0.0.0.0 / [::] mean "this machine".
fn display_proxy(a: SocketAddr) -> String {
    if a.ip().is_unspecified() { format!("127.0.0.1:{}", a.port()) } else { a.to_string() }
}
