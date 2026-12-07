//! Database layer (the counterpart of wpdb) with three backends behind one small API:
//!
//! * SQLite (built in; the default — a single file, nothing to install)
//! * MySQL and MariaDB (WordPress's own table layout, DATETIME columns and all)
//! * PostgreSQL
//!
//! Queries are written once with `{posts}`-style table placeholders and `?` / `?N` parameters;
//! they are translated to each backend's placeholder style. Values cross the boundary as `Val`.

use parking_lot::Mutex;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
}

impl From<i64> for Val {
    fn from(v: i64) -> Val {
        Val::Int(v)
    }
}
impl From<i32> for Val {
    fn from(v: i32) -> Val {
        Val::Int(v as i64)
    }
}
impl From<u32> for Val {
    fn from(v: u32) -> Val {
        Val::Int(v as i64)
    }
}
impl From<usize> for Val {
    fn from(v: usize) -> Val {
        Val::Int(v as i64)
    }
}
impl From<bool> for Val {
    fn from(v: bool) -> Val {
        Val::Int(v as i64)
    }
}
impl From<f64> for Val {
    fn from(v: f64) -> Val {
        Val::Real(v)
    }
}
impl From<&str> for Val {
    fn from(v: &str) -> Val {
        Val::Text(v.to_string())
    }
}
impl From<String> for Val {
    fn from(v: String) -> Val {
        Val::Text(v)
    }
}
impl From<&String> for Val {
    fn from(v: &String) -> Val {
        Val::Text(v.clone())
    }
}
impl<T: Into<Val>> From<Option<T>> for Val {
    fn from(v: Option<T>) -> Val {
        v.map(Into::into).unwrap_or(Val::Null)
    }
}

/// Anything that can be a query parameter (borrowed, so values are not moved).
pub trait ToVal {
    fn to_val(&self) -> Val;
}
macro_rules! to_val_via_from {
    ($($t:ty),*) => { $(impl ToVal for $t { fn to_val(&self) -> Val { Val::from(self.clone()) } })* };
}
to_val_via_from!(i64, i32, u32, usize, bool, f64, String);
impl ToVal for str {
    fn to_val(&self) -> Val {
        Val::Text(self.to_string())
    }
}
impl ToVal for Val {
    fn to_val(&self) -> Val {
        self.clone()
    }
}
impl<T: ToVal + ?Sized> ToVal for &T {
    fn to_val(&self) -> Val {
        (**self).to_val()
    }
}
impl<T: ToVal> ToVal for Option<T> {
    fn to_val(&self) -> Val {
        self.as_ref().map(|v| v.to_val()).unwrap_or(Val::Null)
    }
}

/// `params![a, b]` → `Vec<Val>`.
#[macro_export]
macro_rules! params {
    () => { Vec::<$crate::db::Val>::new() };
    ($($x:expr),+ $(,)?) => { vec![$($crate::db::ToVal::to_val(&$x)),+] };
}
pub use crate::params;

/// One result row; columns are read by position.
#[derive(Clone, Debug)]
pub struct Row(pub Vec<Val>);

impl Row {
    pub fn i64(&self, i: usize) -> i64 {
        match self.0.get(i) {
            Some(Val::Int(v)) => *v,
            Some(Val::Real(v)) => *v as i64,
            Some(Val::Text(s)) => s.trim().parse().unwrap_or(0),
            _ => 0,
        }
    }
    pub fn str(&self, i: usize) -> String {
        self.opt_str(i).unwrap_or_default()
    }
    pub fn opt_str(&self, i: usize) -> Option<String> {
        match self.0.get(i) {
            Some(Val::Text(s)) => Some(s.clone()),
            Some(Val::Int(v)) => Some(v.to_string()),
            Some(Val::Real(v)) => Some(v.to_string()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Mysql,
    Postgres,
}

/// Open SQLite connections: kept and reused. When all are busy a request waits briefly for one
/// rather than opening (and closing) a new one, which costs far more than the query under load.
#[derive(Default)]
struct SqlitePool {
    idle: Vec<rusqlite::Connection>,
    open: usize,
}

const SQLITE_CONNS: usize = 16;

enum Backend {
    Sqlite { path: PathBuf, read_only: bool, pool: Mutex<SqlitePool>, freed: parking_lot::Condvar },
    Mysql(mysql::Pool),
    Postgres { url: String, tls: tokio_postgres_rustls::MakeRustlsConnect, pool: Mutex<PgPool>, freed: parking_lot::Condvar },
}

/// PostgreSQL connections: kept ones, and how many are open (kept or in use), at most PG_CONNS.
struct PgPool {
    idle: Vec<PgConn>,
    open: usize,
}

/// Open PostgreSQL connections at most (the server allows 100 by default); a request beyond
/// waits for one to be given back instead of opening, preparing and closing one of its own.
const PG_CONNS: usize = 32;

/// The connection a transaction runs on: every statement on this thread uses it until commit.
enum Pin {
    Sqlite(rusqlite::Connection),
    Mysql(mysql::PooledConn),
    Pg(PgConn),
}

thread_local! {
    static PIN: std::cell::RefCell<Option<Pin>> = const { std::cell::RefCell::new(None) };
}

/// A MySQL connection: this thread's transaction's, or one from the pool.
struct MyConn(Option<mysql::PooledConn>, bool);

thread_local! {
    /// MySQL named locks taken in the running transaction, released after it ends.
    static MYSQL_LOCKS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl std::ops::Deref for MyConn {
    type Target = mysql::PooledConn;
    fn deref(&self) -> &mysql::PooledConn {
        self.0.as_ref().expect("connection")
    }
}

impl std::ops::DerefMut for MyConn {
    fn deref_mut(&mut self) -> &mut mysql::PooledConn {
        self.0.as_mut().expect("connection")
    }
}

impl Drop for MyConn {
    fn drop(&mut self) {
        if self.1 {
            if let Some(c) = self.0.take() {
                PIN.with(|p| *p.borrow_mut() = Some(Pin::Mysql(c)));
            }
        }
    }
}

thread_local! {
    /// Queries and time spent in the database during the current request (for Server-Timing).
    static STATS: std::cell::Cell<(u32, std::time::Duration)> = const { std::cell::Cell::new((0, std::time::Duration::ZERO)) };
}

struct QueryTimer(std::time::Instant, Option<String>);

impl QueryTimer {
    fn start() -> Self {
        QueryTimer(std::time::Instant::now(), None)
    }
    /// The same, printing the statement and its time when it's done (RP_LOG_QUERIES=1).
    fn logged(q: &str) -> Self {
        QueryTimer(std::time::Instant::now(), log_queries().then(|| q.split_whitespace().collect::<Vec<_>>().join(" ")))
    }
}

/// RP_LOG_QUERIES=1 prints every query with its time (to standard error), for finding slow and
/// repeated queries; the Server-Timing header has the totals.
fn log_queries() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RP_LOG_QUERIES").is_some_and(|v| v == "1"))
}

impl Drop for QueryTimer {
    fn drop(&mut self) {
        let took = self.0.elapsed();
        if let Some(q) = &self.1 {
            eprintln!("[query {:.3} ms] {q}", took.as_secs_f64() * 1000.0);
        }
        STATS.with(|s| {
            let (n, d) = s.get();
            s.set((n + 1, d + took));
        });
    }
}

/// Reset and read this thread's query statistics (one request runs on one thread).
pub fn take_stats() -> (u32, std::time::Duration) {
    STATS.with(|s| s.replace((0, std::time::Duration::ZERO)))
}

pub struct Db {
    backend: Backend,
    pub dialect: Dialect,
    pub prefix: String,
    /// What the admin's "Site Health" shows (no password).
    pub description: String,
    /// Read-only ("shadow") mode: the connection itself refuses writes (SQLite opened read-only,
    /// MySQL sessions and Postgres transactions read-only); writes also stop here, before the
    /// database, so they fail quietly with an error.
    pub read_only: bool,
}

static MYSQL_INDEXES: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, bool>>> = std::sync::LazyLock::new(Default::default);
static SEARCH_INDEX: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, (bool, std::time::Instant)>>> = std::sync::LazyLock::new(Default::default);

/// A PostgreSQL connection with its prepared statements: `query(&str)` prepares the statement in
/// a round trip of its own before running it, so a statement used again is kept (per connection,
/// at most 256) and only run.
pub struct PgConn {
    client: postgres::Client,
    statements: std::collections::HashMap<String, postgres::Statement>,
}

impl From<postgres::Client> for PgConn {
    fn from(mut client: postgres::Client) -> Self {
        // Dates as text in one form whatever the server's settings ('2026-03-04 10:00:00'), so
        // plugins' DATE()/YEAR() on native timestamp columns read the same as everywhere else.
        // Once per new connection.
        let _ = client.batch_execute("SET DateStyle TO ISO, YMD");
        PgConn { client, statements: std::collections::HashMap::new() }
    }
}

impl std::ops::Deref for PgConn {
    type Target = postgres::Client;
    fn deref(&self) -> &postgres::Client {
        &self.client
    }
}

impl std::ops::DerefMut for PgConn {
    fn deref_mut(&mut self) -> &mut postgres::Client {
        &mut self.client
    }
}

impl PgConn {
    /// Run `f` with `sql` prepared (kept for next time). A table changed since it was prepared
    /// ("cached plan must not change result type"): every kept statement goes, and it runs once
    /// more freshly prepared.
    fn cached<T>(&mut self, sql: &str, f: impl Fn(&mut postgres::Client, &postgres::Statement) -> Result<T, postgres::Error>) -> Result<T, postgres::Error> {
        let st = self.prepared(sql)?;
        match f(&mut self.client, &st) {
            Err(e) if e.code() == Some(&postgres::error::SqlState::FEATURE_NOT_SUPPORTED) && !self.client.is_closed() => {
                self.statements.clear();
                let st = self.prepared(sql)?;
                f(&mut self.client, &st)
            }
            r => r,
        }
    }

    fn prepared(&mut self, sql: &str) -> Result<postgres::Statement, postgres::Error> {
        if let Some(st) = self.statements.get(sql) {
            return Ok(st.clone());
        }
        let st = self.client.prepare(sql)?;
        if self.statements.len() >= 256 {
            self.statements.clear();
        }
        self.statements.insert(sql.to_string(), st.clone());
        Ok(st)
    }
}

/// The error every write gets in read-only mode.
pub const READ_ONLY_ERROR: &str = "The site is in read-only mode: nothing can be saved.";

/// Statements run on every new MySQL/MariaDB connection. Read-only mode adds
/// `SET SESSION TRANSACTION READ ONLY`, so the server itself refuses writes on it.
/// Connections go back to the pool as they are, not reset: a reset costs a round trip on every
/// query and throws away the connection's prepared statements, so each query was prepared again.
/// Nothing changes a session's state after it starts (plugin SQL is limited to SELECT, INSERT,
/// UPDATE, DELETE and CREATE TABLE; transactions always end with COMMIT or ROLLBACK), and the
/// settings from `mysql_init` (read-only mode included) stay. `reset_connection=true` in the
/// URL keeps the reset.
///
/// The driver's own pool keeps 10 connections open from the start (up to 100). Here connections
/// open as they're needed, up to 32 (a CLI command or CGI request uses one). The driver still
/// checks each one before handing it out, so one the server closed is replaced. `pool_min` and
/// `pool_max` in the URL still decide.
fn mysql_pool_opts(url: &str) -> mysql::PoolOpts {
    let mut opts = mysql::Opts::from_url(url).map(|o| o.get_pool_opts().clone()).unwrap_or_default();
    if !url.contains("reset_connection=") {
        opts = opts.with_reset_connection(false);
    }
    if !url.contains("pool_min=") && !url.contains("pool_max=") {
        opts = opts.with_constraints(mysql::PoolConstraints::new(0, 32).expect("0 <= 32"));
    }
    opts
}

fn mysql_init(read_only: bool) -> Vec<&'static str> {
    // A relaxed SQL mode, like WordPress's (wpdb::set_sql_mode), without backslash escapes in
    // string literals: SQL's standard quoting ('' for '), so text can never break out of its
    // quotes. The core binds every value as a parameter.
    let mut v = vec!["SET SESSION sql_mode = 'NO_BACKSLASH_ESCAPES'", "SET NAMES utf8mb4"];
    if read_only {
        v.push("SET SESSION TRANSACTION READ ONLY");
    }
    v
}

/// The Postgres URL with `default_transaction_read_only=on` in its connection options, so every
/// connection (the first and the ones opened later) starts read-only on the server's side.
fn pg_read_only_url(url: &str) -> String {
    const OPT: &str = "-c%20default_transaction_read_only%3Don";
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut found = false;
    let mut kept: Vec<String> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.strip_prefix("options=") {
            Some(v) => {
                found = true;
                format!("options={OPT}%20{v}")
            }
            None => p.to_string(),
        })
        .collect();
    if !found {
        kept.push(format!("options={OPT}"));
    }
    format!("{base}?{}", kept.join("&"))
}

/// MySQL/MariaDB over TLS from the usual URL spellings: `sslmode=require`, `ssl-mode=REQUIRED`,
/// `ssl=true` (encrypted; the certificate isn't checked, as managed databases often use their own
/// authority) or `sslmode=verify-full` / `ssl-mode=VERIFY_IDENTITY` (checked against public roots,
/// or `sslrootcert` / `ssl-ca`). The driver's own parameters still work too.
fn mysql_tls(url: &str) -> (String, Option<mysql::SslOpts>) {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let (mut mode, mut ca) = (None::<String>, None::<String>);
    let mut kept = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = percent_encoding::percent_decode_str(v).decode_utf8_lossy().to_string();
        match k.to_ascii_lowercase().replace('-', "_").as_str() {
            "sslmode" | "ssl_mode" => mode = Some(v.to_ascii_lowercase().replace('_', "-")),
            "ssl" | "tls" if v == "true" || v == "1" => mode = Some("require".into()),
            "sslrootcert" | "ssl_ca" => ca = Some(v),
            _ => kept.push(pair.to_string()),
        }
    }
    let url = if kept.is_empty() { base.to_string() } else { format!("{base}?{}", kept.join("&")) };
    let ssl = match mode.as_deref() {
        Some("require" | "required" | "prefer" | "preferred") => Some(mysql::SslOpts::default().with_danger_accept_invalid_certs(true).with_danger_skip_domain_validation(true)),
        Some("verify-ca") => Some(mysql::SslOpts::default().with_root_cert_path(ca.map(std::path::PathBuf::from)).with_danger_skip_domain_validation(true)),
        Some("verify-full" | "verify-identity") => Some(mysql::SslOpts::default().with_root_cert_path(ca.map(std::path::PathBuf::from))),
        _ => None,
    };
    (url, ssl)
}

/// PostgreSQL over TLS, reading `sslmode` like libpq: `disable`, `prefer` (the default: TLS when
/// the server offers it), `require` (TLS, the certificate isn't checked: managed databases often use
/// their own authority), `verify-ca` / `verify-full` (checked against public roots, or the
/// `sslrootcert=/path/ca.pem` file). Returns the URL for the driver and the TLS connector.
/// The URL through the local server's Unix socket, when the URL names this machine (localhost,
/// 127.0.0.1, ::1), doesn't require TLS, and the socket exists. `RP_DB_TCP=1` keeps TCP.
fn pg_local_socket(url: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    if std::env::var("RP_DB_TCP").is_ok_and(|v| v == "1") {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (user, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (format!("{u}@"), h),
        None => (String::new(), authority),
    };
    let (host, port) = if let Some(h) = hostport.strip_prefix('[') {
        let (h, after) = h.split_once(']')?;
        (h, after.strip_prefix(':').unwrap_or(""))
    } else {
        hostport.split_once(':').unwrap_or((hostport, ""))
    };
    if !matches!(host, "localhost" | "127.0.0.1" | "::1") {
        return None;
    }
    let query = tail.split_once('?').map(|(_, q)| q).unwrap_or("");
    if query.split('&').any(|p| p.starts_with("sslmode=") && !matches!(p, "sslmode=disable" | "sslmode=prefer" | "sslmode=allow")) || query.split('&').any(|p| p.starts_with("host=")) {
        return None;
    }
    let port = if port.is_empty() { "5432" } else { port };
    let dir = ["/var/run/postgresql", "/run/postgresql", "/tmp"].into_iter().find(|d| exists(&format!("{d}/.s.PGSQL.{port}")))?;
    Some(format!("{scheme}://{user}{}:{port}{tail}", dir.replace('/', "%2F")))
}

fn pg_tls(url: &str) -> Result<(String, tokio_postgres_rustls::MakeRustlsConnect), String> {
    use std::sync::Arc;
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let (mut verify, mut rootcert) = (false, None);
    let mut kept = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "sslrootcert" => rootcert = Some(percent_encoding::percent_decode_str(v).decode_utf8_lossy().to_string()),
            "sslmode" if v == "verify-ca" || v == "verify-full" => {
                verify = true;
                kept.push("sslmode=require".to_string());
            }
            _ => kept.push(pair.to_string()),
        }
    }
    let url = if kept.is_empty() { base.to_string() } else { format!("{base}?{}", kept.join("&")) };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
    let config = if verify {
        let mut roots = rustls::RootCertStore::empty();
        match &rootcert {
            Some(path) => {
                use rustls::pki_types::pem::PemObject;
                for cert in rustls::pki_types::CertificateDer::pem_file_iter(path).map_err(|e| format!("sslrootcert {path}: {e}"))? {
                    roots.add(cert.map_err(|e| format!("sslrootcert {path}: {e}"))?).map_err(|e| format!("sslrootcert {path}: {e}"))?;
                }
            }
            None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
        }
        builder.with_root_certificates(roots).with_no_client_auth()
    } else {
        builder.dangerous().with_custom_certificate_verifier(Arc::new(EncryptOnly(provider))).with_no_client_auth()
    };
    Ok((url, tokio_postgres_rustls::MakeRustlsConnect::new(config)))
}

