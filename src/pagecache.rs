//! Full-page cache for visitors who aren't logged in, like WordPress page-cache plugins: a public
//! page is rendered once and served from memory until something it may show changes.
//!
//! * Only GET/HEAD requests for public pages, without RustPress cookies (login, commenter,
//!   protected-post password, preview, safe mode) or credentials, and with a short query string.
//! * Only complete 200 HTML/XML responses that don't set cookies or say `no-store`, and only when
//!   no plugin vetoes it (`rp_page_cacheable` filter, false for per-visitor pages).
//! * Any write to content, comments, terms, users or public settings empties it at once
//!   (`content_changed`); entries also expire after `rp_page_cache_ttl` seconds (600).
//! * Bounded: 2000 pages or 64 MB, oldest dropped first. Off with option `rp_page_cache` = 0.
//! * With a cache server (`cache_url`: Redis, Valkey, Memcached) pages are also kept there, so
//!   every server behind a load balancer shares them, and invalidation reaches all of them
//!   (within a second).
//! * Plugins: `rp_page_cache_key` (vary the cache, e.g. by a currency cookie), `rp_page_cache_ttl`,
//!   `rp_page_cacheable`, and the `rp_cache_purged` action (purge a CDN when pages go stale).

use crate::app::App;
use crate::http::{Req, Resp};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Instant;

const MAX_ENTRIES: usize = 2000;
const MAX_BYTES: usize = 64 << 20;

struct Entry {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    at: Instant,
    generation: u64,
}

/// Set when pages went stale; the `rp_cache_purged` action fires once after the request.
pub static PURGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CACHE: std::sync::LazyLock<Mutex<(HashMap<String, Entry>, usize)>> = std::sync::LazyLock::new(Default::default);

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
    let mut c = CACHE.lock();
    c.0.clear();
    c.1 = 0;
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
    !req.cookies().keys().any(|k| k.starts_with(crate::auth::LOGGED_IN_COOKIE) || k.starts_with("rp_") || k.starts_with("rp-"))
}

fn key(app: &App, req: &Req) -> String {
    let k = format!("{}|{}", req.header("host"), req.full_path());
    let v = crate::hooks::apply_filters(app, "rp_page_cache_key", serde_json::json!(k.clone()), &[serde_json::json!(req.path)]);
    v.as_str().map(|s| s.chars().take(500).collect()).unwrap_or(k)
}

/// A page as bytes for the cache server: status, headers (JSON), body.
fn encode(status: u16, headers: &[(String, String)], body: &[u8]) -> Vec<u8> {
    let h = serde_json::to_vec(headers).unwrap_or_default();
    let mut out = Vec::with_capacity(6 + h.len() + body.len());
    out.extend_from_slice(&status.to_be_bytes());
    out.extend_from_slice(&(h.len() as u32).to_be_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(body);
    out
}

fn decode(b: &[u8]) -> Option<(u16, Vec<(String, String)>, Vec<u8>)> {
    let status = u16::from_be_bytes(b.get(0..2)?.try_into().ok()?);
    let n = u32::from_be_bytes(b.get(2..6)?.try_into().ok()?) as usize;
    let headers = serde_json::from_slice(b.get(6..6 + n)?).ok()?;
    Some((status, headers, b.get(6 + n..)?.to_vec()))
}

fn remote_key(generation: u64, key: &str) -> String {
    use sha2::Digest;
    format!("page:{generation}:{}", hex::encode(sha2::Sha256::digest(key.as_bytes())))
}

/// Serve the page from the cache, or render it (and keep it when it may be shared).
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

pub fn serve(app: &App, req: &Req, render: impl FnOnce() -> Resp) -> Resp {
    if !eligible(app, req) {
        return private(render());
    }
    let k = key(app, req);
    let ttl = crate::hooks::apply_filters(app, "rp_page_cache_ttl", serde_json::json!(app.opt_i64("rp_page_cache_ttl", 600)), &[serde_json::json!(req.path)]).as_i64().unwrap_or(600).clamp(10, 86_400) as u64;
    let generation = crate::cache::page_generation() as u64;
    {
        let c = CACHE.lock();
        if let Some(e) = c.0.get(&k).filter(|e| e.generation == generation && e.at.elapsed().as_secs() < ttl) {
            let mut r = Resp::new(e.status, "text/html", e.body.clone());
            r.headers = e.headers.clone();
            if let Some(h) = shared_header(app) {
                r = r.header("Cache-Control", &h);
            }
            HITS.fetch_add(1, Ordering::Relaxed);
            return r.header("X-Cache", "HIT");
        }
    }
    let shared = crate::cache::get().is_shared();
    if shared {
        if let Some((status, headers, body)) = crate::cache::get().get(&remote_key(generation, &k)).and_then(|b| decode(&b)) {
            let mut r = Resp::new(status, "text/html", body);
            r.headers = headers;
            if let Some(h) = shared_header(app) {
                r = r.header("Cache-Control", &h);
            }
            HITS.fetch_add(1, Ordering::Relaxed);
            return r.header("X-Cache", "HIT");
        }
    }
    let resp = render();
    MISSES.fetch_add(1, Ordering::Relaxed);
    let ctype = resp.headers.iter().find(|(h, _)| h.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
    let shareable = resp.status == 200
        && (ctype.starts_with("text/html") || ctype.contains("xml") || ctype.starts_with("text/markdown"))
        && !resp.headers.iter().any(|(h, v)| h.eq_ignore_ascii_case("set-cookie") || (h.eq_ignore_ascii_case("cache-control") && (v.contains("no-store") || v.contains("private"))))
        && resp.body.len() < (4 << 20)
        && !crate::visitor::has_pending() // a plugin set a cookie: this page is the visitor's own
        && crate::hooks::filter_bool(app, "rp_page_cacheable", true, &[serde_json::json!(req.path)])
        && crate::cache::page_generation() as u64 == generation; // nothing changed while rendering
    if shareable {
        let mut c = CACHE.lock();
        let size = resp.body.len();
        while (c.0.len() >= MAX_ENTRIES || c.1 + size > MAX_BYTES) && !c.0.is_empty() {
            let oldest = c.0.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone());
            if let Some(o) = oldest {
                if let Some(e) = c.0.remove(&o) {
                    c.1 -= e.body.len();
                }
            }
        }
        let headers: Vec<(String, String)> = resp.headers.iter().filter(|(h, _)| !h.eq_ignore_ascii_case("server-timing")).cloned().collect();
        if shared {
            crate::cache::get().set(&remote_key(generation, &k), &encode(resp.status, &headers, &resp.body), ttl);
        }
        if let Some(old) = c.0.insert(k, Entry { status: resp.status, headers, body: resp.body.clone(), at: Instant::now(), generation }) {
            c.1 -= old.body.len();
        }
        c.1 += size;
    }
    if !shareable {
        return private(resp).header("X-Cache", "MISS");
    }
    let resp = match shared_header(app) {
        Some(h) if !resp.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cache-control")) => resp.header("Cache-Control", &h),
        _ => resp,
    };
    resp.header("X-Cache", "MISS")
}
