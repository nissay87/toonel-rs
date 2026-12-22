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
  toonel-rs                                   (no arguments) start with defaults and open the control page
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
    Config::load(&arg_value(args, "-c").unwrap_or_else(|| "toonel.toml".into())).map_err(|e| {
        if arg_value(args, "-c").is_none() {
            format!("{e}\n\nTip: start toonel-rs with no arguments (or double-click it). That creates toonel.toml next to the program and opens the control page.")
        } else {
            e
        }
    })
}

/// Start the proxy and run until Ctrl+C / window close. Shared by `run` and the double-click mode.
fn serve(cfg: Config, open_ui: bool) -> ExitCode {
    sig::install();
    let h = match server::start(cfg) {
        Ok(h) => h,
        Err(e) => return fail(&e.to_string()),
    };
    if open_ui {
        if let Some(w) = h.web_addr {
            let ip = if w.ip().is_unspecified() { "127.0.0.1".to_string() } else { w.ip().to_string() };
            let url = format!("http://{ip}:{}/", w.port());
            println!("\nControl page: {url}  (opening it in your browser)");
            println!("Proxy address: {}   (set this as SOCKS5 or HTTP proxy in your app)", h.proxy_addr);
            println!("Keep this window open while you use the tunnel. Close it, or press Ctrl+C, to stop.\n");
            open_browser(&url);
        }
    }
    while !SIGNALLED.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(200));
    }
    info!("shutting down, stopping child processes...");
    h.stop();
    ExitCode::SUCCESS
}

fn open_browser(url: &str) {
    use std::process::{Command, Stdio};
    #[cfg(windows)]
    let r = Command::new("cmd").args(["/C", "start", "", url]).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    #[cfg(target_os = "macos")]
    let r = Command::new("open").arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let r = Command::new("xdg-open").arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if r.is_err() {
        println!("Could not open a browser automatically. Open {url} yourself.");
    }
}

/// No arguments (double-click): use toonel.toml next to the program, create it on first start,
/// then run and open the control page.
fn app_mode() -> ExitCode {
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_else(|| ".".into());
    let path = dir.join("toonel.toml");
    if !path.exists() {
        match std::fs::write(&path, include_str!("../config.example.toml")) {
            Ok(()) => println!("First start: created {} with free public proxy lists enabled.", path.display()),
            Err(e) => return pause_fail(&format!("cannot create {}: {e}", path.display())),
        }
    }
    println!("toonel-rs {} - using {}", env!("CARGO_PKG_VERSION"), path.display());
    let cfg = match Config::load(&path.to_string_lossy()) {
        Ok(c) => c,
        Err(e) => return pause_fail(&e),
    };
    println!("Looking for working free proxies. The first ones usually appear within a minute.");
    let code = serve(cfg, true);
    if code != ExitCode::SUCCESS {
        pause();
    }
    code
}

fn pause() {
    println!("\nPress Enter to close this window.");
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
}

fn pause_fail(msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    pause();
    ExitCode::FAILURE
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
            serve(cfg, false)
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
        None => app_mode(),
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
