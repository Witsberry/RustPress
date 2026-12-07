//! Moving from WordPress: what a site brought along (its database and its `wp-content` folder),
//! for the owner (Tools › Migrate from WordPress) and the migration agent (`wp_inventory`,
//! `read_wp_source`, `read_builder_data`, `elementor_kit`), and finishing the move into
//! `rp-content` (finish.rs).
//!
//! * **Nothing from WordPress runs.** PHP files are read as text, builder data as JSON or
//!   shortcode text; values go to agents marked as untrusted data and to the admin escaped.
//! * **Read-only.** Detection and the agent tools never write; the data stays as it is.
//! * **Bounded.** Built on request (admin or agent), never on page views; post scans are paged
//!   (at most `SCAN_CAP` posts), lists and file reads are capped; the result is kept a few minutes.

pub mod convert;
pub mod fields;
pub mod finish;
pub mod known;
pub mod theme_features;
pub mod unreadable;

use crate::app::App;
use crate::db::params;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Posts scanned for shortcodes (then "and more").
pub const SCAN_CAP: i64 = 5000;
/// Pages listed per page builder.
const PAGE_LIST_CAP: i64 = 200;
/// Plugin source scanned for the shortcodes, content types and taxonomies it registers.
const SOURCE_FILES_CAP: usize = 400;
const SOURCE_BYTES_CAP: u64 = 8 << 20;
/// How long a built inventory is reused.
const CACHE_SECS: u64 = 300;
/// The most a file or builder read hands an agent at once.
pub const READ_CAP: usize = 100_000;
const BUILDER_DEFAULT: usize = 20_000;
const BUILDER_MAX: usize = 60_000;

pub use known::{known, matches_any};

/// SQL matching `col` against names as `matches_any` does (exact, or a prefix for a pattern
/// ending in `_` or `-`), deduplicated: (condition, values). Empty when there are no patterns.
fn name_filter(col: &str, patterns: &[String]) -> (String, Vec<crate::db::Val>) {
    let mut seen = BTreeSet::new();
    let mut parts = Vec::new();
    let mut vals = Vec::new();
    for p in patterns.iter().filter(|p| !p.is_empty() && seen.insert(p.as_str())) {
        if p.ends_with('_') || p.ends_with('-') {
            parts.push(format!("{col} LIKE ? ESCAPE '!'"));
            vals.push(crate::db::Val::Text(format!("{}%", crate::dbtools::like_escape(p))));
        } else {
            parts.push(format!("{col} = ?"));
            vals.push(crate::db::Val::Text(p.clone()));
        }
    }
    (if parts.is_empty() { String::new() } else { format!("({})", parts.join(" OR ")) }, vals)
}

/// Shortcodes WordPress itself registers.
const WP_CORE_SHORTCODES: &[&str] = &["caption", "wp_caption", "gallery", "embed", "audio", "video", "playlist"];

// ------------------------------------------------------------------ detection

/// A classic WordPress plugin (a folder or a single `.php` file in the plugins folder): PHP with
/// a "Plugin Name:" header, no plugin.json, not one of ours (bundled, made by an agent, or with
/// RustPress-only headers).
pub fn is_wordpress_plugin(path: &Path) -> bool {
    let slug = path.file_name().map(|n| n.to_string_lossy().trim_end_matches(".php").to_string()).unwrap_or_default();
    if slug.is_empty() || slug.starts_with('.') || crate::plugins::is_bundled_plugin(&slug) {
        return false;
    }
    let main = if path.is_dir() {
        if path.join("plugin.json").exists() || path.join(".rp-ai").exists() {
            return false;
        }
        match crate::plugins::read_manifest(path).and_then(|m| m.entry) {
            Some(e) if e.ends_with(".php") => path.join(e),
            _ => return false,
        }
    } else if path.extension().is_some_and(|e| e == "php") {
        path.to_path_buf()
    } else {
        return false;
    };
    // A regular file only: a FIFO named like the entry must not hang detection.
    if !std::fs::symlink_metadata(&main).map(|m| m.file_type().is_file()).unwrap_or(false) {
        return false;
    }
    let Ok(bytes) = std::fs::read(&main) else { return false };
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]).to_string();
    let field = |n: &str| crate::util::header_field(&head, n).is_some();
    // ("Network: true" is WordPress's own header for network-wide plugins.)
    field("Plugin Name") && !["Requires RustPress", "Permissions", "Load On"].iter().any(|n| field(n))
}

/// The plugin slug of an `active_plugins` entry: WordPress keeps `folder/main.php` or `file.php`,
/// RustPress the slug.
pub fn plugin_slug_of(entry: &str) -> String {
    entry.trim().split('/').next().unwrap_or("").trim_end_matches(".php").to_string()
}

/// Whether the site's database has the table `prefix + short`.
pub(crate) fn table_exists(app: &App, short: &str) -> bool {
    let name = format!("{}{short}", app.db.prefix);
    let q = match app.db.dialect {
        crate::db::Dialect::Sqlite => "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
        crate::db::Dialect::Mysql => "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = ?",
        crate::db::Dialect::Postgres => "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = current_schema() AND table_name = ?",
    };
    app.db.query_i64(q, &params![app.db.catalog_name(&name)]) > 0
}

/// Plugins `active_plugins` lists (a list, or the object form some sites keep), and on a network
/// the network-wide ones (`active_sitewide_plugins` in sitemeta), as slugs, in order, once each.
pub(crate) fn active_wp_plugins(app: &App) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let v = app.opt_json("active_plugins");
    let mut items: Vec<String> = match &v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        Value::Object(o) => o.values().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => Vec::new(),
    };
    if table_exists(app, "sitemeta") {
        let t = app.db.ident(&format!("{}sitemeta", app.db.prefix));
        if let Some(r) = app.db.row(&format!("SELECT meta_value FROM {t} WHERE meta_key = 'active_sitewide_plugins' LIMIT 1"), &[]) {
            // {"folder/main.php": activation time, …}
            items.extend(crate::util::maybe_unserialize(&r.str(0)).as_object().into_iter().flat_map(|m| m.keys().cloned()));
        }
    }
    for e in items {
        let s = plugin_slug_of(&e);
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out.truncate(500);
    out
}

// ------------------------------------------------------------------ the inventory

static CACHE: Mutex<Option<(String, std::time::Instant, Value)>> = Mutex::new(None);

/// The inventory, built at most every few minutes (`refresh` builds it now).
pub fn inventory(app: &App, refresh: bool) -> Value {
    let key = format!("{}|{}|{}", app.cfg.root.display(), app.cfg.content_path().display(), app.db.prefix);
    if !refresh {
        if let Some((k, at, v)) = CACHE.lock().as_ref() {
            if *k == key && at.elapsed().as_secs() < CACHE_SECS {
                return v.clone();
            }
        }
    }
    // Kept on disk too, so plain CGI (a new process per request) doesn't rebuild it on every
    // view: reused until the owner presses Refresh (or a day passes).
    let file = app.cfg.root.join(INVENTORY_FILE);
    if !refresh {
        if let Some(v) = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            let fresh = chrono::DateTime::parse_from_rfc3339(v["generated"].as_str().unwrap_or("")).is_ok_and(|t| chrono::Utc::now().signed_duration_since(t).num_hours() < 24);
            if v["key"] == json!(key) && fresh {
                *CACHE.lock() = Some((key, std::time::Instant::now(), v.clone()));
                return v;
            }
        }
    }
    let mut v = build(app);
    v["key"] = json!(key);
    let _ = crate::config::write_private(&file, serde_json::to_string(&v).unwrap_or_default().as_bytes());
    *CACHE.lock() = Some((key, std::time::Instant::now(), v.clone()));
    v
}

/// The inventory kept between processes (beside rp-config.toml; never served).
const INVENTORY_FILE: &str = ".rp-wp-inventory.json";

/// Forget the kept inventory (after the content folder changed).
pub fn forget() {
    *CACHE.lock() = None;
    if let Some(app) = crate::ai::app_ref() {
        let _ = std::fs::remove_file(app.cfg.root.join(INVENTORY_FILE));
    }
}

fn build(app: &App) -> Value {
    SOURCE_LEFT.set(SOURCE_TOTAL_CAP);
    let scan = scan_content(app);
    let (tables, subsites) = extra_tables(app);
    let post_types = counts(app, "SELECT post_type, COUNT(*) FROM {posts} WHERE post_status NOT IN ('auto-draft', 'trash') GROUP BY post_type ORDER BY 2 DESC", 200);
    let taxonomies = counts(app, "SELECT taxonomy, COUNT(*) FROM {term_taxonomy} GROUP BY taxonomy ORDER BY 2 DESC", 200);
    let mut plugins = plugins(app, &scan, &tables, &post_types, &taxonomies);
    plugins.extend(must_use(app, &post_types, &taxonomies));
    // Who uses each table, content type and shortcode (the first plugin that claims it).
    let owner_of = |field: &str, name: &str| -> Value {
        plugins.iter().find(|p| p[field].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == name || x["tag"] == name))).map(|p| p["slug"].clone()).unwrap_or(Value::Null)
    };
    let tables_out: Vec<Value> = tables.iter().map(|(n, rows, owner, est)| json!({"name": n, "rows": rows, "estimated": est, "owner": owner, "plugin": owner_of("tables", n)})).collect();
    let post_types_out: Vec<Value> = post_types.iter().map(|(n, c)| json!({"name": n, "count": c, "plugin": owner_of("post_types", n)})).collect();
    let taxonomies_out: Vec<Value> = taxonomies.iter().map(|(n, c)| json!({"name": n, "count": c, "plugin": owner_of("taxonomies", n)})).collect();
    let shortcodes_out: Vec<Value> = scan
        .shortcodes
        .iter()
        .map(|(tag, s)| json!({"tag": tag, "uses": s.uses, "posts": s.posts, "sample_posts": s.sample, "plugin": if WP_CORE_SHORTCODES.contains(&tag.as_str()) { json!("wordpress core") } else { owner_of("shortcodes", tag) }}))
        .collect();
    json!({
        "generated": chrono::Utc::now().to_rfc3339(),
        "content_dir": app.cfg.content_path().display().to_string(),
        "identity": identity(app, &post_types, &taxonomies),
        "themes": themes(app, &post_types, &taxonomies, &scan),
        "plugins": plugins,
        "builders": builders(app, &scan),
        "dropins": dropins(app),
        "shortcodes": shortcodes_out,
        "scan": {"posts_scanned": scan.scanned, "more": scan.more, "cap": SCAN_CAP},
        "tables": tables_out,
        "subsites": subsites,
        "post_types": post_types_out,
        "taxonomies": taxonomies_out,
    })
}

