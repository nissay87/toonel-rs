//! End-to-end tests with fake SOCKS5 "locations" on localhost.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use toonel::config::Config;
use toonel::server;

fn pipe(a: TcpStream, b: TcpStream) {
    let (mut a1, mut b1) = (a.try_clone().unwrap(), b.try_clone().unwrap());
    let t = thread::spawn(move || {
        let _ = std::io::copy(&mut a1, &mut b1);
        let _ = b1.shutdown(std::net::Shutdown::Write);
    });
    let (mut a2, mut b2) = (a, b);
    let _ = std::io::copy(&mut b2, &mut a2);
    let _ = a2.shutdown(std::net::Shutdown::Write);
    let _ = t.join();
}

fn echo_server() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    thread::spawn(move || {
        for c in l.incoming().flatten() {
            thread::spawn(move || {
                let (mut r, mut w) = (c.try_clone().unwrap(), c);
                let _ = std::io::copy(&mut r, &mut w);
            });
        }
    });
    a
}

/// Independent minimal SOCKS5 server (no auth). Counts accepted CONNECTs.
fn fake_socks_upstream() -> (SocketAddr, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let h = h.clone();
            thread::spawn(move || {
                let mut g = [0u8; 2];
                c.read_exact(&mut g).unwrap();
                let mut m = vec![0u8; g[1] as usize];
                c.read_exact(&mut m).unwrap();
                c.write_all(&[5, 0]).unwrap();
                let mut r = [0u8; 4];
                c.read_exact(&mut r).unwrap();
                let host = match r[3] {
                    1 => {
                        let mut a = [0u8; 4];
                        c.read_exact(&mut a).unwrap();
                        std::net::Ipv4Addr::from(a).to_string()
                    }
                    3 => {
                        let mut l = [0u8; 1];
                        c.read_exact(&mut l).unwrap();
                        let mut n = vec![0u8; l[0] as usize];
                        c.read_exact(&mut n).unwrap();
                        String::from_utf8(n).unwrap()
                    }
                    _ => return,
                };
                let mut p = [0u8; 2];
                c.read_exact(&mut p).unwrap();
                // The proxy passes the *name* through unresolved (that is what we test), but the
                // test servers listen on IPv4 only. On Windows "localhost" resolves to ::1 first and a
                // refused IPv6 connect takes ~2 s, longer than the handshake timeout. Resolve it
                // ourselves, like a real exit would.
                let host = if host == "localhost" { "127.0.0.1".to_string() } else { host };
                match TcpStream::connect((host.as_str(), u16::from_be_bytes(p))) {
                    Ok(t) => {
                        h.fetch_add(1, SeqCst);
                        c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
                        pipe(c, t);
                    }
                    Err(_) => {
                        c.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
                    }
                }
            });
        }
    });
    (a, hits)
}

fn dead_addr() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap() // dropped -> nothing listens
}

fn cfg(strategy: &str, echo: SocketAddr, upstreams: &str, extra: &str) -> Config {
    Config::parse(&format!(
        "[general]\nlisten=\"127.0.0.1:0\"\nweb=\"127.0.0.1:0\"\nstrategy=\"{strategy}\"\nhealth_target=\"{echo}\"\nhealth_interval=2\nconnect_timeout_ms=1500\n{upstreams}\n{extra}"
    ))
    .unwrap()
}

fn up(name: &str, loc: &str, a: SocketAddr) -> String {
    format!("[[upstream]]\nname=\"{name}\"\nkind=\"socks5\"\nlocation=\"{loc}\"\naddr=\"{a}\"\n")
}

/// SOCKS5 client against the proxy. Returns the reply code.
fn socks_connect(proxy: SocketAddr, user: Option<&str>, target: SocketAddr) -> (u8, TcpStream) {
    let mut s = TcpStream::connect(proxy).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    match user {
        Some(u) => {
            s.write_all(&[5, 1, 2]).unwrap();
            let mut r = [0u8; 2];
            s.read_exact(&mut r).unwrap();
            assert_eq!(r, [5, 2]);
            let mut m = vec![1, u.len() as u8];
            m.extend_from_slice(u.as_bytes());
            m.extend_from_slice(&[1, b'x']);
            s.write_all(&m).unwrap();
            s.read_exact(&mut r).unwrap();
        }
        None => {
            s.write_all(&[5, 1, 0]).unwrap();
            let mut r = [0u8; 2];
            s.read_exact(&mut r).unwrap();
        }
    }
    // Send the target as a *domain name* ("localhost") to exercise remote DNS path.
    let mut req = vec![5, 1, 0, 3, 9];
    req.extend_from_slice(b"localhost");
    req.extend_from_slice(&target.port().to_be_bytes());
    s.write_all(&req).unwrap();
    let mut h = [0u8; 10];
    s.read_exact(&mut h).unwrap();
    (h[1], s)
}

