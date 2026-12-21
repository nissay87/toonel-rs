//! SOCKS5 (RFC 1928 / 1929): client side for talking to upstreams, server side
//! for accepting local clients. Only CONNECT is supported.
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug)]
pub enum SocksError {
    Io(io::Error),
    /// Upstream spoke something that is not SOCKS5, or rejected our auth.
    Upstream(String),
    /// Upstream is fine, the *destination* could not be reached (rep 3..=6).
    Target(u8),
    /// Upstream replied with another failure code (policy, general failure...).
    Refused(u8),
}

impl fmt::Display for SocksError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SocksError::Io(e) => write!(f, "{e}"),
            SocksError::Upstream(s) => write!(f, "{s}"),
            SocksError::Target(c) | SocksError::Refused(c) => write!(f, "{}", reply_text(*c)),
        }
    }
}
impl From<io::Error> for SocksError {
    fn from(e: io::Error) -> Self {
        SocksError::Io(e)
    }
}

pub fn reply_text(code: u8) -> &'static str {
    match code {
        0 => "succeeded",
        1 => "general SOCKS server failure",
        2 => "connection not allowed by ruleset",
        3 => "network unreachable",
        4 => "host unreachable",
        5 => "connection refused",
        6 => "TTL expired",
        7 => "command not supported",
        8 => "address type not supported",
        _ => "unknown SOCKS error",
    }
}

fn write_addr(req: &mut Vec<u8>, host: &str, port: u16) -> Result<(), SocksError> {
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => {
            req.push(1);
            req.extend_from_slice(&a.octets());
        }
        Ok(IpAddr::V6(a)) => {
            req.push(4);
            req.extend_from_slice(&a.octets());
        }
        Err(_) => {
            if host.is_empty() || host.len() > 255 {
                return Err(SocksError::Upstream("hostname length invalid for SOCKS5".into()));
            }
            req.push(3);
            req.push(host.len() as u8);
            req.extend_from_slice(host.as_bytes());
        }
    }
    req.extend_from_slice(&port.to_be_bytes());
    Ok(())
}

/// Perform greeting (+ optional user/pass) and a CONNECT request on `s`.
/// Hostnames are sent to the upstream unresolved (remote DNS).
pub fn client_connect<S: Read + Write>(
    s: &mut S,
    host: &str,
    port: u16,
    auth: Option<(&str, &str)>,
) -> Result<(), SocksError> {
    let methods: &[u8] = if auth.is_some() { &[0x00, 0x02] } else { &[0x00] };
    let mut greet = vec![5, methods.len() as u8];
    greet.extend_from_slice(methods);
    s.write_all(&greet)?;
    let mut r = [0u8; 2];
    s.read_exact(&mut r)?;
    if r[0] != 5 {
        return Err(SocksError::Upstream("upstream is not a SOCKS5 server".into()));
    }
    match r[1] {
        0 => {}
        2 => {
            let (u, p) = auth.ok_or_else(|| SocksError::Upstream("upstream demands credentials".into()))?;
            if u.len() > 255 || p.len() > 255 {
                return Err(SocksError::Upstream("credentials too long".into()));
            }
            let mut m = vec![1, u.len() as u8];
            m.extend_from_slice(u.as_bytes());
            m.push(p.len() as u8);
            m.extend_from_slice(p.as_bytes());
            s.write_all(&m)?;
            let mut a = [0u8; 2];
            s.read_exact(&mut a)?;
            if a[1] != 0 {
                return Err(SocksError::Upstream("upstream rejected credentials".into()));
            }
        }
        0xFF => return Err(SocksError::Upstream("upstream accepts none of our auth methods".into())),
        m => return Err(SocksError::Upstream(format!("upstream chose unsupported auth method {m}"))),
    }
    let mut req = vec![5, 1, 0];
    write_addr(&mut req, host, port)?;
    s.write_all(&req)?;
    let mut h = [0u8; 4];
    s.read_exact(&mut h)?;
    if h[0] != 5 {
        return Err(SocksError::Upstream("bad SOCKS5 reply".into()));
    }
    if h[1] != 0 {
        return Err(if (3..=6).contains(&h[1]) { SocksError::Target(h[1]) } else { SocksError::Refused(h[1]) });
    }
    let skip = match h[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l)?;
            l[0] as usize + 2
        }
        _ => return Err(SocksError::Upstream("bad address type in reply".into())),
    };
    let mut junk = vec![0u8; skip];
    s.read_exact(&mut junk)?;
    Ok(())
}

