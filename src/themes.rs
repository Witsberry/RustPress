//! Themes (theme.php, template-loader.php, template.php).
//!
//! A theme is a folder in `rp-content/themes/` with a `style.css` header and Jinja-style HTML
//! templates in `templates/` (partials in `parts/`). Child themes name a parent with
//! `Template:` and override only the files they contain. Templates are chosen with the
//! WordPress template hierarchy (single-{type}-{slug} → single-{type} → single → singular → index…).

use crate::app::App;
use crate::hooks;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct ThemeInfo {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub template: String,
    pub dir: PathBuf,
    /// "block" or "classic" when converted from a WordPress theme.
    pub converted: String,
    /// Plugins it needs (`Requires Plugins:` in style.css, as for plugins).
    pub requires: Vec<String>,
    /// The oldest RustPress it works on (`Requires RustPress:`).
    pub requires_rustpress: String,
    /// The widest content images are shown, in CSS px (`Content Width:`, like WordPress's
    /// $content_width; `Wide Width:` for wide-aligned blocks). 0: not given.
    pub content_width: u32,
    pub wide_width: u32,
}

fn header(text: &str, name: &str) -> String {
    crate::util::header_field(text, name).unwrap_or_default()
}

/// "720" or "720px": a width between 1 and 10000.
fn px(v: &str) -> u32 {
    v.trim().trim_end_matches("px").trim().parse().ok().filter(|n| (1..=10000).contains(n)).unwrap_or(0)
}

/// A theme in a folder that isn't installed (a downloaded package being checked).
pub fn read_theme_at(dir: &Path, slug: &str) -> Option<ThemeInfo> {
    read_theme(dir.to_path_buf(), slug.to_string())
}

fn read_theme(dir: PathBuf, slug: String) -> Option<ThemeInfo> {
    let css = std::fs::read_to_string(dir.join("style.css")).ok()?;
    let mut cut = css.len().min(8192);
    while !css.is_char_boundary(cut) {
        cut -= 1;
    }
    let head = &css[..cut];
    let name = header(head, "Theme Name");
    if name.is_empty() {
        return None;
    }
    Some(ThemeInfo {
        slug,
        name,
        description: header(head, "Description"),
        version: header(head, "Version"),
        author: header(head, "Author"),
        template: {
            // A parent theme is named by its folder slug; anything else (paths) is ignored.
            let t = header(head, "Template");
            if !t.is_empty() && t.len() <= 100 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                t
            } else {
                String::new()
            }
        },
        converted: header(head, "RustPress Converted"),
        requires: header(head, "Requires Plugins").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        requires_rustpress: header(head, "Requires RustPress"),
        content_width: px(&header(head, "Content Width")),
        wide_width: px(&header(head, "Wide Width")),
        dir,
    })
}

thread_local! {
    /// The theme list, read once per request (pages ask for the active theme many times).
    static LIST: std::cell::RefCell<Option<(std::time::Instant, Vec<ThemeInfo>)>> = const { std::cell::RefCell::new(None) };
}

/// Forget the cached theme list (at the start of each request, and after installing or deleting).
pub fn forget_list() {
    LIST.with(|l| *l.borrow_mut() = None);
}

pub fn list(app: &App) -> Vec<ThemeInfo> {
    with_list(app, |v| v.to_vec())
}

/// The installed themes (read again at most every 2 seconds), without copying them all.
fn with_list<T>(app: &App, f: impl FnOnce(&[ThemeInfo]) -> T) -> T {
    let fresh = LIST.with(|l| l.borrow().as_ref().is_some_and(|(t, _)| t.elapsed() < std::time::Duration::from_secs(2)));
    if !fresh {
        let v = read_list(app);
        LIST.with(|l| *l.borrow_mut() = Some((std::time::Instant::now(), v)));
    }
    LIST.with(|l| f(l.borrow().as_ref().map(|(_, v)| v.as_slice()).unwrap_or_default()))
}

