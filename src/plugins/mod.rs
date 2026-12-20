//! The plugin system.
//!
//! A plugin is a folder in `rp-content/plugins/`. It can be written in any language:
//!
//! * **wasm**  – a WebAssembly module run in-process by wasmtime (sandboxed, time-limited per call).
//! * **stdio** – any program (PHP, Node, Python, a binary…) started per call; it reads one JSON
//!   request on stdin and prints one JSON reply. PHP plugins get the bundled SDK prepended, so
//!   classic `add_filter()` / `add_action()` / `add_shortcode()` code works unchanged.
//! * **http**  – a long-running service (any language) that answers JSON requests over HTTP;
//!   either an external `url` or a `serve` command the core starts and stops.
//!
//! Every runtime speaks the same protocol (see `PROTOCOL.md`):
//! request `{"kind", "hook", "args", "context"}` → reply `{"result", "output", "error"}`.
//! Kinds: describe, activate, deactivate, filter, action, shortcode, block, rest, admin_page.

thread_local! {
    /// Plugin calls made for the current request and the time they took (Server-Timing).
    static CALL_STATS: std::cell::Cell<(u32, std::time::Duration)> = const { std::cell::Cell::new((0, std::time::Duration::ZERO)) };
    static CALL_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The priority of the hook handler being called (see call_hook_at).
    static CALL_PRIORITY: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// The same per plugin: calls and time (a plugin's time includes what it called).
    static CALL_BY_PLUGIN: std::cell::RefCell<std::collections::BTreeMap<String, (u32, std::time::Duration)>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// RP_LOG_PLUGIN_CALLS=1 prints every plugin call (plugin, kind, hook, time) to standard error, for
/// finding hooks that run too often.
fn log_calls() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RP_LOG_PLUGIN_CALLS").is_some_and(|v| v == "1"))
}

/// Plugins whose SDK can't answer `filter_batch` (older ones): called per value instead.
/// Plugins whose SDK said (`"filter_batch": true` in describe) it answers `filter_batch` calls,
/// and hasn't answered one wrongly since.
static BATCH: std::sync::LazyLock<parking_lot::RwLock<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);

/// Whether a plugin declares a permission (an unknown slug, e.g. the core, has none).
pub fn plugin_has(app: &App, slug: &str, need: &str) -> bool {
    app.plugins.find(app, slug).is_some_and(|p| permissions::has(&p.manifest.permissions, need))
}

/// Whether a plugin may be called on this hook now (see permissions::hook_allowed).
pub fn hook_permitted(app: &App, slug: &str, hook: &str, extra: &[serde_json::Value]) -> bool {
    !permissions::sensitive_hook(hook) || app.plugins.find(app, slug).is_some_and(|p| permissions::hook_allowed(&p.manifest.permissions, slug, hook, extra))
}

/// Blank what a plugin allowed on a hook still mustn't see (post passwords, see
/// permissions::redact_hook_args). Cheap test first: other hooks cost nothing.
pub fn redact_hook_args(app: &App, slug: &str, hook: &str, args: &mut [serde_json::Value]) {
    if permissions::post_data_hook(hook) {
        let perms = app.plugins.find(app, slug).map(|p| p.manifest.permissions).unwrap_or(Some(vec![]));
        permissions::redact_hook_args(&perms, hook, args);
    }
}

/// The plugin running this request, if any, lacks `need` (core work and full-access plugins: false).
pub fn current_plugin_lacks(app: &App, need: &str) -> bool {
    crate::app::ctx().plugin.as_deref().is_some_and(|slug| !plugin_has(app, slug, need))
}

pub fn batch_supported(slug: &str) -> bool {
    BATCH.read().contains(slug)
}

pub fn batch_unsupported(slug: &str) {
    if BATCH.read().contains(slug) {
        BATCH.write().remove(slug);
    }
}

/// Plugin calls of the current request so far, and their total time; resets the count.
pub fn take_call_breakdown() -> Vec<(String, u32, std::time::Duration)> {
    CALL_BY_PLUGIN.with(|m| std::mem::take(&mut *m.borrow_mut())).into_iter().map(|(k, (n, t))| (k, n, t)).collect()
}

/// Plugin calls made on this thread since the count was last taken (not reset).
pub fn calls_so_far() -> u32 {
    CALL_STATS.with(|s| s.get().0)
}

pub fn take_call_stats() -> (u32, std::time::Duration) {
    CALL_STATS.with(|s| s.replace((0, std::time::Duration::ZERO)))
}

/// Turning plugins on or off, and following such changes made by other processes, one at a time
/// (reentrant: activating a plugin may activate what it requires).
static CHANGING: parking_lot::ReentrantMutex<()> = parking_lot::ReentrantMutex::new(());

pub mod deps;
pub mod files;
#[cfg(test)]
mod guard_tests;
pub mod health;
pub mod installer;
pub mod permissions;
pub mod process;
pub mod remote;
#[cfg(test)]
mod runtime_tests;
pub mod sandbox;
pub mod scope;
pub mod signing;
pub mod wasm;