/// `sslmode=require`: the connection is encrypted and the handshake signed, but whose
/// certificate it is isn't checked (as libpq does; use verify-full to check it).
#[derive(Debug)]
struct EncryptOnly(std::sync::Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for EncryptOnly {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// SQLite opened read-only: the library refuses every write on the connection
/// (`SQLITE_OPEN_READ_ONLY`; the file is never created).
fn sqlite_read_only_flags() -> rusqlite::OpenFlags {
    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
}

/// "update posts", "insert postmeta": what a write did, for the page cache's log.
fn change_reason(q: &str) -> String {
    let verb = q.split_whitespace().next().unwrap_or("write").to_ascii_lowercase();
    let table = q.split('{').nth(1).and_then(|r| r.split('}').next()).unwrap_or("?");
    // The meta key, when it's a literal in the statement, says who wrote it.
    let key =
        q.split("meta_key=").nth(1).or_else(|| q.split("meta_key = ").nth(1)).and_then(|r| r.strip_prefix('\'')).and_then(|r| r.split('\'').next()).map(|k| format!(" ({k})")).unwrap_or_default();
    format!("{verb} {table}{key}")
}

pub const TABLES: &[&str] =
    &["posts", "postmeta", "users", "usermeta", "terms", "term_taxonomy", "term_relationships", "termmeta", "comments", "commentmeta", "options", "links", "job_queue", "rp_redirects"];

/// Auto-increment key of each table (Postgres needs it for RETURNING).
fn primary_key(table: &str) -> Option<&'static str> {
    Some(match table {
        "posts" | "users" => "ID",
        "postmeta" | "termmeta" | "commentmeta" => "meta_id",
        "usermeta" => "umeta_id",
        "terms" => "term_id",
        "term_taxonomy" => "term_taxonomy_id",
        "comments" => "comment_ID",
        "options" => "option_id",
        "links" => "link_id",
        "job_queue" | "rp_redirects" => "id",
        _ => return None,
    })
}

impl Db {
    /// Open a database from a URL: `sqlite://path`, `mysql://…`, `mariadb://…`, `postgres://…`.
    /// A plain path means SQLite.
    pub fn open(url: &str, root: &std::path::Path, prefix: &str) -> Result<Db, String> {
        Self::open_with(url, root, prefix, false)
    }

    /// `open`, read-only at the connection level when `read_only` (see `Db::read_only`).
    pub fn open_with(url: &str, root: &std::path::Path, prefix: &str, read_only: bool) -> Result<Db, String> {
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("mysql://") || lower.starts_with("mariadb://") {
            let url = format!("mysql://{}", url.split_once("://").unwrap().1);
            let (url, ssl) = mysql_tls(&url);
            let opts = mysql::Opts::from_url(&url).map_err(|e| format!("database URL: {e}"))?;
            let host = opts.get_ip_or_hostname().to_string();
            let name = opts.get_db_name().unwrap_or("").to_string();
            let mut builder = mysql::OptsBuilder::from_opts(opts);
            if let Some(ssl) = ssl {
                builder = builder.ssl_opts(ssl);
            }
            // CLIENT_FOUND_ROWS: an UPDATE counts the rows it matched, as SQLite and PostgreSQL do,
            // not only those whose value changed (so `expect: 1` holds when the value was the same).
            let builder = builder.init(mysql_init(read_only)).pool_opts(mysql_pool_opts(&url)).additional_capabilities(mysql::consts::CapabilityFlags::CLIENT_FOUND_ROWS);
            let pool = mysql::Pool::new(builder).map_err(|e| format!("could not connect to MySQL/MariaDB: {e}"))?;
            let kind = if lower.starts_with("mariadb") { "MariaDB" } else { "MySQL" };
            return Ok(Db {
                backend: Backend::Mysql(pool),
                dialect: Dialect::Mysql,
                prefix: prefix.into(),
                description: format!("{kind} at {host}, database {name}{}", if read_only { " (read-only)" } else { "" }),
                read_only,
            });
        }
        if lower.starts_with("postgres://") || lower.starts_with("postgresql://") {
            let url = if read_only { pg_read_only_url(url) } else { url.to_string() };
            let (url, tls) = pg_tls(&url)?;
            // A server on this machine: its Unix socket skips TCP for every query. Socket and TCP
            // sign-ins can differ (peer vs password), so the address as given is the fallback.
            let socket = pg_local_socket(&url, |p| std::path::Path::new(p).exists()).and_then(|u| postgres::Client::connect(&u, tls.clone()).ok().map(|c| (u, c)));
            let (url, client) = match socket {
                Some(found) => found,
                None => {
                    let c = postgres::Client::connect(&url, tls.clone()).map_err(|e| format!("could not connect to PostgreSQL: {e}"))?;
                    (url, c)
                }
            };
            let cfg: postgres::Config = url.parse().map_err(|e| format!("database URL: {e}"))?;
            let host = cfg.get_hosts().first().map(|h| format!("{h:?}")).unwrap_or_default();
            return Ok(Db {
                backend: Backend::Postgres { url, tls, pool: Mutex::new(PgPool { idle: vec![client.into()], open: 1 }), freed: parking_lot::Condvar::new() },
                dialect: Dialect::Postgres,
                prefix: prefix.into(),
                description: format!("PostgreSQL at {host}, database {}{}", cfg.get_dbname().unwrap_or(""), if read_only { " (read-only)" } else { "" }),
                read_only,
            });
        }
        // SQLite's memory statistics take one process-wide lock on every allocation, which makes
        // concurrent requests queue behind each other; nothing here reads them. Must run before
        // SQLite starts (a later call is refused, harmlessly).
        static NO_MEMSTATUS: std::sync::Once = std::sync::Once::new();
        NO_MEMSTATUS.call_once(|| unsafe {
            rusqlite::ffi::sqlite3_config(rusqlite::ffi::SQLITE_CONFIG_MEMSTATUS, 0 as std::os::raw::c_int);
        });
        let rel = url.strip_prefix("sqlite://").unwrap_or(url);
        let path = if std::path::Path::new(rel).is_absolute() { PathBuf::from(rel) } else { root.join(rel) };
        if read_only {
            if !path.is_file() {
                return Err(format!("read-only mode: there is no database file at {}", path.display()));
            }
        } else if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let db = Db {
            description: format!("SQLite file {}{}", path.display(), if read_only { " (read-only)" } else { "" }),
            backend: Backend::Sqlite { path, read_only, pool: Mutex::new(SqlitePool::default()), freed: parking_lot::Condvar::new() },
            dialect: Dialect::Sqlite,
            prefix: prefix.into(),
            read_only,
        };
        if read_only {
            // Opened now, so a file SQLite can't read stops the start with a clear message.
            db.with_sqlite(|c| c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(())).map_err(|e| format!("read-only mode: {e}")))?;
        } else {
            db.with_sqlite(|c| c.pragma_update(None, "journal_mode", "WAL").map_err(|e| e.to_string()))?;
        }
        Ok(db)
    }

    /// Check the connection works (the setup wizard's "test" before saving the config).
    pub fn ping(&self) -> Result<(), String> {
        match &self.backend {
            Backend::Sqlite { .. } => self.with_sqlite(|c| c.query_row("SELECT 1", [], |_| Ok(())).map_err(|e| e.to_string())),
            Backend::Mysql(pool) => {
                use mysql::prelude::Queryable;
                pool.get_conn().and_then(|mut c| c.query_drop("SELECT 1")).map_err(|e| e.to_string())
            }
            Backend::Postgres { .. } => self.with_pg(|c| c.simple_query("SELECT 1").map(|_| ()).map_err(|e| e.to_string())),
        }
    }

    fn my_conn(pool: &mysql::Pool) -> Result<MyConn, String> {
        if let Some(Pin::Mysql(c)) = PIN.with(|p| p.borrow_mut().take_if(|x| matches!(x, Pin::Mysql(_)))) {
            return Ok(MyConn(Some(c), true));
        }
        // The driver checks each pooled connection before handing it out and replaces one the
        // server closed (wait_timeout, a restart, a proxy).
        let c = pool.get_conn().map_err(|e| e.to_string())?;
        Ok(MyConn(Some(c), false))
    }

    /// Run `f` in one database transaction: every statement on this thread inside it uses the
    /// same connection; commit if it returns Ok, roll back on Err. Nested calls join the outer one.
    pub fn transaction<T>(&self, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        if self.read_only {
            return Err(READ_ONLY_ERROR.into());
        }
        if PIN.with(|p| p.borrow().is_some()) {
            return f();
        }
        let pin = match &self.backend {
            Backend::Sqlite { .. } => {
                let c = self.sqlite_take()?;
                // IMMEDIATE: take the write lock now, so two transactions can't both read then write.
                if let Err(e) = c.execute_batch("BEGIN IMMEDIATE") {
                    self.sqlite_put(c);
                    return Err(e.to_string());
                }
                Pin::Sqlite(c)
            }
            Backend::Mysql(pool) => {
                use mysql::prelude::Queryable;
                let mut c = Self::my_conn(pool)?.0.take().ok_or("no connection")?;
                c.query_drop("START TRANSACTION").map_err(|e| e.to_string())?;
                Pin::Mysql(c)
            }
            Backend::Postgres { .. } => {
                let mut c = self.pg_take()?;
                if let Err(e) = c.batch_execute("BEGIN") {
                    self.pg_put(c);
                    return Err(e.to_string());
                }
                Pin::Pg(c)
            }
        };
        PIN.with(|p| *p.borrow_mut() = Some(pin));
        let generation = crate::cache::page_generation();
        // A panic inside still ends the transaction (rolled back) and frees the connection.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("the transaction's work failed unexpectedly".into()));
        let pin = PIN.with(|p| p.borrow_mut().take());
        let end = if r.is_ok() { "COMMIT" } else { "ROLLBACK" };
        let done: Result<(), String> = match pin {
            Some(Pin::Sqlite(c)) => {
                let res = c.execute_batch(end).map_err(|e| e.to_string());
                if res.is_err() {
                    let _ = c.execute_batch("ROLLBACK");
                }
                self.sqlite_put(c);
                res
            }
            Some(Pin::Mysql(mut c)) => {
                use mysql::prelude::Queryable;
                let res = c.query_drop(end).map_err(|e| e.to_string());
                if res.is_err() {
                    let _ = c.query_drop("ROLLBACK");
                }
                // Named locks taken inside (add_meta's run-once lock) end with the transaction,
                // on the connection that took them.
                for name in MYSQL_LOCKS.with(|l| std::mem::take(&mut *l.borrow_mut())) {
                    let _ = c.exec_drop("DO RELEASE_LOCK(?)", (name,));
                }
                res
            }
            Some(Pin::Pg(mut c)) => {
                let res = c.batch_execute(end).map_err(|e| e.to_string());
                if res.is_err() {
                    let _ = c.batch_execute("ROLLBACK");
                }
                self.pg_put(c);
                res
            }
            None => Err("the transaction's connection was lost".into()),
        };
        crate::reqcache::invalidate();
        // Writes inside marked content changed before other connections could see them; mark it
        // again now they can, so nothing built from the old rows meanwhile is served.
        if crate::cache::page_generation() != generation {
            crate::pagecache::content_changed_by("transaction committed");
        }
        match (r, done) {
            (Ok(v), Ok(())) => Ok(v),
            (Ok(_), Err(e)) => Err(format!("The transaction couldn't be committed (nothing was saved): {e}")),
            (Err(e), _) => Err(e),
        }
    }

    fn with_sqlite<T>(&self, f: impl FnOnce(&rusqlite::Connection) -> Result<T, String>) -> Result<T, String> {
        if !matches!(self.backend, Backend::Sqlite { .. }) {
            return Err("not sqlite".into());
        }
        if let Some(Pin::Sqlite(c)) = PIN.with(|p| p.borrow_mut().take_if(|x| matches!(x, Pin::Sqlite(_)))) {
            let r = f(&c);
            PIN.with(|p| *p.borrow_mut() = Some(Pin::Sqlite(c)));
            return r;
        }
        // Returned to the pool even if `f` panics (the count of open connections stays right).
        struct Lease<'a>(&'a Db, Option<rusqlite::Connection>);
        impl Drop for Lease<'_> {
            fn drop(&mut self) {
                if let Some(c) = self.1.take() {
                    self.0.sqlite_put(c);
                }
            }
        }
        let lease = Lease(self, Some(self.sqlite_take()?));
        f(lease.1.as_ref().expect("connection"))
    }

    /// An idle SQLite connection, else a new one while fewer than SQLITE_CONNS are open, else the
    /// next one freed. After a short wait it opens an extra one anyway, so a caller that already
    /// holds a connection and needs another can't stall the site.
    fn sqlite_take(&self) -> Result<rusqlite::Connection, String> {
        let Backend::Sqlite { path, read_only, pool, freed } = &self.backend else { return Err("not sqlite".into()) };
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        let mut p = pool.lock();
        loop {
            if let Some(c) = p.idle.pop() {
                return Ok(c);
            }
            if p.open < SQLITE_CONNS {
                break;
            }
            if freed.wait_until(&mut p, deadline).timed_out() {
                if let Some(c) = p.idle.pop() {
                    return Ok(c);
                }
                break;
            }
        }
        p.open += 1;
        drop(p);
        let c = if *read_only { rusqlite::Connection::open_with_flags(path, sqlite_read_only_flags()) } else { rusqlite::Connection::open(path) };
        let c = c.map_err(|e| {
            pool.lock().open -= 1;
            e.to_string()
        })?;
        c.busy_timeout(std::time::Duration::from_secs(10)).ok();
        c.set_prepared_statement_cache_capacity(128);
        // Plans don't depend on the values bound. Otherwise a statement whose plan looked at one
        // (`LIMIT ?`, `LIKE ?`, any `=?` once ANALYZE has gathered samples) is marked stale when
        // its parameters are cleared on its way back to the cache, and compiled again on every
        // use: on a page that was about a fifth of the processor time.
        c.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, true).ok();
        // SQLite's LOWER (and LIKE) fold only A-Z: a search for "émile" missed "Émile", which
        // MySQL's and Postgres's collations find. Searches lower both sides, so LOWER folding all
        // of Unicode makes them agree. No index is built on LOWER(), so none goes stale.
        c.create_scalar_function("lower", 1, rusqlite::functions::FunctionFlags::SQLITE_UTF8 | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC, |ctx| {
            Ok(match ctx.get_raw(0) {
                rusqlite::types::ValueRef::Text(t) => match std::str::from_utf8(t) {
                    Ok(s) if s.is_ascii() => rusqlite::types::Value::Text(s.to_ascii_lowercase()),
                    Ok(s) => rusqlite::types::Value::Text(s.to_lowercase()),
                    Err(_) => rusqlite::types::Value::Text(String::from_utf8_lossy(t).to_lowercase()),
                },
                rusqlite::types::ValueRef::Null => rusqlite::types::Value::Null,
                rusqlite::types::ValueRef::Integer(i) => rusqlite::types::Value::Integer(i),
                rusqlite::types::ValueRef::Real(f) => rusqlite::types::Value::Real(f),
                rusqlite::types::ValueRef::Blob(b) => rusqlite::types::Value::Blob(b.to_vec()),
            })
        })
        .ok();
        Ok(c)
    }

    /// Give a connection back (closed instead when more than SQLITE_CONNS are open).
    fn sqlite_put(&self, c: rusqlite::Connection) {
        let Backend::Sqlite { pool, freed, .. } = &self.backend else { return };
        let mut p = pool.lock();
        if p.open > SQLITE_CONNS {
            p.open -= 1;
            drop(p);
            drop(c);
        } else {
            p.idle.push(c);
            drop(p);
            freed.notify_one();
        }
    }

    fn with_pg<T>(&self, f: impl FnOnce(&mut PgConn) -> Result<T, String>) -> Result<T, String> {
        if let Some(Pin::Pg(mut c)) = PIN.with(|p| p.borrow_mut().take_if(|x| matches!(x, Pin::Pg(_)))) {
            let r = f(&mut c);
            PIN.with(|p| *p.borrow_mut() = Some(Pin::Pg(c)));
            return r;
        }
        // Given back by the guard, also when `f` panics (then closed: it may be mid-transaction),
        // so a panic can't use up the pool's slots.
        struct Back<'a>(&'a Db, Option<PgConn>);
        impl Drop for Back<'_> {
            fn drop(&mut self) {
                if let Some(c) = self.1.take() {
                    if std::thread::panicking() {
                        drop(c);
                        self.0.pg_forget();
                    } else {
                        self.0.pg_put(c);
                    }
                }
            }
        }
        let mut back = Back(self, Some(self.pg_take()?));
        let Some(client) = back.1.as_mut() else { return Err("no connection".into()) };
        f(client)
    }

    /// A connection that was closed instead of given back: its slot is free again.
    fn pg_forget(&self) {
        let Backend::Postgres { pool, freed, .. } = &self.backend else { return };
        pool.lock().open -= 1;
        freed.notify_one();
    }

    /// A PostgreSQL connection: a kept one, a new one while fewer than PG_CONNS are open, or the
    /// next one given back (up to 30 seconds).
    fn pg_take(&self) -> Result<PgConn, String> {
        let Backend::Postgres { url, tls, pool, freed } = &self.backend else { return Err("not postgres".into()) };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut p = pool.lock();
        loop {
            while let Some(c) = p.idle.pop() {
                if !c.is_closed() {
                    return Ok(c);
                }
                p.open -= 1;
            }
            if p.open < PG_CONNS {
                p.open += 1;
                drop(p);
                return postgres::Client::connect(url, tls.clone()).map(PgConn::from).map_err(|e| {
                    pool.lock().open -= 1;
                    freed.notify_one();
                    e.to_string()
                });
            }
            if freed.wait_until(&mut p, deadline).timed_out() {
                return Err(format!("all {PG_CONNS} PostgreSQL connections stayed busy for 30 seconds"));
            }
        }
    }

    /// Give a PostgreSQL connection back (a closed one is counted out).
    fn pg_put(&self, c: PgConn) {
        let Backend::Postgres { pool, freed, .. } = &self.backend else { return };
        let mut p = pool.lock();
        if c.is_closed() {
            p.open -= 1;
        } else {
            p.idle.push(c);
        }
        drop(p);
        freed.notify_one();
    }

    /// Table name with the configured prefix: `t("posts")` → `wp_posts`.
    pub fn t(&self, name: &str) -> String {
        format!("{}{}", self.prefix, name)
    }

    /// Replace `{posts}`-style placeholders with prefixed table names.
    pub fn sql(&self, q: &str) -> String {
        // One pass (this runs for every query): `{name}` of a known table gets the prefix.
        let mut out = String::with_capacity(q.len() + 32);
        let mut rest = q;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            match after.find('}').map(|close| &after[..close]).filter(|name| TABLES.contains(name)) {
                Some(name) => {
                    out.push_str(&self.prefix);
                    out.push_str(name);
                    rest = &after[name.len() + 1..];
                }
                None => {
                    out.push('{');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// Placeholders and the few functions that differ between backends.
    fn translate(&self, q: &str, params: &[Val]) -> (String, Vec<Val>) {
        let q = self.sql(q);
        let q = match self.dialect {
            Dialect::Mysql => q.replace("RANDOM()", "RAND()"),
            _ => q,
        };
        // Bytes, not chars: `'` and `?` are ASCII, so UTF-8 text between them is copied whole.
        let b = q.as_bytes();
        let mut out = String::with_capacity(q.len() + 16);
        let mut ordered = Vec::new();
        let mut seq = 0usize;
        let mut in_str = false;
        let (mut i, mut from) = (0, 0);
        while i < b.len() {
            match b[i] {
                b'\'' => in_str = !in_str,
                b'?' if !in_str => {
                    out.push_str(&q[from..i]);
                    let mut j = i + 1;
                    while j < b.len() && b[j].is_ascii_digit() {
                        j += 1;
                    }
                    let idx = if j > i + 1 {
                        q[i + 1..j].parse::<usize>().unwrap_or(1).max(1) - 1
                    } else {
                        seq += 1;
                        seq - 1
                    };
                    use std::fmt::Write;
                    match self.dialect {
                        Dialect::Sqlite => {
                            let _ = write!(out, "?{}", idx + 1);
                        }
                        Dialect::Postgres => {
                            let _ = write!(out, "${}", idx + 1);
                        }
                        Dialect::Mysql => {
                            out.push('?');
                            ordered.push(params.get(idx).cloned().unwrap_or(Val::Null));
                        }
                    }
                    i = j;
                    from = j;
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        out.push_str(&q[from..]);
        let params = if self.dialect == Dialect::Mysql { ordered } else { params.to_vec() };
        (out, params)
    }

    /// Run a query and return its rows.
    pub fn try_rows(&self, q: &str, params: &[Val]) -> Result<Vec<Row>, String> {
        let (sql, params) = self.translate(q, params);
        match &self.backend {
            Backend::Sqlite { .. } => self.with_sqlite(|c| {
                // Cached per connection: SQLite parses each distinct query once, not every call.
                let mut st = c.prepare_cached(&sql).map_err(|e| format!("{e} in {sql}"))?;
                let rows = st
                    .query_map(rusqlite::params_from_iter(params.iter()), |r| {
                        // From the row, not the statement: a cached statement SQLite re-prepared after
                        // a schema change (a plugin added a column) has the new columns only here.
                        let n = r.as_ref().column_count();
                        let mut v = Vec::with_capacity(n);
                        for i in 0..n {
                            v.push(match r.get_ref(i)? {
                                rusqlite::types::ValueRef::Null => Val::Null,
                                rusqlite::types::ValueRef::Integer(x) => Val::Int(x),
                                rusqlite::types::ValueRef::Real(x) => Val::Real(x),
                                rusqlite::types::ValueRef::Text(t) => Val::Text(String::from_utf8_lossy(t).to_string()),
                                rusqlite::types::ValueRef::Blob(b) => Val::Text(String::from_utf8_lossy(b).to_string()),
                            });
                        }
                        Ok(Row(v))
                    })
                    .map_err(|e| e.to_string())?;
                rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
            }),
            Backend::Mysql(pool) => {
                use mysql::prelude::Queryable;
                let mut c = Self::my_conn(pool)?;
                let rows: Vec<mysql::Row> = c.exec(&sql, mysql_params(&params)).map_err(|e| format!("{e} in {sql}"))?;
                Ok(rows.into_iter().map(|r| Row(r.unwrap().into_iter().map(from_mysql).collect())).collect())
            }
            Backend::Postgres { .. } => self.with_pg(|c| {
                let boxed = pg_params(&params);
                let refs: Vec<&(dyn postgres::types::ToSql + Sync)> = boxed.iter().map(|b| b.as_ref()).collect();
                let rows = c.cached(&sql, |c, st| c.query(st, &refs)).map_err(|e| format!("{e} in {sql}"))?;
                Ok(rows.iter().map(from_pg).collect())
            }),
        }
    }

    /// Like `try_rows`, logging failures and returning no rows.
    pub fn rows(&self, q: &str, params: &[Val]) -> Vec<Row> {
        let _t = QueryTimer::logged(q);
        self.try_rows(q, params).unwrap_or_else(|e| {
            crate::logs::error("database", &e);
            Vec::new()
        })
    }

    pub fn row(&self, q: &str, params: &[Val]) -> Option<Row> {
        self.rows(q, params).into_iter().next()
    }

    /// Run a statement; returns the number of affected rows.
    pub fn execute(&self, q: &str, params: &[Val]) -> Result<u64, String> {
        if self.read_only {
            return Err(READ_ONLY_ERROR.into());
        }
        let _t = QueryTimer::logged(q);
        let _w = crate::reqcache::writing(); // a write: cached reads may be stale
        let (sql, params) = self.translate(q, params);
        let r = match &self.backend {
            Backend::Sqlite { .. } => {
                self.with_sqlite(|c| c.prepare_cached(&sql).and_then(|mut st| st.execute(rusqlite::params_from_iter(params.iter()))).map(|n| n as u64).map_err(|e| format!("{e} in {sql}")))
            }
            Backend::Mysql(pool) => {
                use mysql::prelude::Queryable;
                let mut c = Self::my_conn(pool)?;
                c.exec_drop(&sql, mysql_params(&params)).map_err(|e| format!("{e} in {sql}"))?;
                Ok(c.affected_rows())
            }
            Backend::Postgres { .. } => self.with_pg(|c| {
                let boxed = pg_params(&params);
                let refs: Vec<&(dyn postgres::types::ToSql + Sync)> = boxed.iter().map(|b| b.as_ref()).collect();
                c.cached(&sql, |c, st| c.execute(st, &refs)).map_err(|e| format!("{e} in {sql}"))
            }),
        };
        if let Err(e) = &r {
            crate::logs::error("database", &e);
        }
        // Pages only go stale when rows actually changed.
        if r.as_ref().is_ok_and(|n| *n > 0) && crate::pagecache::sql_changes_content(q) {
            crate::pagecache::content_changed_by(&change_reason(q));
        }
        r
    }

    /// Run an INSERT; returns the new row's id.
    pub fn insert(&self, q: &str, params: &[Val]) -> Result<i64, String> {
        if self.read_only {
            return Err(READ_ONLY_ERROR.into());
        }
        let _t = QueryTimer::logged(q);
        let _w = crate::reqcache::writing();
        let r = self.insert_row(q, params);
        // Marked changed after the row is written (as in `execute`): a page or count built
        // while the write ran is filed under the old generation, so it is never served.
        if r.is_ok() && crate::pagecache::sql_changes_content(q) {
            crate::pagecache::content_changed_by(&change_reason(q));
        }
        r
    }

    fn insert_row(&self, q: &str, params: &[Val]) -> Result<i64, String> {
        match &self.backend {
            Backend::Sqlite { .. } => {
                let (sql, params) = self.translate(q, params);
                self.with_sqlite(|c| {
                    c.prepare_cached(&sql).and_then(|mut st| st.execute(rusqlite::params_from_iter(params.iter()))).map_err(|e| format!("{e} in {sql}"))?;
                    Ok(c.last_insert_rowid())
                })
            }
            Backend::Mysql(pool) => {
                use mysql::prelude::Queryable;
                let (sql, params) = self.translate(q, params);
                let mut c = Self::my_conn(pool)?;
                c.exec_drop(&sql, mysql_params(&params)).map_err(|e| format!("{e} in {sql}"))?;
                Ok(c.last_insert_id() as i64)
            }
            Backend::Postgres { .. } => {
                let table = q.split("INSERT INTO {").nth(1).and_then(|r| r.split('}').next()).unwrap_or("");
                let q = match primary_key(table) {
                    Some(pk) => format!("{q} RETURNING {pk}"),
                    None => q.to_string(),
                };
                let (sql, params) = self.translate(&q, params);
                self.with_pg(|c| {
                    let boxed = pg_params(&params);
                    let refs: Vec<&(dyn postgres::types::ToSql + Sync)> = boxed.iter().map(|b| b.as_ref()).collect();
                    let rows = c.cached(&sql, |c, st| c.query(st, &refs)).map_err(|e| format!("{e} in {sql}"))?;
                    Ok(rows.first().and_then(|r| r.try_get::<_, i64>(0).ok()).unwrap_or(0))
                })
            }
        }
    }

    pub fn query_i64(&self, q: &str, params: &[Val]) -> i64 {
        self.row(q, params).map(|r| r.i64(0)).unwrap_or(0)
    }

    pub fn query_string(&self, q: &str, params: &[Val]) -> Option<String> {
        self.row(q, params).and_then(|r| r.opt_str(0))
    }

    /// The first column of every row, as integers.
    pub fn col_i64(&self, q: &str, params: &[Val]) -> Vec<i64> {
        self.rows(q, params).iter().map(|r| r.i64(0)).collect()
    }

    /// A quoted identifier (table or column name; callers check names first).
    pub fn ident(&self, name: &str) -> String {
        match self.dialect {
            Dialect::Mysql => format!("`{}`", name.replace('`', "")),
            _ => format!("\"{}\"", name.replace('"', "")),
        }
    }

    /// Run statements without parameters as they are (maintenance such as VACUUM, which can't
    /// run as a prepared statement or in a transaction).
    pub fn batch(&self, sql: &str) -> Result<(), String> {
        if self.read_only {
            return Err(READ_ONLY_ERROR.into());
        }
        let _t = QueryTimer::start();
        let _w = crate::reqcache::writing();
        match &self.backend {
            Backend::Sqlite { .. } => self.with_sqlite(|c| c.execute_batch(sql).map_err(|e| e.to_string())),
            Backend::Mysql(pool) => {
                use mysql::prelude::Queryable;
                Self::my_conn(pool)?.query_drop(sql).map_err(|e| e.to_string())
            }
            Backend::Postgres { .. } => self.with_pg(|c| c.batch_execute(sql).map_err(|e| e.to_string())),
        }
    }

    pub fn table_exists(&self, name: &str) -> bool {
        let t = self.t(name);
        let q = match self.dialect {
            Dialect::Sqlite => "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
            Dialect::Mysql => "SELECT 1 FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name=?1",
            Dialect::Postgres => "SELECT 1 FROM information_schema.tables WHERE table_schema=current_schema() AND table_name=?1",
        };
        self.try_rows(q, &[Val::Text(self.catalog_name(&t))]).map(|r| !r.is_empty()).unwrap_or(false)
    }

    /// A table's name as the database's catalog keeps it: PostgreSQL folds unquoted names to lower
    /// case, so a prefix like `Wp_` makes `wp_posts` there.
    pub fn catalog_name(&self, table: &str) -> String {
        if self.dialect == Dialect::Postgres {
            table.to_ascii_lowercase()
        } else {
            table.to_string()
        }
    }

    /// dbDelta(): create every WordPress table that does not exist yet.
    pub fn create_schema(&self) -> Result<(), String> {
        if self.read_only {
            return Err(READ_ONLY_ERROR.into());
        }
        let schema = match self.dialect {
            Dialect::Sqlite => SCHEMA_SQLITE,
            Dialect::Mysql => SCHEMA_MYSQL,
            Dialect::Postgres => SCHEMA_POSTGRES,
        };
        // Applied once per change of the schema, not on every start: each CREATE … IF NOT EXISTS
        // still waits for its table's lock (Postgres) or a write lock (SQLite), and under CGI every
        // request is a start.
        let version = crate::util::sha256_hex(format!("{schema}{MYSQL_EXTRA_INDEXES:?}utf8mb4").as_bytes())[..16].to_string();
        let opts = self.t("options");
        // Skipped only while every table is there (a restore or a partial dump may lack one).
        let names: Vec<Val> = TABLES.iter().map(|t| Val::Text(self.catalog_name(&self.t(t)))).collect();
        let marks = (1..=names.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
        let count = match self.dialect {
            Dialect::Sqlite => format!("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ({marks})"),
            Dialect::Mysql => format!("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name IN ({marks})"),
            Dialect::Postgres => format!("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=current_schema() AND table_name IN ({marks})"),
        };
        let complete = self.try_rows(&count, &names).ok().and_then(|r| r.first().map(|r| r.i64(0))) == Some(names.len() as i64);
        let current = complete
            && self.try_rows(&format!("SELECT option_value FROM {opts} WHERE option_name='rp_schema_version'"), &[]).ok().and_then(|r| r.first().map(|r| r.str(0))).as_deref()
                == Some(version.as_str());
        if current {
            return self.ensure_search_index();
        }
        for stmt in self.sql(schema).split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let r = match &self.backend {
                Backend::Sqlite { .. } => self.with_sqlite(|c| c.execute_batch(stmt).map_err(|e| e.to_string())),
                Backend::Mysql(pool) => {
                    use mysql::prelude::Queryable;
                    Self::my_conn(pool)?.query_drop(stmt).map_err(|e| e.to_string())
                }
                Backend::Postgres { .. } => {
                    // CREATE … IF NOT EXISTS isn't safe against itself in Postgres: when several
                    // processes apply a new schema at once, the loser fails on the catalog's
                    // unique index. A moment later the object exists and the statement passes.
                    let mut tries = 0;
                    loop {
                        match self.with_pg(|c| c.batch_execute(stmt).map_err(|e| e.to_string())) {
                            Err(_) if tries < 3 => {
                                tries += 1;
                                std::thread::sleep(std::time::Duration::from_millis(200 * tries));
                            }
                            r => break r,
                        }
                    }
                }
            };
            r.map_err(|e| format!("{e} in {stmt}"))?;
        }
        if self.dialect == Dialect::Mysql {
            // MySQL keeps its indexes in CREATE TABLE (WordPress's layout): indexes added since
            // are added to existing tables here (MySQL has no CREATE INDEX IF NOT EXISTS).
            for (table, name, cols) in MYSQL_EXTRA_INDEXES {
                let t = self.t(table);
                if self.rows(&format!("SHOW INDEX FROM {} WHERE Key_name = ?1", self.ident(&t)), &params![*name]).is_empty() {
                    match self.execute(&format!("ALTER TABLE {} ADD INDEX {} ({cols})", self.ident(&t), self.ident(name)), &[]) {
                        // Another process starting at the same time added it first.
                        Err(e) if e.contains("1061") || e.contains("Duplicate key name") => {}
                        r => {
                            r?;
                        }
                    }
                }
            }
        }
        // One statement: processes starting at the same time don't collide on the option's key.
        let upsert = match self.dialect {
            Dialect::Mysql => "ON DUPLICATE KEY UPDATE option_value=VALUES(option_value)",
            _ => "ON CONFLICT (option_name) DO UPDATE SET option_value=excluded.option_value",
        };
        if self.dialect == Dialect::Mysql {
            self.mysql_utf8mb4();
        }
        self.execute(&format!("INSERT INTO {opts} (option_name, option_value, autoload) VALUES ('rp_schema_version', ?1, 'no') {upsert}"), &params![version.as_str()])?;
        self.ensure_search_index()
    }

    /// WordPress's maybe_convert_table_to_utf8mb4(): an older WordPress table in utf8 (utf8mb3)
    /// can't hold emoji, and MySQL's relaxed mode stores them as "?" with only a warning. Such
    /// tables are converted (lossless: utf8mb4 is a superset). A table with other character sets
    /// (latin1) is left as it is, as WordPress does, and logged: converting it could garble text
    /// that was stored in it as UTF-8 bytes.
    fn mysql_utf8mb4(&self) {
        for t in TABLES {
            let name = self.t(t);
            let sets: Vec<String> = self
                .try_rows(
                    "SELECT DISTINCT LOWER(character_set_name) FROM information_schema.columns WHERE table_schema=DATABASE() AND table_name=?1 AND character_set_name IS NOT NULL",
                    &[Val::Text(name.clone())],
                )
                .map(|r| r.iter().map(|r| r.str(0)).collect())
                .unwrap_or_default();
            if sets.is_empty() || sets.iter().all(|c| c == "utf8mb4") {
                continue;
            }
            if sets.iter().all(|c| c == "utf8" || c == "utf8mb3" || c == "utf8mb4") {
                if let Err(e) = self.batch(&format!("ALTER TABLE `{name}` CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci")) {
                    eprintln!("RustPress: could not convert {name} to utf8mb4 (emoji will be stored as \"?\"): {e}");
                }
            } else {
                eprintln!("RustPress: {name} uses {} rather than utf8mb4: characters it can't hold are stored as \"?\". Convert it to utf8mb4 after a backup.", sets.join(", "));
            }
        }
    }

    /// SQLite: a trigram index of post titles, excerpts and content (`{posts}_search`), so a
    /// search reads only the posts that can contain each word instead of all of them.
    ///
    /// Made in short steps, never one long lock: here only the empty index and its triggers;
    /// [`Db::build_search_index`] then adds the posts already there in batches (at once on a small
    /// site, else from the background loop or job). The triggers keep only posts up to the
    /// batches' mark (`{posts}_search_state.upto`) in step, so a post saved meanwhile is never
    /// missed or counted twice. Search uses the index once every post is in it (LIKE until then:
    /// the same results). The `rp_search_index` option at "0" leaves it out (it takes about
    /// twice the space of the posts' text, and each post save updates it).
    fn ensure_search_index(&self) -> Result<(), String> {
        if self.dialect != Dialect::Sqlite || self.read_only {
            return Ok(());
        }
        let (t, p) = (self.t("posts_search"), self.t("posts"));
        let off =
            self.try_rows(&format!("SELECT option_value FROM {} WHERE option_name='rp_search_index'", self.t("options")), &[]).ok().and_then(|r| r.first().map(|r| r.str(0))).as_deref() == Some("0");
        let state = self.table_exists("posts_search_state");
        if (!off && state) || (off && !state && !self.table_exists("posts_search")) {
            return Ok(());
        }
        let cols = "post_title, post_excerpt, post_content";
        let (new, old) = ("new.post_title, new.post_excerpt, new.post_content", "old.post_title, old.post_excerpt, old.post_content");
        let upto = format!("(SELECT upto FROM {t}_state)");
        let drop = format!("DROP TRIGGER IF EXISTS {t}_ai; DROP TRIGGER IF EXISTS {t}_ad; DROP TRIGGER IF EXISTS {t}_au; DROP TABLE IF EXISTS {t}; DROP TABLE IF EXISTS {t}_state;");
        let sql = if off {
            drop
        } else {
            format!(
                "{drop}
                CREATE VIRTUAL TABLE {t} USING fts5({cols}, content='{p}', content_rowid='ID', tokenize='trigram');
                CREATE TABLE {t}_state (id INTEGER PRIMARY KEY CHECK (id = 1), upto INTEGER NOT NULL);
                INSERT INTO {t}_state VALUES (1, 0);
                CREATE TRIGGER {t}_ai AFTER INSERT ON {p} WHEN new.ID <= {upto} BEGIN INSERT INTO {t}(rowid, {cols}) VALUES (new.ID, {new}); END;
                CREATE TRIGGER {t}_ad AFTER DELETE ON {p} WHEN old.ID <= {upto} BEGIN INSERT INTO {t}({t}, rowid, {cols}) VALUES ('delete', old.ID, {old}); END;
                CREATE TRIGGER {t}_au AFTER UPDATE OF ID, {cols} ON {p} BEGIN
                  INSERT INTO {t}({t}, rowid, {cols}) SELECT 'delete', old.ID, {old} WHERE old.ID <= {upto};
                  INSERT INTO {t}(rowid, {cols}) SELECT new.ID, {new} WHERE new.ID <= {upto};
                END;"
            )
        };
        // Checked again and changed in one transaction: another process may have done it meanwhile.
        let r = self.with_sqlite(|c| {
            c.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
            let r = (|| {
                let again = c.query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", [format!("{t}_state")], |_| Ok(())).is_ok();
                if !off && again {
                    return Ok(());
                }
                c.execute_batch(&sql)
            })();
            match r {
                Ok(()) => c.execute_batch("COMMIT").map_err(|e| e.to_string()),
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e.to_string())
                }
            }
        });
        SEARCH_INDEX.lock().remove(&self.index_key());
        match r {
            // A new or small site is indexed at once; a large one in the background.
            Ok(()) if !off && self.query_i64(&format!("SELECT COUNT(*) FROM {p}"), &[]) <= 2000 => {
                self.build_search_index(std::time::Duration::from_secs(5));
            }
            Ok(()) => {}
            // Without it (an SQLite built without FTS5) search reads every post, as before.
            Err(e) => crate::logs::error("database", &format!("the search index couldn't be set up: {e}")),
        }
        Ok(())
    }

    /// Adds posts not yet in the search index, a batch per short transaction, for at most
    /// `budget` (other writers get the lock between batches). True once every post is in.
    pub fn build_search_index(&self, budget: std::time::Duration) -> bool {
        self.build_search_index_batches(budget, 100)
    }

    fn build_search_index_batches(&self, budget: std::time::Duration, batch: i64) -> bool {
        if self.dialect != Dialect::Sqlite || self.read_only {
            return false;
        }
        let (t, p) = (self.t("posts_search"), self.t("posts"));
        let cols = "post_title, post_excerpt, post_content";
        let started = std::time::Instant::now();
        loop {
            let batch_started = std::time::Instant::now();
            let step = self.with_sqlite(|c| {
                let Ok(upto) = c.query_row(&format!("SELECT upto FROM {t}_state"), [], |r| r.get::<_, i64>(0)) else { return Ok(None) };
                if upto == i64::MAX {
                    return Ok(Some(true));
                }
                c.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
                let r = (|| -> rusqlite::Result<bool> {
                    // Read again under the lock: another process may have moved it.
                    let upto: i64 = c.query_row(&format!("SELECT upto FROM {t}_state"), [], |r| r.get(0))?;
                    if upto == i64::MAX {
                        return Ok(true);
                    }
                    let to: i64 = c.query_row(&format!("SELECT ID FROM {p} WHERE ID > ?1 ORDER BY ID LIMIT 1 OFFSET ?2"), rusqlite::params![upto, batch - 1], |r| r.get(0)).unwrap_or(i64::MAX);
                    c.execute(&format!("INSERT INTO {t}(rowid, {cols}) SELECT ID, {cols} FROM {p} WHERE ID > ?1 AND ID <= ?2"), rusqlite::params![upto, to])?;
                    c.execute(&format!("UPDATE {t}_state SET upto = ?1"), [to])?;
                    Ok(to == i64::MAX)
                })();
                match r {
                    Ok(done) => c.execute_batch("COMMIT").map(|_| Some(done)).map_err(|e| e.to_string()),
                    Err(e) => {
                        let _ = c.execute_batch("ROLLBACK");
                        Err(e.to_string())
                    }
                }
            });
            match step {
                Ok(Some(true)) => {
                    SEARCH_INDEX.lock().insert(self.index_key(), (true, std::time::Instant::now()));
                    return true;
                }
                Ok(Some(false)) if started.elapsed() < budget => {
                    // Rest as long as the batch took: a writer waiting for the lock (it retries
                    // after short sleeps) gets its turn instead of losing every race to the next batch.
                    std::thread::sleep(batch_started.elapsed());
                }
                Ok(_) => return false,
                Err(e) => {
                    crate::logs::error("database", &format!("adding posts to the search index: {e}"));
                    return false;
                }
            }
        }
    }

    fn index_key(&self) -> String {
        format!("{}|{}", self.description, self.prefix)
    }

    /// Whether the posts' search index is complete (SQLite), looked up again at most every 10
    /// seconds (another process may finish, remove or rebuild it).
    pub fn has_search_index(&self) -> bool {
        if self.dialect != Dialect::Sqlite {
            return false;
        }
        let key = self.index_key();
        if let Some((v, at)) = SEARCH_INDEX.lock().get(&key) {
            if at.elapsed() < std::time::Duration::from_secs(10) {
                return *v;
            }
        }
        let v = self.try_rows(&format!("SELECT upto FROM {}_state", self.t("posts_search")), &[]).ok().and_then(|r| r.first().map(|r| r.i64(0))) == Some(i64::MAX);
        SEARCH_INDEX.lock().insert(key, (v, std::time::Instant::now()));
        v
    }

    /// MySQL: ` FORCE INDEX (index)` when `table` has that index (looked up once), else nothing.
    /// For queries where MySQL's planner reliably picks a worse index (one that matches ORDER BY
    /// and walks most of the table) over a far narrower one.
    pub fn force_index(&self, table: &str, index: &str) -> String {
        if self.dialect != Dialect::Mysql {
            return String::new();
        }
        let key = format!("{}|{}|{table}|{index}", self.description, self.prefix);
        let found = MYSQL_INDEXES.lock().get(&key).copied();
        let found = found.unwrap_or_else(|| {
            // SHOW INDEX reads one table's indexes (information_schema can be slow on a shared
            // server with many databases).
            let v = !self.rows(&format!("SHOW INDEX FROM {} WHERE Key_name = ?1", self.ident(&self.t(table))), &params![index]).is_empty();
            MYSQL_INDEXES.lock().insert(key, v);
            v
        });
        if found {
            format!(" FORCE INDEX ({})", self.ident(index))
        } else {
            String::new()
        }
    }

    /// The search index's own tables (the index and its storage), left out of table lists.
    pub fn is_search_index_table(&self, name: &str) -> bool {
        let t = self.t("posts_search");
        name.strip_prefix(&t).is_some_and(|rest| ["", "_state", "_data", "_idx", "_docsize", "_config", "_content"].contains(&rest))
    }

    pub fn server_version(&self) -> String {
        let q = match self.dialect {
            Dialect::Sqlite => "SELECT sqlite_version()",
            Dialect::Mysql => "SELECT VERSION()",
            Dialect::Postgres => "SHOW server_version",
        };
        self.query_string(q, &[]).unwrap_or_default()
    }
}

impl rusqlite::ToSql for Val {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        use rusqlite::types::{ToSqlOutput, Value};
        Ok(match self {
            Val::Null => ToSqlOutput::Owned(Value::Null),
            Val::Int(i) => ToSqlOutput::Owned(Value::Integer(*i)),
            Val::Real(f) => ToSqlOutput::Owned(Value::Real(*f)),
            Val::Text(s) => ToSqlOutput::Owned(Value::Text(s.clone())),
        })
    }
}

fn mysql_params(params: &[Val]) -> mysql::Params {
    if params.is_empty() {
        return mysql::Params::Empty;
    }
    mysql::Params::Positional(
        params
            .iter()
            .map(|v| match v {
                Val::Null => mysql::Value::NULL,
                Val::Int(i) => mysql::Value::Int(*i),
                Val::Real(f) => mysql::Value::Double(*f),
                Val::Text(s) => mysql::Value::Bytes(s.as_bytes().to_vec()),
            })
            .collect(),
    )
}

fn from_mysql(v: mysql::Value) -> Val {
    match v {
        mysql::Value::NULL => Val::Null,
        mysql::Value::Int(i) => Val::Int(i),
        mysql::Value::UInt(u) => Val::Int(u as i64),
        mysql::Value::Float(f) => Val::Real(f as f64),
        mysql::Value::Double(f) => Val::Real(f),
        mysql::Value::Bytes(b) => Val::Text(String::from_utf8_lossy(&b).to_string()),
        // DATETIME columns come back as dates; WordPress code expects "Y-m-d H:i:s".
        mysql::Value::Date(y, m, d, h, i, s, _) => Val::Text(format!("{y:04}-{m:02}-{d:02} {h:02}:{i:02}:{s:02}")),
        mysql::Value::Time(neg, d, h, i, s, _) => Val::Text(format!("{}{:02}:{i:02}:{s:02}", if neg { "-" } else { "" }, d * 24 + h as u32)),
    }
}

fn pg_params(params: &[Val]) -> Vec<Box<dyn postgres::types::ToSql + Sync>> {
    params.iter().map(|v| -> Box<dyn postgres::types::ToSql + Sync> { Box::new(PgVal(v.clone())) }).collect()
}

/// A value for Postgres: in binary when it is already the column's kind (BIGINT, DOUBLE, text),
/// otherwise as text, which Postgres reads for any type. Tables RustPress didn't create (a moved
/// site's INTEGER, NUMERIC, BOOLEAN, TIMESTAMP or enum columns) then take plain values.
#[derive(Debug)]
struct PgVal(Val);

impl PgVal {
    fn binary(&self, ty: &postgres::types::Type) -> bool {
        use postgres::types::{ToSql, Type};
        match &self.0 {
            Val::Null => true,
            Val::Int(_) => *ty == Type::INT8,
            Val::Real(_) => *ty == Type::FLOAT8,
            Val::Text(_) => <String as ToSql>::accepts(ty),
        }
    }
}

impl postgres::types::ToSql for PgVal {
    fn to_sql(&self, ty: &postgres::types::Type, out: &mut postgres::types::private::BytesMut) -> Result<postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
        use postgres::types::IsNull;
        if !self.binary(ty) {
            let text = match &self.0 {
                Val::Int(i) => i.to_string(),
                Val::Real(f) => f.to_string(),
                Val::Text(s) => s.clone(),
                Val::Null => return Ok(IsNull::Yes),
            };
            out.extend_from_slice(text.as_bytes());
            return Ok(IsNull::No);
        }
        match &self.0 {
            Val::Null => Ok(IsNull::Yes),
            Val::Int(i) => i.to_sql(ty, out),
            Val::Real(f) => f.to_sql(ty, out),
            Val::Text(s) => s.to_sql(ty, out),
        }
    }

    fn accepts(_: &postgres::types::Type) -> bool {
        true
    }

    fn encode_format(&self, ty: &postgres::types::Type) -> postgres::types::Format {
        if self.binary(ty) {
            postgres::types::Format::Binary
        } else {
            postgres::types::Format::Text
        }
    }

    postgres::types::to_sql_checked!();
}

/// A Postgres NUMERIC as its exact decimal text.
struct PgNumeric(String);

impl<'a> postgres::types::FromSql<'a> for PgNumeric {
    fn from_sql(_: &postgres::types::Type, raw: &'a [u8]) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(PgNumeric(numeric_text(raw).ok_or("bad numeric")?))
    }
    fn accepts(t: &postgres::types::Type) -> bool {
        *t == postgres::types::Type::NUMERIC
    }
}

/// Postgres's binary NUMERIC (base-10000 digits, weight, sign, scale) as decimal text.
fn numeric_text(raw: &[u8]) -> Option<String> {
    let word = |i: usize| raw.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let (ndigits, weight, sign, dscale) = (word(0)? as usize, word(2)? as i16 as i32, word(4)?, word(6)? as usize);
    if sign == 0xC000 {
        return Some("NaN".into());
    }
    let digits: Vec<u16> = (0..ndigits).map(|k| word(8 + 2 * k)).collect::<Option<_>>()?;
    let mut int = String::new();
    for k in 0..=weight.max(-1) {
        let d = digits.get(k as usize).copied().unwrap_or(0);
        if int.is_empty() {
            if d != 0 {
                int = d.to_string();
            }
        } else {
            int.push_str(&format!("{d:04}"));
        }
    }
    if int.is_empty() {
        int.push('0');
    }
    let mut frac = String::new();
    let mut k = weight + 1;
    while frac.len() < dscale {
        let d = if k < 0 { 0 } else { digits.get(k as usize).copied().unwrap_or(0) };
        frac.push_str(&format!("{d:04}"));
        k += 1;
    }
    frac.truncate(dscale);
    let neg = sign == 0x4000 && (int != "0" || frac.chars().any(|c| c != '0'));
    Some(format!("{}{int}{}{frac}", if neg { "-" } else { "" }, if dscale > 0 { "." } else { "" }))
}

fn from_pg(r: &postgres::Row) -> Row {
    use postgres::types::Type;
    let mut v = Vec::with_capacity(r.len());
    for (i, col) in r.columns().iter().enumerate() {
        let t = col.type_();
        let val = if *t == Type::INT8 {
            r.try_get::<_, Option<i64>>(i).ok().flatten().map(Val::Int)
        } else if *t == Type::INT4 {
            r.try_get::<_, Option<i32>>(i).ok().flatten().map(|x| Val::Int(x as i64))
        } else if *t == Type::INT2 {
            r.try_get::<_, Option<i16>>(i).ok().flatten().map(|x| Val::Int(x as i64))
        } else if *t == Type::BOOL {
            r.try_get::<_, Option<bool>>(i).ok().flatten().map(|x| Val::Int(x as i64))
        } else if *t == Type::FLOAT8 {
            r.try_get::<_, Option<f64>>(i).ok().flatten().map(Val::Real)
        } else if *t == Type::FLOAT4 {
            r.try_get::<_, Option<f32>>(i).ok().flatten().map(|x| Val::Real(x as f64))
        } else if *t == Type::NUMERIC {
            // SUM() of integers and DECIMAL columns: exact, as text (as MySQL gives them).
            r.try_get::<_, Option<PgNumeric>>(i).ok().flatten().map(|n| Val::Text(n.0))
        } else {
            r.try_get::<_, Option<String>>(i).ok().flatten().map(Val::Text)
        };
        v.push(val.unwrap_or(Val::Null));
    }
    Row(v)
}

/// The WordPress 7.x single-site schema, translated to SQLite types.
const SCHEMA_SQLITE: &str = r#"
CREATE TABLE IF NOT EXISTS {termmeta} (meta_id INTEGER PRIMARY KEY AUTOINCREMENT, term_id INTEGER NOT NULL DEFAULT 0, meta_key TEXT DEFAULT NULL, meta_value TEXT);
CREATE INDEX IF NOT EXISTS {termmeta}_term_id ON {termmeta}(term_id);
CREATE TABLE IF NOT EXISTS {terms} (term_id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL DEFAULT '', slug TEXT NOT NULL DEFAULT '', term_group INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS {terms}_slug ON {terms}(slug);
CREATE TABLE IF NOT EXISTS {term_taxonomy} (term_taxonomy_id INTEGER PRIMARY KEY AUTOINCREMENT, term_id INTEGER NOT NULL DEFAULT 0, taxonomy TEXT NOT NULL DEFAULT '', description TEXT NOT NULL DEFAULT '', parent INTEGER NOT NULL DEFAULT 0, count INTEGER NOT NULL DEFAULT 0, UNIQUE(term_id, taxonomy));
CREATE INDEX IF NOT EXISTS {term_taxonomy}_taxonomy ON {term_taxonomy}(taxonomy);
CREATE TABLE IF NOT EXISTS {term_relationships} (object_id INTEGER NOT NULL DEFAULT 0, term_taxonomy_id INTEGER NOT NULL DEFAULT 0, term_order INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (object_id, term_taxonomy_id));
CREATE INDEX IF NOT EXISTS {term_relationships}_tt ON {term_relationships}(term_taxonomy_id);
CREATE TABLE IF NOT EXISTS {commentmeta} (meta_id INTEGER PRIMARY KEY AUTOINCREMENT, comment_id INTEGER NOT NULL DEFAULT 0, meta_key TEXT DEFAULT NULL, meta_value TEXT);
CREATE INDEX IF NOT EXISTS {commentmeta}_comment_id ON {commentmeta}(comment_id);
CREATE TABLE IF NOT EXISTS {comments} (comment_ID INTEGER PRIMARY KEY AUTOINCREMENT, comment_post_ID INTEGER NOT NULL DEFAULT 0, comment_author TEXT NOT NULL DEFAULT '', comment_author_email TEXT NOT NULL DEFAULT '', comment_author_url TEXT NOT NULL DEFAULT '', comment_author_IP TEXT NOT NULL DEFAULT '', comment_date TEXT NOT NULL DEFAULT '0000-00-00 00:00:00', comment_date_gmt TEXT NOT NULL DEFAULT '0000-00-00 00:00:00', comment_content TEXT NOT NULL DEFAULT '', comment_karma INTEGER NOT NULL DEFAULT 0, comment_approved TEXT NOT NULL DEFAULT '1', comment_agent TEXT NOT NULL DEFAULT '', comment_type TEXT NOT NULL DEFAULT 'comment', comment_parent INTEGER NOT NULL DEFAULT 0, user_id INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS {comments}_post ON {comments}(comment_post_ID);
CREATE INDEX IF NOT EXISTS {comments}_approved_date ON {comments}(comment_approved, comment_date_gmt);
CREATE INDEX IF NOT EXISTS {comments}_post_approved ON {comments}(comment_post_ID, comment_approved, comment_date_gmt);
CREATE INDEX IF NOT EXISTS {comments}_date ON {comments}(comment_date_gmt, comment_ID);
CREATE INDEX IF NOT EXISTS {comments}_parent ON {comments}(comment_parent);
CREATE INDEX IF NOT EXISTS {comments}_type_approved_date ON {comments}(comment_type, comment_approved, comment_date_gmt);
CREATE TABLE IF NOT EXISTS {links} (link_id INTEGER PRIMARY KEY AUTOINCREMENT, link_url TEXT NOT NULL DEFAULT '', link_name TEXT NOT NULL DEFAULT '', link_image TEXT NOT NULL DEFAULT '', link_target TEXT NOT NULL DEFAULT '', link_description TEXT NOT NULL DEFAULT '', link_visible TEXT NOT NULL DEFAULT 'Y', link_owner INTEGER NOT NULL DEFAULT 1, link_rating INTEGER NOT NULL DEFAULT 0, link_updated TEXT NOT NULL DEFAULT '0000-00-00 00:00:00', link_rel TEXT NOT NULL DEFAULT '', link_notes TEXT NOT NULL DEFAULT '', link_rss TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS {job_queue} (id INTEGER PRIMARY KEY AUTOINCREMENT, queue TEXT NOT NULL DEFAULT 'default', source TEXT NOT NULL DEFAULT '', hook TEXT NOT NULL DEFAULT '', args TEXT NOT NULL DEFAULT '[]', unique_key TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT 'pending', attempts INTEGER NOT NULL DEFAULT 0, max_attempts INTEGER NOT NULL DEFAULT 3, backoff TEXT NOT NULL DEFAULT '', timeout INTEGER NOT NULL DEFAULT 120, available_at INTEGER NOT NULL DEFAULT 0, reserved_at INTEGER NOT NULL DEFAULT 0, reserved_by TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL DEFAULT 0, finished_at INTEGER NOT NULL DEFAULT 0, error TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS {job_queue}_due ON {job_queue}(status, available_at);
CREATE INDEX IF NOT EXISTS {job_queue}_unique ON {job_queue}(source, unique_key);
CREATE TABLE IF NOT EXISTS {rp_redirects} (id INTEGER PRIMARY KEY AUTOINCREMENT, source TEXT NOT NULL DEFAULT '' UNIQUE, target TEXT NOT NULL DEFAULT '', code INTEGER NOT NULL DEFAULT 301, hits INTEGER NOT NULL DEFAULT 0, last_hit INTEGER NOT NULL DEFAULT 0, note TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS {options} (option_id INTEGER PRIMARY KEY AUTOINCREMENT, option_name TEXT NOT NULL DEFAULT '' UNIQUE, option_value TEXT NOT NULL DEFAULT '', autoload TEXT NOT NULL DEFAULT 'yes');
CREATE TABLE IF NOT EXISTS {postmeta} (meta_id INTEGER PRIMARY KEY AUTOINCREMENT, post_id INTEGER NOT NULL DEFAULT 0, meta_key TEXT DEFAULT NULL, meta_value TEXT);
CREATE INDEX IF NOT EXISTS {postmeta}_post_id ON {postmeta}(post_id);
CREATE INDEX IF NOT EXISTS {postmeta}_meta_key ON {postmeta}(meta_key);
CREATE TABLE IF NOT EXISTS {posts} (ID INTEGER PRIMARY KEY AUTOINCREMENT, post_author INTEGER NOT NULL DEFAULT 0, post_date TEXT NOT NULL DEFAULT '0000-00-00 00:00:00', post_date_gmt TEXT NOT NULL DEFAULT '0000-00-00 00:00:00', post_content TEXT NOT NULL DEFAULT '', post_title TEXT NOT NULL DEFAULT '', post_excerpt TEXT NOT NULL DEFAULT '', post_status TEXT NOT NULL DEFAULT 'publish', comment_status TEXT NOT NULL DEFAULT 'open', ping_status TEXT NOT NULL DEFAULT 'open', post_password TEXT NOT NULL DEFAULT '', post_name TEXT NOT NULL DEFAULT '', to_ping TEXT NOT NULL DEFAULT '', pinged TEXT NOT NULL DEFAULT '', post_modified TEXT NOT NULL DEFAULT '0000-00-00 00:00:00', post_modified_gmt TEXT NOT NULL DEFAULT '0000-00-00 00:00:00', post_content_filtered TEXT NOT NULL DEFAULT '', post_parent INTEGER NOT NULL DEFAULT 0, guid TEXT NOT NULL DEFAULT '', menu_order INTEGER NOT NULL DEFAULT 0, post_type TEXT NOT NULL DEFAULT 'post', post_mime_type TEXT NOT NULL DEFAULT '', comment_count INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS {posts}_name ON {posts}(post_name);
CREATE INDEX IF NOT EXISTS {posts}_type_status_date ON {posts}(post_type, post_status, post_date, ID);
CREATE INDEX IF NOT EXISTS {posts}_parent ON {posts}(post_parent);
CREATE INDEX IF NOT EXISTS {posts}_author ON {posts}(post_author);
CREATE INDEX IF NOT EXISTS {posts}_status_gmt ON {posts}(post_status, post_date_gmt);
CREATE INDEX IF NOT EXISTS {posts}_type_date ON {posts}(post_type, post_date, ID);
CREATE TABLE IF NOT EXISTS {users} (ID INTEGER PRIMARY KEY AUTOINCREMENT, user_login TEXT NOT NULL DEFAULT '', user_pass TEXT NOT NULL DEFAULT '', user_nicename TEXT NOT NULL DEFAULT '', user_email TEXT NOT NULL DEFAULT '', user_url TEXT NOT NULL DEFAULT '', user_registered TEXT NOT NULL DEFAULT '0000-00-00 00:00:00', user_activation_key TEXT NOT NULL DEFAULT '', user_status INTEGER NOT NULL DEFAULT 0, display_name TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS {users}_login ON {users}(user_login);
CREATE INDEX IF NOT EXISTS {users}_nicename ON {users}(user_nicename);
CREATE INDEX IF NOT EXISTS {users}_email ON {users}(user_email);
CREATE TABLE IF NOT EXISTS {usermeta} (umeta_id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL DEFAULT 0, meta_key TEXT DEFAULT NULL, meta_value TEXT);
CREATE INDEX IF NOT EXISTS {usermeta}_user_id ON {usermeta}(user_id);
CREATE INDEX IF NOT EXISTS {usermeta}_meta_key ON {usermeta}(meta_key)
"#;

/// WordPress's own MySQL/MariaDB schema (wp-admin/includes/schema.php), so an existing
/// WordPress database can be used as is.
/// Indexes MySQL tables get besides WordPress's own (table, index, columns): the same as the
/// SQLite and Postgres schemas have.
const MYSQL_EXTRA_INDEXES: &[(&str, &str, &str)] = &[
    ("posts", "status_gmt", "post_status, post_date_gmt"),
    ("posts", "type_date", "post_type, post_date, ID"),
    ("comments", "post_approved", "comment_post_ID, comment_approved, comment_date_gmt"),
    ("comments", "type_approved_date", "comment_type, comment_approved, comment_date_gmt"),
];

const SCHEMA_MYSQL: &str = r#"
CREATE TABLE IF NOT EXISTS {termmeta} (meta_id bigint(20) unsigned NOT NULL auto_increment, term_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (meta_id), KEY term_id (term_id), KEY meta_key (meta_key(191))) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {terms} (term_id bigint(20) unsigned NOT NULL auto_increment, name varchar(200) NOT NULL default '', slug varchar(200) NOT NULL default '', term_group bigint(10) NOT NULL default 0, PRIMARY KEY (term_id), KEY slug (slug(191)), KEY name (name(191))) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {term_taxonomy} (term_taxonomy_id bigint(20) unsigned NOT NULL auto_increment, term_id bigint(20) unsigned NOT NULL default 0, taxonomy varchar(32) NOT NULL default '', description longtext NOT NULL, parent bigint(20) unsigned NOT NULL default 0, count bigint(20) NOT NULL default 0, PRIMARY KEY (term_taxonomy_id), UNIQUE KEY term_id_taxonomy (term_id,taxonomy), KEY taxonomy (taxonomy)) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {term_relationships} (object_id bigint(20) unsigned NOT NULL default 0, term_taxonomy_id bigint(20) unsigned NOT NULL default 0, term_order int(11) NOT NULL default 0, PRIMARY KEY (object_id,term_taxonomy_id), KEY term_taxonomy_id (term_taxonomy_id)) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {commentmeta} (meta_id bigint(20) unsigned NOT NULL auto_increment, comment_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (meta_id), KEY comment_id (comment_id), KEY meta_key (meta_key(191))) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {comments} (comment_ID bigint(20) unsigned NOT NULL auto_increment, comment_post_ID bigint(20) unsigned NOT NULL default '0', comment_author tinytext NOT NULL, comment_author_email varchar(100) NOT NULL default '', comment_author_url varchar(200) NOT NULL default '', comment_author_IP varchar(100) NOT NULL default '', comment_date datetime NOT NULL default '0000-00-00 00:00:00', comment_date_gmt datetime NOT NULL default '0000-00-00 00:00:00', comment_content text NOT NULL, comment_karma int(11) NOT NULL default '0', comment_approved varchar(20) NOT NULL default '1', comment_agent varchar(255) NOT NULL default '', comment_type varchar(20) NOT NULL default 'comment', comment_parent bigint(20) unsigned NOT NULL default '0', user_id bigint(20) unsigned NOT NULL default '0', PRIMARY KEY (comment_ID), KEY comment_post_ID (comment_post_ID), KEY comment_approved_date_gmt (comment_approved,comment_date_gmt), KEY comment_date_gmt (comment_date_gmt), KEY comment_parent (comment_parent), KEY comment_author_email (comment_author_email(10))) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {links} (link_id bigint(20) unsigned NOT NULL auto_increment, link_url varchar(255) NOT NULL default '', link_name varchar(255) NOT NULL default '', link_image varchar(255) NOT NULL default '', link_target varchar(25) NOT NULL default '', link_description varchar(255) NOT NULL default '', link_visible varchar(20) NOT NULL default 'Y', link_owner bigint(20) unsigned NOT NULL default '1', link_rating int(11) NOT NULL default '0', link_updated datetime NOT NULL default '0000-00-00 00:00:00', link_rel varchar(255) NOT NULL default '', link_notes mediumtext NOT NULL, link_rss varchar(255) NOT NULL default '', PRIMARY KEY (link_id), KEY link_visible (link_visible)) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {job_queue} (id bigint(20) unsigned NOT NULL auto_increment, queue varchar(40) NOT NULL default 'default', source varchar(100) NOT NULL default '', hook varchar(120) NOT NULL default '', args longtext NOT NULL, unique_key varchar(190) NOT NULL default '', status varchar(20) NOT NULL default 'pending', attempts int(11) NOT NULL default '0', max_attempts int(11) NOT NULL default '3', backoff varchar(255) NOT NULL default '', timeout int(11) NOT NULL default '120', available_at bigint(20) NOT NULL default '0', reserved_at bigint(20) NOT NULL default '0', reserved_by varchar(64) NOT NULL default '', created_at bigint(20) NOT NULL default '0', finished_at bigint(20) NOT NULL default '0', error text NOT NULL, PRIMARY KEY (id), KEY due (status, available_at), KEY uniq (source, unique_key)) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {rp_redirects} (id bigint(20) unsigned NOT NULL auto_increment, source varchar(190) NOT NULL default '', target text NOT NULL, code int(11) NOT NULL default '301', hits bigint(20) NOT NULL default '0', last_hit bigint(20) NOT NULL default '0', note varchar(255) NOT NULL default '', created bigint(20) NOT NULL default '0', PRIMARY KEY (id), UNIQUE KEY source (source)) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {postmeta} (meta_id bigint(20) unsigned NOT NULL auto_increment, post_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (meta_id), KEY post_id (post_id), KEY meta_key (meta_key(191))) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {posts} (ID bigint(20) unsigned NOT NULL auto_increment, post_author bigint(20) unsigned NOT NULL default '0', post_date datetime NOT NULL default '0000-00-00 00:00:00', post_date_gmt datetime NOT NULL default '0000-00-00 00:00:00', post_content longtext NOT NULL, post_title text NOT NULL, post_excerpt text NOT NULL, post_status varchar(20) NOT NULL default 'publish', comment_status varchar(20) NOT NULL default 'open', ping_status varchar(20) NOT NULL default 'open', post_password varchar(255) NOT NULL default '', post_name varchar(200) NOT NULL default '', to_ping text NOT NULL, pinged text NOT NULL, post_modified datetime NOT NULL default '0000-00-00 00:00:00', post_modified_gmt datetime NOT NULL default '0000-00-00 00:00:00', post_content_filtered longtext NOT NULL, post_parent bigint(20) unsigned NOT NULL default '0', guid varchar(255) NOT NULL default '', menu_order int(11) NOT NULL default '0', post_type varchar(20) NOT NULL default 'post', post_mime_type varchar(100) NOT NULL default '', comment_count bigint(20) NOT NULL default '0', PRIMARY KEY (ID), KEY post_name (post_name(191)), KEY type_status_date (post_type,post_status,post_date,ID), KEY post_parent (post_parent), KEY post_author (post_author)) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {users} (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '0000-00-00 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE TABLE IF NOT EXISTS {usermeta} (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci
"#;

/// The same layout for PostgreSQL. Every integer is BIGINT so values round-trip as i64;
/// dates stay text in WordPress's "Y-m-d H:i:s" form.
const SCHEMA_POSTGRES: &str = r#"
CREATE TABLE IF NOT EXISTS {termmeta} (meta_id BIGSERIAL PRIMARY KEY, term_id BIGINT NOT NULL DEFAULT 0, meta_key VARCHAR(255) DEFAULT NULL, meta_value TEXT);
CREATE INDEX IF NOT EXISTS {termmeta}_term_id ON {termmeta}(term_id);
CREATE TABLE IF NOT EXISTS {terms} (term_id BIGSERIAL PRIMARY KEY, name VARCHAR(200) NOT NULL DEFAULT '', slug VARCHAR(200) NOT NULL DEFAULT '', term_group BIGINT NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS {terms}_slug ON {terms}(slug);
CREATE TABLE IF NOT EXISTS {term_taxonomy} (term_taxonomy_id BIGSERIAL PRIMARY KEY, term_id BIGINT NOT NULL DEFAULT 0, taxonomy VARCHAR(32) NOT NULL DEFAULT '', description TEXT NOT NULL DEFAULT '', parent BIGINT NOT NULL DEFAULT 0, count BIGINT NOT NULL DEFAULT 0, UNIQUE(term_id, taxonomy));
CREATE INDEX IF NOT EXISTS {term_taxonomy}_taxonomy ON {term_taxonomy}(taxonomy);
CREATE TABLE IF NOT EXISTS {term_relationships} (object_id BIGINT NOT NULL DEFAULT 0, term_taxonomy_id BIGINT NOT NULL DEFAULT 0, term_order BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (object_id, term_taxonomy_id));
CREATE INDEX IF NOT EXISTS {term_relationships}_tt ON {term_relationships}(term_taxonomy_id);
CREATE TABLE IF NOT EXISTS {commentmeta} (meta_id BIGSERIAL PRIMARY KEY, comment_id BIGINT NOT NULL DEFAULT 0, meta_key VARCHAR(255) DEFAULT NULL, meta_value TEXT);
CREATE INDEX IF NOT EXISTS {commentmeta}_comment_id ON {commentmeta}(comment_id);
CREATE TABLE IF NOT EXISTS {comments} (comment_ID BIGSERIAL PRIMARY KEY, comment_post_ID BIGINT NOT NULL DEFAULT 0, comment_author TEXT NOT NULL DEFAULT '', comment_author_email VARCHAR(100) NOT NULL DEFAULT '', comment_author_url VARCHAR(200) NOT NULL DEFAULT '', comment_author_IP VARCHAR(100) NOT NULL DEFAULT '', comment_date VARCHAR(19) NOT NULL DEFAULT '0000-00-00 00:00:00', comment_date_gmt VARCHAR(19) NOT NULL DEFAULT '0000-00-00 00:00:00', comment_content TEXT NOT NULL DEFAULT '', comment_karma BIGINT NOT NULL DEFAULT 0, comment_approved VARCHAR(20) NOT NULL DEFAULT '1', comment_agent VARCHAR(255) NOT NULL DEFAULT '', comment_type VARCHAR(20) NOT NULL DEFAULT 'comment', comment_parent BIGINT NOT NULL DEFAULT 0, user_id BIGINT NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS {comments}_post ON {comments}(comment_post_ID);
CREATE INDEX IF NOT EXISTS {comments}_approved_date ON {comments}(comment_approved, comment_date_gmt);
CREATE INDEX IF NOT EXISTS {comments}_post_approved ON {comments}(comment_post_ID, comment_approved, comment_date_gmt);
CREATE INDEX IF NOT EXISTS {comments}_date ON {comments}(comment_date_gmt, comment_ID);
CREATE INDEX IF NOT EXISTS {comments}_parent ON {comments}(comment_parent);
CREATE INDEX IF NOT EXISTS {comments}_type_approved_date ON {comments}(comment_type, comment_approved, comment_date_gmt);
CREATE TABLE IF NOT EXISTS {links} (link_id BIGSERIAL PRIMARY KEY, link_url VARCHAR(255) NOT NULL DEFAULT '', link_name VARCHAR(255) NOT NULL DEFAULT '', link_image VARCHAR(255) NOT NULL DEFAULT '', link_target VARCHAR(25) NOT NULL DEFAULT '', link_description VARCHAR(255) NOT NULL DEFAULT '', link_visible VARCHAR(20) NOT NULL DEFAULT 'Y', link_owner BIGINT NOT NULL DEFAULT 1, link_rating BIGINT NOT NULL DEFAULT 0, link_updated VARCHAR(19) NOT NULL DEFAULT '0000-00-00 00:00:00', link_rel VARCHAR(255) NOT NULL DEFAULT '', link_notes TEXT NOT NULL DEFAULT '', link_rss VARCHAR(255) NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS {job_queue} (id BIGSERIAL PRIMARY KEY, queue VARCHAR(40) NOT NULL DEFAULT 'default', source VARCHAR(100) NOT NULL DEFAULT '', hook VARCHAR(120) NOT NULL DEFAULT '', args TEXT NOT NULL DEFAULT '[]', unique_key VARCHAR(190) NOT NULL DEFAULT '', status VARCHAR(20) NOT NULL DEFAULT 'pending', attempts BIGINT NOT NULL DEFAULT 0, max_attempts BIGINT NOT NULL DEFAULT 3, backoff VARCHAR(255) NOT NULL DEFAULT '', timeout BIGINT NOT NULL DEFAULT 120, available_at BIGINT NOT NULL DEFAULT 0, reserved_at BIGINT NOT NULL DEFAULT 0, reserved_by VARCHAR(64) NOT NULL DEFAULT '', created_at BIGINT NOT NULL DEFAULT 0, finished_at BIGINT NOT NULL DEFAULT 0, error TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS {job_queue}_due ON {job_queue}(status, available_at);
CREATE INDEX IF NOT EXISTS {job_queue}_unique ON {job_queue}(source, unique_key);
CREATE TABLE IF NOT EXISTS {rp_redirects} (id BIGSERIAL PRIMARY KEY, source VARCHAR(190) NOT NULL DEFAULT '' UNIQUE, target TEXT NOT NULL DEFAULT '', code BIGINT NOT NULL DEFAULT 301, hits BIGINT NOT NULL DEFAULT 0, last_hit BIGINT NOT NULL DEFAULT 0, note VARCHAR(255) NOT NULL DEFAULT '', created BIGINT NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS {options} (option_id BIGSERIAL PRIMARY KEY, option_name VARCHAR(191) NOT NULL DEFAULT '' UNIQUE, option_value TEXT NOT NULL DEFAULT '', autoload VARCHAR(20) NOT NULL DEFAULT 'yes');
CREATE TABLE IF NOT EXISTS {postmeta} (meta_id BIGSERIAL PRIMARY KEY, post_id BIGINT NOT NULL DEFAULT 0, meta_key VARCHAR(255) DEFAULT NULL, meta_value TEXT);
CREATE INDEX IF NOT EXISTS {postmeta}_post_id ON {postmeta}(post_id);
CREATE INDEX IF NOT EXISTS {postmeta}_meta_key ON {postmeta}(meta_key);
CREATE TABLE IF NOT EXISTS {posts} (ID BIGSERIAL PRIMARY KEY, post_author BIGINT NOT NULL DEFAULT 0, post_date VARCHAR(19) NOT NULL DEFAULT '0000-00-00 00:00:00', post_date_gmt VARCHAR(19) NOT NULL DEFAULT '0000-00-00 00:00:00', post_content TEXT NOT NULL DEFAULT '', post_title TEXT NOT NULL DEFAULT '', post_excerpt TEXT NOT NULL DEFAULT '', post_status VARCHAR(20) NOT NULL DEFAULT 'publish', comment_status VARCHAR(20) NOT NULL DEFAULT 'open', ping_status VARCHAR(20) NOT NULL DEFAULT 'open', post_password VARCHAR(255) NOT NULL DEFAULT '', post_name VARCHAR(200) NOT NULL DEFAULT '', to_ping TEXT NOT NULL DEFAULT '', pinged TEXT NOT NULL DEFAULT '', post_modified VARCHAR(19) NOT NULL DEFAULT '0000-00-00 00:00:00', post_modified_gmt VARCHAR(19) NOT NULL DEFAULT '0000-00-00 00:00:00', post_content_filtered TEXT NOT NULL DEFAULT '', post_parent BIGINT NOT NULL DEFAULT 0, guid VARCHAR(255) NOT NULL DEFAULT '', menu_order BIGINT NOT NULL DEFAULT 0, post_type VARCHAR(20) NOT NULL DEFAULT 'post', post_mime_type VARCHAR(100) NOT NULL DEFAULT '', comment_count BIGINT NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS {posts}_name ON {posts}(post_name);
CREATE INDEX IF NOT EXISTS {posts}_type_status_date ON {posts}(post_type, post_status, post_date, ID);
CREATE INDEX IF NOT EXISTS {posts}_parent ON {posts}(post_parent);
CREATE INDEX IF NOT EXISTS {posts}_author ON {posts}(post_author);
CREATE INDEX IF NOT EXISTS {posts}_status_gmt ON {posts}(post_status, post_date_gmt);
CREATE INDEX IF NOT EXISTS {posts}_type_date ON {posts}(post_type, post_date, ID);
CREATE TABLE IF NOT EXISTS {users} (ID BIGSERIAL PRIMARY KEY, user_login VARCHAR(60) NOT NULL DEFAULT '', user_pass VARCHAR(255) NOT NULL DEFAULT '', user_nicename VARCHAR(50) NOT NULL DEFAULT '', user_email VARCHAR(100) NOT NULL DEFAULT '', user_url VARCHAR(100) NOT NULL DEFAULT '', user_registered VARCHAR(19) NOT NULL DEFAULT '0000-00-00 00:00:00', user_activation_key VARCHAR(255) NOT NULL DEFAULT '', user_status BIGINT NOT NULL DEFAULT 0, display_name VARCHAR(250) NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS {users}_login ON {users}(user_login);
CREATE INDEX IF NOT EXISTS {users}_nicename ON {users}(user_nicename);
CREATE INDEX IF NOT EXISTS {users}_email ON {users}(user_email);
CREATE TABLE IF NOT EXISTS {usermeta} (umeta_id BIGSERIAL PRIMARY KEY, user_id BIGINT NOT NULL DEFAULT 0, meta_key VARCHAR(255) DEFAULT NULL, meta_value TEXT);
CREATE INDEX IF NOT EXISTS {usermeta}_user_id ON {usermeta}(user_id);
CREATE INDEX IF NOT EXISTS {usermeta}_meta_key ON {usermeta}(meta_key)
"#;

/// Generic metadata API shared by posts, users, terms and comments
/// (get_metadata / update_metadata / delete_metadata).
#[derive(Clone, Copy)]
pub enum MetaType {
    Post,
    User,
    Term,
    Comment,
}

impl MetaType {
    fn table(self) -> (&'static str, &'static str, &'static str) {
        match self {
            MetaType::Post => ("postmeta", "post_id", "meta_id"),
            MetaType::User => ("usermeta", "user_id", "umeta_id"),
            MetaType::Term => ("termmeta", "term_id", "meta_id"),
            MetaType::Comment => ("commentmeta", "comment_id", "meta_id"),
        }
    }
}

impl Db {
    pub fn get_meta(&self, mt: MetaType, id: i64, key: &str) -> Option<String> {
        // During a request: every meta of the object in one query, then from memory.
        if let Some(all) = crate::reqcache::meta(mt as u8, id, || self.load_all_meta(mt, id)) {
            return all.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        }
        let (t, col, idc) = mt.table();
        self.query_string(&format!("SELECT meta_value FROM {{{t}}} WHERE {col}=?1 AND meta_key=?2 ORDER BY {idc} LIMIT 1"), &params![id, key])
    }

    pub fn get_all_meta(&self, mt: MetaType, id: i64) -> Vec<(String, String)> {
        match crate::reqcache::meta(mt as u8, id, || self.load_all_meta(mt, id)) {
            Some(all) => (*all).clone(),
            None => self.load_all_meta(mt, id),
        }
    }

    fn load_all_meta(&self, mt: MetaType, id: i64) -> Vec<(String, String)> {
        let (t, col, idc) = mt.table();
        self.rows(&format!("SELECT meta_key, meta_value FROM {{{t}}} WHERE {col}=?1 ORDER BY {idc}"), &params![id]).iter().map(|r| (r.str(0), r.str(1))).collect()
    }

    /// Load the meta of many objects in one query for the rest of the request (a list of posts
    /// is about to be shown: update_meta_cache in WordPress).
    pub fn prime_meta(&self, mt: MetaType, ids: &[i64]) {
        let missing = crate::reqcache::meta_missing(mt as u8, ids);
        if missing.is_empty() {
            return;
        }
        let (t, col, idc) = mt.table();
        for chunk in missing.chunks(500) {
            let list = chunk.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            let rows = self.rows(&format!("SELECT {col}, meta_key, meta_value FROM {{{t}}} WHERE {col} IN ({list}) ORDER BY {idc}"), &[]);
            let mut by: std::collections::HashMap<i64, Vec<(String, String)>> = chunk.iter().map(|i| (*i, Vec::new())).collect();
            for r in &rows {
                if let Some(v) = by.get_mut(&r.i64(0)) {
                    v.push((r.str(1), r.str(2)));
                }
            }
            for (id, all) in by {
                crate::reqcache::put_meta(mt as u8, id, all);
            }
        }
    }

    pub fn update_meta(&self, mt: MetaType, id: i64, key: &str, value: &str) {
        let (t, col, _) = mt.table();
        // Update first (rows matched, also on MySQL with CLIENT_FOUND_ROWS), then add it in one
        // statement only if still missing: two requests saving at once don't leave two rows.
        let update = || self.execute(&format!("UPDATE {{{t}}} SET meta_value=?1 WHERE {col}=?2 AND meta_key=?3"), &params![value, id, key]).unwrap_or(0);
        // Not added: another request added it first (or the lock was busy), so this value
        // replaces theirs, as the later save does in WordPress.
        // Still nothing to update after a failed add (the lock timed out): added without the
        // check, so the value is never lost.
        if update() == 0 && !self.add_meta(mt, id, key, value, true) && update() == 0 {
            self.add_meta(mt, id, key, value, false);
        }
    }

    /// Every value of a key, oldest first (WordPress's get_*_meta with $single false).
    pub fn get_meta_values(&self, mt: MetaType, id: i64, key: &str) -> Vec<String> {
        self.get_all_meta(mt, id).into_iter().filter(|(k, _)| k == key).map(|(_, v)| v).collect()
    }

    /// add_metadata(): one more value for the key; with `unique`, only if the key has none.
    /// Returns whether it was added.
    pub fn add_meta(&self, mt: MetaType, id: i64, key: &str, value: &str, unique: bool) -> bool {
        let (t, col, _) = mt.table();
        if unique {
            // A run-once lock ("process this order once"): the check and the insert run under a
            // lock held until the transaction ends, so two requests at the same moment can't both
            // add it. SQLite's transaction takes the write lock at its start; PostgreSQL takes an
            // advisory lock for the key, MySQL a named lock (released after the commit). Not a
            // locking read: on a missing row InnoDB's gap lock makes inserts for other posts
            // deadlock. Inside a caller's transaction that already read InnoDB tables, MySQL's
            // check below sees that transaction's snapshot, so a row committed since can be
            // missed; plain calls (the usual case) start their own transaction here.
            let name = format!("rp_meta_{}", &crate::util::sha256_hex(format!("{}|{t}|{id}|{key}", self.prefix).as_bytes())[..24]);
            return self
                .transaction(|| {
                    match self.dialect {
                        Dialect::Postgres => {
                            let n = i64::from_str_radix(&name[8..23], 16).unwrap_or(0);
                            self.try_rows("SELECT pg_advisory_xact_lock(?1)", &[Val::Int(n)])?;
                        }
                        Dialect::Mysql => {
                            if self.query_i64("SELECT GET_LOCK(?1, 10)", &params![name.as_str()]) != 1 {
                                return Err("busy".to_string());
                            }
                            MYSQL_LOCKS.with(|l| l.borrow_mut().push(name.clone()));
                        }
                        Dialect::Sqlite => {}
                    }
                    let taken = self.try_rows(&format!("SELECT 1 FROM {{{t}}} WHERE {col}=?1 AND meta_key=?2 LIMIT 1"), &params![id, key])?;
                    if !taken.is_empty() {
                        return Ok(false);
                    }
                    self.insert(&format!("INSERT INTO {{{t}}} ({col}, meta_key, meta_value) VALUES (?1, ?2, ?3)"), &params![id, key, value])?;
                    Ok(true)
                })
                .unwrap_or(false);
        }
        self.insert(&format!("INSERT INTO {{{t}}} ({col}, meta_key, meta_value) VALUES (?1, ?2, ?3)"), &params![id, key, value]).is_ok()
    }

    /// update_metadata() with $prev_value: only the rows holding that value. Returns whether any changed.
    pub fn update_meta_where(&self, mt: MetaType, id: i64, key: &str, value: &str, prev: &str) -> bool {
        let (t, col, _) = mt.table();
        let n = self.execute(&format!("UPDATE {{{t}}} SET meta_value=?1 WHERE {col}=?2 AND meta_key=?3 AND meta_value=?4"), &params![value, id, key, prev]).unwrap_or(0);
        n > 0
    }

    /// delete_metadata() with $meta_value: only the rows holding that value.
    pub fn delete_meta_value(&self, mt: MetaType, id: i64, key: &str, value: &str) {
        let (t, col, _) = mt.table();
        let _ = self.execute(&format!("DELETE FROM {{{t}}} WHERE {col}=?1 AND meta_key=?2 AND meta_value=?3"), &params![id, key, value]);
    }

    pub fn delete_meta(&self, mt: MetaType, id: i64, key: &str) {
        let (t, col, _) = mt.table();
        let _ = self.execute(&format!("DELETE FROM {{{t}}} WHERE {col}=?1 AND meta_key=?2"), &params![id, key]);
    }

    pub fn delete_all_meta(&self, mt: MetaType, id: i64) {
        let (t, col, _) = mt.table();
        let _ = self.execute(&format!("DELETE FROM {{{t}}} WHERE {col}=?1"), &params![id]);
    }
}

#[cfg(test)]
mod tests {
    /// Postgres dates read as text are ISO whatever the server's DateStyle (plugins' DATE()).
    #[test]
    fn postgres_dates_as_iso_text() {
        let app = crate::testsite::site("db-pg-datestyle");
        if app.db.dialect != Dialect::Postgres {
            return;
        }
        let _ = app.db.execute("ALTER DATABASE CURRENT SET DateStyle TO 'SQL, DMY'", &[]);
        for _ in 0..3 {
            assert_eq!(app.db.rows("SELECT CAST(TIMESTAMP '2026-03-04 10:00:00' AS TEXT)", &[])[0].str(0), "2026-03-04 10:00:00");
        }
        let _ = app.db.execute("ALTER DATABASE CURRENT RESET DateStyle", &[]);
    }

    /// Postgres NUMERIC (SUM of integers, DECIMAL columns) read exactly.
    #[test]
    fn numeric_text_decodes() {
        let enc = |weight: i16, sign: u16, dscale: u16, digits: &[u16]| {
            let mut b = Vec::new();
            for w in [digits.len() as u16, weight as u16, sign, dscale] {
                b.extend(w.to_be_bytes());
            }
            for d in digits {
                b.extend(d.to_be_bytes());
            }
            super::numeric_text(&b).unwrap()
        };
        assert_eq!(enc(0, 0, 0, &[12]), "12");
        assert_eq!(enc(0, 0, 2, &[19, 5000]), "19.50");
        assert_eq!(enc(1, 0, 0, &[1234, 5678]), "12345678");
        assert_eq!(enc(2, 0, 0, &[1]), "100000000");
        assert_eq!(enc(-1, 0x4000, 4, &[1]), "-0.0001");
        assert_eq!(enc(-2, 0, 8, &[12]), "0.00000012");
        assert_eq!(enc(0, 0, 0, &[]), "0");
        assert_eq!(enc(0, 0x4000, 8, &[26, 1234, 5000]), "-26.12345000");
    }
    use super::*;
    #[test]
    fn placeholders() {
        let db = Db {
            backend: Backend::Sqlite { path: PathBuf::new(), read_only: false, pool: Mutex::new(SqlitePool::default()), freed: parking_lot::Condvar::new() },
            dialect: Dialect::Mysql,
            prefix: "wp_".into(),
            description: String::new(),
            read_only: false,
        };
        let (sql, p) = db.translate("SELECT * FROM {posts} WHERE a=?2 AND b=?1 AND c='?' AND d=?2", &params![1i64, "x"]);
        assert_eq!(sql, "SELECT * FROM wp_posts WHERE a=? AND b=? AND c='?' AND d=?");
        assert_eq!(p, vec![Val::Text("x".into()), Val::Int(1), Val::Text("x".into())]);
        let db = Db { dialect: Dialect::Postgres, ..db };
        let (sql, _) = db.translate("x=? AND y=?", &params![1i64, 2i64]);
        assert_eq!(sql, "x=$1 AND y=$2");
        // Unknown braces stay, text between placeholders is copied whole (UTF-8 too).
        let db = Db { dialect: Dialect::Sqlite, ..db };
        let (sql, _) = db.translate("SELECT '{x} é?' , {postmeta}.a FROM {posts} WHERE t='ünï' AND a=? AND b=?", &params![1i64, 2i64]);
        assert_eq!(sql, "SELECT '{x} é?' , wp_postmeta.a FROM wp_posts WHERE t='ünï' AND a=?1 AND b=?2");
        assert_eq!(db.sql("{nope} {users}{"), "{nope} wp_users{");
    }
}

#[cfg(test)]
mod read_only_tests {
    use super::*;

    #[test]
    fn mysql_sessions_are_read_only() {
        assert!(!mysql_init(false).iter().any(|s| s.contains("READ ONLY")));
        let ro = mysql_init(true);
        assert_eq!(ro.last(), Some(&"SET SESSION TRANSACTION READ ONLY"));
        assert!(!mysql_pool_opts("mysql://u@h/db").reset_connection(), "pooled connections aren't reset");
        assert!(mysql_pool_opts("mysql://u@h/db?reset_connection=true").reset_connection(), "unless the URL asks");
        assert!(ro.contains(&"SET SESSION sql_mode = 'NO_BACKSLASH_ESCAPES'"), "the usual settings stay");
    }

    #[test]
    fn postgres_connections_are_read_only() {
        let u = pg_read_only_url("postgres://u:p@db.example.com:5432/wp");
        assert_eq!(u, "postgres://u:p@db.example.com:5432/wp?options=-c%20default_transaction_read_only%3Don");
        let cfg: postgres::Config = u.parse().unwrap();
        assert_eq!(cfg.get_options(), Some("-c default_transaction_read_only=on"));
        // Other parameters stay; options the URL already had are kept after ours.
        let u = pg_read_only_url("postgres://u@h/wp?sslmode=require&options=-c%20search_path%3Dwp");
        let cfg: postgres::Config = u.parse().unwrap();
        assert_eq!(cfg.get_options(), Some("-c default_transaction_read_only=on -c search_path=wp"));
        assert_eq!(cfg.get_ssl_mode(), postgres::config::SslMode::Require);
        // Through TLS setup and the local socket rewrite, the option survives.
        let (tls_url, _) = pg_tls(&pg_read_only_url("postgres://u@localhost/wp?sslmode=verify-full")).unwrap();
        assert!(tls_url.contains("options=-c%20default_transaction_read_only%3Don"), "{tls_url}");
        let sock = pg_local_socket(&pg_read_only_url("postgres://u@localhost/wp"), |p| p == "/run/postgresql/.s.PGSQL.5432").unwrap();
        assert!(sock.ends_with("/wp?options=-c%20default_transaction_read_only%3Don"), "{sock}");
    }
}

#[cfg(test)]
mod socket_tests {
    #[test]
    #[cfg(unix)]
    fn local_postgres_uses_its_socket() {
        let yes = |p: &str| p == "/var/run/postgresql/.s.PGSQL.5432";
        assert_eq!(super::pg_local_socket("postgres://u:p@localhost/db", yes).as_deref(), Some("postgres://u:p@%2Fvar%2Frun%2Fpostgresql:5432/db"));
        assert_eq!(super::pg_local_socket("postgresql://u@127.0.0.1:5432/db?sslmode=prefer", yes).as_deref(), Some("postgresql://u@%2Fvar%2Frun%2Fpostgresql:5432/db?sslmode=prefer"));
        assert!(super::pg_local_socket("postgres://u:p@db.example.com/db", yes).is_none());
        assert!(super::pg_local_socket("postgres://u:p@localhost/db?sslmode=require", yes).is_none());
        assert!(super::pg_local_socket("postgres://u:p@localhost:6543/db", yes).is_none());
        let cfg: postgres::Config = "postgres://u:p@%2Fvar%2Frun%2Fpostgresql:5432/db".parse().unwrap();
        assert!(matches!(cfg.get_hosts().first(), Some(postgres::config::Host::Unix(p)) if p == std::path::Path::new("/var/run/postgresql")));
    }
}

#[cfg(test)]
mod plan_tests {
    use super::*;

    /// Writes in a transaction are seen by other connections only at COMMIT, so the content
    /// generation moves again then: a page or count built from the old rows before the commit
    /// is never served afterwards.
    #[test]
    fn commit_marks_content_changed() {
        let app = crate::testsite::site("db-commit-gen");
        let mut inside = 0;
        app.db
            .transaction(|| {
                app.db.insert(
                    "INSERT INTO {posts} (post_title, post_content, post_excerpt, to_ping, pinged, post_content_filtered, post_status, post_type) VALUES ('t', '', '', '', '', '', 'publish', 'post')",
                    &[],
                )?;
                inside = crate::cache::page_generation();
                Ok(())
            })
            .unwrap();
        assert!(inside > 0);
        assert!(crate::cache::page_generation() > inside, "COMMIT moves the generation");
    }

    /// A post's approved comments: SQLite has no planner stats unless someone runs ANALYZE, and
    /// without them it walked the approved/date index over every comment on the site (40 ms
    /// a single page at 50k comments). The post/approved/date index makes the plan obvious.
    #[test]
    fn post_comments_use_post_index() {
        let app = crate::testsite::site("db-plan");
        if app.db.dialect != Dialect::Sqlite {
            return; // MySQL/Postgres keep their own statistics
        }
        let plan: Vec<String> = app
            .db
            .rows("EXPLAIN QUERY PLAN SELECT comment_ID FROM {comments} WHERE comment_post_ID=?1 AND comment_approved='1' ORDER BY comment_date_gmt ASC, comment_ID ASC", &params![1i64])
            .iter()
            .map(|r| r.str(3))
            .collect();
        let index = format!("{}comments_post_approved", app.db.prefix);
        assert!(plan.iter().any(|d| d.contains(&index) && d.contains("comment_post_ID=?")), "plan: {plan:?}");
    }

    /// A cached statement is compiled once, not again each time it is used with new values.
    #[test]
    fn cached_statements_are_not_compiled_again() {
        let app = crate::testsite::site("db-reprepare");
        if app.db.dialect != Dialect::Sqlite {
            return;
        }
        let q = "SELECT ID FROM {posts} WHERE post_title LIKE ?1 AND ID > ?2 ORDER BY ID LIMIT ?3";
        for i in 0..5i64 {
            app.db.rows(q, &params![format!("a{i}%"), i, i + 1]);
        }
        let (sql, _) = app.db.translate(q, &[]);
        let n = app.db.with_sqlite(|c| Ok(c.prepare_cached(&sql).map_err(|e| e.to_string())?.get_status(rusqlite::StatementStatus::RePrepare))).unwrap();
        assert_eq!(n, 0, "compiled again {n} times");
    }

    /// MySQL: a post's comments go through the post index, not the approved/date one (which
    /// walked about half of all comments for every post's list).
    #[test]
    fn mysql_post_comments_use_post_index() {
        let app = crate::testsite::site("db-mysql-hint");
        if app.db.dialect != Dialect::Mysql {
            assert_eq!(app.db.force_index("comments", "comment_post_ID"), "");
            return;
        }
        assert_eq!(app.db.force_index("comments", "comment_post_ID"), " FORCE INDEX (`comment_post_ID`)");
        assert_eq!(app.db.force_index("comments", "no_such_index"), "");
        let q = format!(
            "EXPLAIN SELECT comment_ID FROM {}{} WHERE comment_post_ID=1 AND comment_approved='1' ORDER BY comment_date_gmt DESC, comment_ID DESC LIMIT 10",
            app.db.t("comments"),
            app.db.force_index("comments", "comment_post_ID")
        );
        let keys: Vec<String> = app.db.rows(&q, &[]).iter().map(|r| r.str(5)).collect();
        assert_eq!(keys, ["comment_post_ID"]);
        // Recent public comments walk the date index newest first, checking each one's post.
        let q = format!(
            "EXPLAIN SELECT comment_ID FROM {c}{h} WHERE comment_approved='1' AND EXISTS (SELECT 1 FROM {p} cp WHERE cp.ID=comment_post_ID AND cp.post_status='publish' AND cp.post_password='') ORDER BY comment_date_gmt DESC, comment_ID DESC LIMIT 5",
            c = app.db.t("comments"),
            p = app.db.t("posts"),
            h = app.db.force_index("comments", "comment_approved_date_gmt")
        );
        let rows = app.db.rows(&q, &[]);
        let comments = rows.iter().find(|r| r.str(2) == app.db.t("comments")).map(|r| r.str(5));
        assert_eq!(comments.as_deref(), Some("comment_approved_date_gmt"));
    }

    /// Postgres keeps each statement prepared; a table changed underneath ("cached plan must not
    /// change result type") still answers, with the new columns. The admin comments list has an
    /// index in date order, so it doesn't sort every comment.
    #[test]
    fn postgres_kept_statements_follow_table_changes() {
        let app = crate::testsite::site("db-pg-kept");
        if app.db.dialect != Dialect::Postgres {
            return;
        }
        let t = app.db.t("pg_kept_test");
        let _ = app.db.execute(&format!("DROP TABLE IF EXISTS {t}"), &[]);
        let _ = app.db.execute(&format!("CREATE TABLE {t} (a BIGINT)"), &[]);
        let _ = app.db.execute(&format!("INSERT INTO {t} (a) VALUES (1)"), &[]);
        let q = format!("SELECT * FROM {t}");
        for _ in 0..3 {
            assert_eq!(app.db.rows(&q, &[])[0].i64(0), 1);
        }
        let _ = app.db.execute(&format!("ALTER TABLE {t} ADD COLUMN b VARCHAR(10) NOT NULL DEFAULT 'x'"), &[]);
        let rows = app.db.rows(&q, &[]);
        assert_eq!((rows[0].i64(0), rows[0].str(1)), (1, "x".to_string()));
        let _ = app.db.execute(&format!("DROP TABLE {t}"), &[]);
        let idx = app.db.rows("SELECT indexdef FROM pg_indexes WHERE tablename=$1", &[Val::Text(app.db.t("comments"))]);
        assert!(idx.iter().any(|r| r.str(0).contains("(comment_date_gmt, comment_id)")), "{:?}", idx.iter().map(|r| r.str(0)).collect::<Vec<_>>());
    }

    /// The search index of an existing site is built in short batches while posts are saved,
    /// edited and deleted; when done it matches the posts exactly (FTS5's own check), and search
    /// gives the same answers before (LIKE) and after. Turned off, it is removed.
    #[test]
    fn search_index_built_in_batches_while_posts_change() {
        let app = crate::testsite::site("db-fts-batches");
        if app.db.dialect != Dialect::Sqlite {
            return;
        }
        let t = app.db.t("posts_search");
        let post = |title: &str| {
            app.save_post(crate::posts::PostInput { title: Some(title.into()), content: Some(format!("<p>{title} body</p>")), status: Some("publish".into()), ..Default::default() }).unwrap()
        };
        let ids: Vec<i64> = (0..9).map(|i| post(&format!("Batchword{i}"))).collect();
        // As on a site upgraded with posts already there: an empty index, nothing built yet.
        app.db.execute(&format!("INSERT INTO {t}({t}) VALUES ('delete-all')"), &[]).unwrap();
        app.db.execute(&format!("UPDATE {t}_state SET upto = 0"), &[]).unwrap();
        SEARCH_INDEX.lock().remove(&app.db.index_key());
        assert!(!app.db.has_search_index());
        let found = |s: &str| app.query_posts(&crate::posts::PostQuery { search: Some(s.into()), ..Default::default() }).0.iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(found("batchword3"), [ids[3]], "LIKE meanwhile");
        let step = || app.db.build_search_index_batches(std::time::Duration::ZERO, 2);
        assert!(!step());
        // Changes during the build: below the mark, above it, new, deleted.
        app.save_post(crate::posts::PostInput { id: ids[0], title: Some("Renamedzero".into()), ..Default::default() }).unwrap();
        app.save_post(crate::posts::PostInput { id: ids[7], title: Some("Renamedseven".into()), ..Default::default() }).unwrap();
        let late = post("Latecomer");
        app.db.execute("DELETE FROM {posts} WHERE ID=?1", &params![ids[1]]).unwrap();
        app.db.execute("DELETE FROM {posts} WHERE ID=?1", &params![ids[8]]).unwrap();
        let mut n = 0;
        while !step() {
            n += 1;
            assert!(n < 100);
        }
        assert!(app.db.has_search_index());
        app.db.execute(&format!("INSERT INTO {t}({t}, rank) VALUES ('integrity-check', 1)"), &[]).expect("index matches the posts");
        assert_eq!(found("renamedzero"), [ids[0]]);
        assert_eq!(found("renamedseven"), [ids[7]]);
        assert_eq!(found("latecomer"), [late]);
        assert_eq!(found("batchword0"), [ids[0]], "still in its body");
        assert!(found("batchword1").is_empty() && found("batchword8").is_empty());
        // Saved after: kept in step.
        let after = post("Afterword");
        assert_eq!(found("afterword"), [after]);
        app.db.execute(&format!("INSERT INTO {t}({t}, rank) VALUES ('integrity-check', 1)"), &[]).unwrap();
        // Off: removed, search still works; on again: rebuilt.
        app.db.execute("INSERT INTO {options} (option_name, option_value) VALUES ('rp_search_index', '0')", &[]).unwrap();
        app.db.ensure_search_index().unwrap();
        assert!(!app.db.table_exists("posts_search") && !app.db.has_search_index());
        assert_eq!(found("afterword"), [after]);
        app.save_post(crate::posts::PostInput { id: after, title: Some("Afterword two".into()), ..Default::default() }).unwrap();
        app.db.execute("DELETE FROM {options} WHERE option_name='rp_search_index'", &[]).unwrap();
        app.db.ensure_search_index().unwrap();
        assert!(app.db.has_search_index());
        assert_eq!(found("afterword two"), [after]);
        assert!(!app.db.is_search_index_table(&app.db.t("posts_search_log")) && app.db.is_search_index_table(&format!("{t}_state")));
    }

    /// The schema runs once per change of it, not on every start; a changed schema (an index
    /// added in an update) is applied, on MySQL to existing tables too.
    #[test]
    fn schema_applied_once_per_change() {
        let app = crate::testsite::site("db-schema-version");
        let has = |name: &str| match app.db.dialect {
            Dialect::Mysql => !app.db.rows(&format!("SHOW INDEX FROM {} WHERE Key_name = ?1", app.db.t("posts")), &params![name]).is_empty(),
            Dialect::Sqlite => app.db.query_i64("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name=?1", &params![app.db.t(&format!("posts_{name}"))]) > 0,
            Dialect::Postgres => app.db.query_i64("SELECT COUNT(*) FROM pg_indexes WHERE indexname=?1", &params![app.db.t(&format!("posts_{name}")).to_lowercase()]) > 0,
        };
        assert!(has("status_gmt"));
        let drop = match app.db.dialect {
            Dialect::Mysql => format!("ALTER TABLE {} DROP INDEX status_gmt", app.db.t("posts")),
            _ => format!("DROP INDEX {}", app.db.t("posts_status_gmt")),
        };
        app.db.execute(&drop, &[]).unwrap();
        app.db.create_schema().unwrap();
        assert!(!has("status_gmt"), "unchanged schema: not run again");
        // Many processes starting at once after an update: none fails.
        app.db.execute("UPDATE {options} SET option_value='older' WHERE option_name='rp_schema_version'", &[]).unwrap();
        std::thread::scope(|sc| {
            let hs: Vec<_> = (0..6).map(|_| sc.spawn(|| app.db.create_schema())).collect();
            for h in hs {
                h.join().unwrap().unwrap();
            }
        });
        assert!(has("status_gmt"), "changed schema: applied");
        // A table gone (a partial restore): the schema runs again and brings it back.
        app.db.execute(&format!("DROP TABLE {}", app.db.t("rp_redirects")), &[]).unwrap();
        app.db.create_schema().unwrap();
        assert!(app.db.table_exists("rp_redirects"));
    }

    /// The three schemas index the same columns (MySQL may have more: WordPress's own), so a
    /// query fast on one database isn't a full scan on another.
    #[test]
    fn schemas_have_the_same_indexes() {
        fn norm(table: &str, cols: &str) -> String {
            let cols: Vec<String> = cols.split(',').map(|c| c.trim().split('(').next().unwrap().trim().to_lowercase()).collect();
            format!("{}({})", table.trim_matches(|c| c == '{' || c == '}'), cols.join(","))
        }
        fn create_index(schema: &str) -> std::collections::BTreeSet<String> {
            let re = regex::Regex::new(r"CREATE INDEX IF NOT EXISTS \S+ ON (\{\w+\})\(([^)]*)\)").unwrap();
            re.captures_iter(schema).map(|c| norm(&c[1], &c[2])).collect()
        }
        let sqlite = create_index(SCHEMA_SQLITE);
        let pg = create_index(SCHEMA_POSTGRES);
        let key = regex::Regex::new(r"(?:^|, )KEY \w+ \(((?:[^()]|\(\d+\))*)\)").unwrap();
        let mut mysql = std::collections::BTreeSet::new();
        for line in SCHEMA_MYSQL.lines().filter(|l| l.starts_with("CREATE TABLE")) {
            let table = line.split_whitespace().nth(5).unwrap();
            for c in key.captures_iter(line) {
                mysql.insert(norm(table, &c[1]));
            }
        }
        for (t, _, cols) in MYSQL_EXTRA_INDEXES {
            mysql.insert(norm(t, cols));
        }
        // InnoDB ends every MySQL index with the primary key: (comment_date_gmt) is (comment_date_gmt, comment_ID).
        let without_pk = |i: &str| i.replace(",comment_id)", ")").replace(",id)", ")");
        let missing = |name: &str, have: &std::collections::BTreeSet<String>| -> Vec<String> {
            sqlite.iter().filter(|i| !have.contains(*i) && !(name == "MySQL" && have.contains(&without_pk(i)))).map(|i| format!("{name} lacks {i}")).collect()
        };
        let mut gaps = missing("Postgres", &pg);
        gaps.extend(missing("MySQL", &mysql));
        gaps.extend(pg.iter().filter(|i| !sqlite.contains(*i)).map(|i| format!("SQLite lacks {i}")));
        assert!(gaps.is_empty(), "{gaps:#?}");
    }

    fn plan(app: &crate::app::App, q: &str, p: &[Val]) -> String {
        app.db.rows(&format!("EXPLAIN QUERY PLAN {q}"), p).iter().map(|r| r.str(3)).collect::<Vec<_>>().join(" | ")
    }

    /// A post's terms start from its relationships, not from every term of the taxonomy (a site's
    /// thousands of tags, each looked up for the post); a term by slug goes through the slug index.
    #[test]
    fn post_terms_and_term_slugs_use_their_indexes() {
        let app = crate::testsite::site("db-plan-terms");
        if app.db.dialect != Dialect::Sqlite {
            return;
        }
        for (objects, taxonomies, p) in [("=?1", "=?2", params![1i64, "post_tag"]), ("IN (1,2,3,4,5,6,7,8,9,10)", "IN (?1,?2)", params!["category", "post_tag"])] {
            let q = plan(&app, &app.object_terms_sql(objects, taxonomies), &p);
            assert!(q.starts_with("SEARCH tr "), "{q}");
            assert!(!q.contains("_taxonomy_taxonomy"), "{q}");
        }
        let id = app.insert_term("Rust Lang", "post_tag", "", "", 0).unwrap().term_id;
        assert_eq!(app.get_term_by("slug", "rust-lang", "post_tag").map(|t| t.term_id), Some(id));
        assert_eq!(app.get_term_by("slug", "RUST-LANG", "post_tag").map(|t| t.term_id), Some(id), "case is still ignored");
    }

    /// A page by path goes through the name index (not the parent index, which every top-level
    /// post shares), and the scheduled-post check through status and date (not a table scan).
    #[test]
    fn page_path_and_due_check_use_their_indexes() {
        let app = crate::testsite::site("db-plan-2");
        if app.db.dialect != Dialect::Sqlite {
            return;
        }
        let p = plan(&app, "SELECT ID FROM {posts} WHERE post_name=?1 AND post_type=?2 AND +post_parent=?3 AND post_status<>'trash' ORDER BY ID LIMIT 1", &params!["a", "page", 0i64]);
        assert!(p.contains(&format!("{}posts_name", app.db.prefix)), "{p}");
        let p = plan(&app, "SELECT ID FROM {posts} WHERE post_status='future' AND post_date_gmt<=?1", &params!["2030-01-01 00:00:00"]);
        assert!(p.contains(&format!("{}posts_status_gmt", app.db.prefix)), "{p}");
        // The page lookup itself still answers by path.
        let parent = app
            .save_post(crate::posts::PostInput { post_type: Some("page".into()), title: Some("Parent".into()), name: Some("parent".into()), status: Some("publish".into()), ..Default::default() })
            .unwrap();
        let child = app
            .save_post(crate::posts::PostInput {
                post_type: Some("page".into()),
                title: Some("Child".into()),
                name: Some("child".into()),
                parent: Some(parent),
                status: Some("publish".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(app.get_page_by_path("parent/child", "page").map(|p| p.id), Some(child));
        assert_eq!(app.get_page_by_path("child", "page").map(|p| p.id), None, "a child isn't found at the top level");
    }
}

#[cfg(test)]
mod audit_tests {
    use super::*;
    use serde_json::json;

    /// Found in the database audit (2026-12): term pages cut by the database, date archives as
    /// ranges, meta written once, an unchanged update still counted, mixed-case prefixes.
    #[test]
    fn terms_dates_meta_and_counts_on_every_database() {
        let app = crate::testsite::site("db-audit");
        for n in ["Delta", "alpha", "Charlie", "bravo 100%"] {
            app.insert_term(n, "post_tag", "", "", 0).unwrap();
        }
        let q = |search: Option<&str>, limit: i64, offset: i64| crate::terms::TermQuery { search: search.map(String::from), limit, offset, ..Default::default() };
        let (page, total) = app.get_terms("post_tag", &q(None, 2, 1));
        assert_eq!((page.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), total), (vec!["bravo 100%", "Charlie"], 4), "by name ignoring case, then a page");
        assert_eq!(app.get_terms("post_tag", &q(Some("100%"), 10, 0)).1, 1);
        assert_eq!(app.get_terms("post_tag", &q(Some("_"), 10, 0)).1, 0, "LIKE characters are literal");
        // Year, month and day archives.
        crate::app::set_current_user(1);
        let mk = |date: &str| app.save_post(crate::posts::PostInput { title: Some(date.into()), status: Some("publish".into()), date: Some(date.into()), ..Default::default() }).unwrap();
        let (a, b, c) = (mk("2025-12-31 23:59:59"), mk("2026-02-28 12:00:00"), mk("2026-03-01 00:00:00"));
        crate::app::set_current_user(0);
        let ids = |y: Option<i32>, m: Option<u32>, d: Option<u32>| {
            let q = crate::posts::PostQuery { year: y, month: m, day: d, per_page: -1, ..Default::default() };
            let mut v: Vec<i64> = app.query_posts(&q).0.into_iter().map(|p| p.id).filter(|i| [a, b, c].contains(i)).collect();
            v.sort();
            v
        };
        assert_eq!(ids(Some(2026), None, None), vec![b, c]);
        assert_eq!(ids(Some(2026), Some(2), None), vec![b]);
        assert_eq!(ids(Some(2025), Some(12), Some(31)), vec![a]);
        assert_eq!(ids(Some(2026), Some(2), Some(30)), Vec::<i64>::new(), "no such day");
        assert_eq!(ids(None, Some(3), None), vec![c], "a month without a year");
        // Sticky posts first, then the others, paged as one list.
        app.update_option_json("sticky_posts", &json!([a]));
        let page = |n: i64, per: i64| {
            let q = crate::posts::PostQuery { year: Some(2026), sticky_first: true, per_page: per, page: n, ..Default::default() };
            let (p, t) = app.query_posts(&q);
            (p.into_iter().map(|p| p.id).collect::<Vec<_>>(), t)
        };
        assert_eq!(page(1, 2), (vec![b, c].into_iter().rev().collect::<Vec<_>>(), 2), "a sticky post outside the query isn't added");
        let all = |n: i64, per: i64| {
            let q = crate::posts::PostQuery { include: vec![a, b, c], sticky_first: true, per_page: per, page: n, ..Default::default() };
            let (p, t) = app.query_posts(&q);
            (p.into_iter().map(|p| p.id).collect::<Vec<_>>(), t)
        };
        assert_eq!(all(1, 2), (vec![a, c], 3), "sticky first, then the newest");
        assert_eq!(all(2, 2), (vec![b], 3));
        assert_eq!(all(1, -1), (vec![a, c, b], 3));
        app.update_option_json("sticky_posts", &json!([]));
        // Meta: one row however it's written, unique adds once, an unchanged update counts.
        app.db.update_meta(MetaType::Post, a, "zz_k", "1");
        app.db.update_meta(MetaType::Post, a, "zz_k", "2");
        assert_eq!(app.db.get_meta_values(MetaType::Post, a, "zz_k"), vec!["2".to_string()]);
        assert!(app.db.add_meta(MetaType::Post, b, "zz_once", "x", true));
        assert!(!app.db.add_meta(MetaType::Post, b, "zz_once", "y", true));
        assert_eq!(app.db.get_meta_values(MetaType::Post, b, "zz_once"), vec!["x".to_string()]);
        assert_eq!(app.db.execute("UPDATE {postmeta} SET meta_value=?1 WHERE post_id=?2 AND meta_key=?3", &params!["x", b, "zz_once"]).unwrap(), 1, "rows matched, also on MySQL");
        app.update_option("zz_opt", "1");
        app.update_option("zz_opt", "2");
        assert_eq!(app.db.query_i64("SELECT COUNT(*) FROM {options} WHERE option_name='zz_opt'", &[]), 1);
    }

    /// PostgreSQL keeps unquoted names in lower case: a prefix with capitals is still installed.
    #[test]
    fn table_names_are_found_as_the_database_keeps_them() {
        let app = crate::testsite::site_with("db-audit-case", |c| c.table_prefix = format!("Mx{}", c.table_prefix));
        let db = &app.db;
        assert!(db.table_exists("posts"));
        assert!(app.is_installed(), "a prefix with capitals is installed");
        assert_eq!(db.catalog_name("Mx_posts"), if db.dialect == Dialect::Postgres { "mx_posts" } else { "Mx_posts" });
    }
}
