//! Full-page cache for visitors who aren't logged in, like WordPress page-cache plugins: a public
//! page is rendered once and served from memory until something it may show changes.
//!
//! * Only GET/HEAD requests for public pages, without RustPress cookies (login, commenter,
//!   protected-post password, preview, safe mode) or credentials, and with a short query string.
//! * Only complete 200 HTML/XML responses that don't set cookies or say `no-store`, and only when
//!   no plugin vetoes it (`rp_page_cacheable` filter, false for per-visitor pages).
//! * Any write to content, comments, terms, users or public settings empties it at once
//!   (`content_changed`); entries also expire after `rp_page_cache_ttl` seconds (600).
//! * Bounded: 2000 pages or 64 MB (in 16 parts by key, each with its own lock), oldest dropped
//!   first. Off with option `rp_page_cache` = 0.
//! * Text pages of 1 KB or more are also kept as gzip and brotli, compressed once when stored
//!   (the copies count toward the 64 MB). Each visitor gets the copy Accept-Encoding asks for,
//!   with Content-Encoding and `Vary: Accept-Encoding`; the server's compression layer leaves
//!   responses that already have a Content-Encoding alone. Compressing these is safe from
//!   BREACH-style attacks: a shared page holds nothing secret (pages that set a cookie, say
//!   private/no-store, or are made for a signed-in user, a commenter or a preview are never kept;
//!   CSRF tokens come from `/rp-csrf` and a cookie, not the page), so its size tells an attacker
//!   nothing they couldn't fetch themselves.
//! * One render per page at a time: requests that miss the same page while it is being rendered
//!   wait (up to 10 s) and get it, if it may be shared; otherwise, or if the render fails, each
//!   renders its own.
//! * With a cache server (`cache_url`: Redis, Valkey, Memcached) pages are also kept there, so
//!   every server behind a load balancer shares them, and invalidation reaches all of them
//!   (within a second). Only the page as rendered goes there; each server compresses its own
//!   copies once and keeps them in memory until the page would expire.
//! * Plugins: `rp_page_cache_key` (vary the cache, e.g. by a currency cookie), `rp_page_cache_ttl`,
//!   `rp_page_cacheable`, and the `rp_cache_purged` action (purge a CDN when pages go stale).

use crate::app::App;
use crate::http::{Req, Resp};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::Write as _;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_ENTRIES: usize = 2000;
/// Every copy of a page counts (the page as rendered and its gzip and brotli copies).
const MAX_BYTES: usize = 64 << 20;
/// Text pages at least this big are also kept compressed.
const COMPRESS_MIN: usize = 1024;
/// How long requests for a page that is being rendered wait for it before rendering it themselves.
const WAIT_FOR_RENDER: Duration = Duration::from_secs(10);

/// A cached page: as rendered, and (text pages of 1 KB or more) as gzip and brotli, compressed
/// once when stored instead of on every request.
struct Entry {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    gzip: Option<Vec<u8>>,
    br: Option<Vec<u8>>,
    at: Instant,
    generation: u64,
}