/// The first `max` bytes of `s`, cut on a character boundary.
pub(crate) fn cut(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

fn counts(app: &App, sql: &str, limit: usize) -> Vec<(String, i64)> {
    app.db.rows(sql, &[]).into_iter().take(limit).map(|r| (r.str(0), r.i64(1))).collect()
}

fn post_ref(app: &App, id: i64) -> Value {
    if id <= 0 {
        return Value::Null;
    }
    match app.get_post(id) {
        Some(p) => json!({"id": id, "title": p.title, "url": app.permalink(&p)}),
        None => json!({"id": id, "missing": true}),
    }
}

fn identity(app: &App, post_types: &[(String, i64)], taxonomies: &[(String, i64)]) -> Value {
    let o = |n: &str| app.opt(n);
    let users_key = format!("{}capabilities", app.db.prefix);
    let mut roles: BTreeMap<String, i64> = BTreeMap::new();
    for r in app.db.rows("SELECT meta_value, COUNT(*) FROM {usermeta} WHERE meta_key = ? GROUP BY meta_value", &params![users_key]).into_iter().take(500) {
        let caps = crate::util::maybe_unserialize(&r.str(0));
        let role =
            caps.as_object().and_then(|m| m.iter().find(|(_, v)| v.as_bool().unwrap_or(false) || **v == json!(1) || **v == json!("1")).map(|(k, _)| k.clone())).unwrap_or_else(|| "(none)".into());
        *roles.entry(role).or_default() += r.i64(1);
    }
    let comments: Map<String, Value> = app
        .db
        .rows("SELECT comment_approved, COUNT(*) FROM {comments} GROUP BY comment_approved", &[])
        .into_iter()
        .take(20)
        .map(|r| {
            (
                match r.str(0).as_str() {
                    "1" => "approved".to_string(),
                    "0" => "pending".into(),
                    other => other.to_string(),
                },
                json!(r.i64(1)),
            )
        })
        .collect();
    let menus: Vec<Value> = app
        .db
        .rows("SELECT t.term_id, t.name, tt.count FROM {terms} t JOIN {term_taxonomy} tt ON tt.term_id = t.term_id WHERE tt.taxonomy = 'nav_menu' ORDER BY t.name", &[])
        .into_iter()
        .take(100)
        .map(|r| json!({"id": r.i64(0), "name": r.str(1), "items": r.i64(2)}))
        .collect();
    let mut languages: BTreeSet<String> = BTreeSet::new();
    let wplang = o("WPLANG");
    if !wplang.is_empty() {
        languages.insert(wplang.clone());
    }
    for e in std::fs::read_dir(app.cfg.content_path().join("languages")).into_iter().flatten().flatten().take(500) {
        let n = e.file_name().to_string_lossy().to_string();
        if let Some(stem) = n.strip_suffix(".mo") {
            if stem.len() <= 10 && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && stem.contains('_') {
                languages.insert(stem.to_string());
            }
        }
    }
    let stylesheet = o("stylesheet");
    let mods = crate::util::maybe_unserialize(&o(&format!("theme_mods_{stylesheet}")));
    let media = post_types.iter().find(|(t, _)| t == "attachment").map(|(_, c)| *c).unwrap_or(0);
    json!({
        "name": o("blogname"),
        "tagline": o("blogdescription"),
        "url": o("home"),
        "siteurl": o("siteurl"),
        "permalinks": o("permalink_structure"),
        "front_page": {"shows": if o("show_on_front").is_empty() { "posts".to_string() } else { o("show_on_front") }, "page_on_front": post_ref(app, o("page_on_front").parse().unwrap_or(0)), "page_for_posts": post_ref(app, o("page_for_posts").parse().unwrap_or(0))},
        "logo": post_ref(app, mods["custom_logo"].as_i64().or_else(|| mods["custom_logo"].as_str().and_then(|s| s.parse().ok())).or_else(|| o("site_logo").parse().ok()).unwrap_or(0)),
        "site_icon": post_ref(app, o("site_icon").parse().unwrap_or(0)),
        "language": if wplang.is_empty() { "en_US".to_string() } else { wplang },
        "languages_installed": languages,
        "menus": menus,
        "users_by_role": roles,
        "comments": comments,
        "media": media,
        "content_types": post_types.iter().filter(|(t, _)| !matches!(t.as_str(), "revision" | "nav_menu_item" | "customize_changeset" | "oembed_cache")).map(|(t, c)| json!({"type": t, "count": c})).collect::<Vec<_>>(),
        "taxonomies": taxonomies.iter().map(|(t, c)| json!({"taxonomy": t, "count": c})).collect::<Vec<_>>(),
    })
}

/// What an agent sees instead of a secret.
pub const HIDDEN: &str = "(set, hidden)";

/// The sentence every migration screen and tool output starts with: true because `redact` runs
/// on every option, meta and builder value handed out.
pub const SECRETS_NOTE: &str = "Secret keys, passwords and tokens in your WordPress settings are hidden from AI agents — they see that a value is set, never the value.";

/// A URL that carries a credential: a webhook, or a query parameter named like a secret.
fn secret_url(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    if !(l.starts_with("http://") || l.starts_with("https://")) {
        return false;
    }
    let Ok(u) = url::Url::parse(s.trim()) else { return false };
    let host = u.host_str().unwrap_or("");
    host.starts_with("hooks.")
        || host.contains("webhook")
        || l.contains("/webhook")
        || l.contains("/hooks/")
        || u.username() != ""
        || u.password().is_some()
        || u.query_pairs().any(|(k, _)| crate::ai::site_tools::secretish(&k, ""))
}

/// `v` with every secret replaced by HIDDEN: values under keys named like secrets (api_key,
/// password, token, licence: `site_tools::secretish`), values that look like one
/// (`site_tools::secret_value`) and URLs that carry credentials (webhooks, ?token=).
pub fn redact(v: &Value) -> Value {
    fn walk(v: &Value, depth: usize) -> Value {
        match v {
            Value::Object(m) if depth < 64 => Value::Object(
                m.iter()
                    .map(|(k, x)| {
                        let empty = x.is_null() || x.as_str().is_some_and(|s| s.is_empty()) || x == &json!(false) || x == &json!(0);
                        (k.clone(), if !empty && crate::ai::site_tools::secretish(k, "") { json!(HIDDEN) } else { walk(x, depth + 1) })
                    })
                    .collect(),
            ),
            Value::Array(a) if depth < 64 => Value::Array(a.iter().map(|x| walk(x, depth + 1)).collect()),
            Value::Object(_) | Value::Array(_) => json!("[nested]"),
            Value::String(s) if secret_url(s) || crate::ai::site_tools::secret_value(s) => json!(HIDDEN),
            other => other.clone(),
        }
    }
    walk(v, 0)
}

/// Options whose whole value is credentials or holds them under names `secretish` can't tell
/// (payment gateways, mail senders, newsletter and backup services): never shown, only that a
/// value is set. Exact names, or a prefix ending in `_` or `-`.
pub const DENY: &[&str] = &[
    "woocommerce_stripe_settings",
    "woocommerce_stripe_",
    "woocommerce_ppcp-",
    "woocommerce_paypal_",
    "woocommerce-ppcp-",
    "woocommerce_square_",
    "woocommerce_braintree_",
    "woocommerce_authorize_",
    "woocommerce_mollie_",
    "woocommerce_razorpay_",
    "woocommerce_klarna_",
    "wc_stripe_",
    "wcpay_",
    "edd_settings",
    "give_settings",
    "pmpro_stripe_",
    "mepr_options",
    "wp_mail_smtp",
    "wp_mail_smtp_",
    "postman_options",
    "fluentmail-settings",
    "swpsmtp_options",
    "mailster_options",
    "newsletter_main",
    "mc4wp",
    "mc4wp_",
    "mailchimp_",
    "yikes_",
    "sendinblue_",
    "klaviyo_",
    "convertkit_",
    "updraft_",
    "backwpup_",
    "ai1wm_",
    "duplicator_",
    "googlesitekit_credentials",
    "googlesitekit_",
    "rank_math_google_",
    "sbi_",
    "sb_instagram_settings",
    "cff_",
    "ctf_",
    "jetpack_private_options",
    "wordpress_api_key",
    "akismet_",
    "auth_key",
    "secure_auth_key",
    "logged_in_key",
    "nonce_key",
    "auth_salt",
    "secure_auth_salt",
    "logged_in_salt",
    "nonce_salt",
];

/// Whether the whole option `name` is kept from agents.
pub fn denied(name: &str) -> bool {
    crate::ai::site_tools::secretish(name, "") || known::matches_any(&name.to_ascii_lowercase(), DENY)
}

/// An option or meta value for an agent: its value, or HIDDEN when the name is a secret's or the
/// value holds secrets (PHP-serialized values are read as their JSON).
pub fn redact_named(name: &str, raw: &str) -> Value {
    if raw.is_empty() {
        return json!("");
    }
    if crate::ai::site_tools::secretish(name, "") || denied(name) {
        return json!(HIDDEN);
    }
    let v = crate::util::maybe_unserialize(raw);
    match &v {
        Value::String(s) if secret_url(s) || crate::ai::site_tools::secret_value(s) => json!(HIDDEN),
        Value::Object(_) | Value::Array(_) => redact(&v),
        _ if raw.trim_start().starts_with(['{', '[']) => serde_json::from_str::<Value>(raw).map(|j| redact(&j)).unwrap_or(v),
        _ => v,
    }
}

/// Builder or shortcode text with secrets hidden: JSON is parsed and redacted; shortcode
/// attributes named like secrets (`api_key="…"`) and credential URLs are blanked.
pub fn redact_text(text: &str) -> String {
    if text.trim_start().starts_with(['{', '[']) {
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            return serde_json::to_string(&redact(&v)).unwrap_or_default();
        }
    }
    static ATTR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"([A-Za-z_][A-Za-z0-9_-]{0,60})\s*=\s*(?:"([^"]*)"|'([^']*)'|“([^”]*)”|″([^″]*)″)"#).unwrap());
    ATTR.replace_all(text, |c: &regex::Captures| {
        let val = c.get(2).or(c.get(3)).or(c.get(4)).or(c.get(5)).map(|m| m.as_str()).unwrap_or("");
        if !val.is_empty() && (crate::ai::site_tools::secretish(&c[1], "") || secret_url(val) || crate::ai::site_tools::secret_value(val)) {
            format!("{}=\"{HIDDEN}\"", &c[1])
        } else {
            c[0].to_string()
        }
    })
    .to_string()
}

