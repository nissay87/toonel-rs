//! Config file: a small TOML subset (sections, `[[upstream]]` / `[[map]]` arrays,
//! strings, integers, booleans, one-line string arrays, `#` comments).
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    Fastest,
    Failover,
    RoundRobin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Direct,
    Socks5,
    Http,
    Ssh,
    Tor,
}

#[derive(Debug, Clone)]
pub struct General {
    pub listen: String,
    pub web: Option<String>,
    pub strategy: Strategy,
    pub location: Option<String>,
    pub health_interval: u64,
    pub health_target: String,
    pub connect_timeout_ms: u64,
    pub max_connections: usize,
}

impl Default for General {
    fn default() -> Self {
        General {
            listen: "127.0.0.1:1080".into(),
            web: Some("127.0.0.1:7999".into()),
            strategy: Strategy::Fastest,
            location: None,
            health_interval: 20,
            health_target: "1.1.1.1:443".into(),
            connect_timeout_ms: 8000,
            max_connections: 1024,
        }
    }
}

#[derive(Debug, Clone)]
pub struct UpstreamCfg {
    pub name: String,
    pub location: String,
    pub kind: Kind,
    pub addr: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub host: Option<String>,
    pub ssh_port: Option<u16>,
    pub identity: Option<String>,
    pub bin: Option<String>,
    pub args: Vec<String>,
    /// Set for slots filled automatically from a `[[source]]` (free public proxies).
    pub source: Option<String>,
}

impl UpstreamCfg {
    pub fn blank(name: &str, kind: Kind, location: &str, addr: Option<String>, source: Option<String>) -> Self {
        UpstreamCfg {
            name: name.into(),
            location: location.into(),
            kind,
            addr,
            username: None,
            password: None,
            host: None,
            ssh_port: None,
            identity: None,
            bin: None,
            args: vec![],
            source,
        }
    }
}

/// A list of free public proxies that is downloaded, tested and loaded into slots.
#[derive(Debug, Clone)]
pub struct SourceCfg {
    pub name: String,
    pub location: String,
    pub protocol: Kind,
    pub url: Option<String>,
    pub file: Option<String>,
    pub keep: usize,
    pub max_candidates: usize,
    pub test_timeout_ms: u64,
    pub verify: String,
    pub verify_target: (String, u16),
}

#[derive(Debug, Clone)]
pub struct MapCfg {
    pub local: String,
    pub host: String,
    pub port: u16,
    pub location: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub general: General,
    pub upstreams: Vec<UpstreamCfg>,
    pub sources: Vec<SourceCfg>,
    pub maps: Vec<MapCfg>,
}

#[derive(Debug, Clone)]
enum Value {
    Str(String),
    Int(i64),
    List(Vec<String>),
}

struct Table {
    name: String,
    vals: HashMap<String, (Value, usize)>,
}

impl Table {
    fn s(&mut self, k: &str) -> Result<Option<String>, String> {
        match self.vals.remove(k) {
            None => Ok(None),
            Some((Value::Str(s), _)) => Ok(Some(s)),
            Some((_, l)) => Err(format!("line {l}: '{k}' must be a string")),
        }
    }
    fn s_or_int(&mut self, k: &str) -> Result<Option<String>, String> {
        match self.vals.remove(k) {
            None => Ok(None),
            Some((Value::Str(s), _)) => Ok(Some(s)),
            Some((Value::Int(i), _)) => Ok(Some(i.to_string())),
            Some((_, l)) => Err(format!("line {l}: '{k}' must be a string or number")),
        }
    }
    fn int(&mut self, k: &str) -> Result<Option<i64>, String> {
        match self.vals.remove(k) {
            None => Ok(None),
            Some((Value::Int(i), _)) => Ok(Some(i)),
            Some((_, l)) => Err(format!("line {l}: '{k}' must be a number")),
        }
    }
    fn list(&mut self, k: &str) -> Result<Vec<String>, String> {
        match self.vals.remove(k) {
            None => Ok(vec![]),
            Some((Value::List(v), _)) => Ok(v),
            Some((_, l)) => Err(format!("line {l}: '{k}' must be a list of strings")),
        }
    }
    fn finish(self) -> Result<(), String> {
        if let Some((k, (_, l))) = self.vals.into_iter().next() {
            return Err(format!("line {l}: unknown key '{k}' in [{}]", self.name));
        }
        Ok(())
    }
}