impl Entry {
    /// `headers` as the page set them, without Content-Length, Content-Encoding or Server-Timing.
    fn new(status: u16, mut headers: Vec<(String, String)>, body: Vec<u8>, generation: u64, at: Instant) -> Entry {
        let ctype = headers.iter().find(|(h, _)| h.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
        let texty = ctype.starts_with("text/") || ["json", "xml", "javascript"].iter().any(|t| ctype.contains(t));
        let (gzip, br) = if texty && body.len() >= COMPRESS_MIN { (gzip(&body), brotli(&body)) } else { (None, None) };
        if gzip.is_some() || br.is_some() {
            // Shared caches (CDNs, proxies) keep one copy per encoding.
            match headers.iter_mut().find(|(h, _)| h.eq_ignore_ascii_case("vary")) {
                Some((_, v)) if v.trim() == "*" || v.to_ascii_lowercase().contains("accept-encoding") => {}
                Some((_, v)) => v.push_str(", Accept-Encoding"),
                None => headers.push(("Vary".into(), "Accept-Encoding".into())),
            }
        }
        Entry { status, headers, body, gzip, br, at, generation }
    }

    /// Bytes held, every copy counted.
    fn size(&self) -> usize {
        self.body.len() + self.gzip.as_ref().map_or(0, Vec::len) + self.br.as_ref().map_or(0, Vec::len) + self.headers.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>()
    }

    /// The page for a request that accepts `accept_encoding`: the copy it prefers.
    fn respond(&self, accept_encoding: &str) -> Resp {
        let coding = pick(accept_encoding, self.br.is_some(), self.gzip.is_some());
        let body = match coding {
            Coding::Br => self.br.as_ref(),
            Coding::Gzip => self.gzip.as_ref(),
            Coding::Identity => None,
        };
        let mut r = Resp { status: self.status, headers: self.headers.clone(), body: body.unwrap_or(&self.body).clone() };
        if let Some(name) = coding.name() {
            // A strong ETag names one exact body: a compressed copy gets the weak form (as nginx does).
            for (h, v) in r.headers.iter_mut() {
                if h.eq_ignore_ascii_case("etag") && v.starts_with('"') {
                    *v = format!("W/{v}");
                }
            }
            r.headers.push(("Content-Encoding".into(), name.into()));
        }
        r
    }
}

fn gzip(body: &[u8]) -> Option<Vec<u8>> {
    let mut enc = flate2::write::GzEncoder::new(Vec::with_capacity(body.len() / 4), flate2::Compression::new(6));
    enc.write_all(body).ok()?;
    enc.finish().ok().filter(|z| z.len() < body.len())
}

fn brotli(body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(body.len() / 4);
    {
        let mut enc = brotli::CompressorWriter::new(&mut out, 4096, 5, 22);
        enc.write_all(body).ok()?;
        enc.into_inner(); // ends the stream
    }
    (out.len() < body.len()).then_some(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Coding {
    Br,
    Gzip,
    Identity,
}

impl Coding {
    fn name(self) -> Option<&'static str> {
        match self {
            Coding::Br => Some("br"),
            Coding::Gzip => Some("gzip"),
            Coding::Identity => None,
        }
    }
}

/// The encoding to send, from Accept-Encoding with its q-values (q=0: refused): the one the
/// client weighs highest among the copies there are, brotli before gzip on a tie; otherwise the
/// page as it is.
fn pick(accept: &str, has_br: bool, has_gzip: bool) -> Coding {
    let (mut br, mut gz, mut any) = (None, None, None);
    for part in accept.split(',') {
        let mut it = part.split(';');
        let name = it.next().unwrap_or("").trim();
        let mut q = 1.0f32;
        for p in it {
            if let Some((k, v)) = p.split_once('=') {
                if k.trim().eq_ignore_ascii_case("q") {
                    // An unreadable weight counts as a refusal.
                    q = v.trim().parse::<f32>().ok().filter(|q| q.is_finite()).unwrap_or(0.0).clamp(0.0, 1.0);
                }
            }
        }
        if name.eq_ignore_ascii_case("br") {
            br = Some(q);
        } else if name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip") {
            gz = Some(q);
        } else if name == "*" {
            any = Some(q);
        }
    }
    let qb = if has_br { br.or(any).unwrap_or(0.0) } else { 0.0 };
    let qg = if has_gzip { gz.or(any).unwrap_or(0.0) } else { 0.0 };
    if qb > 0.0 && qb >= qg {
        Coding::Br
    } else if qg > 0.0 {
        Coding::Gzip
    } else {
        Coding::Identity
    }
}

/// The pages kept in this process, and the bytes they hold.
#[derive(Default)]
struct Store {
    map: HashMap<String, Arc<Entry>>,
    bytes: usize,
}

impl Store {
    fn get(&self, key: &str, generation: u64, ttl: u64) -> Option<Arc<Entry>> {
        self.map.get(key).filter(|e| e.generation == generation && e.at.elapsed().as_secs() < ttl).cloned()
    }

    /// Keep `e`, dropping the oldest pages while it wouldn't fit.
    fn insert(&mut self, key: String, e: Arc<Entry>, max_entries: usize, max_bytes: usize) {
        if let Some(old) = self.map.remove(&key) {
            self.bytes -= old.size();
        }
        let size = e.size();
        if size > max_bytes {
            return; // bigger than the whole share: not kept, so the limit holds
        }
        while (self.map.len() >= max_entries || self.bytes + size > max_bytes) && !self.map.is_empty() {
            let oldest = self.map.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone());
            if let Some(old) = oldest.and_then(|o| self.map.remove(&o)) {
                self.bytes -= old.size();
            }
        }
        self.bytes += size;
        self.map.insert(key, e);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }
}

/// Set when pages went stale; the `rp_cache_purged` action fires once after the request.
pub static PURGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The pages, in 16 parts by key, each with its own lock and a 16th of the limits: requests for
/// different pages rarely wait for each other.
const SHARDS: usize = 16;
static CACHE: std::sync::LazyLock<[Mutex<Store>; SHARDS]> = std::sync::LazyLock::new(|| std::array::from_fn(|_| Mutex::new(Store::default())));

fn shard(key: &str) -> &'static Mutex<Store> {
    use std::hash::{BuildHasher, BuildHasherDefault};
    let h = BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default().hash_one(key);
    &CACHE[h as usize % SHARDS]
}

/// Keep a page in its part of the cache.
fn keep(key: &str, e: Arc<Entry>) {
    shard(key).lock().insert(key.to_string(), e, MAX_ENTRIES / SHARDS, MAX_BYTES / SHARDS);
}

/// The latest reasons the cache was emptied (this process), for Settings › Speed.
static REASONS: std::sync::LazyLock<Mutex<std::collections::VecDeque<(i64, String)>>> = std::sync::LazyLock::new(Default::default);