/// A JSON value with secrets hidden, long strings shortened and at most `max` bytes in all
/// (option values for a summary; the agent reads more with the settings tools).
pub(crate) fn compact(v: &Value, max: usize) -> Value {
    let v = &redact(v);
    fn walk(v: &Value, depth: usize) -> Value {
        match v {
            Value::String(s) if s.chars().count() > 300 => json!(format!("{}… [{} chars]", s.chars().take(300).collect::<String>(), s.chars().count())),
            Value::Array(a) if depth < 6 => Value::Array(a.iter().take(50).map(|x| walk(x, depth + 1)).collect()),
            Value::Object(m) if depth < 6 => Value::Object(m.iter().take(100).map(|(k, x)| (k.clone(), walk(x, depth + 1))).collect()),
            Value::Array(_) | Value::Object(_) => json!("[nested]"),
            other => other.clone(),
        }
    }
    let out = walk(v, 0);
    if out.to_string().len() > max {
        // Too big even shortened: just the keys.
        match out.as_object() {
            Some(m) => json!({"keys": m.keys().take(200).cloned().collect::<Vec<_>>(), "note": "values too long to show here"}),
            None => json!("[too long to show]"),
        }
    } else {
        out
    }
}

fn themes(app: &App, post_types: &[(String, i64)], taxonomies: &[(String, i64)], scan: &Scan) -> Value {
    let stylesheet = app.opt("stylesheet");
    let template = app.opt("template");
    let menus: BTreeMap<i64, String> = app
        .db
        .rows("SELECT t.term_id, t.name FROM {terms} t JOIN {term_taxonomy} tt ON tt.term_id = t.term_id WHERE tt.taxonomy = 'nav_menu'", &[])
        .into_iter()
        .take(200)
        .map(|r| (r.i64(0), r.str(1)))
        .collect();
    let mut list = Vec::new();
    for t in crate::themes::list(app).into_iter().take(200) {
        if !crate::themes::is_wordpress_theme(&t.dir) {
            continue;
        }
        let active = t.slug == stylesheet;
        let parent_of_active = t.slug == template && !active;
        let mut item = json!({
            "slug": t.slug, "name": t.name, "version": t.version, "author": t.author,
            "kind": if t.dir.join("index.php").is_file() || t.dir.join("functions.php").is_file() { "classic (PHP)" } else { "block" },
            "parent": t.template, "active": active, "parent_of_active": parent_of_active,
        });
        // What the theme carries inside it (content types, shortcodes, builders, options
        // frameworks, required plugins): the active ones and the first others.
        if active || parent_of_active || list.len() < 20 {
            item["features"] = theme_features::features(app, &t.slug, &t.dir, post_types, taxonomies, &|tag| scan.shortcodes.get(tag).map(|s| s.uses).unwrap_or(0), active || parent_of_active);
        }
        if active || parent_of_active {
            let mods = crate::util::maybe_unserialize(&app.opt(&format!("theme_mods_{}", t.slug)));
            if let Some(loc) = mods["nav_menu_locations"].as_object() {
                item["menu_locations"] = Value::Object(loc.iter().map(|(k, v)| (k.clone(), json!(v.as_i64().and_then(|id| menus.get(&id).cloned()).unwrap_or_else(|| v.to_string())))).collect());
            }
            if !mods.is_null() {
                item["theme_mods"] = compact(&mods, 6000);
            }
        }
        list.push(item);
    }
    let found = list.iter().any(|t| t["active"] == true) || crate::themes::list(app).iter().any(|t| t.slug == stylesheet);
    let widgets = crate::util::maybe_unserialize(&app.opt("sidebars_widgets"));
    let widgets: Map<String, Value> = widgets
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, v)| *k != "wp_inactive_widgets" && *k != "array_version" && v.as_array().is_some_and(|a| !a.is_empty()))
                .take(50)
                .map(|(k, v)| (k.clone(), json!(v.as_array().map(|a| a.iter().take(50).cloned().collect::<Vec<_>>()).unwrap_or_default())))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "active": {"stylesheet": stylesheet, "template": template, "files_present": found, "wordpress": list.iter().any(|t| t["active"] == true)},
        "wordpress_themes": list,
        "widgets_in_use": widgets,
    })
}

// ------------------------------------------------------------------ content scan

#[derive(Default)]
struct ScUse {
    uses: i64,
    posts: i64,
    sample: Vec<i64>,
}

#[derive(Default)]
struct Scan {
    scanned: i64,
    more: bool,
    shortcodes: BTreeMap<String, ScUse>,
}

/// Shortcode tags used in post content: at most SCAN_CAP posts, read in batches.
fn scan_content(app: &App) -> Scan {
    scan_content_capped(app, SCAN_CAP)
}

fn scan_content_capped(app: &App, cap: i64) -> Scan {
    static TAG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\[([A-Za-z][A-Za-z0-9_-]{0,60})(?:[\s\]/])").unwrap());
    let mut s = Scan::default();
    let mut last = 0i64;
    let filter = "post_type NOT IN ('revision', 'nav_menu_item', 'attachment', 'customize_changeset', 'oembed_cache') AND post_status NOT IN ('auto-draft', 'trash')";
    loop {
        let rows = app.db.rows(&format!("SELECT ID, post_content FROM {{posts}} WHERE ID > ? AND {filter} ORDER BY ID LIMIT 250"), &params![last]);
        if rows.is_empty() {
            break;
        }
        for r in &rows {
            last = r.i64(0);
            s.scanned += 1;
            let content = r.str(1);
            if !content.contains('[') {
                continue;
            }
            let mut seen: BTreeSet<String> = BTreeSet::new();
            for c in TAG.captures_iter(&content) {
                let tag = c[1].to_string();
                if s.shortcodes.len() >= 500 && !s.shortcodes.contains_key(&tag) {
                    continue;
                }
                let e = s.shortcodes.entry(tag.clone()).or_default();
                e.uses += 1;
                if seen.insert(tag) {
                    e.posts += 1;
                    if e.sample.len() < 5 {
                        e.sample.push(last);
                    }
                }
            }
            if s.scanned >= cap {
                break;
            }
        }
        if s.scanned >= cap {
            s.more = app.db.query_i64(&format!("SELECT COUNT(*) FROM {{posts}} WHERE ID > ? AND {filter}"), &params![last]) > 0;
            break;
        }
    }
    s
}

/// WordPress's own multisite tables.
const MULTISITE_TABLES: &[&str] = &["blogs", "blogmeta", "site", "sitemeta", "signups", "registration_log", "blog_versions"];
/// Below this estimate a table is counted exactly.
const EXACT_BELOW: i64 = 50_000;

/// The site's tables with row counts: exact on SQLite and for small tables, otherwise the
/// database's estimate (MySQL table_rows, Postgres reltuples), marked as estimated.
fn table_rows(app: &App) -> Vec<(String, i64, bool)> {
    let prefix = &app.db.prefix;
    let raw: Vec<(String, Option<i64>)> = match app.db.dialect {
        crate::db::Dialect::Sqlite => {
            app.db.rows("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name", &[]).into_iter().map(|r| (r.str(0), None)).filter(|(n, _)| !app.db.is_search_index_table(n)).collect()
        }
        crate::db::Dialect::Mysql => app
            .db
            .rows("SELECT table_name, table_rows FROM information_schema.tables WHERE table_schema = DATABASE() ORDER BY table_name", &[])
            .into_iter()
            .map(|r| (r.str(0), Some(r.i64(1))))
            .collect(),
        crate::db::Dialect::Postgres => app
            .db
            .rows("SELECT c.relname, c.reltuples::bigint FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = current_schema() AND c.relkind = 'r' ORDER BY c.relname", &[])
            .into_iter()
            .map(|r| (r.str(0), Some(r.i64(1))))
            .collect(),
    };
    raw.into_iter()
        .filter(|(n, _)| n.starts_with(prefix.as_str()))
        .take(2000)
        .map(|(n, est)| match est {
            Some(e) if e >= EXACT_BELOW => (n, e, true),
            _ => {
                let rows = app.db.query_i64(&format!("SELECT COUNT(*) FROM {}", app.db.ident(&n)), &[]);
                (n, rows, false)
            }
        })
        .collect()
}

/// Tables besides the core ones: (name, rows, owner, estimated). A network's own tables count as
/// WordPress's; each subsite's tables (wp_2_posts…) are grouped in `subsites`.
fn extra_tables(app: &App) -> (Vec<(String, i64, String, bool)>, Vec<Value>) {
    static SUB: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^(\d+)_(.+)$").unwrap());
    let prefix = app.db.prefix.clone();
    let reg = app.opt_json("rp_plugin_tables");
    let mut out = Vec::new();
    let mut subsites: BTreeMap<i64, (usize, i64, Vec<String>)> = BTreeMap::new();
    for (name, rows, est) in table_rows(app) {
        let short = &name[prefix.len()..];
        if crate::db::TABLES.contains(&short) {
            continue;
        }
        if let Some(c) = SUB.captures(short) {
            let e = subsites.entry(c[1].parse().unwrap_or(0)).or_default();
            e.0 += 1;
            e.1 += rows;
            if e.2.len() < 30 {
                e.2.push(c[2].to_string());
            }
            continue;
        }
        let owner = if MULTISITE_TABLES.contains(&short) {
            "WordPress multisite".to_string()
        } else if let Some(slug) = reg[short]["slug"].as_str() {
            format!("plugin {slug}")
        } else {
            "unknown".to_string()
        };
        if out.len() < 500 {
            out.push((name, rows, owner, est));
        }
    }
    let subs = subsites.into_iter().take(200).map(|(id, (n, rows, names))| json!({"blog_id": id, "tables": n, "rows": rows, "names": names})).collect();
    (out, subs)
}