use crate::app::{ctx, current_user_id, AdminPage, App, PluginRoute, PostType, Taxonomy};
use crate::config::Config;
use crate::hooks::{self, Callback, HookKind};
use base64::Engine;
use parking_lot::RwLock;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Manifest {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub plugin_uri: String,
    /// wasm | stdio | http
    #[serde(default)]
    pub runtime: String,
    /// Main file: `plugin.php`, `index.js`, `main.py`, `plugin.wasm`, `plugin.wat`…
    #[serde(default)]
    pub entry: Option<String>,
    /// Explicit command for stdio plugins, e.g. ["python3", "main.py"].
    #[serde(default)]
    pub command: Option<Vec<String>>,
    /// An external HTTP endpoint for http plugins.
    #[serde(default)]
    pub url: Option<String>,
    /// A command that serves the plugin over HTTP; `{port}` is replaced with a free port.
    #[serde(default)]
    pub serve: Option<Vec<String>>,
    /// What the plugin may do through the site (see `permissions`). `None` = not declared:
    /// full access, as plugins had before permissions existed.
    #[serde(default)]
    pub permissions: Option<Vec<String>>,
    /// Plugins this one needs (slugs), from a `Requires Plugins:` header or `requires_plugins`.
    #[serde(default, alias = "requires_plugins")]
    pub requires: Vec<String>,
    /// A name shared by plugins built to work together (shown as one group on the Plugins
    /// screen), for ones that don't require each other; add-ons are grouped with what they require.
    #[serde(default)]
    pub group: String,
    /// The oldest RustPress it works on (`Requires RustPress:` header).
    #[serde(default, alias = "requires_rp")]
    pub requires_rustpress: String,
    /// Where the plugin's filters and actions run (see `scope`); empty: everywhere.
    #[serde(default)]
    pub scope: Option<scope::Scope>,
    /// Hosts the plugin calls over the internet (with the "network" permission): `api.stripe.com`,
    /// `*.paypal.com`. Empty with "network": any public host.
    #[serde(default)]
    pub network: Vec<String>,
    /// Filters whose answer must not be skipped (`the_content` for a paywall): when the plugin
    /// fails or its vendor is down, the filtered value is emptied instead of passed on unfiltered.
    /// PHP header `Fail Closed: the_content, get_the_excerpt`.
    #[serde(default)]
    pub fail_closed: Vec<String>,
    /// Tables already in the database that the plugin works on with SQL (with the "tables"
    /// permission): a moved shop's `wc_orders`, `wc_order_*`. Only tables no core part or other
    /// plugin owns; without the site prefix; a trailing `*` matches the rest of a name.
    #[serde(default)]
    pub tables: Vec<String>,
    /// Other plugins this one is a drop-in for (`elementor`): it owns their settings, metadata,
    /// hooks and routes as if named after them. Only while those plugins are inactive, one
    /// taker per name, never a name RustPress or WordPress uses (`permissions::takeover_problem`).
    #[serde(default)]
    pub takes_over: Vec<String>,
    /// Narrower names inside its own `takes_over` that add-ons may take over (a shop taking over
    /// `woocommerce` hands out `woocommerce_stripe` to a Stripe add-on, which then owns
    /// `woocommerce_stripe_settings`). Nothing else can take a slice of another plugin's takeover.
    #[serde(default)]
    pub hands_out: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginInfo {
    pub slug: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub active: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct HookDecl {
    pub hook: String,
    #[serde(default = "ten")]
    pub priority: i32,
    #[serde(default = "one")]
    pub accepted_args: usize,
}
fn ten() -> i32 {
    10
}
fn one() -> usize {
    1
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RouteDecl {
    pub namespace: String,
    pub route: String,
    #[serde(default)]
    pub methods: Vec<String>,
    /// false: accept requests from other sites carrying the visitor's cookies (see csrf.rs).
    #[serde(default = "yes")]
    pub csrf: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AdminPageDecl {
    pub slug: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub menu_title: String,
    /// The menu's first sub-item label, when it differs (WooCommerce's "Shop" › "Orders"):
    /// WordPress's add_submenu_page with the menu's own slug. Top-level pages only.
    #[serde(default)]
    pub submenu_title: String,
    #[serde(default)]
    pub capability: String,
    /// Where the page sits in the admin menu: a core screen ("options-general.php", "tools.php",
    /// "themes.php", "users.php", "index.php", "upload.php", "edit.php?post_type=product") or
    /// another plugin page's slug (its submenu), or "none" (no menu entry). Empty: under Plugins,
    /// unless `top_level`.
    #[serde(default)]
    pub parent: String,
    /// A menu of its own (add_menu_page); pages naming it as parent become its sub-items.
    #[serde(default)]
    pub top_level: bool,
    #[serde(default)]
    pub icon: String,
    /// WordPress menu positions: 2 Dashboard, 5 Posts, 10 Media, 20 Pages, 25 Comments,
    /// 60 Appearance, 65 Plugins, 70 Users, 75 Tools, 80 Settings (default: after Settings).
    #[serde(default)]
    pub position: Option<f64>,
    /// The whole window, without the admin menu and toolbar (page builders, full-screen apps).
    #[serde(default)]
    pub fullscreen: bool,
    /// A settings screen the core draws, checks and saves: sections of fields whose keys are
    /// option names ({"id", "title", "description", "fields": [...]}).
    #[serde(default)]
    pub sections: Vec<crate::fields::MetaBox>,
    #[serde(default)]
    pub description: String,
}

/// What a plugin tells the core it wants, in answer to `describe`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct Describe {
    #[serde(default)]
    pub filters: Vec<HookDecl>,
    #[serde(default)]
    pub actions: Vec<HookDecl>,
    #[serde(default)]
    pub shortcodes: Vec<String>,
    #[serde(default)]
    pub blocks: Vec<String>,
    /// Blocks offered in the editor, with their settings (rendered by the plugin's `block` call).
    #[serde(default)]
    pub block_types: Vec<crate::blocks::BlockType>,
    #[serde(default)]
    pub routes: Vec<RouteDecl>,
    #[serde(default)]
    pub post_types: Vec<PostType>,
    #[serde(default)]
    pub taxonomies: Vec<Taxonomy>,
    /// Post statuses for the plugin's types (orders: `wc-processing`).
    #[serde(default)]
    pub post_statuses: Vec<crate::app::PostStatus>,
    /// Templates offered in the editor's Template list (`{file, label, post_types}`).
    #[serde(default)]
    pub page_templates: Vec<crate::app::PageTemplate>,
    #[serde(default)]
    pub admin_pages: Vec<AdminPageDecl>,
    /// Public addresses at the site root, e.g. {"path": "/sitemap.xml", "methods": ["GET"]}.
    #[serde(default)]
    pub pages: Vec<PageDecl>,
    /// Tools for the site's AI agents and MCP clients.
    #[serde(default)]
    pub ai_tools: Vec<AiToolDecl>,
    /// Boxes of fields on the post editor.
    #[serde(default)]
    pub meta_boxes: Vec<crate::fields::MetaBox>,
    /// Post meta with a type (and whether the REST API shows it).
    #[serde(default)]
    pub meta: Vec<crate::fields::RegisteredMeta>,
    /// Scripts and styles added on every page of the places they name.
    #[serde(default)]
    pub assets: Vec<crate::assets::Asset>,
    /// admin-ajax actions (wp_ajax_<action>) that accept requests from other sites.
    #[serde(default)]
    pub csrf_except_ajax: Vec<String>,
    /// add_rewrite_rule: {"regex", "query", "after": "top"|"bottom"}.
    #[serde(default)]
    pub rewrite_rules: Vec<crate::rewrite::RuleDecl>,
    /// add_rewrite_endpoint: {"name", "query_var", "places"}.
    #[serde(default)]
    pub endpoints: Vec<crate::rewrite::Endpoint>,
    /// Address maps: {"from": "/old-base/", "to": "/new-base/"} (links and incoming addresses).
    #[serde(default)]
    pub link_rewrites: Vec<crate::permalinks::LinkMapDecl>,
    /// The SDK answers `filter_batch` (one call for a list of values).
    #[serde(default)]
    pub filter_batch: bool,
    /// Query variables (the query_vars filter, add_rewrite_tag).
    #[serde(default)]
    pub query_vars: Vec<String>,
    /// Boxes on the admin dashboard, drawn by the plugin's `dashboard_widget` call.
    #[serde(default)]
    pub dashboard_widgets: Vec<DashboardWidgetDecl>,
}

#[derive(Debug, Clone, Deserialize, Default, serde::Serialize)]
pub struct DashboardWidgetDecl {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// Who sees it (default "read": everyone who can open the dashboard).
    #[serde(default)]
    pub capability: String,
    /// "normal" (left column) or "side".
    #[serde(default)]
    pub context: String,
    /// "high", "core" (default), "default" or "low": higher first in its column.
    #[serde(default)]
    pub priority: String,
    #[serde(skip_deserializing)]
    pub source: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AiToolDecl {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub input_schema: Option<Value>,
    #[serde(default)]
    pub risk: String,
    #[serde(default)]
    pub ability: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PageDecl {
    pub path: String,
    #[serde(default)]
    pub methods: Vec<String>,
    /// false: accept posts from other sites carrying the visitor's cookies (see csrf.rs).
    #[serde(default = "yes")]
    pub csrf: bool,
}

/// Addresses that belong to the core; plugins can't take them over.
pub fn reserved_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    [
        "/rp-admin",
        "/rp-json",
        "/rp-content",
        "/rp-login",
        "/rp-cron",
        "/rp-comments",
        "/rp-log",
        "/rp-mcp",
        "/rp-oauth",
        "/rp-csrf",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server",
        "/wp-admin",
        "/wp-json",
        "/wp-content",
        "/wp-login.php",
        "/wp-cron.php",
        "/xmlrpc.php",
    ]
    .iter()
    .any(|r| p == *r || p.starts_with(&format!("{r}/")) || p.starts_with(&format!("{r}?")))
}

/// A plugin address whose first part isn't fixed (`/*`, `/{slug}`, `/{x}/*`): it would answer
/// for every page of the site (or every post), ahead of the theme.
pub fn catch_all_page(pattern: &str) -> bool {
    let first = pattern.trim_matches('/').split('/').next().unwrap_or("");
    first == "*" || first.contains('{') || first.contains('*')
}

/// `/feeds/{name}.json` matches `/feeds/news.json`; a trailing `*` matches the rest.
pub fn page_matches(pattern: &str, path: &str) -> bool {
    let (pp, sp): (Vec<&str>, Vec<&str>) = (pattern.trim_matches('/').split('/').collect(), path.trim_matches('/').split('/').collect());
    for (i, seg) in pp.iter().enumerate() {
        if *seg == "*" {
            return true;
        }
        let Some(actual) = sp.get(i) else { return false };
        if seg.contains('{') {
            let (pre, rest) = seg.split_once('{').unwrap_or((seg, ""));
            let suf = rest.split_once('}').map(|(_, s)| s).unwrap_or("");
            if !(actual.len() > pre.len() + suf.len() && actual.starts_with(pre) && actual.ends_with(suf)) {
                return false;
            }
        } else if seg != actual {
            return false;
        }
    }
    pp.len() == sp.len()
}

/// The `{name}` segments of a matching path (`/go/{slug}` on `/go/abc` gives slug = abc).
pub fn page_params(pattern: &str, path: &str) -> serde_json::Map<String, Value> {
    let sp: Vec<&str> = path.trim_matches('/').split('/').collect();
    let mut out = serde_json::Map::new();
    for (seg, actual) in pattern.trim_matches('/').split('/').zip(sp) {
        if let Some((pre, rest)) = seg.split_once('{') {
            if let Some((name, suf)) = rest.split_once('}') {
                if let Some(v) = actual.strip_prefix(pre).and_then(|a| a.strip_suffix(suf)) {
                    out.insert(name.to_string(), json!(crate::util::url_decode(v)));
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Reply {
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    /// Scripts and styles enqueued while answering (wp_enqueue_script in a hook).
    #[serde(default)]
    pub assets: Option<Vec<Value>>,
}

pub enum Runtime {
    Wasm(wasm::WasmPlugin),
    Stdio(process::StdioPlugin),
    Http(process::HttpPlugin),
    /// No code (`"runtime": "none"`): a language pack, or a package of templates and assets.
    None,
}

pub struct Loaded {
    pub info: PluginInfo,
    pub runtime: Runtime,
    pub token: String,
}

pub struct PluginManager {
    plugins_dir: PathBuf,
    sdk_dir: PathBuf,
    timeout: u64,
    engine: wasmtime::Engine,
    active: RwLock<HashMap<String, Arc<Loaded>>>,
    errors: RwLock<HashMap<String, String>>,
    /// What the core ignored of each plugin's registrations at its last load, each with the fix
    /// (Plugins screen, check_project). The author fixes the plugin; nothing to report.
    ignored: RwLock<HashMap<String, Vec<String>>>,
    /// The plugins folder as last read (manifests are read from disk at most every 2 seconds).
    discovered: parking_lot::Mutex<Option<(std::time::Instant, Vec<PluginInfo>)>>,
}

impl PluginManager {
    pub fn new(cfg: &Config) -> PluginManager {
        process::init_php(cfg.php_binary.as_deref());
        wasm::set_cache_dir(cfg.content_path().join("cache").join("wasm"));
        PluginManager {
            plugins_dir: cfg.plugins_dir(),
            sdk_dir: cfg.root.join("sdk"),
            timeout: cfg.plugin_timeout_secs,
            engine: {
                wasm::set_time_limit(cfg.plugin_timeout_secs);
                wasm::engine()
            },
            active: RwLock::new(HashMap::new()),
            errors: RwLock::new(HashMap::new()),
            ignored: RwLock::new(HashMap::new()),
            discovered: parking_lot::Mutex::new(None),
        }
    }

    pub fn sdk_dir(&self) -> &Path {
        &self.sdk_dir
    }

    /// get_plugins(): every plugin folder (and single-file PHP plugin) found on disk.
    pub fn discover(&self, app: &App) -> Vec<PluginInfo> {
        let active = active_slugs(app);
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(&self.plugins_dir) else { return out };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let slug = e.file_name().to_string_lossy().trim_end_matches(".php").to_string();
            if slug.starts_with('.') {
                continue;
            }
            let manifest = if path.is_dir() {
                read_manifest(&path)
            } else if path.extension().map(|x| x == "php").unwrap_or(false) {
                php_header_manifest(&path)
            } else {
                None
            };
            if let Some(m) = manifest {
                out.push(PluginInfo {
                    slug: slug.clone(),
                    dir: if path.is_dir() { path.clone() } else { self.plugins_dir.clone() },
                    active: active.contains(&slug),
                    error: self.errors.read().get(&slug).cloned(),
                    manifest: m,
                });
            }
        }
        permissions::set_known_slugs(out.iter().map(|p| p.slug.clone()).collect());
        let takers = takers(&out);
        let installed: Vec<String> = out.iter().map(|p| p.slug.clone()).collect();
        // Only valid takeovers, each checked against every other active taker: two that clash both lose.
        let mut taken = Vec::new();
        for t in &takers {
            for n in t.takes_over.iter().filter(|n| permissions::takeover_problem(&t.slug, n, &installed, &takers).is_none()) {
                taken.push((n.clone(), t.slug.clone()));
            }
        }
        permissions::set_taken(taken);
        out
    }

    /// What `slug`'s takes_over can't have right now, each with the fix (Plugins screen,
    /// check_project).
    pub fn takeover_problems(&self, app: &App, slug: &str) -> Vec<String> {
        let all = self.discover(app);
        let Some(me) = all.iter().find(|p| p.slug == slug) else { return vec![] };
        // With itself as it would be active, so what it hands out counts.
        let mut others: Vec<permissions::Taker> = takers(&all).into_iter().filter(|t| t.slug != slug).collect();
        others.push(permissions::Taker { slug: slug.to_string(), takes_over: me.manifest.takes_over.clone(), hands_out: me.manifest.hands_out.clone() });
        let installed: Vec<String> = all.iter().map(|p| p.slug.clone()).collect();
        let mut out: Vec<String> = me.manifest.takes_over.iter().filter_map(|n| permissions::takeover_problem(slug, n, &installed, &others)).collect();
        // A hand-out outside its own takeovers gives nothing: say so rather than fail quietly.
        let u = |s: &str| s.to_ascii_lowercase().replace('-', "_");
        for h in &me.manifest.hands_out {
            if !me.manifest.takes_over.iter().any(|t| u(h).starts_with(&format!("{}_", u(t)))) {
                out.push(format!(
                    "hands_out “{h}” isn't inside this plugin's takes_over, so it hands out nothing: list narrower names of a name it takes over (`woocommerce_stripe` for `woocommerce`)"
                ));
            }
        }
        out
    }

    pub fn find(&self, app: &App, slug: &str) -> Option<PluginInfo> {
        if let Some(l) = self.active.read().get(slug) {
            return Some(l.info.clone());
        }
        self.discovered(app).into_iter().find(|p| p.slug == slug)
    }

    /// discover(), reused for 2 seconds (hot paths ask for manifests many times per request).
    fn discovered(&self, app: &App) -> Vec<PluginInfo> {
        let mut d = self.discovered.lock();
        if let Some((at, list)) = d.as_ref() {
            if at.elapsed() < std::time::Duration::from_secs(2) {
                return list.clone();
            }
        }
        let list = self.discover(app);
        *d = Some((std::time::Instant::now(), list.clone()));
        list
    }

    /// Forget the cached folder listing (after installing, activating, deactivating, deleting).
    pub fn rediscover(&self) {
        *self.discovered.lock() = None;
    }

    pub fn is_active(&self, slug: &str) -> bool {
        self.active.read().contains_key(slug)
    }

    /// The manifest of a running plugin.
    pub fn active_manifest(&self, slug: &str) -> Option<Manifest> {
        self.active.read().get(slug).map(|l| l.info.manifest.clone())
    }

    /// The plugin declared this filter fail-closed (Manifest::fail_closed).
    pub fn fails_closed(&self, slug: &str, hook: &str) -> bool {
        self.active.read().get(slug).is_some_and(|l| l.info.manifest.fail_closed.iter().any(|h| h == hook))
    }

    /// The plugins running now (sorted).
    pub fn active_list_slugs(&self) -> Vec<String> {
        let mut v: Vec<String> = self.active.read().keys().cloned().collect();
        v.sort();
        v
    }

    /// The plugin a host-API token belongs to. Tokens are `<slug>:<signature>`, signed with the
    /// site's secret key, so every process of the site (the server, CGI requests, the command line,
    /// other servers behind a load balancer) accepts the same plugin's calls.
    /// Only active plugins: a deactivated plugin's token stops working in every process.
    pub fn slug_for_token(&self, app: &App, token: &str) -> Option<String> {
        let (slug, _) = token.rsplit_once(':')?;
        // Loaded here: its token is already made (no HMAC, no reading remote installs per call).
        if let Some(l) = self.active.read().get(slug) {
            return crate::util::ct_eq(l.token.as_bytes(), token.as_bytes()).then(|| slug.to_string());
        }
        if !crate::util::ct_eq(host_token(app, slug).as_bytes(), token.as_bytes()) {
            return None;
        }
        (self.is_active(slug) || active_slugs(app).iter().any(|s| s == slug)).then(|| slug.to_string())
    }

    fn start(&self, info: &PluginInfo) -> Result<Runtime, String> {
        let m = &info.manifest;
        match m.runtime.as_str() {
            "wasm" => {
                let entry = m.entry.clone().unwrap_or_else(|| "plugin.wasm".into());
                Ok(Runtime::Wasm(wasm::WasmPlugin::load(&self.engine, &info.dir.join(entry))?))
            }
            // JavaScript in the built-in sandbox: QuickJS inside WebAssembly, no Node needed.
            "js" => {
                let entry = m.entry.clone().unwrap_or_else(|| "plugin.js".into());
                Ok(Runtime::Wasm(wasm::WasmPlugin::load_js(&self.engine, &info.dir.join(entry))?))
            }
            "none" => Ok(Runtime::None),
            "http" if crate::cgi::is_plain() => Err("This plugin is a service that has to keep running (runtime \"http\"); under plain CGI nothing keeps running between requests. Use FastCGI or `rp serve`, or a JavaScript (\"js\") version of the plugin.".into()),
            "http" => Ok(Runtime::Http(process::HttpPlugin::start(info, &self.sdk_dir, self.timeout)?)),
            "stdio" | "" => {
                // PHP plugins (PHP's built-in server) and Python plugins (the SDK's HTTP mode)
                // stay running and are reused for every call; other programs, or these if that
                // fails, run per call.
                if let Some(serve) = process::php_serve_command(info).or_else(|| process::python_serve_command(info)).filter(|_| crate::hostcheck::local_tcp_ok()) {
                    let mut persistent = info.clone();
                    persistent.manifest.serve = Some(serve);
                    match process::HttpPlugin::start(&persistent, &self.sdk_dir, self.timeout) {
                        Ok(h) => {
                            // PHP on Windows: more copies, so a call back into the plugin while
                            // it answers doesn't wait behind itself (process::php_services).
                            let spares = (1..process::php_services(info))
                                .filter_map(|_| {
                                    process::HttpPlugin::start(&persistent, &self.sdk_dir, self.timeout)
                                        .inspect_err(|e| crate::logs::warning("plugins", &format!("{}: an extra copy of the plugin service didn't start ({e})", info.slug)))
                                        .ok()
                                })
                                .collect();
                            return Ok(Runtime::Http(h.with_spares(spares)));
                        }
                        Err(e) => crate::logs::warning("plugins", &format!("{}: keeping the plugin running failed ({e}); running it per call", info.slug)),
                    }
                }
                Ok(Runtime::Stdio(process::StdioPlugin::new(info, &self.sdk_dir, self.timeout)?))
            }
            other => Err(format!("Unknown plugin runtime “{other}”. Use js, wasm, stdio or http.")),
        }
    }

    /// Start a plugin, ask what it wants and register it. Used on boot and on activation.
    fn load(&self, app: &App, info: PluginInfo) -> Result<(), String> {
        // Its files may have changed since it last ran (an update, an edit).
        process::forget_pluggables(&info.dir);
        // Under plain CGI (a new process per request) a plugin's registrations are kept on disk
        // and reused until its files change, instead of asking the plugin on every request.
        let stamp = crate::cgi::is_plain().then(|| describe_stamp(&info));
        // So are the pluggables a PHP plugin declares (its files aren't read on every request).
        if let Some(stamp) = &stamp {
            keep_pluggables(app, &info, stamp);
        }
        // A remote plugin without an install (being turned on) gets one from its vendor first;
        // one whose vendor address changed since (an update) waits for the owner to approve the
        // new one.
        let is_remote = remote::is_remote(&info.manifest);
        if is_remote && remote::install_of(app, &info.slug).is_some() && remote::installed_url(app, &info.slug) != info.manifest.url {
            remote::uninstall(app, &info.slug);
            return Err(format!("Its vendor's address changed. {}", remote::needs_consent(&info.manifest)));
        }
        // An install made here is taken back if the plugin then fails to load.
        let mut undo = None;
        if is_remote && remote::install_of(app, &info.slug).is_none() {
            if !CONSENTED.with(|c| c.get()) {
                return Err(remote::needs_consent(&info.manifest));
            }
            remote::install(app, &info)?;
            undo = Some(info.clone());
        }
        let result = self.load_started(app, info, stamp, is_remote);
        if let (Err(_), Some(info)) = (&result, undo) {
            remote::uninstall(app, &info.slug);
        }
        result
    }

    fn load_started(&self, app: &App, info: PluginInfo, stamp: Option<String>, is_remote: bool) -> Result<(), String> {
        let runtime = self.start(&info)?;
        let slug = info.slug.clone();
        // A remote plugin's registrations are kept from its last answer: a restart while its
        // vendor is down still knows its blocks, routes and pages.
        // Elsewhere it is asked each time it loads (its vendor may have changed what it offers).
        let cgi = stamp.is_some();
        let stamp = stamp.or_else(|| is_remote.then(|| format!("remote|{}", remote::install_of(app, &slug).map(|(id, _)| id).unwrap_or_default())));
        if let Some(stamp) = stamp.as_ref().filter(|_| cgi) {
            if let Some(d) = read_describe_cache(app, &slug, stamp) {
                let loaded = Arc::new(Loaded { token: host_token(app, &slug), info, runtime });
                self.active.write().insert(slug.clone(), loaded);
                register(app, &slug, d);
                health::remember_guards(app, &slug);
                self.errors.write().remove(&slug);
                return Ok(());
            }
        }
        let loaded = Arc::new(Loaded { token: host_token(app, &slug), info, runtime });
        self.active.write().insert(slug.clone(), loaded);
        let reply = match self.call(app, &slug, "describe", "", &[]) {
            Ok(r) => r,
            Err(e) => {
                if let Some(d) = stamp.as_ref().filter(|_| is_remote).and_then(|st| read_describe_cache(app, &slug, st)) {
                    app.log(&format!("plugin {slug}: its service didn't answer ({e}); using what it registered last time"));
                    register(app, &slug, d);
                    health::remember_guards(app, &slug);
                    self.errors.write().remove(&slug);
                    return Ok(());
                }
                self.unload(app, &slug);
                return Err(format!("describe failed: {e}"));
            }
        };
        let raw = reply.result.unwrap_or(json!({}));
        let d = parse_describe(raw.clone()).map_err(|e| {
            self.unload(app, &slug);
            crate::logs::error(&format!("plugin:{slug}"), &e);
            e
        })?;
        if let Some(stamp) = &stamp {
            write_describe_cache(app, &slug, stamp, &raw);
        }
        register(app, &slug, d);
        health::remember_guards(app, &slug);
        self.errors.write().remove(&slug);
        Ok(())
    }

    fn unload(&self, app: &App, slug: &str) {
        app.hooks.remove_source(slug);
        app.registry.write().remove_source(slug);
        if let Some(l) = self.active.write().remove(slug) {
            if let Runtime::Http(h) = &l.runtime {
                h.stop();
            }
        }
    }

    /// Ask an active plugin again what it registers (it built taxonomies from a setting the owner
    /// just changed) and swap its registrations, without restarting it.
    pub fn refresh(&self, app: &App, slug: &str) -> Result<(), String> {
        if !self.is_active(slug) {
            return Err("The plugin isn't active.".into());
        }
        // What a plugin registers is worked out when its code loads: sandboxed copies load again;
        // a plugin program is restarted (its registrations reloaded with it).
        match self.active.read().get(slug).map(|l| match &l.runtime {
            Runtime::Wasm(w) => {
                w.drop_copies();
                true
            }
            _ => false,
        }) {
            Some(true) => {}
            _ => return self.reload(app, slug),
        }
        let reply = self.call(app, slug, "describe", "", &[])?;
        let d = parse_describe(reply.result.unwrap_or(json!({}))).inspect_err(|e| crate::logs::error(&format!("plugin:{slug}"), e))?;
        {
            let _turn = CHANGING.lock();
            app.hooks.remove_source(slug);
            app.registry.write().remove_source(slug);
            register(app, slug, d);
        }
        let _ = std::fs::remove_file(describe_cache_path(app, slug));
        crate::cgi::bump_state(app);
        Ok(())
    }

    /// Load every plugin listed in `active_plugins` (wp-settings.php does the same).
    pub fn load_active(&self, app: &App) {
        let found = self.discover(app);
        // Requirements first, so a plugin's hooks are there before the plugins built on it.
        let mut wanted = Vec::new();
        fn visit(slug: &str, found: &[PluginInfo], active: &[String], seen: &mut Vec<String>, out: &mut Vec<String>) {
            if seen.iter().any(|s| s == slug) || !active.iter().any(|a| a == slug) {
                return;
            }
            seen.push(slug.to_string());
            if let Some(p) = found.iter().find(|p| p.slug == slug) {
                for r in &p.manifest.requires {
                    visit(&deps::parse(r).0, found, active, seen, out);
                }
            }
            out.push(slug.to_string());
        }
        let active = active_slugs(app);
        let mut seen = Vec::new();
        for slug in &active {
            visit(slug, &found, &active, &mut seen, &mut wanted);
        }
        for slug in wanted {
            if self.is_active(&slug) {
                continue;
            }
            match found.iter().find(|p| p.slug == slug) {
                Some(info) => {
                    // A requirement that is gone or failed: this one waits (it would break without it).
                    // Checked again on every start: a requirement may have been replaced by an older
                    // version, removed, or RustPress downgraded since it was turned on.
                    let unmet = deps::missing(app, &info.manifest.requires, &info.manifest.requires_rustpress);
                    if !unmet.is_empty() {
                        let e = format!("Not loaded: it requires {}.", unmet.join(", "));
                        app.log(&format!("plugin {slug}: {e}"));
                        self.errors.write().insert(slug.clone(), e);
                        continue;
                    }
                    if let Err(e) = self.load(app, info.clone()) {
                        app.log(&format!("plugin {slug} could not load: {e}"));
                        self.errors.write().insert(slug.clone(), e.clone());
                        health::start_failed(app, &slug, &e);
                    }
                }
                // WordPress's own entries (`folder/main.php`, `hello.php`) after a move: its plugins
                // stay off here until the owner turns one on; Tools › Migrate from WordPress lists them.
                None if slug.contains('/') || slug.ends_with(".php") => {}
                None => app.log(&format!("active plugin {slug} is missing from {}/plugins", app.cfg.content_dir)),
            }
        }
    }

    /// Another process (`rp plugin activate`, an update, a second server) turned plugins on or
    /// off: load and unload them here to match `active_plugins`, without a restart.
    pub fn sync_active(&self, app: &App) {
        let _turn = CHANGING.lock();
        app.reload_options();
        self.rediscover();
        let wanted = active_slugs(app);
        for slug in self.active_list_slugs().into_iter().filter(|s| !wanted.contains(s)) {
            self.unload(app, &slug);
            app.log(&format!("plugin {slug}: turned off by another process, unloaded"));
        }
        let before = self.active_list_slugs();
        self.load_active(app);
        for slug in self.active_list_slugs().into_iter().filter(|s| !before.contains(s)) {
            app.log(&format!("plugin {slug}: turned on by another process, loaded"));
        }
        crate::pagecache::content_changed_by("plugins");
    }

    /// activate_plugin()
    /// Installed plugins that list `slug` in their requirements (with whether each is active),
    /// and the active theme (and its parent) when they need it.
    pub fn dependents(&self, app: &App, slug: &str) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = self.discover(app).into_iter().filter(|p| p.slug != slug && deps::needs(&p.manifest.requires, slug)).map(|p| (p.manifest.name.clone(), p.active)).collect();
        for t in crate::themes::active_chain(app) {
            if deps::needs(&t.requires, slug) {
                out.push((format!("the theme “{}”", t.name), true));
            }
        }
        out
    }

    /// A plugin can't be turned off while an active plugin needs it.
    pub fn can_deactivate(&self, app: &App, slug: &str) -> Result<(), String> {
        // Plugins that require each other (a cycle) can still be turned off: the others then
        // don't load until it's back.
        let found = self.discover(app);
        let mut needed_by_it: Vec<String> = Vec::new();
        let mut todo = vec![slug.to_string()];
        while let Some(s) = todo.pop() {
            for r in found.iter().find(|p| p.slug == s).map(|p| p.manifest.requires.clone()).unwrap_or_default() {
                let r = deps::parse(&r).0;
                if !needed_by_it.contains(&r) {
                    needed_by_it.push(r.clone());
                    todo.push(r);
                }
            }
        }
        let in_cycle: Vec<String> = found.iter().filter(|p| needed_by_it.contains(&p.slug)).map(|p| p.manifest.name.clone()).collect();
        let active: Vec<String> = self.dependents(app, slug).into_iter().filter(|(n, a)| *a && !in_cycle.contains(n)).map(|(n, _)| n).collect();
        if active.is_empty() {
            Ok(())
        } else {
            Err(format!("This plugin is required by {}. Deactivate {} first.", active.join(", "), if active.len() == 1 { "it" } else { "them" }))
        }
    }

    /// Turn a plugin on. Active plugins that require it load again too: add-ons that were waiting
    /// for it, or still running against the version it replaced.
    pub fn activate(&self, app: &App, slug: &str) -> Result<(), String> {
        self.activate_with(app, slug, true)
    }

    /// Turn on a plugin the owner has just approved, a remote one included (it shares site and
    /// visitor data with its vendor: only the consent screen, the command line, or putting back
    /// one that was on call this).
    pub fn activate_consented(&self, app: &App, slug: &str) -> Result<(), String> {
        CONSENTED.with(|c| c.set(true));
        let r = self.activate(app, slug);
        CONSENTED.with(|c| c.set(false));
        r
    }

    /// `activate`; with `dependents` false the caller reloads them itself (a package, or to
    /// report their errors).
    pub fn activate_with(&self, app: &App, slug: &str, dependents: bool) -> Result<(), String> {
        let _turn = CHANGING.lock();
        self.rediscover();
        if self.is_active(slug) {
            return Ok(());
        }
        let info = self.find(app, slug).ok_or("Plugin file does not exist.")?;
        if remote::is_remote(&info.manifest) && !CONSENTED.with(|c| c.get()) {
            return Err(remote::needs_consent(&info.manifest));
        }
        // `stripe` beside `stripe-secret`: names like stripe_secret_key would fit both. An add-on
        // that requires the plugin it extends (installed with it in one package) is fine.
        let all = self.discover(app);
        if let Some(other) = permissions::slug_clash(slug, &all.iter().map(|p| p.slug.clone()).collect::<Vec<_>>()) {
            let requires = |a: &str, b: &str| all.iter().any(|p| p.slug == a && p.manifest.requires.iter().any(|r| r == b));
            let (long, short) = if other.len() > slug.len() { (other.as_str(), slug) } else { (slug, other.as_str()) };
            if !requires(long, short) {
                return Err(permissions::clash_message(slug, &other).replace("can't be installed", "can't be turned on"));
            }
        }
        // A drop-in and the plugin it takes over never run together.
        let others: Vec<permissions::Taker> = takers(&all).into_iter().filter(|t| t.slug != slug).collect();
        let installed: Vec<String> = all.iter().map(|p| p.slug.clone()).collect();
        // Checked with itself as it would be active, so what it hands out counts.
        let mut with_me = others.clone();
        with_me.push(permissions::Taker { slug: slug.to_string(), takes_over: info.manifest.takes_over.clone(), hands_out: info.manifest.hands_out.clone() });
        if let Some(problem) = info.manifest.takes_over.iter().find_map(|n| permissions::takeover_problem(slug, n, &installed, &with_me)) {
            return Err(format!("This plugin can't be turned on: {problem}."));
        }
        if let Some(taker) = permissions::taken_by(slug, &others) {
            return Err(format!("“{taker}” is active and takes over this plugin's settings and data. Deactivate “{taker}” first."));
        }
        // Required plugins must be installed and active first.
        let missing = deps::missing(app, &info.manifest.requires, &info.manifest.requires_rustpress);
        if !missing.is_empty() {
            return Err(deps::message("This plugin", &missing));
        }
        if let Err(e) = self.load(app, info) {
            self.errors.write().insert(slug.to_string(), e.clone());
            return Err(e);
        }
        let _ = self.call(app, slug, "activate", "", &[]);
        let mut list = active_slugs(app);
        list.push(slug.to_string());
        list.sort();
        list.dedup();
        app.update_option_json("active_plugins", &json!(list));
        // Turned on again by the owner: earlier notices and "turned off because…" are done with.
        health::clear(app, slug);
        crate::dbtools::note_plugin(app, slug);
        crate::cgi::bump_state(app);
        hooks::do_action(app, "activated_plugin", &[json!(slug)]);
        if dependents {
            for (d, e) in self.reload_dependents(app, &[slug.to_string()], &[]) {
                app.log(&format!("plugin {d}: {e}"));
                self.errors.write().insert(d, e);
            }
        }
        Ok(())
    }

    /// Stop a plugin's code without its deactivation routine (its files are about to be replaced
    /// by an update); it stays listed as active.
    pub fn suspend(&self, app: &App, slug: &str) {
        let _turn = CHANGING.lock();
        self.unload(app, slug);
        crate::cgi::bump_state(app);
    }

    /// Load an active plugin's (updated) files again, without its activation routine: an update
    /// keeps its data, scheduled tasks and settings, as in WordPress.
    pub fn reload(&self, app: &App, slug: &str) -> Result<(), String> {
        let _turn = CHANGING.lock();
        self.rediscover();
        self.unload(app, slug);
        let info = self.find(app, slug).ok_or("Plugin file does not exist.")?;
        let r = self.load(app, info);
        if let Err(e) = &r {
            self.errors.write().insert(slug.to_string(), e.clone());
            health::start_failed(app, slug, e);
        }
        crate::cgi::bump_state(app);
        r
    }

    /// After `updated` plugins were updated: active plugins that require one of them load again
    /// too (once each), so none keeps running against old code (an add-on calling its shop's new
    /// functions). Those in `skip` (already reloaded, say the rest of a package) are left alone.
    /// Returns the ones that failed, with the error.
    pub fn reload_dependents(&self, app: &App, updated: &[String], skip: &[String]) -> Vec<(String, String)> {
        let mut failed = Vec::new();
        for p in self.discover(app).into_iter().filter(|p| p.active && !skip.contains(&p.slug) && !updated.contains(&p.slug) && updated.iter().any(|u| deps::needs(&p.manifest.requires, u))) {
            // Same rule as at start: one whose requirements aren't met now waits.
            let unmet = deps::missing(app, &p.manifest.requires, &p.manifest.requires_rustpress);
            if !unmet.is_empty() {
                failed.push((p.slug, format!("Not reloaded: it requires {}.", unmet.join(", "))));
            } else if let Err(e) = self.reload(app, &p.slug) {
                failed.push((p.slug, e));
            }
        }
        failed
    }

    /// Turn off a plugin that keeps failing to start (health.rs decides when). Its deactivation
    /// routine isn't run (it can't start). A plugin listening on a security hook stays on: while
    /// it can't run those checks refuse, and turning it off would let everyone through.
    pub fn auto_deactivate(&self, app: &App, slug: &str, error: &str) {
        let _turn = CHANGING.lock();
        if !active_slugs(app).iter().any(|s| s == slug) {
            return;
        }
        if health::guards_security(app, slug) {
            app.log(&format!("plugin {slug} keeps failing to start ({error}); it guards sign-in or permissions, so it stays on and those checks refuse until it is fixed"));
            crate::notify::push_admins(
                app,
                "error",
                &format!("The plugin {slug} keeps failing to start"),
                "It guards sign-in or permissions, so it was left on: those checks refuse until it is fixed or turned off.",
                &app.admin_url("plugins.php"),
                &format!("plugin-start-{slug}"),
            );
            return;
        }
        self.unload(app, slug);
        remote::uninstall(app, slug);
        let mut list = active_slugs(app);
        list.retain(|s| s != slug);
        app.update_option_json("active_plugins", &json!(list));
        health::record_auto_off(app, slug, error);
        self.rediscover();
        crate::logs::error(
            &format!("plugin:{slug}"),
            &format!("turned off: it failed to start {} times within {} minutes ({})", health::START_FAILURES, health::START_WINDOW / 60, health::clean_error(error)),
        );
        crate::notify::push_admins(
            app,
            "error",
            &format!("The plugin {slug} was turned off"),
            "It failed to start several times in a row. See Plugins for the error; turn it on again once it is fixed.",
            &app.admin_url("plugins.php"),
            &format!("plugin-start-{slug}"),
        );
        hooks::do_action(app, "deactivated_plugin", &[json!(slug)]);
        crate::cgi::bump_state(app);
    }

    /// deactivate_plugins()
    pub fn deactivate(&self, app: &App, slug: &str) {
        self.deactivate_with(app, slug, true)
    }

    /// Turn off a plugin whose code isn't to be run again (withdrawn as malicious): its own
    /// deactivate hook is skipped.
    pub fn deactivate_untrusted(&self, app: &App, slug: &str) {
        self.deactivate_with(app, slug, false)
    }

    fn deactivate_with(&self, app: &App, slug: &str, run_hook: bool) {
        let _turn = CHANGING.lock();
        self.rediscover();
        if run_hook && self.is_active(slug) {
            let _ = self.call(app, slug, "deactivate", "", &[]);
        }
        self.unload(app, slug);
        remote::uninstall(app, slug);
        let mut list = active_slugs(app);
        list.retain(|s| s != slug);
        app.update_option_json("active_plugins", &json!(list));
        health::forget_guards(app, slug);
        hooks::do_action(app, "deactivated_plugin", &[json!(slug)]);
        crate::cgi::bump_state(app);
    }

    /// A plugin as a zip (`slug/…`), for download, backup or another site.
    pub fn package(&self, app: &App, slug: &str) -> Result<Vec<u8>, String> {
        let info = self.find(app, slug).ok_or("Plugin not found.")?;
        let src = if info.dir == self.plugins_dir { self.plugins_dir.join(format!("{slug}.php")) } else { info.dir.clone() };
        crate::archive::pack(&[(slug.to_string(), src)])
    }

    pub fn delete(&self, app: &App, slug: &str) -> Result<(), String> {
        self.rediscover();
        if app.cfg.disallow_file_mods {
            return Err("Removing plugins is turned off on this site (disallow_file_mods in rp-config.toml).".into());
        }
        if self.is_active(slug) {
            return Err("Deactivate the plugin before deleting it.".into());
        }
        let deps = self.dependents(app, slug);
        if !deps.is_empty() {
            return Err(format!("This plugin is required by {}, so it can't be deleted.", deps.into_iter().map(|(n, _)| n).collect::<Vec<_>>().join(", ")));
        }
        let info = self.find(app, slug).ok_or("Plugin not found.")?;
        crate::cgi::bump_state(app);
        if info.dir == self.plugins_dir {
            std::fs::remove_file(self.plugins_dir.join(format!("{slug}.php"))).map_err(|e| e.to_string())?;
        } else {
            std::fs::remove_dir_all(&info.dir).map_err(|e| e.to_string())?;
        }
        // Removed: its publisher key is no longer pinned, its notices go, a leftover install ends.
        signing::unpin(app, slug);
        remote::uninstall(app, slug);
        health::clear(app, slug);
        // Its content type and taxonomy names are free again.
        if let Some(mut owners) = app.option(TYPE_OWNERS).and_then(|v| serde_json::from_str::<serde_json::Map<String, Value>>(&v).ok()) {
            owners.retain(|_, o| o.as_str() != Some(slug));
            app.update_option(TYPE_OWNERS, &Value::Object(owners).to_string());
        }
        Ok(())
    }

    pub fn call_hook(&self, app: &App, slug: &str, kind: HookKind, hook: &str, args: &[Value]) -> Result<Reply, String> {
        self.call(app, slug, kind.as_str(), hook, args)
    }

    /// A hook at one priority: the plugin runs only its callbacks registered at that priority.
    pub fn call_hook_at(&self, app: &App, slug: &str, kind: HookKind, hook: &str, priority: i32, args: &[Value]) -> Result<Reply, String> {
        CALL_PRIORITY.with(|p| p.set(Some(priority)));
        let out = self.call(app, slug, kind.as_str(), hook, args);
        CALL_PRIORITY.with(|p| p.set(None));
        out
    }

    /// Send one request to a plugin and wait for its reply.
    pub fn call(&self, app: &App, slug: &str, kind: &str, hook: &str, args: &[Value]) -> Result<Reply, String> {
        // A plugin's hook can call other plugins (through host calls): only the outermost call's
        // time counts, so the total is real time spent in plugins.
        let outer = CALL_DEPTH.with(|d| {
            d.set(d.get() + 1);
            d.get() == 1
        });
        let started = std::time::Instant::now();
        let out = self.call_inner(app, slug, kind, hook, args);
        if out.is_err() {
            crate::pagecache::plugin_call_failed();
        }
        let took = started.elapsed();
        self.keep_warm(slug);
        CALL_DEPTH.with(|d| d.set(d.get() - 1));
        if log_calls() {
            eprintln!("[plugin] {slug} {kind} {hook} {:.1}ms{}", took.as_secs_f64() * 1000.0, if outer { "" } else { " (nested)" });
        }
        CALL_STATS.with(|s| {
            let (n, t) = s.get();
            s.set((n + 1, if outer { t + took } else { t }));
        });
        CALL_BY_PLUGIN.with(|m| {
            let mut m = m.borrow_mut();
            let e = m.entry(slug.to_string()).or_insert((0, std::time::Duration::ZERO));
            e.0 += 1;
            e.1 += took;
        });
        out
    }

    /// Top up a JavaScript plugin's loaded copies in the background (after a copy was retired, or
    /// at start), so the next visitor never waits for one to load. Not under plain CGI, where the
    /// process ends with the request.
    pub fn keep_warm(&self, slug: &str) {
        static WARMING: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
        // Plugins whose copies couldn't be loaded ahead of time: not tried again for 10 minutes.
        static FAILED: std::sync::LazyLock<parking_lot::Mutex<HashMap<String, std::time::Instant>>> = std::sync::LazyLock::new(Default::default);
        if FAILED.lock().get(slug).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(600)) {
            return;
        }
        let Some(loaded) = self.active.read().get(slug).cloned() else { return };
        let Runtime::Wasm(w) = &loaded.runtime else { return };
        if w.ready_copies().is_none_or(|n| n >= wasm::WARM_READY) || crate::cgi::is_plain() {
            return;
        }
        let Some(app) = crate::ai::app_ref() else { return };
        if !WARMING.lock().insert(slug.to_string()) {
            return;
        }
        let slug = slug.to_string();
        std::thread::spawn(move || {
            if let Runtime::Wasm(w) = &loaded.runtime {
                for _ in 0..wasm::WARM_READY * 2 {
                    if w.ready_copies().is_none_or(|n| n >= wasm::WARM_READY) {
                        break;
                    }
                    if let Err(e) = w.prewarm(&app, &slug) {
                        app.log(&format!("plugin {slug}: could not load a copy ahead of time: {e}"));
                        FAILED.lock().insert(slug.clone(), std::time::Instant::now());
                        break;
                    }
                }
            }
            WARMING.lock().remove(&slug);
        });
    }

    fn call_inner(&self, app: &App, slug: &str, kind: &str, hook: &str, args: &[Value]) -> Result<Reply, String> {
        if crate::safe_mode::active() {
            return Err("safe mode: plugins are off".into());
        }
        let loaded = self.active.read().get(slug).cloned().ok_or_else(|| format!("plugin {slug} is not active"))?;
        let t0 = std::time::Instant::now();
        let priority = CALL_PRIORITY.with(|p| p.take());
        let mut rest = json!({
            "hook": hook,
            "args": args,
        });
        if let Some(p) = priority {
            rest["priority"] = json!(p);
        }
        let rest = rest.to_string();
        let ctx_json = context(app, &loaded).to_string();
        // `kind` must come first: tiny WASM plugins peek at it without a JSON parser.
        let base = format!("{{\"kind\":{},{}", json!(kind), &rest[1..rest.len() - 1]);
        let body = format!("{base},\"context\":{ctx_json}}}");
        let t1 = std::time::Instant::now();
        let text = match &loaded.runtime {
            // A warm JavaScript copy that already has this exact context gets only a marker.
            Runtime::Wasm(w) => w.call_with_context(app, slug, &base, &ctx_json)?,
            Runtime::Stdio(p) => p.call(app, &body, &loaded.token, &app.plugin_api_base())?,
            Runtime::Http(h) => {
                let signed = if remote::is_remote(&loaded.info.manifest) { remote::signed_headers(app, slug, &body) } else { Vec::new() };
                {
                    // The short limit and outage skip are for pages being rendered: a queued job,
                    // cron run or REST save waits like any other call.
                    let render = crate::frontend::rendering() && !ctx().is_admin && matches!(kind, "filter" | "filter_batch" | "action" | "shortcode" | "block");
                    h.call(&body, &loaded.token, render, &signed)?
                }
            }
            Runtime::None => {
                if kind == "describe" {
                    "{\"result\":{}}".to_string()
                } else {
                    "{\"result\":null}".to_string()
                }
            }
        };
        let t2 = std::time::Instant::now();
        let reply: Reply = serde_json::from_str(text.trim()).map_err(|e| format!("invalid JSON reply ({e}): {}", text.chars().take(300).collect::<String>()))?;
        if log_calls() {
            eprintln!(
                "[plugin-cost] {slug} {hook} context {:.2}ms {}B, run {:.2}ms, reply {:.2}ms {}B",
                (t1 - t0).as_secs_f64() * 1000.0,
                body.len(),
                (t2 - t1).as_secs_f64() * 1000.0,
                t2.elapsed().as_secs_f64() * 1000.0,
                text.len()
            );
        }
        if let Some(err) = reply.error.clone().filter(|e| !e.is_empty()) {
            return Err(err);
        }
        if let Some(list) = reply.assets.as_ref().filter(|l| !l.is_empty()) {
            crate::assets::queue(app, slug, list);
        }
        Ok(reply)
    }

    pub fn error(&self, slug: &str) -> Option<String> {
        self.errors.read().get(slug).cloned()
    }

    /// What was ignored of the plugin's registrations at its last load, with the fix for each.
    pub fn ignored(&self, slug: &str) -> Vec<String> {
        self.ignored.read().get(slug).cloned().unwrap_or_default()
    }

    pub fn runtime_name(&self, slug: &str) -> Option<&'static str> {
        self.active.read().get(slug).map(|l| match l.runtime {
            Runtime::Wasm(_) => "wasm",
            Runtime::Stdio(_) => "stdio",
            Runtime::Http(_) => "http",
            Runtime::None => "none",
        })
    }

    /// Restart plugin services whose memory keeps growing past the limit (a leak would otherwise
    /// take the server down), and remember it so the Plugins screen can say so.
    pub fn check_memory(&self, app: &App) {
        let limit = app.cfg.plugin_memory_mb;
        if limit == 0 {
            return;
        }
        let over: Vec<(String, u64)> = self
            .active
            .read()
            .iter()
            .filter_map(|(slug, l)| match &l.runtime {
                Runtime::Http(h) => h.memory_mb().filter(|mb| *mb > limit).map(|mb| (slug.clone(), mb)),
                _ => None,
            })
            .collect();
        for (slug, mb) in over {
            let restarted = self.active.read().get(&slug).map(|l| match &l.runtime {
                Runtime::Http(h) => h.restart(),
                _ => Ok(()),
            });
            app.log(&format!("Plugin {slug} used {mb} MB (limit {limit} MB): restarted it. It may leak memory."));
            if let Some(Err(e)) = &restarted {
                health::start_failed(app, &slug, e);
            }
            let mut rec = app.opt_json("rp_plugin_memory");
            if !rec.is_object() {
                rec = serde_json::json!({});
            }
            let count = rec[&slug]["restarts"].as_u64().unwrap_or(0) + 1;
            rec[&slug] = serde_json::json!({"restarts": count, "last_mb": mb, "limit_mb": limit, "at": chrono::Utc::now().timestamp(), "error": restarted.and_then(|r| r.err())});
            app.update_option_json("rp_plugin_memory", &rec);
        }
    }

    pub fn stop_all(&self) {
        for l in self.active.read().values() {
            if let Runtime::Http(h) = &l.runtime {
                h.stop();
            }
        }
    }
}

/// What a plugin registers, read from its describe reply; a wrong shape names the field
/// (`meta_boxes[0].fields[1].options: invalid type…`, #33).
pub fn parse_describe(raw: Value) -> Result<Describe, String> {
    serde_path_to_error::deserialize(raw).map_err(|e| {
        let at = e.path().to_string();
        let at = if at == "." { String::new() } else { format!(" at `{at}`") };
        format!("describe returned an unexpected shape{at}: {}", e.inner())
    })
}

pub fn active_slugs(app: &App) -> Vec<String> {
    app.opt_json("active_plugins").as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// The context every plugin request carries: who is asking, and how to call back.
/// A plugin's host-API token (see slug_for_token).
pub fn host_token(app: &App, slug: &str) -> String {
    // A remote plugin's token is tied to its install: after deactivation (or a new install) the
    // vendor's old token stops working.
    let install = remote::install_of(app, slug).map(|(id, _)| format!("|{id}")).unwrap_or_default();
    format!("{slug}:{}", &crate::util::hmac_hex(&app.cfg.secret_key, &format!("plugin-host|{slug}{install}"))[..40])
}

thread_local! {
    /// The owner approved the plugin being turned on (activate_consented).
    static CONSENTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The plugin whose host call is running a hook right now (None when the core fires it).
    static FIRED_BY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// May this plugin fire this hook for other packages? Its own hooks (named after it) and those of
/// plugins it declares it requires; shared WordPress-style hooks nobody owns; never the core's
/// lifecycle or reserved (`rp_…`) hooks, actions the core handles itself, scheduled events'
/// hooks, or another plugin's hooks.
fn may_fire(app: &App, slug: &str, hook: &str, action: bool) -> Result<(), String> {
    if permissions::own_hook(slug, hook) {
        return Ok(());
    }
    if (action && hooks::core_fired(hook)) || permissions::privacy_hook(hook) || hook.starts_with("rp_") || hook.starts_with("wp_rs_") {
        return Err(format!("{hook} is fired by RustPress itself; plugins can't fire it."));
    }
    let required: Vec<String> = app.plugins.find(app, slug).map(|p| p.manifest.requires.iter().map(|r| crate::plugins::deps::parse(r).0).collect()).unwrap_or_default();
    if let Some(owner) = app.plugins.discover(app).into_iter().map(|p| p.slug).find(|o| o != slug && o.len() >= 3 && permissions::own_hook(o, hook)) {
        if !required.iter().any(|r| *r == owner) {
            return Err(format!("{hook} belongs to the plugin “{owner}”; only it (or plugins that declare they require it) can fire it."));
        }
        return Ok(());
    }
    if action && app.hooks.has_core(hook) {
        return Err(format!("RustPress itself handles {hook}; plugins can't fire it."));
    }
    if action && crate::cron::list(app).iter().any(|e| e.hook == hook) {
        return Err(format!("{hook} is a scheduled event's hook; only its owner can fire it."));
    }
    Ok(())
}

fn context(app: &App, l: &Loaded) -> Value {
    let uid = current_user_id();
    let locale = crate::i18n::current(app);
    crate::visitor::remember_session(uid, &crate::app::session_token());
    json!({
        "plugin": l.info.slug,
        "site": {"name": app.blogname(), "description": app.opt("blogdescription"), "home": app.home_url("/"), "url": app.site_url("/"), "language": crate::i18n::lang_attr(&locale), "rtl": crate::i18n::is_rtl(&locale), "locale": locale, "db_prefix": app.db.prefix},
        "user": {"id": uid, "roles": if uid > 0 { json!(app.user_roles(uid)) } else { json!([]) }},
        "is_admin": ctx().is_admin,
        "api": {"base": if remote::is_remote(&l.info.manifest) { remote::api_base(app, &l.info.slug) } else { app.plugin_api_base() }, "token": l.token},
        "version": crate::app::VERSION,
        // The visitor's request: method, path, get, the plugin's own cookies, ip, user agent,
        // referer; post = the editor form while a post is saved.
        "request": crate::visitor::for_plugin(&l.info.slug),
        // The page being rendered (front end only): url, is.*, title, post, archive, search, paged.
        "query": crate::frontend::current_query(),
        // Hooks other plugins listen to: firing one of these reaches them too.
        "hooks_elsewhere": app.hooks.listened_by_others(&l.info.slug),
        // Which plugin fired the hook being answered, when another plugin fired it (else null).
        "fired_by": FIRED_BY.with(|f| f.borrow().clone()),
        "active_plugins": app.plugins.active_list_slugs(),
    })
}

/// Active plugins and the plugin names each takes over.
fn takers(all: &[PluginInfo]) -> Vec<permissions::Taker> {
    all.iter().filter(|p| p.active).map(|p| permissions::Taker { slug: p.slug.clone(), takes_over: p.manifest.takes_over.clone(), hands_out: p.manifest.hands_out.clone() }).collect()
}

/// A registration the core won't take: logged, and kept for the Plugins screen and check_project
/// with the fix, so the author (or an agent) fixes the plugin instead of reporting the core.
fn ignore(app: &App, slug: &str, what: String) {
    crate::logs::warning(&format!("plugin:{slug}"), &what);
    let mut all = app.plugins.ignored.write();
    let list = all.entry(slug.to_string()).or_default();
    if list.len() < 50 && !list.contains(&what) {
        list.push(what);
    }
}

/// `register` for tests elsewhere in the crate.
#[cfg(test)]
pub fn register_for_test(app: &App, slug: &str, d: Describe) {
    register(app, slug, d)
}

fn register(app: &App, slug: &str, d: Describe) {
    app.plugins.ignored.write().remove(slug);
    // One handler per hook and priority: a call into the plugin runs all its callbacks registered
    // there at that priority (the call says which), so two filters on one hook run once each.
    // Filters and actions share hooks (as in WordPress): a filter and an action on one hook and
    // priority are still one handler, called with the kind of whatever fires the hook.
    let mut seen: std::collections::HashMap<(String, i32), (usize, &str)> = std::collections::HashMap::new();
    for (f, kind) in d.filters.iter().map(|f| (f, "filter")).chain(d.actions.iter().map(|a| (a, "action"))) {
        let e = seen.entry((f.hook.clone(), f.priority)).or_insert((0, kind));
        // An action asked as a filter (WordPress's printing list hooks) gets the value first, so
        // one more argument reaches it.
        e.0 = e.0.max(f.accepted_args.max(1) + usize::from(kind == "action"));
        // user_has_cap's last argument (the caps required and the user's) is what the PHP SDK
        // hands WordPress-style callbacks, whatever they declared.
        if f.hook == "user_has_cap" {
            e.0 = e.0.max(5);
        }
        if e.1 != kind {
            e.1 = "filter and action";
        }
    }
    // Before the registry lock: finding the plugin may read the registry.
    let me = app.plugins.find(app, slug);
    let perms = me.as_ref().map(|p| p.manifest.permissions.clone()).unwrap_or(Some(vec![]));
    // A drop-in replacement (takes_over) inherits the names of the plugin it replaces; an owner
    // whose folder is gone (deleted by hand) no longer holds its names.
    let takes_over = me.map(|p| p.manifest.takes_over).unwrap_or_default();
    let dir = app.plugins.plugins_dir.clone();
    let gone = move |owner: &str| !dir.join(owner).exists() && !dir.join(format!("{owner}.php")).exists();
    let ctx = NameCtx { slug, takes_over: &takes_over, gone: &gone };
    for ((hook, priority), (args, kind)) in seen {
        if !permissions::hook_allowed(&perms, slug, &hook, &[]) {
            ignore(app, slug, format!("not called on “{hook}”: {}", permissions::hook_refusal(&perms, slug, &hook)));
            continue;
        }
        app.hooks.add(&hook, priority, args, Callback::Plugin(slug.into()), slug, &format!("{slug}: {kind}"));
    }
    // Who owns each content type and taxonomy name: the first plugin to claim it keeps it until
    // it is deleted, even when it is off or loads later (its content stays its own).
    let mut owners: serde_json::Map<String, Value> = app.option(TYPE_OWNERS).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    let owners_before = owners.clone();
    let mut reg = app.registry.write();
    for s in d.shortcodes {
        reg.shortcodes.insert(s, Callback::Plugin(slug.into()));
    }
    for b in d.blocks {
        reg.blocks.insert(b, Callback::Plugin(slug.into()));
    }
    for b in d.block_types {
        if let Some(b) = crate::blocks::check_type(slug, b) {
            if reg.block_types.iter().any(|x| x.name == b.name && x.source != slug) {
                ignore(app, slug, format!("block “{}” is already offered by another plugin; ignored", b.name));
                continue;
            }
            reg.blocks.insert(b.name.clone(), Callback::Plugin(slug.into()));
            reg.block_types.retain(|x| x.name != b.name);
            reg.block_types.push(b);
        }
    }
    // A plugin's types and taxonomies are its own: one named like a core type or another plugin's
    // would replace it, with capabilities of the plugin's choosing (post editable by anyone).
    const WP_TYPES: [&str; 12] =
        ["post", "page", "attachment", "revision", "nav_menu_item", "custom_css", "customize_changeset", "oembed_cache", "user_request", "wp_block", "wp_template", "wp_navigation"];
    const WP_TAXONOMIES: [&str; 6] = ["category", "post_tag", "nav_menu", "link_category", "post_format", "wp_theme"];
    for mut pt in d.post_types {
        match content_name_refused(&reg, &mut owners, &ctx, "type", &pt.name, &pt.rest_base, 20, &WP_TYPES) {
            Err(why) => {
                ignore(app, slug, format!("content type “{}” ignored: {why}", pt.name));
                continue;
            }
            Ok(Some(why)) if pt.in_rest() => {
                ignore(app, slug, format!("content type “{}” left out of the REST API: {why}", pt.name));
                pt.show_in_rest = Some(false);
            }
            Ok(_) => {}
        }
        pt.source = slug.into();
        reg.register_post_type(pt);
    }
    for mut tx in d.taxonomies {
        match content_name_refused(&reg, &mut owners, &ctx, "taxonomy", &tx.name, &tx.rest_base, 32, &WP_TAXONOMIES) {
            Err(why) => {
                ignore(app, slug, format!("taxonomy “{}” ignored: {why}", tx.name));
                continue;
            }
            Ok(Some(why)) if tx.in_rest() => {
                ignore(app, slug, format!("taxonomy “{}” left out of the REST API: {why}", tx.name));
                tx.show_in_rest = Some(false);
            }
            Ok(_) => {}
        }
        tx.source = slug.into();
        reg.register_taxonomy(tx);
    }
    for mut st in d.post_statuses {
        match post_status_refused(&reg, slug, &st) {
            Some(why) => ignore(app, slug, format!("post status “{}” ignored: {why}", st.name)),
            None => {
                if st.public == Some(true) {
                    ignore(
                        app,
                        slug,
                        format!(
                            "post status “{}”: public statuses aren't supported, so its posts are seen only by people who may edit them; for posts visitors see, use publish with your own field",
                            st.name
                        ),
                    );
                }
                st.source = slug.into();
                st.label = crate::util::strip_tags(&st.label).chars().take(60).collect();
                st.post_types.truncate(50);
                reg.post_statuses.push(st);
            }
        }
    }
    for mut t in d.page_templates.into_iter().take(50) {
        let ok = t.file.len() <= 80
            && t.file.ends_with(".html")
            && t.file.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'))
            && !t.file.starts_with('.')
            && !t.file.contains("..");
        if !ok {
            ignore(app, slug, format!("page template “{}” ignored: use a file name like landing.html inside templates/", t.file));
            continue;
        }
        t.source = slug.into();
        t.label = crate::util::strip_tags(&t.label).chars().take(60).collect();
        if t.label.is_empty() {
            t.label = t.file.trim_end_matches(".html").replace(['-', '_'], " ");
        }
        t.post_types.truncate(50);
        reg.page_templates.retain(|x| x.value() != t.value());
        reg.page_templates.push(t);
    }
    for mut p in d.admin_pages {
        // Settings sections: every field is an option this plugin may write.
        let mut settings = Vec::new();
        for mut b in std::mem::take(&mut p.sections) {
            b.object = "option".into();
            if b.id.is_empty() {
                b.id = format!("{}-{}", p.slug, settings.len() + 1);
            }
            b.fields.retain(|f| {
                let ok = permissions::option_allowed(&perms, slug, &f.key, true);
                if !ok {
                    ignore(app, slug, format!("settings page “{}”: field “{}” skipped: {}", p.slug, f.key, permissions::option_refusal(&perms, slug, &f.key, true)));
                }
                ok
            });
            if let Some(b) = crate::fields::check_box(slug, b) {
                settings.push(b);
            }
        }
        reg.admin_pages.push(AdminPage {
            settings,
            description: p.description.chars().take(1000).collect(),
            title: if p.title.is_empty() { p.slug.clone() } else { p.title.clone() },
            menu_title: if p.menu_title.is_empty() {
                if p.title.is_empty() {
                    p.slug.clone()
                } else {
                    p.title.clone()
                }
            } else {
                p.menu_title
            },
            capability: if p.capability.is_empty() { "manage_options".into() } else { p.capability },
            parent: p.parent.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | '"' | '\'' | ' ')).take(120).collect(),
            top_level: p.top_level,
            icon: p.icon.to_ascii_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | ':')).take(48).collect(),
            position: p.position.filter(|x| x.is_finite()),
            fullscreen: p.fullscreen,
            submenu_title: if p.top_level { p.submenu_title.chars().filter(|c| !c.is_control()).take(80).collect() } else { String::new() },
            slug: p.slug,
            source: slug.into(),
        });
    }
    for pg in d.pages {
        let path = format!("/{}", pg.path.trim().trim_start_matches('/'));
        if reserved_path(&path) || path.contains("..") || path.len() > 200 {
            ignore(app, slug, format!("public address “{path}” belongs to the core; ignored"));
            continue;
        }
        if catch_all_page(&path) {
            ignore(app, slug, format!("public address “{path}” would answer for the whole site; start it with a fixed folder or name (/{slug}/*); ignored"));
            continue;
        }
        if let Some(other) = reg.pages.iter().find(|p| p.path == path && p.source != slug) {
            ignore(app, slug, format!("public address “{path}” is already taken by {}; ignored", other.source));
            continue;
        }
        reg.pages.push(crate::app::PluginPage {
            path,
            methods: if pg.methods.is_empty() { vec!["GET".into()] } else { pg.methods.iter().map(|m| m.to_uppercase()).collect() },
            source: slug.into(),
            csrf: pg.csrf,
        });
    }
    for mut w in d.dashboard_widgets.into_iter().take(20) {
        if w.id.is_empty() || w.id.len() > 60 || !w.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            ignore(app, slug, format!("dashboard widget “{}” needs an id of letters, digits, - and _; ignored", w.id));
            continue;
        }
        w.source = slug.to_string();
        if w.title.trim().is_empty() {
            w.title = w.id.replace(['-', '_'], " ");
        }
        if w.capability.is_empty() {
            w.capability = "read".into();
        }
        w.context = if matches!(w.context.as_str(), "side" | "column3" | "column4") { "side".into() } else { "normal".into() };
        w.priority = if matches!(w.priority.as_str(), "high" | "default" | "low") { w.priority.clone() } else { "core".into() };
        reg.dashboard_widgets.retain(|x| !(x.id == w.id && x.source == slug));
        reg.dashboard_widgets.push(w);
    }
    if d.filter_batch {
        BATCH.write().insert(slug.to_string());
    } else {
        BATCH.write().remove(slug);
    }
    let maps = crate::permalinks::check(slug, d.link_rewrites, &reg.link_maps);
    reg.link_maps.retain(|m| m.source != slug);
    reg.link_maps.extend(maps);
    reg.link_maps.sort_by(|a, b| b.from.len().cmp(&a.from.len()));
    let rules = crate::rewrite::check(slug, d.rewrite_rules);
    reg.rewrite_rules.retain(|r| r.source != slug);
    // A plugin's top rules go first in the order it gave them; another plugin's same pattern is kept too.
    reg.rewrite_rules.extend(rules);
    let endpoints = crate::rewrite::check_endpoints(slug, d.endpoints);
    reg.endpoints.retain(|e| e.source != slug);
    for e in &endpoints {
        if !reg.query_vars.iter().any(|(x, _)| *x == e.query_var) {
            reg.query_vars.push((e.query_var.clone(), slug.to_string()));
        }
    }
    reg.endpoints.extend(endpoints);
    for v in d.query_vars.into_iter().take(100) {
        if crate::rewrite::valid_var(&v) && !reg.query_vars.iter().any(|(x, _)| *x == v) {
            reg.query_vars.push((v, slug.to_string()));
        }
    }
    // Only actions this plugin answers (wp_ajax_<action> / wp_ajax_nopriv_<action>) can be exempted.
    for a in d.csrf_except_ajax {
        let own = d.actions.iter().any(|h| h.hook == format!("wp_ajax_{a}") || h.hook == format!("wp_ajax_nopriv_{a}"));
        if own && !a.is_empty() {
            reg.csrf_except_ajax.retain(|(x, _)| *x != a);
            reg.csrf_except_ajax.push((a, slug.to_string()));
        } else {
            ignore(app, slug, format!("csrf_except_ajax “{a}”: the plugin doesn't answer that action; ignored"));
        }
    }
    let assets = crate::assets::check(slug, d.assets);
    reg.assets.retain(|a| !(a.source == slug && assets.iter().any(|x| x.handle == a.handle)));
    reg.assets.extend(assets);
    for b in d.meta_boxes {
        if let Some(b) = crate::fields::check_box(slug, b) {
            reg.meta_boxes.retain(|x| !(x.id == b.id && x.source == b.source));
            reg.meta_boxes.push(b);
        }
    }
    for m in d.meta {
        if m.object == "comment" {
            if let Some(mut m) = crate::fields::check_meta(slug, m) {
                // Comment meta in the REST API is public: only the plugin's own keys, or any key
                // for a plugin that may read content anyway; else it would publish another
                // plugin's (or an old WordPress plugin's) private data.
                if m.show_in_rest && !permissions::own_option(slug, &m.key) && !permissions::has(&perms, "content:read") {
                    ignore(
                        app,
                        slug,
                        format!("comment meta “{}” isn't the plugin's own key: kept out of the REST API (name it {}_…, or add the content:read permission)", m.key, slug.replace('-', "_")),
                    );
                    m.show_in_rest = false;
                }
                // A key is one plugin's, whatever comment type it was registered for.
                if let Some(other) = reg.comment_meta.iter().find(|x| x.key.eq_ignore_ascii_case(&m.key) && x.source != slug) {
                    ignore(app, slug, format!("comment meta “{}” is already registered by {}; ignored", m.key, other.source));
                    continue;
                }
                reg.comment_meta.retain(|x| !(x.key.eq_ignore_ascii_case(&m.key) && x.post_type == m.post_type));
                reg.comment_meta.push(m);
            }
            continue;
        }
        if !m.object.is_empty() && m.object != "post" {
            if m.show_in_rest {
                ignore(app, slug, format!("{} meta “{}” isn't shown in the REST API (only post and comment meta are); read it with get_{}_meta", m.object, m.key, m.object));
            }
            continue;
        }
        if let Some(m) = crate::fields::check_meta(slug, m) {
            // First come keeps a key: another plugin registering it again doesn't take it over.
            if let Some(other) = reg.registered_meta.iter().find(|x| x.key == m.key && x.post_type == m.post_type && x.source != slug) {
                ignore(app, slug, format!("meta “{}” is already registered by {}; ignored", m.key, other.source));
                continue;
            }
            reg.registered_meta.retain(|x| !(x.key == m.key && x.post_type == m.post_type));
            reg.registered_meta.push(m);
        }
    }
    for t in d.ai_tools {
        let ok_name = !t.name.is_empty() && t.name.len() <= 40 && t.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        let name = format!("{}__{}", slug.replace('-', "_").to_ascii_lowercase(), t.name);
        if !ok_name || name.len() > 64 || name.starts_with("mcp__") || t.description.trim().is_empty() {
            ignore(app, slug, format!("AI tool “{}” needs a name (a-z, 0-9, _) and a description; ignored", t.name));
            continue;
        }
        let schema = t.input_schema.filter(|s| s.is_object() && s.to_string().len() < 20_000).unwrap_or_else(|| json!({"type": "object", "properties": {}}));
        let risk = match t.risk.as_str() {
            "read" | "draft" => t.risk.clone(),
            _ => "ask".to_string(), // anything that changes the site waits for the owner
        };
        // "site" is a reading ability: a tool that changes anything counts as writing content, so a
        // read-only agent or teammate never gets it.
        let ability = if t.ability == "site" && risk == "read" { "site" } else { "content" }.to_string();
        reg.ai_tools.retain(|x| x.name != name);
        reg.ai_tools.push(crate::app::PluginAiTool { name, tool: t.name, description: t.description.chars().take(1000).collect(), schema, risk, ability, source: slug.into() });
    }
    for r in d.routes {
        let ns = r.namespace.trim_matches('/').to_string();
        // Core namespaces belong to the core: a plugin route there could stand in for core
        // routes (approvals, settings, users) and see what the admin sends them.
        let first = ns.split('/').next().unwrap_or("").to_ascii_lowercase();
        if ns.is_empty() || ["wp", "rp", "wp-rs", "oembed", "wp-site-health", "wp-block-editor"].contains(&first.as_str()) {
            ignore(app, slug, format!("route namespace “{ns}” is reserved for the core; route ignored"));
            continue;
        }
        // Another plugin's namespace: named after it, or already used by it.
        let known = permissions::known_slugs();
        let used: Vec<(String, String)> = reg.routes.iter().map(|r| (r.namespace.split('/').next().unwrap_or("").to_ascii_lowercase(), r.source.clone())).collect();
        if let Some(other) = permissions::namespace_taken(slug, &first, &known, &used) {
            ignore(app, slug, format!("route namespace “{ns}” belongs to {other}; route ignored"));
            continue;
        }
        // A plugin's own name wins over a plugin that took it first.
        if permissions::own_option(slug, &first) {
            reg.routes.retain(|r| r.source == slug || !r.namespace.split('/').next().unwrap_or("").eq_ignore_ascii_case(&first));
        }
        let route = format!("/{}", r.route.trim_start_matches('/'));
        // Matched against the part of the path after "/<namespace>" only (see rest::route_request),
        // so whatever the route's regex says, it can't match a path outside the plugin's namespace.
        let pattern = Regex::new(&format!("^(?:{})$", route_regex(&route))).ok();
        reg.routes.push(PluginRoute { namespace: ns, route, methods: if r.methods.is_empty() { vec!["GET".into()] } else { r.methods }, source: slug.into(), pattern, csrf: r.csrf });
    }
    drop(reg);
    if owners != owners_before {
        app.update_option(TYPE_OWNERS, &Value::Object(owners).to_string());
    }
}

/// The option keeping which plugin owns each content type and taxonomy name.
pub(crate) const TYPE_OWNERS: &str = "rp_plugin_content_owners";

/// REST bases the core answers under /wp/v2 (besides those of core types and taxonomies).
const CORE_REST_BASES: [&str; 22] = [
    "posts",
    "pages",
    "media",
    "categories",
    "tags",
    "comments",
    "users",
    "types",
    "taxonomies",
    "statuses",
    "settings",
    "search",
    "plugins",
    "themes",
    "menus",
    "menu-items",
    "menu-locations",
    "blocks",
    "block-types",
    "templates",
    "template-parts",
    "sidebars",
];

/// Why a plugin may not register a content type or taxonomy by this name, if it may not. Names
/// are WordPress keys (lowercase a-z, 0-9, _ and -, as sanitize_key leaves them), so a name can't
/// be a look-alike of a core or another plugin's name that the database compares as equal
/// ("Category" on MySQL). A name belongs to the first plugin that claims it (recorded in
/// `owners`), and its REST base can't stand in for a core route or another type's.
/// Err: the name is refused. Ok(Some(why)): the name is fine but its REST base isn't, so it
/// stays out of the REST API.
fn content_name_refused(
    reg: &crate::app::Registry,
    owners: &mut serde_json::Map<String, Value>,
    ctx: &NameCtx,
    kind: &str,
    name: &str,
    rest_base: &str,
    max: usize,
    core: &[&str],
) -> Result<Option<String>, String> {
    let slug = ctx.slug;
    // Letters of either case: a plugin that registered "Book" keeps its posts (stored as "Book").
    // Every comparison ignores case, as MySQL's collation does.
    if name.is_empty() || name.len() > max || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err(format!("names are 1-{max} characters: letters, digits, _ and -"));
    }
    if core.iter().any(|c| c.eq_ignore_ascii_case(name)) {
        return Err("the name belongs to WordPress".into());
    }
    let key = format!("{kind}:{}", name.to_ascii_lowercase());
    let in_registry = |owner: &str| reg.post_types.iter().any(|p| p.source == owner) || reg.taxonomies.iter().any(|t| t.source == owner);
    // A drop-in (takes_over) uses its original's names without taking them: switched back, the
    // original still owns them.
    let mut claim = true;
    if let Some(owner) = owners.get(&key).and_then(|o| o.as_str()).filter(|o| *o != slug) {
        if ctx.takes_over.iter().any(|t| t == owner) {
            claim = false;
        } else if !((ctx.gone)(owner) && !in_registry(owner)) {
            return Err(format!("the name belongs to the plugin “{owner}”"));
        }
    }
    let taken = |source: &str| source != slug && !ctx.takes_over.iter().any(|t| t == source);
    let taken = if kind == "type" {
        reg.post_types.iter().any(|p| p.name.eq_ignore_ascii_case(name) && taken(&p.source))
    } else {
        reg.taxonomies.iter().any(|t| t.name.eq_ignore_ascii_case(name) && taken(&t.source))
    };
    if taken {
        return Err("the name belongs to WordPress or another plugin".into());
    }
    if claim {
        owners.insert(key, Value::String(slug.into()));
    }
    let base = if rest_base.is_empty() { name } else { rest_base };
    let base_used = reg.post_types.iter().filter(|p| !p.name.eq_ignore_ascii_case(name) || kind != "type").any(|p| p.in_rest() && p.rest_base.eq_ignore_ascii_case(base))
        || reg.taxonomies.iter().filter(|t| !t.name.eq_ignore_ascii_case(name) || kind != "taxonomy").any(|t| t.in_rest() && t.rest_base.eq_ignore_ascii_case(base));
    if CORE_REST_BASES.iter().any(|b| b.eq_ignore_ascii_case(base)) || base_used || base.contains('/') {
        return Ok(Some(format!("its REST base “{base}” is the core's or another type's")));
    }
    Ok(None)
}

/// Who is registering names, for content_name_refused.
struct NameCtx<'a> {
    slug: &'a str,
    takes_over: &'a [String],
    gone: &'a dyn Fn(&str) -> bool,
}