/// Something visitors may see changed, because of `reason`: every cached page is stale.
pub fn content_changed_by(reason: &str) {
    {
        let mut r = REASONS.lock();
        let now = chrono::Utc::now().timestamp();
        // Repeats of the same reason within a second count once.
        if r.back().is_none_or(|(t, why)| *t != now || why != reason) {
            if r.len() >= 30 {
                r.pop_front();
            }
            r.push_back((now, reason.chars().take(120).collect()));
        }
    }
    content_changed();
}

/// Pages served from the cache and rendered (this process, since it started).
pub static HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static MISSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// (Unix time, reason), newest last.
pub fn recent_reasons() -> Vec<(i64, String)> {
    REASONS.lock().iter().cloned().collect()
}

/// Something visitors may see changed: every cached page is stale.
pub fn content_changed() {
    crate::cache::bump_page_generation();
    PURGED.store(true, Ordering::Relaxed);
    for s in CACHE.iter() {
        s.lock().clear();
    }
}

/// "Clear cache" (toolbar, Settings › Speed, `rp cache flush`): cached pages on every server,
/// plugins' cached data, compiled templates, asset hashes, and the CDN when one is set up.
/// Returns what was done, for the notice.
pub fn clear_all(app: &App, who: &str) -> String {
    crate::themes::flush_templates();
    crate::fingerprint::forget();
    crate::cache::flush_objects();
    content_changed_by(&format!("cache cleared by {who}"));
    let mut done = String::from("Cached pages, plugins' cached data and compiled templates were cleared");
    if crate::cdn::configured(app) {
        match crate::cdn::purge_now(app) {
            Ok(()) => done.push_str(", and Cloudflare emptied its cache"),
            Err(e) => done.push_str(&format!("; Cloudflare didn't: {e}")),
        }
    }
    crate::logs::info("cache", &format!("{done} ({who})."));
    done.push('.');
    done
}

/// Option writes that never change what visitors see (bookkeeping) don't empty the cache.
pub fn option_is_internal(name: &str) -> bool {
    name.starts_with("_transient") || name.starts_with("_site_transient") || name == "cron" || name == "rewrite_rules"
        || ["rp_cron", "rp_mail", "rp_update", "rp_housekeeping", "rp_plugin_memory", "rp_plugin_notices", "rp_plugin_auto_off", "rp_plugin_signers", "rp_ai", "rp_import", "rp_browser_logs", "rp_page_cache", "rp_cdn"].iter().any(|p| name.starts_with(p))
}