// ------------------------------------------------------------------ plugins

/// PHP read across all plugins for one inventory.
const SOURCE_TOTAL_CAP: u64 = 48 << 20;

thread_local! {
    /// What is left of SOURCE_TOTAL_CAP in the inventory being built.
    static SOURCE_LEFT: std::cell::Cell<u64> = const { std::cell::Cell::new(SOURCE_TOTAL_CAP) };
}

/// What a plugin's PHP registers: shortcodes, content types and taxonomies (literal names only).
/// At most SOURCE_BYTES_CAP per plugin and SOURCE_TOTAL_CAP across all of them.
fn registered(dir: &Path) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>) {
    if SOURCE_LEFT.get() == 0 {
        return Default::default();
    }
    static SC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"add_shortcode\s*\(\s*['"]([A-Za-z0-9_-]{1,60})['"]"#).unwrap());
    static PT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"register_post_type\s*\(\s*['"]([a-z0-9_-]{1,40})['"]"#).unwrap());
    static TX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"register_taxonomy\s*\(\s*['"]([a-z0-9_-]{1,40})['"]"#).unwrap());
    let (mut sc, mut pt, mut tx) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let files: Vec<PathBuf> = if dir.is_dir() {
        crate::ai::workspace::walk(dir, SOURCE_FILES_CAP * 4).into_iter().filter(|(f, _)| f.ends_with(".php")).take(SOURCE_FILES_CAP).map(|(f, _)| dir.join(f)).collect()
    } else {
        vec![dir.to_path_buf()]
    };
    let mut total = 0u64;
    for f in files {
        // Never through a link (walk skips them; a single-file plugin is checked here).
        if std::fs::symlink_metadata(&f).map(|m| !m.file_type().is_file()).unwrap_or(true) {
            continue;
        }
        let Ok(text) = std::fs::read(&f) else { continue };
        let text = String::from_utf8_lossy(&text[..text.len().min(512 << 10)]).to_string();
        total += text.len() as u64;
        SOURCE_LEFT.set(SOURCE_LEFT.get().saturating_sub(text.len() as u64));
        sc.extend(SC.captures_iter(&text).map(|c| c[1].to_string()));
        pt.extend(PT.captures_iter(&text).map(|c| c[1].to_string()));
        tx.extend(TX.captures_iter(&text).map(|c| c[1].to_string()));
        if total > SOURCE_BYTES_CAP || SOURCE_LEFT.get() == 0 {
            break;
        }
    }
    (sc, pt, tx)
}

fn plugins(app: &App, scan: &Scan, tables: &[(String, i64, String, bool)], post_types: &[(String, i64)], taxonomies: &[(String, i64)]) -> Vec<Value> {
    let dir = app.cfg.plugins_dir();
    let active = active_wp_plugins(app);
    let mut found: BTreeMap<String, (PathBuf, crate::plugins::Manifest)> = BTreeMap::new();
    let mut present_any: BTreeSet<String> = BTreeSet::new();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten().take(1000) {
        let p = e.path();
        let slug = e.file_name().to_string_lossy().trim_end_matches(".php").to_string();
        if slug.starts_with('.') {
            continue;
        }
        present_any.insert(slug.clone());
        if !is_wordpress_plugin(&p) {
            continue;
        }
        let m = if p.is_dir() { crate::plugins::read_manifest(&p) } else { crate::plugins::php_header_manifest(&p) };
        if let Some(m) = m {
            found.insert(slug, (p, m));
        }
    }
    let mut slugs: Vec<String> = found.keys().cloned().collect();
    for a in &active {
        // Active in WordPress but no folder here (a RustPress plugin of that name isn't WordPress's).
        if !present_any.contains(a) && !slugs.contains(a) {
            slugs.push(a.clone());
        }
    }
    let mut out = Vec::new();
    for slug in slugs {
        let k = known(&slug);
        let under = slug.replace('-', "_");
        let own_prefixes: Vec<String> = if slug.len() >= 3 { vec![format!("{under}_"), format!("{slug}-"), format!("{under}")] } else { Vec::new() };
        let opt_patterns: Vec<String> = k.map(|k| k.options.iter().map(|s| s.to_string()).collect()).unwrap_or_else(|| own_prefixes.clone());
        // One query for all of a plugin's names: exact, or a prefix when ending in _ or - (as
        // matches_any), so no option is counted twice.
        let (cond, vals) = name_filter("option_name", &opt_patterns);
        let (option_count, option_sample): (i64, BTreeSet<String>) = if cond.is_empty() {
            (0, BTreeSet::new())
        } else {
            (
                app.db.query_i64(&format!("SELECT COUNT(*) FROM {{options}} WHERE {cond}"), &vals),
                app.db.rows(&format!("SELECT option_name FROM {{options}} WHERE {cond} ORDER BY option_name LIMIT 15"), &vals).into_iter().map(|r| r.str(0)).collect(),
            )
        };
        let table_patterns: Vec<String> = k.map(|k| k.tables.iter().map(|s| s.to_string()).collect()).unwrap_or_else(|| if slug.len() >= 3 { vec![format!("{under}_")] } else { Vec::new() });
        let prefix = &app.db.prefix;
        let my_tables: Vec<Value> = tables
            .iter()
            .filter(|(n, _, _, _)| n.strip_prefix(prefix.as_str()).is_some_and(|short| matches_any(short, &table_patterns.iter().map(|s| s.as_str()).collect::<Vec<_>>())))
            .map(|(n, rows, _, est)| json!({"name": n, "rows": rows, "estimated": est}))
            .collect();
        let (src_sc, src_pt, src_tx) = found.get(&slug).map(|(p, _)| registered(p)).unwrap_or_default();
        let sc_patterns: Vec<&str> = k.map(|k| k.shortcodes.to_vec()).unwrap_or_default();
        let my_sc: Vec<Value> = scan
            .shortcodes
            .iter()
            .filter(|(tag, _)| src_sc.contains(*tag) || matches_any(tag, &sc_patterns))
            .take(100)
            .map(|(tag, u)| json!({"tag": tag, "uses": u.uses, "posts": u.posts, "sample_posts": u.sample}))
            .collect();
        let pt_patterns: Vec<&str> = k.map(|k| k.post_types.to_vec()).unwrap_or_default();
        let my_pt: Vec<Value> = post_types.iter().filter(|(t, _)| src_pt.contains(t) || matches_any(t, &pt_patterns)).map(|(t, c)| json!({"name": t, "count": c})).collect();
        let my_tx: Vec<Value> = taxonomies
            .iter()
            .filter(|(t, _)| src_tx.contains(t) || (slug == "woocommerce" && (t.starts_with("product_") || t.starts_with("pa_"))))
            .map(|(t, c)| json!({"name": t, "count": c}))
            .collect();
        let (name, version, description, present) = match found.get(&slug) {
            Some((_, m)) => (m.name.clone(), m.version.clone(), m.description.clone(), true),
            None => (k.map(|k| k.name.to_string()).unwrap_or_else(|| slug.clone()), String::new(), String::new(), false),
        };
        out.push(json!({
            "slug": slug, "name": name, "version": version,
            "description": description.chars().take(300).collect::<String>(),
            "active_in_wp": active.contains(&slug), "files_present": present,
            "known": k.map(|k| json!({"name": k.name, "what": k.what, "coverage": k.coverage, "how": k.how})),
            "companion_of_theme": theme_features::companion_of(&slug),
            "tables": my_tables,
            "options": {"count": option_count, "sample": option_sample},
            "shortcodes": my_sc, "post_types": my_pt, "taxonomies": my_tx,
        }));
    }
    // Active ones first, then by name.
    out.sort_by_key(|p| (p["active_in_wp"] != true, p["name"].as_str().unwrap_or("").to_lowercase()));
    out
}

/// Must-use plugins (`mu-plugins/`, always on in WordPress): listed like plugins, with the
/// content types and taxonomies they register attributed to them.
fn must_use(app: &App, post_types: &[(String, i64)], taxonomies: &[(String, i64)]) -> Vec<Value> {
    let dir = app.cfg.content_path().join("mu-plugins");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten().take(200) {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let is_file = e.file_type().map(|t| t.is_file()).unwrap_or(false);
        if name.starts_with('.') || !is_file || !name.ends_with(".php") {
            continue;
        }
        let head = std::fs::read(&p).map(|b| String::from_utf8_lossy(&b[..b.len().min(8192)]).to_string()).unwrap_or_default();
        let title = crate::util::header_field(&head, "Plugin Name").unwrap_or_else(|| name.clone());
        let (_, pt, tx) = registered(&p);
        out.push(json!({
            "slug": format!("mu-plugins/{name}"), "name": title, "version": "", "description": "Must-use plugin (always on in WordPress).",
            "active_in_wp": true, "files_present": true, "must_use": true, "known": Value::Null, "tables": [], "options": {"count": 0, "sample": []}, "shortcodes": [],
            "post_types": post_types.iter().filter(|(t, _)| pt.contains(t)).map(|(t, c)| json!({"name": t, "count": c})).collect::<Vec<_>>(),
            "taxonomies": taxonomies.iter().filter(|(t, _)| tx.contains(t)).map(|(t, c)| json!({"name": t, "count": c})).collect::<Vec<_>>(),
        }));
    }
    out
}