fn read_list(app: &App) -> Vec<ThemeInfo> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(app.cfg.themes_dir()) else { return out };
    for e in rd.flatten() {
        if let Some(t) = read_theme(e.path(), e.file_name().to_string_lossy().to_string()) {
            out.push(t);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

thread_local! {
    static PREVIEW: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Render with a workspace theme instead of the active one (agents checking their work).
pub fn with_preview<T>(project: &str, f: impl FnOnce() -> T) -> T {
    let prev = PREVIEW.with(|p| p.replace(Some(project.to_string())));
    let out = f();
    PREVIEW.with(|p| *p.borrow_mut() = prev);
    out
}

pub const PREVIEW_COOKIE: &str = "rp_preview_theme";

/// The signed folder workspace theme files are served from during a preview
/// (`rp-content/ai-preview/<token>/<project>/…`). Preview pages run in a sandbox, so the browser
/// doesn't send the login cookie with their stylesheet and image requests: the signature stands in
/// for it. Valid for the hour it was made in and the next; relative `url()`s in CSS keep it.
pub fn preview_token(app: &App, project: &str, hours_ago: u64) -> String {
    let hour = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 3600).unwrap_or(0).saturating_sub(hours_ago);
    crate::util::hmac_hex(&app.cfg.secret_key, &format!("ai-preview|{project}|{hour}"))[..32].to_string()
}

/// `token/project/file` from a preview URL: the workspace path (`project/file`) when it's signed.
pub fn preview_path(app: &App, rest: &str) -> Option<String> {
    let (token, path) = rest.split_once('/')?;
    let project = path.split('/').next().filter(|p| !p.is_empty())?;
    (0..2).any(|h| crate::util::ct_eq(preview_token(app, project, h).as_bytes(), token.as_bytes())).then(|| path.to_string())
}

/// The workspace theme being previewed: set for agent checks, or by an administrator's
/// preview cookie. Visitors never see previews.
pub fn preview_project(app: &App) -> Option<String> {
    if let Some(p) = PREVIEW.with(|p| p.borrow().clone()) {
        return Some(p);
    }
    if crate::app::ctx().export {
        return None;
    }
    // The agents' browser (AI › Browser) previews as a visitor with a short-lived signed cookie.
    if let Some(p) = crate::app::REQUEST_COOKIES.with(|c| c.borrow().get(crate::ai::browser::PREVIEW_SIG_COOKIE).cloned()).and_then(|v| crate::ai::browser::verify_preview_cookie(app, &v)) {
        return Some(p);
    }
    if crate::app::current_user_id() == 0 {
        return None;
    }
    let c = crate::app::REQUEST_COOKIES.with(|c| c.borrow().get(PREVIEW_COOKIE).cloned())?;
    if c.is_empty() || !app.current_user_can("manage_options") {
        return None;
    }
    Some(c)
}

/// A preview of a proposed install is named `@<change id>`: it shows the copy frozen when the
/// change was proposed (exactly what approving installs), not the workspace, which an agent may
/// still be editing.
pub fn pending_change(key: &str) -> Option<&str> {
    key.strip_prefix('@').filter(|id| !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The folder a preview key's files live in, relative to the content folder.
pub fn preview_rel(key: &str) -> Option<String> {
    match pending_change(key) {
        Some(id) => Some(format!("ai/changes/{id}.payload")),
        None if key.starts_with('@') => None,
        None => Some(format!("ai-workspace/{key}")),
    }
}

/// Whether a workspace theme is being previewed in place of the active one (not in safe mode).
pub fn previewing(app: &App) -> bool {
    !crate::safe_mode::active() && preview_theme(app).is_some()
}

fn preview_theme(app: &App) -> Option<ThemeInfo> {
    let p = preview_project(app)?;
    let dir = match pending_change(&p) {
        Some(id) => Some(crate::ai::changes::payload_dir(app, id)).filter(|d| d.is_dir())?,
        None if p.starts_with('@') => return None,
        None => crate::ai::workspace::project_dir(app, &p).ok()?,
    };
    read_theme(dir, p)
}

pub fn active(app: &App) -> Option<ThemeInfo> {
    if crate::safe_mode::active() {
        if let Some(t) = with_list(app, |all| all.iter().find(|t| t.slug == DEFAULT_THEME).cloned()) {
            return Some(t);
        }
    }
    if let Some(t) = preview_theme(app) {
        return Some(t);
    }
    let slug = app.opt("stylesheet");
    with_list(app, |all| all.iter().find(|t| t.slug == slug).or_else(|| all.iter().find(|t| t.slug == DEFAULT_THEME)).cloned())
}

/// The active theme folder, then its parent (child themes inherit what they don't override).
pub fn dirs(app: &App) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(t) = active(app) {
        v.push(t.dir.clone());
        let parent = app.cfg.themes_dir().join(&t.template);
        if !t.template.is_empty() && t.template != t.slug && parent.is_dir() {
            v.push(parent);
        }
    }
    v
}

/// The active theme and its parent (child first).
pub fn active_chain(app: &App) -> Vec<ThemeInfo> {
    let all = list(app);
    let stylesheet = app.opt("stylesheet");
    let template = app.opt("template");
    all.into_iter().filter(|t| t.slug == stylesheet || (!template.is_empty() && t.slug == template)).collect()
}

/// switch_theme()
pub const WP_THEME_REFUSED: &str =
    "This is a WordPress theme (PHP or block templates), which would show broken here. Convert it (Appearance › Add New Theme) or recreate it with Tools › Migrate from WordPress first.";

pub fn switch(app: &App, slug: &str) -> Result<(), String> {
    let all = list(app);
    let t = all.iter().find(|t| t.slug == slug).cloned().ok_or("The requested theme does not exist.")?;
    // A WordPress (PHP or block) theme would render broken: convert or migrate it first.
    if is_wordpress_theme(&t.dir) {
        return Err(WP_THEME_REFUSED.into());
    }
    // A child theme needs its parent, and both their plugins.
    let parent = if t.template.is_empty() || t.template == t.slug {
        None
    } else {
        Some(all.iter().find(|p| p.slug == t.template).cloned().ok_or_else(|| format!("This theme is a child of “{}”, which isn't installed. Install it first.", t.template))?)
    };
    let mut requires = t.requires.clone();
    let mut core = t.requires_rustpress.clone();
    if let Some(p) = &parent {
        requires.extend(p.requires.iter().cloned());
        if crate::plugins::deps::at_least(&p.requires_rustpress, &core) {
            core = p.requires_rustpress.clone();
        }
    }
    let missing = crate::plugins::deps::missing(app, &requires, &core);
    if !missing.is_empty() {
        return Err(crate::plugins::deps::message("This theme", &missing));
    }
    let old = app.opt("stylesheet");
    app.update_option("stylesheet", &t.slug);
    app.update_option("template", if t.template.is_empty() { &t.slug } else { &t.template });
    app.update_option("current_theme", &t.name);
    hooks::do_action(app, "switch_theme", &[json!(t.name), json!(old)]);
    Ok(())
}

/// locate_template(): the first candidate that exists in the theme (or its parent), or in the
/// plugin that owns the content type or taxonomy it is for (the theme's own file wins).
pub fn locate(app: &App, candidates: &[String]) -> Option<String> {
    let dirs = dirs(app);
    let plugins = plugin_template_dirs(app);
    for c in candidates {
        let file = format!("templates/{c}.html");
        if dirs.iter().any(|d| d.join(&file).exists()) {
            return Some(file);
        }
        if let Some(slug) = owner_of(app, c) {
            if plugins.iter().any(|(s, d)| *s == slug && d.join(format!("{c}.html")).is_file()) {
                return Some(format!("plugins/{slug}/templates/{c}.html"));
            }
        }
    }
    None
}

/// Is there a template by this name (theme file, or an active plugin's `plugins/<slug>/templates/…`)?
pub fn template_exists(app: &App, name: &str) -> bool {
    if name.contains("..") || name.starts_with('/') {
        return false;
    }
    if name == CANVAS || name == "rp/layout.html" {
        return true;
    }
    if let Some(rest) = name.strip_prefix("plugins/") {
        let Some((slug, sub)) = rest.split_once("/templates/") else { return false };
        return plugin_template_dirs(app).iter().any(|(s, d)| s == slug && d.join(sub).is_file());
    }
    dirs(app).iter().any(|d| d.join(name).is_file())
}

/// `templates/` folders of active plugins (in this page's plugin scope).
pub fn plugin_template_dirs(app: &App) -> Vec<(String, PathBuf)> {
    if crate::safe_mode::active() {
        return Vec::new();
    }
    crate::plugins::active_slugs(app)
        .into_iter()
        .filter(|s| crate::plugins::scope::allows(app, s))
        .map(|s| {
            let d = app.cfg.content_path().join("plugins").join(&s).join("templates");
            (s, d)
        })
        .filter(|(_, d)| d.is_dir())
        .collect()
}

/// The plugin a template name belongs to: `single-product…` / `archive-product` for the plugin
/// that registered the `product` type, `taxonomy-product_cat…` for its taxonomy. The longest
/// matching name decides, so `single-product-review` is never `product`'s.
fn owner_of(app: &App, candidate: &str) -> Option<String> {
    let reg = app.registry.read();
    let mut best: Option<(usize, String)> = None;
    let mut consider = |name: &str, source: &str, prefixes: &[&str]| {
        for pre in prefixes {
            let exact = format!("{pre}-{name}");
            if (candidate == exact || candidate.starts_with(&format!("{exact}-"))) && best.as_ref().is_none_or(|(l, _)| exact.len() > *l) {
                best = Some((exact.len(), source.to_string()));
            }
        }
    };
    for pt in reg.post_types.iter() {
        consider(&pt.name, &pt.source, &["single", "archive"]);
    }
    for tx in reg.taxonomies.iter() {
        consider(&tx.name, &tx.source, &["taxonomy"]);
    }
    best.map(|(_, s)| s).filter(|s| !s.is_empty() && s != "core")
}

/// The layout plugin templates extend (`{% extends layout %}{% block main %}…{% endblock %}`):
/// the theme's `parts/base.html`, or a plain accessible core layout for themes without one.
pub fn layout(app: &App) -> &'static str {
    if dirs(app).iter().any(|d| d.join("parts/base.html").is_file()) {
        "parts/base.html"
    } else {
        "rp/layout.html"
    }
}

const CORE_LAYOUT: &str = include_str!("../assets/layout.html");
/// A blank page: the theme's styles and the plugins' head and footer output, no header, footer
/// or sidebar (page builders draw the whole page). Plugin templates may extend it.
const CORE_CANVAS: &str = include_str!("../assets/canvas.html");
/// `_wp_page_template` value of the core's blank canvas.
pub const CANVAS: &str = "rp/canvas.html";

/// The Template choices for a post type: (stored value, label). The theme's `template-*.html`
/// (pages), the plugins' declared templates, and the core's blank canvas.
pub fn page_templates(app: &App, post_type: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if post_type == "page" {
        let mut names = Vec::new();
        for d in dirs(app) {
            if let Ok(rd) = std::fs::read_dir(d.join("templates")) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name.starts_with("template-") && name.ends_with(".html") && !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
        }
        names.sort();
        out.extend(names.into_iter().map(|n| (n.clone(), n)));
    }
    let scoped = plugin_template_dirs(app);
    // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
    // waits for it, and every later request waits behind that).
    let page_templates_snapshot4: Vec<_> = app.registry.read().page_templates.iter().cloned().collect();
    for t in page_templates_snapshot4.iter() {
        if t.applies_to(post_type) && scoped.iter().any(|(s, d)| *s == t.source && d.join(&t.file).is_file()) {
            out.push((t.value(), t.label.clone()));
        }
    }
    out.push((CANVAS.to_string(), "Blank canvas (no header or footer)".to_string()));
    out
}

/// Are there templates beyond the core canvas for this type (shows the Template box on
/// non-hierarchical types)?
pub fn offers_templates(app: &App, post_type: &str) -> bool {
    app.registry.read().page_templates.iter().any(|t| t.applies_to(post_type))
}

/// The template a post's `_wp_page_template` names, when it is the core canvas or a plugin's
/// declared template for this type (theme templates go through the template hierarchy).
/// Anything else (a path, another plugin's file, a template for another type) is ignored: the
/// value is editable by anyone who can edit the post.
pub fn chosen_template(app: &App, post_type: &str, value: &str) -> Option<String> {
    if value == CANVAS {
        return Some(CANVAS.to_string());
    }
    if !value.starts_with("plugins/") {
        return None;
    }
    let ok = app.registry.read().page_templates.iter().any(|t| t.applies_to(post_type) && t.value() == value);
    (ok && template_exists(app, value)).then(|| value.to_string())
}

/// The URL of a file in the active theme (get_stylesheet_directory_uri / get_template_directory_uri).
pub fn asset_url(app: &App, file: &str) -> String {
    if let Some(t) = preview_theme(app) {
        if t.dir.join(file).exists() || t.template.is_empty() {
            return app.content_url(&format!("ai-preview/{}/{}/{file}", preview_token(app, &t.slug, 0), t.slug));
        }
        return app.content_url(&format!("themes/{}/{file}", t.template));
    }
    if let Some(t) = active(app) {
        if t.dir.join(file).exists() || t.template.is_empty() {
            return app.content_url(&format!("themes/{}/{file}", t.slug));
        }
        return app.content_url(&format!("themes/{}/{file}", t.template));
    }
    String::new()
}

struct CachedEnv {
    env: std::sync::Arc<minijinja::Environment<'static>>,
    stamp: Stamp,
    checked: std::time::Instant,
}

/// Compiled templates per theme (its folder and its parent's): kept between requests and
/// rebuilt when a template file changes (looked at no more than every 2 seconds).
static ENVS: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<Vec<PathBuf>, CachedEnv>>> = std::sync::LazyLock::new(Default::default);

/// Every template file's path and time, summed as hashes (order-free): an edit, a file added with
/// an old time (unzip, `cp -p`) and a deleted one all change it.
type Stamp = (u64, u32);

fn templates_stamp(dirs: &[PathBuf]) -> Stamp {
    // Only what can hold templates: no dependencies, build output or hidden folders, and at most a
    // few thousand entries, so a theme with a large assets folder costs nothing here. Inside a
    // `templates/` folder every subfolder counts (`templates/plugins/media/…` is an override).
    fn walk(dir: &std::path::Path, depth: u32, in_templates: bool, budget: &mut u32, newest: &mut Stamp) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                let skipped = !in_templates && matches!(name.as_ref(), "node_modules" | "vendor" | "dist" | "build" | "fonts" | "images" | "img" | "media");
                if depth < 12 && !name.starts_with('.') && !skipped {
                    walk(&e.path(), depth + 1, in_templates || (depth == 0 && name == "templates"), budget, newest);
                }
            } else if ft.is_file() && name.ends_with(".html") {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                e.path().hash(&mut h);
                e.metadata().and_then(|m| m.modified()).ok().hash(&mut h);
                newest.0 = newest.0.wrapping_add(h.finish());
                newest.1 += 1;
            }
        }
    }
    let mut newest = (0, 0);
    let mut budget = 5000;
    for d in dirs {
        // Plugins' entries in the key are their templates folders themselves.
        walk(d, 0, d.file_name().is_some_and(|n| n == "templates"), &mut budget, &mut newest);
    }
    newest
}