fn strip_comment(l: &str) -> &str {
    let (mut in_s, mut esc) = (false, false);
    for (i, c) in l.char_indices() {
        if in_s {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_s = false;
            }
        } else if c == '"' {
            in_s = true;
        } else if c == '#' {
            return &l[..i];
        }
    }
    l
}

/// `s` starts with `"`. Returns (content, rest-after-closing-quote).
fn parse_string(s: &str) -> Result<(String, &str), String> {
    let mut out = String::new();
    let mut it = s.char_indices().skip(1);
    while let Some((i, c)) = it.next() {
        match c {
            '"' => return Ok((out, &s[i + 1..])),
            '\\' => match it.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                _ => return Err("bad escape in string".into()),
            },
            c => out.push(c),
        }
    }
    Err("unterminated string".into())
}

fn parse_value(raw: &str) -> Result<Value, String> {
    let r = raw.trim();
    if r.starts_with('"') {
        let (s, rest) = parse_string(r)?;
        if !rest.trim().is_empty() {
            return Err("unexpected text after string".into());
        }
        Ok(Value::Str(s))
    } else if r.starts_with('[') {
        if !r.ends_with(']') {
            return Err("list must end with ']' on the same line".into());
        }
        let mut inner = r[1..r.len() - 1].trim();
        let mut v = vec![];
        while !inner.is_empty() {
            if !inner.starts_with('"') {
                return Err("list items must be strings".into());
            }
            let (s, rest) = parse_string(inner)?;
            v.push(s);
            inner = rest.trim_start();
            if let Some(x) = inner.strip_prefix(',') {
                inner = x.trim_start();
            } else if !inner.is_empty() {
                return Err("expected ',' in list".into());
            }
        }
        Ok(Value::List(v))
    } else {
        r.parse::<i64>().map(Value::Int).map_err(|_| format!("cannot parse value '{r}'"))
    }
}

fn split_host_port(s: &str) -> Option<(String, u16)> {
    let (h, p) = s.rsplit_once(':')?;
    let h = h.trim_start_matches('[').trim_end_matches(']');
    if h.is_empty() {
        return None;
    }
    Some((h.to_string(), p.parse().ok()?))
}