/// WordPress drop-ins (files in the content folder that replace parts of WordPress).
fn dropins(app: &App) -> Vec<Value> {
    const DROPINS: &[(&str, &str)] = &[
        ("object-cache.php", "Not needed: RustPress keeps its own caches in memory."),
        ("advanced-cache.php", "Not needed: Settings › Speed has the page cache."),
        ("db.php", "Not needed: RustPress connects to the database itself (database_url)."),
        ("db-error.php", "Not needed."),
        ("sunrise.php", "Multisite domain mapping: not needed for one site; for a network, ask the owner."),
        ("maintenance.php", "Not needed: RustPress has its own maintenance and read-only modes."),
        ("install.php", "Not needed."),
        ("php-error.php", "Not needed."),
        ("fatal-error-handler.php", "Not needed."),
        ("blog-deleted.php", "Multisite only."),
        ("blog-inactive.php", "Multisite only."),
        ("blog-suspended.php", "Multisite only."),
    ];
    let dir = app.cfg.content_path();
    DROPINS.iter().filter(|(f, _)| std::fs::symlink_metadata(dir.join(f)).map(|m| m.is_file()).unwrap_or(false)).map(|(f, note)| json!({"file": f, "note": note})).collect()
}

// ------------------------------------------------------------------ page builders

fn builder_pages(app: &App, join_cond: &str, content_cond: Option<(&str, i64)>) -> Value {
    let filter = "p.post_type NOT IN ('revision', 'nav_menu_item') AND p.post_status NOT IN ('auto-draft', 'trash')";
    let (count_sql, list_sql) = match content_cond {
        // Content matches: the count comes from the one content scan; the list stops at its LIMIT.
        Some((c, _)) => (String::new(), format!("SELECT p.ID, p.post_title, p.post_type, p.post_status FROM {{posts}} p WHERE {c} AND {filter} ORDER BY p.ID LIMIT {}", PAGE_LIST_CAP + 1)),
        None => (
            format!("SELECT COUNT(DISTINCT p.ID) FROM {{posts}} p JOIN {{postmeta}} m ON m.post_id = p.ID WHERE ({join_cond}) AND {filter}"),
            format!(
                "SELECT DISTINCT p.ID, p.post_title, p.post_type, p.post_status FROM {{posts}} p JOIN {{postmeta}} m ON m.post_id = p.ID WHERE ({join_cond}) AND {filter} ORDER BY p.ID LIMIT {}",
                PAGE_LIST_CAP + 1
            ),
        ),
    };
    let rows = app.db.rows(&list_sql, &[]);
    let count = match content_cond {
        Some((_, n)) => n.max(rows.len().min(PAGE_LIST_CAP as usize) as i64),
        None => app.db.query_i64(&count_sql, &[]),
    };
    let more = rows.len() as i64 > PAGE_LIST_CAP;
    // One query for all the pages' links, not one per page.
    app.prime_posts(&rows.iter().take(PAGE_LIST_CAP as usize).map(|r| r.i64(0)).collect::<Vec<_>>());
    let pages: Vec<Value> = rows
        .into_iter()
        .take(PAGE_LIST_CAP as usize)
        .map(|r| {
            let url = app.get_post(r.i64(0)).map(|p| app.permalink(&p)).unwrap_or_default();
            json!({"id": r.i64(0), "title": r.str(1), "type": r.str(2), "status": r.str(3), "url": url})
        })
        .collect();
    json!({"count": count, "pages": pages, "more": more})
}

fn builders(app: &App, scan: &Scan) -> Value {
    let mut elementor = builder_pages(app, "(m.meta_key = '_elementor_edit_mode' AND m.meta_value = 'builder') OR m.meta_key = '_elementor_data'", None);
    elementor["library_templates"] = json!(app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type = 'elementor_library' AND post_status NOT IN ('auto-draft', 'trash')", &[]));
    elementor["templates"] = elementor_templates(app);
    let kit: i64 = app.opt("elementor_active_kit").parse().unwrap_or(0);
    if kit > 0 {
        let s = kit_settings(app, kit);
        let pick = |key: &str, fields: &[&str]| -> Vec<Value> {
            s[key].as_array().map(|a| a.iter().take(40).map(|c| Value::Object(fields.iter().filter_map(|f| c.get(*f).map(|v| (f.to_string(), v.clone()))).collect())).collect()).unwrap_or_default()
        };
        elementor["kit"] = json!({
            "id": kit,
            "colors": pick("system_colors", &["_id", "title", "color"]).into_iter().chain(pick("custom_colors", &["_id", "title", "color"])).collect::<Vec<_>>(),
            "fonts": pick("system_typography", &["_id", "title", "typography_font_family", "typography_font_weight"]).into_iter().chain(pick("custom_typography", &["_id", "title", "typography_font_family", "typography_font_weight"])).collect::<Vec<_>>(),
        });
    }
    json!({
        "elementor": elementor,
        "divi": builder_pages(app, "m.meta_key = '_et_pb_use_builder' AND m.meta_value = 'on'", None),
        "wpbakery": match scan.shortcodes.get("vc_row").map(|s| s.posts).unwrap_or(0) {
            // The scan read every post and found none: no second pass over the content.
            0 if !scan.more => json!({"count": 0, "pages": [], "more": false}),
            n => builder_pages(app, "", Some(("p.post_content LIKE '%[vc_row%'", n))),
        },
        "beaver": builder_pages(app, "(m.meta_key = '_fl_builder_enabled' AND m.meta_value = '1') OR m.meta_key = '_fl_builder_data'", None),
        "others": Value::Object(["bricks", "oxygen", "betheme", "cornerstone", "avada", "enfold", "flatsome", "salient", "newspaper", "impreza"].iter().map(|b| (b.to_string(), json!(builder_count(app, b)))).filter(|(_, n)| *n != json!(0)).collect()),
        "widgets": widget_use(app),
    })
}

/// The active Elementor kit's settings (global colours, fonts, layout), as JSON.
fn kit_settings(app: &App, kit: i64) -> Value {
    app.db.get_meta(crate::db::MetaType::Post, kit, "_elementor_page_settings").map(|s| crate::util::maybe_unserialize(&s)).unwrap_or(Value::Null)
}

// ------------------------------------------------------------------ folders and builders

/// A folder name from an option (stylesheet, template): one plain path segment.
fn plain_name(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\', '\0'])
}

/// The active theme's folder and its parent's, never through a link.
pub(crate) fn active_theme_dirs(app: &App) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for slug in [app.opt("stylesheet"), app.opt("template")] {
        if !plain_name(&slug) {
            continue;
        }
        let d = app.cfg.themes_dir().join(&slug);
        if std::fs::symlink_metadata(&d).map(|m| m.is_dir()).unwrap_or(false) && !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// Every WordPress theme and plugin folder: (kind, slug, folder), never through a link.
pub(crate) fn wp_source_dirs(app: &App) -> Vec<(&'static str, String, PathBuf)> {
    let mut out = Vec::new();
    for t in crate::themes::list(app).into_iter().take(200) {
        if crate::themes::is_wordpress_theme(&t.dir) && std::fs::symlink_metadata(&t.dir).map(|m| m.is_dir()).unwrap_or(false) {
            out.push(("theme", t.slug.clone(), t.dir.clone()));
        }
    }
    for e in std::fs::read_dir(app.cfg.plugins_dir()).into_iter().flatten().flatten().take(1000) {
        let p = e.path();
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) && is_wordpress_plugin(&p) {
            out.push(("plugin", e.file_name().to_string_lossy().to_string(), p));
        }
    }
    out
}

/// The page builders read_builder_data knows, in the order they are looked for.
pub const BUILDERS: &[&str] = &["elementor", "beaver", "bricks", "oxygen", "betheme", "cornerstone", "divi", "avada", "enfold", "flatsome", "salient", "newspaper", "impreza", "wpbakery"];

/// How a page shows it is built with `b`: a meta key (with a value, or any) or content markers.
enum Mark {
    Meta(&'static [(&'static str, Option<&'static str>)]),
    Content(&'static [&'static str]),
}

fn builder_mark(b: &str) -> Option<Mark> {
    Some(match b {
        "elementor" => Mark::Meta(&[("_elementor_data", None)]),
        "beaver" => Mark::Meta(&[("_fl_builder_data", None)]),
        "bricks" => Mark::Meta(&[("_bricks_page_content_2", None)]),
        "oxygen" => Mark::Meta(&[("ct_builder_json", None), ("ct_builder_shortcodes", None)]),
        "betheme" => Mark::Meta(&[("mfn-page-items", None)]),
        "cornerstone" => Mark::Meta(&[("_cornerstone_data", None)]),
        "divi" => Mark::Content(&["[et_pb_"]),
        "avada" => Mark::Content(&["[fusion_builder_container"]),
        "enfold" => Mark::Content(&["[av_section", "[av_one_", "[av_textblock", "[av_layout_row"]),
        "flatsome" => Mark::Content(&["[ux_", "[section"]),
        "salient" => Mark::Content(&["[nectar_"]),
        "newspaper" => Mark::Content(&["[tdc_zone", "[td_block"]),
        "impreza" => Mark::Content(&["[us_"]),
        "wpbakery" => Mark::Content(&["[vc_row"]),
        _ => return None,
    })
}

/// How many pages are built with `b`.
pub(crate) fn builder_count(app: &App, b: &str) -> i64 {
    let filter = "p.post_type NOT IN ('revision', 'nav_menu_item') AND p.post_status NOT IN ('auto-draft', 'trash')";
    match builder_mark(b) {
        Some(Mark::Meta(keys)) => {
            let cond = keys.iter().map(|(k, _)| format!("m.meta_key = '{k}'")).collect::<Vec<_>>().join(" OR ");
            app.db.query_i64(&format!("SELECT COUNT(DISTINCT p.ID) FROM {{posts}} p JOIN {{postmeta}} m ON m.post_id = p.ID WHERE ({cond}) AND m.meta_value <> '' AND {filter}"), &[])
        }
        Some(Mark::Content(marks)) => {
            let cond = marks.iter().map(|m| format!("p.post_content LIKE '%{m}%'")).collect::<Vec<_>>().join(" OR ");
            app.db.query_i64(&format!("SELECT COUNT(*) FROM {{posts}} p WHERE ({cond}) AND {filter}"), &[])
        }
        None => 0,
    }
}

/// An outline of shortcode-built content: one line per tag, indented by nesting, with the
/// text between tags shortened.
fn shortcode_outline(content: &str) -> Vec<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\[(/)?([A-Za-z][A-Za-z0-9_-]{0,60})([^\[\]]{0,2000})\]").unwrap());
    let content = cut(content, 400_000);
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut last = 0;
    for c in RE.captures_iter(&content) {
        let m = c.get(0).unwrap();
        let text: String = crate::util::strip_tags(&content[last..m.start()]).split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            out.push(format!("{}“{}”", "  ".repeat(stack.len().min(30)), text.chars().take(80).collect::<String>()));
        }
        last = m.end();
        let tag = c[2].to_string();
        if c.get(1).is_some() {
            if let Some(pos) = stack.iter().rposition(|t| *t == tag) {
                stack.truncate(pos);
            }
            continue;
        }
        let attrs: String = c[3].trim().trim_end_matches('/').trim().chars().take(120).collect();
        out.push(format!("{}{tag}{}", "  ".repeat(stack.len().min(30)), if attrs.is_empty() { String::new() } else { format!(" {attrs}") }));
        if content[m.end()..].contains(&format!("[/{tag}]")) && stack.len() < 60 {
            stack.push(tag);
        }
        if out.len() >= 800 {
            out.push("…[outline cut at 800 lines]".into());
            break;
        }
    }
    out
}