fn assert_echo(mut s: TcpStream) {
    s.write_all(b"ping-through-tunnel").unwrap();
    let mut b = [0u8; 19];
    s.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"ping-through-tunnel");
}

#[test]
fn failover_skips_dead_upstream() {
    let echo = echo_server();
    let (good, hits) = fake_socks_upstream();
    let c = cfg("failover", echo, &(up("dead", "DE", dead_addr()) + &up("good", "NL", good)), "");
    let h = server::start(c).unwrap();
    let (code, s) = socks_connect(h.proxy_addr, None, echo);
    assert_eq!(code, 0);
    assert_echo(s);
    assert_eq!(hits.load(SeqCst) >= 1, true);
    h.stop();
}

#[test]
fn location_hint_selects_upstream() {
    let echo = echo_server();
    let (de, de_hits) = fake_socks_upstream();
    let (nl, nl_hits) = fake_socks_upstream();
    let c = cfg("failover", echo, &(up("de", "DE", de) + &up("nl", "NL", nl)), "");
    let h = server::start(c).unwrap();
    // Let initial health probes finish so they don't pollute the counters.
    thread::sleep(Duration::from_millis(800));
    let (d0, n0) = (de_hits.load(SeqCst), nl_hits.load(SeqCst));

    let (code, s) = socks_connect(h.proxy_addr, Some("loc-nl"), echo);
    assert_eq!(code, 0);
    assert_echo(s);
    assert_eq!((de_hits.load(SeqCst), nl_hits.load(SeqCst)), (d0, n0 + 1));

    let (code, s) = socks_connect(h.proxy_addr, Some("DE"), echo);
    assert_eq!(code, 0);
    assert_echo(s);
    assert_eq!((de_hits.load(SeqCst), nl_hits.load(SeqCst)), (d0 + 1, n0 + 1));

    // A location nobody serves is refused with "not allowed" (0x02).
    let (code, _) = socks_connect(h.proxy_addr, Some("jp"), echo);
    assert_eq!(code, 2);
    h.stop();
}

#[test]
fn http_connect_with_location_in_proxy_auth() {
    let echo = echo_server();
    let (de, de_hits) = fake_socks_upstream();
    let (nl, _nl_hits) = fake_socks_upstream();
    let c = cfg("failover", echo, &(up("nl", "NL", nl) + &up("de", "DE", de)), "");
    let h = server::start(c).unwrap();
    thread::sleep(Duration::from_millis(800));
    let before = de_hits.load(SeqCst);

    let mut s = TcpStream::connect(h.proxy_addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    // "de:x" in base64
    write!(s, "CONNECT localhost:{p} HTTP/1.1\r\nHost: localhost:{p}\r\nProxy-Authorization: Basic ZGU6eA==\r\n\r\n", p = echo.port()).unwrap();
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut b).unwrap();
        head.push(b[0]);
    }
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 200"));
    assert_echo(s);
    assert_eq!(de_hits.load(SeqCst), before + 1);
    h.stop();
}

#[test]
fn http_forward_and_direct_upstream() {
    // tiny origin server
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = l.local_addr().unwrap();
    thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut buf = [0u8; 2048];
            let n = c.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = if req.starts_with("GET /hello HTTP/1.1\r\n") && req.contains("Connection: close") && !req.contains("Proxy-") { "world" } else { "bad request" };
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let echo = echo_server();
    let c = cfg("failover", echo, "[[upstream]]\nname=\"d\"\nkind=\"direct\"\n", "");
    let h = server::start(c).unwrap();
    let mut s = TcpStream::connect(h.proxy_addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "GET http://127.0.0.1:{}/hello HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nProxy-Connection: keep-alive\r\n\r\n", origin.port(), origin.port()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(out.ends_with("world"), "{out}");
    h.stop();
}

#[test]
fn port_mapping_and_status_endpoints() {
    let echo = echo_server();
    let (a, _hits) = fake_socks_upstream();
    let c = cfg(
        "fastest",
        echo,
        &up("de", "DE", a),
        &format!("[[map]]\nlocal=\"127.0.0.1:0\"\ntarget=\"localhost:{}\"\nlocation=\"DE\"\n", echo.port()),
    );
    let h = server::start(c).unwrap();
    let s = TcpStream::connect(h.map_addrs[0]).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    assert_echo(s);

    // status.json
    let w = h.web_addr.unwrap();
    let mut s = TcpStream::connect(w).unwrap();
    write!(s, "GET /status.json HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(out.contains("\"name\":\"de\"") && out.contains("\"location\":\"DE\""), "{out}");

    // rebinding guard: foreign Host header is refused
    let mut s = TcpStream::connect(w).unwrap();
    write!(s, "GET /status.json HTTP/1.1\r\nHost: evil.example.com\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.1 403"), "{out}");

    // default location switch via POST, rejects foreign origin
    let mut s = TcpStream::connect(w).unwrap();
    let body = "loc=DE";
    write!(s, "POST /set HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://evil.example.com\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.1 403"), "{out}");
    assert_eq!(h.pool.default_location(), None);
    h.stop();
}

