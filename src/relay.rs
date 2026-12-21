use crate::pool::UpstreamRt;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread;

struct ActiveGuard<'a>(&'a UpstreamRt);
impl<'a> ActiveGuard<'a> {
    fn new(u: &'a UpstreamRt) -> Self {
        u.active.fetch_add(1, Relaxed);
        ActiveGuard(u)
    }
}
impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Relaxed);
    }
}

fn pump(mut from: &TcpStream, mut to: &TcpStream, counter: &AtomicU64) {
    let mut buf = [0u8; 16 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) => {
                let _ = to.shutdown(Shutdown::Write);
                return;
            }
            Ok(n) => {
                if to.write_all(&buf[..n]).is_err() {
                    break;
                }
                counter.fetch_add(n as u64, Relaxed);
            }
            Err(_) => break,
        }
    }
    // Error path: tear both sides down so the opposite pump unblocks.
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

/// Bidirectional copy until both directions finish.
pub fn relay(client: &TcpStream, upstream: &TcpStream, rt: &UpstreamRt) {
    let _g = ActiveGuard::new(rt);
    thread::scope(|s| {
        s.spawn(|| pump(upstream, client, &rt.bytes_down));
        pump(client, upstream, &rt.bytes_up);
    });
}