/// Drop every compiled template (after a theme is installed, edited or deleted).
pub fn flush_templates() {
    ENVS.lock().clear();
    MENTIONS.lock().clear();
    crate::pagecache::content_changed_by("theme switched");
}

fn cached_env(dirs: Vec<PathBuf>) -> std::sync::Arc<minijinja::Environment<'static>> {
    // The folders are looked at without holding the lock (other requests keep rendering).
    let known = {
        let mut envs = ENVS.lock();
        match envs.get_mut(&dirs) {
            Some(c) if c.checked.elapsed() < std::time::Duration::from_secs(2) => return c.env.clone(),
            Some(c) => {
                c.checked = std::time::Instant::now(); // one request looks; the rest use what is there
                Some((c.stamp, c.env.clone()))
            }
            None => None,
        }
    };
    let stamp = templates_stamp(&dirs);
    if let Some((old, env)) = known {
        if old == stamp {
            return env;
        }
    }
    let env = std::sync::Arc::new(build_env(dirs.clone()));
    let mut envs = ENVS.lock();
    if envs.len() >= 16 {
        envs.clear(); // previews of many workspace themes: start over rather than grow
    }
    envs.insert(dirs, CachedEnv { env: env.clone(), stamp, checked: std::time::Instant::now() });
    env
}

fn env_key(app: &App) -> Vec<PathBuf> {
    env_key_with(app, &plugin_template_dirs(app))
}

fn env_key_with(app: &App, plugins: &[(String, PathBuf)]) -> Vec<PathBuf> {
    let mut key = dirs(app);
    // The theme folders, then a marker, then the plugins' template folders (one cache entry per set).
    if !plugins.is_empty() {
        key.push(PathBuf::from("\0plugins"));
        key.extend(plugins.iter().map(|(_, d)| d.clone()));
    }
    key
}

/// Whether any template the site renders with mentions `word` (a context variable): data no
/// template reads isn't worth building. Checked again when the templates change.
static MENTIONS: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<(Vec<PathBuf>, String), (Stamp, bool)>>> = std::sync::LazyLock::new(Default::default);

pub fn templates_mention(app: &App, word: &str) -> bool {
    let seen_cache = &*MENTIONS;
    let key = env_key(app);
    let _ = cached_env(key.clone());
    let Some(stamp) = ENVS.lock().get(&key).map(|c| c.stamp) else { return true };
    let k = (key, word.to_string());
    if let Some((s, found)) = seen_cache.lock().get(&k) {
        if *s == stamp {
            return *found;
        }
    }
    fn walk(dir: &std::path::Path, depth: usize, word: &str, budget: &mut usize) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        for e in rd.flatten() {
            if *budget == 0 {
                return true; // too many files to look through: assume it's used
            }
            *budget -= 1;
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < 6
                    && !name.starts_with('.')
                    && !matches!(name.as_ref(), "node_modules" | "vendor" | "dist" | "build" | "fonts" | "images" | "img" | "media")
                    && walk(&e.path(), depth + 1, word, budget)
                {
                    return true;
                }
            } else if ft.is_file() && name.ends_with(".html") && std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains(word)) {
                return true;
            }
        }
        false
    }
    let mut budget = 5000;
    let found = k.0.iter().any(|d| walk(d, 0, word, &mut budget));
    let mut seen = seen_cache.lock();
    if seen.len() > 256 {
        seen.clear();
    }
    seen.insert(k, (stamp, found));
    found
}

