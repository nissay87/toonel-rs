//! Server side of an HTTP proxy: `CONNECT host:port` and plain `GET http://...`
//! forwarding. Basic `Proxy-Authorization` is never verified; its *username*
//! is used as a location hint (`curl -x http://de:x@127.0.0.1:1080 ...`).
use crate::util::base64_decode;
use std::io::{self, Read};
use std::net::TcpStream;

pub enum Request {
    Connect { host: String, port: u16, hint: Option<String>, leftover: Vec<u8> },
    /// `head` is the already-rewritten request (origin-form, Connection: close)
    /// including any body bytes that were read along with the headers.
    Forward { host: String, port: u16, hint: Option<String>, head: Vec<u8> },
    /// Someone opened the proxy port in a browser.
    Local,
}

const MAX_HEAD: usize = 64 * 1024;

fn find_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

fn hp(s: &str, default_port: Option<u16>) -> Option<(String, u16)> {
    let s = s.rsplit('@').next()?;
    if let Some((h, p)) = s.rsplit_once(':') {
        if let Ok(p) = p.parse::<u16>() {
            return Some((h.trim_start_matches('[').trim_end_matches(']').to_string(), p));
        }
        if h.ends_with(']') || !h.contains(':') {
            return None;
        }
    }
    Some((s.trim_start_matches('[').trim_end_matches(']').to_string(), default_port?))
}

pub fn read_request(s: &mut TcpStream) -> io::Result<Request> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(e) = find_end(&buf) {
            break e;
        }
        if buf.len() > MAX_HEAD {
            return Err(io::Error::other("request header too large"));
        }
        let n = s.read(&mut chunk)?;
        if n == 0 {
            return Err(io::Error::other("client closed before sending a request"));
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let leftover = buf[end..].to_vec();
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let (method, target, version) = match (parts.next(), parts.next(), parts.next()) {
        (Some(m), Some(t), Some(v)) => (m, t, v),
        _ => return Err(io::Error::other("malformed request line")),
    };
    let headers: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();

    let mut hint = None;
    for h in &headers {
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("proxy-authorization") {
                if let Some(b) = v.trim().strip_prefix("Basic ").or_else(|| v.trim().strip_prefix("basic ")) {
                    if let Some(dec) = base64_decode(b.trim()) {
                        let cred = String::from_utf8_lossy(&dec).to_string();
                        let u = cred.split(':').next().unwrap_or("").to_string();
                        if !u.is_empty() {
                            hint = Some(u);
                        }
                    }
                }
            }
        }
    }

    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = hp(target, None).ok_or_else(|| io::Error::other("bad CONNECT target"))?;
        return Ok(Request::Connect { host, port, hint, leftover });
    }

    let lower = target.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("http://").map(|_| &target[7..]) {
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = hp(authority, Some(80)).ok_or_else(|| io::Error::other("bad URL authority"))?;
        let mut out = format!("{method} {path} {version}\r\n");
        let mut has_host = false;
        for h in &headers {
            let name = h.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
            match name.as_str() {
                "proxy-authorization" | "proxy-connection" | "connection" | "keep-alive" => continue,
                "host" => has_host = true,
                _ => {}
            }
            out.push_str(h);
            out.push_str("\r\n");
        }
        if !has_host {
            out.push_str(&format!("Host: {authority}\r\n"));
        }
        out.push_str("Connection: close\r\n\r\n");
        let mut bytes = out.into_bytes();
        bytes.extend_from_slice(&leftover);
        return Ok(Request::Forward { host, port, hint, head: bytes });
    }
    Ok(Request::Local)
}

pub const OK_CONNECT: &[u8] = b"HTTP/1.1 200 Connection Established\r\n\r\n";

pub fn error_response(code: u16, msg: &str) -> Vec<u8> {
    let reason = match code {
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{msg}",
        msg.len()
    )
    .into_bytes()
}