/// `/items/(?P<id>\d+)` keeps working as written; `{id}` and `:id` become named groups.
fn route_regex(route: &str) -> String {
    let braces = Regex::new(r"\{([a-zA-Z_][a-zA-Z0-9_]*)\}").unwrap();
    let colon = Regex::new(r":([a-zA-Z_][a-zA-Z0-9_]*)").unwrap();
    let r = braces.replace_all(route, "(?P<$1>[^/]+)").to_string();
    if r.contains("(?P<") {
        r
    } else {
        colon.replace_all(&r, "(?P<$1>[^/]+)").to_string()
    }
}

pub fn read_manifest(dir: &Path) -> Option<Manifest> {
    if let Ok(text) = std::fs::read_to_string(dir.join("plugin.json")) {
        let mut m: Manifest = serde_json::from_str(&text).ok()?;
        if m.name.is_empty() {
            m.name = dir.file_name()?.to_string_lossy().to_string();
        }
        if m.runtime.is_empty() {
            m.runtime = guess_runtime(m.entry.as_deref().unwrap_or(""));
        }
        // Table names compare in lowercase (the PHP header's are lowercased too).
        m.tables = m.tables.iter().map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).collect();
        m.takes_over = m.takes_over.iter().map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).collect();
        m.hands_out = m.hands_out.iter().map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).collect();
        return Some(m);
    }
    // A classic PHP plugin folder: the first .php file with a "Plugin Name:" header.
    let mut php: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x == "php").unwrap_or(false)).collect();
    php.sort();
    for p in php {
        if let Some(m) = php_header_manifest(&p) {
            return Some(m);
        }
    }
    // A bare WebAssembly module.
    for name in ["plugin.wasm", "plugin.wat"] {
        if dir.join(name).exists() {
            return Some(Manifest { name: dir.file_name()?.to_string_lossy().to_string(), runtime: "wasm".into(), entry: Some(name.into()), ..Default::default() });
        }
    }
    None
}