// ------------------------------------------------------------------ mail

/// Mail plugins' settings the owner re-enters in Settings › Email: the host, port, encryption and
/// sender only (an allowlist: users, passwords and API keys are never read).
pub fn mail_settings(app: &App) -> Value {
    let pick = |v: &Value, fields: &[(&str, &str)]| -> Map<String, Value> {
        fields
            .iter()
            .filter_map(|(path, name)| {
                v.pointer(path).filter(|x| !x.is_null() && *x != "").map(|x| {
                    (
                        name.to_string(),
                        match x {
                            Value::String(s) => json!(s.chars().take(200).collect::<String>()),
                            Value::Number(_) | Value::Bool(_) => x.clone(),
                            _ => json!("(set)"),
                        },
                    )
                })
            })
            .collect()
    };
    let mut out = Map::new();
    let wms = crate::util::maybe_unserialize(&app.opt("wp_mail_smtp"));
    let m = pick(
        &wms,
        &[
            ("/mail/mailer", "mailer"),
            ("/mail/from_email", "from_email"),
            ("/mail/from_name", "from_name"),
            ("/smtp/host", "host"),
            ("/smtp/port", "port"),
            ("/smtp/encryption", "encryption"),
            ("/smtp/auth", "auth"),
        ],
    );
    if !m.is_empty() {
        out.insert("WP Mail SMTP".into(), Value::Object(m));
    }
    let post = crate::util::maybe_unserialize(&app.opt("postman_options"));
    let m = pick(&post, &[("/transport_type", "mailer"), ("/hostname", "host"), ("/port", "port"), ("/enc_type", "encryption"), ("/sender_email", "from_email"), ("/sender_name", "from_name")]);
    if !m.is_empty() {
        out.insert("Post SMTP".into(), Value::Object(m));
    }
    let fluent = crate::util::maybe_unserialize(&app.opt("fluentmail-settings"));
    for (i, (_, c)) in fluent["connections"].as_object().into_iter().flatten().take(5).enumerate() {
        let m = pick(
            &c["provider_settings"],
            &[("/provider", "mailer"), ("/host", "host"), ("/port", "port"), ("/encryption", "encryption"), ("/sender_email", "from_email"), ("/sender_name", "from_name")],
        );
        if !m.is_empty() {
            out.insert(format!("FluentSMTP {}", i + 1), Value::Object(m));
        }
    }
    let easy = crate::util::maybe_unserialize(&app.opt("swpsmtp_options"));
    let m = pick(
        &easy,
        &[("/from_email_field", "from_email"), ("/from_name_field", "from_name"), ("/smtp_settings/host", "host"), ("/smtp_settings/port", "port"), ("/smtp_settings/type_encryption", "encryption")],
    );
    if !m.is_empty() {
        out.insert("Easy WP SMTP".into(), Value::Object(m));
    }
    Value::Object(out)
}

// ------------------------------------------------------------------ Elementor theme builder, widgets

/// Builder pages read for widget counts (each layout parsed once).
const WIDGET_SCAN: i64 = 3000;

/// Elementor Pro theme-builder templates (elementor_library posts) by type, with their display
/// conditions and whether the site uses them (conditions set, or placed by a template shortcode
/// or widget). Popups count as used only with conditions or triggers.
fn elementor_templates(app: &App) -> Value {
    let rows = app.db.rows("SELECT ID, post_title, post_status FROM {posts} WHERE post_type = 'elementor_library' AND post_status NOT IN ('auto-draft', 'trash') ORDER BY ID LIMIT 500", &[]);
    if rows.is_empty() {
        return json!([]);
    }
    // The theme builder's own index: {"header": {"12": ["include/general"]}, …}.
    let index = crate::util::maybe_unserialize(&app.opt("elementor_pro_theme_builder_conditions"));
    // Templates placed by id: [elementor-template id="12"] or a template widget's template_id.
    static REF: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"elementor-template\s+id=["']?(\d+)|"template_id"\s*:\s*"?(\d+)"#).unwrap());
    let mut referenced: BTreeSet<i64> = BTreeSet::new();
    for r in app.db.rows("SELECT post_content FROM {posts} WHERE post_content LIKE '%elementor-template%' AND post_status NOT IN ('auto-draft', 'trash') LIMIT 2000", &[]) {
        referenced.extend(REF.captures_iter(&r.str(0)).filter_map(|c| c.get(1).or(c.get(2)).and_then(|m| m.as_str().parse::<i64>().ok())));
    }
    for r in app.db.rows("SELECT meta_value FROM {postmeta} WHERE meta_key = '_elementor_data' AND meta_value LIKE '%template_id%' LIMIT 2000", &[]) {
        referenced.extend(REF.captures_iter(&r.str(0)).filter_map(|c| c.get(1).or(c.get(2)).and_then(|m| m.as_str().parse::<i64>().ok())));
    }
    let meta = |id: i64, k: &str| app.db.get_meta(crate::db::MetaType::Post, id, k).unwrap_or_default();
    let mut out = Vec::new();
    for r in rows {
        let id = r.i64(0);
        let kind = meta(id, "_elementor_template_type");
        let mut conditions: Vec<String> = crate::util::maybe_unserialize(&meta(id, "_elementor_conditions")).as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect();
        if let Some(c) = index[kind.as_str()][id.to_string()].as_array() {
            conditions.extend(c.iter().filter_map(|c| c.as_str().map(String::from)).filter(|c| !conditions.contains(c)).collect::<Vec<_>>());
        }
        conditions.truncate(30);
        let triggers = if kind == "popup" { crate::util::maybe_unserialize(&meta(id, "_elementor_popup_display_settings"))["triggers"].as_object().is_some_and(|t| !t.is_empty()) } else { false };
        let placed = referenced.contains(&id);
        let used = !conditions.is_empty() || placed || triggers;
        out.push(json!({"id": id, "title": cut(&r.str(1), 200), "type": if kind.is_empty() { "page".to_string() } else { kind }, "status": r.str(2), "conditions": conditions, "placed_by_id": placed, "popup_triggers": triggers, "used": used}));
    }
    Value::Array(out)
}

/// Widget and element types used in builder layouts (Elementor and its add-ons, Bricks, Oxygen):
/// how many times, on which pages. Only these get rebuilt.
fn widget_use(app: &App) -> Value {
    let mut uses: BTreeMap<String, (i64, BTreeSet<i64>)> = BTreeMap::new();
    let mut add = |name: String, post: i64| {
        if name.is_empty() || name.len() > 80 || (uses.len() >= 400 && !uses.contains_key(&name)) {
            return;
        }
        let e = uses.entry(name).or_default();
        e.0 += 1;
        if e.1.len() < 10 {
            e.1.insert(post);
        }
    };
    fn walk(v: &Value, depth: usize, f: &mut dyn FnMut(&Value)) {
        if depth > 40 {
            return;
        }
        match v {
            Value::Array(a) => a.iter().for_each(|x| walk(x, depth + 1, f)),
            Value::Object(m) => {
                f(v);
                for k in ["elements", "children"] {
                    if let Some(x) = m.get(k) {
                        walk(x, depth + 1, f);
                    }
                }
            }
            _ => {}
        }
    }
    let mut scanned = 0i64;
    let mut more = false;
    for (key, prefix) in [("_elementor_data", ""), ("_bricks_page_content_2", "bricks:"), ("ct_builder_json", "oxygen:")] {
        let mut last = 0i64;
        loop {
            let rows = app.db.rows("SELECT meta_id, post_id, meta_value FROM {postmeta} WHERE meta_key = ? AND meta_id > ? ORDER BY meta_id LIMIT 100", &params![key, last]);
            if rows.is_empty() {
                break;
            }
            for r in &rows {
                last = r.i64(0);
                let post = r.i64(1);
                scanned += 1;
                let v = crate::util::maybe_unserialize(&r.str(2));
                walk(&v, 0, &mut |el| {
                    let name = match prefix {
                        "" => el["widgetType"].as_str().unwrap_or(""),
                        _ => el["name"].as_str().unwrap_or(""),
                    };
                    if !name.is_empty() {
                        add(format!("{prefix}{name}"), post);
                    }
                });
            }
            if scanned >= WIDGET_SCAN {
                more = true;
                break;
            }
        }
        if more {
            break;
        }
    }
    let mut list: Vec<Value> = uses.into_iter().map(|(name, (n, posts))| json!({"widget": name, "uses": n, "pages": posts.into_iter().collect::<Vec<_>>()})).collect();
    list.sort_by_key(|w| -w["uses"].as_i64().unwrap_or(0));
    json!({"widgets": list, "layouts_scanned": scanned, "more": more})
}

// ------------------------------------------------------------------ agent tools

