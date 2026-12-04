//! Redirects: old addresses that send visitors somewhere else (301/302) or say the page is gone
//! for good (410). Checked only when an address would otherwise be "not found", so they never
//! slow down or shadow a real page.
//!
//! Rows come from the owner (Tools › Redirects), from agents and MCP (`propose_redirect`, approved
//! by the owner), from a page's address changing (`on_slug_change`), and from WordPress imports
//! (`_wp_old_slug`). Lookups use a per-process map, rebuilt after a write here and at most every
//! 30 seconds otherwise (other processes on the same database).

use crate::app::App;
use crate::db::Val;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::{Duration, Instant};

pub const MAX: i64 = 20_000;

#[derive(Clone)]
pub struct Redirect {
    pub id: i64,
    pub source: String,
    pub target: String,
    pub code: i64,
    pub hits: i64,
    pub last_hit: i64,
    pub note: String,
    pub created: i64,
}

impl Redirect {
    pub fn json(&self) -> Value {
        json!({"id": self.id, "source": self.source, "target": self.target, "code": self.code, "hits": self.hits, "last_hit": self.last_hit, "note": self.note, "created": self.created})
    }
}

type Map = Arc<HashMap<String, (i64, String, i64)>>;
static CACHE: LazyLock<RwLock<HashMap<String, (Instant, Map)>>> = LazyLock::new(Default::default);

fn cache_key(app: &App) -> String {
    format!("{}|{}", app.cfg.root.display(), app.db.t("rp_redirects"))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The path part of an address, as stored: starts with `/`, no host, query or fragment, no
/// trailing slash (except `/` itself), lower-case percent-escapes left as typed.
pub fn normalize(path: &str) -> Result<String, String> {
    let mut p = path.trim().to_string();
    // A full address on this or any site: keep only the path.
    if let Some(rest) = p.strip_prefix("https://").or_else(|| p.strip_prefix("http://")) {
        p = rest.find('/').map(|i| rest[i..].to_string()).unwrap_or_else(|| "/".into());
    }
    let p = p.split(['?', '#']).next().unwrap_or("").to_string();
    let p = if p.starts_with('/') { p } else { format!("/{p}") };
    let p = if p.len() > 1 { p.trim_end_matches('/').to_string() } else { p };
    if p.len() > 190 || p.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Give the old address as a path like /old-page (no spaces, up to 190 characters).".into());
    }
    if ["/rp-admin", "/rp-json", "/rp-content", "/rp-login", "/rp-mcp", "/rp-ws"].iter().any(|core| p == *core || p.starts_with(&format!("{core}/"))) {
        return Err(format!("{p} belongs to RustPress itself and can't be redirected."));
    }
    Ok(p)
}

fn clean_target(app: &App, target: &str, code: i64) -> Result<String, String> {
    if code == 410 {
        return Ok(String::new());
    }
    let t = target.trim();
    if t.is_empty() {
        return Err("Give the address to send visitors to.".into());
    }
    if t.starts_with("http://") || t.starts_with("https://") {
        let u = crate::util::esc_url_raw(t);
        return if u.is_empty() { Err("That target address isn't allowed.".into()) } else { Ok(u) };
    }
    if t.starts_with("//") {
        return Err("Write the target as /path on this site or a full https:// address.".into());
    }
    let path = if t.starts_with('/') { t.to_string() } else { format!("/{t}") };
    let _ = app;
    Ok(crate::util::esc_url_raw(&path))
}

fn load(app: &App) -> Map {
    let key = cache_key(app);
    if let Some((at, m)) = CACHE.read().unwrap().get(&key) {
        if at.elapsed() < Duration::from_secs(30) {
            return m.clone();
        }
    }
    let rows = app.db.rows(&format!("SELECT id, source, target, code FROM {{rp_redirects}} LIMIT {MAX}"), &[]);
    let m: Map = Arc::new(rows.iter().map(|r| (r.str(1).to_ascii_lowercase(), (r.i64(0), r.str(2), r.i64(3)))).collect());
    CACHE.write().unwrap().insert(key, (Instant::now(), m.clone()));
    m
}