impl Config {
    pub fn load(path: &str) -> Result<Config, String> {
        let t = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        Config::parse(&t)
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let mut tables: Vec<Table> = vec![];
        for (n, line) in text.lines().enumerate() {
            let n = n + 1;
            let l = strip_comment(line).trim();
            if l.is_empty() {
                continue;
            }
            if l.starts_with('[') && !l.starts_with("[\"") {
                let name = l.trim_start_matches('[').trim_end_matches(']').trim().to_string();
                match name.as_str() {
                    "general" | "upstream" | "map" | "source" => tables.push(Table { name, vals: HashMap::new() }),
                    _ => return Err(format!("line {n}: unknown section [{name}]")),
                }
                continue;
            }
            let (k, v) = l.split_once('=').ok_or(format!("line {n}: expected key = value"))?;
            let val = parse_value(v).map_err(|e| format!("line {n}: {e}"))?;
            let t = tables.last_mut().ok_or(format!("line {n}: key outside of any section"))?;
            if t.vals.insert(k.trim().to_string(), (val, n)).is_some() {
                return Err(format!("line {n}: duplicate key '{}'", k.trim()));
            }
        }

        let mut cfg = Config::default();
        let mut seen_general = false;
        for mut t in tables {
            match t.name.as_str() {
                "general" => {
                    if seen_general {
                        return Err("[general] given twice".into());
                    }
                    seen_general = true;
                    let g = &mut cfg.general;
                    if let Some(v) = t.s("listen")? { g.listen = v; }
                    if let Some(v) = t.s("web")? {
                        g.web = if v.is_empty() || v == "off" { None } else { Some(v) };
                    }
                    if let Some(v) = t.s("strategy")? {
                        g.strategy = match v.as_str() {
                            "fastest" => Strategy::Fastest,
                            "failover" => Strategy::Failover,
                            "round-robin" => Strategy::RoundRobin,
                            _ => return Err(format!("strategy must be fastest | failover | round-robin, got '{v}'")),
                        };
                    }
                    if let Some(v) = t.s("location")? { g.location = crate::util::norm_loc(&v); }
                    if let Some(v) = t.int("health_interval")? { g.health_interval = v.clamp(2, 3600) as u64; }
                    if let Some(v) = t.s("health_target")? {
                        split_host_port(&v).ok_or("health_target must be host:port")?;
                        g.health_target = v;
                    }
                    if let Some(v) = t.int("connect_timeout_ms")? { g.connect_timeout_ms = v.clamp(500, 120_000) as u64; }
                    if let Some(v) = t.int("max_connections")? { g.max_connections = v.clamp(1, 100_000) as usize; }
                    t.finish()?;
                }
                "upstream" => {
                    let name = t.s("name")?.ok_or("[[upstream]] needs a name")?;
                    let kind = match t.s("kind")?.ok_or(format!("upstream '{name}': kind is required"))?.as_str() {
                        "direct" => Kind::Direct,
                        "socks5" => Kind::Socks5,
                        "http" => Kind::Http,
                        "ssh" => Kind::Ssh,
                        "tor" => Kind::Tor,
                        k => return Err(format!("upstream '{name}': kind must be direct|socks5|http|ssh|tor, got '{k}'")),
                    };
                    let location = t.s("location")?.and_then(|l| crate::util::norm_loc(&l));
                    let up = UpstreamCfg {
                        location: location.clone().unwrap_or_else(|| "LOCAL".into()),
                        kind,
                        addr: t.s("addr")?,
                        username: t.s("username")?,
                        password: t.s("password")?,
                        host: t.s("host")?,
                        ssh_port: t.int("port")?.map(|p| p as u16),
                        identity: t.s("identity")?,
                        bin: t.s("bin")?,
                        args: t.list("args")?,
                        source: None,
                        name,
                    };
                    t.finish()?;
                    match kind {
                        Kind::Socks5 | Kind::Http => {
                            let a = up.addr.as_deref().ok_or(format!("upstream '{}': addr is required", up.name))?;
                            split_host_port(a).ok_or(format!("upstream '{}': addr must be host:port", up.name))?;
                            if location.is_none() {
                                return Err(format!("upstream '{}': location is required", up.name));
                            }
                        }
                        Kind::Ssh => {
                            if up.host.is_none() {
                                return Err(format!("upstream '{}': host (user@server) is required for ssh", up.name));
                            }
                            if location.is_none() {
                                return Err(format!("upstream '{}': location is required", up.name));
                            }
                        }
                        Kind::Tor => {
                            match &location {
                                Some(l) if l.len() == 2 && l.chars().all(|c| c.is_ascii_alphabetic()) => {}
                                _ => return Err(format!("upstream '{}': tor needs a 2-letter country code as location (e.g. \"DE\")", up.name)),
                            }
                        }
                        Kind::Direct => {}
                    }
                    if cfg.upstreams.iter().any(|u| u.name == up.name) {
                        return Err(format!("duplicate upstream name '{}'", up.name));
                    }
                    cfg.upstreams.push(up);
                }
                "source" => {
                    let name = t.s("name")?.ok_or("[[source]] needs a name")?;
                    let protocol = match t.s("protocol")?.as_deref().unwrap_or("socks5") {
                        "socks5" => Kind::Socks5,
                        "http" => Kind::Http,
                        p => return Err(format!("source '{name}': protocol must be socks5 or http, got '{p}'")),
                    };
                    let location = t
                        .s("location")?
                        .and_then(|l| crate::util::norm_loc(&l))
                        .ok_or(format!("source '{name}': location is required (e.g. \"US\", or \"MIX\" if the list mixes countries)"))?;
                    let url = t.s("url")?;
                    let file = t.s("file")?;
                    if url.is_some() == file.is_some() {
                        return Err(format!("source '{name}': give exactly one of url or file"));
                    }
                    let keep = t.int("keep")?.unwrap_or(5).clamp(1, 20) as usize;
                    let max_candidates = t.int("max_candidates")?.unwrap_or(60).clamp(5, 500) as usize;
                    let test_timeout_ms = t.int("test_timeout_ms")?.unwrap_or(5000).clamp(500, 30_000) as u64;
                    let verify = t.s("verify")?.unwrap_or_else(|| "cloudflare".into());
                    let vt = t.s("verify_target")?.unwrap_or_else(|| "1.1.1.1:80".into());
                    let verify_target = split_host_port(&vt).ok_or(format!("source '{name}': verify_target must be host:port"))?;
                    t.finish()?;
                    for i in 1..=keep {
                        let n = format!("{name}-{i}");
                        if cfg.upstreams.iter().any(|u| u.name == n) {
                            return Err(format!("duplicate upstream/source name '{n}'"));
                        }
                        cfg.upstreams.push(UpstreamCfg::blank(&n, protocol, &location, Some("0.0.0.0:0".into()), Some(name.clone())));
                    }
                    cfg.sources.push(SourceCfg { name, location, protocol, url, file, keep, max_candidates, test_timeout_ms, verify, verify_target });
                }
                "map" => {
                    let local = t.s_or_int("local")?.ok_or("[[map]] needs local")?;
                    let target = t.s("target")?.ok_or("[[map]] needs target = \"host:port\"")?;
                    let location = t.s("location")?.and_then(|l| crate::util::norm_loc(&l));
                    t.finish()?;
                    let (host, port) = split_host_port(&target).ok_or(format!("map target '{target}' must be host:port"))?;
                    let local = if local.chars().all(|c| c.is_ascii_digit()) { format!("127.0.0.1:{local}") } else { local };
                    cfg.maps.push(MapCfg { local, host, port, location });
                }
                _ => unreachable!(),
            }
        }
        if cfg.upstreams.is_empty() {
            return Err("no [[upstream]] defined".into());
        }
        Ok(cfg)
    }
}