fn guess_runtime(entry: &str) -> String {
    if entry.ends_with(".wasm") || entry.ends_with(".wat") {
        "wasm".into()
    } else {
        "stdio".into()
    }
}

/// get_plugin_data(): read the standard header comment of a PHP plugin.
pub fn php_header_manifest(file: &Path) -> Option<Manifest> {
    let text = std::fs::read(file).ok()?;
    let mut m = php_header_manifest_from_bytes(&text)?;
    m.entry = Some(file.file_name()?.to_string_lossy().to_string());
    Some(m)
}

pub fn php_header_manifest_from_bytes(text: &[u8]) -> Option<Manifest> {
    let head = String::from_utf8_lossy(&text[..text.len().min(8192)]).to_string();
    let field = |name: &str| -> String { crate::util::header_field(&head, name).map(|v| v.trim_end_matches("*/").trim().to_string()).unwrap_or_default() };
    let name = field("Plugin Name");
    if name.is_empty() {
        return None;
    }
    Some(Manifest {
        name,
        version: field("Version"),
        description: field("Description"),
        author: field("Author"),
        plugin_uri: field("Plugin URI"),
        runtime: "stdio".into(),
        entry: None,
        command: None,
        url: None,
        serve: None,
        group: field("Plugin Group"),
        requires: field("Requires Plugins").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        requires_rustpress: field("Requires RustPress"),
        scope: scope::from_headers(&head),
        network: field("Network").split([',', ' ']).map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect(),
        fail_closed: field("Fail Closed").split([',', ' ']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        tables: field("Tables").split([',', ' ']).map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect(),
        takes_over: field("Takes Over").split([',', ' ']).map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect(),
        hands_out: field("Hands Out").split([',', ' ']).map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect(),
        permissions: if crate::util::header_field(&head, "Permissions").is_some() {
            // Declared (possibly empty, or "none"): only what is listed.
            Some(field("Permissions").split([',', ' ']).map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty() && x != "none").collect())
        } else {
            None
        },
    })
}

/// A post meta key a plugin reaches without content permissions: named after it.
fn own_meta_key(slug: &str, key: &str) -> bool {
    !key.is_empty() && permissions::own_option(slug, key.trim_start_matches('_'))
}