pub struct Target {
    pub host: String,
    pub port: u16,
    /// Username from SOCKS auth, used as a location hint ("de", "loc-nl").
    pub hint: Option<String>,
}

/// Server side: negotiate and read a CONNECT request. The caller must answer
/// with [`server_reply`] once it knows whether the connection worked.
pub fn server_accept<S: Read + Write>(s: &mut S) -> io::Result<Target> {
    let mut h = [0u8; 2];
    s.read_exact(&mut h)?;
    if h[0] != 5 {
        return Err(io::Error::other("not a SOCKS5 client"));
    }
    let mut methods = vec![0u8; h[1] as usize];
    s.read_exact(&mut methods)?;
    let mut hint = None;
    if methods.contains(&2) {
        s.write_all(&[5, 2])?;
        let mut v = [0u8; 2];
        s.read_exact(&mut v)?;
        let mut user = vec![0u8; v[1] as usize];
        s.read_exact(&mut user)?;
        let mut pl = [0u8; 1];
        s.read_exact(&mut pl)?;
        let mut pass = vec![0u8; pl[0] as usize];
        s.read_exact(&mut pass)?;
        s.write_all(&[1, 0])?;
        let u = String::from_utf8_lossy(&user).to_string();
        if !u.is_empty() {
            hint = Some(u);
        }
    } else if methods.contains(&0) {
        s.write_all(&[5, 0])?;
    } else {
        s.write_all(&[5, 0xFF])?;
        return Err(io::Error::other("client offered no usable auth method"));
    }
    let mut r = [0u8; 4];
    s.read_exact(&mut r)?;
    if r[0] != 5 {
        return Err(io::Error::other("bad SOCKS5 request"));
    }
    if r[1] != 1 {
        server_reply(s, 7)?;
        return Err(io::Error::other("only CONNECT is supported"));
    }
    let host = match r[3] {
        1 => {
            let mut a = [0u8; 4];
            s.read_exact(&mut a)?;
            Ipv4Addr::from(a).to_string()
        }
        4 => {
            let mut a = [0u8; 16];
            s.read_exact(&mut a)?;
            Ipv6Addr::from(a).to_string()
        }
        3 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l)?;
            let mut n = vec![0u8; l[0] as usize];
            s.read_exact(&mut n)?;
            String::from_utf8(n).map_err(|_| io::Error::other("hostname is not UTF-8"))?
        }
        _ => {
            server_reply(s, 8)?;
            return Err(io::Error::other("unsupported address type"));
        }
    };
    let mut p = [0u8; 2];
    s.read_exact(&mut p)?;
    Ok(Target { host, port: u16::from_be_bytes(p), hint })
}

pub fn server_reply<S: Write>(s: &mut S, code: u8) -> io::Result<()> {
    s.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Minimal in-memory duplex: reads from `rx`, collects writes in `tx`.
    struct Duplex {
        rx: Cursor<Vec<u8>>,
        tx: Vec<u8>,
    }
    impl Read for Duplex {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.rx.read(b)
        }
    }
    impl Write for Duplex {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.tx.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn server_parses_domain_request_with_user_hint() {
        let mut input = vec![5, 1, 2]; // greeting: user/pass only
        input.extend_from_slice(&[1, 2, b'd', b'e', 1, b'x']); // auth
        input.extend_from_slice(&[5, 1, 0, 3, 11]);
        input.extend_from_slice(b"example.com");
        input.extend_from_slice(&443u16.to_be_bytes());
        let mut d = Duplex { rx: Cursor::new(input), tx: vec![] };
        let t = server_accept(&mut d).unwrap();
        assert_eq!((t.host.as_str(), t.port), ("example.com", 443));
        assert_eq!(t.hint.as_deref(), Some("de"));
    }

    #[test]
    fn client_sends_domain_and_maps_target_errors() {
        // upstream: method 0, then reply "host unreachable"
        let mut d = Duplex { rx: Cursor::new(vec![5, 0, 5, 4, 0, 1, 0, 0, 0, 0, 0, 0]), tx: vec![] };
        let e = client_connect(&mut d, "example.com", 80, None).unwrap_err();
        assert!(matches!(e, SocksError::Target(4)));
        assert_eq!(&d.tx[..3], &[5, 1, 0]);
        assert_eq!(&d.tx[3..8], &[5, 1, 0, 3, 11]);
    }
}