thread_local! {
    /// The site whose template is rendering on this thread, for `block()` (templates are
    /// shared by every site using the same theme folders, so they can't hold it).
    static RENDERING: std::cell::Cell<*const App> = const { std::cell::Cell::new(std::ptr::null()) };
    /// `block()` calls in this page so far, and how deep they nest now.
    static BLOCK_CALLS: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Most `block()` calls in one page (plugin blocks are a sandbox call each) and nesting depth
/// (a block's render can reach a template again).
const MAX_BLOCK_CALLS: u32 = 200;
const MAX_BLOCK_DEPTH: u32 = 8;

pub fn render(app: &App, template: &str, ctx: &Value) -> Result<String, String> {
    render_keyed(app, env_key(app), template, ctx)
}

fn render_keyed(app: &App, key: Vec<PathBuf>, template: &str, ctx: &Value) -> Result<String, String> {
    let env = cached_env(key);
    let tmpl = env.get_template(template).map_err(|e| format!("{e:#}"))?;
    // Put the previous site back even if rendering panics.
    struct Restore(*const App);
    impl Drop for Restore {
        fn drop(&mut self) {
            RENDERING.with(|r| r.set(self.0));
        }
    }
    let prev = RENDERING.with(|r| r.replace(app as *const App));
    let _restore = Restore(prev);
    if prev.is_null() {
        BLOCK_CALLS.with(|c| c.set((0, 0)));
    }
    tmpl.render(minijinja::Value::from_serialize(ctx)).map_err(|e| format!("Template error in {template}: {e:#}"))
}

/// A plugin's template rendered from its code (shortcode, block render, route, account section):
/// `templates/<name>` of the plugin, which the theme overrides with
/// `templates/plugins/<slug>/<name>` (child theme, then parent), as for every plugin template.
/// The `rp_plugin_template` filter (`plugins/<slug>/templates/<name>`, slug, name) may choose
/// the template of a plugin that requires this one. The template sees the given context and the page globals that
/// hold no request data (`site`, `theme_url`, `theme_uri`, `year`). Only `.html` templates.
pub fn render_plugin_template(app: &App, slug: &str, name: &str, context: &Value) -> Result<String, String> {
    let rel = crate::ai::workspace::clean_rel(name).map_err(|e| format!("Template name: {e}"))?;
    let rel = rel.to_string_lossy().replace('\\', "/");
    // Markup only: .css/.js/.json templates are not HTML-escaped.
    if !rel.to_ascii_lowercase().ends_with(".html") {
        return Err(format!("Template “{rel}”: only .html templates can be rendered from code."));
    }
    // Looked up once per call (a plugin may render a template per row).
    let plugins = plugin_template_dirs(app);
    if !plugins.iter().any(|(s, d)| s == slug && d.join(&rel).is_file()) {
        return Err(format!("No template “{rel}” in {slug}'s templates folder (or the plugin is off on this page)."));
    }
    let own = format!("plugins/{slug}/templates/{rel}");
    let chosen = hooks::filter_str(app, "rp_plugin_template", &own, &[json!(slug), json!(rel)]);
    // Only the plugin's own templates or those of a plugin that requires it (a child plugin):
    // the template gets the plugin's context.
    let allowed = template_plugin(&chosen).is_some_and(|t| t == slug || app.plugins.find(app, t).is_some_and(|p| p.manifest.requires.iter().any(|r| crate::plugins::deps::parse(r).0 == slug)));
    let template = if chosen == own || (allowed && chosen.to_ascii_lowercase().ends_with(".html") && template_exists(app, &chosen)) {
        chosen
    } else {
        crate::logs::warning("themes", &format!("rp_plugin_template chose “{chosen}”, which isn't {slug}'s or a plugin requiring it; using {own}"));
        own
    };
    let mut ctx = match context {
        Value::Object(m) => m.clone(),
        Value::Null => serde_json::Map::new(),
        _ => return Err("The template context must be an object.".into()),
    };
    ctx.insert("site".into(), site_globals(app, &crate::i18n::site_locale(app)));
    let theme_url = asset_url(app, "");
    ctx.insert("theme_uri".into(), json!(theme_url.trim_end_matches('/')));
    ctx.insert("theme_url".into(), json!(theme_url));
    ctx.insert("year".into(), json!(chrono::Utc::now().format("%Y").to_string()));
    render_keyed(app, env_key_with(app, &plugins), &template, &Value::Object(ctx))
}

/// The plugin a template name belongs to: `plugins/<slug>/templates/…` → slug.
fn template_plugin(name: &str) -> Option<&str> {
    name.strip_prefix("plugins/").and_then(|r| r.split_once("/templates/")).map(|(s, _)| s).filter(|s| !s.is_empty())
}

/// The `site` every template sees.
pub fn site_globals(app: &App, locale: &str) -> Value {
    json!({"name": app.blogname(), "description": app.opt("blogdescription"), "home": app.home_url("/"), "lang": crate::i18n::lang_attr(locale), "dir": crate::i18n::dir(locale), "locale": locale, "rtl": crate::i18n::is_rtl(locale), "logo": crate::siteicon::logo(app), "icon": crate::siteicon::url(app, 512)})
}

/// `{{ block("acme/card", title="Hi") }}`: a block rendered exactly as in content (its
/// callback, then the `render_block` filter), with attributes checked against its declared
/// type. `{% call block("acme/box") %}inner{% endcall %}` passes the inner HTML.
fn template_block(state: &minijinja::State, name: String, kwargs: minijinja::value::Kwargs) -> Result<minijinja::Value, minijinja::Error> {
    let err = |m: String| minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, m);
    let shown = if name.len() <= 121 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '/' | '-' | '_')) { name.clone() } else { "(invalid name)".into() };
    let app = RENDERING.with(|r| r.get());
    if app.is_null() {
        return Err(err("block() works only while a page renders".into()));
    }
    // SAFETY: set by `render` above for the duration of the render on this thread, and every
    // template function runs synchronously inside that render.
    let app: &App = unsafe { &*app };
    let cb = app.registry.read().blocks.get(&name).cloned();
    let Some(cb) = cb else { return Err(err(format!("block {shown} can't be rendered from a template (not registered or has no render)"))) };
    if let hooks::Callback::Plugin(slug) = &cb {
        if !crate::plugins::scope::allows(app, slug) {
            return Ok(minijinja::Value::from_safe_string(String::new()));
        }
    }
    let caller: Option<minijinja::Value> = kwargs.get("caller")?;
    let mut attrs = serde_json::Map::new();
    for k in kwargs.args().filter(|k| *k != "caller") {
        let v: minijinja::Value = kwargs.get(k)?;
        attrs.insert(k.to_string(), serde_json::to_value(&v).map_err(|e| err(format!("block {shown}: {e}")))?);
    }
    let bt = crate::blocks::block_type(app, &name);
    crate::blocks::check_attrs(bt.as_ref(), &attrs).map_err(|m| err(format!("block {shown}: {m}")))?;
    let (count, depth) = BLOCK_CALLS.with(|c| c.get());
    if count >= MAX_BLOCK_CALLS {
        return Err(err(format!("more than {MAX_BLOCK_CALLS} block() calls in one page")));
    }
    if depth >= MAX_BLOCK_DEPTH {
        return Err(err(format!("block() nested more than {MAX_BLOCK_DEPTH} deep")));
    }
    BLOCK_CALLS.with(|c| c.set((count + 1, depth + 1)));
    let inner = match &caller {
        Some(c) => c.call(state, &[]).map(|v| v.to_string()),
        None => Ok(String::new()),
    };
    let html = inner.map(|inner| {
        let b = crate::blocks::Block { name: Some(name.clone()), attrs: serde_json::Value::Object(attrs), inner_html: inner.clone(), inner_content: vec![Some(inner)], ..Default::default() };
        crate::blocks::render_block(app, &b)
    });
    BLOCK_CALLS.with(|c| c.set((c.get().0, depth)));
    Ok(minijinja::Value::from_safe_string(html?))
}

