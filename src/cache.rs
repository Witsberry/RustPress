//! The shared cache: Redis, Valkey or Memcached when `cache_url` is set (rp-config.toml or
//! $RP_CACHE_URL); files (`file://…`, the default when RustPress runs under a web server's CGI or
//! FastCGI, where several processes must share it); otherwise memory in this process.
//!
//! * Pages: the full-page cache keeps its copies here, so several servers behind a load balancer
//!   share them, and one counter (`page_gen`) invalidates them all at once.
//! * Plugins: an object cache (`wp_cache_get/set/delete` in PHP, `wp.cache` in JS), namespaced by
//!   plugin and group, values up to 1 MB, time limits up to 30 days.
//!
//! Small built-in clients (the Redis protocol, which Valkey speaks too, and Memcached's text
//! protocol; TLS through rustls). Keys are prefixed per site, so sites can share one server. If the
//! server can't be reached, the cache is skipped (pages render normally) and retried after 30 s;
//! the outage is logged once.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_millis(300);
const MAX_VALUE: usize = 1 << 20;
const MAX_TTL: u64 = 30 * 86_400;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Redis,
    Memcached,
}

struct Remote {
    kind: Kind,
    host: String,
    port: u16,
    tls: bool,
    user: String,
    password: String,
    db: u32,
    /// A Unix socket instead of host and port (`redis+unix:///path/redis.sock`): no TCP, faster,
    /// and it works on hosts that refuse local TCP.
    socket: Option<std::path::PathBuf>,
    idle: Mutex<Vec<Conn>>,
}

trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}
type Conn = BufReader<Box<dyn Stream>>;

pub struct Cache {
    remote: Option<Remote>,
    /// A folder of files (CGI/FastCGI on shared hosting, no cache server).
    files: Option<std::path::PathBuf>,
    /// Keys start with this, so sites sharing a server don't see each other's data.
    prefix: String,
    /// Unix time until which the remote is skipped after a failure.
    down_until: AtomicI64,
    last_warned: AtomicI64,
    memory: Mutex<Memory>,
}

#[derive(Default)]
struct Memory {
    map: HashMap<String, (Arc<Vec<u8>>, Option<Instant>)>,
    bytes: usize,
}
const MEMORY_ENTRIES: usize = 10_000;
const MEMORY_BYTES: usize = 64 << 20;

static CACHE: OnceLock<Cache> = OnceLock::new();

/// Set up from the configuration (once, at start).
pub fn init(url: &str, site_secret: &str) -> Result<(), String> {
    use sha2::Digest;
    let id = hex::encode(&sha2::Sha256::digest(site_secret.as_bytes())[..4]);
    if let Some(dir) = url.trim().strip_prefix("file://") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let _ = CACHE.set(Cache { remote: None, files: Some(dir), prefix: format!("rp:{id}:"), down_until: AtomicI64::new(0), last_warned: AtomicI64::new(0), memory: Mutex::new(Memory::default()) });
        return Ok(());
    }
    let remote = parse(url)?;
    let _ = CACHE.set(Cache { remote, files: None, prefix: format!("rp:{id}:"), down_until: AtomicI64::new(0), last_warned: AtomicI64::new(0), memory: Mutex::new(Memory::default()) });
    Ok(())
}

pub fn get() -> &'static Cache {
    CACHE.get_or_init(|| Cache { remote: None, files: None, prefix: "rp:".into(), down_until: AtomicI64::new(0), last_warned: AtomicI64::new(0), memory: Mutex::new(Memory::default()) })
}

/// Connect to a cache server described by `url` and check it answers (for the admin, before
/// saving it). Empty or `memory` is always fine.
pub fn test_url(url: &str) -> Result<String, String> {
    match parse(url)? {
        None => Ok("in memory".into()),
        Some(r) => {
            let c = Cache { remote: Some(r), files: None, prefix: "rp:test:".into(), down_until: AtomicI64::new(0), last_warned: AtomicI64::new(0), memory: Mutex::new(Memory::default()) };
            let out = c.ping()?;
            // A write and a read, so a read-only or full server is caught too.
            if !c.set("probe", b"ok", 10) || c.get("probe").as_deref() != Some(&b"ok"[..]) {
                return Err("connected, but storing a value failed (read-only, full, or not allowed)".into());
            }
            c.delete("probe");
            Ok(out)
        }
    }
}

/// The address without its password, for showing.
pub fn safe_url(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => match rest.rsplit_once('@') {
            Some((auth, host)) => {
                let user = auth.split_once(':').map(|(u, _)| u).unwrap_or("");
                format!("{scheme}://{}{}@{host}", user, if auth.contains(':') || !auth.is_empty() { ":••••" } else { "" })
            }
            None => url.to_string(),
        },
        None => url.to_string(),
    }
}

/// A cache server found on this machine, for Settings › Speed.
pub struct Found {
    /// "Redis", "Valkey" or "Memcached".
    pub name: &'static str,
    /// The address to use (cache_url), when it is running.
    pub url: Option<String>,
    /// What was seen: version, "needs a password", "installed, not running".
    pub status: String,
}

