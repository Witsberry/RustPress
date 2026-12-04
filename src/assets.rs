//! Scripts and styles from plugins: WordPress's enqueue model.
//!
//! * Declared (`"assets"` in describe; `rp.enqueueScript/enqueueStyle` in JS): added on every
//!   page of the places they name (front, admin, login, editor: the post editor only), within
//!   the plugin's scope.
//! * Enqueued while the page is built (PHP's `wp_enqueue_script` inside `wp_enqueue_scripts`,
//!   `admin_enqueue_scripts`, `login_enqueue_scripts` or `enqueue_block_editor_assets`): plugin
//!   replies carry `"assets"`.
//!
//! Every handle is printed once, after its dependencies; styles and head scripts go in the head,
//! the rest at the end of the body. `src` is a path inside the plugin (`assets/app.js`) or an
//! https address; `?ver=` is added. Inline code (`wp_add_inline_script`, `wp_localize_script`) is
//! printed with its script.

use crate::app::App;
use crate::util::esc_attr;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Asset {
    pub handle: String,
    #[serde(default)]
    pub src: String,
    /// "script" or "style".
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub deps: Vec<String>,
    #[serde(default)]
    pub version: String,
    /// Scripts: at the end of the body (default) or in the head.
    #[serde(default = "yes")]
    pub in_footer: bool,
    /// "defer", "async" or "".
    #[serde(default)]
    pub strategy: String,
    #[serde(default)]
    pub module: bool,
    /// Styles: media attribute.
    #[serde(default)]
    pub media: String,
    /// Declared assets: "front", "admin", "login", "editor" (default front).
    #[serde(default, rename = "where")]
    pub places: Vec<String>,
    #[serde(default)]
    pub inline_before: Vec<String>,
    #[serde(default)]
    pub inline_after: Vec<String>,
    /// A style handle registered only to carry inline CSS has no src.
    #[serde(default)]
    pub inline_only: bool,
    #[serde(skip_deserializing)]
    pub source: String,
}

fn yes() -> bool {
    true
}

thread_local! {
    static QUEUE: RefCell<Vec<Asset>> = const { RefCell::new(Vec::new()) };
    static PRINTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Where the page being built is (front, admin, login, editor).
    static PLACE: RefCell<&'static str> = const { RefCell::new("front") };
}

/// On admin, login and editor pages a plugin's scripts and styles run with the owner's session,
/// so they need the plugin's "admin" permission.
fn allowed_here(app: &App, source: &str) -> bool {
    let place = PLACE.with(|p| *p.borrow());
    place == "front" || crate::plugins::plugin_has(app, source, "admin")
}

/// A new page: nothing queued or printed yet.
pub fn reset() {
    QUEUE.with(|q| q.borrow_mut().clear());
    PRINTED.with(|p| p.borrow_mut().clear());
    PLACE.with(|p| *p.borrow_mut() = "front");
}