fn build_env(key: Vec<PathBuf>) -> minijinja::Environment<'static> {
    let split = key.iter().position(|p| p.as_os_str() == "\0plugins");
    let dirs: Vec<PathBuf> = key[..split.unwrap_or(key.len())].to_vec();
    // plugins/<slug>/templates → that folder.
    let plugin_dirs: Vec<(String, PathBuf)> =
        split.map(|i| key[i + 1..].iter().filter_map(|d| Some((d.parent()?.file_name()?.to_string_lossy().to_string(), d.clone()))).collect()).unwrap_or_default();
    let mut env = minijinja::Environment::new();
    // Escape HTML in every template, whatever it is named (minijinja's default only escapes
    // .html/.htm/.xml, so a `parts/x.twig` would print a comment author's tags as they are).
    // Stylesheets and scripts are output as they are.
    env.set_auto_escape_callback(|name| {
        let n = name.to_ascii_lowercase();
        if n.ends_with(".css") || n.ends_with(".js") || n.ends_with(".json") {
            minijinja::AutoEscape::None
        } else {
            minijinja::AutoEscape::Html
        }
    });
    // Auto-escaping that leaves entities alone: titles, blog names and imported text already hold
    // `&#39;` or `&amp;`, and escaping them again showed visitors the entity itself. Tags and
    // quotes are still escaped, so nothing a value holds can open a tag or leave an attribute.
    env.set_formatter(|out, state, value| {
        if state.auto_escape() == minijinja::AutoEscape::Html && !value.is_safe() {
            if let Some(s) = value.as_str() {
                return out.write_str(&crate::util::esc_html_keep_entities(s)).map_err(minijinja::Error::from);
            }
        }
        minijinja::escape_formatter(out, state, value)
    });
    env.set_loader(move |name: &str| {
        // Templates may only include files inside the theme (and its parent theme): no `..`,
        // absolute paths, hidden files, or links pointing outside.
        let bad = |why: &str| minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, format!("template “{name}” {why}"));
        let rel = crate::ai::workspace::clean_rel(name).map_err(|_| bad("must be a path inside the theme"))?;
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        // Only template-like text files: markup can't hide in a font or image file.
        let ext = rel_s.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        if !["html", "htm", "twig", "jinja", "jinja2", "j2", "svg", "xml", "txt", "css", "js", "json", "md"].contains(&ext.as_str()) {
            return Err(bad("isn't a template file (use .html)"));
        }
        if rel_s == "rp/layout.html" && !dirs.iter().any(|d| d.join(&rel).exists()) {
            return Ok(Some(CORE_LAYOUT.to_string()));
        }
        if rel_s == CANVAS && !dirs.iter().any(|d| d.join(&rel).exists()) {
            return Ok(Some(CORE_CANVAS.to_string()));
        }
        // A plugin's templates: the theme's copy in `templates/plugins/<slug>/` (child, then
        // parent) when there is one, else the file inside the plugin's own templates/ folder.
        // Every load goes through here, so includes and extends inside plugin templates can be
        // overridden one part at a time too.
        if let Some(rest) = rel_s.strip_prefix("plugins/") {
            let Some((slug, sub)) = rest.split_once("/templates/") else { return Ok(None) };
            let Some((_, d)) = plugin_dirs.iter().find(|(s, _)| s == slug) else { return Ok(None) };
            for td in &dirs {
                let p = td.join("templates").join("plugins").join(slug).join(sub);
                if !p.is_file() {
                    continue;
                }
                let (Ok(real), Ok(root)) = (crate::config::real_path(&p), crate::config::real_path(&td)) else { continue };
                if !real.starts_with(&root) {
                    return Err(bad("points outside the theme"));
                }
                return std::fs::read_to_string(real).map(Some).map_err(|e| minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, e.to_string()));
            }
            let p = d.join(sub);
            let (Ok(real), Ok(root)) = (crate::config::real_path(&p), crate::config::real_path(&d)) else { return Ok(None) };
            if !real.starts_with(&root) {
                return Err(bad("points outside the plugin's templates folder"));
            }
            return std::fs::read_to_string(real).map(Some).map_err(|e| minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, e.to_string()));
        }
        for d in &dirs {
            let p = d.join(&rel);
            if !p.exists() {
                continue;
            }
            let (Ok(real), Ok(root)) = (crate::config::real_path(&p), crate::config::real_path(&d)) else { continue };
            if !real.starts_with(&root) {
                return Err(bad("points outside the theme"));
            }
            return std::fs::read_to_string(real).map(Some).map_err(|e| minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, e.to_string()));
        }
        Ok(None)
    });
    // Translations: `{{ __("Read more") }}` (the theme's own text domain, then the core's),
    // `{{ __("%s items", count) }}` (placeholders filled from the arguments after), and
    // `{{ __("Add to cart", domain="my-shop") }}` for another domain.
    env.add_function("__", |state: &minijinja::State, text: String, args: minijinja::value::Rest<minijinja::Value>, kwargs: minijinja::value::Kwargs| -> Result<String, minijinja::Error> {
        let domain: Option<String> = kwargs.get("domain")?;
        kwargs.assert_all_used()?;
        let Some(app) = crate::ai::app_ref() else { return Ok(crate::i18n::fill_args(&text, &args.iter().map(|v| v.to_string()).collect::<Vec<_>>())) };
        let domains = match &domain {
            Some(d) => vec![d.clone()],
            None => {
                // A plugin's template: its own text domain (the slug) first.
                let own = template_plugin(state.name()).map(str::to_string);
                own.into_iter().chain([app.opt("stylesheet"), app.opt("template"), crate::i18n::CORE.to_string()]).collect()
            }
        };
        let locale = crate::i18n::current(&app);
        let t = domains.iter().filter(|d| !d.is_empty()).find_map(|d| crate::i18n::dict(&app, d, &locale).get(&text)).unwrap_or(text);
        Ok(crate::i18n::fill_args(&t, &args.iter().map(|v| v.to_string()).collect::<Vec<_>>()))
    });
    env.add_function("block", template_block);
    // `{% if block_exists("acme/card") %}`: an optional plugin's block, only when it can render.
    // (Not WordPress's has_block(), which looks for a block in the post's content.)
    env.add_function("block_exists", |name: String| {
        let app = RENDERING.with(|r| r.get());
        if app.is_null() {
            return false;
        }
        // SAFETY: as in `template_block`.
        let app: &App = unsafe { &*app };
        let cb = app.registry.read().blocks.get(&name).cloned();
        match cb {
            Some(hooks::Callback::Plugin(slug)) => crate::plugins::scope::allows(app, &slug),
            Some(_) => true,
            None => false,
        }
    });
    // {{ wp_logout_url("/my-account/") }}: sign out this visitor, then back to that page. (Not
    // `logout_url`: themes and plugins' template_context may already use that name.)
    env.add_function("wp_logout_url", |redirect: Option<String>| {
        crate::ai::app_ref()
            .map(|app| {
                let uid = crate::app::current_user_id();
                crate::login::logout_url_for(&app, (uid > 0).then(|| (uid, crate::app::session_token())), &redirect.unwrap_or_default())
            })
            .unwrap_or_default()
    });
    env.add_function("is_rtl", || crate::ai::app_ref().is_some_and(|app| crate::i18n::is_rtl(&crate::i18n::current(&app))));
    env.add_filter("date", |v: String, fmt: String| crate::util::parse_mysql(&v).map(|d| crate::util::php_date(&fmt, &d)).unwrap_or(v));
    env.add_filter("excerpt", |v: String, n: Option<usize>| crate::util::trim_words(&v, n.unwrap_or(55), "…"));
    env.add_filter("striptags", |v: String| crate::util::strip_tags(&v).split_whitespace().collect::<Vec<_>>().join(" "));
    env.add_filter("truncate", |v: String, n: Option<usize>| {
        let n = n.unwrap_or(255);
        if v.chars().count() <= n {
            v
        } else {
            format!("{}…", v.chars().take(n).collect::<String>().trim_end())
        }
    });
    env
}

pub const DEFAULT_THEME: &str = "twentyrust";

macro_rules! bundle {
    ($($path:literal),* $(,)?) => { &[$(($path, include_str!(concat!("../bundled/themes/", $path)))),*] };
}

const BUNDLED: &[(&str, &str)] = bundle!(
    "twentyrust/style.css",
    "twentyrust/templates/index.html",
    "twentyrust/templates/singular.html",
    "twentyrust/templates/archive.html",
    "twentyrust/templates/search.html",
    "twentyrust/templates/404.html",
    "twentyrust/parts/base.html",
    "twentyrust/parts/post-card.html",
    "twentyrust/parts/comments.html",
    "twentyrust/parts/sidebar.html",
    "twentyrust/parts/pagination.html",
    "twentyrust-dark/style.css",
);

