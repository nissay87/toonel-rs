use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use toonel::config::Config;
use toonel::{info, pool, server, supervisor};

static SIGNALLED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
mod sig {
    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    extern "C" fn on_sig(_: i32) {
        super::SIGNALLED.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn install() {
        // SIGINT = 2, SIGTERM = 15 on every Unix we care about.
        unsafe {
            signal(2, on_sig as extern "C" fn(i32) as usize);
            signal(15, on_sig as extern "C" fn(i32) as usize);
        }
    }
}
#[cfg(windows)]
mod sig {
    type Handler = unsafe extern "system" fn(u32) -> i32;
    extern "system" {
        fn SetConsoleCtrlHandler(h: Option<Handler>, add: i32) -> i32;
    }
    unsafe extern "system" fn on_ctrl(_: u32) -> i32 {
        super::SIGNALLED.store(true, std::sync::atomic::Ordering::SeqCst);
        1
    }
    pub fn install() {
        unsafe {
            SetConsoleCtrlHandler(Some(on_ctrl), 1);
        }
    }
}
#[cfg(not(any(unix, windows)))]
mod sig {
    pub fn install() {}
}

const HELP: &str = "\
toonel-rs - multi-location tunnel client (local SOCKS5 + HTTP proxy)

USAGE:
  toonel-rs run   [-c config.toml] [-v]       start the proxy
  toonel-rs check [-c config.toml] [--wait N] probe every upstream once and print a table
  toonel-rs example                           print a commented example config

Pick an exit location per connection with the proxy username:
  curl -x socks5h://de:x@127.0.0.1:1080 https://example.com
  curl -x http://nl:x@127.0.0.1:1080   https://example.com
";

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn load(args: &[String]) -> Result<Config, String> {
    Config::load(&arg_value(args, "-c").unwrap_or_else(|| "toonel.toml".into()))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-v") || std::env::var("TOONEL_LOG").is_ok_and(|v| v == "debug") {
        toonel::util::DEBUG.store(true, Ordering::Relaxed);
    }
    match args.first().map(String::as_str) {
        Some("example") => {
            print!("{}", include_str!("../config.example.toml"));
            ExitCode::SUCCESS
        }
        Some("run") => {
            let cfg = match load(&args) {
                Ok(c) => c,
                Err(e) => return fail(&e),
            };
            sig::install();
            let h = match server::start(cfg) {
                Ok(h) => h,
                Err(e) => return fail(&e.to_string()),
            };
            while !SIGNALLED.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
            }
            info!("shutting down, stopping child processes...");
            h.stop();
            ExitCode::SUCCESS
        }
        Some("check") => {
            let cfg = match load(&args) {
                Ok(c) => c,
                Err(e) => return fail(&e),
            };
            let wait: u64 = arg_value(&args, "--wait").and_then(|v| v.parse().ok()).unwrap_or(45);
            sig::install();
            let pool = std::sync::Arc::new(pool::Pool::new(&cfg));
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            let mut threads = supervisor::start_all(&pool, &stop);
            threads.extend(toonel::freelist::spawn(pool.clone(), &cfg.sources, stop.clone()));
            let deadline = Instant::now() + Duration::from_secs(wait);
            let mut results: Vec<Option<Result<Duration, String>>> = vec![None; pool.upstreams.len()];
            while Instant::now() < deadline && !SIGNALLED.load(Ordering::SeqCst) {
                for (i, u) in pool.upstreams.iter().enumerate() {
                    if matches!(results[i], Some(Ok(_))) {
                        continue;
                    }
                    results[i] = Some(pool::probe(u, &pool.health_target, pool.timeout));
                }
                if results.iter().all(|r| matches!(r, Some(Ok(_)))) {
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
            stop.store(true, Ordering::Relaxed);
            for t in threads {
                let _ = t.join();
            }
            println!("UPSTREAM           LOC      KIND     RESULT   DETAIL");
            let mut ok = 0;
            for (u, r) in pool.upstreams.iter().zip(&results) {
                let (res, detail) = match r {
                    Some(Ok(d)) => {
                        ok += 1;
                        ("OK", format!("{:.0} ms to {}:{}", d.as_secs_f64() * 1000.0, pool.health_target.0, pool.health_target.1))
                    }
                    Some(Err(e)) => ("FAIL", e.clone()),
                    None => ("-", "not probed".into()),
                };
                println!("{:<18} {:<8} {:<8} {:<8} {}", u.cfg.name, u.cfg.location, format!("{:?}", u.cfg.kind), res, detail);
            }
            println!("\n{ok}/{} upstream(s) working", pool.upstreams.len());
            if ok > 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("--version") | Some("-V") | Some("version") => {
            println!("toonel-rs {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
    }
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::FAILURE
}
