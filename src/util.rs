use std::fmt::Arguments;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub static DEBUG: AtomicBool = AtomicBool::new(false);

pub fn log(level: &str, args: Arguments<'_>) {
    if level == "DEBUG" && !DEBUG.load(Ordering::Relaxed) {
        return;
    }
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let s = d.as_secs() % 86400;
    eprintln!("{:02}:{:02}:{:02}Z {:<5} {}", s / 3600, (s / 60) % 60, s % 60, level, args);
}

#[macro_export]
macro_rules! info { ($($t:tt)*) => { $crate::util::log("INFO", format_args!($($t)*)) }; }
#[macro_export]
macro_rules! warn { ($($t:tt)*) => { $crate::util::log("WARN", format_args!($($t)*)) }; }
#[macro_export]
macro_rules! debug { ($($t:tt)*) => { $crate::util::log("DEBUG", format_args!($($t)*)) }; }

/// Standard-alphabet base64 decoder (used for `Proxy-Authorization: Basic`).
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\r' | b'\n' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Turn a client-supplied hint ("de", "loc-nl", "country-US", "auto") into a
/// normalised upper-case location, or `None` for "no preference".
pub fn norm_loc(s: &str) -> Option<String> {
    let l = s.trim().to_ascii_lowercase();
    let t = l
        .strip_prefix("loc-")
        .or_else(|| l.strip_prefix("loc_"))
        .or_else(|| l.strip_prefix("country-"))
        .unwrap_or(&l);
    let u = t.to_ascii_uppercase();
    if u.is_empty() || u == "AUTO" || u == "ANY" || u == "DEFAULT" {
        None
    } else {
        Some(u)
    }
}

pub fn human_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", U[i]) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn b64() {
        assert_eq!(base64_decode("dXNlcjpwYXNz").unwrap(), b"user:pass");
        assert_eq!(base64_decode("YQ==").unwrap(), b"a");
        assert!(base64_decode("***").is_none());
    }
    #[test]
    fn loc() {
        assert_eq!(norm_loc("de").as_deref(), Some("DE"));
        assert_eq!(norm_loc("LOC-nl").as_deref(), Some("NL"));
        assert_eq!(norm_loc("country-us").as_deref(), Some("US"));
        assert_eq!(norm_loc("auto"), None);
        assert_eq!(norm_loc(""), None);
    }
}