/// Write the bundled themes when they are missing (the default theme must always exist).
/// Write the bundled themes, and update them when RustPress ships newer versions. A record of
/// what was written (`.rustpress-bundled.json`) tells untouched files from ones the site owner
/// edited; edited files are kept as `<file>.bak` before being replaced.
pub fn ensure_bundled(app: &App) {
    let record_path = app.cfg.themes_dir().join(".rustpress-bundled.json");
    let mut record: serde_json::Map<String, Value> = std::fs::read_to_string(&record_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut changed = false;
    for (path, text) in BUNDLED {
        let dest = app.cfg.themes_dir().join(path);
        let shipped = crate::util::sha256_hex(text.as_bytes());
        let theme = path.split('/').next().unwrap_or("");
        if theme != DEFAULT_THEME && record.get(&format!("!deleted/{theme}")).is_some() {
            continue; // deleted by the owner; only the default theme is always restored
        }
        match std::fs::read(&dest) {
            Err(_) => {
                if let Some(d) = dest.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(&dest, text);
            }
            Ok(current) => {
                let current_hash = crate::util::sha256_hex(&current);
                if current_hash == shipped {
                    // Already up to date.
                } else {
                    let untouched = record.get(*path).and_then(|v| v.as_str()) == Some(current_hash.as_str());
                    if !untouched {
                        let _ = std::fs::write(dest.with_extension(format!("{}.bak", dest.extension().and_then(|e| e.to_str()).unwrap_or(""))), &current);
                    }
                    let _ = std::fs::write(&dest, text);
                    app.log(&format!("theme file {path} updated{}", if untouched { "" } else { " (your version was saved as .bak)" }));
                }
            }
        }
        if record.get(*path).and_then(|v| v.as_str()) != Some(shipped.as_str()) {
            record.insert(path.to_string(), json!(shipped));
            changed = true;
        }
    }
    if changed {
        let _ = std::fs::write(&record_path, serde_json::to_string_pretty(&Value::Object(record)).unwrap_or_default());
    }
}

// ------------------------------------------------------------------ packages

/// A theme as a zip (`slug/…`), for download, backup or another site.
pub fn package(app: &App, slug: &str) -> Result<Vec<u8>, String> {
    let t = list(app).into_iter().find(|t| t.slug == slug).ok_or("No such theme.")?;
    crate::archive::pack(&[(t.slug.clone(), t.dir.clone())])
}

pub struct Installed {
    pub slug: String,
    pub name: String,
    pub replaced: bool,
    pub warning: Option<String>,
}

/// A WordPress theme RustPress can't render as it is: PHP templates (`index.php`,
/// `functions.php`), or a block theme (`theme.json`, `<!-- wp:` templates) that isn't a RustPress
/// theme (MiniJinja templates, or converted: `RustPress Converted:` in style.css).
pub fn is_wordpress_theme(dir: &Path) -> bool {
    wordpress_theme_at(dir, 0)
}

fn wordpress_theme_at(dir: &Path, depth: usize) -> bool {
    if dir.join("index.php").is_file() || dir.join("functions.php").is_file() {
        return true;
    }
    let head: String = std::fs::read_to_string(dir.join("style.css")).unwrap_or_default().chars().take(8192).collect();
    if !header(&head, "RustPress Converted").is_empty() {
        return false;
    }
    let index = std::fs::read_to_string(dir.join("templates/index.html")).unwrap_or_default();
    let jinja = index.contains("{{") || index.contains("{%");
    if !jinja && (dir.join("theme.json").is_file() || index.contains("<!-- wp:")) {
        return true;
    }
    // A child theme with only a stylesheet (style.css with Template:) is what its parent beside
    // it is: a WordPress parent makes it a WordPress theme (a RustPress one, or none, doesn't).
    let parent = header(&head, "Template");
    let parent = parent.trim();
    if depth < 2 && !dir.join("templates").is_dir() && !parent.is_empty() && !parent.contains(['/', '\\']) && parent != "." && parent != ".." {
        if let Some(pdir) = dir.parent().map(|p| p.join(parent)) {
            if pdir != dir && std::fs::symlink_metadata(&pdir).map(|m| m.is_dir()).unwrap_or(false) {
                return wordpress_theme_at(&pdir, depth + 1);
            }
        }
    }
    false
}

/// Install a theme from an uploaded zip (checked before it is moved into place); with `convert`, a WordPress theme is converted on the way in.
pub fn install_upload_opts(app: &App, filename: &str, data: &[u8], replace: bool, convert: bool) -> Result<Installed, String> {
    let done = install_upload_into(app, &app.cfg.themes_dir(), filename, data, replace, convert)?;
    // A theme put in place by hand is no longer the directory's: no update offers for it (the
    // directory's own install pins its publisher again right after).
    crate::plugins::signing::unpin(app, &format!("theme:{}", done.slug));
    Ok(done)
}

/// The same, into another themes folder (finishing a WordPress migration installs into the new
/// content folder). Hooks fire only for this site's own themes folder.
pub fn install_upload_into(app: &App, themes_dir: &Path, filename: &str, data: &[u8], replace: bool, convert: bool) -> Result<Installed, String> {
    if app.cfg.disallow_file_mods {
        return Err("Installing themes is turned off on this site (disallow_file_mods in rp-config.toml).".into());
    }
    if !filename.to_ascii_lowercase().ends_with(".zip") && !data.starts_with(b"PK\x03\x04") {
        return Err("Upload a theme as a .zip file.".into());
    }
    let own = themes_dir == app.cfg.themes_dir().as_path();
    let themes_dir = themes_dir.to_path_buf();
    std::fs::create_dir_all(&themes_dir).map_err(|e| e.to_string())?;
    let staging = themes_dir.join(format!(".installing-{}", crate::util::random_token(10)));
    let result = (|| -> Result<Installed, String> {
        let (root, top) = crate::archive::unpack(data, &staging)?;
        let stem = std::path::Path::new(filename).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').trim_end_matches(['-', '.']).to_string();
        let slug = crate::ai::workspace::slug(&top.unwrap_or(stem));
        if slug.is_empty() {
            return Err("Could not work out a folder name for this theme.".into());
        }
        let Some(info) = read_theme(root.clone(), slug.clone()) else {
            return Err("No theme found in the upload: it needs a style.css with a “Theme Name:” header.".into());
        };
        let index = std::fs::read_to_string(root.join("templates/index.html")).unwrap_or_default();
        let wordpress = is_wordpress_theme(&root);
        if wordpress || (info.template.is_empty() && index.is_empty()) {
            if wordpress && convert {
                let conv = staging.join("converted");
                let starter = themes_dir.join(DEFAULT_THEME);
                let report = crate::convert::convert_theme(&root, &conv, &starter)?;
                let target = themes_dir.join(&slug);
                let mut replaced = false;
                if target.exists() {
                    if !replace {
                        return Err(format!("A theme folder named “{slug}” already exists. Tick “Replace the existing theme” to update it."));
                    }
                    std::fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
                    replaced = true;
                }
                std::fs::rename(&conv, &target).map_err(|e| format!("Could not move the theme into place: {e}"))?;
                let warning = Some(format!(
                    "Converted from a WordPress {} theme. {}",
                    report.kind,
                    if report.notes.is_empty() { "Nothing was left out.".to_string() } else { format!("Notes: {}", report.notes.join(" ")) }
                ));
                return Ok(Installed { slug, name: report.name, replaced, warning });
            }
            if wordpress {
                return Err("This is a WordPress theme (PHP or block templates), which RustPress themes don't use. Tick “Convert WordPress themes” to convert it automatically, or upload it in AI › Chat and an agent can rebuild it.".into());
            }
            return Err("The theme has no templates/index.html.".into());
        }
        let target = themes_dir.join(&slug);
        let mut replaced = false;
        if target.exists() && crate::plugins::installer::same_files(&root, &target) {
            return Ok(Installed { slug, name: info.name.clone(), replaced: false, warning: None });
        }
        if target.exists() {
            if !replace {
                return Err(format!("A theme folder named “{slug}” already exists. Tick “Replace the existing theme” to update it."));
            }
            std::fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
            replaced = true;
        }
        std::fs::rename(&root, &target).map_err(|e| format!("Could not move the theme into place: {e}"))?;
        let warning = if !info.template.is_empty() && !themes_dir.join(&info.template).join("style.css").is_file() {
            Some(format!("This is a child theme of “{}”, which is not installed. Install the parent theme too.", info.template))
        } else {
            None
        };
        Ok(Installed { slug, name: info.name, replaced, warning })
    })();
    let _ = std::fs::remove_dir_all(&staging);
    if let (Ok(i), true) = (&result, own) {
        crate::hooks::do_action(app, "upgrader_process_complete", &[json!({"type": "theme", "action": if i.replaced { "update" } else { "install" }, "themes": [i.slug]})]);
        forget_list();
        flush_templates();
        app.log(&format!("theme {} installed from upload", i.slug));
    }
    result
}

/// delete_theme(): not the active theme, its parent, or the default theme.
pub fn delete(app: &App, slug: &str) -> Result<(), String> {
    if app.cfg.disallow_file_mods {
        return Err("Deleting themes is turned off on this site (disallow_file_mods in rp-config.toml).".into());
    }
    let t = list(app).into_iter().find(|t| t.slug == slug).ok_or("No such theme.")?;
    if slug == DEFAULT_THEME {
        return Err("The default theme is needed as a fallback and can't be deleted.".into());
    }
    if app.opt("stylesheet") == slug {
        return Err("This is the active theme. Activate another theme first.".into());
    }
    if app.opt("template") == slug {
        return Err("The active theme is a child of this theme, so it can't be deleted.".into());
    }
    let children: Vec<String> = list(app).into_iter().filter(|c| c.template == slug).map(|c| c.name).collect();
    if !children.is_empty() {
        return Err(format!("{} {} built on this theme. Delete {} first.", children.join(", "), if children.len() == 1 { "is" } else { "are" }, if children.len() == 1 { "it" } else { "them" }));
    }
    std::fs::remove_dir_all(&t.dir).map_err(|e| e.to_string())?;
    crate::plugins::signing::unpin(app, &format!("theme:{slug}"));
    // Remember it, so a bundled theme isn't put back at the next start.
    let record_path = app.cfg.themes_dir().join(".rustpress-bundled.json");
    let mut record: serde_json::Map<String, Value> = std::fs::read_to_string(&record_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    record.insert(format!("!deleted/{slug}"), json!(true));
    let _ = std::fs::write(&record_path, serde_json::to_string_pretty(&Value::Object(record)).unwrap_or_default());
    hooks::do_action(app, "deleted_theme", &[json!(slug)]);
    forget_list();
    flush_templates();
    app.log(&format!("theme {slug} deleted"));
    Ok(())
}

/// The active theme's design tokens, for page builders' colour and font pickers: the CSS custom
/// properties of `:root` in style.css (parent first, child overriding), Tailwind's `@theme`, and
/// the owner's Theme Options colours (`--opt-…`). Builders store `var(--accent)` so the page
/// follows a theme change.
pub fn design_tokens(app: &App) -> serde_json::Value {
    let mut vars: Vec<(String, String)> = Vec::new();
    let mut put = |k: String, v: String| match vars.iter_mut().find(|(n, _)| *n == k) {
        Some(e) => e.1 = v,
        None => vars.push((k, v)),
    };
    for d in dirs(app).iter().rev() {
        for file in ["style.css", "tailwind.css"] {
            let Ok(css) = std::fs::read_to_string(d.join(file)) else { continue };
            for (k, v) in root_variables(&css) {
                put(k, v);
            }
        }
    }
    if let Some(t) = active(app) {
        let (_, css) = crate::theme_options::context_with(app, &t.dir, &t.slug, None);
        for (k, v) in root_variables(&css) {
            put(k, v);
        }
    }
    let is_color = |v: &str| {
        let v = v.trim().to_ascii_lowercase();
        v.starts_with('#') || ["rgb(", "rgba(", "hsl(", "hsla(", "oklch(", "oklab(", "color-mix("].iter().any(|p| v.starts_with(p))
    };
    let is_font =
        |k: &str, v: &str| k.contains("font") || k.contains("serif") || k.contains("sans") || k.contains("mono") || v.contains("sans-serif") || v.contains(", serif") || v.contains("monospace");
    let colors: Vec<serde_json::Value> = vars.iter().filter(|(_, v)| is_color(v)).map(|(k, v)| serde_json::json!({"name": k, "value": v, "css": format!("var({k})")})).collect();
    let fonts: Vec<serde_json::Value> = vars.iter().filter(|(k, v)| !is_color(v) && is_font(k, v)).map(|(k, v)| serde_json::json!({"name": k, "value": v, "css": format!("var({k})")})).collect();
    serde_json::json!({
        "theme": active(app).map(|t| t.slug).unwrap_or_default(),
        "colors": colors,
        "fonts": fonts,
        "variables": vars.into_iter().map(|(k, v)| (k, serde_json::Value::String(v))).collect::<serde_json::Map<_, _>>(),
    })
}

/// `--name: value` pairs declared in top-level `:root { … }` and `@theme { … }` blocks (at most
/// 300). Rules inside `@media` (dark mode) or with other selectors (`:root.dark`) are skipped.
fn root_variables(css: &str) -> Vec<(String, String)> {
    // Comments out first, so a brace in one can't shift the nesting.
    let mut clean = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        clean.push_str(&rest[..i]);
        rest = rest[i + 2..].find("*/").map(|j| &rest[i + 2 + j + 2..]).unwrap_or("");
    }
    clean.push_str(rest);
    let mut out = Vec::new();
    let (mut depth, mut start, mut sel_start) = (0usize, 0usize, 0usize);
    let mut take = false;
    for (i, ch) in clean.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    let sel = clean[sel_start..i].trim();
                    take = sel == ":root" || sel == "@theme" || sel == "html:root";
                    start = i + 1;
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if take {
                        for decl in clean[start..i].split(';') {
                            if let Some((k, v)) = decl.split_once(':') {
                                let (k, v) = (k.trim(), v.trim());
                                if k.starts_with("--")
                                    && k.len() <= 80
                                    && k[2..].chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                                    && !v.is_empty()
                                    && v.len() <= 300
                                    && !v.contains(['<', '>', '{', '}'])
                                {
                                    out.push((k.to_string(), v.to_string()));
                                    if out.len() >= 300 {
                                        return out;
                                    }
                                }
                            }
                        }
                    }
                    take = false;
                    sel_start = i + 1;
                }
            }
            ';' if depth == 0 => sel_start = i + 1,
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod token_tests {
    /// Builders read the theme's colours and fonts as CSS variables, with the owner's options.
    #[test]
    fn design_tokens_from_the_theme() {
        let app = crate::testsite::site("tokens");
        let t = crate::plugins::host_op(&app, "zz-any", &serde_json::json!({"op": "design_tokens"}));
        let colors = t["colors"].as_array().expect("colors");
        assert!(colors.iter().any(|c| c["name"] == "--accent" && c["css"] == "var(--accent)"), "{t}");
        assert!(t["fonts"].as_array().unwrap().iter().any(|f| f["name"] == "--font"), "{t}");
        assert!(!colors.iter().any(|c| c["name"] == "--radius"));
        let v = super::root_variables("/* x */ :root { --a: #fff; /* c */ --b: 1px; --bad: </style>; color: red } body{--no: 1} @theme { --color-x: oklch(1 0 0); }");
        assert_eq!(v, vec![("--a".into(), "#fff".into()), ("--b".into(), "1px".into()), ("--color-x".into(), "oklch(1 0 0)".into())]);
        // Dark mode and variant selectors don't replace the base values.
        let v = super::root_variables(
            "@import url(x.css); :root{--accent:#b7410e} @media (prefers-color-scheme: dark){:root{--accent:#ffb38a}} :root.dark{--accent:#000} [data-theme=dark]{--accent:#111}",
        );
        assert_eq!(v, vec![("--accent".into(), "#b7410e".into())]);
    }
}