pub fn split_hp(s: &str) -> Option<(String, u16)> {
    split_host_port(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_example() {
        let c = Config::parse(include_str!("../config.example.toml")).unwrap();
        assert!(c.sources.len() >= 2 && c.upstreams.len() >= 3);
        assert_eq!(c.general.strategy, Strategy::Fastest);
    }

    #[test]
    fn rejects_unknown_key_and_bad_tor() {
        let e = Config::parse("[[upstream]]\nname=\"a\"\nkind=\"direct\"\nbogus=1\n").unwrap_err();
        assert!(e.contains("unknown key"), "{e}");
        let e = Config::parse("[[upstream]]\nname=\"a\"\nkind=\"tor\"\nlocation=\"Germany\"\n").unwrap_err();
        assert!(e.contains("2-letter"), "{e}");
    }

    #[test]
    fn map_and_comments() {
        let c = Config::parse(
            "[[upstream]]\nname=\"d\" # hi\nkind=\"direct\"\n[[map]]\nlocal=2222\ntarget=\"10.0.0.5:22\"\nlocation=\"de\"\n",
        )
        .unwrap();
        assert_eq!(c.maps[0].local, "127.0.0.1:2222");
        assert_eq!(c.maps[0].port, 22);
        assert_eq!(c.maps[0].location.as_deref(), Some("DE"));
    }
}