/// `wp_inventory`: a compact summary, or one section a page at a time.
pub fn inventory_text(app: &App, section: &str, page: usize, refresh: bool) -> String {
    let inv = inventory(app, refresh);
    let per = if section == "plugins" { 10 } else { 50 };
    let page = page.max(1);
    let paged = |key: &str, list: &Value| -> String {
        let a = list.as_array().cloned().unwrap_or_default();
        let total = a.len();
        let items: Vec<Value> = a.into_iter().skip((page - 1) * per).take(per).collect();
        let next = if page * per < total { format!(" More: page {}.", page + 1) } else { String::new() };
        format!("{key}: {total} in all, page {page} ({} shown).{next}\n{}", items.len(), serde_json::to_string(&items).unwrap_or_default())
    };
    let body = match section {
        "identity" => serde_json::to_string(&inv["identity"]).unwrap_or_default(),
        "themes" => serde_json::to_string(&inv["themes"]).unwrap_or_default(),
        "plugins" => paged("plugins", &inv["plugins"]),
        "shortcodes" => format!(
            "{} (scanned {} posts{})",
            paged("shortcodes", &inv["shortcodes"]),
            inv["scan"]["posts_scanned"],
            if inv["scan"]["more"] == true { format!(", the first {SCAN_CAP}; more exist") } else { String::new() }
        ),
        "tables" => paged("tables", &inv["tables"]),
        "content_types" => format!("{}\n{}", paged("post_types", &inv["post_types"]), paged("taxonomies", &inv["taxonomies"])),
        "builder_pages" => {
            let mut all = Vec::new();
            for b in ["elementor", "divi", "wpbakery", "beaver"] {
                for p in inv["builders"][b]["pages"].as_array().into_iter().flatten() {
                    let mut p = p.clone();
                    p["builder"] = json!(b);
                    all.push(p);
                }
            }
            let templates = &inv["builders"]["elementor"]["templates"];
            let widgets = &inv["builders"]["widgets"];
            format!(
                "{}\nOther builders (pages): {}\nElementor templates (theme builder; used = display conditions, triggers or placed by id): {}\nWidget types in use ({} layouts read{}): {}",
                paged("builder pages (the first 200 per builder)", &Value::Array(all)),
                inv["builders"]["others"],
                serde_json::to_string(templates).unwrap_or_default(),
                widgets["layouts_scanned"],
                if widgets["more"] == true { ", more exist" } else { "" },
                serde_json::to_string(&widgets["widgets"]).unwrap_or_default()
            )
        }
        "meta_keys" => serde_json::to_string(&fields::meta_keys(app, page)).unwrap_or_default(),
        _ => {
            // The summary: enough to plan, with where to look next.
            let plugins: Vec<Value> = inv["plugins"].as_array().into_iter().flatten().map(|p| json!({"slug": p["slug"], "name": p["name"], "active_in_wp": p["active_in_wp"], "files_present": p["files_present"], "coverage": p["known"]["coverage"], "tables": p["tables"].as_array().map(|a| a.len()).unwrap_or(0), "options": p["options"]["count"], "shortcodes_in_use": p["shortcodes"].as_array().map(|a| a.iter().map(|s| s["tag"].clone()).collect::<Vec<_>>()).unwrap_or_default(), "post_types": p["post_types"]})).collect();
            let builders: Map<String, Value> = ["elementor", "divi", "wpbakery", "beaver"].iter().map(|b| (b.to_string(), inv["builders"][b]["count"].clone())).collect();
            let summary = json!({
                "identity": inv["identity"],
                "active_theme": inv["themes"]["active"],
                "wordpress_themes": inv["themes"]["wordpress_themes"].as_array().map(|a| a.iter().map(|t| json!({"slug": t["slug"], "name": t["name"], "kind": t["kind"], "active": t["active"], "parent": t["parent"]})).collect::<Vec<_>>()),
                "plugins": plugins,
                "builder_pages": builders,
                "elementor_kit": inv["builders"]["elementor"]["kit"],
                "elementor_templates_used": inv["builders"]["elementor"]["templates"].as_array().map(|a| a.iter().filter(|t| t["used"] == true).map(|t| json!([t["id"], t["type"]])).collect::<Vec<_>>()),
                "other_builders": inv["builders"]["others"],
                "widget_types_in_use": inv["builders"]["widgets"]["widgets"].as_array().map(|a| a.len()).unwrap_or(0),
                "theme_features": inv["themes"]["wordpress_themes"].as_array().map(|a| a.iter().filter(|t| !t["features"].is_null()).map(|t| json!({"theme": t["slug"], "features": t["features"]["summary"].as_array().map(|l| l.iter().map(|x| x["label"].clone()).collect::<Vec<_>>())})).collect::<Vec<_>>()),
                "mail": mail_settings(app),
                "shortcodes": inv["shortcodes"].as_array().map(|a| a.len()).unwrap_or(0),
                "extra_tables": inv["tables"].as_array().map(|a| a.iter().take(40).map(|t| json!([t["name"], t["rows"]])).collect::<Vec<_>>()),
                "scan": inv["scan"],
            });
            let mut s = serde_json::to_string(&summary).unwrap_or_default();
            if s.len() > 30_000 {
                s = cut(&s, 30_000);
                s.push_str(" …[cut: read the sections]");
            }
            format!("{s}\nSections (section, page): identity, themes, plugins, shortcodes, tables, content_types, builder_pages, meta_keys.")
        }
    };
    crate::ai::tools::untrusted(
        "wordpress_inventory",
        &format!("{SECRETS_NOTE}\nWordPress inventory of {} (built {}; data stays as it is).\n{body}", inv["identity"]["url"].as_str().unwrap_or(""), inv["generated"].as_str().unwrap_or("")),
    )
}

/// The folder (or single file) of a detected WordPress theme or plugin, never through a link.
pub fn source_root(app: &App, kind: &str, slug: &str) -> Result<(PathBuf, Option<String>), String> {
    let s = crate::ai::workspace::slug(slug);
    if s.is_empty() || s != slug {
        return Err(format!("Invalid slug “{slug}”."));
    }
    let base = match kind {
        "theme" => app.cfg.themes_dir(),
        "plugin" => app.cfg.plugins_dir(),
        _ => return Err("kind is theme or plugin.".into()),
    };
    let dir = base.join(&s);
    let is_dir = std::fs::symlink_metadata(&dir).map(|m| m.file_type().is_dir()).unwrap_or(false);
    if is_dir {
        let wp = if kind == "theme" { crate::themes::is_wordpress_theme(&dir) } else { is_wordpress_plugin(&dir) };
        if !wp {
            return Err(format!("“{s}” isn't a WordPress {kind} (for RustPress ones use list_installed_files / read_installed_file)."));
        }
        return Ok((dir, None));
    }
    // A single-file plugin (plugins/hello.php).
    let file = base.join(format!("{s}.php"));
    if kind == "plugin" && std::fs::symlink_metadata(&file).map(|m| m.file_type().is_file()).unwrap_or(false) && is_wordpress_plugin(&file) {
        return Ok((base, Some(format!("{s}.php"))));
    }
    Err(format!("No WordPress {kind} “{s}” in the content folder (wp_inventory lists them)."))
}

/// Settings and secrets a WordPress folder (or an uploaded import) may hold: never read.
pub(crate) fn private_name(rel: &str) -> bool {
    // The file a path really names (a trailing `/`, `/.` or space would hide it); unclear: private.
    let Ok(clean) = crate::ai::workspace::clean_rel_depth(rel, 32) else { return true };
    let clean = clean.to_string_lossy().replace('\\', "/");
    let file = clean.rsplit('/').next().unwrap_or(&clean).to_ascii_lowercase();
    file.starts_with("wp-config")
        || file.starts_with(".env")
        || file.starts_with(".htpasswd")
        || file.starts_with("id_rsa")
        || file.starts_with("id_ed25519")
        || file.contains("credential")
        || file.contains("secret")
        || [".sql", ".log", ".bak", ".key", ".pem", ".p12", ".pfx", ".keystore"].iter().any(|e| file.ends_with(e))
}

/// Read `rel` under `base` without following a link anywhere on the way, at most `max` bytes
/// (the second value: the file's size).
pub fn read_confined(base: &Path, rel: &str, max: usize) -> Result<(Vec<u8>, u64), String> {
    let clean = crate::ai::workspace::clean_rel_depth(rel, 16)?;
    let shown = clean.to_string_lossy().replace('\\', "/");
    if private_name(&shown) || !crate::ai::workspace::agent_visible(&shown) {
        return Err(format!("“{shown}” looks like a settings, credentials or data file; only code, templates and assets can be read."));
    }
    let segs: Vec<String> = clean.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    #[cfg(unix)]
    {
        use crate::plugins::files::at;
        use std::io::Read;
        let link = |e: std::io::Error| if at::is_link_error(&e) { "Links are not followed.".to_string() } else { format!("No such file: {shown}") };
        let mut dir = at::open_root(base).map_err(link)?;
        for seg in &segs[..segs.len() - 1] {
            dir = at::subdir(&dir, seg, false).map_err(link)?;
        }
        // Non-blocking open: a FIFO or device planted in a theme must not hang the read.
        let f = at::open(&dir, &segs[segs.len() - 1], libc::O_RDONLY | libc::O_NONBLOCK).map_err(link)?;
        let meta = f.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err(format!("No such file: {shown}"));
        }
        let mut buf = Vec::new();
        f.take(max as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        Ok((buf, meta.len()))
    }
    #[cfg(not(unix))]
    {
        let p = crate::ai::workspace::resolve(base, &shown)?;
        let canon = crate::config::real_path(&p).map_err(|_| format!("No such file: {shown}"))?;
        if !canon.starts_with(crate::config::real_path(base).map_err(|e| e.to_string())?) || !canon.is_file() {
            return Err(format!("No such file: {shown}"));
        }
        let data = std::fs::read(&canon).map_err(|e| e.to_string())?;
        let len = data.len() as u64;
        Ok((data.into_iter().take(max).collect(), len))
    }
}