/// Look for Redis, Valkey and Memcached on this machine: their usual sockets (system and the
/// account's home), the usual local ports, and installed programs that aren't running.
pub fn detect() -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let mut seen_running = std::collections::HashSet::new();
    let homes = crate::ai::homes();
    let mut sockets: Vec<(Kind, std::path::PathBuf)> = Vec::new();
    for p in [
        "/var/run/redis/redis-server.sock",
        "/var/run/redis/redis.sock",
        "/run/redis/redis-server.sock",
        "/run/redis/redis.sock",
        "/tmp/redis.sock",
        "/var/run/valkey/valkey.sock",
        "/run/valkey/valkey.sock",
        "/tmp/valkey.sock",
    ] {
        sockets.push((Kind::Redis, p.into()));
    }
    for p in ["/var/run/memcached/memcached.sock", "/run/memcached/memcached.sock", "/tmp/memcached.sock"] {
        sockets.push((Kind::Memcached, p.into()));
    }
    for h in &homes {
        for f in ["redis.sock", ".redis/redis.sock", "redis/redis.sock", "valkey.sock", ".valkey/valkey.sock"] {
            sockets.push((Kind::Redis, h.join(f)));
        }
        for f in ["memcached.sock", ".memcached/memcached.sock", "memcached/memcached.sock"] {
            sockets.push((Kind::Memcached, h.join(f)));
        }
    }
    #[cfg(unix)]
    for (kind, path) in sockets {
        let is_socket = std::fs::symlink_metadata(&path).is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type()));
        if !is_socket {
            continue;
        }
        let scheme = if kind == Kind::Redis { "redis+unix" } else { "memcached+unix" };
        let Ok(u) = std::os::unix::net::UnixStream::connect(&path) else { continue };
        u.set_read_timeout(Some(std::time::Duration::from_millis(500))).ok();
        u.set_write_timeout(Some(std::time::Duration::from_millis(500))).ok();
        let (name, status) = probe(kind, BufReader::new(Box::new(u)));
        seen_running.insert(name);
        found.push(Found { name, url: Some(format!("{scheme}://{}", path.display())), status });
    }
    for (kind, port, scheme) in [(Kind::Redis, 6379u16, "redis"), (Kind::Memcached, 11211, "memcached")] {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let Ok(t) = TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300)) else { continue };
        t.set_read_timeout(Some(std::time::Duration::from_millis(500))).ok();
        t.set_write_timeout(Some(std::time::Duration::from_millis(500))).ok();
        let (name, status) = probe(kind, BufReader::new(Box::new(t)));
        seen_running.insert(name);
        let scheme = if name == "Valkey" { "valkey" } else { scheme };
        found.push(Found { name, url: Some(format!("{scheme}://127.0.0.1:{port}")), status });
    }
    for (bin, name) in [("redis-server", "Redis"), ("valkey-server", "Valkey"), ("memcached", "Memcached")] {
        if seen_running.contains(name) {
            continue;
        }
        let path = crate::ai::which(bin).or_else(|| ["/usr/sbin", "/usr/local/sbin"].iter().map(|d| format!("{d}/{bin}")).find(|p| std::path::Path::new(p).is_file()));
        if let Some(p) = path {
            found.push(Found { name, url: None, status: format!("installed ({p}) but not running, or not where RustPress can reach it") });
        }
    }
    found
}

/// Ask a server what it is: Redis or Valkey (PING, then INFO), or Memcached (version).
fn probe(kind: Kind, mut c: Conn) -> (&'static str, String) {
    if kind == Kind::Memcached {
        let _ = c.get_mut().write_all(b"version\r\n");
        return match read_line(&mut c) {
            Ok(l) if l.starts_with("VERSION") => ("Memcached", format!("running, version {}", l.trim_start_matches("VERSION").trim())),
            Ok(l) => ("Memcached", format!("answers, but not like Memcached ({l})")),
            Err(e) => ("Memcached", format!("doesn't answer ({e})")),
        };
    }
    match redis_cmd(&mut c, &[b"PING"]) {
        Ok(_) => {}
        Err(e) if e.contains("NOAUTH") || e.contains("AUTH") => return ("Redis", "running, needs a password (add it to the address: redis://:PASSWORD@…)".into()),
        Err(e) => return ("Redis", format!("doesn't answer ({e})")),
    }
    let info = match redis_cmd(&mut c, &[b"INFO", b"server"]) {
        Ok(Reply::Bulk(Some(b))) => String::from_utf8_lossy(&b).to_string(),
        _ => String::new(),
    };
    let field = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string());
    match field("valkey_version:").or_else(|| (field("server_name:").as_deref() == Some("valkey")).then(|| field("redis_version:").unwrap_or_default())) {
        Some(v) => ("Valkey", format!("running, version {v}")),
        None => ("Redis", format!("running{}", field("redis_version:").map(|v| format!(", version {v}")).unwrap_or_default())),
    }
}