// ---------------------------------------------------------------- free sources

/// Accepts SOCKS5, claims success, then answers garbage: must be rejected by verification.
fn liar_socks_upstream() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            thread::spawn(move || {
                let mut b = [0u8; 3];
                let _ = c.read_exact(&mut b);
                let _ = c.write_all(&[5, 0]);
                let mut r = [0u8; 64];
                let _ = c.read(&mut r);
                let _ = c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nServer: nginx\r\n\r\nbuy pills");
            });
        }
    });
    a
}

/// Pretends to be the verification page (answers like Cloudflare).
fn fake_verify_page() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut b = [0u8; 512];
            let _ = c.read(&mut b);
            let _ = c.write_all(b"HTTP/1.1 301 Moved Permanently\r\nServer: cloudflare\r\nLocation: https://x/\r\nContent-Length: 0\r\n\r\n");
        }
    });
    a
}

#[test]
fn free_source_keeps_only_verified_proxies_and_serves_traffic() {
    let echo = echo_server();
    let verify = fake_verify_page();
    let (good, good_hits) = fake_socks_upstream();
    let list = format!(
        "# comment\nsocks4://9.9.9.9:1080\n{}\nsocks5://{}\n{}\n999.1.1.1:80\n",
        dead_addr(),
        good,
        liar_socks_upstream()
    );
    let path = std::env::temp_dir().join(format!("toonel-e2e-list-{}.txt", std::process::id()));
    std::fs::write(&path, list).unwrap();
    let c = cfg(
        "fastest",
        echo,
        "",
        &format!(
            "[[source]]\nname=\"free\"\nprotocol=\"socks5\"\nlocation=\"US\"\nfile=\"{}\"\nkeep=2\nverify=\"cloudflare\"\nverify_target=\"{}\"\ntest_timeout_ms=1500\n",
            path.display().to_string().replace('\\', "\\\\"),
            verify
        ),
    );
    let h = server::start(c).unwrap();

    // Wait until a slot is filled and healthy (max ~15 s).
    let mut ready = false;
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(500));
        if h.pool.upstreams.iter().any(|u| u.healthy.load(SeqCst)) {
            ready = true;
            break;
        }
    }
    assert!(ready, "no free proxy was accepted");
    let assigned: Vec<String> = h.pool.upstreams.iter().filter_map(|u| u.dyn_addr()).collect();
    assert_eq!(assigned, vec![good.to_string()], "only the verified proxy may be assigned");

    let before = good_hits.load(SeqCst);
    let (code, s) = socks_connect(h.proxy_addr, Some("us"), echo);
    assert_eq!(code, 0);
    assert_echo(s);
    assert!(good_hits.load(SeqCst) > before);

    // JSON shows the destination address and flags it as a free public proxy.
    let mut s = TcpStream::connect(h.web_addr.unwrap()).unwrap();
    write!(s, "GET /status.json HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(out.contains(&format!("\"addr\":\"{good}\"")) && out.contains("\"free_public_proxy\":true"), "{out}");
    h.stop();
    let _ = std::fs::remove_file(path);
}

#[test]
fn trusted_upstream_is_preferred_over_free_proxy() {
    let echo = echo_server();
    let verify = fake_verify_page();
    let (free_up, free_hits) = fake_socks_upstream();
    let (mine, my_hits) = fake_socks_upstream();
    let path = std::env::temp_dir().join(format!("toonel-e2e-list2-{}.txt", std::process::id()));
    std::fs::write(&path, format!("{free_up}\n")).unwrap();
    let c = cfg(
        "fastest",
        echo,
        &up("mine", "US", mine),
        &format!(
            "[[source]]\nname=\"free\"\nprotocol=\"socks5\"\nlocation=\"US\"\nfile=\"{}\"\nkeep=1\nverify_target=\"{}\"\ntest_timeout_ms=1500\n",
            path.display().to_string().replace('\\', "\\\\"),
            verify
        ),
    );
    let h = server::start(c).unwrap();
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(500));
        if h.pool.upstreams.iter().all(|u| u.healthy.load(SeqCst)) {
            break;
        }
    }
    thread::sleep(Duration::from_millis(500));
    let (m0, f0) = (my_hits.load(SeqCst), free_hits.load(SeqCst));
    for _ in 0..3 {
        let (code, s) = socks_connect(h.proxy_addr, Some("US"), echo);
        assert_eq!(code, 0);
        assert_echo(s);
    }
    assert_eq!(free_hits.load(SeqCst), f0, "free proxy must not be used while a trusted one works");
    assert_eq!(my_hits.load(SeqCst), m0 + 3);
    h.stop();
    let _ = std::fs::remove_file(path);
}
