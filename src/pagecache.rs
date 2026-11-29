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

use crate::app::App;
use crate::http::{Req, Resp};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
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

static GENERATION: AtomicU64 = AtomicU64::new(0);
static CACHE: std::sync::LazyLock<Mutex<(HashMap<String, Entry>, usize)>> = std::sync::LazyLock::new(Default::default);

/// Something visitors may see changed: every cached page is stale.
pub fn content_changed() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
    let mut c = CACHE.lock();
    c.0.clear();
    c.1 = 0;
}

/// Option writes that never change what visitors see (bookkeeping) don't empty the cache.
pub fn option_is_internal(name: &str) -> bool {
    name.starts_with("_transient") || name.starts_with("_site_transient") || name == "cron" || name == "rewrite_rules"
        || ["rp_cron", "rp_mail", "rp_update", "rp_housekeeping", "rp_plugin_memory", "rp_ai", "rp_import", "rp_browser_logs", "rp_page_cache"].iter().any(|p| name.starts_with(p))
}

/// Database tables whose writes change public pages.
pub fn sql_changes_content(q: &str) -> bool {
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

fn key(req: &Req) -> String {
    format!("{}|{}", req.header("host"), req.full_path())
}

/// Serve the page from the cache, or render it (and keep it when it may be shared).
pub fn serve(app: &App, req: &Req, render: impl FnOnce() -> Resp) -> Resp {
    if !eligible(app, req) {
        return render();
    }
    let k = key(req);
    let ttl = app.opt_i64("rp_page_cache_ttl", 600).clamp(10, 86_400) as u64;
    let generation = GENERATION.load(Ordering::Relaxed);
    {
        let c = CACHE.lock();
        if let Some(e) = c.0.get(&k).filter(|e| e.generation == generation && e.at.elapsed().as_secs() < ttl) {
            let mut r = Resp::new(e.status, "text/html", e.body.clone());
            r.headers = e.headers.clone();
            return r.header("X-Cache", "HIT");
        }
    }
    let resp = render();
    let ctype = resp.headers.iter().find(|(h, _)| h.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
    let shareable = resp.status == 200
        && (ctype.starts_with("text/html") || ctype.contains("xml"))
        && !resp.headers.iter().any(|(h, v)| h.eq_ignore_ascii_case("set-cookie") || (h.eq_ignore_ascii_case("cache-control") && (v.contains("no-store") || v.contains("private"))))
        && resp.body.len() < (4 << 20)
        && crate::hooks::filter_bool(app, "rp_page_cacheable", true, &[serde_json::json!(req.path)])
        && GENERATION.load(Ordering::Relaxed) == generation; // nothing changed while rendering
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
        if let Some(old) = c.0.insert(k, Entry { status: resp.status, headers, body: resp.body.clone(), at: Instant::now(), generation }) {
            c.1 -= old.body.len();
        }
        c.1 += size;
    }
    resp.header("X-Cache", "MISS")
}