fn parse(url: &str) -> Result<Option<Remote>, String> {
    let url = url.trim();
    if url.is_empty() || url == "memory" {
        return Ok(None);
    }
    let (scheme, rest) = url.split_once("://").ok_or_else(|| format!("cache_url “{url}” needs a scheme: redis://, rediss://, valkey://, valkeys:// or memcached://"))?;
    let lower = scheme.to_ascii_lowercase();
    if let Some(base) = lower.strip_suffix("+unix") {
        let kind = match base {
            "redis" | "valkey" => Kind::Redis,
            "memcached" | "memcache" => Kind::Memcached,
            other => return Err(format!("cache_url scheme “{other}+unix” isn't supported (redis+unix, valkey+unix, memcached+unix)")),
        };
        let (auth, path) = match rest.rsplit_once('@') {
            Some((a, p)) => (a, p),
            None => ("", rest),
        };
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        if !path.starts_with('/') {
            return Err("a socket cache_url needs the socket's full path, e.g. redis+unix:///var/run/redis/redis.sock".into());
        }
        let dec = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8_lossy().to_string();
        let (user, password) = match auth.split_once(':') {
            Some((u, p)) => (dec(u), dec(p)),
            None => (String::new(), dec(auth)),
        };
        let db = query.split('&').find_map(|p| p.strip_prefix("db=")).and_then(|d| d.parse().ok()).unwrap_or(0);
        return Ok(Some(Remote { kind, host: String::new(), port: 0, tls: false, user, password, db, socket: Some(dec(path).into()), idle: Mutex::new(Vec::new()) }));
    }
    let (kind, tls, port) = match lower.as_str() {
        "redis" | "valkey" => (Kind::Redis, false, 6379),
        "rediss" | "valkeys" => (Kind::Redis, true, 6379),
        "memcached" | "memcache" => (Kind::Memcached, false, 11211),
        other => return Err(format!("cache_url scheme “{other}” isn't supported (redis, rediss, valkey, valkeys, memcached)")),
    };
    let (auth, hostpart) = match rest.rsplit_once('@') {
        Some((a, h)) => (a, h),
        None => ("", rest),
    };
    let (hostport, path) = hostpart.split_once('/').unwrap_or((hostpart, ""));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || hostport.starts_with('[') => (h.trim_matches(['[', ']']).to_string(), p.parse().map_err(|_| format!("bad port in cache_url: {p}"))?),
        _ => (hostport.trim_matches(['[', ']']).to_string(), port),
    };
    if host.is_empty() {
        return Err("cache_url needs a host".into());
    }
    let dec = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8_lossy().to_string();
    let (user, password) = match auth.split_once(':') {
        Some((u, p)) => (dec(u), dec(p)),
        None => (String::new(), dec(auth)),
    };
    if kind == Kind::Memcached && !password.is_empty() {
        return Err("Memcached with a password (SASL) isn't supported; keep Memcached on a private network, or use Redis/Valkey".into());
    }
    let db = path.split('?').next().unwrap_or("").parse().unwrap_or(0);
    Ok(Some(Remote { kind, host, port, tls, user, password, db, socket: None, idle: Mutex::new(Vec::new()) }))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl Remote {
    fn connect(&self) -> Result<Conn, String> {
        #[cfg(unix)]
        if let Some(path) = &self.socket {
            let u = std::os::unix::net::UnixStream::connect(path).map_err(|e| format!("{}: {e}", path.display()))?;
            u.set_read_timeout(Some(TIMEOUT)).ok();
            u.set_write_timeout(Some(TIMEOUT)).ok();
            let mut c: Conn = BufReader::new(Box::new(u));
            self.after_connect(&mut c)?;
            return Ok(c);
        }
        let addr = (self.host.as_str(), self.port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
        let tcp = TcpStream::connect_timeout(&addr, TIMEOUT).map_err(|e| e.to_string())?;
        tcp.set_read_timeout(Some(TIMEOUT)).ok();
        tcp.set_write_timeout(Some(TIMEOUT)).ok();
        tcp.set_nodelay(true).ok();
        let stream: Box<dyn Stream> = if self.tls {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_root_certificates(roots)
                .with_no_client_auth();
            let name = rustls::pki_types::ServerName::try_from(self.host.clone()).map_err(|e| e.to_string())?;
            let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
            Box::new(rustls::StreamOwned::new(conn, tcp))
        } else {
            Box::new(tcp)
        };
        let mut c = BufReader::new(stream);
        self.after_connect(&mut c)?;
        Ok(c)
    }

    fn after_connect(&self, c: &mut Conn) -> Result<(), String> {
        if self.kind == Kind::Redis {
            if !self.password.is_empty() {
                let r = if self.user.is_empty() { redis_cmd(c, &[b"AUTH", self.password.as_bytes()]) } else { redis_cmd(c, &[b"AUTH", self.user.as_bytes(), self.password.as_bytes()]) };
                r.map_err(|e| format!("AUTH failed: {e}"))?;
            }
            if self.db > 0 {
                redis_cmd(c, &[b"SELECT", self.db.to_string().as_bytes()])?;
            }
        }
        Ok(())
    }

    /// Run `f` on a pooled connection; a connection that failed is dropped, not reused.
    fn with<T>(&self, f: impl FnOnce(&mut Conn) -> Result<T, String>) -> Result<T, String> {
        let pooled = self.idle.lock().pop();
        let mut c = match pooled {
            Some(c) => c,
            None => self.connect()?,
        };
        let r = f(&mut c);
        if r.is_ok() {
            let mut idle = self.idle.lock();
            if idle.len() < 16 {
                idle.push(c);
            }
        }
        r
    }
}

// ------------------------------------------------------------ Redis protocol (RESP2)

#[derive(Debug)]
enum Reply {
    Ok,
    Int(i64),
    Bulk(Option<Vec<u8>>),
    Array,
}

fn redis_cmd(c: &mut Conn, args: &[&[u8]]) -> Result<Reply, String> {
    let mut buf = format!("*{}\r\n", args.len()).into_bytes();
    for a in args {
        buf.extend_from_slice(format!("${}\r\n", a.len()).as_bytes());
        buf.extend_from_slice(a);
        buf.extend_from_slice(b"\r\n");
    }
    c.get_mut().write_all(&buf).map_err(|e| e.to_string())?;
    c.get_mut().flush().map_err(|e| e.to_string())?;
    read_reply(c)
}

fn read_line(c: &mut Conn) -> Result<String, String> {
    let mut line = String::new();
    c.read_line(&mut line).map_err(|e| e.to_string())?;
    if line.is_empty() {
        return Err("connection closed".into());
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

fn read_reply(c: &mut Conn) -> Result<Reply, String> {
    let line = read_line(c)?;
    let (t, rest) = line.split_at(1.min(line.len()));
    match t {
        "+" => Ok(Reply::Ok),
        "-" => Err(rest.to_string()),
        ":" => rest.parse().map(Reply::Int).map_err(|_| "bad integer".into()),
        "$" => {
            let n: i64 = rest.parse().map_err(|_| "bad length")?;
            if n < 0 {
                return Ok(Reply::Bulk(None));
            }
            if n as usize > 64 << 20 {
                return Err("reply too large".into());
            }
            let mut data = vec![0; n as usize + 2];
            c.read_exact(&mut data).map_err(|e| e.to_string())?;
            data.truncate(n as usize);
            Ok(Reply::Bulk(Some(data)))
        }
        "*" => Ok(Reply::Array),
        _ => Err(format!("unexpected reply “{line}”")),
    }
}

// ------------------------------------------------------------ Memcached text protocol

fn mc_key(k: &str) -> String {
    // At most 250 bytes, no spaces or control characters.
    if k.len() <= 200 && k.bytes().all(|b| b > 32 && b < 127) {
        k.to_string()
    } else {
        use sha2::Digest;
        format!("h:{}", hex::encode(sha2::Sha256::digest(k.as_bytes())))
    }
}

fn mc_send(c: &mut Conn, line: &str, data: Option<&[u8]>) -> Result<(), String> {
    let w = c.get_mut();
    w.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    w.write_all(b"\r\n").map_err(|e| e.to_string())?;
    if let Some(d) = data {
        w.write_all(d).map_err(|e| e.to_string())?;
        w.write_all(b"\r\n").map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())
}

fn mc_get(c: &mut Conn, key: &str) -> Result<Option<Vec<u8>>, String> {
    mc_send(c, &format!("get {key}"), None)?;
    let line = read_line(c)?;
    if line == "END" {
        return Ok(None);
    }
    let n: usize = line.strip_prefix("VALUE ").and_then(|r| r.split(' ').nth(2)).and_then(|n| n.parse().ok()).ok_or_else(|| format!("unexpected reply “{line}”"))?;
    let mut data = vec![0; n + 2];
    c.read_exact(&mut data).map_err(|e| e.to_string())?;
    data.truncate(n);
    let end = read_line(c)?;
    if end != "END" {
        return Err("unexpected reply".into());
    }
    Ok(Some(data))
}

// ------------------------------------------------------------ the cache

impl Cache {
    /// Whether other processes see the same values (files or a cache server), not this one's memory.
    pub fn shared(&self) -> bool {
        self.files.is_some() || self.remote.is_some()
    }

    /// A folder of files (CGI and FastCGI without a cache server).
    pub fn file_backed(&self) -> bool {
        self.files.is_some()
    }

    pub fn is_shared(&self) -> bool {
        self.remote.is_some() || self.files.is_some()
    }

    /// Where it is, for Site Health (no password).
    pub fn describe(&self) -> String {
        if let Some(d) = &self.files {
            return format!("files in {}", d.display());
        }
        match &self.remote {
            None => "memory (this server only)".into(),
            Some(r) if r.socket.is_some() => format!(
                "{} at socket {}{}",
                if r.kind == Kind::Redis { "Redis/Valkey" } else { "Memcached" },
                r.socket.as_ref().unwrap().display(),
                if r.db > 0 { format!(", database {}", r.db) } else { String::new() }
            ),
            Some(r) => format!(
                "{} at {}:{}{}{}",
                if r.kind == Kind::Redis { "Redis/Valkey" } else { "Memcached" },
                r.host,
                r.port,
                if r.tls { " (TLS)" } else { "" },
                if r.db > 0 { format!(", database {}", r.db) } else { String::new() }
            ),
        }
    }

    /// The remote, unless it failed in the last 30 seconds.
    fn remote(&self) -> Option<&Remote> {
        self.remote.as_ref().filter(|_| self.down_until.load(Ordering::Relaxed) <= now())
    }

    fn failed(&self, e: &str) {
        self.down_until.store(now() + 30, Ordering::Relaxed);
        let last = self.last_warned.load(Ordering::Relaxed);
        if now() - last > 300 {
            self.last_warned.store(now(), Ordering::Relaxed);
            crate::logs::warning("cache", &format!("The cache server ({}) can't be used: {e}. Pages are rendered without it; retrying in 30 s.", self.describe()));
        }
    }

    fn full(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let k = self.full(key);
        if let Some(d) = &self.files {
            return file_get(d, &k);
        }
        let Some(r) = self.remote() else {
            if self.remote.is_some() {
                return None; // down: a miss, not stale local data
            }
            let mut m = self.memory.lock();
            return match m.map.get(&k) {
                Some((v, exp)) if exp.is_none_or(|e| e > Instant::now()) => Some((**v).clone()),
                Some(_) => {
                    if let Some((v, _)) = m.map.remove(&k) {
                        m.bytes -= v.len();
                    }
                    None
                }
                None => None,
            };
        };
        let res = r.with(|c| match r.kind {
            Kind::Redis => match redis_cmd(c, &[b"GET", k.as_bytes()])? {
                Reply::Bulk(v) => Ok(v),
                other => Err(format!("unexpected reply {other:?}")),
            },
            _ => mc_get(c, &mc_key(&k)),
        });
        res.unwrap_or_else(|e| {
            self.failed(&e);
            None
        })
    }

    /// Store a value for `ttl` seconds (0: up to 30 days).
    pub fn set(&self, key: &str, value: &[u8], ttl: u64) -> bool {
        if value.len() > MAX_VALUE * 8 {
            return false;
        }
        let ttl = if ttl == 0 { MAX_TTL } else { ttl.min(MAX_TTL) };
        let k = self.full(key);
        if let Some(d) = &self.files {
            return file_set(d, &k, value, ttl);
        }
        let Some(r) = self.remote() else {
            if self.remote.is_some() {
                return false;
            }
            let mut m = self.memory.lock();
            if m.map.len() >= MEMORY_ENTRIES || m.bytes + value.len() > MEMORY_BYTES {
                // Expired first, then everything (simple and bounded).
                let now = Instant::now();
                m.map.retain(|_, (_, e)| e.is_none_or(|e| e > now));
                if m.map.len() >= MEMORY_ENTRIES || m.bytes + value.len() > MEMORY_BYTES {
                    m.map.clear();
                }
                m.bytes = m.map.values().map(|(v, _)| v.len()).sum();
            }
            if let Some((old, _)) = m.map.insert(k, (Arc::new(value.to_vec()), Some(Instant::now() + Duration::from_secs(ttl)))) {
                m.bytes -= old.len();
            }
            m.bytes += value.len();
            return true;
        };
        let res = r.with(|c| match r.kind {
            Kind::Redis => redis_cmd(c, &[b"SET", k.as_bytes(), value, b"EX", ttl.to_string().as_bytes()]).map(|_| ()),
            _ => {
                mc_send(c, &format!("set {} 0 {ttl} {}", mc_key(&k), value.len()), Some(value))?;
                let l = read_line(c)?;
                if l == "STORED" {
                    Ok(())
                } else {
                    Err(l)
                }
            }
        });
        res.map_err(|e| self.failed(&e)).is_ok()
    }

    pub fn delete(&self, key: &str) {
        let k = self.full(key);
        if let Some(d) = &self.files {
            let _ = std::fs::remove_file(file_path(d, &k));
            return;
        }
        let Some(r) = self.remote() else {
            let mut m = self.memory.lock();
            if let Some((v, _)) = m.map.remove(&k) {
                m.bytes -= v.len();
            }
            return;
        };
        let res = r.with(|c| match r.kind {
            Kind::Redis => redis_cmd(c, &[b"DEL", k.as_bytes()]).map(|_| ()),
            _ => {
                mc_send(c, &format!("delete {}", mc_key(&k)), None)?;
                read_line(c).map(|_| ())
            }
        });
        if let Err(e) = res {
            self.failed(&e);
        }
    }

    /// Add `by` to a counter (created at 0) and return the new value.
    pub fn incr(&self, key: &str, by: i64) -> Option<i64> {
        let k = self.full(key);
        if let Some(d) = &self.files {
            let _lock = FileLock::new(&d.join(".lock"));
            let cur = file_get(d, &k).and_then(|v| String::from_utf8(v).ok()).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0) + by;
            file_set(d, &k, cur.to_string().as_bytes(), MAX_TTL);
            return Some(cur);
        }
        let Some(r) = self.remote() else {
            if self.remote.is_some() {
                return None;
            }
            let cur = self.get(key).and_then(|v| String::from_utf8(v).ok()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0) + by;
            self.set(key, cur.to_string().as_bytes(), 0);
            return Some(cur);
        };
        let res = r.with(|c| match r.kind {
            Kind::Redis => match redis_cmd(c, &[b"INCRBY", k.as_bytes(), by.to_string().as_bytes()])? {
                Reply::Int(n) => Ok(n),
                other => Err(format!("unexpected reply {other:?}")),
            },
            _ => {
                let key = mc_key(&k);
                let (cmd, n) = if by >= 0 { ("incr", by) } else { ("decr", -by) };
                mc_send(c, &format!("{cmd} {key} {n}"), None)?;
                let l = read_line(c)?;
                if l == "NOT_FOUND" {
                    let v = by.max(0).to_string();
                    mc_send(c, &format!("add {key} 0 0 {}", v.len()), Some(v.as_bytes()))?;
                    let l2 = read_line(c)?;
                    if l2 == "STORED" {
                        return Ok(by.max(0));
                    }
                    // Someone else created it meanwhile.
                    mc_send(c, &format!("{cmd} {key} {n}"), None)?;
                    return read_line(c)?.parse().map_err(|_| "bad counter".to_string());
                }
                l.parse().map_err(|_| l)
            }
        });
        res.map_err(|e| self.failed(&e)).ok()
    }

    /// Add to a counter that disappears `ttl` seconds after it was created (rate limits). Atomic
    /// on every backend; None when the cache server can't be reached.
    pub fn incr_ttl(&self, key: &str, by: i64, ttl: u64) -> Option<i64> {
        let k = self.full(key);
        if let Some(d) = &self.files {
            let _lock = FileLock::new(&d.join(".lock"));
            let cur = file_get(d, &k).and_then(|v| String::from_utf8(v).ok()).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0) + by;
            // Reading (by 0) writes nothing: checks must not leave a file each (inodes on shared hosting).
            if by != 0 {
                file_set(d, &k, cur.to_string().as_bytes(), ttl);
            }
            return Some(cur);
        }
        let Some(r) = self.remote() else {
            if self.remote.is_some() {
                return None;
            }
            // Counters live apart from cached values: filling the cache with junk (which empties
            // it when full) must not reset anyone's limits.
            static COUNTERS: LazyLock<Mutex<HashMap<String, (i64, Instant)>>> = LazyLock::new(Default::default);
            const MAX_COUNTERS: usize = 100_000;
            let mut m = COUNTERS.lock();
            let now = Instant::now();
            if m.len() >= MAX_COUNTERS && !m.contains_key(&k) {
                m.retain(|_, (_, until)| *until > now);
                if m.len() >= MAX_COUNTERS {
                    return None; // full of live counters: like a cache that can't be reached
                }
            }
            let e = m.entry(k).or_insert((0, now + Duration::from_secs(ttl)));
            if e.1 <= now {
                *e = (0, now + Duration::from_secs(ttl));
            }
            e.0 += by;
            return Some(e.0);
        };
        let res = r.with(|c| match r.kind {
            Kind::Redis => {
                // Created with its lifetime first, so no counter is ever left without one.
                redis_cmd(c, &[b"SET", k.as_bytes(), b"0", b"EX", ttl.to_string().as_bytes(), b"NX"])?;
                match redis_cmd(c, &[b"INCRBY", k.as_bytes(), by.to_string().as_bytes()])? {
                    Reply::Int(n) => Ok(n),
                    other => Err(format!("unexpected reply {other:?}")),
                }
            }
            _ => {
                let key = mc_key(&k);
                // memcached counters can't go below 0: lowering one is `decr` (which stops at 0).
                if by < 0 {
                    mc_send(c, &format!("decr {key} {}", by.unsigned_abs()), None)?;
                    let l = read_line(c)?;
                    return Ok(if l == "NOT_FOUND" { 0 } else { l.parse().map_err(|_| l)? });
                }
                mc_send(c, &format!("incr {key} {}", by.max(0)), None)?;
                let l = read_line(c)?;
                if l == "NOT_FOUND" {
                    let v = by.max(0).to_string();
                    mc_send(c, &format!("add {key} 0 {ttl} {}", v.len()), Some(v.as_bytes()))?;
                    if read_line(c)? == "STORED" {
                        return Ok(by.max(0));
                    }
                    mc_send(c, &format!("incr {key} {}", by.max(0)), None)?;
                    return read_line(c)?.parse().map_err(|_| "bad counter".to_string());
                }
                l.parse().map_err(|_| l)
            }
        });
        res.map_err(|e| self.failed(&e)).ok()
    }

    /// Check the connection (Site Health, `rp cache status`).
    pub fn ping(&self) -> Result<String, String> {
        if let Some(d) = &self.files {
            return if d.is_dir() { Ok("ready".into()) } else { Err(format!("{} is missing", d.display())) };
        }
        let Some(r) = &self.remote else { return Ok("in memory".into()) };
        let started = Instant::now();
        r.with(|c| match r.kind {
            Kind::Redis => redis_cmd(c, &[b"PING"]).map(|_| ()),
            _ => {
                mc_send(c, "version", None)?;
                read_line(c).map(|_| ())
            }
        })?;
        self.down_until.store(0, Ordering::Relaxed);
        Ok(format!("reachable ({:.1} ms)", started.elapsed().as_secs_f64() * 1000.0))
    }
}

// ------------------------------------------------------------ files

/// `<dir>/ab/cdef…`: the key's SHA-256, split so no folder gets huge.
fn file_path(dir: &std::path::Path, key: &str) -> std::path::PathBuf {
    use sha2::Digest;
    let h = hex::encode(sha2::Sha256::digest(key.as_bytes()));
    dir.join(&h[..2]).join(&h[2..])
}

/// A file starts with its expiry (8 bytes, Unix seconds).
fn file_get(dir: &std::path::Path, key: &str) -> Option<Vec<u8>> {
    let p = file_path(dir, key);
    let data = std::fs::read(&p).ok()?;
    let exp = i64::from_be_bytes(data.get(..8)?.try_into().ok()?);
    if exp <= now() {
        let _ = std::fs::remove_file(&p);
        return None;
    }
    Some(data[8..].to_vec())
}

fn file_set(dir: &std::path::Path, key: &str, value: &[u8], ttl: u64) -> bool {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = file_path(dir, key);
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut data = Vec::with_capacity(8 + value.len());
    data.extend_from_slice(&(now() + ttl as i64).to_be_bytes());
    data.extend_from_slice(value);
    // Written aside and renamed, so readers in other processes never see half a file.
    let tmp = p.with_extension(format!("{}.{}.tmp", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&tmp, &data).is_ok() && std::fs::rename(&tmp, &p).is_ok()
}

/// An exclusive lock between processes (counters); released when dropped.
struct FileLock(#[allow(dead_code)] Option<std::fs::File>);

impl FileLock {
    fn new(path: &std::path::Path) -> FileLock {
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).ok();
        #[cfg(unix)]
        if let Some(f) = &f {
            use std::os::fd::AsRawFd;
            unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
        }
        FileLock(f)
    }
}

/// Remove expired cache files, then the oldest while the folder is over `max_bytes`
/// (from the daily cleanup). Returns (files removed, bytes freed).
pub fn sweep_files(max_bytes: u64) -> (usize, u64) {
    let Some(dir) = get().files.clone() else { return (0, 0) };
    let mut files: Vec<(std::path::PathBuf, std::time::SystemTime, u64)> = Vec::new();
    let (mut n, mut freed) = (0usize, 0u64);
    for sub in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(sub.path()).into_iter().flatten().flatten() {
            let p = f.path();
            let Ok(meta) = f.metadata() else { continue };
            let expired = std::fs::File::open(&p).ok().and_then(|mut fh| {
                let mut b = [0u8; 8];
                fh.read_exact(&mut b).ok()?;
                Some(i64::from_be_bytes(b) <= now())
            });
            let stale_tmp = p.extension().is_some_and(|e| e == "tmp") && meta.modified().is_ok_and(|m| m.elapsed().unwrap_or_default() > Duration::from_secs(3600));
            if expired.unwrap_or(true) || stale_tmp {
                if std::fs::remove_file(&p).is_ok() {
                    n += 1;
                    freed += meta.len();
                }
            } else {
                files.push((p, meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len()));
            }
        }
    }
    let mut total: u64 = files.iter().map(|f| f.2).sum();
    files.sort_by_key(|f| f.1);
    for (p, _, len) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= len;
            n += 1;
            freed += len;
        }
    }
    (n, freed)
}

