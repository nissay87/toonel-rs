//! toonel-rs: a modern, dependency-free replacement for the old toonel.net client.
//!
//! Local side: one port speaking SOCKS5 *and* HTTP proxy (auto-detected), a
//! port-mapping table (like Toonel's `local;host;remote`), and a small web UI.
//! Remote side: a pool of "upstreams", each tagged with a location, which may be
//! Tor (with a country-pinned exit), an SSH hop to a server you control, any
//! SOCKS5 / HTTP-CONNECT proxy, or a direct connection.
pub mod util;
pub mod config;
pub mod socks;
pub mod httpproxy;
pub mod pool;
pub mod freelist;
pub mod supervisor;
pub mod relay;
pub mod webui;
pub mod server;
