//! Free public proxy lists: download, parse, *verify*, and load the fastest
//! working ones into the source's slots. Dead proxies are dropped and replaced
//! automatically.
//!
//! Free proxies are operated by strangers: treat everything sent through them
//! as public. Verification only proves a proxy forwards TCP to the right
//! place; it cannot prove the operator is honest.
use crate::config::{SourceCfg, UpstreamCfg};
use crate::pool::{ConnError, Pool, UpstreamRt};
use crate::{debug, info, warn};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const WORKERS: usize = 16;
const RETRY: Duration = Duration::from_secs(60);

/// Extract `ip:port` entries. Tolerant of formats: `1.2.3.4:1080`,
/// `socks5://1.2.3.4:1080`, extra columns, commas. Entries whose scheme does
/// not match the source protocol (e.g. socks4://) are skipped.
pub fn parse_list(text: &str, protocol: crate::config::Kind) -> Vec<String> {
    use crate::config::Kind;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for tok in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let mut t = tok.trim().trim_matches(|c| c == '"' || c == '\'');
        if let Some((scheme, rest)) = t.split_once("://") {
            let ok = match protocol {
                Kind::Socks5 => matches!(scheme.to_ascii_lowercase().as_str(), "socks5" | "socks5h"),
                Kind::Http => matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https"),
                _ => false,
            };
            if !ok {
                continue;
            }
            t = rest;
        }
        let t = t.trim_end_matches('/');
        let Some((h, p)) = t.rsplit_once(':') else { continue };
        let Ok(port) = p.parse::<u16>() else { continue };
        let octets: Vec<&str> = h.split('.').collect();
        if port == 0 || octets.len() != 4 || octets.iter().any(|o| o.is_empty() || o.len() > 3 || o.parse::<u8>().is_err()) {
            continue;
        }
        let a = format!("{h}:{port}");
        if seen.insert(a.clone()) {
            out.push(a);
        }
    }
    out
}

