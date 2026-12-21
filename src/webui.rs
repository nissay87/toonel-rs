//! Tiny status page (the spiritual successor of Toonel's :7999 web interface).
//! GET /            HTML status + location switch
//! GET /status.json machine-readable status
//! POST /set        loc=DE | loc=auto   (Host/Origin checked against DNS-rebinding/CSRF)
use crate::pool::Pool;
use crate::util::{human_bytes, norm_loc};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Duration;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn jesc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

fn state(u: &crate::pool::UpstreamRt) -> &'static str {
    if u.healthy.load(Relaxed) {
        "up"
    } else if u.is_slot() && u.dyn_addr().is_none() {
        "empty"
    } else if u.is_managed() && !u.ever_ok.load(Relaxed) {
        "starting"
    } else {
        "down"
    }
}

pub fn status_json(pool: &Pool) -> String {
    let mut o = format!(
        "{{\"uptime_s\":{},\"connections_total\":{},\"default_location\":{},\"strategy\":\"{:?}\",\"upstreams\":[",
        pool.started.elapsed().as_secs(),
        pool.conns_total.load(Relaxed),
        pool.default_location().map(|l| format!("\"{}\"", jesc(&l))).unwrap_or("null".into()),
        pool.strategy
    );
    for (i, u) in pool.upstreams.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str(&format!(
            "{{\"name\":\"{}\",\"location\":\"{}\",\"kind\":\"{:?}\",\"state\":\"{}\",\"addr\":\"{}\",\"free_public_proxy\":{},\"latency_ms\":{:.1},\"active\":{},\"total\":{},\"bytes_up\":{},\"bytes_down\":{},\"last_error\":\"{}\"}}",
            jesc(&u.cfg.name), jesc(&u.cfg.location), u.cfg.kind, state(u), jesc(&u.display_addr()), u.is_slot(),
            u.latency_us.load(Relaxed) as f64 / 1000.0, u.active.load(Relaxed), u.total.load(Relaxed),
            u.bytes_up.load(Relaxed), u.bytes_down.load(Relaxed), jesc(&u.last_error())
        ));
    }
    o.push_str("]}");
    o
}

fn page(pool: &Pool) -> String {
    let cur = pool.default_location();
    let mut opts = format!("<option value=\"auto\"{}>auto (all locations)</option>", if cur.is_none() { " selected" } else { "" });
    for l in pool.locations() {
        let sel = cur.as_deref() == Some(l.as_str());
        opts.push_str(&format!("<option value=\"{0}\"{1}>{0}</option>", esc(&l), if sel { " selected" } else { "" }));
    }
    let mut rows = String::new();
    for u in &pool.upstreams {
        let lat = u.latency_us.load(Relaxed);
        rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{:?}</td><td class=\"{st}\">{st}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            esc(&u.cfg.name), esc(&u.display_addr()), esc(&u.cfg.location), u.cfg.kind,
            if lat == 0 { "-".into() } else { format!("{:.0} ms", lat as f64 / 1000.0) },
            u.active.load(Relaxed), u.total.load(Relaxed),
            human_bytes(u.bytes_up.load(Relaxed)), human_bytes(u.bytes_down.load(Relaxed)),
            esc(&u.last_error()), st = state(u)
        ));
    }
    format!(
        "<!doctype html><meta charset=utf-8><meta http-equiv=refresh content=5><title>toonel-rs</title>\
<style>body{{font:14px system-ui,sans-serif;margin:2rem;max-width:70rem}}table{{border-collapse:collapse;width:100%}}\
td,th{{padding:.35rem .6rem;border-bottom:1px solid #8884;text-align:left}}.up{{color:#1a7f37}}.down{{color:#cf222e}}.starting,.empty{{color:#9a6700}}</style>\
<h1>toonel-rs</h1><p>up {}s &middot; {} connections served &middot; strategy {:?}</p>\
<form method=post action=/set>Exit location: <select name=loc>{opts}</select> <button>Apply</button></form><br>\
<table><tr><th>Upstream<th>Destination<th>Location<th>Kind<th>State<th>Latency<th>Active<th>Total<th>Up<th>Down<th>Last error</tr>{rows}</table>\
<p><a href=status.json>status.json</a></p>",
        pool.started.elapsed().as_secs(), pool.conns_total.load(Relaxed), pool.strategy
    )
}

fn respond(s: &mut TcpStream, code: &str, ctype: &str, body: &str, extra: &str) {
    let _ = write!(
        s,
        "HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    );
}

pub fn handle(mut s: TcpStream, pool: Arc<Pool>) {
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
        if buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() >= header_end(&buf) + content_length(&buf) {
            break;
        }
        if buf.len() > 16 * 1024 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut p = first.split_whitespace();
    let (method, path) = (p.next().unwrap_or(""), p.next().unwrap_or(""));
    let hdr = |name: &str| -> Option<String> {
        head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    };
    // DNS-rebinding guard: the Host header must be an IP literal or localhost.
    let host_ok = hdr("host").is_some_and(|h| {
        let h = h.rsplit_once(':').map_or(h.as_str(), |x| x.0).trim_matches(|c| c == '[' || c == ']').to_string();
        h == "localhost" || h.parse::<std::net::IpAddr>().is_ok()
    });
    if !host_ok {
        return respond(&mut s, "403 Forbidden", "text/plain", "bad Host header", "");
    }
    match (method, path.split('?').next().unwrap_or("")) {
        ("GET", "/") | ("GET", "/index.html") => respond(&mut s, "200 OK", "text/html; charset=utf-8", &page(&pool), ""),
        ("GET", "/status.json") => respond(&mut s, "200 OK", "application/json", &status_json(&pool), ""),
        ("POST", "/set") => {
            // CSRF guard: a cross-site form post carries a foreign Origin.
            if let (Some(o), Some(h)) = (hdr("origin"), hdr("host")) {
                if !o.ends_with(&format!("//{h}")) {
                    return respond(&mut s, "403 Forbidden", "text/plain", "cross-origin request refused", "");
                }
            }
            let loc = body.split('&').find_map(|kv| kv.strip_prefix("loc=")).unwrap_or("auto");
            pool.set_default_location(norm_loc(loc));
            respond(&mut s, "303 See Other", "text/plain", "ok", "Location: /\r\n");
        }
        _ => respond(&mut s, "404 Not Found", "text/plain", "not found", ""),
    }
}

fn header_end(b: &[u8]) -> usize {
    b.windows(4).position(|w| w == b"\r\n\r\n").map_or(b.len(), |i| i + 4)
}

fn content_length(b: &[u8]) -> usize {
    let end = header_end(b).min(b.len());
    String::from_utf8_lossy(&b[..end])
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok()).flatten()
        })
        .unwrap_or(0)
}