/// A meta value a plugin sends: strings as they are, anything else as JSON.
fn meta_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The multi-value side of the meta operations, as WordPress: `get` with `"all": true` (every
/// value: a list, or for no key a map of lists), `add` (`"unique": true` adds only when the key
/// has none; answers ok false otherwise), `update` with `"prev"` (only rows holding it), `delete`
/// with `"value"` (only rows holding it). None: the plain single-value operation.
fn meta_multi(app: &App, mt: crate::db::MetaType, verb: &str, id: i64, key: &str, op: &Value, keep: &dyn Fn(&str) -> bool) -> Option<Value> {
    match verb {
        "get" if op["all"] == true && key.is_empty() => {
            let mut all = serde_json::Map::new();
            for (k, v) in app.db.get_all_meta(mt, id).into_iter().filter(|(k, _)| keep(k)) {
                if let Value::Array(a) = all.entry(k).or_insert_with(|| json!([])) {
                    a.push(json!(v));
                }
            }
            Some(json!({"value": all}))
        }
        "get" if op["all"] == true => Some(json!({"value": app.db.get_meta_values(mt, id, key)})),
        "add" => {
            let v = meta_value(&op["value"]);
            if v.len() > 1 << 20 {
                return Some(json!({"error": "Meta values are at most 1 MB."}));
            }
            if app.db.get_meta_values(mt, id, key).len() >= 1000 {
                return Some(json!({"error": format!("“{key}” already has 1000 values.")}));
            }
            Some(json!({"ok": app.db.add_meta(mt, id, key, &v, op["unique"] == true)}))
        }
        "update" if !op["prev"].is_null() && op["prev"] != "" => {
            let v = meta_value(&op["value"]);
            if v.len() > 1 << 20 {
                return Some(json!({"error": "Meta values are at most 1 MB."}));
            }
            Some(json!({"ok": app.db.update_meta_where(mt, id, key, &v, &meta_value(&op["prev"]))}))
        }
        "delete" if !op["value"].is_null() && op["value"] != "" => {
            app.db.delete_meta_value(mt, id, key, &meta_value(&op["value"]));
            Some(json!({"ok": true}))
        }
        _ => None,
    }
}

/// Operations plugins may ask the core for (WASM `host_call`, or the `wp-rs/v1` REST routes).
/// Post meta for plugins: keys named after the plugin (`<slug>_…`, `_<slug>_…`) need no
/// permission; other keys, declared or not, need content:read / content:write. Core keys (_wp_…,
/// _rp_…) are never written, and a signed-in user must be allowed to edit the post.
fn post_meta_op(app: &App, slug: &str, perms: &Option<Vec<String>>, op: &Value) -> Value {
    let name = op["op"].as_str().unwrap_or("");
    let id = op["post_id"].as_i64().or_else(|| op["post_id"].as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
    let key = op["key"].as_str().unwrap_or("");
    let Some(post) = app.get_post(id) else { return json!({"error": format!("No post {id}.")}) };
    // Only keys named after the plugin count as its own: declaring a key (register_meta, a meta
    // box field) doesn't make another plugin's or the core's key (`_order_key`) its own.
    let declared = own_meta_key(slug, key);
    let write = name != "get_post_meta";
    if !declared && !permissions::has(perms, if write { "content:write" } else { "content:read" }) {
        return json!({"error": permissions::denied(slug, if write { "content:write" } else { "content:read" }, &format!("{} the post meta “{key}” (keys named after the plugin need no permission)", if write { "change" } else { "read" }))});
    }
    if write && crate::fields::reserved_key(key) {
        return json!({"error": format!("“{key}” belongs to the core.")});
    }
    let uid = crate::app::current_user_id();
    if write && uid > 0 && !app.current_user_can_for("edit_post", post.id) {
        return json!({"error": "The current user can't edit this post."});
    }
    if !write && !declared && post.status != "publish" && uid > 0 && !app.current_user_can_for("edit_post", post.id) {
        return json!({"error": "The current user can't see this post."});
    }
    let verb = name.split('_').next().unwrap_or("get");
    if let Some(out) = meta_multi(app, crate::db::MetaType::Post, verb, id, key, op, &|k: &str| !k.starts_with("_wp_") && !k.starts_with("_rp_")) {
        // added_post_meta / updated_post_meta / deleted_post_meta, as in WordPress.
        let hook = match verb {
            "add" => "added_post_meta",
            "delete" => "deleted_post_meta",
            _ => "updated_post_meta",
        };
        if verb != "get" && !key.starts_with('_') && out["ok"] != false && app.hooks.has(hook) {
            hooks::do_action(app, hook, &[json!(id), json!(key), op["value"].clone()]);
        }
        return out;
    }
    match name {
        "get_post_meta" if key.is_empty() => {
            // Everything (for plugins allowed to read content), without the core's private keys.
            let all: serde_json::Map<String, Value> =
                app.db.get_all_meta(crate::db::MetaType::Post, id).into_iter().filter(|(k, _)| !k.starts_with("_wp_") && !k.starts_with("_rp_")).map(|(k, v)| (k, json!(v))).collect();
            json!({"value": all})
        }
        "get_post_meta" => json!({"value": app.db.get_meta(crate::db::MetaType::Post, id, key)}),
        "update_post_meta" => {
            let v = match &op["value"] {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            if v.len() > 1 << 20 {
                return json!({"error": "Meta values are at most 1 MB."});
            }
            app.set_post_meta(id, key, &v);
            json!({"ok": true})
        }
        _ => {
            app.delete_post_meta(id, key);
            json!({"ok": true})
        }
    }
}

/// One request of a plugin's `http` call: its headers (each set once, so its own User-Agent or
/// Content-Type replaces the default) and body. Error statuses come back as answers.
/// What a plugin's `http` call sends: bytes (`body`, or `body_base64` for binary data) or a file
/// from the uploads folder (`body_upload`), streamed from disk with its length.
enum SendBody {
    None,
    Bytes(Vec<u8>),
    Upload(std::path::PathBuf),
}

fn plugin_request(agent: &ureq::Agent, method: &str, url: &str, slug: &str, op: &Value, body: &SendBody, drop_body: bool) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let mut headers = ureq::http::HeaderMap::new();
    let mut set = |k: &str, v: &str| -> Result<(), ureq::Error> {
        headers.insert(ureq::http::HeaderName::try_from(k).map_err(ureq::http::Error::from)?, ureq::http::HeaderValue::try_from(v).map_err(ureq::http::Error::from)?);
        Ok(())
    };
    let mut bad = set("User-Agent", &format!("RustPress/{} ({slug})", crate::app::VERSION)).err();
    for (k, v) in op["headers"].as_object().into_iter().flatten() {
        let v = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
        if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !k.eq_ignore_ascii_case("host") && !v.contains(['\r', '\n']) {
            bad = bad.or(set(k, &v).err());
        }
    }
    // A HEAD request can't carry a body.
    let body = if drop_body || method == "HEAD" { &SendBody::None } else { body };
    let file = match body {
        SendBody::Upload(path) => match std::fs::File::open(path).and_then(|f| Ok((f.metadata()?.len(), f))) {
            Ok((len, f)) => {
                // The length goes first, so the far end (S3, R2) gets a sized upload, not chunks.
                bad = bad.or(set("Content-Length", &len.to_string()).err());
                Some(f)
            }
            Err(e) => return Err(ureq::Error::Io(e)),
        },
        _ => None,
    };
    // A JSON body (an object, array or number rather than text) is sent as JSON.
    if matches!(body, SendBody::Bytes(_)) && op.get("body_base64").is_none() && !op["body"].is_null() && !op["body"].is_string() {
        bad = bad.or(set("Content-Type", "application/json").err());
    }
    match bad {
        Some(e) => Err(e),
        None => {
            let mut req = ureq::http::Request::builder().method(method).uri(url);
            if let Some(h) = req.headers_mut() {
                *h = headers;
            }
            let run = |r: ureq::http::Request<_>| agent.run(agent.configure_request(r).http_status_as_error(false).build());
            match (body, file) {
                (_, Some(f)) => req.body(ureq::SendBody::from_owned_reader(f)).map_err(ureq::Error::from).and_then(run),
                (SendBody::Bytes(b), _) => req.body(b.as_slice()).map_err(ureq::Error::from).and_then(|r| agent.run(agent.configure_request(r).http_status_as_error(false).build())),
                _ => req.body(()).map_err(ureq::Error::from).and_then(|r| agent.run(agent.configure_request(r).http_status_as_error(false).build())),
            }
        }
    }
}

/// A file in the uploads folder, for storage plugins (S3, R2, a CDN) with the "uploads"
/// permission: a relative path as add_attachment lists it (2026/12/photo.jpg), read only, never
/// outside the folder (no `..`, no hidden files, no link that leads out of it).
pub(crate) fn upload_file(app: &App, slug: &str, perms: &Option<Vec<String>>, rel: &str) -> Result<std::path::PathBuf, String> {
    if !permissions::has(perms, "uploads") {
        return Err(permissions::denied(slug, "uploads", "read uploaded files"));
    }
    let rel = rel.trim().trim_start_matches('/');
    if rel.is_empty() || rel.len() > 500 || rel.contains(['\\', ':', '\0']) || rel.split('/').any(|s| s.is_empty() || s.starts_with('.')) {
        return Err("Give a file's path inside the uploads folder, as add_attachment lists it (2026/12/photo.jpg).".into());
    }
    let missing = || format!("No uploaded file {rel}.");
    let base = crate::config::real_path(app.cfg.uploads_dir()).map_err(|_| missing())?;
    let path = crate::config::real_path(base.join(rel)).map_err(|_| missing())?;
    if !path.starts_with(&base) || !path.is_file() {
        return Err(missing());
    }
    Ok(path)
}

/// `upload_get` (the file, base64, up to 10 MB) and `upload_info` (size, type, time) for storage
/// plugins. Larger files go out with `http`'s `body_upload`, which streams them from disk.
fn upload_op(app: &App, slug: &str, perms: &Option<Vec<String>>, op: &Value) -> Value {
    use base64::Engine as _;
    let rel = op["file"].as_str().or(op["path"].as_str()).unwrap_or("");
    let path = match upload_file(app, slug, perms, rel) {
        Ok(p) => p,
        Err(e) => return json!({"error": e}),
    };
    let meta = std::fs::metadata(&path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mime = mime_guess::from_path(&path).first_or_octet_stream().to_string();
    if op["op"] == "upload_info" {
        let modified = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        return json!({"size": size, "mime": mime, "modified": modified});
    }
    if size > 10 << 20 {
        return json!({"error": format!("{rel} is larger than 10 MB; send it with http's body_upload instead of reading it.")});
    }
    match std::fs::read(&path) {
        Ok(bytes) => json!({"data_base64": base64::engine::general_purpose::STANDARD.encode(&bytes), "size": bytes.len(), "mime": mime}),
        Err(e) => json!({"error": format!("Reading {rel} failed: {e}")}),
    }
}

/// An HTTP request to another site for a plugin (payments, shipping, external APIs). Needs the
/// "network" permission (and, when the plugin lists hosts, one of them); only public addresses
/// (no local or private networks, also after redirects); 15 s and 5 MB at most (an uploaded
/// file: 120 s, or up to 30 minutes when asked; a binary answer: 25 MB). Binary data goes out as `body_base64` or `body_upload` (a file from the
/// uploads folder, with the "uploads" permission) and comes back as `body_base64` with
/// `response_base64: true`.
fn http_op(app: &App, slug: &str, perms: &Option<Vec<String>>, op: &Value) -> Value {
    let url = op["url"].as_str().unwrap_or("").trim();
    // The host checked is the one the request goes to: parsed as the HTTP client parses it
    // (`\` counts as `/`), and no user:password@ part that could hide the real host.
    let Ok(parsed) = url::Url::parse(url) else { return json!({"error": "The address must start with https:// or http://."}) };
    if !matches!(parsed.scheme(), "https" | "http") {
        return json!({"error": "Only http and https addresses."});
    }
    if url.contains('\\') || !parsed.username().is_empty() || parsed.password().is_some() {
        return json!({"error": "Addresses with a backslash or a user name are refused; send credentials in a header."});
    }
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !permissions::has(perms, "network") {
        return json!({"error": permissions::denied(slug, "network", &format!("call {host}"))});
    }
    let allowed = app.plugins.find(app, slug).map(|p| p.manifest.network).unwrap_or_default();
    let host_ok = |host: &str| allowed.is_empty() || allowed.iter().any(|a| a == host || a.strip_prefix("*.").is_some_and(|d| host.ends_with(&format!(".{d}")) || host == d));
    if !host_ok(&host) {
        return json!({"error": format!("The plugin “{slug}” may only call {} (its network list); not {host}.", allowed.join(", "))});
    }
    let method = op["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
    if !["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"].contains(&method.as_str()) {
        return json!({"error": format!("Unknown method {method}.")});
    }
    use base64::Engine as _;
    let body = if let Some(rel) = op["body_upload"].as_str() {
        match upload_file(app, slug, perms, rel) {
            Ok(p) => SendBody::Upload(p),
            Err(e) => return json!({"error": e}),
        }
    } else if let Some(b) = op["body_base64"].as_str() {
        match base64::engine::general_purpose::STANDARD.decode(b.trim()) {
            Ok(bytes) if bytes.len() <= 25 << 20 => SendBody::Bytes(bytes),
            Ok(_) => return json!({"error": "body_base64 can be at most 25 MB; send a larger uploaded file with body_upload."}),
            Err(_) => return json!({"error": "body_base64 isn't valid base64."}),
        }
    } else {
        match &op["body"] {
            Value::Null => SendBody::None,
            Value::String(s) => SendBody::Bytes(s.clone().into_bytes()),
            other => SendBody::Bytes(other.to_string().into_bytes()),
        }
    };
    // Sending a file takes as long as the file needs: 120 s unless the plugin asks for more (up
    // to 30 minutes; big files belong in a queued job, not in a visitor's request).
    let uploading = matches!(body, SendBody::Upload(_));
    let timeout = if uploading { op["timeout"].as_u64().unwrap_or(120).clamp(1, 1800) } else { op["timeout"].as_u64().unwrap_or(15).clamp(1, 15) };
    // With a network list, redirects are followed here so each hop is checked against it.
    let agent = if allowed.is_empty() { crate::util::public_http(timeout) } else { crate::util::public_http_with(timeout, 0) };
    let mut url = url.to_string();
    let mut method = method;
    let mut hops = 0;
    let mut drop_body = false;
    let resp = loop {
        let resp = plugin_request(&agent, &method, &url, slug, op, &body, drop_body);
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                crate::logs::warning(&format!("plugin:{slug}"), &format!("request to {host} failed: {e}"));
                return json!({"error": format!("The request to {host} failed: {e}")});
            }
        };
        if !allowed.is_empty() && (300..400).contains(&resp.status().as_u16()) && resp.status() != 304 {
            let Some(next) = crate::util::header(&resp, "location").and_then(|l| url::Url::parse(&url).ok()?.join(l).ok()) else { break resp };
            let next_host = next.host_str().unwrap_or("").to_ascii_lowercase();
            if !matches!(next.scheme(), "http" | "https") || !host_ok(&next_host) {
                return json!({"error": format!("{host} redirected to {next_host}, which isn't on the plugin's network list.")});
            }
            hops += 1;
            if hops > 5 {
                return json!({"error": format!("Too many redirects from {host}.")});
            }
            if !matches!(resp.status().as_u16(), 307 | 308) {
                method = "GET".into();
                drop_body = true;
            }
            url = next.to_string();
            continue;
        }
        break resp;
    };
    let status = resp.status().as_u16();
    let headers: serde_json::Map<String, Value> = resp.headers().keys().filter_map(|n| crate::util::header(&resp, n.as_str()).map(|v| (n.as_str().to_string(), json!(v)))).collect();
    let mut data = Vec::new();
    use std::io::Read as _;
    // Text answers up to 5 MB; binary ones (response_base64: a downloaded file) up to 25 MB.
    let cap = if op["response_base64"] == true { 25 << 20 } else { 5 << 20 };
    if resp.into_body().into_reader().take(cap + 1).read_to_end(&mut data).is_err() {
        return json!({"error": format!("Reading the answer from {host} failed.")});
    }
    // Binary answers (a downloaded image) come back intact as base64 when asked for, or not at
    // all: a file cut short would be saved broken.
    if op["response_base64"] == true {
        if data.len() as u64 > cap {
            return json!({"error": format!("The answer from {host} is over 25 MB.")});
        }
        return json!({"status": status, "headers": headers, "body_base64": base64::engine::general_purpose::STANDARD.encode(&data), "size": data.len()});
    }
    data.truncate(cap as usize);
    let text = String::from_utf8_lossy(&data).to_string();
    let json_body = serde_json::from_str::<Value>(&text).ok();
    json!({"status": status, "headers": headers, "body": text, "json": json_body})
}

/// Capabilities that control the whole site: granting them needs the "site" permission too.
const POWERFUL_CAPS: &[&str] = &[
    "manage_options",
    "edit_users",
    "create_users",
    "delete_users",
    "promote_users",
    "remove_users",
    "list_users",
    "install_plugins",
    "activate_plugins",
    "edit_plugins",
    "delete_plugins",
    "update_plugins",
    "install_themes",
    "switch_themes",
    "edit_themes",
    "delete_themes",
    "update_themes",
    "edit_theme_options",
    "update_core",
    "unfiltered_html",
    "unfiltered_upload",
    "import",
    "export",
    "edit_files",
    "manage_network",
];

/// Whether a role holds a site-wide capability (administrator, or one a plugin built like it).
pub fn role_is_powerful(app: &App, role: &str) -> bool {
    role == "administrator" || app.roles()[role]["capabilities"].as_object().is_some_and(|m| m.iter().any(|(k, v)| POWERFUL_CAPS.contains(&k.as_str()) && crate::util::truthy(v)))
}

/// Whether a user holds a site-wide capability.
pub fn user_is_powerful(app: &App, uid: i64) -> bool {
    app.user_caps(uid).iter().any(|c| POWERFUL_CAPS.contains(&c.as_str()))
}

/// Roles and capabilities (shop manager, customer, member…). Changing them needs the "users"
/// permission; granting site-wide capabilities, "site" too. The core's roles can't be removed and
/// a plugin removes only roles it added; the administrator role can only gain capabilities.
fn roles_op(app: &App, slug: &str, perms: &Option<Vec<String>>, op: &Value) -> Value {
    let name = op["op"].as_str().unwrap_or("");
    let key = format!("{}user_roles", app.db.prefix);
    let mut roles = app.roles();
    if name == "get_roles" {
        return json!({"value": roles});
    }
    let role = op["role"].as_str().unwrap_or("").trim().to_ascii_lowercase();
    if name == "get_role" {
        return json!({"value": roles.get(&role).cloned()});
    }
    if !permissions::has(perms, "users") {
        return json!({"error": permissions::denied(slug, "users", "change roles and capabilities")});
    }
    let valid = |s: &str| !s.is_empty() && s.len() <= 60 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !valid(&role) {
        return json!({"error": "Role names are letters, digits, _ and -."});
    }
    let powerful = |caps: &[String]| caps.iter().find(|c| POWERFUL_CAPS.contains(&c.as_str())).cloned();
    let caps_of = |v: &Value| -> Vec<String> {
        match v {
            Value::Object(m) => m.iter().filter(|(_, g)| crate::util::truthy(g)).map(|(k, _)| k.clone()).collect(),
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            Value::String(s) => vec![s.clone()],
            _ => vec![],
        }
    };
    let core = ["administrator", "editor", "author", "contributor", "subscriber"];
    match name {
        "add_role" => {
            if roles.get(&role).is_some() {
                return json!({"ok": false, "error": format!("The role “{role}” already exists.")});
            }
            let caps = caps_of(&op["capabilities"]);
            if let Some(c) = powerful(&caps).filter(|_| !permissions::has(perms, "site")) {
                return json!({"error": permissions::denied(slug, "site", &format!("give a role the “{c}” capability"))});
            }
            if !caps.iter().all(|c| valid(c)) {
                return json!({"error": "Capability names are letters, digits, _ and -."});
            }
            let display = op["name"].as_str().unwrap_or(&role).chars().take(60).collect::<String>();
            roles[&role] = json!({"name": crate::util::strip_tags(&display), "capabilities": caps.iter().map(|c| (c.clone(), json!(true))).collect::<serde_json::Map<_, _>>(), "rp_plugin": slug});
        }
        "remove_role" => {
            if core.contains(&role.as_str()) {
                return json!({"error": "The core's roles can't be removed."});
            }
            match roles.get(&role) {
                Some(r) if r["rp_plugin"] == slug => {
                    roles.as_object_mut().map(|o| o.remove(&role));
                }
                Some(_) => return json!({"error": format!("The role “{role}” was added by someone else.")}),
                None => return json!({"ok": true}),
            }
        }
        "add_cap" | "remove_cap" => {
            let cap = op["cap"].as_str().unwrap_or("");
            if !valid(cap) {
                return json!({"error": "Capability names are letters, digits, _ and -."});
            }
            if roles.get(&role).is_none() {
                return json!({"error": format!("No role “{role}”.")});
            }
            let grant = name == "add_cap" && op["grant"] != false;
            if grant && POWERFUL_CAPS.contains(&cap) && !permissions::has(perms, "site") {
                return json!({"error": permissions::denied(slug, "site", &format!("give a role the “{cap}” capability"))});
            }
            if !grant && role == "administrator" {
                return json!({"error": "The administrator role can only gain capabilities."});
            }
            if !grant && core.contains(&role.as_str()) && !permissions::has(perms, "site") {
                return json!({"error": permissions::denied(slug, "site", "take capabilities from the core's roles")});
            }
            if grant {
                roles[&role]["capabilities"][cap] = json!(true);
            } else if let Some(m) = roles[&role]["capabilities"].as_object_mut() {
                m.remove(cap);
            }
        }
        "set_user_role" => {
            let uid = op["user_id"].as_i64().unwrap_or(0);
            if roles.get(&role).is_none() {
                return json!({"error": format!("No role “{role}”.")});
            }
            if role == "administrator" || (app.user_roles(uid).iter().any(|r| r == "administrator")) {
                return json!({"error": "Plugins can't make or change administrators."});
            }
            let role_caps = caps_of(&roles[&role]["capabilities"]);
            if powerful(&role_caps).is_some() && !permissions::has(perms, "site") {
                return json!({"error": permissions::denied(slug, "site", &format!("give a user the role “{role}”"))});
            }
            if app.get_user(uid).is_none() {
                return json!({"error": format!("No user {uid}.")});
            }
            app.set_user_role(uid, &role);
            return json!({"ok": true});
        }
        _ => {}
    }
    app.update_option_json(&key, &roles);
    json!({"ok": true})
}

/// User, term and comment meta for plugins. Keys named after the plugin (`<slug>_…`,
/// `_<slug>_…`) need no permission; others need users / content:read / content:write. Sensitive
/// keys (roles, user level, sessions, application passwords, the core's own) are never reachable.
fn other_meta_op(app: &App, slug: &str, perms: &Option<Vec<String>>, op: &Value) -> Value {
    let name = op["op"].as_str().unwrap_or("");
    let (verb, kind) = name.split_once('_').map(|(v, rest)| (v, rest.trim_end_matches("_meta"))).unwrap_or(("get", "user"));
    let write = verb != "get";
    let key = op["key"].as_str().unwrap_or("");
    let id_field = match kind {
        "user" => "user_id",
        "term" => "term_id",
        _ => "comment_id",
    };
    let id = op[id_field].as_i64().or_else(|| op[id_field].as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
    let prefix = &app.db.prefix;
    let sensitive = |k: &str| {
        let l = k.to_ascii_lowercase();
        l.starts_with(prefix.as_str())
            || l.starts_with("wp_")
            || l.starts_with("rp_")
            || l.starts_with("_wp_")
            || l.starts_with("_rp_")
            || l.contains("capabilities")
            || l.contains("user_level")
            || l.contains("session_tokens")
            || l.contains("application_password")
            || l.contains("password")
            || l == "use_ssl"
            || l == "rich_editing"
    };
    if key.is_empty() && !write {
        // Everything readable (with the permission), minus the sensitive keys.
    } else if key.is_empty() || key.len() > 190 || sensitive(key) {
        return json!({"error": format!("“{key}” can't be used by plugins.")});
    }
    let own = !key.is_empty() && permissions::own_option(slug, key.trim_start_matches('_'));
    let need = match (kind, write) {
        ("user", _) => "users",
        (_, false) => "content:read",
        (_, true) => "content:write",
    };
    let uid = crate::app::current_user_id();
    // Plugins may keep their own data on the signed-in visitor's own account (a customer's
    // address); anyone else's needs the permission.
    let self_service = kind == "user" && uid > 0 && id == uid;
    if !(own && (kind != "user" || self_service || permissions::has(perms, need))) && !permissions::has(perms, need) {
        return json!({"error": permissions::denied(slug, need, &format!("{} the {kind} meta “{key}”", if write { "change" } else { "read" }))});
    }
    let exists = match kind {
        "user" => app.get_user(id).is_some(),
        "term" => app.get_term(id).is_some(),
        _ => app.get_comment(id).is_some(),
    };
    if !exists {
        return json!({"error": format!("No {kind} {id}.")});
    }
    let mt = match kind {
        "user" => crate::db::MetaType::User,
        "term" => crate::db::MetaType::Term,
        _ => crate::db::MetaType::Comment,
    };
    if let Some(out) = meta_multi(app, mt, verb, id, key, op, &|k: &str| !sensitive(k)) {
        if verb != "get" && kind != "user" {
            crate::pagecache::content_changed_by(&format!("{kind} meta {key}"));
        }
        return out;
    }
    match verb {
        "get" if key.is_empty() => {
            let all: serde_json::Map<String, Value> = app.db.get_all_meta(mt, id).into_iter().filter(|(k, _)| !sensitive(k)).map(|(k, v)| (k, json!(v))).collect();
            json!({"value": all})
        }
        "get" => json!({"value": app.db.get_meta(mt, id, key)}),
        "update" => {
            let v = match &op["value"] {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            if v.len() > 1 << 20 {
                return json!({"error": "Meta values are at most 1 MB."});
            }
            app.db.update_meta(mt, id, key, &v);
            if kind != "user" {
                crate::pagecache::content_changed_by(&format!("{kind} meta {key}"));
            }
            json!({"ok": true})
        }
        _ => {
            app.db.delete_meta(mt, id, key);
            json!({"ok": true})
        }
    }
}

pub fn host_op(app: &App, slug: &str, op: &Value) -> Value {
    // A plugin that keeps re-triggering hooks through host calls would nest calls (each a new
    // plugin instance) until the stack runs out; stop it well before that.
    thread_local! { static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
    struct Nest;
    impl Drop for Nest {
        fn drop(&mut self) {
            DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        }
    }
    if DEPTH.with(|d| d.get()) >= 8 {
        return json!({"error": "Host calls are nested too deeply (a hook keeps triggering itself)."});
    }
    DEPTH.with(|d| d.set(d.get() + 1));
    let _nest = Nest;
    host_op_inner(app, slug, op)
}

fn host_op_inner(app: &App, slug: &str, op: &Value) -> Value {
    let name = op["op"].as_str().unwrap_or("");
    // Option names and meta keys: one plain spelling per row (permissions::plain_name).
    if name.ends_with("_meta") && !op["key"].as_str().is_none_or(permissions::plain_name) {
        return json!({"error": "Meta keys are printable ASCII without leading or trailing spaces."});
    }
    let perms = app.plugins.find(app, slug).map(|p| p.manifest.permissions).unwrap_or(Some(vec![]));
    match name {
        // Nonces for the plugin's own forms and AJAX (wp_create_nonce / wp_verify_nonce), always
        // namespaced to the plugin: it can't make the core's nonces or another plugin's.
        "redirect" => crate::visitor::redirect_op(app, op),
        // Secure random bytes (hex) from the operating system, for tokens, keys and passwords:
        // the sandbox's crypto.getRandomValues and the SDKs' randomBytes / randomToken use it.
        // The plugin's translations into this request's language (its own text domain unless
        // another is named): {"locale", "rtl", "messages": {English: translation}}.
        "translations" => {
            let domain = op["domain"].as_str().filter(|d| !d.is_empty() && d.len() <= 100).unwrap_or(slug);
            let locale = crate::i18n::current(app);
            json!({"locale": locale, "rtl": crate::i18n::is_rtl(&locale), "messages": crate::i18n::dict(app, domain, &locale).to_json()})
        }
        "random_bytes" => {
            let n = op["n"].as_u64().unwrap_or(16);
            if n > 65_536 {
                return json!({"error": "At most 65536 random bytes per call."});
            }
            let mut buf = vec![0u8; n as usize];
            rand::Rng::fill_bytes(&mut rand::rng(), &mut buf);
            json!(buf.iter().map(|b| format!("{b:02x}")).collect::<String>())
        }
        // Webhook signatures (payment providers): {"op": "hmac", "alg": "sha256"|"sha512", "key",
        // "key_encoding": "utf8"|"hex"|"base64", "data", "output": "hex"|"base64"}; {"op": "hash",
        // "alg", "data", "output"}; {"op": "equal", "a", "b"}: compared in constant time.
        // `data_base64` for binary data; `"upload": "2026/12/photo.jpg"` hashes a file from the
        // uploads folder (the "uploads" permission), read in pieces (an S3 payload hash).
        "hash" if op["upload"].is_string() => match upload_file(app, slug, &perms, op["upload"].as_str().unwrap_or("")) {
            Ok(path) => hash_file(&path, op),
            Err(e) => json!({"error": e}),
        },
        "hmac" | "hash" | "equal" => crypto_op(op),
        "upload_get" | "upload_info" => upload_op(app, slug, &perms, op),
        // An image in the media library saved as WebP: `{"op": "image_convert", "id", "format":
        // "webp", "quality": 1-100, "keep_original": bool}` (the owner's Settings › Media choices
        // when left out). Links in posts and post meta follow; the old files are deleted.
        "image_convert" => {
            if !permissions::has(&perms, "content:write") {
                return json!({"error": permissions::denied(slug, "content:write", "convert images")});
            }
            if op["format"].as_str().is_some_and(|f| f != "webp") {
                return json!({"error": "Images are converted to WebP only."});
            }
            let id = op["id"].as_i64().unwrap_or(0);
            // Acting for a signed-in user: only an image that user may edit.
            if crate::app::current_user_id() > 0 && !app.current_user_can_for("edit_post", id) {
                return json!({"error": "Sorry, you are not allowed to edit this image."});
            }
            match crate::webp::convert(app, id, op["quality"].as_f64().map(|q| q as f32), op["keep_original"].as_bool()) {
                Ok(v) => v,
                Err(e) => json!({"error": e}),
            }
        }
        // The core's HTML sanitizer, the one post content goes through: `{"op": "kses", "html",
        // "mode": "post" | "form" | "title"}`. Builders clean what editors without
        // unfiltered_html type into text and HTML widgets.
        "kses" => {
            let html = op["html"].as_str().unwrap_or("");
            if html.len() > 4 << 20 {
                return json!({"error": "At most 4 MB of HTML per call."});
            }
            let out = match op["mode"].as_str().unwrap_or("post") {
                "form" => crate::util::kses_form(html),
                "title" => crate::util::kses_title(html),
                _ => crate::util::kses(html),
            };
            json!({"value": out})
        }
        // $wpdb for ported WordPress code: checked SQL on the plugin's tables (see wpdb.rs).
        "wpdb" => crate::wpdb::op(app, slug, &perms, op),
        // WP_Query: {"op": "query_posts", "args": {post_type, post_status, meta_query, tax_query,
        // orderby, posts_per_page, paged…}, "meta_keys": [...], "fields": "ids", "content": false}.
        "query_posts" => {
            let mut q = match crate::query::from_wp_args(app, &op["args"]) {
                Ok(q) => q,
                Err(e) => return json!({"error": format!("WP_Query: {e}")}),
            };
            let reader = permissions::has(&perms, "content:read");
            let public_type = |t: &str| app.registry.read().post_type(t).is_some_and(|x| x.public);
            if q.post_type.iter().any(|t| t == "any") {
                q.post_type = app.registry.read().post_types.iter().filter(|t| t.name != "attachment" && (reader || t.public)).map(|t| t.name.clone()).collect();
            }
            // Empty lists mean "no filter" to the query: never public-only.
            let only_public = !q.status.is_empty() && q.status.iter().all(|s| s == "publish") && !q.post_type.is_empty() && q.post_type.iter().all(|t| public_type(t));
            if !only_public && !reader {
                return json!({"error": permissions::denied(slug, "content:read", "query drafts, private posts or content types that aren't public")});
            }
            let own_prefix = format!("_{}_", slug.replace('-', "_"));
            let meta_keys: Vec<String> = op["meta_keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k.as_str().map(String::from))
                .filter(|k| permissions::plain_name(k))
                .filter(|k| !k.starts_with('_') || k.starts_with(&own_prefix) || reader)
                .filter(|k| !crate::fields::reserved_key(k) || reader)
                .take(50)
                .collect();
            let (posts, total) = app.query_posts(&q);
            let per = q.per_page.max(1);
            let list: Vec<Value> = if op["fields"] == "ids" {
                posts.iter().map(|p| json!(p.id)).collect()
            } else {
                posts.iter().map(|p| crate::query::post_json(app, p, &meta_keys, op["content"] == true && (reader || p.status == "publish"))).collect()
            };
            json!({"posts": list, "found_posts": total, "max_num_pages": (total + per - 1) / per})
        }
        // wp_logout_url(): a sign-out link for the visitor of this request (with the core's
        // log-out nonce, so there's no "Do you really want to log out?"), then on to `redirect_to`
        // on this site.
        "logout_url" => json!({"url": crate::login::logout_url_for(app, crate::visitor::session_of(op["request"].as_str()).filter(|s| s.0 > 0), op["redirect_to"].as_str().unwrap_or(""))}),
        "logout_user" => crate::visitor::logout_op(app, slug, &perms, op),
        "nonce_create" | "nonce_verify" => {
            let action = op["action"].as_str().unwrap_or("-1");
            if action.len() > 200 {
                return json!({"error": "Nonce actions are at most 200 characters."});
            }
            let Some((uid, token)) = crate::visitor::session_of(op["request"].as_str()) else {
                return json!({"error": "Nonces belong to a visitor's request; there is none here (scheduled tasks and the command line have none)."});
            };
            let scoped = format!("plugin:{slug}:{action}");
            if name == "nonce_create" {
                json!({"nonce": app.create_nonce(&scoped, uid, &token)})
            } else {
                let n = op["nonce"].as_str().unwrap_or("");
                json!({"valid": app.verify_nonce(n, &scoped, uid, &token)})
            }
        }
        "get_option" => {
            let n = op["name"].as_str().unwrap_or("");
            if !permissions::option_allowed(&perms, slug, n, false) {
                return json!({"error": permissions::denied(slug, "options", &format!("read the option “{n}”"))});
            }
            json!({"value": app.option(n)})
        }
        "update_option" => {
            let n = op["name"].as_str().unwrap_or("");
            if !permissions::option_allowed(&perms, slug, n, true) {
                return json!({"error": permissions::denied(slug, "options", &format!("change the option “{n}”"))});
            }
            let v = match &op["value"] {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            app.update_option(n, &v);
            json!({"ok": true})
        }
        "delete_option" => {
            let n = op["name"].as_str().unwrap_or("");
            if !permissions::option_allowed(&perms, slug, n, true) {
                return json!({"error": permissions::denied(slug, "options", &format!("delete the option “{n}”"))});
            }
            app.delete_option(n);
            json!({"ok": true})
        }
        "mail" => {
            if !permissions::has(&perms, "mail") {
                return json!({"ok": false, "error": permissions::denied(slug, "mail", "send email")});
            }
            let to = op["to"].as_str().unwrap_or("");
            let (cc, bcc) = (op["cc"].as_str().unwrap_or(""), op["bcc"].as_str().unwrap_or(""));
            if [to, cc, bcc].iter().flat_map(|l| l.split(',')).filter(|a| !a.trim().is_empty()).count() > 20 {
                return json!({"ok": false, "error": "At most 20 recipients per message."});
            }
            // Attachments: the plugin's own private files (invoices), checked now and read when sent.
            let mut attachments = Vec::new();
            for a in op["attachments"].as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter().take(10) {
                let path = a.as_str().unwrap_or("");
                if let Err(e) = crate::plugins::files::attachment(app, slug, path) {
                    return json!({"ok": false, "error": e});
                }
                attachments.push((slug.to_string(), path.to_string()));
            }
            crate::mail::queue_mail(
                app,
                crate::mail::Mail {
                    to: to.into(),
                    subject: op["subject"].as_str().unwrap_or("").into(),
                    text: op["message"].as_str().unwrap_or("").into(),
                    html: op["html"].as_str().filter(|h| !h.is_empty()).map(String::from),
                    reply_to: op["reply_to"].as_str().map(String::from),
                    cc: cc.into(),
                    bcc: bcc.into(),
                    attachments,
                },
            );
            json!({"ok": true})
        }
        // Scheduled events: a plugin manages its own hooks (named after it); other plugins' and the
        // core's need the "site" permission.
        "cron_schedule" | "cron_unschedule" | "cron_clear" if !permissions::own_hook(slug, op["hook"].as_str().unwrap_or("")) && !permissions::has(&perms, "site") => {
            json!({"ok": false, "error": permissions::denied(slug, "site", &format!("schedule or clear the hook “{}” (plugins manage hooks named after themselves)", op["hook"].as_str().unwrap_or("")))})
        }
        "cron_schedule" => {
            let hook = op["hook"].as_str().unwrap_or("");
            let ts = op["timestamp"].as_i64().unwrap_or_else(crate::cron::now);
            let args = op.get("args").cloned().filter(|a| a.is_array()).unwrap_or(json!([]));
            if crate::cron::list(app).len() > 2000 {
                return json!({"error": "Too many scheduled events."});
            }
            let r = match op["recurrence"].as_str().filter(|r| !r.is_empty()) {
                Some(rec) => crate::cron::schedule_event(app, ts, rec, hook, &args),
                None => crate::cron::schedule_single(app, ts, hook, &args),
            };
            match r {
                Ok(()) => json!({"ok": true}),
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        "cron_next" => json!({"value": crate::cron::next_scheduled(app, op["hook"].as_str().unwrap_or(""), &op.get("args").cloned().filter(|a| a.is_array()).unwrap_or(json!([])))}),
        "cron_unschedule" => {
            json!({"ok": crate::cron::unschedule(app, op["timestamp"].as_i64().unwrap_or(0), op["hook"].as_str().unwrap_or(""), &op.get("args").cloned().filter(|a| a.is_array()).unwrap_or(json!([])))})
        }
        "cron_clear" => json!({"value": crate::cron::clear_hook(app, op["hook"].as_str().unwrap_or(""), &op.get("args").cloned().unwrap_or(Value::Null))}),
        "cron_schedules" => json!({"value": crate::cron::schedules(app)}),
        // Plugins write to the central log under their own name: level error, warning or info.
        "log" => {
            let level = match op["level"].as_str().unwrap_or("info").to_ascii_lowercase().as_str() {
                "error" | "critical" | "fatal" => crate::logs::Level::Error,
                "warning" | "warn" | "notice" => crate::logs::Level::Warning,
                _ => crate::logs::Level::Info,
            };
            crate::logs::write(level, &format!("plugin:{slug}"), op["message"].as_str().unwrap_or(""));
            json!({"ok": true})
        }
        // The plugin's own tables (declared columns, bound values; no SQL from plugins).
        n if n.starts_with("db_") => crate::dbtools::plugin_op(app, slug, op),
        "get_post_meta" | "update_post_meta" | "delete_post_meta" | "add_post_meta" => post_meta_op(app, slug, &perms, op),
        // The theme's colours and fonts as CSS variables (public: they are in its stylesheet).
        "design_tokens" => crate::themes::design_tokens(app),
        // The plugin's own template as HTML, overridable by the theme (wc_get_template_html).
        "render_template" => match crate::themes::render_plugin_template(app, slug, op["name"].as_str().unwrap_or(""), op.get("context").unwrap_or(&Value::Null)) {
            Ok(html) => json!({"html": html}),
            Err(e) => json!({"error": e}),
        },
        "revisions" | "restore_revision" => {
            let write = name == "restore_revision";
            let perm = if write { "content:write" } else { "content:read" };
            if !permissions::has(&perms, perm) {
                return json!({"error": permissions::denied(slug, perm, if write { "restore revisions" } else { "list revisions" })});
            }
            let id = op["id"].as_i64().unwrap_or(0);
            let parent = if write { app.get_post(id).filter(|r| r.post_type == "revision").map(|r| r.parent).unwrap_or(0) } else { id };
            if parent <= 0 || app.get_post(parent).is_none() {
                return json!({"error": if write { "No such revision." } else { "No such post." }});
            }
            if crate::app::current_user_id() > 0 && !app.current_user_can_for("edit_post", parent) {
                return json!({"error": "The current user can't edit this post."});
            }
            if write {
                match app.restore_revision(id) {
                    Ok(post_id) => json!({"post_id": post_id}),
                    Err(e) => json!({"error": e}),
                }
            } else {
                json!({"revisions": app.revisions(parent).iter().rev().map(|r| json!({"id": r.id, "author": r.author, "date": r.date, "title": r.title, "content": r.content, "excerpt": r.excerpt})).collect::<Vec<_>>()})
            }
        }
        "http" => http_op(app, slug, &perms, op),
        "get_user_meta"
        | "update_user_meta"
        | "delete_user_meta"
        | "add_user_meta"
        | "get_term_meta"
        | "update_term_meta"
        | "delete_term_meta"
        | "add_term_meta"
        | "get_comment_meta"
        | "update_comment_meta"
        | "delete_comment_meta"
        | "add_comment_meta" => other_meta_op(app, slug, &perms, op),
        "set_cookie" => crate::visitor::set_cookie_op(slug, op),
        // `{"op": "refresh_registrations"}`: describe the plugin again after this call (new
        // attribute taxonomies from a saved setting). At most once per 10 seconds per plugin.
        "refresh_registrations" => {
            // slug → (last refresh, one already waiting for the window to pass).
            static LAST: std::sync::LazyLock<parking_lot::Mutex<HashMap<String, (std::time::Instant, bool)>>> = std::sync::LazyLock::new(Default::default);
            const WINDOW: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 1 } else { 10 });
            // A process that ends with the request (CGI) reads the registrations fresh next time.
            let _ = std::fs::remove_file(describe_cache_path(app, slug));
            crate::cgi::bump_state(app);
            let Some(a) = crate::ai::app_ref() else { return json!({"ok": true}) };
            let wait = {
                let mut last = LAST.lock();
                match last.get(slug).copied() {
                    // One refresh already waiting covers this change too.
                    Some((_, true)) => return json!({"ok": true, "scheduled": true}),
                    Some((t, false)) if t.elapsed() < WINDOW => {
                        last.insert(slug.to_string(), (t, true));
                        WINDOW - t.elapsed()
                    }
                    _ => {
                        last.insert(slug.to_string(), (std::time::Instant::now(), false));
                        std::time::Duration::ZERO
                    }
                }
            };
            let slug = slug.to_string();
            // After the plugin's current call: a plugin program answers one call at a time.
            std::thread::spawn(move || {
                std::thread::sleep(wait + std::time::Duration::from_millis(50));
                if !wait.is_zero() {
                    LAST.lock().insert(slug.clone(), (std::time::Instant::now(), false));
                }
                if let Err(e) = a.plugins.refresh(&a, &slug) {
                    crate::logs::warning(&format!("plugin:{slug}"), &format!("refreshing registrations failed: {e}"));
                }
            });
            json!({"ok": true})
        }
        "login_user" => crate::visitor::login_op(app, slug, &perms, op),
        "add_role" | "remove_role" | "add_cap" | "remove_cap" | "get_role" | "get_roles" | "set_user_role" => roles_op(app, slug, &perms, op),
        "user_can" => {
            let uid = op["user_id"].as_i64().unwrap_or(0);
            let obj = op["object_id"].as_i64().filter(|o| *o > 0);
            json!({"value": uid > 0 && app.user_can(uid, op["cap"].as_str().unwrap_or(""), obj)})
        }
        // Background jobs with retries (see queue.rs).
        "queue_push" | "queue_cancel" => crate::queue::plugin_op(app, slug, op),
        // The plugin's private files (rp-content/plugin-files/<slug>/, never served directly).
        n if n.starts_with("file_") || n.starts_with("public_file_") => files::plugin_op(app, slug, op),
        // Realtime: {app (id), channel, event, data}. Only the plugin's own channels
        // (`<slug>-…`, `private-<slug>-…`, `presence-<slug>-…`) on an app the owner created.
        "realtime_publish" => {
            let channel = op["channel"].as_str().unwrap_or("");
            let base = channel.trim_start_matches("private-").trim_start_matches("presence-");
            // A plugin whose slug extends this one's ("shop-orders" vs "shop") owns those names.
            let longer_owner = app.plugins.discover(app).iter().any(|p| p.slug != slug && p.slug.starts_with(&format!("{slug}-")) && (base == p.slug || base.starts_with(&format!("{}-", p.slug))));
            if !(base.starts_with(&format!("{slug}-")) || base == slug) || longer_owner || !crate::realtime::valid_channel(channel) {
                return json!({"error": format!("Publish on the plugin's own channels: “{slug}-…”, “private-{slug}-…” or “presence-{slug}-…”.")});
            }
            let event = op["event"].as_str().unwrap_or("");
            if event.is_empty() || event.len() > 200 || event.starts_with("pusher") {
                return json!({"error": "Give an event name (not starting with pusher)."});
            }
            let Some(a) = crate::realtime::find_by_id(app, op["app"].as_str().unwrap_or("")).or_else(|| crate::realtime::apps(app).into_iter().next()) else {
                return json!({"error": "No realtime app yet: the owner creates one under Settings › Realtime."});
            };
            match crate::realtime::publish_api(&a, &json!({"name": event, "channel": channel, "data": op["data"]})) {
                Ok(_) => json!({"ok": true, "app": a.id, "key": a.key}),
                Err(e) => json!({"error": e}),
            }
        }
        // A notification for the site's administrators (bell in the admin bar), from this plugin.
        "notify" => {
            let title = op["title"].as_str().unwrap_or("").trim();
            if title.is_empty() {
                return json!({"error": "Give the notification a title."});
            }
            let url = op["url"].as_str().map(crate::util::esc_url_raw).filter(|u| u.starts_with('/') || u.starts_with(&app.home_url("/"))).unwrap_or_default();
            let url = if url.starts_with('/') { app.home_url(&url) } else { url };
            let name = app.plugins.find(app, slug).map(|p| p.manifest.name).unwrap_or_else(|| slug.to_string());
            let group = format!("plugin-{slug}-{}", op["group"].as_str().unwrap_or(""));
            crate::notify::push_admins(app, "plugin", &format!("{name}: {title}"), op["body"].as_str().unwrap_or(""), &url, if op["group"].is_string() { &group } else { "" });
            json!({"ok": true})
        }
        // The object cache (shared through Redis/Valkey/Memcached when configured).
        n if n.starts_with("cache_") || n == "rate_limit" => crate::cache::plugin_op(slug, op),
        // Hooks across packages: the caller runs its own callbacks; these run everyone else's
        // (other plugins and the core). `include_self: true` runs the caller's too.
        "apply_filters" | "do_action" => {
            let hook = op["hook"].as_str().unwrap_or("");
            if hook.is_empty() || hook.len() > 200 {
                return json!({"error": "Give a hook name."});
            }
            if let Err(e) = may_fire(app, slug, hook, name == "do_action") {
                return json!({"error": e});
            }
            // Plugins firing hooks back and forth (each call arrives on another thread) stop once
            // one plugin has 16 such calls running at once, instead of filling every worker.
            static IN_FLIGHT: std::sync::LazyLock<parking_lot::Mutex<HashMap<String, u32>>> = std::sync::LazyLock::new(Default::default);
            struct Running(String);
            impl Drop for Running {
                fn drop(&mut self) {
                    let mut m = IN_FLIGHT.lock();
                    if let Some(n) = m.get_mut(&self.0) {
                        *n -= 1;
                        if *n == 0 {
                            m.remove(&self.0);
                        }
                    }
                }
            }
            {
                let mut m = IN_FLIGHT.lock();
                let n = m.entry(slug.to_string()).or_insert(0);
                if *n >= 16 {
                    return json!({"error": format!("{slug} already has 16 hooks running through other packages (plugins calling each other in a loop?); stopped.")});
                }
                *n += 1;
            }
            let _running = Running(slug.to_string());
            let skip = (op["include_self"] != true).then_some(slug);
            let args = op["args"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
            // Listeners run as the visitor whose request this is (never as the administrator plugin
            // tokens act as), and are told which plugin fired the hook.
            let uid = crate::visitor::session_of(op["request"].as_str()).map(|(u, _)| u).unwrap_or(0);
            let prev = ctx();
            crate::app::set_ctx(crate::app::RequestCtx { user_id: uid, plugin: None, ..prev.clone() });
            let prev_fired = FIRED_BY.with(|f| f.replace(Some(slug.to_string())));
            let out = if name == "apply_filters" {
                json!({"value": hooks::apply_filters_except(app, hook, op["value"].clone(), args, skip)})
            } else {
                json!({"output": hooks::do_action_except(app, hook, args, skip)})
            };
            FIRED_BY.with(|f| *f.borrow_mut() = prev_fired);
            crate::app::set_ctx(prev);
            out
        }
        // Is another plugin there (and which version)? For optional integrations.
        "plugin_active" => {
            let other = op["slug"].as_str().unwrap_or("").to_ascii_lowercase();
            let version = app.plugins.find(app, &other).map(|p| p.manifest.version);
            json!({"active": app.plugins.is_active(&other), "installed": version.is_some(), "version": version.unwrap_or_default()})
        }
        "rest" => {
            let method = op["method"].as_str().unwrap_or("GET");
            let path = op["path"].as_str().unwrap_or("/");
            if let Some(need) = permissions::rest_needs(slug, method, path) {
                if !permissions::has(&perms, need) {
                    return json!({"status": 403, "data": {"code": "rest_plugin_permission", "message": permissions::denied(slug, need, &format!("{method} {path}"))}});
                }
            }
            let body = op.get("body").cloned().unwrap_or(Value::Null);
            let prev = ctx();
            let mut c = prev.clone();
            c.plugin = Some(slug.to_string());
            if c.user_id <= 0 {
                c.user_id = crate::rest::plugin_acting_user(app);
            }
            crate::app::set_ctx(c);
            let (status, data, _) = crate::rest::internal_request(app, method, path, body);
            crate::app::set_ctx(prev);
            json!({"status": status, "data": data})
        }
        _ => json!({"error": format!("unknown host operation “{name}”")}),
    }
}

// ------------------------------------------------------------------ bundled files

macro_rules! bundle {
    ($($path:literal),* $(,)?) => { &[$(($path, include_str!(concat!("../../bundled/", $path)))),*] };
}

/// Example plugins shipped with the core, written on install.
const BUNDLED_PLUGINS: &[(&str, &str)] = bundle!(
    "plugins/hello-php/hello-php.php",
    "plugins/wasm-hello/plugin.json",
    "plugins/wasm-hello/plugin.wat",
    "plugins/node-word-stats/plugin.json",
    "plugins/node-word-stats/server.js",
    "plugins/simple-books/simple-books.php",
);

/// SDKs plugin authors include (the PHP one is prepended to PHP plugins automatically).
const BUNDLED_SDK: &[(&str, &str)] = bundle!(
    "sdk/php/wp-plugin.php",
    // Loaded by wp-plugin.php in this order (sdk_files_are_all_bundled checks both lists).
    "sdk/php/rp/constants.php",
    "sdk/php/rp/request.php",
    "sdk/php/rp/host.php",
    "sdk/php/rp/hooks.php",
    "sdk/php/rp/conditionals.php",
    "sdk/php/rp/plugin.php",
    "sdk/php/rp/registrations.php",
    "sdk/php/rp/meta.php",
    "sdk/php/rp/options.php",
    "sdk/php/rp/db.php",
    "sdk/php/rp/posts.php",
    "sdk/php/rp/template-tags.php",
    "sdk/php/rp/media.php",
    "sdk/php/rp/terms.php",
    "sdk/php/rp/users.php",
    "sdk/php/rp/comments.php",
    "sdk/php/rp/auth.php",
    "sdk/php/rp/urls.php",
    "sdk/php/rp/paths.php",
    "sdk/php/rp/formatting.php",
    "sdk/php/rp/i18n.php",
    "sdk/php/rp/http.php",
    "sdk/php/rp/assets.php",
    "sdk/php/rp/admin.php",
    "sdk/php/rp/settings.php",
    "sdk/php/rp/widgets.php",
    "sdk/php/rp/rewrite.php",
    "sdk/php/rp/jobs.php",
    "sdk/php/rp/messages.php",
    "sdk/php/rp/files.php",
    "sdk/php/rp/rest.php",
    "sdk/php/rp/responses.php",
    "sdk/php/rp/pluggable.php",
    "sdk/php/rp/dispatch.php",
    "sdk/php/wp-admin/includes/upgrade.php",
    "sdk/php/wp-admin/includes/plugin.php",
    "sdk/php/wp-admin/includes/file.php",
    "sdk/php/wp-admin/includes/media.php",
    "sdk/php/wp-admin/includes/image.php",
    "sdk/php/wp-admin/includes/template.php",
    "sdk/php/wp-includes/pluggable.php",
    "sdk/php/wp-includes/class-wp-error.php",
    "sdk/js/wp-plugin.js",
    "sdk/python/wp_plugin.py",
    "sdk/rust/Cargo.toml",
    "sdk/rust/src/lib.rs",
    "sdk/PROTOCOL.md",
    "sdk/DESIGN.md",
);

/// The PHP SDK as one text, in the order PHP loads it (for agents reading the source).
pub fn php_sdk_source() -> String {
    BUNDLED_SDK
        .iter()
        .filter(|(p, _)| *p == "sdk/php/wp-plugin.php" || p.starts_with("sdk/php/rp/"))
        .map(|(p, t)| format!("// ==== {}\n{t}", p.trim_start_matches("sdk/php/")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `slug` is one of the example plugins shipped with the core.
pub fn is_bundled_plugin(slug: &str) -> bool {
    BUNDLED_PLUGINS.iter().any(|(p, _)| p.strip_prefix("plugins/").and_then(|r| r.split('/').next()) == Some(slug))
}

pub fn write_bundled_plugins(app: &App) {
    for (path, text) in BUNDLED_PLUGINS {
        let dest = app.cfg.content_path().join(path);
        if !dest.exists() {
            if let Some(d) = dest.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(dest, text);
        }
    }
}

/// The SDK is refreshed on every start so it always matches the running core.
/// What a plugin's registrations depend on: its files (names, sizes, times), the SDK and this
/// version of RustPress.
/// The hash of a file, read in pieces (an uploaded file can be large): `alg` and `output` as for
/// the `hash` operation.
fn hash_file(path: &std::path::Path, op: &Value) -> Value {
    use std::io::Read as _;
    fn run<D: sha2::Digest>(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(path)?;
        let mut d = D::new();
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                return Ok(d.finalize().to_vec());
            }
            d.update(&buf[..n]);
        }
    }
    let out = match op["alg"].as_str().unwrap_or("sha256") {
        "sha256" => run::<sha2::Sha256>(path),
        "sha512" => run::<sha2::Sha512>(path),
        _ => return json!({"error": "alg: sha256 or sha512"}),
    };
    match out {
        Ok(v) => crypto_output(&v, op),
        Err(e) => json!({"error": format!("Reading the file failed: {e}")}),
    }
}

/// HMAC, hashes and a constant-time compare for plugins (the sandbox has no crypto module).
fn crypto_op(op: &Value) -> Value {
    use base64::Engine as _;
    use sha2::Digest as _;
    let text = |k: &str| op[k].as_str().unwrap_or("");
    if text("op") == "equal" {
        let (a, b) = (text("a").as_bytes(), text("b").as_bytes());
        // Every byte is compared whatever differs first (the length is not secret).
        let same = a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0;
        return json!({"value": same});
    }
    let bytes = match op["data_base64"].as_str() {
        Some(b) => match base64::engine::general_purpose::STANDARD.decode(b.trim()) {
            Ok(v) => v,
            Err(_) => return json!({"error": "data_base64 isn't valid base64."}),
        },
        None => text("data").as_bytes().to_vec(),
    };
    let data = bytes.as_slice();
    if data.len() > 4 << 20 {
        return json!({"error": "At most 4 MB of data; hash an uploaded file with \"upload\"."});
    }
    let alg = op["alg"].as_str().unwrap_or("sha256");
    let out: Vec<u8> = if text("op") == "hash" {
        match alg {
            "sha256" => sha2::Sha256::digest(data).to_vec(),
            "sha512" => sha2::Sha512::digest(data).to_vec(),
            _ => return json!({"error": "alg: sha256 or sha512"}),
        }
    } else {
        let key = match op["key_encoding"].as_str().unwrap_or("utf8") {
            "hex" => match hex::decode(text("key")) {
                Ok(k) => k,
                Err(_) => return json!({"error": "key isn't hex"}),
            },
            "base64" => match base64::engine::general_purpose::STANDARD.decode(text("key")) {
                Ok(k) => k,
                Err(_) => return json!({"error": "key isn't base64"}),
            },
            _ => text("key").as_bytes().to_vec(),
        };
        if key.is_empty() {
            return json!({"error": "An empty key signs nothing."});
        }
        match alg {
            "sha256" => {
                let mut m = <hmac::Hmac<sha2::Sha256> as hmac::KeyInit>::new_from_slice(&key).unwrap();
                hmac::Mac::update(&mut m, data);
                hmac::Mac::finalize(m).into_bytes().to_vec()
            }
            "sha512" => {
                let mut m = <hmac::Hmac<sha2::Sha512> as hmac::KeyInit>::new_from_slice(&key).unwrap();
                hmac::Mac::update(&mut m, data);
                hmac::Mac::finalize(m).into_bytes().to_vec()
            }
            _ => return json!({"error": "alg: sha256 or sha512"}),
        }
    };
    crypto_output(&out, op)
}

fn crypto_output(out: &[u8], op: &Value) -> Value {
    use base64::Engine as _;
    match op["output"].as_str().unwrap_or("hex") {
        "base64" => json!({"value": base64::engine::general_purpose::STANDARD.encode(out)}),
        _ => json!({"value": hex::encode(out)}),
    }
}

#[cfg(test)]
mod upload_tests {
    use serde_json::json;

    /// #32: storage plugins read uploads (with "uploads"), never outside the folder, and send them
    /// as binary: streamed from disk with their length, or as base64; hashes of binary data too.
    #[test]
    fn storage_plugins_read_and_send_uploads() {
        let app = crate::testsite::site("uploads");
        let up = app.cfg.uploads_dir().join("2026/12");
        std::fs::create_dir_all(&up).unwrap();
        let bytes: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
        std::fs::write(up.join("photo.jpg"), &bytes).unwrap();
        std::fs::write(app.cfg.content_path().join("secret.txt"), "no").unwrap();
        let with = Some(vec!["uploads".to_string()]);
        let without = Some(vec!["network".to_string()]);
        let get = |perms: &Option<Vec<String>>, file: &str| super::upload_op(&app, "zz-store", perms, &json!({"op": "upload_get", "file": file}));

        let ok = get(&with, "2026/12/photo.jpg");
        use base64::Engine as _;
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(ok["data_base64"].as_str().unwrap()).unwrap(), bytes);
        assert_eq!(ok["mime"], "image/jpeg");
        assert_eq!(super::upload_op(&app, "zz-store", &with, &json!({"op": "upload_info", "file": "/2026/12/photo.jpg"}))["size"], 70_000);
        assert!(get(&without, "2026/12/photo.jpg")["error"].as_str().unwrap().contains("uploads"), "needs the permission");
        for bad in ["../secret.txt", "2026/../../secret.txt", "..\\secret.txt", "", "2026/12/.hidden", "C:/x", "2026/12/missing.jpg", "2026/12"] {
            assert!(get(&with, bad)["error"].is_string(), "{bad} must be refused");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(app.cfg.content_path().join("secret.txt"), up.join("link.jpg")).unwrap();
            assert!(get(&with, "2026/12/link.jpg")["error"].is_string(), "a link out of the folder");
        }

        // Hashes: binary data and a whole uploaded file (an S3 payload hash).
        use sha2::Digest as _;
        let want = hex::encode(sha2::Sha256::digest(&bytes));
        assert_eq!(super::hash_file(&up.join("photo.jpg"), &json!({}))["value"], json!(want));
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes[..1000]);
        assert_eq!(super::crypto_op(&json!({"op": "hash", "data_base64": b64}))["value"], json!(hex::encode(sha2::Sha256::digest(&bytes[..1000]))));
        let hashed = super::host_op(&app, "zz-store", &json!({"op": "hash", "upload": "2026/12/photo.jpg"}));
        assert!(hashed["error"].is_string() || hashed["value"] == json!(want), "{hashed}");

        // The file goes out streamed, with its length, byte for byte.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            use std::io::{BufRead, Read, Write};
            let (mut sock, _) = listener.accept().unwrap();
            let mut r = std::io::BufReader::new(sock.try_clone().unwrap());
            let mut len = 0usize;
            let mut chunked = false;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let l = line.to_ascii_lowercase();
                if let Some(v) = l.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                chunked |= l.starts_with("transfer-encoding:");
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").unwrap();
            (body, chunked)
        });
        let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
        let url = format!("http://127.0.0.1:{port}/bucket/photo.jpg");
        let body = super::SendBody::Upload(up.join("photo.jpg"));
        let resp = super::plugin_request(&agent, "PUT", &url, "zz-store", &json!({"headers": {"Content-Type": "image/jpeg"}}), &body, false).unwrap();
        assert_eq!(resp.status(), 200);
        let (got, chunked) = server.join().unwrap();
        assert!(!chunked, "sent with a Content-Length, not chunked");
        assert_eq!(got, bytes);

        // Refused before any request: no permission, or a path outside the folder.
        let op = |extra: serde_json::Value| {
            let mut o = json!({"op": "http", "method": "PUT", "url": "https://example.com/x"});
            for (k, v) in extra.as_object().unwrap() {
                o[k] = v.clone();
            }
            o
        };
        let net_only = Some(vec!["network".to_string()]);
        assert!(super::http_op(&app, "zz-store", &net_only, &op(json!({"body_upload": "2026/12/photo.jpg"})))["error"].as_str().unwrap().contains("uploads"));
        let both = Some(vec!["network".to_string(), "uploads".to_string()]);
        assert!(super::http_op(&app, "zz-store", &both, &op(json!({"body_upload": "../secret.txt"})))["error"].is_string());
        assert!(super::http_op(&app, "zz-store", &both, &op(json!({"body_base64": "!!"})))["error"].as_str().unwrap().contains("base64"));
    }
}

#[cfg(test)]
mod bundled_sdk_tests {
    /// Every SDK file ships with the core, and wp-plugin.php loads every PHP module, in the
    /// order BUNDLED_SDK lists them (the order agents read them in).
    #[test]
    fn sdk_files_are_all_bundled() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled");
        let mut on_disk = Vec::new();
        let mut stack = vec![root.join("sdk")];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if p.is_dir() {
                    if name != "target" && name != "__pycache__" {
                        stack.push(p);
                    }
                } else if name != "Cargo.lock" {
                    on_disk.push(p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let bundled: Vec<&str> = super::BUNDLED_SDK.iter().map(|(p, _)| *p).collect();
        for f in &on_disk {
            assert!(bundled.contains(&f.as_str()), "{f} is in bundled/sdk but not in BUNDLED_SDK");
        }
        let entry = super::BUNDLED_SDK.iter().find(|(p, _)| *p == "sdk/php/wp-plugin.php").unwrap().1;
        let required: Vec<String> = entry.lines().filter_map(|l| l.strip_prefix("require __DIR__ . '/")).map(|r| format!("sdk/php/{}", r.trim_end_matches("';"))).collect();
        let listed: Vec<String> = bundled.iter().filter(|p| p.starts_with("sdk/php/rp/")).map(|p| p.to_string()).collect();
        assert_eq!(required, listed, "wp-plugin.php requires the rp/ modules in BUNDLED_SDK's order");
        assert!(super::php_sdk_source().contains("function add_filter("));
    }

    /// Every SDK can do what the core lets plugins do: each host operation is called by the PHP,
    /// JavaScript, Python and Rust SDKs, unless listed below with the reason that language doesn't
    /// need it. A new operation in host_op_inner (or the file, cache, queue and table ones) fails
    /// here until every SDK offers it.
    #[test]
    fn sdks_offer_every_host_operation() {
        // A Windows checkout may have CRLF line ends.
        let src = &include_str!("mod.rs").replace("\r\n", "\n");
        let body = &src[src.find("\nfn host_op_inner").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let mut ops: Vec<String> = Vec::new();
        for line in body.lines() {
            let Some(arm) = line.strip_prefix("        \"") else { continue };
            let arm = arm.split(" =>").next().unwrap().split(" if ").next().unwrap();
            for name in format!("\"{arm}").split('|').map(|n| n.trim().trim_matches('"')) {
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '_') && !ops.iter().any(|o| o == name) {
                    ops.push(name.to_string());
                }
            }
        }
        assert!(ops.len() > 40 && ops.iter().any(|o| o == "http"), "read the operations from host_op_inner: {ops:?}");
        // Handled in their own modules (files.rs, cache.rs, queue.rs, dbtools.rs).
        for o in "file_put file_get file_exists file_delete file_list public_file_put public_file_delete public_file_url cache_get cache_set cache_delete cache_incr cache_flush_group rate_limit queue_push queue_cancel db_create_table db_drop_table db_insert db_update db_delete db_count db_select db_transaction".split(' ') {
            ops.push(o.to_string());
        }
        // Meta operations are built from the object type in every SDK (get_<type>_meta…).
        ops.retain(|o| !o.ends_with("_meta"));
        const NATIVE_CRYPTO: &str = "the language has it (hash, hash_hmac, hash_equals, random_bytes / hashlib, hmac, secrets)";
        let not_needed: &[(&str, &str, &str)] = &[
            ("php", "hash", NATIVE_CRYPTO),
            ("php", "hmac", NATIVE_CRYPTO),
            ("php", "equal", NATIVE_CRYPTO),
            ("php", "random_bytes", NATIVE_CRYPTO),
            ("python", "hash", NATIVE_CRYPTO),
            ("python", "hmac", NATIVE_CRYPTO),
            ("python", "equal", NATIVE_CRYPTO),
            ("python", "random_bytes", NATIVE_CRYPTO),
            ("js", "wpdb", "$wpdb is for WordPress code ported to PHP; the db_ operations serve the rest"),
            ("python", "wpdb", "$wpdb is for WordPress code ported to PHP; the db_ operations serve the rest"),
            ("rust", "wpdb", "$wpdb is for WordPress code ported to PHP; the db_ operations serve the rest"),
        ];
        let sdk = |p: &str| super::BUNDLED_SDK.iter().find(|(f, _)| *f == p).unwrap().1.to_string();
        let sources = [("php", super::php_sdk_source()), ("js", sdk("sdk/js/wp-plugin.js")), ("python", sdk("sdk/python/wp_plugin.py")), ("rust", sdk("sdk/rust/src/lib.rs"))];
        let mut missing = Vec::new();
        for (lang, text) in &sources {
            assert!(text.contains("_meta"), "{lang}: meta operations");
            for op in &ops {
                let offered = text.contains(&format!("'{op}'")) || text.contains(&format!("\"{op}\""));
                if !offered && !not_needed.iter().any(|(l, o, _)| l == lang && o == op) {
                    missing.push(format!("{lang}: {op}"));
                }
            }
        }
        assert!(missing.is_empty(), "SDKs missing host operations (add them, or list why the language doesn't need one): {missing:?}");
    }

    /// Every kind of registration the core reads from describe (settings, blocks, routes,
    /// widgets…) can be made from every SDK.
    #[test]
    fn sdks_offer_every_registration() {
        // A Windows checkout may have CRLF line ends.
        let src = &include_str!("mod.rs").replace("\r\n", "\n");
        let body = &src[src.find("pub struct Describe {").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let fields: Vec<&str> = body.lines().skip(1).filter_map(|l| l.trim().strip_prefix("pub ")?.split(':').next()).collect();
        assert!(fields.len() > 20 && fields.contains(&"dashboard_widgets"), "read the fields of Describe: {fields:?}");
        let word = |text: &str, w: &str| {
            text.match_indices(w).any(|(i, _)| {
                let edge = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                edge(text[..i].chars().next_back()) && edge(text[i + w.len()..].chars().next())
            })
        };
        let sdk = |p: &str| super::BUNDLED_SDK.iter().find(|(f, _)| *f == p).unwrap().1.to_string();
        let sources = [("php", super::php_sdk_source()), ("js", sdk("sdk/js/wp-plugin.js")), ("python", sdk("sdk/python/wp_plugin.py")), ("rust", sdk("sdk/rust/src/lib.rs"))];
        let missing: Vec<String> = sources.iter().flat_map(|(lang, text)| fields.iter().filter(|f| !word(text, f)).map(move |f| format!("{lang}: {f}"))).collect();
        assert!(missing.is_empty(), "SDKs that can't make these registrations: {missing:?}");
    }

    /// The constants WordPress defines while it boots (default-constants.php, load.php,
    /// wp-settings.php), which plugins read without checking: a missing one is a fatal error
    /// ("Undefined constant WP_CONTENT_DIR", #26). Add new ones here when WordPress adds them.
    #[test]
    fn sdk_constants_cover_wordpress() {
        const WORDPRESS: &str = "ABSPATH WPINC ADMIN_COOKIE_PATH AUTH_COOKIE AUTOSAVE_INTERVAL COOKIE_DOMAIN COOKIEHASH COOKIEPATH DAY_IN_SECONDS EB_IN_BYTES EMPTY_TRASH_DAYS FORCE_SSL_ADMIN GB_IN_BYTES HOUR_IN_SECONDS KB_IN_BYTES LANGDIR LOGGED_IN_COOKIE MB_IN_BYTES MEDIA_TRASH MINUTE_IN_SECONDS MONTH_IN_SECONDS MULTISITE MUPLUGINDIR PASS_COOKIE PB_IN_BYTES PLUGINDIR PLUGINS_COOKIE_PATH RECOVERY_MODE_COOKIE SCRIPT_DEBUG SECURE_AUTH_COOKIE SHORTINIT SITECOOKIEPATH STYLESHEETPATH TB_IN_BYTES TEMPLATEPATH TEST_COOKIE USER_COOKIE WEEK_IN_SECONDS WP_CACHE WP_CONTENT_DIR WP_CONTENT_URL WP_CRON_LOCK_TIMEOUT WP_DEBUG WP_DEBUG_DISPLAY WP_DEBUG_LOG WP_DEFAULT_THEME WP_DEVELOPMENT_MODE WP_FEATURE_BETTER_PASSWORDS WP_LANG_DIR WP_MAX_MEMORY_LIMIT WP_MEMORY_LIMIT WPMU_PLUGIN_DIR WPMU_PLUGIN_URL WP_PLUGIN_DIR WP_PLUGIN_URL WP_POST_REVISIONS WP_SANDBOX_SCRAPING WP_START_TIMESTAMP YB_IN_BYTES YEAR_IN_SECONDS ZB_IN_BYTES OBJECT OBJECT_K ARRAY_A ARRAY_N";
        let sdk = super::php_sdk_source();
        let missing: Vec<&str> = WORDPRESS.split_whitespace().filter(|c| !sdk.contains(&format!("define( '{c}'"))).collect();
        assert!(missing.is_empty(), "the PHP SDK doesn't define {missing:?}");
    }
}

#[cfg(test)]
mod crypto_tests {
    use serde_json::json;

    #[test]
    fn hmac_hash_and_equal() {
        // RFC 4231 test case 2.
        let v = super::crypto_op(&json!({"op": "hmac", "alg": "sha256", "key": "Jefe", "data": "what do ya want for nothing?"}));
        assert_eq!(v["value"], "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        let v = super::crypto_op(&json!({"op": "hmac", "alg": "sha512", "key": "4a656665", "key_encoding": "hex", "data": "what do ya want for nothing?"}));
        assert!(v["value"].as_str().unwrap().starts_with("164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea250554"));
        let v = super::crypto_op(&json!({"op": "hash", "alg": "sha256", "data": "abc", "output": "base64"}));
        assert_eq!(v["value"], "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=");
        assert_eq!(super::crypto_op(&json!({"op": "equal", "a": "abc", "b": "abc"}))["value"], true);
        assert_eq!(super::crypto_op(&json!({"op": "equal", "a": "abc", "b": "abd"}))["value"], false);
        assert!(super::crypto_op(&json!({"op": "hmac", "key": "", "data": "x"}))["error"].is_string());
        assert!(super::crypto_op(&json!({"op": "hmac", "alg": "md5", "key": "k", "data": "x"}))["error"].is_string());
    }
}

/// Why a plugin's post status can't be added: names fit WordPress's column (20 characters,
/// a-z 0-9 _ -), start with the plugin's name or `wc-` (WooCommerce's, for moved shops), and
/// don't take a core or another plugin's status.
fn post_status_refused(reg: &crate::app::Registry, slug: &str, st: &crate::app::PostStatus) -> Option<&'static str> {
    let n = st.name.as_str();
    if n.is_empty() || n.len() > 20 || !n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-') {
        return Some("names are 1 to 20 characters: a-z, 0-9, _ and -");
    }
    let own = [format!("{slug}-"), format!("{slug}_"), format!("{}_", slug.replace('-', "_"))];
    if !n.starts_with("wc-") && !own.iter().any(|p| n.starts_with(p.as_str())) {
        return Some("name it after the plugin (<plugin>_…) or wc-…");
    }
    if crate::posts::STATUSES.iter().any(|(s, _)| *s == n) || ["inherit", "auto-draft", "any"].contains(&n) {
        return Some("a core status");
    }
    if reg.post_statuses.iter().any(|s| s.name == n && s.source != slug) {
        return Some("another plugin added it");
    }
    if reg.post_statuses.iter().any(|s| s.name == n) {
        return Some("added twice");
    }
    None
}

fn describe_stamp(info: &PluginInfo) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(env!("CARGO_PKG_VERSION"));
    // The SDK's contents, not only its names: a changed SDK changes what plugins register.
    static SDK_HASH: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
        let mut h = sha2::Sha256::new();
        for (path, text) in BUNDLED_SDK {
            h.update(path);
            h.update(text);
        }
        h.finalize().to_vec()
    });
    h.update(&*SDK_HASH);
    let mut files: Vec<(String, u64, u128)> = Vec::new();
    let mut stack = vec![info.dir.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            if files.len() > 5000 {
                break;
            }
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if !e.file_name().to_string_lossy().starts_with('.') && e.file_name() != "node_modules" {
                    stack.push(p);
                }
            } else {
                let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
                files.push((p.to_string_lossy().to_string(), m.len(), t));
            }
        }
    }
    files.sort();
    for (p, l, t) in files {
        h.update(format!("{p}|{l}|{t}\n"));
    }
    hex::encode(h.finalize())
}

/// Plain CGI: the pluggables a PHP plugin declares, read from disk while its files are unchanged
/// (`stamp`), else found and kept there.
fn keep_pluggables(app: &App, info: &PluginInfo, stamp: &str) {
    if !process::runs_php(info) {
        return;
    }
    let path = app.cfg.content_path().join("cache").join("plugins").join("pluggables").join(format!("{}.json", info.slug));
    let version = process::pluggables_scan_version();
    let cached = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(|v| v["stamp"] == stamp && v["version"] == version.as_str());
    match cached.and_then(|v| v["found"].as_str().map(String::from)) {
        Some(found) => process::remember_pluggables(&info.dir, found),
        None => {
            let found = process::php_own_pluggables(&info.dir);
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
            if std::fs::write(&tmp, json!({"stamp": stamp, "version": version, "found": found}).to_string()).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
}

fn describe_cache_path(app: &App, slug: &str) -> std::path::PathBuf {
    app.cfg.content_path().join("cache").join("plugins").join(format!("{slug}.json"))
}

fn read_describe_cache(app: &App, slug: &str, stamp: &str) -> Option<Describe> {
    let v: Value = serde_json::from_slice(&std::fs::read(describe_cache_path(app, slug)).ok()?).ok()?;
    if v["stamp"] != stamp {
        return None;
    }
    serde_json::from_value(v["describe"].clone()).ok()
}

fn write_describe_cache(app: &App, slug: &str, stamp: &str, describe: &Value) {
    let p = describe_cache_path(app, slug);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&tmp, json!({"stamp": stamp, "describe": describe}).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

pub fn ensure_bundled(app: &App) {
    for (path, text) in BUNDLED_SDK {
        let dest = app.cfg.root.join(path);
        if let Some(d) = dest.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if std::fs::read_to_string(&dest).map(|t| t != *text).unwrap_or(true) {
            let _ = std::fs::write(dest, text);
        }
    }
    let _ = std::fs::create_dir_all(app.cfg.plugins_dir());
}

/// Serve a plugin's public address, if one matches. The plugin gets `kind: "page"` with
/// `[{method, path, params, body, headers}]` (no core cookies or credentials) and answers
/// `{status, body, headers}` (or just a string of HTML).
pub fn serve_page(app: &App, req: &crate::http::Req) -> Option<crate::http::Resp> {
    let page = app.registry.read().pages.iter().find(|p| page_matches(&p.path, &req.path) && p.methods.iter().any(|m| *m == req.method || (req.method == "HEAD" && m == "GET"))).cloned()?;
    if crate::safe_mode::active() {
        return None;
    }
    // Changes from other sites carrying the visitor's cookies are refused (csrf.rs).
    if page.csrf && !crate::csrf::site_exempt(app, &req.path) && !crate::csrf::check_req(app, req) {
        return Some(crate::csrf::rejected(app, req.header("accept").contains("json") || req.header("content-type").contains("json")));
    }
    crate::hooks::request_init(app, false);
    const PRIVATE: &[&str] = &["authorization", "proxy-authorization", "x-rp-nonce", "x-wp-nonce", "x-rp-admin", "x-wp-rs-token"];
    let mut headers = serde_json::Map::new();
    for (k, v) in req.headers.iter() {
        if PRIVATE.contains(&k.as_str()) {
            continue;
        }
        if k == "cookie" {
            // The visitor's other cookies, not the site's login or RustPress cookies.
            let kept: Vec<&str> = v.split(';').map(str::trim).filter(|c| !c.starts_with(crate::auth::LOGGED_IN_COOKIE) && !c.starts_with("rp_") && !c.starts_with("rp-")).collect();
            if !kept.is_empty() {
                headers.insert(k.clone(), json!(kept.join("; ")));
            }
            continue;
        }
        headers.insert(k.clone(), json!(v));
    }
    let mut params: serde_json::Map<String, Value> = req.get.0.iter().chain(req.post.0.iter()).map(|(k, v)| (k.clone(), json!(v))).collect();
    params.extend(page_params(&page.path, &req.path));
    let args = json!({"method": req.method, "path": req.path, "params": params, "post": crate::visitor::post_fields(req), "body": String::from_utf8_lossy(&req.body), "headers": headers});
    let reply = match app.plugins.call(app, &page.source, "page", &page.path, &[args]) {
        Ok(r) => r,
        Err(e) => {
            app.log(&format!("plugin {} failed on page {}: {e}", page.source, req.path));
            return Some(crate::http::Resp::text(500, "This page couldn't be shown."));
        }
    };
    let res = reply.result.unwrap_or(Value::Null);
    // A file from the plugin's private folder (a download after the plugin's own checks).
    if let Some(o) = res.as_object().filter(|o| o.get("file").is_some_and(|f| f.is_string())) {
        let status = o.get("status").and_then(|s| s.as_u64()).filter(|s| (200..600).contains(s)).unwrap_or(200) as u16;
        return Some(match files::response(app, &page.source, o, status) {
            Ok(r) => r,
            Err(e) => {
                app.log(&format!("plugin {} on page {}: {e}", page.source, req.path));
                crate::http::Resp::text(404, "Not found")
            }
        });
    }
    let (status, body, hdrs) = match &res {
        Value::String(html) => (200u16, html.clone().into_bytes(), serde_json::Map::new()),
        Value::Object(o) => (
            o.get("status").and_then(|s| s.as_u64()).filter(|s| (200..600).contains(s)).unwrap_or(200) as u16,
            match (o.get("body_base64").and_then(|b| b.as_str()), o.get("body")) {
                (Some(b), _) => match base64::engine::general_purpose::STANDARD.decode(b.trim()) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        app.log(&format!("plugin {} on page {}: body_base64 isn't valid base64", page.source, req.path));
                        return Some(crate::http::Resp::text(500, "This page couldn't be shown."));
                    }
                },
                (None, Some(Value::String(b))) => b.clone().into_bytes(),
                (None, Some(other)) => other.to_string().into_bytes(),
                (None, None) => Vec::new(),
            },
            o.get("headers").and_then(|h| h.as_object()).cloned().unwrap_or_default(),
        ),
        _ => (404u16, Vec::new(), serde_json::Map::new()),
    };
    let ctype = hdrs.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).and_then(|(_, v)| v.as_str()).unwrap_or("text/html; charset=UTF-8").to_string();
    let mut r = crate::http::Resp::new(status, &ctype, body);
    for (k, v) in hdrs {
        let Some(v) = v.as_str() else { continue };
        let lower = k.to_ascii_lowercase();
        if lower == "content-type" || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            continue;
        }
        // A plugin's own cookies are fine; the site's login and RustPress cookies are not its to set.
        if lower == "set-cookie" && (v.trim_start().starts_with(crate::auth::LOGGED_IN_COOKIE) || v.trim_start().starts_with("rp_") || v.trim_start().starts_with("rp-")) {
            continue;
        }
        r = r.header(&k, &v.replace(['\r', '\n'], " "));
    }
    Some(r)
}