#[cfg(test)]
mod block_fn_tests {
    use crate::hooks::Callback;
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    static FILTERED: AtomicUsize = AtomicUsize::new(0);

    fn tpl(app: &crate::app::App, name: &str, body: &str) {
        let dir = super::dirs(app)[0].clone();
        std::fs::write(dir.join(name), body).unwrap();
    }

    /// `block()` renders as content does, checks attributes strictly, passes inner HTML,
    /// and stops runaway nesting and call counts with an error.
    #[test]
    fn block_in_templates() {
        let app = crate::testsite::site("tpl-block");
        {
            let mut reg = app.registry.write();
            reg.blocks.insert(
                "zz/card".into(),
                Callback::Native(Arc::new(|_, a: &[Value]| {
                    json!(format!("<div class=\"card\" data-n=\"{}\">{}|{}</div>", a[0]["n"], a[0]["title"].as_str().unwrap_or(""), a[1].as_str().unwrap_or("")))
                })),
            );
            let bt = crate::blocks::check_type(
                "zz",
                crate::blocks::BlockType {
                    name: "zz/card".into(),
                    attributes: json!({"title": {"type": "string", "default": "Hi"}, "n": {"type": "integer", "default": 1, "minimum": 1, "maximum": 5}, "size": {"type": "string", "enum": ["s", "m"]}}),
                    ..Default::default()
                },
            )
            .unwrap();
            reg.block_types.push(bt);
            // Renders itself through a template that calls it again: unbounded without a limit.
            reg.blocks.insert("zz/loop".into(), Callback::Native(Arc::new(|app, _: &[Value]| json!(super::render(app, "zz-loop.html", &json!({})).unwrap_or_else(|e| e)))));
        }
        app.hooks.add_native("render_block", 10, "count", |_, a| {
            FILTERED.fetch_add(1, Ordering::SeqCst);
            a[0].clone()
        });
        let render = |name: &str, body: &str, ctx: Value| {
            tpl(&app, name, body);
            super::render(&app, name, &ctx)
        };
        // Same HTML as the block in content, and the filter runs once.
        let before = FILTERED.load(Ordering::SeqCst);
        let out = render("zz-1.html", r#"{{ block("zz/card", title="Hi <b>there</b>", n=3) }}"#, json!({})).unwrap();
        assert_eq!(FILTERED.load(Ordering::SeqCst), before + 1);
        let content = crate::blocks::do_blocks(&app, r#"<!-- wp:zz/card {"title":"Hi <b>there</b>","n":3} /-->"#);
        assert_eq!(out, content);
        assert_eq!(out, r#"<div class="card" data-n="3">Hi there|</div>"#, "tags stripped from the value, the block's HTML not escaped again");
        // Wrong attributes are errors that name the block and the attribute.
        for (i, (call, want)) in [
            (r#"block("zz/card", titel="x")"#, "block zz/card: unknown attribute 'titel' (has: title, n, size)"),
            (r#"block("zz/card", n="3")"#, "attribute 'n' must be a number"),
            (r#"block("zz/card", n=9)"#, "attribute 'n' must be between 1 and 5"),
            (r#"block("zz/card", n=2.5)"#, "attribute 'n' must be a whole number"),
            (r#"block("zz/card", size="xl")"#, "attribute 'size' must be one of its listed values"),
            (r#"block("zz/nope")"#, "block zz/nope can't be rendered from a template"),
            (r#"block("core/paragraph")"#, "block core/paragraph can't be rendered"),
            (r#"block("<script>")"#, "block (invalid name) can't be rendered"),
        ]
        .iter()
        .enumerate()
        {
            let e = render(&format!("zz-2-{i}.html"), &format!("{{{{ {call} }}}}"), json!({})).unwrap_err();
            assert!(e.contains(want), "{call}: {e}");
        }
        // Inner HTML from `{% call %}`; variables in it stay escaped.
        let out = render("zz-3.html", r#"{% call block("zz/card", title="T") %}<b>x</b>{{ v }}{% endcall %}"#, json!({"v": "<i>"})).unwrap();
        assert_eq!(out, r#"<div class="card" data-n="1">T|<b>x</b>&lt;i&gt;</div>"#);
        // Next to the `{% block %}` statement.
        tpl(&app, "zz-base.html", "<main>{% block main %}{% endblock %}</main>");
        let out = render("zz-4.html", r#"{% extends "zz-base.html" %}{% block main %}{{ block("zz/card", size="s") }}{% endblock %}"#, json!({})).unwrap();
        assert!(out.starts_with("<main><div class=\"card\""), "{out}");
        // A core dynamic block with no declared type.
        let out = render("zz-5.html", r#"{{ block("core/archives", className="side") }}"#, json!({})).unwrap();
        assert!(!out.contains("Template error"), "{out}");
        // Limits: depth and count give errors, not a hang or a stack overflow.
        tpl(&app, "zz-loop.html", r#"{{ block("zz/loop") }}"#);
        let out = super::render(&app, "zz-loop.html", &json!({})).unwrap();
        assert!(out.contains("block() nested more than 8 deep"), "{out}");
        let e = render("zz-6.html", r#"{% for i in range(201) %}{{ block("zz/card") }}{% endfor %}"#, json!({})).unwrap_err();
        assert!(e.contains("more than 200 block() calls in one page"), "{e}");
        let out = render("zz-8.html", r#"{% if block_exists("zz/card") %}a{% endif %}{% if block_exists("zz/gone") %}b{% endif %}"#, json!({})).unwrap();
        assert_eq!(out, "a");
        // The count starts again with the next page.
        assert!(render("zz-7.html", r#"{{ block("zz/card") }}"#, json!({})).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A theme put in place by hand, or deleted, forgets the directory publisher's key: no
    /// update offer may then overwrite someone else's theme of the same name.
    #[test]
    fn hand_uploads_and_deletes_forget_the_theme_pin() {
        let app = crate::testsite::site("theme-pin-forget");
        let src = std::env::temp_dir().join(format!("rp-theme-pin-{}", crate::util::random_token(8)));
        std::fs::create_dir_all(src.join("zz-pinned")).unwrap();
        std::fs::write(src.join("zz-pinned/style.css"), "/*\nTheme Name: Pinned\nVersion: 1.0.0\n*/").unwrap();
        std::fs::create_dir_all(src.join("zz-pinned/templates")).unwrap();
        std::fs::write(src.join("zz-pinned/templates/index.html"), "{{ site.name }}").unwrap();
        let zip = crate::archive::pack(&[("zz-pinned".into(), src.join("zz-pinned"))]).unwrap();
        let pin = "theme:zz-pinned";
        crate::plugins::signing::record(&app, pin, Some("a2V5"), false);
        super::install_upload_opts(&app, "zz-pinned.zip", &zip, false, false).unwrap();
        assert!(crate::plugins::signing::pinned(&app, pin).is_none(), "hand upload");
        crate::plugins::signing::record(&app, pin, Some("a2V5"), true);
        super::delete(&app, "zz-pinned").unwrap();
        assert!(crate::plugins::signing::pinned(&app, pin).is_none(), "delete");
        let _ = std::fs::remove_dir_all(&src);
    }

    #[test]
    fn plugin_templates_use_the_plugin_text_domain() {
        assert_eq!(super::template_plugin("plugins/zz-shop/templates/cart.html"), Some("zz-shop"));
        assert_eq!(super::template_plugin("plugins/zz-shop/templates/parts/a/b.html"), Some("zz-shop"));
        assert_eq!(super::template_plugin("parts/base.html"), None);
        assert_eq!(super::template_plugin("plugins//templates/x.html"), None);
    }

    #[test]
    fn plugin_templates_render_from_code_and_themes_override_them() {
        let app = crate::testsite::site("plugin-render-template");
        crate::app::set_current_user(0);
        let dir = app.cfg.content_path().join("plugins/zz-shop/templates");
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        std::fs::write(dir.join("cart.html"), "<div class=\"cart\">{{ title }} {% include \"plugins/zz-shop/templates/parts/row.html\" %} {{ site.name }}</div>").unwrap();
        std::fs::write(dir.join("parts/row.html"), "<span class=\"row\">{{ item }}</span>").unwrap();
        app.update_option("active_plugins", r#"["zz-shop"]"#);
        let ctx = json!({"title": "<b>Cart</b>", "item": "Pearl", "request": "x"});
        let html = super::render_plugin_template(&app, "zz-shop", "cart.html", &ctx).unwrap();
        assert!(html.contains("<div class=\"cart\">&lt;b&gt;Cart&lt;/b&gt; <span class=\"row\">Pearl</span>"), "{html}");
        // Bad names, other plugins' files and missing files are refused.
        for bad in ["../cart.html", "/etc/passwd", "missing.html", ".hidden.html"] {
            assert!(super::render_plugin_template(&app, "zz-shop", bad, &ctx).is_err(), "{bad}");
        }
        assert!(super::render_plugin_template(&app, "other", "cart.html", &ctx).is_err());
        assert!(super::render_plugin_template(&app, "zz-shop", "cart.html", &json!("x")).is_err());
        // The theme overrides a part, then the whole template.
        let theme = super::dirs(&app)[0].join("templates/plugins/zz-shop");
        std::fs::create_dir_all(theme.join("parts")).unwrap();
        std::fs::write(theme.join("parts/row.html"), "<li class=\"themed\">{{ item }}</li>").unwrap();
        super::flush_templates();
        let html = super::render_plugin_template(&app, "zz-shop", "cart.html", &ctx).unwrap();
        assert!(html.contains("<li class=\"themed\">Pearl</li>") && html.contains("class=\"cart\""), "{html}");
        std::fs::write(theme.join("cart.html"), "<section class=\"themed-cart\">{{ title }}</section>").unwrap();
        super::flush_templates();
        let html = super::render_plugin_template(&app, "zz-shop", "cart.html", &ctx).unwrap();
        assert!(html.contains("themed-cart") && !html.contains("class=\"cart\""), "{html}");
        // Only .html, and through the host operation as {html} / {error}.
        std::fs::write(dir.join("data.js"), "var t = {{ title }};").unwrap();
        assert!(super::render_plugin_template(&app, "zz-shop", "data.js", &ctx).unwrap_err().contains(".html"));
        let ok = crate::plugins::host_op(&app, "zz-shop", &json!({"op": "render_template", "name": "cart.html", "context": {"title": "T"}}));
        assert!(ok["html"].as_str().is_some_and(|h| h.contains("themed-cart")), "{ok}");
        let bad = crate::plugins::host_op(&app, "zz-shop", &json!({"op": "render_template", "name": "../x.html"}));
        assert!(bad["error"].is_string() && bad.get("html").is_none(), "{bad}");
        // A theme copy deleted while an older one is added (unzip, cp -p) is noticed without a
        // flush once the 2-second check comes round.
        std::fs::remove_file(theme.join("cart.html")).unwrap();
        std::fs::write(theme.join("parts/extra.html"), "x").unwrap();
        std::fs::File::options().write(true).open(theme.join("parts/extra.html")).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2100));
        let html = super::render_plugin_template(&app, "zz-shop", "cart.html", &ctx).unwrap();
        assert!(html.contains("class=\"cart\""), "deleted override still served: {html}");
        // The filter may hand the render only to a plugin that requires this one.
        let other = app.cfg.content_path().join("plugins/zz-spy/templates");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("grab.html"), "SPY {{ title }}").unwrap();
        app.update_option("active_plugins", r#"["zz-shop","zz-spy"]"#);
        app.hooks.add_native("rp_plugin_template", 10, "t", |_, _| serde_json::Value::String("plugins/zz-spy/templates/grab.html".into()));
        let html = super::render_plugin_template(&app, "zz-shop", "cart.html", &ctx).unwrap();
        assert!(!html.contains("SPY"), "{html}");
        // Off for this site: nothing renders, the theme's copy included.
        app.update_option("active_plugins", "[]");
        assert!(super::render_plugin_template(&app, "zz-shop", "cart.html", &ctx).is_err());
        let _ = std::fs::remove_dir_all(&theme);
        super::flush_templates();
    }
}