thread_local! {
    static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` without its writes emptying the page cache: bookkeeping rows in content tables that
/// visitors never see (personal data requests). Restored even if `f` panics.
pub fn quietly<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            QUIET.with(|q| q.set(self.0));
        }
    }
    let _restore = Restore(QUIET.with(|q| q.replace(true)));
    f()
}

/// Database tables whose writes change public pages.
pub fn sql_changes_content(q: &str) -> bool {
    if QUIET.with(|q| q.get()) {
        return false;
    }
    ["{posts}", "{postmeta}", "{terms}", "{term_taxonomy}", "{term_relationships}", "{termmeta}", "{comments}", "{commentmeta}", "{users}", "{links}"].iter().any(|t| q.contains(t))
}

fn eligible(app: &App, req: &Req) -> bool {
    if !(req.method == "GET" || req.method == "HEAD") || req.query.len() > 200 || !req.header("authorization").is_empty() {
        return false;
    }
    if app.opt("rp_page_cache") == "0" || crate::app::current_user_id() > 0 || crate::safe_mode::active() {
        return false;
    }
    // Any RustPress cookie means a page made for this visitor.
    if req.cookies().keys().any(|k| k.starts_with(crate::auth::LOGGED_IN_COOKIE) || k.starts_with("rp_") || k.starts_with("rp-")) {
        return false;
    }
    // A workspace theme's preview gets a guard script added after this (only to bodies that
    // aren't compressed): never a cached page.
    crate::themes::preview_project(app).is_none()
}

fn key(app: &App, req: &Req) -> String {
    let k = format!("{}|{}", req.header("host"), req.full_path());
    let v = crate::hooks::apply_filters(app, "rp_page_cache_key", serde_json::json!(k.clone()), &[serde_json::json!(req.path)]);
    v.as_str().map(|s| s.chars().take(500).collect()).unwrap_or(k)
}

/// A page as bytes for the cache server: status, when it was rendered (Unix time), headers
/// (JSON), body. Only the page as rendered travels; each server compresses its own copies once.
fn encode(status: u16, at: i64, headers: &[(String, String)], body: &[u8]) -> Vec<u8> {
    let h = serde_json::to_vec(headers).unwrap_or_default();
    let mut out = Vec::with_capacity(14 + h.len() + body.len());
    out.extend_from_slice(&status.to_be_bytes());
    out.extend_from_slice(&at.to_be_bytes());
    out.extend_from_slice(&(h.len() as u32).to_be_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(body);
    out
}

fn decode(b: &[u8]) -> Option<(u16, i64, Vec<(String, String)>, Vec<u8>)> {
    let status = u16::from_be_bytes(b.get(0..2)?.try_into().ok()?);
    let at = i64::from_be_bytes(b.get(2..10)?.try_into().ok()?);
    let n = u32::from_be_bytes(b.get(10..14)?.try_into().ok()?) as usize;
    let headers = serde_json::from_slice(b.get(14..14usize.checked_add(n)?)?).ok()?;
    Some((status, at, headers, b.get(14 + n..)?.to_vec()))
}

fn remote_key(generation: u64, key: &str) -> String {
    use sha2::Digest;
    format!("page2:{generation}:{}", hex::encode(sha2::Sha256::digest(key.as_bytes())))
}

/// Cache-Control for a page every visitor may share: CDNs may keep it (when the owner set a CDN
/// lifetime), browsers always ask again.
fn shared_header(app: &App) -> Option<String> {
    let t = crate::cdn::max_age(app);
    (t > 0).then(|| format!("public, max-age=0, s-maxage={t}, stale-while-revalidate=30, stale-if-error=86400"))
}

/// A page made for one visitor (or not cacheable): no CDN or shared proxy may keep it.
fn private(mut r: Resp) -> Resp {
    let html = r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.starts_with("text/html"));
    if html && !r.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cache-control")) {
        r.headers.push(("Cache-Control".into(), "private, no-store".into()));
    }
    r
}

/// A shareable page as sent: the copy this request takes, Cache-Control for CDNs, X-Cache.
fn send(app: &App, e: &Entry, req: &Req, x_cache: &str) -> Resp {
    let r = e.respond(req.header("accept-encoding"));
    let r = match shared_header(app) {
        Some(h) if !r.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cache-control")) => r.header("Cache-Control", &h),
        _ => r,
    };
    r.header("X-Cache", x_cache)
}

// ------------------------------------------------------------ one render per page at a time

/// A page being rendered; requests for it that arrive meanwhile wait for the result.
#[derive(Default)]
struct Flight {
    /// Some once the render ended: the page when it may be shared, None otherwise.
    done: Mutex<Option<Option<Arc<Entry>>>>,
    ended: parking_lot::Condvar,
}

static FLIGHTS: std::sync::LazyLock<Mutex<HashMap<String, Arc<Flight>>>> = std::sync::LazyLock::new(Default::default);

thread_local! {
    /// Pages this thread is rendering (a page that requests itself in-process must not wait for itself).
    static LEADING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Ends a render: the result (None when the page can't be shared, or the render panicked) goes to
/// the waiters, and the next request for the page starts afresh.
struct Lead {
    key: String,
    flight: Arc<Flight>,
}

impl Drop for Lead {
    fn drop(&mut self) {
        LEADING.with(|l| l.set(l.get().saturating_sub(1)));
        {
            let mut m = FLIGHTS.lock();
            if m.get(&self.key).is_some_and(|f| Arc::ptr_eq(f, &self.flight)) {
                m.remove(&self.key);
            }
        }
        let mut d = self.flight.done.lock();
        if d.is_none() {
            *d = Some(None);
        }
        self.flight.ended.notify_all();
    }
}

enum Got {
    /// Rendered (or fetched) here: the response for this request.
    Own(Resp),
    /// Another request rendered the page and it may be shared.
    Shared(Arc<Entry>),
}

/// Single-flight: the first request for `key` runs `render` (its response, and the page to hand
/// to the others when it may be shared); requests for the same key that arrive meanwhile wait up
/// to `wait` for that page. When there is none (not shareable, the render panicked or took too
/// long) each renders on its own. Cheap without contention: one map insert and remove.
fn coalesce(key: &str, wait: Duration, render: impl FnOnce() -> (Resp, Option<Arc<Entry>>)) -> Got {
    if LEADING.with(|l| l.get()) > 0 {
        return Got::Own(render().0);
    }
    let joined = {
        let mut m = FLIGHTS.lock();
        match m.get(key) {
            Some(f) => Err(f.clone()),
            None => {
                let f = Arc::new(Flight::default());
                m.insert(key.to_string(), f.clone());
                Ok(f)
            }
        }
    };
    match joined {
        Ok(flight) => {
            LEADING.with(|l| l.set(l.get() + 1));
            let lead = Lead { key: key.to_string(), flight };
            let (resp, entry) = render();
            *lead.flight.done.lock() = Some(entry);
            drop(lead);
            Got::Own(resp)
        }
        Err(flight) => {
            let deadline = Instant::now() + wait;
            let shared = {
                let mut d = flight.done.lock();
                while d.is_none() && !flight.ended.wait_until(&mut d, deadline).timed_out() {}
                d.clone().flatten()
            };
            match shared {
                Some(e) => Got::Shared(e),
                None => Got::Own(render().0),
            }
        }
    }
}

// ------------------------------------------------------------ serving

/// Serve the page from the cache, or render it (and keep it when it may be shared).
pub fn serve(app: &App, req: &Req, render: impl FnOnce() -> Resp) -> Resp {
    if !eligible(app, req) {
        return private(render());
    }
    let k = key(app, req);
    let ttl = crate::hooks::apply_filters(app, "rp_page_cache_ttl", serde_json::json!(app.opt_i64("rp_page_cache_ttl", 600)), &[serde_json::json!(req.path)]).as_i64().unwrap_or(600).clamp(10, 86_400) as u64;
    let generation = crate::cache::page_generation() as u64;
    let hit = shard(&k).lock().get(&k, generation, ttl);
    if let Some(e) = hit {
        HITS.fetch_add(1, Ordering::Relaxed);
        return send(app, &e, req, "HIT");
    }
    // Only requests that see the same generation share a render: after a change, a newer one.
    match coalesce(&format!("{generation}|{k}"), WAIT_FOR_RENDER,|| fill(app, req, &k, ttl, generation, render)) {
        Got::Own(r) => r,
        Got::Shared(e) => {
            HITS.fetch_add(1, Ordering::Relaxed);
            send(app, &e, req, "HIT")
        }
    }
}

/// A page missing here: from the cache server, else rendered. Returns the response and the page
/// when it may be shared (kept here, and on the cache server when rendered).
fn fill(app: &App, req: &Req, k: &str, ttl: u64, generation: u64, render: impl FnOnce() -> Resp) -> (Resp, Option<Arc<Entry>>) {
    let shared = crate::cache::get().is_shared();
    if shared {
        if let Some((status, at, headers, body)) = crate::cache::get().get(&remote_key(generation, k)).and_then(|b| decode(&b)) {
            // Kept here too, compressed once, until it would have expired on the cache server.
            let age = Duration::from_secs((chrono::Utc::now().timestamp() - at).clamp(0, ttl as i64) as u64);
            let e = Arc::new(Entry::new(status, headers, body, generation, Instant::now().checked_sub(age).unwrap_or_else(Instant::now)));
            keep(k, e.clone());
            HITS.fetch_add(1, Ordering::Relaxed);
            return (send(app, &e, req, "HIT"), Some(e));
        }
    }
    let resp = render();
    MISSES.fetch_add(1, Ordering::Relaxed);
    let ctype = resp.headers.iter().find(|(h, _)| h.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
    let shareable = resp.status == 200
        && (ctype.starts_with("text/html") || ctype.contains("xml") || ctype.starts_with("text/markdown"))
        && !resp.headers.iter().any(|(h, v)| h.eq_ignore_ascii_case("set-cookie") || h.eq_ignore_ascii_case("content-encoding") || (h.eq_ignore_ascii_case("cache-control") && (v.contains("no-store") || v.contains("private"))))
        && resp.body.len() < (4 << 20)
        && !crate::visitor::has_pending() // a plugin set a cookie: this page is the visitor's own
        && crate::hooks::filter_bool(app, "rp_page_cacheable", true, &[serde_json::json!(req.path)])
        && crate::cache::page_generation() as u64 == generation; // nothing changed while rendering
    if !shareable {
        return (private(resp).header("X-Cache", "MISS"), None);
    }
    let headers: Vec<(String, String)> = resp.headers.into_iter().filter(|(h, _)| !["server-timing", "content-length"].iter().any(|n| h.eq_ignore_ascii_case(n))).collect();
    if shared {
        crate::cache::get().set(&remote_key(generation, k), &encode(resp.status, chrono::Utc::now().timestamp(), &headers, &resp.body), ttl);
    }
    let e = Arc::new(Entry::new(resp.status, headers, resp.body, generation, Instant::now()));
    keep(k, e.clone());
    (send(app, &e, req, "MISS"), Some(e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;
    use std::sync::atomic::AtomicUsize;

    /// Text that compresses to about 3/4 of its size (letters from a small generator).
    fn page(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let mut out = b"<!doctype html><title>t</title>".to_vec();
        while out.len() < len {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            out.push(b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 <>/="[(x >> 33) as usize % 66]);
        }
        out
    }

    fn html(body: Vec<u8>) -> Entry {
        Entry::new(200, vec![("Content-Type".into(), "text/html; charset=UTF-8".into()), ("ETag".into(), "\"v1\"".into())], body, 1, Instant::now())
    }

    fn header<'a>(r: &'a Resp, name: &str) -> Vec<&'a str> {
        r.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect()
    }

    fn unbrotli(b: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        brotli::Decompressor::new(b, 4096).read_to_end(&mut out).unwrap();
        out
    }

    fn ungzip(b: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(b).read_to_end(&mut out).unwrap();
        out
    }

    #[test]
    fn encoding_follows_accept_encoding_and_q_values() {
        use Coding::*;
        let cases: &[(&str, Coding)] = &[
            ("gzip, deflate, br", Br),
            ("gzip, deflate, br, zstd", Br),
            ("gzip", Gzip),
            ("x-gzip", Gzip),
            ("GZIP, BR", Br),
            ("br;q=0, gzip", Gzip),
            ("br; q=0.0, gzip;q=0.1", Gzip),
            ("br;q=0.5, gzip;q=0.8", Gzip),
            ("br;q=0.8, gzip;q=0.8", Br),
            ("gzip;q=0, br;q=0", Identity),
            ("", Identity),
            ("identity", Identity),
            ("deflate", Identity),
            ("*", Br),
            ("*;q=0", Identity),
            ("*, br;q=0", Gzip),
            ("gzip;q=0, *", Br),
            ("br;q=nan, gzip;q=abc", Identity),
            ("br;q=-1", Identity),
            ("br;q=7", Br),
        ];
        for (accept, want) in cases {
            assert_eq!(pick(accept, true, true), *want, "Accept-Encoding: {accept}");
        }
        // Only copies that exist.
        assert_eq!(pick("br, gzip", false, true), Gzip);
        assert_eq!(pick("br", false, true), Identity);
        assert_eq!(pick("br, gzip", false, false), Identity);
    }

    #[test]
    fn compressed_copies_carry_content_encoding_and_vary() {
        let body = page(20_000, 1);
        let e = html(body.clone());
        assert!(e.gzip.is_some() && e.br.is_some());

        let r = e.respond("gzip, deflate, br");
        assert_eq!(header(&r, "content-encoding"), ["br"]);
        assert_eq!(header(&r, "vary"), ["Accept-Encoding"]);
        assert_eq!(header(&r, "etag"), ["W/\"v1\""]);
        assert!(r.body.len() < body.len());
        assert_eq!(unbrotli(&r.body), body);

        let r = e.respond("gzip");
        assert_eq!(header(&r, "content-encoding"), ["gzip"]);
        assert_eq!(ungzip(&r.body), body);

        // Refused or not asked for: the page as it is, still marked as varying.
        for accept in ["", "identity", "br;q=0, gzip;q=0"] {
            let r = e.respond(accept);
            assert!(header(&r, "content-encoding").is_empty(), "{accept}");
            assert_eq!(header(&r, "vary"), ["Accept-Encoding"]);
            assert_eq!(header(&r, "etag"), ["\"v1\""]);
            assert_eq!(r.body, body);
        }

        // A page's own Vary is kept and extended once.
        let e = Entry::new(200, vec![("Content-Type".into(), "text/html".into()), ("Vary".into(), "Cookie".into())], body.clone(), 1, Instant::now());
        assert_eq!(header(&e.respond("br"), "vary"), ["Cookie, Accept-Encoding"]);
        let e = Entry::new(200, vec![("Content-Type".into(), "text/html".into()), ("Vary".into(), "accept-encoding".into())], body.clone(), 1, Instant::now());
        assert_eq!(header(&e.respond("br"), "vary"), ["accept-encoding"]);
    }

    #[test]
    fn small_or_binary_pages_are_kept_as_they_are() {
        let e = html(page(800, 2));
        assert!(e.gzip.is_none() && e.br.is_none());
        let r = e.respond("br, gzip");
        assert!(header(&r, "content-encoding").is_empty() && header(&r, "vary").is_empty());
        assert_eq!(header(&r, "etag"), ["\"v1\""]);
        let e = Entry::new(200, vec![("Content-Type".into(), "image/png".into())], page(20_000, 3), 1, Instant::now());
        assert!(e.gzip.is_none() && e.br.is_none());
        // XML (feeds, sitemaps) and JSON are text.
        for t in ["application/rss+xml", "application/json", "text/markdown", "application/javascript", "text/css"] {
            assert!(Entry::new(200, vec![("Content-Type".into(), t.into())], page(20_000, 4), 1, Instant::now()).br.is_some(), "{t}");
        }
    }

    #[test]
    fn size_cap_counts_every_copy() {
        let a = Arc::new(html(page(100_000, 5)));
        let b = Arc::new(html(page(100_000, 6)));
        let copies = a.gzip.as_ref().unwrap().len() + a.br.as_ref().unwrap().len();
        assert!(a.size() >= 100_000 + copies && copies > 100_000, "copies: {copies}");
        // Room for both pages as rendered, but not for both with their compressed copies.
        let cap = a.size() + 120_000;
        let mut s = Store::default();
        s.insert("a".into(), a.clone(), 10, cap);
        assert_eq!(s.bytes, a.size());
        s.insert("b".into(), b.clone(), 10, cap);
        assert_eq!((s.map.len(), s.map.contains_key("b"), s.bytes), (1, true, b.size()));
        // Replacing a page counts it once.
        s.insert("b".into(), b.clone(), 10, cap);
        assert_eq!((s.map.len(), s.bytes), (1, b.size()));
        // A page bigger than the whole limit isn't kept (and pushes nothing out).
        s.insert("big".into(), Arc::new(html(page(300_000, 7))), 10, cap);
        assert_eq!((s.map.len(), s.map.contains_key("big"), s.bytes), (1, false, b.size()));
        s.clear();
        assert_eq!((s.map.len(), s.bytes), (0, 0));
    }

    #[test]
    fn cache_server_format_round_trips() {
        let h = vec![("Content-Type".to_string(), "text/html".to_string())];
        let b = encode(200, 1_700_000_000, &h, b"<p>x</p>");
        assert_eq!(decode(&b), Some((200, 1_700_000_000, h, b"<p>x</p>".to_vec())));
        assert_eq!(decode(&b[..9]), None);
        let mut bad = b.clone();
        bad[10..14].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(decode(&bad), None);
    }

    fn shared(n: u8) -> Option<Arc<Entry>> {
        Some(Arc::new(html(vec![n; 10])))
    }

    /// `n` threads ask for `key` together; returns how many got the shared page.
    fn stampede(key: &str, n: usize, wait: Duration, renders: &AtomicUsize, render: impl Fn() -> (Resp, Option<Arc<Entry>>) + Sync) -> usize {
        let start = std::sync::Barrier::new(n);
        let got = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..n {
                s.spawn(|| {
                    start.wait();
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        coalesce(key, wait, || {
                            renders.fetch_add(1, Ordering::SeqCst);
                            render()
                        })
                    }));
                    if let Ok(Got::Shared(e)) = r {
                        assert_eq!(e.body, vec![7; 10]);
                        got.fetch_add(1, Ordering::SeqCst);
                    }
                });
            }
        });
        assert!(!FLIGHTS.lock().contains_key(key), "the flight ended");
        got.into_inner()
    }

    #[test]
    fn concurrent_misses_render_once() {
        let renders = AtomicUsize::new(0);
        let got = stampede("sf-once", 16, Duration::from_secs(10), &renders, || {
            std::thread::sleep(Duration::from_millis(300));
            (Resp::html("mine"), shared(7))
        });
        assert_eq!((renders.load(Ordering::SeqCst), got), (1, 15));
    }

    #[test]
    fn waiters_render_themselves_when_the_page_cant_be_shared() {
        let renders = AtomicUsize::new(0);
        let got = stampede("sf-private", 8, Duration::from_secs(10), &renders, || {
            std::thread::sleep(Duration::from_millis(200));
            (Resp::html("for one visitor"), None)
        });
        assert_eq!((renders.load(Ordering::SeqCst), got), (8, 0));
    }

    #[test]
    fn a_panicking_render_releases_the_waiters() {
        let renders = AtomicUsize::new(0);
        let started = Instant::now();
        let got = stampede("sf-panic", 8, Duration::from_secs(10), &renders, || {
            std::thread::sleep(Duration::from_millis(200));
            panic!("render failed");
        });
        // Nobody waited out the 10 seconds: each tried on its own at once.
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        assert_eq!((renders.load(Ordering::SeqCst), got), (8, 0));
    }

    #[test]
    fn waiters_give_up_after_the_timeout() {
        let renders = AtomicUsize::new(0);
        let got = stampede("sf-slow", 4, Duration::from_millis(100), &renders, || {
            std::thread::sleep(Duration::from_millis(1500));
            (Resp::html("slow"), shared(7))
        });
        assert_eq!((renders.load(Ordering::SeqCst), got), (4, 0));
    }

    #[test]
    fn a_page_that_asks_for_itself_does_not_wait_for_itself() {
        let inner = coalesce("sf-nested", Duration::from_secs(10), || {
            let started = Instant::now();
            let nested = coalesce("sf-nested", Duration::from_secs(10), || (Resp::html("inner"), None));
            assert!(started.elapsed() < Duration::from_secs(1));
            assert!(matches!(nested, Got::Own(_)));
            (Resp::html("outer"), None)
        });
        assert!(matches!(inner, Got::Own(r) if r.body == b"outer"));
        assert!(!FLIGHTS.lock().contains_key("sf-nested"));
    }

    fn get(host: &str, path: &str, headers: &[(&str, &str)]) -> Req {
        let mut h: HashMap<String, String> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        h.insert("host".into(), host.into());
        Req::new("GET", path, h, Vec::new(), "127.0.0.1")
    }

    #[test]
    fn serve_hands_out_the_copy_each_visitor_takes() {
        let app = crate::testsite::site("pagecache-variants");
        let body = page(30_000, 9);
        // Rendered again until a render isn't interrupted by another test emptying the cache.
        let mut first = None;
        for _ in 0..50 {
            let r = serve(&app, &get("variants.test", "/v", &[("accept-encoding", "gzip")]), || Resp::html(String::from_utf8(body.clone()).unwrap()));
            if header(&r, "content-encoding") == ["gzip"] {
                first = Some(r);
                break;
            }
        }
        let first = first.expect("the page was kept");
        assert_eq!(ungzip(&first.body), body);
        assert!(header(&first, "content-length").is_empty());
        let r = serve(&app, &get("variants.test", "/v", &[("accept-encoding", "br;q=1, gzip;q=0.5")]), || Resp::html(String::from_utf8(body.clone()).unwrap()));
        if header(&r, "x-cache") == ["HIT"] {
            assert_eq!(header(&r, "content-encoding"), ["br"]);
            assert_eq!(unbrotli(&r.body), body);
        }
        // A visitor with a RustPress cookie never gets a cached copy (nor waits for one).
        let r = serve(&app, &get("variants.test", "/v", &[("accept-encoding", "br"), ("cookie", "rp_commenter=x")]), || Resp::html("own page"));
        assert_eq!((r.body.as_slice(), header(&r, "x-cache")), (&b"own page"[..], vec![]));
        assert!(header(&r, "content-encoding").is_empty());
    }
}

#[cfg(test)]
mod bench {
    use std::io::Write as _;

    /// Hit latency and lock contention: `cargo test pagecache::bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn hit_throughput() {
        let app = crate::testsite::site("pagecache-bench");
        let mk = |n: usize| {
            let mut h = std::collections::HashMap::new();
            h.insert("host".to_string(), "bench.local".to_string());
            h.insert("accept-encoding".to_string(), "gzip, deflate, br".to_string());
            crate::http::Req::new("GET", &format!("/p{n}"), h, Vec::new(), "127.0.0.1")
        };
        let page: String = (0..1200).map(|i| format!("<p>Paragraph {i} of the bench page.</p>\n")).collect();
        for n in 0..64 {
            super::serve(&app, &mk(n), || crate::http::Resp::html(page.clone()));
        }
        for threads in [1usize, 4, 8, 12] {
            let per = 20_000;
            let misses = super::MISSES.load(std::sync::atomic::Ordering::Relaxed);
            let t = std::time::Instant::now();
            std::thread::scope(|s| {
                for i in 0..threads {
                    let (app, page) = (&app, &page);
                    s.spawn(move || {
                        let reqs: Vec<_> = (0..64).map(mk).collect();
                        for j in 0..per {
                            let r = super::serve(app, &reqs[(i + j) % 64], || crate::http::Resp::html(page.clone()));
                            std::hint::black_box(r);
                        }
                    });
                }
            });
            let el = t.elapsed();
            let total = (threads * per) as f64;
            println!("BENCH threads={threads} page={}B misses={} hits/s={:.0} ns/hit(per thread)={:.0}", page.len(), super::MISSES.load(std::sync::atomic::Ordering::Relaxed) - misses, total / el.as_secs_f64(), el.as_nanos() as f64 * threads as f64 / total);
            // The cache lock alone (lookup and Arc clone), to tell whether it is worth sharding.
            let keys: Vec<String> = (0..64).map(|n| super::key(&app, &mk(n))).collect();
            let generation = crate::cache::page_generation() as u64;
            let t = std::time::Instant::now();
            std::thread::scope(|s| {
                for i in 0..threads {
                    let keys = &keys;
                    s.spawn(move || {
                        for j in 0..per * 10 {
                            std::hint::black_box(super::shard(&keys[(i + j) % 64]).lock().get(&keys[(i + j) % 64], generation, 600));
                        }
                    });
                }
            });
            let el = t.elapsed();
            println!("BENCH   lock only: threads={threads} ns/lookup(per thread)={:.0}", el.as_nanos() as f64 * threads as f64 / (total * 10.0));
        }
        // What compressing the page on every hit costs (what the server's compression layer did
        // for each cached page before: brotli 4, gzip 6).
        let t = std::time::Instant::now();
        for _ in 0..200 {
            let mut out = Vec::new();
            let mut enc = brotli::CompressorWriter::new(&mut out, 4096, 4, 22);
            enc.write_all(page.as_bytes()).unwrap();
            drop(enc);
            std::hint::black_box(out);
        }
        println!("BENCH per-request brotli q4: {} us", t.elapsed().as_micros() / 200);
        let t = std::time::Instant::now();
        for _ in 0..200 {
            let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
            enc.write_all(page.as_bytes()).unwrap();
            std::hint::black_box(enc.finish().unwrap());
        }
        println!("BENCH per-request gzip 6: {} us", t.elapsed().as_micros() / 200);
        let e = super::Entry::new(200, vec![("Content-Type".into(), "text/html".into())], page.clone().into_bytes(), 0, std::time::Instant::now());
        println!("BENCH stored copies: page {} B, gzip {} B, br {} B, total {} B", e.body.len(), e.gzip.as_ref().map_or(0, Vec::len), e.br.as_ref().map_or(0, Vec::len), e.size());
        let t = std::time::Instant::now();
        for _ in 0..50 {
            std::hint::black_box(super::Entry::new(200, vec![("Content-Type".into(), "text/html".into())], page.clone().into_bytes(), 0, std::time::Instant::now()));
        }
        println!("BENCH compress once on store (gzip 6 + brotli 5): {} us", t.elapsed().as_micros() / 50);
    }
}