fn valid_handle(h: &str) -> bool {
    !h.is_empty() && h.len() <= 80 && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The address for a plugin's `src`: a path inside the plugin folder, or an http(s) address.
fn resolve(app: &App, slug: &str, src: &str) -> Option<String> {
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    if src.starts_with("https://") || src.starts_with("http://") || src.starts_with("//") {
        return Some(src.to_string());
    }
    if src.starts_with('/') {
        return (!src.contains("..")).then(|| src.to_string());
    }
    let rel = src.trim_start_matches("./");
    if rel.contains("..") || rel.contains('\0') {
        return None;
    }
    Some(app.content_url(&format!("plugins/{slug}/{rel}")))
}

/// Add assets a plugin sent (a reply's `assets`, or declared ones for this page).
pub fn queue(app: &App, slug: &str, list: &[Value]) {
    for v in list {
        let Ok(mut a) = serde_json::from_value::<Asset>(v.clone()) else { continue };
        if !valid_handle(&a.handle) {
            continue;
        }
        a.kind = if a.kind == "style" { "style".into() } else { "script".into() };
        a.source = slug.to_string();
        if a.version.is_empty() {
            a.version = app.plugins.find(app, slug).map(|p| p.manifest.version).unwrap_or_default();
        }
        QUEUE.with(|q| {
            let mut q = q.borrow_mut();
            match q.iter_mut().find(|x| x.handle == a.handle && x.kind == a.kind) {
                // Inline code added later to a queued handle (wp_add_inline_script after enqueue).
                Some(existing) => {
                    existing.inline_before.extend(a.inline_before);
                    existing.inline_after.extend(a.inline_after);
                    if existing.src.is_empty() && !a.src.is_empty() {
                        existing.src = a.src;
                    }
                }
                None => q.push(a),
            }
        });
    }
}

/// Declared assets of active plugins for this place, honouring each plugin's scope.
fn declared(app: &App, place: &str) {
    let list: Vec<Asset> = app.registry.read().assets.iter().filter(|a| a.places.iter().any(|p| p == place) || (a.places.is_empty() && place == "front")).cloned().collect();
    for a in list {
        if crate::plugins::scope::allows(app, &a.source) {
            let slug = a.source.clone();
            if let Ok(v) = serde_json::to_value(&a) {
                queue(app, &slug, &[v]);
            }
        }
    }
}

/// Fire the enqueue action for this place (front, admin, login) and collect what's queued.
pub fn collect(app: &App, place: &str, args: &[Value]) {
    PLACE.with(|p| {
        *p.borrow_mut() = match place {
            "admin" => "admin",
            "editor" => "editor",
            "login" => "login",
            _ => "front",
        }
    });
    declared(app, place);
    let action = match place {
        "admin" => "admin_enqueue_scripts",
        "editor" => "enqueue_block_editor_assets",
        "login" => "login_enqueue_scripts",
        _ => "wp_enqueue_scripts",
    };
    if app.hooks.has(action) {
        let _ = crate::hooks::do_action(app, action, args);
    }
}

/// Order with dependencies first; unknown dependencies are left out (with a log line once).
fn ordered() -> Vec<Asset> {
    let all = QUEUE.with(|q| q.borrow().clone());
    let mut out: Vec<Asset> = Vec::new();
    fn visit(a: &Asset, all: &[Asset], out: &mut Vec<Asset>, depth: usize) {
        if depth > 20 || out.iter().any(|x| x.handle == a.handle && x.kind == a.kind) {
            return;
        }
        for d in &a.deps {
            if let Some(dep) = all.iter().find(|x| &x.handle == d && x.kind == a.kind) {
                visit(dep, all, out, depth + 1);
            }
        }
        out.push(a.clone());
    }
    for a in &all {
        visit(a, &all, &mut out, 0);
    }
    out
}

fn script_tag(app: &App, a: &Asset) -> String {
    let mut s = String::new();
    for code in &a.inline_before {
        s.push_str(&format!("<script id=\"{}-js-before\">{}</script>\n", esc_attr(&a.handle), crate::util::script_safe(code)));
    }
    if let Some(url) = resolve(app, &a.source, &a.src) {
        let url = with_ver(&url, &a.version);
        let strategy = match a.strategy.as_str() {
            "defer" => " defer",
            "async" => " async",
            _ => "",
        };
        s.push_str(&format!("<script{} src=\"{}\" id=\"{}-js\"{strategy}></script>\n", if a.module { " type=\"module\"" } else { "" }, esc_attr(&url), esc_attr(&a.handle)));
    }
    for code in &a.inline_after {
        s.push_str(&format!("<script id=\"{}-js-after\">{}</script>\n", esc_attr(&a.handle), crate::util::script_safe(code)));
    }
    s
}

/// `?ver=1.2.0` (only letters, digits, dots, dashes and underscores).
fn with_ver(url: &str, ver: &str) -> String {
    let v: String = ver.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).take(40).collect();
    if v.is_empty() || url.contains("ver=") {
        return url.to_string();
    }
    format!("{url}{}ver={v}", if url.contains('?') { '&' } else { '?' })
}

fn style_tag(app: &App, a: &Asset) -> String {
    let mut s = String::new();
    if !a.inline_only {
        if let Some(url) = resolve(app, &a.source, &a.src) {
            let url = with_ver(&url, &a.version);
            s.push_str(&format!(
                "<link rel=\"stylesheet\" id=\"{}-css\" href=\"{}\" media=\"{}\">\n",
                esc_attr(&a.handle),
                esc_attr(&url),
                esc_attr(if a.media.is_empty() { "all" } else { &a.media })
            ));
        }
    }
    let inline: Vec<&String> = a.inline_before.iter().chain(a.inline_after.iter()).collect();
    if !inline.is_empty() {
        s.push_str(&format!("<style id=\"{}-inline-css\">{}</style>\n", esc_attr(&a.handle), inline.iter().map(|c| c.replace("</style", "<\\/style")).collect::<Vec<_>>().join("\n")));
    }
    s
}

/// Print what's queued and not printed yet: in the head every style and head script, at the end
/// of the body everything left.
pub fn print(app: &App, footer: bool) -> String {
    let mut out = String::new();
    for a in ordered() {
        let key = format!("{}:{}", a.kind, a.handle);
        if PRINTED.with(|p| p.borrow().contains(&key)) {
            continue;
        }
        let now = footer || a.kind == "style" || !a.in_footer;
        if !now {
            continue;
        }
        if !allowed_here(app, &a.source) {
            crate::logs::warning(&format!("plugin:{}", a.source), &format!("asset “{}” left out of the admin: the plugin needs the “admin” permission", a.handle));
            PRINTED.with(|p| p.borrow_mut().push(key));
            continue;
        }
        PRINTED.with(|p| p.borrow_mut().push(key));
        out.push_str(&if a.kind == "style" { style_tag(app, &a) } else { script_tag(app, &a) });
    }
    out
}

/// Check declared assets from a plugin.
pub fn check(slug: &str, list: Vec<Asset>) -> Vec<Asset> {
    list.into_iter()
        .filter_map(|mut a| {
            if !valid_handle(&a.handle) || (a.src.trim().is_empty() && a.inline_before.is_empty() && a.inline_after.is_empty()) {
                crate::logs::warning(&format!("plugin:{slug}"), &format!("asset “{}” needs a handle (letters, digits, - _ .) and a src; ignored", a.handle));
                return None;
            }
            a.kind = if a.kind == "style" { "style".into() } else { "script".into() };
            a.places.retain(|p| ["front", "admin", "login", "editor"].contains(&p.as_str()));
            a.source = slug.to_string();
            Some(a)
        })
        .collect()
}