fn changed(app: &App) {
    CACHE.write().unwrap().remove(&cache_key(app));
    // A cached "not found" page for an address that now redirects must go.
    crate::pagecache::content_changed_by("redirects");
}

/// The response for a path that matched no page, if a redirect covers it.
pub fn lookup(app: &App, path: &str) -> Option<crate::http::Resp> {
    if app.table_missing("rp_redirects") {
        return None; // read-only mode on a database without RustPress's redirects table
    }
    let p = normalize(path).ok()?;
    let m = load(app);
    let (id, target, code) = m.get(&p.to_ascii_lowercase())?.clone();
    // The hit counter (read-only mode: the write is refused, quietly).
    let _ = app.db.execute("UPDATE {rp_redirects} SET hits = hits + 1, last_hit = ? WHERE id = ?", &[Val::Int(now()), Val::Int(id)]);
    if code == 410 {
        return Some(crate::http::Resp::html("<!doctype html><title>Gone</title><h1>Gone</h1><p>This page has been removed.</p>".to_string()).with_status(410));
    }
    let url = if target.starts_with('/') { app.home_url(&target) } else { target };
    Some(crate::http::Resp::redirect(&url).with_status(if code == 302 || code == 307 || code == 308 { code as u16 } else { 301 }))
}

fn row(r: &crate::db::Row) -> Redirect {
    Redirect { id: r.i64(0), source: r.str(1), target: r.str(2), code: r.i64(3), hits: r.i64(4), last_hit: r.i64(5), note: r.str(6), created: r.i64(7) }
}

const COLS: &str = "id, source, target, code, hits, last_hit, note, created";

pub fn list(app: &App, search: &str, limit: i64, offset: i64) -> (Vec<Redirect>, i64) {
    let (w, p) = if search.trim().is_empty() {
        (String::new(), vec![])
    } else {
        let like = format!("%{}%", search.trim().replace('%', "").replace('_', ""));
        (" WHERE source LIKE ? OR target LIKE ? OR note LIKE ?".to_string(), vec![Val::Text(like.clone()), Val::Text(like.clone()), Val::Text(like)])
    };
    let total = app.db.query_i64(&format!("SELECT COUNT(*) FROM {{rp_redirects}}{w}"), &p);
    let rows = app.db.rows(&format!("SELECT {COLS} FROM {{rp_redirects}}{w} ORDER BY id DESC LIMIT {} OFFSET {}", limit.clamp(1, 500), offset.max(0)), &p);
    (rows.iter().map(row).collect(), total)
}

pub fn get(app: &App, id: i64) -> Option<Redirect> {
    app.db.row(&format!("SELECT {COLS} FROM {{rp_redirects}} WHERE id = ?"), &[Val::Int(id)]).map(|r| row(&r))
}

pub fn find(app: &App, source: &str) -> Option<Redirect> {
    let s = normalize(source).ok()?;
    app.db.row(&format!("SELECT {COLS} FROM {{rp_redirects}} WHERE LOWER(source) = ?"), &[Val::Text(s.to_ascii_lowercase())]).map(|r| row(&r))
}