/// `read_wp_source`: the files of a WordPress theme or plugin, or one file (numbered lines from
/// `from_line`). Read-only, confined to that folder, never settings or credentials.
pub fn read_source(app: &App, kind: &str, slug: &str, path: &str, from_line: usize, lines: usize) -> Result<String, String> {
    let (base, single) = source_root(app, kind, slug).map_err(|e| {
        // Active in WordPress but never uploaded (often a premium plugin or theme).
        let active = match kind {
            "plugin" => active_wp_plugins(app).iter().any(|a| a == slug),
            _ => app.opt("stylesheet") == slug || app.opt("template") == slug,
        };
        if active && e.starts_with("No WordPress") {
            unreadable::missing(kind, slug)
        } else {
            e
        }
    })?;
    let path = path.trim();
    if path.is_empty() {
        let files: Vec<String> = match &single {
            Some(f) => vec![f.clone()],
            None => crate::ai::workspace::walk_visible(&base, 3000)?.into_iter().filter(|f| !private_name(f)).collect(),
        };
        let total = files.len();
        let listed: Vec<String> = files.into_iter().take(1500).map(|f| format!("{f} ({} bytes)", std::fs::symlink_metadata(base.join(&f)).map(|m| m.len()).unwrap_or(0))).collect();
        let more = if total > listed.len() { format!("\n…and {} more", total - listed.len()) } else { String::new() };
        return Ok(crate::ai::tools::untrusted("file", &format!("{kind} {slug}: {total} readable files\n{}{more}", listed.join("\n"))));
    }
    if let Some(f) = &single {
        if path.trim_start_matches("./") != f {
            return Err(format!("This plugin is the single file {f}."));
        }
    }
    let (data, size) = read_confined(&base, path, READ_CAP + 1)?;
    if !crate::ai::workspace::is_text_path(Path::new(path)) {
        return Ok(format!("[{path}: binary file, {size} bytes]"));
    }
    // Encoded, obfuscated, minified or huge: described, not handed over as noise.
    // (A large file can still be read a part at a time with from_line.)
    if let Some(why) = unreadable::why(path, &data, size).filter(|w| from_line == 0 || !w.starts_with("too large")) {
        return Ok(crate::ai::tools::untrusted("file", &unreadable::message(kind, slug, path, &why)));
    }
    let text = String::from_utf8_lossy(&data).to_string();
    let out = if from_line > 0 {
        let total = text.lines().count();
        let shown: Vec<String> = text.lines().enumerate().skip(from_line - 1).take(lines.clamp(1, 2000)).map(|(i, l)| format!("{:>5}  {l}", i + 1)).collect();
        format!("{}\n[lines {from_line}–{} of {total}{}]", shown.join("\n"), from_line + shown.len().saturating_sub(1), if size as usize > READ_CAP { ", in the first 100 KB" } else { "" })
    } else if data.len() > READ_CAP {
        format!("{}\n…[truncated: {size} bytes; read the rest with from_line and lines]", cut(&text, READ_CAP))
    } else {
        text
    };
    Ok(crate::ai::tools::untrusted("file", &format!("{kind} {slug} / {path}\n{out}")))
}

/// An outline of an Elementor tree: one line per element (type, widget, a few telling settings).
fn elementor_outline(v: &Value, depth: usize, out: &mut Vec<String>) {
    let Some(a) = v.as_array() else { return };
    for el in a {
        if out.len() >= 600 || depth > 20 {
            return;
        }
        let s = &el["settings"];
        let mut bits: Vec<String> = Vec::new();
        for key in ["title", "heading", "text", "editor", "button_text", "html", "shortcode"] {
            if let Some(t) = s[key].as_str() {
                let plain: String = crate::util::strip_tags(t).split_whitespace().collect::<Vec<_>>().join(" ");
                bits.push(format!("{key}: {}", plain.chars().take(80).collect::<String>()));
            }
        }
        for (key, path) in [("image", "/image/url"), ("link", "/link/url"), ("bg", "/background_color"), ("color", "/title_color"), ("classes", "/_css_classes")] {
            if let Some(t) = s.pointer(path).and_then(|x| x.as_str()).filter(|t| !t.is_empty()) {
                bits.push(format!("{key}: {}", t.chars().take(120).collect::<String>()));
            }
        }
        let widget = el["widgetType"].as_str().map(|w| format!(":{w}")).unwrap_or_default();
        let risky = if matches!(el["widgetType"].as_str(), Some("html" | "shortcode" | "code-highlight")) { " [raw HTML/JS: sanitize]" } else { "" };
        out.push(format!(
            "{}{}{widget} #{}{risky}{}",
            "  ".repeat(depth),
            el["elType"].as_str().unwrap_or("?"),
            el["id"].as_str().unwrap_or(""),
            if bits.is_empty() { String::new() } else { format!(" — {}", bits.join("; ")) }
        ));
        elementor_outline(&el["elements"], depth + 1, out);
    }
}

/// `read_builder_data`: a page's page-builder data (Elementor JSON, Beaver Builder, Bricks,
/// Oxygen, BeTheme, Cornerstone layouts, or the shortcodes of Divi, WPBakery and the theme
/// builders: Avada, Enfold, Flatsome, Salient, Newspaper, Impreza), in parts, or an outline.
pub fn builder_data(app: &App, id: i64, builder: &str, offset: usize, max: usize, outline: bool) -> Result<String, String> {
    let p = app.get_post(id).ok_or_else(|| format!("No post {id}."))?;
    let meta = |k: &str| app.db.get_meta(crate::db::MetaType::Post, id, k).filter(|v| !v.trim().is_empty());
    let has = |b: &str| match builder_mark(b) {
        Some(Mark::Meta(keys)) => keys.iter().any(|(k, _)| meta(k).is_some()) || (b == "divi" && meta("_et_pb_use_builder").as_deref() == Some("on")),
        Some(Mark::Content(marks)) => marks.iter().any(|m| p.content.contains(m)) || (b == "divi" && meta("_et_pb_use_builder").as_deref() == Some("on")),
        None => false,
    };
    let builder = if builder.is_empty() { BUILDERS.iter().copied().find(|b| has(b)).ok_or_else(|| format!("Post {id} has no page builder data."))? } else { builder };
    if builder_mark(builder).is_none() {
        return Err(format!("builder is one of: {}.", BUILDERS.join(", ")));
    }
    if !has(builder) {
        return Err(format!("Post {id} has no {builder} data."));
    }
    // A serialized or JSON layout, as redacted JSON text.
    let layout = |raw: &str| -> String {
        let v = crate::util::maybe_unserialize(raw);
        if v.is_object() || v.is_array() {
            serde_json::to_string(&redact(&v)).unwrap_or_default()
        } else {
            redact_text(raw)
        }
    };
    let (data, extra) = match builder {
        "elementor" => {
            let raw = redact_text(&meta("_elementor_data").unwrap_or_default());
            let settings = meta("_elementor_page_settings").map(|s| compact(&crate::util::maybe_unserialize(&s), 4000)).unwrap_or(Value::Null);
            if outline {
                let tree: Value = serde_json::from_str(&raw).map_err(|e| format!("The Elementor data isn't valid JSON ({e}); read it raw."))?;
                let mut lines = Vec::new();
                elementor_outline(&tree, 0, &mut lines);
                (lines.join("\n"), format!("Page settings: {settings}"))
            } else {
                (raw, format!("Page settings: {settings}"))
            }
        }
        "beaver" => (layout(&meta("_fl_builder_data").unwrap_or_default()), String::new()),
        "bricks" => (layout(&meta("_bricks_page_content_2").unwrap_or_default()), "Bricks elements: a flat list linked by parent and children ids.".into()),
        "oxygen" => match meta("ct_builder_json") {
            Some(j) => (layout(&j), String::new()),
            None => {
                let sc = redact_text(&meta("ct_builder_shortcodes").unwrap_or_default());
                (if outline { shortcode_outline(&sc).join("\n") } else { sc }, String::new())
            }
        },
        "betheme" => {
            // Muffin Builder keeps a base64-encoded serialized array (older versions: serialized).
            let raw = meta("mfn-page-items").unwrap_or_default();
            let decoded = {
                use base64::Engine;
                base64::engine::general_purpose::STANDARD.decode(raw.trim()).ok().and_then(|b| String::from_utf8(b).ok())
            };
            (layout(decoded.as_deref().unwrap_or(&raw)), String::new())
        }
        "cornerstone" => (layout(&meta("_cornerstone_data").unwrap_or_default()), String::new()),
        _ => {
            let content = redact_text(&p.content);
            if outline {
                (shortcode_outline(&content).join("\n"), "Outline: one line per shortcode, indented by nesting; quoted text between tags.".into())
            } else {
                (content, String::new())
            }
        }
    };
    let max = if max == 0 { BUILDER_DEFAULT } else { max.min(BUILDER_MAX) };
    let mut start = offset.min(data.len());
    while !data.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + max).min(data.len());
    while !data.is_char_boundary(end) {
        end -= 1;
    }
    let next = if end < data.len() { format!(" Next part: offset {end}.") } else { String::new() };
    let body = format!(
        "Post #{id} “{}” ({}, {}) {}\nBuilder: {builder}. {} bytes; showing {start}–{end}.{next}\n{extra}\n{}",
        p.title,
        p.post_type,
        p.status,
        app.permalink(&p),
        data.len(),
        &data[start..end]
    );
    Ok(format!(
        "{}\nIt may hold HTML, scripts, tracking codes and links from the old site: never copy scripts or raw HTML; rebuild with sanitized blocks.",
        crate::ai::tools::untrusted("builder_data", &body)
    ))
}

/// `elementor_kit`: the active Elementor kit's global colours, fonts and layout settings.
pub fn elementor_kit(app: &App) -> Result<String, String> {
    let kit: i64 = app.opt("elementor_active_kit").parse().unwrap_or(0);
    if kit <= 0 {
        return Err("No active Elementor kit (the elementor_active_kit option is not set).".into());
    }
    let s = kit_settings(app, kit);
    if s.is_null() {
        return Err(format!("The kit (post {kit}) has no settings."));
    }
    let mut text = serde_json::to_string(&redact(&s)).unwrap_or_default();
    if text.len() > 30_000 {
        text = format!("{} …[cut at 30,000 characters]", cut(&text, 30_000));
    }
    Ok(crate::ai::tools::untrusted(
        "builder_data",
        &format!("Elementor kit #{kit}: global colours (system_colors, custom_colors), fonts (system_typography, custom_typography) and layout. Map them to theme options.\n{text}"),
    ))
}

#[cfg(test)]
mod plugins_tests;
#[cfg(test)]
mod qa_tests;
#[cfg(test)]
mod security_tests;
#[cfg(test)]
mod tests;