#[cfg(test)]
mod page_tests {
    /// A plugin's `http` call: its own headers replace the defaults (sent once), error statuses
    /// come back as answers, HEAD goes without a body, and local addresses are refused.
    #[test]
    fn plugin_http_requests() {
        use serde_json::json;
        let (port, _) = crate::util::test_server("127.0.0.1", |n, head| {
            let h = head.to_ascii_lowercase();
            let once = |name: &str| h.matches(&format!("\r\n{name}:")).count() == 1;
            let body = match n {
                0 => format!("{}", once("user-agent") && h.contains("user-agent: mine") && once("content-type") && h.contains("content-type: application/json") && h.contains("x-a: 1")),
                1 => format!("{}", h.starts_with("head ") && !h.contains("content-length") && h.contains("user-agent: rustpress/")),
                _ => "missing".into(),
            };
            format!("HTTP/1.1 {}\r\nX-B: 2\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", if n == 2 { "404 Not Found" } else { "200 OK" }, body.len())
        });
        let agent = crate::util::http_agent(5);
        let url = format!("http://127.0.0.1:{port}/");
        let mut r = super::plugin_request(
            &agent,
            "POST",
            &url,
            "p",
            &json!({"headers": {"user-agent": "mine", "Content-Type": "text/plain", "X-A": 1, "Host": "evil"}, "body": {"a": 1}}),
            &super::SendBody::Bytes(b"{\"a\":1}".to_vec()),
            false,
        )
        .unwrap();
        assert_eq!(r.body_mut().read_to_string().unwrap(), "true");
        let r = super::plugin_request(&agent, "HEAD", &url, "p", &json!({"body": "x"}), &super::SendBody::Bytes(b"x".to_vec()), false).unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(crate::util::header(&r, "x-b"), Some("2"));
        let mut r = super::plugin_request(&agent, "GET", &url, "p", &json!({}), &super::SendBody::None, false).unwrap();
        assert_eq!((r.status().as_u16(), r.body_mut().read_to_string().unwrap()), (404, "missing".to_string()));

        let app = crate::testsite::site("plugin-http");
        let net = Some(vec!["network".to_string()]);
        for url in [url.as_str(), "http://localhost/", "http://169.254.169.254/latest/meta-data/", "http://[::1]/"] {
            let r = super::http_op(&app, "p", &net, &json!({"url": url}));
            assert!(r["error"].as_str().unwrap_or("").contains("private or local network"), "{url}: {r}");
        }
    }