// ------------------------------------------------------------ object cache for plugins

fn group_key(slug: &str, group: &str) -> String {
    format!("p{}:{slug}:{}", object_generation(), if group.is_empty() { "default" } else { group })
}

static OBJ_GEN: LazyLock<Mutex<(i64, Instant)>> = LazyLock::new(|| Mutex::new((0, Instant::now() - Duration::from_secs(60))));

/// Plugins' cached data, all of it: a number in every key, raised by "Clear cache" (shared
/// through the cache server and re-read at most every second, like the page generation).
fn object_generation() -> i64 {
    let c = get();
    if !c.is_shared() {
        return OBJ_GEN.lock().0;
    }
    let mut g = OBJ_GEN.lock();
    if g.1.elapsed() >= Duration::from_secs(1) {
        if let Some(v) = c.get("obj_gen").and_then(|v| String::from_utf8(v).ok()).and_then(|s| s.trim().parse().ok()) {
            g.0 = v;
        }
        g.1 = Instant::now();
    }
    g.0
}

/// Every plugin's cached data is gone (old keys expire on their own).
pub fn flush_objects() {
    let c = get();
    // A timestamp in milliseconds, never below the last one: an evicted counter can't restart at
    // 1 and bring back data cached under an old number.
    let mut g = OBJ_GEN.lock();
    let next = (chrono::Utc::now().timestamp_millis()).max(g.0 + 1);
    if c.is_shared() {
        c.set("obj_gen", next.to_string().as_bytes(), 0);
    }
    g.0 = next;
    g.1 = Instant::now();
}

