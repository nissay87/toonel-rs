//! The upstream pool: runtime state per upstream, location filtering, strategy
//! ordering, failover on connect, and health probing.
use crate::config::{split_hp, Config, Kind, Strategy, UpstreamCfg};
use crate::socks::{self, SocksError};
use crate::{debug, info, warn};
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub enum ConnError {
    /// The upstream itself is broken/unreachable: penalise it, try the next one.
    Upstream(String),
    /// The upstream works but the destination does not (carries a SOCKS reply code).
    Target(u8, String),
}

pub struct PoolError {
    pub socks_code: u8,
    pub msg: String,
}
impl fmt::Display for PoolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.msg)
    }
}

pub struct UpstreamRt {
    pub cfg: UpstreamCfg,
    pub healthy: AtomicBool,
    pub ever_ok: AtomicBool,
    pub latency_us: AtomicU64,
    pub fails: AtomicU32,
    pub active: AtomicUsize,
    pub total: AtomicU64,
    pub bytes_up: AtomicU64,
    pub bytes_down: AtomicU64,
    /// Local SOCKS port of the child process for `ssh` / `tor` upstreams (0 = not ready).
    pub managed_port: AtomicU16,
    pub last_error: Mutex<String>,
    /// Address currently assigned to a free-proxy slot (None = slot is empty).
    pub dyn_addr: Mutex<Option<String>>,
}

impl UpstreamRt {
    pub fn new(cfg: UpstreamCfg) -> Self {
        let managed = matches!(cfg.kind, Kind::Ssh | Kind::Tor) || cfg.source.is_some();
        UpstreamRt {
            cfg,
            healthy: AtomicBool::new(!managed),
            ever_ok: AtomicBool::new(false),
            latency_us: AtomicU64::new(0),
            fails: AtomicU32::new(0),
            active: AtomicUsize::new(0),
            total: AtomicU64::new(0),
            bytes_up: AtomicU64::new(0),
            bytes_down: AtomicU64::new(0),
            managed_port: AtomicU16::new(0),
            last_error: Mutex::new(String::new()),
            dyn_addr: Mutex::new(None),
        }
    }

    /// True for upstreams that start out DOWN and become ready later (child process or free-proxy slot).
    pub fn is_managed(&self) -> bool {
        matches!(self.cfg.kind, Kind::Ssh | Kind::Tor) || self.cfg.source.is_some()
    }

    pub fn is_slot(&self) -> bool {
        self.cfg.source.is_some()
    }

    pub fn dyn_addr(&self) -> Option<String> {
        self.dyn_addr.lock().ok().and_then(|g| g.clone())
    }

    /// Put a validated proxy into this slot.
    pub fn assign(&self, addr: &str, rtt: Duration) {
        if let Ok(mut g) = self.dyn_addr.lock() {
            *g = Some(addr.to_string());
        }
        self.latency_us.store(0, Relaxed);
        self.healthy.store(false, Relaxed);
        self.mark_ok(rtt);
        info!("slot '{}' [{}] -> {addr} ({:.0} ms)", self.cfg.name, self.cfg.location, rtt.as_secs_f64() * 1000.0);
    }

    pub fn release(&self) {
        if let Ok(mut g) = self.dyn_addr.lock() {
            if let Some(a) = g.take() {
                info!("slot '{}' dropped dead proxy {a}", self.cfg.name);
            }
        }
        self.healthy.store(false, Relaxed);
        self.ever_ok.store(false, Relaxed);
        self.fails.store(0, Relaxed);
        self.latency_us.store(0, Relaxed);
    }

    /// Where this upstream's traffic is handed to (for the status page).
    pub fn display_addr(&self) -> String {
        if self.is_slot() {
            return self.dyn_addr().unwrap_or_default();
        }
        match self.cfg.kind {
            Kind::Socks5 | Kind::Http => self.cfg.addr.clone().unwrap_or_default(),
            Kind::Ssh => self.cfg.host.clone().unwrap_or_default(),
            Kind::Tor => format!("tor exit {}", self.cfg.location),
            Kind::Direct => "direct".into(),
        }
    }