pub fn fetch(src: &SourceCfg) -> Result<String, String> {
    if let Some(f) = &src.file {
        return std::fs::read_to_string(f).map_err(|e| format!("cannot read {f}: {e}"));
    }
    let url = src.url.as_deref().unwrap_or_default();
    // std has no TLS, so downloads use curl (ships with Windows 10/11, macOS and most Linux).
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", "25", url])
        .output()
        .map_err(|e| format!("cannot run curl ({e}); install curl or use file = \"...\" instead"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("").to_string();
        return Err(format!("download failed for {url}: {why}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// A proxy is accepted only if it can fetch a real page: open a tunnel to
/// `verify_target`, send an HTTP request and check the answer.
pub fn validate(src: &SourceCfg, addr: &str) -> Result<Duration, String> {
    let timeout = Duration::from_millis(src.test_timeout_ms);
    let cfg = UpstreamCfg::blank(addr, src.protocol, &src.location, Some(addr.to_string()), None);
    let rt = UpstreamRt::new(cfg);
    let (host, port) = &src.verify_target;
    let t0 = Instant::now();
    let mut s = rt.connect(host, *port, timeout).map_err(|e| match e {
        ConnError::Upstream(m) | ConnError::Target(_, m) => m,
    })?;
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    write!(s, "GET / HTTP/1.1\r\nHost: {host}\r\nUser-Agent: toonel-rs\r\nConnection: close\r\n\r\n").map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while buf.len() < 4096 && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) => {
                if buf.is_empty() {
                    return Err(format!("no answer: {e}"));
                }
                break;
            }
        }
    }
    let head = String::from_utf8_lossy(&buf).to_ascii_lowercase();
    if !head.starts_with("http/1.") {
        return Err("answer is not HTTP (proxy is lying or broken)".into());
    }
    if !src.verify.is_empty() && !head.contains(&src.verify.to_ascii_lowercase()) {
        return Err(format!("answer lacks expected marker '{}' (possible hijack)", src.verify));
    }
    Ok(t0.elapsed())
}

fn shuffle<T>(v: &mut [T]) {
    let mut x = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(88172645463325252) | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

/// Drop dead proxies, then try to fill empty slots. Returns number newly assigned.
fn refill(pool: &Pool, src: &SourceCfg, slots: &[Arc<UpstreamRt>], stop: &AtomicBool) -> Result<usize, String> {
    for s in slots {
        if s.dyn_addr().is_some() && !s.healthy.load(Relaxed) && s.fails.load(Relaxed) >= 2 {
            s.release();
        }
    }
    let empty: Vec<&Arc<UpstreamRt>> = slots.iter().filter(|s| s.dyn_addr().is_none()).collect();
    if empty.is_empty() {
        return Ok(0);
    }
    let text = fetch(src)?;
    let mut cands = parse_list(&text, src.protocol);
    let total = cands.len();
    let used: HashSet<String> = pool.upstreams.iter().filter_map(|u| u.dyn_addr()).collect();
    cands.retain(|c| !used.contains(c));
    shuffle(&mut cands);
    cands.truncate(src.max_candidates);
    if cands.is_empty() {
        return Err(format!("list has {total} usable entries, none new to test"));
    }
    info!("source '{}': testing {} of {total} listed proxies for {} empty slot(s)...", src.name, cands.len(), empty.len());

    let need = empty.len();
    let found: Mutex<Vec<(Duration, String)>> = Mutex::new(vec![]);
    let next = AtomicUsize::new(0);
    thread::scope(|sc| {
        for _ in 0..WORKERS.min(cands.len()) {
            sc.spawn(|| loop {
                if stop.load(Relaxed) || found.lock().map_or(true, |f| f.len() >= need) {
                    break;
                }
                let i = next.fetch_add(1, Relaxed);
                let Some(addr) = cands.get(i) else { break };
                match validate(src, addr) {
                    Ok(d) => {
                        if let Ok(mut f) = found.lock() {
                            f.push((d, addr.clone()));
                        }
                    }
                    Err(e) => debug!("source '{}': {addr} rejected: {e}", src.name),
                }
            });
        }
    });
    let mut ok = found.into_inner().unwrap_or_default();
    ok.sort();
    if ok.is_empty() {
        return Err(format!("none of {} tested proxies worked (free proxies are often dead; will retry)", cands.len()));
    }
    let n = ok.len().min(need);
    for ((d, addr), slot) in ok.into_iter().zip(empty) {
        slot.assign(&addr, d);
    }
    Ok(n)
}

pub fn spawn(pool: Arc<Pool>, sources: &[SourceCfg], stop: Arc<AtomicBool>) -> Vec<JoinHandle<()>> {
    if !sources.is_empty() {
        warn!("free public proxy sources are enabled: they are run by strangers, treat all traffic through them as public (use HTTPS, no logins)");
    }
    sources
        .iter()
        .cloned()
        .map(|src| {
            let pool = pool.clone();
            let stop = stop.clone();
            thread::spawn(move || {
                let slots: Vec<Arc<UpstreamRt>> =
                    pool.upstreams.iter().filter(|u| u.cfg.source.as_deref() == Some(src.name.as_str())).cloned().collect();
                let mut next_try = Instant::now();
                while !stop.load(Relaxed) {
                    let needs = slots.iter().any(|s| s.dyn_addr().is_none() || (!s.healthy.load(Relaxed) && s.fails.load(Relaxed) >= 2));
                    if needs && Instant::now() >= next_try {
                        match refill(&pool, &src, &slots, &stop) {
                            Ok(n) => {
                                info!("source '{}': {n} proxy(ies) assigned", src.name);
                                let full = slots.iter().all(|s| s.dyn_addr().is_some());
                                next_try = Instant::now() + if full { Duration::ZERO } else { RETRY };
                            }
                            Err(e) => {
                                warn!("source '{}': {e}", src.name);
                                for s in slots.iter().filter(|s| s.dyn_addr().is_none()) {
                                    if let Ok(mut l) = s.last_error.lock() {
                                        *l = e.clone();
                                    }
                                }
                                next_try = Instant::now() + RETRY;
                            }
                        }
                    }
                    thread::sleep(Duration::from_secs(1));
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Kind;

    #[test]
    fn parses_many_formats() {
        let t = "1.2.3.4:1080\nsocks5://5.6.7.8:9050\nsocks4://9.9.9.9:1080\nhttp://8.8.8.8:80\n\
                 junk 300.1.1.1:80 1.2.3.4:1080 10.0.0.1:0 [::1]:80 11.11.11.11:8080,12.12.12.12:3128\n";
        let v = parse_list(t, Kind::Socks5);
        assert_eq!(v, vec!["1.2.3.4:1080", "5.6.7.8:9050", "11.11.11.11:8080", "12.12.12.12:3128"]);
        let h = parse_list(t, Kind::Http);
        assert!(h.contains(&"8.8.8.8:80".to_string()) && !h.contains(&"5.6.7.8:9050".to_string()));
    }
}