/// Keys live under a version number per group, so a group can be emptied at once without
/// listing keys (which neither Redis in production nor Memcached do well).
fn versioned(slug: &str, group: &str, key: &str) -> String {
    let gk = group_key(slug, group);
    let v = get().get(&format!("{gk}:v")).and_then(|v| String::from_utf8(v).ok()).unwrap_or_else(|| "0".into());
    format!("{gk}:{v}:{key}")
}

/// A plugin's ttl in whole seconds: fractions round up (3600.0 from Python, a computed 1.5), so
/// a short life never turns into the 30-day default; missing, zero or negative is that default.
fn ttl_secs(v: &serde_json::Value) -> u64 {
    match v.as_f64() {
        Some(f) if f > 0.0 => f.ceil().min(u64::MAX as f64) as u64,
        _ => 0,
    }
}

fn valid(s: &str) -> bool {
    s.len() <= 200 && !s.chars().any(|c| c.is_control())
}

/// The host operations plugins call: cache_get, cache_set, cache_delete, cache_incr, cache_flush_group.
pub fn plugin_op(slug: &str, op: &serde_json::Value) -> serde_json::Value {
    use serde_json::json;
    let (group, key) = (op["group"].as_str().unwrap_or(""), op["key"].as_str().unwrap_or(""));
    if !valid(group) || !valid(key) {
        return json!({"error": "Cache keys and groups are at most 200 characters, without control characters."});
    }
    let c = get();
    match op["op"].as_str().unwrap_or("") {
        "cache_get" => match c.get(&versioned(slug, group, key)).and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok()) {
            Some(v) => json!({"found": true, "value": v}),
            None => json!({"found": false, "value": null}),
        },
        "cache_set" => {
            let data = op["value"].to_string();
            if data.len() > MAX_VALUE {
                return json!({"error": "Cached values are at most 1 MB."});
            }
            json!({"ok": c.set(&versioned(slug, group, key), data.as_bytes(), ttl_secs(&op["ttl"]))})
        }
        "cache_delete" => {
            c.delete(&versioned(slug, group, key));
            json!({"ok": true})
        }
        "cache_incr" => json!({"value": c.incr(&versioned(slug, group, key), op["by"].as_i64().unwrap_or(1))}),
        "cache_flush_group" => json!({"ok": c.incr(&format!("{}:v", group_key(slug, group)), 1).is_some()}),
        _ if op["op"] == "rate_limit" => rate_limit(slug, key, op),
        other => json!({"error": format!("Unknown cache operation “{other}”.")}),
    }
}