    fn dial_addr(&self) -> Result<String, String> {
        if self.is_slot() {
            self.dyn_addr().ok_or_else(|| "no proxy assigned to this slot yet".to_string())
        } else {
            Ok(self.cfg.addr.clone().unwrap_or_default())
        }
    }

    pub fn mark_ok(&self, rtt: Duration) {
        let new = rtt.as_micros().max(1) as u64;
        let old = self.latency_us.load(Relaxed);
        self.latency_us.store(if old == 0 { new } else { (old * 7 + new) / 8 }, Relaxed);
        self.fails.store(0, Relaxed);
        self.ever_ok.store(true, Relaxed);
        if !self.healthy.swap(true, Relaxed) {
            info!("upstream '{}' [{}] is UP", self.cfg.name, self.cfg.location);
        }
    }

    pub fn mark_fail(&self, why: &str) {
        let f = self.fails.fetch_add(1, Relaxed) + 1;
        if let Ok(mut e) = self.last_error.lock() {
            *e = why.to_string();
        }
        if f >= 2 && self.healthy.swap(false, Relaxed) {
            warn!("upstream '{}' [{}] is DOWN: {}", self.cfg.name, self.cfg.location, why);
        }
    }

    pub fn last_error(&self) -> String {
        self.last_error.lock().map(|e| e.clone()).unwrap_or_default()
    }

    /// Open a tunnel through this upstream to `host:port` (remote DNS).
    pub fn connect(&self, host: &str, port: u16, timeout: Duration) -> Result<TcpStream, ConnError> {
        let up = |e: &dyn fmt::Display| ConnError::Upstream(e.to_string());
        match self.cfg.kind {
            Kind::Direct => {
                let s = dial(&format!("{}:{}", bracket(host), port), timeout).map_err(|e| ConnError::Target(4, e.to_string()))?;
                Ok(s)
            }
            Kind::Socks5 | Kind::Ssh | Kind::Tor => {
                let addr = match self.cfg.kind {
                    Kind::Socks5 => self.dial_addr().map_err(ConnError::Upstream)?,
                    _ => {
                        let p = self.managed_port.load(Relaxed);
                        if p == 0 {
                            let why = self.last_error();
                            return Err(ConnError::Upstream(if why.is_empty() {
                                "child process not ready yet".into()
                            } else {
                                why
                            }));
                        }
                        format!("127.0.0.1:{p}")
                    }
                };
                let mut s = dial(&addr, timeout).map_err(|e| up(&e))?;
                s.set_read_timeout(Some(timeout)).ok();
                s.set_write_timeout(Some(timeout)).ok();
                let auth = match (&self.cfg.username, &self.cfg.password) {
                    (Some(u), p) => Some((u.as_str(), p.as_deref().unwrap_or(""))),
                    _ => None,
                };
                match socks::client_connect(&mut s, host, port, auth) {
                    Ok(()) => {}
                    Err(SocksError::Target(c)) => return Err(ConnError::Target(c, socks::reply_text(c).into())),
                    Err(e) => return Err(up(&e)),
                }
                s.set_read_timeout(None).ok();
                s.set_write_timeout(None).ok();
                Ok(s)
            }
            Kind::Http => {
                let addr = self.dial_addr().map_err(ConnError::Upstream)?;
                let mut s = dial(&addr, timeout).map_err(|e| up(&e))?;
                s.set_read_timeout(Some(timeout)).ok();
                let mut req = format!("CONNECT {0}:{1} HTTP/1.1\r\nHost: {0}:{1}\r\n", bracket(host), port);
                if let Some(u) = &self.cfg.username {
                    let cred = format!("{}:{}", u, self.cfg.password.as_deref().unwrap_or(""));
                    req.push_str(&format!("Proxy-Authorization: Basic {}\r\n", b64(cred.as_bytes())));
                }
                req.push_str("\r\n");
                s.write_all(req.as_bytes()).map_err(|e| up(&e))?;
                // Read the response head byte-wise so no tunnelled data is swallowed.
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if head.len() > 16 * 1024 {
                        return Err(up(&"oversized proxy response"));
                    }
                    match s.read(&mut b) {
                        Ok(0) => return Err(up(&"proxy closed connection")),
                        Ok(_) => head.push(b[0]),
                        Err(e) => return Err(up(&e)),
                    }
                }
                let line = String::from_utf8_lossy(&head).lines().next().unwrap_or("").to_string();
                if line.split_whitespace().nth(1) != Some("200") {
                    return Err(ConnError::Upstream(format!("proxy answered '{line}'")));
                }
                s.set_read_timeout(None).ok();
                Ok(s)
            }
        }
    }
}