/// Add a redirect, or change the one already set for that old address. Returns its id.
pub fn save(app: &App, id: i64, source: &str, target: &str, code: i64, note: &str) -> Result<i64, String> {
    let source = normalize(source)?;
    let code = if [301, 302, 307, 308, 410].contains(&code) { code } else { 301 };
    let target = clean_target(app, target, code)?;
    if code != 410 && target.trim_end_matches('/').eq_ignore_ascii_case(source.trim_end_matches('/')) {
        return Err("A redirect can't point at its own address.".into());
    }
    let note: String = note.chars().take(250).collect();
    // The same old address twice would be ambiguous: update the existing one.
    let existing = find(app, &source).map(|r| r.id);
    let id = if id > 0 { id } else { existing.unwrap_or(0) };
    if existing.is_some_and(|e| e != id) {
        return Err(format!("{source} already redirects (#{}). Edit that one instead.", existing.unwrap_or(0)));
    }
    // Loops: follow the chain from the target (lookups ignore case, so this does too).
    if code != 410 && target.starts_with('/') {
        let mut hop = target.clone();
        for _ in 0..10 {
            let Some(next) = find(app, &hop).filter(|r| r.id != id && r.code != 410 && r.target.starts_with('/')) else { break };
            if next.target.trim_end_matches('/').eq_ignore_ascii_case(source.trim_end_matches('/')) {
                return Err(format!("{target} already leads back to {source}: that would loop."));
            }
            hop = next.target.clone();
        }
    }
    let id = if id > 0 {
        app.db.execute("UPDATE {rp_redirects} SET source = ?, target = ?, code = ?, note = ? WHERE id = ?", &[Val::Text(source), Val::Text(target), Val::Int(code), Val::Text(note), Val::Int(id)])?;
        id
    } else {
        if app.db.query_i64("SELECT COUNT(*) FROM {rp_redirects}", &[]) >= MAX {
            return Err(format!("There are already {MAX} redirects; remove old ones first."));
        }
        app.db.insert(
            "INSERT INTO {rp_redirects} (source, target, code, hits, last_hit, note, created) VALUES (?, ?, ?, 0, 0, ?, ?)",
            &[Val::Text(source), Val::Text(target), Val::Int(code), Val::Text(note), Val::Int(now())],
        )?
    };
    changed(app);
    Ok(id)
}

pub fn delete(app: &App, id: i64) -> Result<bool, String> {
    let n = app.db.execute("DELETE FROM {rp_redirects} WHERE id = ?", &[Val::Int(id)])?;
    changed(app);
    Ok(n > 0)
}

/// A published page or post moved from `old_url` to `new_url`: send the old address on, and
/// drop any redirect that would now hide the page at its new address.
pub fn on_slug_change(app: &App, old_url: &str, new_url: &str) {
    let (Ok(old), Ok(new)) = (normalize(&site_path(app, old_url)), normalize(&site_path(app, new_url))) else { return };
    if old == new || old == "/" {
        return;
    }
    if let Some(r) = find(app, &new) {
        let _ = delete(app, r.id);
    }
    // Chains: anything that pointed at the old address now points at the new one.
    let _ = app.db.execute("UPDATE {rp_redirects} SET target = ? WHERE target = ? OR target = ?", &[Val::Text(new.clone()), Val::Text(old.clone()), Val::Text(format!("{old}/"))]);
    let _ = save(app, 0, &old, &new, 301, "Address changed");
}

/// A URL of this site as a path relative to the site's home (for sites in a sub-folder).
fn site_path(app: &App, url: &str) -> String {
    let home = app.home_url("/");
    let home = home.trim_end_matches('/');
    url.strip_prefix(home).map(String::from).unwrap_or_else(|| url.to_string())
}

/// CSV import: `old,new[,code]` per line. Returns (added or updated, errors).
pub fn import_csv(app: &App, text: &str) -> (usize, Vec<String>) {
    let mut ok = 0;
    let mut errs = Vec::new();
    for (i, line) in text.lines().enumerate().take(5000) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || (i == 0 && line.to_ascii_lowercase().starts_with("source")) {
            continue;
        }
        let cols: Vec<&str> = line.split(',').map(|c| c.trim().trim_matches('"')).collect();
        let code = cols.get(2).and_then(|c| c.parse().ok()).unwrap_or(301);
        match save(app, 0, cols[0], cols.get(1).copied().unwrap_or(""), code, "Imported") {
            Ok(_) => ok += 1,
            Err(e) => errs.push(format!("Line {}: {e}", i + 1)),
        }
    }
    (ok, errs)
}

#[cfg(test)]
mod tests {
    #[test]
    fn paths() {
        use super::normalize;
        assert_eq!(normalize("men-39-s-perfume/").unwrap(), "/men-39-s-perfume");
        assert_eq!(normalize("https://example.com/a/b/?x=1#y").unwrap(), "/a/b");
        assert_eq!(normalize("/").unwrap(), "/");
        assert!(normalize("/rp-admin/x").is_err());
        assert!(normalize("/a b").is_err());
    }
}