/// `{"op": "rate_limit", "key": "checkout:<user id>", "max": 5, "window": 60}`: one more use of
/// `key` in a fixed window of `window` seconds → `{allowed, count, remaining, retry_after}`.
/// When the cache server is down it allows (a limit never takes the site down).
fn rate_limit(slug: &str, key: &str, op: &serde_json::Value) -> serde_json::Value {
    use serde_json::json;
    let max = op["max"].as_i64().unwrap_or(0);
    let window = op["window"].as_u64().unwrap_or(60).clamp(1, 86_400);
    if key.is_empty() || max < 1 {
        return json!({"error": "rate_limit needs a key and max (1 or more); window in seconds (default 60)."});
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let slot = now / window;
    // Not under the object-cache generation: "Clear cache" must not reset limits.
    let k = format!("rate:{slug}:{key}:{window}:{slot}");
    let retry_after = (slot + 1) * window - now;
    match get().incr_ttl(&k, 1, window + 5) {
        Some(n) => json!({"allowed": n <= max, "count": n, "remaining": (max - n).max(0), "retry_after": if n > max { retry_after } else { 0 }}),
        None => json!({"allowed": true, "count": 0, "remaining": max, "retry_after": 0, "degraded": true}),
    }
}

// ------------------------------------------------------------ page cache generation

static PAGE_GEN: LazyLock<Mutex<(i64, Instant)>> = LazyLock::new(|| Mutex::new((0, Instant::now() - Duration::from_secs(60))));

/// The current page-cache generation. Shared through the cache server (re-read at most every
/// second, so other servers see a change within a second); local otherwise.
pub fn page_generation() -> i64 {
    let c = get();
    if !c.is_shared() {
        return PAGE_GEN.lock().0;
    }
    let mut g = PAGE_GEN.lock();
    if g.1.elapsed() >= Duration::from_secs(1) {
        if let Some(v) = c.get("page_gen").and_then(|v| String::from_utf8(v).ok()).and_then(|s| s.trim().parse().ok()) {
            g.0 = v;
        }
        g.1 = Instant::now();
    }
    g.0
}

/// Every cached page is stale.
pub fn bump_page_generation() {
    let c = get();
    let next = if c.is_shared() { c.incr("page_gen", 1) } else { None };
    let mut g = PAGE_GEN.lock();
    g.0 = next.unwrap_or(g.0 + 1);
    g.1 = Instant::now();
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_urls() {
        let r = super::parse("rediss://user:p%40ss@cache.example.com:6380/2").unwrap().unwrap();
        assert_eq!((r.host.as_str(), r.port, r.tls, r.user.as_str(), r.password.as_str(), r.db), ("cache.example.com", 6380, true, "user", "p@ss", 2));
        let r = super::parse("valkey://10.0.0.5").unwrap().unwrap();
        assert_eq!((r.port, r.tls, r.kind), (6379, false, super::Kind::Redis));
        let r = super::parse("memcached://127.0.0.1:11211").unwrap().unwrap();
        assert_eq!(r.kind, super::Kind::Memcached);
        assert!(super::parse("").unwrap().is_none());
        assert!(super::parse("ftp://x").is_err());
        assert!(super::parse("memcached://u:p@x").is_err());
    }

    #[test]
    fn file_counters_are_shared_and_reads_write_nothing() {
        use std::sync::atomic::AtomicI64;
        let dir = std::env::temp_dir().join(format!("rp-ctr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Two processes under CGI: two Cache values over one folder.
        let mk = || super::Cache {
            remote: None,
            files: Some(dir.clone()),
            prefix: "rp:t:".into(),
            down_until: AtomicI64::new(0),
            last_warned: AtomicI64::new(0),
            memory: parking_lot::Mutex::new(super::Memory::default()),
        };
        let (a, b) = (mk(), mk());
        let files = || std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().is_ok_and(|e| !e.file_name().to_string_lossy().starts_with('.'))).count();
        for i in 0..50 {
            assert_eq!(a.incr_ttl(&format!("throttle:x:{i}"), 0, 60), Some(0));
        }
        assert_eq!(files(), 0, "a read left files behind");
        a.incr_ttl("throttle:y", 1, 60);
        a.incr_ttl("throttle:y", 1, 60);
        assert_eq!(b.incr_ttl("throttle:y", 0, 60), Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_cache_round_trip() {
        let c = super::get();
        assert!(c.set("t:a", b"1", 60));
        assert_eq!(c.get("t:a").as_deref(), Some(&b"1"[..]));
        assert_eq!(c.incr("t:n", 2), Some(2));
        assert_eq!(c.incr("t:n", 3), Some(5));
        c.delete("t:a");
        assert!(c.get("t:a").is_none());
        let v = super::plugin_op("shop", &serde_json::json!({"op": "cache_set", "group": "g", "key": "k", "value": {"x": 1}}));
        assert_eq!(v["ok"], true);
        assert_eq!(super::plugin_op("shop", &serde_json::json!({"op": "cache_get", "group": "g", "key": "k"}))["value"]["x"], 1);
        super::plugin_op("shop", &serde_json::json!({"op": "cache_flush_group", "group": "g"}));
        assert_eq!(super::plugin_op("shop", &serde_json::json!({"op": "cache_get", "group": "g", "key": "k"}))["found"], false);
        // Another plugin's namespace is separate.
        assert_eq!(super::plugin_op("other", &serde_json::json!({"op": "cache_get", "group": "g", "key": "k"}))["found"], false);
    }

    #[test]
    fn plugin_ttl_over_30_days_is_kept_for_30_days() {
        // #56: a ttl over the maximum is shortened, never refused or dropped.
        let set = serde_json::json!({"op": "cache_set", "group": "ttl", "key": "long", "value": {"at": 1}, "ttl": 90 * 86_400});
        assert_eq!(super::plugin_op("ttl-test", &set)["ok"], true);
        assert_eq!(super::plugin_op("ttl-test", &serde_json::json!({"op": "cache_get", "group": "ttl", "key": "long"}))["value"]["at"], 1);
    }

    #[test]
    fn plugin_ttl_fractions_round_up() {
        use serde_json::json;
        assert_eq!((super::ttl_secs(&json!(1.5)), super::ttl_secs(&json!(3600.0)), super::ttl_secs(&json!(60))), (2, 3600, 60));
        assert_eq!((super::ttl_secs(&json!(-5)), super::ttl_secs(&json!("60")), super::ttl_secs(&serde_json::Value::Null)), (0, 0, 0));
    }

    #[test]
    fn rate_limit_counts_within_a_window() {
        let op = serde_json::json!({"op": "rate_limit", "key": "otp:7", "max": 2, "window": 3600});
        let r: Vec<_> = (0..3).map(|_| super::plugin_op("shop", &op)).collect();
        assert_eq!((r[0]["allowed"].clone(), r[1]["remaining"].clone(), r[2]["allowed"].clone()), (true.into(), 0.into(), false.into()));
        assert!(r[2]["retry_after"].as_u64().unwrap() > 0);
        // Per plugin and per key.
        assert_eq!(super::plugin_op("other", &op)["allowed"], true);
        assert!(super::plugin_op("shop", &serde_json::json!({"op": "rate_limit", "key": "otp:7"}))["error"].is_string());
        assert_eq!(super::get().incr_ttl("t:ttl", 4, 60), Some(4));
    }
}

#[cfg(test)]
mod detect_tests {
    /// Prints what this machine has (a Redis on /tmp/redis.sock is found when one runs there).
    #[test]
    fn detects_local_socket() {
        for f in super::detect() {
            eprintln!("FOUND {} | {} | {:?}", f.name, f.status, f.url);
        }
        assert!(super::parse("redis+unix:///tmp/redis.sock?db=2").unwrap().unwrap().socket.is_some());
        assert!(super::parse("memcached+unix://relative.sock").is_err());
    }
}