fn bracket(h: &str) -> String {
    if h.contains(':') && !h.starts_with('[') { format!("[{h}]") } else { h.to_string() }
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}

/// TCP connect with timeout to `host:port` (resolves names, tries every address).
pub fn dial(addr: &str, timeout: Duration) -> io::Result<TcpStream> {
    let mut last = io::Error::other(format!("cannot resolve {addr}"));
    for a in addr.to_socket_addrs()? {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => {
                s.set_nodelay(true).ok();
                return Ok(s);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

pub struct Pool {
    pub upstreams: Vec<Arc<UpstreamRt>>,
    pub strategy: Strategy,
    pub timeout: Duration,
    pub default_loc: Mutex<Option<String>>,
    pub health_interval: Duration,
    pub health_target: (String, u16),
    pub started: Instant,
    pub conns_total: AtomicU64,
    rr: AtomicUsize,
}

impl Pool {
    pub fn new(cfg: &Config) -> Pool {
        Pool {
            upstreams: cfg.upstreams.iter().cloned().map(|u| Arc::new(UpstreamRt::new(u))).collect(),
            strategy: cfg.general.strategy,
            timeout: Duration::from_millis(cfg.general.connect_timeout_ms),
            default_loc: Mutex::new(cfg.general.location.clone()),
            health_interval: Duration::from_secs(cfg.general.health_interval),
            health_target: split_hp(&cfg.general.health_target).unwrap_or(("1.1.1.1".into(), 443)),
            started: Instant::now(),
            conns_total: AtomicU64::new(0),
            rr: AtomicUsize::new(0),
        }
    }

    pub fn locations(&self) -> Vec<String> {
        let mut v: Vec<String> = self.upstreams.iter().map(|u| u.cfg.location.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn default_location(&self) -> Option<String> {
        self.default_loc.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_default_location(&self, l: Option<String>) {
        if let Ok(mut g) = self.default_loc.lock() {
            *g = l;
        }
    }

    /// Upstreams to try, best first. Unhealthy ones come last as a final resort.
    pub fn candidates(&self, loc: Option<&str>) -> Result<Vec<Arc<UpstreamRt>>, PoolError> {
        let want = loc.map(|s| s.to_string()).or_else(|| self.default_location());
        let in_loc = |u: &&Arc<UpstreamRt>| want.as_deref().map_or(true, |w| u.cfg.location.eq_ignore_ascii_case(w));
        let any_in_loc = self.upstreams.iter().any(|u| in_loc(&u));
        let matching: Vec<&Arc<UpstreamRt>> = self
            .upstreams
            .iter()
            .filter(|u| in_loc(u) && (!u.is_slot() || u.dyn_addr().is_some()))
            .collect();
        if matching.is_empty() && any_in_loc {
            return Err(PoolError {
                socks_code: 1,
                msg: format!("no working proxy for location '{}' yet (still searching / starting up)", want.unwrap_or_default()),
            });
        }
        if matching.is_empty() {
            return Err(PoolError {
                socks_code: 2,
                msg: format!(
                    "no upstream for location '{}' (available: {})",
                    want.unwrap_or_default(),
                    self.locations().join(", ")
                ),
            });
        }
        let (mut good, bad): (Vec<_>, Vec<_>) = matching.into_iter().cloned().partition(|u| u.healthy.load(Relaxed));
        match self.strategy {
            Strategy::Failover => {}
            Strategy::Fastest => good.sort_by_key(|u| match u.latency_us.load(Relaxed) {
                0 => u64::MAX / 2,
                l => l,
            }),
            Strategy::RoundRobin => {
                if !good.is_empty() {
                    let k = self.rr.fetch_add(1, Relaxed) % good.len();
                    good.rotate_left(k);
                }
            }
        }
        // Trusted upstreams (yours) always come before free public proxies.
        good.sort_by_key(|u| u.is_slot());
        let mut bad = bad;
        bad.sort_by_key(|u| u.is_slot());
        good.extend(bad);
        Ok(good)
    }

    pub fn connect(&self, loc: Option<&str>, host: &str, port: u16) -> Result<(TcpStream, Arc<UpstreamRt>), PoolError> {
        let cands = self.candidates(loc)?;
        let mut last = String::from("no upstream available");
        for up in cands.into_iter().take(4) {
            match up.connect(host, port, self.timeout) {
                Ok(s) => {
                    up.fails.store(0, Relaxed);
                    up.total.fetch_add(1, Relaxed);
                    self.conns_total.fetch_add(1, Relaxed);
                    debug!("{host}:{port} via '{}' [{}]", up.cfg.name, up.cfg.location);
                    return Ok((s, up));
                }
                Err(ConnError::Target(code, msg)) => {
                    return Err(PoolError { socks_code: code, msg: format!("{host}:{port}: {msg} (via '{}')", up.cfg.name) });
                }
                Err(ConnError::Upstream(msg)) => {
                    debug!("upstream '{}' failed for {host}:{port}: {msg}", up.cfg.name);
                    up.mark_fail(&msg);
                    last = format!("'{}' [{}]: {msg}", up.cfg.name, up.cfg.location);
                }
            }
        }
        Err(PoolError { socks_code: 1, msg: format!("all upstreams failed; last: {last}") })
    }
}

/// One health probe: open a tunnel to the probe target and time it.
pub fn probe(up: &UpstreamRt, target: &(String, u16), timeout: Duration) -> Result<Duration, String> {
    let t0 = Instant::now();
    match up.connect(&target.0, target.1, timeout) {
        Ok(_s) => Ok(t0.elapsed()),
        Err(ConnError::Upstream(m)) | Err(ConnError::Target(_, m)) => Err(m),
    }
}

pub fn spawn_health(pool: Arc<Pool>, stop: Arc<AtomicBool>) -> Vec<JoinHandle<()>> {
    pool.upstreams
        .iter()
        .cloned()
        .map(|up| {
            let pool = pool.clone();
            let stop = stop.clone();
            thread::spawn(move || {
                while !stop.load(Relaxed) {
                    if up.is_slot() && up.dyn_addr().is_none() {
                        thread::sleep(Duration::from_millis(500)); // nothing assigned yet
                        continue;
                    }
                    match probe(&up, &pool.health_target, pool.timeout) {
                        Ok(rtt) => up.mark_ok(rtt),
                        Err(e) => up.mark_fail(&e),
                    }
                    // Probe fast while a managed child is still starting up.
                    let wait = if up.is_managed() && !up.ever_ok.load(Relaxed) { Duration::from_secs(2) } else { pool.health_interval };
                    let until = Instant::now() + wait;
                    while Instant::now() < until && !stop.load(Relaxed) {
                        thread::sleep(Duration::from_millis(200));
                    }
                }
            })
        })
        .collect()
}