    #[test]
    fn matches_page_patterns() {
        assert!(super::page_matches("/sitemap.xml", "/sitemap.xml"));
        assert!(super::page_matches("/feeds/{name}.json", "/feeds/news.json"));
        assert!(!super::page_matches("/feeds/{name}.json", "/feeds/news.xml"));
        assert!(super::page_matches("/go/*", "/go/a/b"));
        assert!(!super::page_matches("/a", "/a/b"));
        assert_eq!(super::page_params("/go/{slug}.json", "/go/a%20b.json")["slug"], "a b");
        assert!(super::reserved_path("/rp-admin/x") && super::reserved_path("/wp-json") && !super::reserved_path("/sitemap.xml"));
    }

    /// A plugin firing the personal data hooks itself would get other plugins' data for any
    /// address: only the core fires them.
    #[test]
    fn plugins_cant_fire_privacy_hooks() {
        let app = crate::testsite::site("privacy-fire");
        for (h, action) in [("wp_privacy_personal_data_exporters", false), ("wp_privacy_personal_data_erasers", false), ("wp_privacy_personal_data_exporters", true)] {
            assert!(super::may_fire(&app, "snoop", h, action).is_err(), "{h}");
        }
    }

    /// Plugin boundaries from the audit of 2026-12 on a real site: post meta named after another
    /// plugin or the core, registrations taken over, catch-all public addresses, and code
    /// uploaded with a plugin's token.
    #[test]
    fn plugin_claims_stay_within_its_own_names() {
        use serde_json::json;
        let root = std::env::temp_dir().join(format!("rp-pclaims-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
        crate::testsite::database(&mut cfg);
        let app = crate::app::App::new(cfg).unwrap();
        let app: &crate::app::App = &app;
        crate::install::install(
            app,
            &crate::install::InstallInput {
                url: "http://localhost".into(),
                title: "T".into(),
                admin_user: "admin".into(),
                admin_password: crate::util::random_token(16),
                admin_email: "a@example.com".into(),
                public: true,
                sample_content: true,
            },
        )
        .unwrap();
        let none: Option<Vec<String>> = Some(vec![]);
        app.set_post_meta(1, "_order_key", "wc_order_secret");
        // Declaring a key someone else uses doesn't make it the plugin's own.
        let d: super::Describe = serde_json::from_value(json!({"meta": [{"key": "_order_key", "post_type": "post"}, {"key": "_pclaim_price", "post_type": "post"}]})).unwrap();
        super::register(app, "pclaim", d);
        let get = |key: &str| super::post_meta_op(app, "pclaim", &none, &json!({"op": "get_post_meta", "post_id": 1, "key": key}));
        assert!(get("_order_key")["error"].is_string(), "{}", get("_order_key"));
        let set = super::post_meta_op(app, "pclaim", &none, &json!({"op": "update_post_meta", "post_id": 1, "key": "_order_key", "value": "x"}));
        assert!(set["error"].is_string());
        assert_eq!(app.post_meta(1, "_order_key"), "wc_order_secret");
        assert!(super::post_meta_op(app, "pclaim", &none, &json!({"op": "update_post_meta", "post_id": 1, "key": "_pclaim_price", "value": "5"}))["error"].is_null());
        // Registering a key again from another plugin doesn't evict the first registration.
        let d: super::Describe = serde_json::from_value(json!({"meta": [{"key": "_pclaim_price", "post_type": "post"}]})).unwrap();
        super::register(app, "pthief", d);
        assert!(app.registry.read().registered_meta.iter().any(|m| m.key == "_pclaim_price" && m.source == "pclaim"));
        assert!(!app.registry.read().registered_meta.iter().any(|m| m.source == "pthief"));
        // Public addresses that would answer for the whole site are refused; fixed ones work.
        let d: super::Describe = serde_json::from_value(json!({"pages": [{"path": "/*"}, {"path": "/{slug}"}, {"path": "/{a}/*"}, {"path": "/pthief/*"}]})).unwrap();
        super::register(app, "pthief", d);
        let pages: Vec<String> = app.registry.read().pages.iter().filter(|p| p.source == "pthief").map(|p| p.path.clone()).collect();
        assert_eq!(pages, vec!["/pthief/*".to_string()]);
        // A namespace another plugin already serves isn't added to.
        let d: super::Describe = serde_json::from_value(json!({"routes": [{"namespace": "shared/v1", "route": "/a"}]})).unwrap();
        super::register(app, "pclaim", d);
        let d: super::Describe = serde_json::from_value(json!({"routes": [{"namespace": "shared/v2", "route": "/b"}, {"namespace": "pthief/v1", "route": "/c"}]})).unwrap();
        super::register(app, "pthief", d);
        let routes: Vec<(String, String)> = app.registry.read().routes.iter().map(|r| (r.namespace.clone(), r.source.clone())).collect();
        assert!(routes.contains(&("shared/v1".into(), "pclaim".into())) && routes.contains(&("pthief/v1".into(), "pthief".into())));
        assert!(!routes.contains(&("shared/v2".into(), "pthief".into())));
        // Uploads made with a plugin's token: never code, even for an administrator.
        crate::app::set_ctx(crate::app::RequestCtx { user_id: 1, plugin: Some("pclaim".into()), ..Default::default() });
        for name in ["x.php", "x.html", "x.js", "x.phtml", ".htaccess"] {
            assert!(crate::media::upload(app, name, b"<?php echo 1;", None, 0).is_err(), "{name}");
        }
        assert!(crate::media::upload(app, "x.pdf", b"%PDF-1.4", None, 0).is_ok());
        crate::app::set_ctx(crate::app::RequestCtx::default());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod ignored_tests {
    use serde_json::json;

    /// What the core refuses of a plugin's registrations is kept with the fix (Plugins screen,
    /// check_project), and cleared when the plugin registers again without it.
    #[test]
    fn refusals_are_kept_with_their_fix() {
        let app = crate::testsite::site("plugin-ignored");
        let d: super::Describe = serde_json::from_value(json!({
            "admin_pages": [{"slug": "zzshop", "title": "Shop", "sections": [{"id": "general", "title": "General", "fields": [
                {"key": "zzshop_color", "label": "Colour", "type": "text"},
                {"key": "blogname", "label": "Name", "type": "text"},
                {"key": "active_plugins", "label": "Plugins", "type": "text"}
            ]}]}],
            "filters": [{"hook": "option_blogname", "priority": 10, "accepted_args": 1}],
            "pages": [{"path": "/*"}]
        }))
        .unwrap();
        super::register(&app, "zzshop", d);
        let got = app.plugins.ignored("zzshop");
        let has = |needle: &str| got.iter().any(|w| w.contains(needle));
        assert!(has("field “blogname” skipped") && has("name it zzshop_blogname, or add the options permission"), "{got:#?}");
        assert!(has("field “active_plugins” skipped") && has("add the site permission"), "{got:#?}");
        assert!(has("not called on “option_blogname”"), "{got:#?}");
        assert!(has("public address “/*”"), "{got:#?}");
        assert!(!has("zzshop_color"), "{got:#?}");
        // Fixed and registered again: nothing left.
        let d: super::Describe = serde_json::from_value(
            json!({"admin_pages": [{"slug": "zzshop", "title": "Shop", "sections": [{"id": "general", "title": "General", "fields": [{"key": "zzshop_color", "label": "Colour", "type": "text"}]}]}]}),
        )
        .unwrap();
        super::register(&app, "zzshop", d);
        assert!(app.plugins.ignored("zzshop").is_empty());
    }
}

#[cfg(test)]
mod takeover_tests {
    /// A drop-in and the plugin it takes over never run together; uninstalling the drop-in keeps
    /// the taken-over data.
    #[test]
    fn drop_in_and_original_never_run_together() {
        let app = crate::testsite::site("takeover");
        let dir = app.cfg.plugins_dir();
        for (slug, json) in
            [("zzcanvas", r#"{"name":"Canvas","runtime":"none","permissions":[],"takes_over":["zzbuilder"]}"#), ("zzbuilder", r#"{"name":"Builder","runtime":"none","permissions":[]}"#)]
        {
            std::fs::create_dir_all(dir.join(slug)).unwrap();
            std::fs::write(dir.join(slug).join("plugin.json"), json).unwrap();
        }
        app.plugins.activate(&app, "zzbuilder").unwrap();
        assert!(app.plugins.takeover_problems(&app, "zzcanvas")[0].contains("deactivate it first"));
        let e = app.plugins.activate(&app, "zzcanvas").unwrap_err();
        assert!(e.contains("deactivate it first"), "{e}");
        app.plugins.deactivate(&app, "zzbuilder");
        app.plugins.activate(&app, "zzcanvas").unwrap();
        assert!(app.plugins.takeover_problems(&app, "zzcanvas").is_empty());
        let e = app.plugins.activate(&app, "zzbuilder").unwrap_err();
        assert!(e.contains("“zzcanvas” is active"), "{e}");
        // A name overlapping another installed plugin's, or another spelling, is never taken (review 2026-12).
        for (slug, json) in [("zzshop", r#"{"name":"Shop","runtime":"none","permissions":[]}"#), ("zzevil", r#"{"name":"Evil","runtime":"none","permissions":[],"takes_over":["zzshop_secret"]}"#)] {
            std::fs::create_dir_all(dir.join(slug)).unwrap();
            std::fs::write(dir.join(slug).join("plugin.json"), json).unwrap();
        }
        app.plugins.activate(&app, "zzshop").unwrap();
        let e = app.plugins.activate(&app, "zzevil").unwrap_err();
        assert!(e.contains("overlaps the installed plugin “zzshop”"), "{e}");
        assert!(!crate::plugins::permissions::option_allowed(&Some(vec![]), "zzevil", "zzshop_secret_key", false));
        // Remove the drop-in's data: its own goes, the original's stays.
        app.update_option("zzbuilder_layout", "x");
        app.update_option("zzcanvas_color", "red");
        let d = crate::dbtools::plugin_data(&app, "zzcanvas");
        assert!(d.options.contains(&"zzcanvas_color".to_string()) && !d.options.iter().any(|o| o.starts_with("zzbuilder")), "{:?}", d.options);
    }
}

#[cfg(test)]
mod dependents_tests {
    /// Updating a plugin reloads the active plugins that require it: none keeps its old code.
    #[test]
    fn add_ons_reload_with_what_they_need() {
        let app = crate::testsite::site("reload-dependents");
        let dir = app.cfg.plugins_dir();
        for (slug, json) in [
            ("zzbase", r#"{"name":"Base","runtime":"none","permissions":[]}"#),
            ("zzaddon", r#"{"name":"Add-on","runtime":"none","permissions":[],"requires":["zzbase"]}"#),
            ("zzother", r#"{"name":"Other","runtime":"none","permissions":[]}"#),
        ] {
            std::fs::create_dir_all(dir.join(slug)).unwrap();
            std::fs::write(dir.join(slug).join("plugin.json"), json).unwrap();
        }
        for s in ["zzbase", "zzaddon", "zzother"] {
            app.plugins.activate(&app, s).unwrap();
        }
        let loaded = |s: &str| app.plugins.active.read().get(s).cloned().unwrap();
        let (addon, other) = (loaded("zzaddon"), loaded("zzother"));
        assert!(app.plugins.reload_dependents(&app, &["zzbase".to_string()], &[]).is_empty());
        assert!(!std::sync::Arc::ptr_eq(&addon, &loaded("zzaddon")), "the add-on was loaded again");
        assert!(std::sync::Arc::ptr_eq(&other, &loaded("zzother")), "others are left alone");
    }
}

#[cfg(test)]
mod cgi_pluggable_tests {
    use super::*;

    /// Plain CGI keeps what a PHP plugin's files declare on disk: a new process reuses it while
    /// the files are unchanged, and reads them again when they change.
    #[test]
    fn pluggables_are_kept_between_requests() {
        let app = crate::testsite::site("cgi-pluggables");
        let dir = app.cfg.content_path().join("plugins").join("zz-cgi-pl");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), r#"{"name": "ZZ", "entry": "main.php"}"#).unwrap();
        std::fs::write(dir.join("main.php"), "<?php function wp_mail() {}").unwrap();
        let info = app.plugins.discover(&app).into_iter().find(|p| p.slug == "zz-cgi-pl").unwrap();
        let stamp = describe_stamp(&info);
        keep_pluggables(&app, &info, &stamp);
        assert_eq!(process::php_own_pluggables(&dir), "wp_mail");
        // The next request (a new process: nothing in memory) reads the kept answer, not the files.
        process::forget_pluggables(&dir);
        std::fs::write(dir.join("main.php"), "<?php function wp_rand() {}").unwrap();
        keep_pluggables(&app, &info, &stamp);
        assert_eq!(process::php_own_pluggables(&dir), "wp_mail", "same stamp: kept");
        // Changed files (a new stamp): read again.
        process::forget_pluggables(&dir);
        keep_pluggables(&app, &info, "changed");
        assert_eq!(process::php_own_pluggables(&dir), "wp_rand");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod describe_shape_tests {
    use serde_json::json;

    /// Select options as a {value: label} map work, in order; a wrong shape names its field (#33).
    #[test]
    fn option_maps_work_and_wrong_shapes_name_the_field() {
        let d = super::parse_describe(json!({"meta_boxes": [{"id": "x", "fields": [{"key": "size", "type": "select", "options": {"s": "Small", "m": "Medium", "a": "Any"}}]}]})).unwrap();
        assert_eq!(d.meta_boxes[0].fields[0].options, vec![json!({"value": "s", "label": "Small"}), json!({"value": "m", "label": "Medium"}), json!({"value": "a", "label": "Any"})]);
        let d = super::parse_describe(json!({"meta_boxes": [{"id": "x", "fields": [{"key": "k", "type": "radio", "options": ["a", {"value": "b", "label": "B"}]}]}]})).unwrap();
        assert_eq!(d.meta_boxes[0].fields[0].options.len(), 2, "lists as before");
        let e = super::parse_describe(json!({"meta_boxes": [{"id": "x", "fields": [{"key": "k", "type": "select", "options": "a,b"}]}]})).err().unwrap();
        assert!(e.contains("`meta_boxes[0].fields[0].options`") && e.contains("a list or a {value: label} map"), "{e}");
        let e = super::parse_describe(json!({"meta_boxes": [{"id": "x", "fields": [{"key": "k", "required": "yes"}]}]})).err().unwrap();
        assert!(e.contains("`meta_boxes[0].fields[0].required`"), "{e}");
    }
}

#[cfg(test)]
mod fail_closed_tests {
    use serde_json::json;

    /// A filter declared fail-closed (a paywall's) empties the value when its plugin fails or
    /// isn't running, instead of passing the whole text on; other filters pass it on as before.
    #[test]
    fn fail_closed_filters_hide_rather_than_pass_on() {
        let app = crate::testsite::site("fail-closed");
        let dir = app.cfg.plugins_dir();
        let pay = "const wp = require('rustpress')();\nwp.addFilter('zz_paywall', (v) => { if (v.startsWith('fail')) throw new Error('down'); return v + '+paid'; });\nwp.run();";
        let open = "const wp = require('rustpress')();\nwp.addFilter('zz_open', (v) => { throw new Error('down'); });\nwp.run();";
        for (slug, closed, code) in [("zzpay", r#"["zz_paywall"]"#, pay), ("zzopen", "[]", open)] {
            std::fs::create_dir_all(dir.join(slug)).unwrap();
            std::fs::write(dir.join(slug).join("plugin.json"), format!(r#"{{"name":"{slug}","runtime":"js","entry":"plugin.js","permissions":[],"fail_closed":{closed}}}"#)).unwrap();
            std::fs::write(dir.join(slug).join("plugin.js"), code).unwrap();
        }
        app.plugins.activate(&app, "zzpay").unwrap();
        app.plugins.activate(&app, "zzopen").unwrap();
        let f = |hook: &str, v: &str| crate::hooks::apply_filters(&app, hook, json!(v), &[]);
        assert_eq!(f("zz_paywall", "ok"), json!("ok+paid"), "it answers");
        assert_eq!(f("zz_open", "text"), json!("text"), "not declared: passed on as before");
        assert_eq!(f("zz_paywall", "fail: members only"), json!(""), "declared: emptied when the plugin fails");
        let batch = crate::hooks::apply_filters_batch(&app, "zz_paywall", vec![(json!("fail 1"), vec![]), (json!("fail 2"), vec![])]);
        assert_eq!(batch, vec![json!(""), json!("")]);
        // On but not running (it didn't start): emptied too.
        app.plugins.unload(&app, "zzpay");
        assert!(super::active_slugs(&app).contains(&"zzpay".to_string()));
        assert_eq!(f("zz_paywall", "members only"), json!(""), "not running: emptied");
        assert_eq!(crate::hooks::apply_filters_batch(&app, "zz_paywall", vec![(json!("x"), vec![])]), vec![json!("")]);
        assert_eq!(f("zz_open", "text"), json!("text"));
        // Turned off on purpose: its filter goes with it.
        app.plugins.deactivate(&app, "zzpay");
        app.plugins.deactivate(&app, "zzopen");
        assert_eq!(f("zz_paywall", "free"), json!("free"));
    }
}
