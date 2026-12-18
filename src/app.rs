//! The application object: config, database, hooks, registries and plugins in one place.

use crate::config::Config;
use crate::db::{params, Db};
use crate::hooks::{self, Callback, Hooks};
use crate::plugins::PluginManager;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// (configured port, port actually served) when `rp serve` fell back to another port.
static PORT_OVERRIDE: OnceLock<(u16, u16)> = OnceLock::new();

pub fn set_port_override(configured: u16, served: u16) {
    let _ = PORT_OVERRIDE.set((configured, served));
}

/// A local site's saved address (localhost, 127.0.0.1, [::1] on the configured port) points at
/// the port actually served. Public addresses are left alone.
fn url_override(base: &str) -> String {
    let Some((from, to)) = PORT_OVERRIDE.get() else { return base.to_string() };
    for scheme in ["http://", "https://"] {
        for host in ["localhost", "127.0.0.1", "[::1]"] {
            let saved = format!("{scheme}{host}:{from}");
            if base == saved || base.starts_with(&format!("{saved}/")) {
                return format!("{scheme}{host}:{to}{}", &base[saved.len()..]);
            }
        }
    }
    base.to_string()
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The WordPress release whose behaviour this build follows.
pub const DB_VERSION: i64 = 64486;
pub const PRODUCT: &str = "RustPress";

impl PostType {
    /// Has REST routes and is listed in /wp/v2/types. Who may read or write is checked per route.
    pub fn in_rest(&self) -> bool {
        self.name == "attachment" || self.show_in_rest.unwrap_or(self.public || self.show_ui)
    }
    /// Visitors may open its pages (publicly_queryable, default `public`).
    pub fn queryable(&self) -> bool {
        self.name == "attachment" || self.publicly_queryable.unwrap_or(self.public)
    }
    /// In the site's search results (exclude_from_search, default: not public).
    pub fn searchable(&self) -> bool {
        self.queryable() && self.name != "attachment" && !self.exclude_from_search.unwrap_or(!self.public)
    }
    /// Answers ?type=slug.
    pub fn has_query_var(&self) -> bool {
        self.queryable() && self.query_var != serde_json::Value::Bool(false)
    }
    /// Answers /base/slug/.
    pub fn has_pretty_address(&self) -> bool {
        self.queryable() && self.rewrite != serde_json::Value::Bool(false)
    }
    /// The address of its archive under pretty permalinks: `has_archive` "shop" → shop, true or
    /// unset → its base (unset kept for plugins written before RustPress read it), false → none.
    pub fn archive_slug(&self, base: &str) -> Option<String> {
        if !self.has_pretty_address() {
            return None;
        }
        match &self.has_archive {
            serde_json::Value::Bool(false) => None,
            serde_json::Value::String(s) => {
                let s = s.trim_matches('/');
                let ok = !s.is_empty() && s.len() <= 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/')) && !s.contains("//");
                Some(if ok { s.to_ascii_lowercase() } else { base.to_string() })
            }
            _ => Some(base.to_string()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PostType {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub singular: String,
    #[serde(default = "yes")]
    pub public: bool,
    #[serde(default)]
    pub hierarchical: bool,
    #[serde(default = "yes")]
    pub show_ui: bool,
    /// In the REST API (/wp/v2/types and its own route); unset: when public or shown in the admin.
    /// A type hidden from the admin menu (a shop's products, variations, coupons) can still have it.
    #[serde(default)]
    pub show_in_rest: Option<bool>,
    #[serde(default)]
    pub rest_base: String,
    #[serde(default = "default_supports")]
    pub supports: Vec<String>,
    #[serde(default)]
    pub taxonomies: Vec<String>,
    /// WordPress's has_archive: true, false, or the archive's own address ("shop"). Unset: an
    /// archive at the type's base.
    #[serde(default)]
    pub has_archive: serde_json::Value,
    /// Pages for visitors. Unset: follows `public`, as in WordPress.
    #[serde(default, deserialize_with = "loose_bool")]
    pub publicly_queryable: Option<bool>,
    /// Left out of the site's search. Unset: when not public, as in WordPress.
    #[serde(default, deserialize_with = "loose_bool")]
    pub exclude_from_search: Option<bool>,
    /// `false`: no ?type=slug address (WordPress's query_var).
    #[serde(default)]
    pub query_var: serde_json::Value,
    #[serde(default)]
    pub rewrite_slug: String,
    /// What a plugin passed as `rewrite` ({slug: "product"}); read into `rewrite_slug`.
    #[serde(default, skip_serializing)]
    pub rewrite: serde_json::Value,
    #[serde(default)]
    pub menu_icon: String,
    /// WordPress's show_in_menu: false (screens without a menu entry), or a parent menu ("woocommerce",
    /// "tools.php", "edit.php?post_type=product") to sit under. Unset or true: its own menu.
    #[serde(default)]
    pub show_in_menu: serde_json::Value,
    /// Its own menu's place (WordPress positions: 5 Posts, 20 Pages, 60 Appearance…).
    #[serde(default, deserialize_with = "loose_number")]
    pub menu_position: Option<f64>,
    /// Capabilities like a WordPress custom type: "product" → edit_products, edit_others_products,
    /// publish_products… (empty: the posts' capabilities; "page": the pages').
    #[serde(default, deserialize_with = "string_or_first")]
    pub capability_type: String,
    /// The plural of an array capability_type (["story", "stories"]); empty: capability_type + "s".
    #[serde(default)]
    pub capability_plural: String,
    /// WordPress's `capabilities`: a generic capability to the type's own ("create_posts" →
    /// "do_not_allow", "edit_posts" → "manage_shop"). Unset ones follow capability_type.
    #[serde(default, deserialize_with = "string_map")]
    pub capabilities: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub source: String,
}

fn yes() -> bool {
    true
}

/// capability_type as WordPress takes it: "product" or ["story", "stories"]. An array comes in
/// as "story\nstories"; register_post_type splits off the plural.
fn string_or_first<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => s,
        serde_json::Value::Array(a) => a.iter().take(2).filter_map(|v| v.as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    })
}

// Plugin arguments as PHP and JavaScript code passes them ("25", 1, "1"): a value of the wrong
// kind is read the way WordPress would, or left unset, never a failed registration.
fn loose_bool<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    use serde_json::Value as V;
    Ok(match V::deserialize(d)? {
        V::Bool(b) => Some(b),
        V::Number(n) => Some(n.as_f64().is_some_and(|f| f != 0.0)),
        V::String(s) => Some(!matches!(s.trim(), "" | "0" | "false")),
        _ => None,
    })
}
fn loose_yes<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(loose_bool(d)?.unwrap_or(true))
}
fn loose_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    use serde_json::Value as V;
    Ok(match V::deserialize(d)? {
        V::Number(n) => n.as_f64(),
        V::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}
fn string_map<'de, D: serde::Deserializer<'de>>(d: D) -> Result<std::collections::BTreeMap<String, String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Object(m) => m.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect(),
        _ => Default::default(),
    })
}
fn default_supports() -> Vec<String> {
    vec!["title".into(), "editor".into(), "author".into(), "excerpt".into(), "thumbnail".into(), "comments".into()]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Taxonomy {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub singular: String,
    #[serde(default)]
    pub object_types: Vec<String>,
    #[serde(default)]
    pub hierarchical: bool,
    #[serde(default = "yes")]
    pub public: bool,
    /// Shown in the admin (its own list screen and under each post type's menu). Unset: follows
    /// `public`, as WordPress does. A taxonomy a plugin manages itself can be public but hidden.
    #[serde(default)]
    pub show_ui: Option<bool>,
    /// Term archives for visitors. Unset: follows `public`, as in WordPress.
    #[serde(default, deserialize_with = "loose_bool")]
    pub publicly_queryable: Option<bool>,
    /// In the REST API (/wp/v2/taxonomies, its own route, the posts' term fields). Unset: when
    /// public or shown in the admin.
    #[serde(default, deserialize_with = "loose_bool")]
    pub show_in_rest: Option<bool>,
    /// `false`: no ?taxonomy=slug address (WordPress's query_var).
    #[serde(default)]
    pub query_var: serde_json::Value,
    /// WordPress's taxonomy `capabilities`: manage_terms, edit_terms, delete_terms, assign_terms to
    /// the capability each needs ("manage_product_terms"). Unset: manage_categories, and
    /// edit_posts to assign.
    #[serde(default, deserialize_with = "string_map")]
    pub capabilities: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub rest_base: String,
    #[serde(default)]
    pub rewrite_slug: String,
    /// What a plugin passed as `rewrite` ({slug: "product"}, or false: no /base/term/ address);
    /// read into `rewrite_slug`.
    #[serde(default)]
    pub rewrite: serde_json::Value,
    #[serde(default)]
    pub source: String,
}

impl Taxonomy {
    /// Whether it appears in the admin. Defaults to `public` when unset, as in WordPress.
    pub fn show_ui(&self) -> bool {
        self.show_ui.unwrap_or(self.public)
    }
    /// Visitors may open its term archives (publicly_queryable, default `public`).
    pub fn queryable(&self) -> bool {
        self.publicly_queryable.unwrap_or(self.public)
    }
    /// Answers ?taxonomy=slug.
    pub fn has_query_var(&self) -> bool {
        self.queryable() && self.query_var != serde_json::Value::Bool(false)
    }
    /// Answers /base/term/.
    pub fn has_pretty_address(&self) -> bool {
        self.queryable() && self.rewrite != serde_json::Value::Bool(false)
    }
    /// Listed in /wp/v2/taxonomies with its own route (who may read is checked per route).
    pub fn in_rest(&self) -> bool {
        self.show_in_rest.unwrap_or(self.public || self.show_ui())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AdminPage {
    pub slug: String,
    pub title: String,
    pub menu_title: String,
    /// Label of the menu's first sub-item; empty: the menu title.
    pub submenu_title: String,
    pub capability: String,
    pub parent: String,
    pub top_level: bool,
    pub icon: String,
    pub position: Option<f64>,
    pub fullscreen: bool,
    /// A settings screen the core draws and saves (sections of fields, each an option).
    pub settings: Vec<crate::fields::MetaBox>,
    pub description: String,
    pub source: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PluginRoute {
    pub namespace: String,
    pub route: String,
    pub methods: Vec<String>,
    pub source: String,
    #[serde(skip)]
    pub pattern: Option<regex::Regex>,
    pub csrf: bool,
}

/// A public address a plugin answers at the site root (`/sitemap.xml`, `/feeds/{name}.json`).
#[derive(Clone, Debug, Serialize)]
pub struct PluginPage {
    pub path: String,
    pub methods: Vec<String>,
    pub source: String,
    pub csrf: bool,
}

/// A tool a plugin offers the site's AI agents and MCP clients (`my_shop__create_product`).
#[derive(Clone, Debug, Serialize)]
pub struct PluginAiTool {
    /// Exposed name: `<slug with _>__<tool>`.
    pub name: String,
    /// The plugin's own name for it.
    pub tool: String,
    pub description: String,
    pub schema: Value,
    /// read (runs at once), draft (runs at once; may only create drafts or workspace data),
    /// ask (becomes a proposal the owner approves).
    pub risk: String,
    /// The agent ability needed: content or site.
    pub ability: String,
    pub source: String,
}

/// A post status a plugin adds (an order's `wc-processing`, a ticket's `support_open`). Never
/// public: posts in it are seen only by people who may edit them, like drafts.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PostStatus {
    pub name: String,
    #[serde(default)]
    pub label: String,
    /// The post types it applies to; empty: any type.
    #[serde(default)]
    pub post_types: Vec<String>,
    /// Counted in the admin list's "All" view.
    #[serde(default = "yes")]
    pub show_in_admin_all_list: bool,
    /// Has its own link above the admin list ("Processing (3)").
    #[serde(default = "yes", deserialize_with = "loose_yes")]
    pub show_in_admin_status_list: bool,
    /// What a plugin asked for (WordPress's public/private/protected): plugin statuses are never
    /// public here, so asking makes a note on the Plugins screen.
    #[serde(default, skip_serializing, deserialize_with = "loose_bool")]
    pub public: Option<bool>,
    #[serde(default)]
    pub source: String,
}

/// A template a plugin offers in the editor's Template list (a page builder's full-width or
/// canvas layout, a landing page): `templates/<file>` in the plugin's folder.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageTemplate {
    /// File name inside the plugin's `templates/` folder (`landing.html`).
    pub file: String,
    #[serde(default)]
    pub label: String,
    /// The post types it is offered for; empty: pages.
    #[serde(default)]
    pub post_types: Vec<String>,
    #[serde(default)]
    pub source: String,
}

impl PageTemplate {
    /// What `_wp_page_template` stores for it.
    pub fn value(&self) -> String {
        format!("plugins/{}/templates/{}", self.source, self.file)
    }
    pub fn applies_to(&self, post_type: &str) -> bool {
        if self.post_types.is_empty() {
            post_type == "page"
        } else {
            self.post_types.iter().any(|t| t == post_type)
        }
    }
}

/// Registered post types, taxonomies, shortcodes, dynamic blocks, admin pages, routes and public addresses.
#[derive(Default)]
pub struct Registry {
    pub post_statuses: Vec<PostStatus>,
    pub page_templates: Vec<PageTemplate>,
    pub pages: Vec<PluginPage>,
    pub ai_tools: Vec<PluginAiTool>,
    pub meta_boxes: Vec<crate::fields::MetaBox>,
    pub assets: Vec<crate::assets::Asset>,
    pub registered_meta: Vec<crate::fields::RegisteredMeta>,
    /// register_meta('comment', …): typed and in the comments REST API when show_in_rest.
    pub comment_meta: Vec<crate::fields::RegisteredMeta>,
    pub post_types: Vec<PostType>,
    pub taxonomies: Vec<Taxonomy>,
    pub shortcodes: HashMap<String, Callback>,
    pub blocks: HashMap<String, Callback>,
    pub block_types: Vec<crate::blocks::BlockType>,
    pub rewrite_rules: Vec<crate::rewrite::Rule>,
    /// Plugins' add_rewrite_endpoint (/my-account/orders/).
    pub endpoints: Vec<crate::rewrite::Endpoint>,
    /// Plugins' address maps (rp.addLinkRewrite): applied to links and to incoming addresses.
    pub link_maps: Vec<crate::permalinks::LinkMap>,
    pub dashboard_widgets: Vec<crate::plugins::DashboardWidgetDecl>,
    /// Query variables plugins registered: (name, plugin).
    pub query_vars: Vec<(String, String)>,
    /// admin-ajax actions exempt from the CSRF check: (action, plugin).
    pub csrf_except_ajax: Vec<(String, String)>,
    pub admin_pages: Vec<AdminPage>,
    pub routes: Vec<PluginRoute>,
}

impl Registry {
    pub fn post_type(&self, name: &str) -> Option<PostType> {
        self.post_types.iter().find(|p| p.name == name).cloned()
    }
    pub fn taxonomy(&self, name: &str) -> Option<Taxonomy> {
        self.taxonomies.iter().find(|t| t.name == name).cloned()
    }
    pub fn register_post_type(&mut self, mut pt: PostType) {
        if pt.singular.is_empty() {
            pt.singular = pt.label.trim_end_matches('s').to_string();
        }
        if pt.rest_base.is_empty() {
            pt.rest_base = pt.name.clone();
        }
        if pt.rewrite_slug.is_empty() {
            pt.rewrite_slug = crate::permalinks::requested(&pt.rewrite).unwrap_or_else(|| pt.name.clone());
        }
        if let Some((one, many)) = pt.capability_type.split_once('\n') {
            (pt.capability_plural, pt.capability_type) = (many.to_string(), one.to_string());
        }
        self.post_types.retain(|p| p.name != pt.name);
        self.post_types.push(pt);
    }
    pub fn register_taxonomy(&mut self, mut tx: Taxonomy) {
        if tx.singular.is_empty() {
            tx.singular = tx.label.trim_end_matches('s').to_string();
        }
        if tx.rest_base.is_empty() {
            tx.rest_base = tx.name.clone();
        }
        if tx.rewrite_slug.is_empty() {
            tx.rewrite_slug = crate::permalinks::requested(&tx.rewrite).unwrap_or_else(|| tx.name.clone());
        }
        self.taxonomies.retain(|t| t.name != tx.name);
        self.taxonomies.push(tx);
    }
    /// A plugin's status that posts of this type may have.
    pub fn post_status(&self, name: &str, post_type: &str) -> Option<&PostStatus> {
        self.statuses_for(post_type).into_iter().find(|s| s.name == name)
    }
    /// Plugin statuses posts of this type may have: those naming the type, and those naming no
    /// type for the types their own plugin registered (WooCommerce's statuses on its orders, not
    /// on every page).
    pub fn statuses_for(&self, post_type: &str) -> Vec<&PostStatus> {
        self.post_statuses
            .iter()
            .filter(|s| if s.post_types.is_empty() { self.post_types.iter().any(|t| t.name == post_type && t.source == s.source) } else { s.post_types.iter().any(|t| t == post_type) })
            .collect()
    }
    pub fn remove_source(&mut self, source: &str) {
        self.post_statuses.retain(|p| p.source != source);
        self.page_templates.retain(|p| p.source != source);
        self.post_types.retain(|p| p.source != source);
        self.taxonomies.retain(|t| t.source != source);
        self.shortcodes.retain(|_, c| !matches!(c, Callback::Plugin(s) if s == source));
        self.blocks.retain(|_, c| !matches!(c, Callback::Plugin(s) if s == source));
        self.block_types.retain(|b| b.source != source);
        self.csrf_except_ajax.retain(|(_, s)| s != source);
        self.rewrite_rules.retain(|r| r.source != source);
        self.endpoints.retain(|e| e.source != source);
        self.link_maps.retain(|r| r.source != source);
        self.dashboard_widgets.retain(|r| r.source != source);
        self.query_vars.retain(|(_, s)| s != source);
        self.admin_pages.retain(|p| p.source != source);
        self.routes.retain(|r| r.source != source);
        self.pages.retain(|r| r.source != source);
        self.ai_tools.retain(|r| r.source != source);
        self.meta_boxes.retain(|r| r.source != source);
        self.assets.retain(|r| r.source != source);
        self.registered_meta.retain(|r| r.source != source);
        self.comment_meta.retain(|r| r.source != source);
    }
}

pub struct App {
    pub cfg: Config,
    pub db: Db,
    pub hooks: Hooks,
    pub registry: RwLock<Registry>,
    pub plugins: PluginManager,
    options: RwLock<Option<HashMap<String, String>>>,
    installed: std::sync::atomic::AtomicBool,
    /// When the options were read from the database (re-read when older than 2 seconds, so changes
    /// from the command line or another program sharing the database show up).
    options_at: parking_lot::Mutex<Option<std::time::Instant>>,
    /// Read-only mode: tables the database doesn't have (nothing is created; what needs them is off).
    missing_tables: OnceLock<Vec<&'static str>>,
}

/// Tables a site can't be shown without (read-only mode refuses to start when one is missing).
const REQUIRED_TABLES: &[&str] = &["options", "users", "posts", "postmeta", "terms", "term_taxonomy", "term_relationships"];

pub type AppRef = Arc<App>;

/// Per-request state, kept on the worker thread that serves the request.
#[derive(Clone, Default)]
pub struct RequestCtx {
    pub user_id: i64,
    pub is_admin: bool,
    /// Rendering for a static export: links become root-relative, or start with `export_base`.
    pub export: bool,
    /// The exported site's public address (`https://example.com`, `https://me.github.io/blog`);
    /// empty: root-relative links.
    pub export_base: String,
    /// Acting on behalf of a plugin (its token authenticated the call).
    pub plugin: Option<String>,
    /// Safe mode for this request (an administrator's safe-mode cookie).
    pub safe: bool,
}

thread_local! {
    static CTX: RefCell<RequestCtx> = RefCell::new(RequestCtx::default());
    /// Cookies of the request being served (post passwords, comment authors).
    pub static REQUEST_COOKIES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// The login session token of the request (nonces are tied to it).
    pub static SESSION_TOKEN: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn session_token() -> String {
    SESSION_TOKEN.with(|t| t.borrow().clone())
}

pub fn ctx() -> RequestCtx {
    CTX.with(|c| c.borrow().clone())
}
pub fn set_ctx(c: RequestCtx) {
    CTX.with(|x| *x.borrow_mut() = c);
}
pub fn current_user_id() -> i64 {
    CTX.with(|c| c.borrow().user_id)
}

/// Sets the request context until the guard drops, then puts the caller's back (even on panic).
#[must_use]
pub struct CtxGuard(Option<RequestCtx>);
impl Drop for CtxGuard {
    fn drop(&mut self) {
        if let Some(c) = self.0.take() {
            set_ctx(c);
        }
    }
}
pub fn swap_ctx(c: RequestCtx) -> CtxGuard {
    let prev = ctx();
    set_ctx(c);
    CtxGuard(Some(prev))
}
pub fn set_current_user(id: i64) {
    CTX.with(|c| c.borrow_mut().user_id = id);
}

impl App {
    pub fn new(cfg: Config) -> crate::config::anyhow_lite::Result<AppRef> {
        let ro = cfg.read_only;
        // Read-only mode writes nothing in the content folder: the log goes to standard error only.
        if !ro {
            crate::logs::init(&cfg.content_path(), cfg.log_max_lines);
        }
        let mut db = Db::open_with(&cfg.database_url, &cfg.root, &cfg.table_prefix, ro).map_err(crate::config::anyhow_lite::err)?;
        // A config that never named a prefix comes from before `rp_` was the default: keep using
        // the site's existing `wp_` tables.
        if cfg.prefix_from_default && !db.table_exists("options") {
            db.prefix = "wp_".into();
            if !db.table_exists("options") {
                db.prefix = cfg.table_prefix.clone();
            }
        }
        let plugins = PluginManager::new(&cfg);
        let app = Arc::new(App {
            cfg,
            db,
            hooks: Hooks::default(),
            registry: RwLock::new(Registry::default()),
            plugins,
            options: RwLock::new(None),
            installed: Default::default(),
            options_at: parking_lot::Mutex::new(None),
            missing_tables: OnceLock::new(),
        });
        crate::defaults::register_core(&app);
        if !ro {
            crate::plugins::ensure_bundled(&app);
        }
        if ro && !app.is_installed() {
            return Err(crate::config::anyhow_lite::err(format!(
                "read-only mode: this database has no site to show (no {p}options or {p}users table, or no users). Check database_url and table_prefix in the config.",
                p = app.db.prefix
            )));
        }
        if app.is_installed() {
            if ro {
                // Nothing is created: a missing table turns off what needs it, or stops the start
                // when pages can't be shown without it.
                let missing: Vec<&'static str> = crate::db::TABLES.iter().copied().filter(|t| !app.db.table_exists(t)).collect();
                if let Some(t) = missing.iter().find(|t| REQUIRED_TABLES.contains(t)) {
                    return Err(crate::config::anyhow_lite::err(format!("read-only mode: the table {}{t} is missing, and the site can't be shown without it.", app.db.prefix)));
                }
                if !missing.is_empty() {
                    eprintln!("Read-only mode: tables not in this database (what needs them is off): {}", missing.iter().map(|t| format!("{}{t}", app.db.prefix)).collect::<Vec<_>>().join(", "));
                }
                let _ = app.missing_tables.set(missing);
            } else {
                app.db.create_schema().map_err(crate::config::anyhow_lite::err)?; // add any table that is missing
                crate::themes::ensure_bundled(&app);
            }
            if crate::safe_mode::global() || app.cfg.safe_mode || crate::config::env("RP_SAFE_MODE", "WP_RS_SAFE_MODE").is_some() {
                crate::safe_mode::enable_global();
                eprintln!("Safe mode: plugins are not loaded and the default theme is used.");
            } else {
                // Plugin programs' sandbox and settings read the running app: known before they start.
                crate::ai::set_app(&app);
                app.plugins.load_active(&app);
            }
            // Only the core's callbacks: a plugin answering `init` here could call back into a site
            // that isn't listening yet (and under CGI, start another copy of it). Plugins get
            // plugins_loaded/init with their first request.
            hooks::do_action_native(&app, "plugins_loaded", &[]);
            hooks::do_action_native(&app, "init", &[]);
        }
        Ok(app)
    }

    /// Read-only ("shadow") mode: the database and content folder are never changed.
    pub fn read_only(&self) -> bool {
        self.cfg.read_only
    }

    /// Read-only mode: the database lacks this RustPress table (nothing is created then).
    pub fn table_missing(&self, name: &str) -> bool {
        self.missing_tables.get().is_some_and(|m| m.contains(&name))
    }

    pub fn is_installed(&self) -> bool {
        // Once installed, a site stays installed for the life of the process (a database switch
        // restarts it), so this is only checked until it's true.
        if self.installed.load(std::sync::atomic::Ordering::Relaxed) {
            return true;
        }
        let yes = self.db.table_exists("options") && self.db.table_exists("users") && self.db.query_i64("SELECT COUNT(*) FROM {users}", &[]) > 0;
        if yes {
            self.installed.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        yes
    }

    /// Write to the site log (Tools › Logs); level and source are worked out from the message.
    pub fn log(&self, msg: &str) {
        let (level, source) = crate::logs::classify(msg);
        crate::logs::write(level, &source, msg);
    }

    // ---------------------------------------------------------------- options

    fn load_options(&self) {
        let mut map = HashMap::new();
        if self.db.table_exists("options") {
            for r in self.db.rows("SELECT option_name, option_value FROM {options}", &[]) {
                map.insert(r.str(0), r.str(1));
            }
        }
        *self.options.write() = Some(map);
        *self.options_at.lock() = Some(std::time::Instant::now());
    }

    pub fn reload_options(&self) {
        *self.options.write() = None;
    }

    /// get_option(): raw string value, with the `option_{name}` filter applied.
    pub fn option(&self, name: &str) -> Option<String> {
        let stale = self.options_at.lock().is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(2));
        if self.options.read().is_none() || stale {
            self.load_options();
        }
        let v = self.options.read().as_ref().and_then(|m| m.get(name).cloned());
        if !self.hooks.may_filter_options() {
            return v;
        }
        let hook = format!("option_{name}");
        if self.hooks.has(&hook) {
            return match hooks::apply_filters(self, &hook, v.map(Value::String).unwrap_or(Value::Null), &[Value::String(name.into())]) {
                Value::String(s) => Some(s),
                Value::Null => None,
                other => Some(other.to_string()),
            };
        }
        v
    }

    pub fn opt(&self, name: &str) -> String {
        self.option(name).unwrap_or_default()
    }

    pub fn opt_i64(&self, name: &str, default: i64) -> i64 {
        self.option(name).and_then(|v| v.trim().parse().ok()).unwrap_or(default)
    }

    pub fn opt_bool(&self, name: &str) -> bool {
        matches!(self.opt(name).as_str(), "1" | "true" | "yes" | "open")
    }

    /// An option holding structured data: JSON (how RustPress stores it) or PHP-serialized
    /// (how an existing WordPress database stores it).
    pub fn opt_json(&self, name: &str) -> Value {
        self.option(name).map(|v| crate::util::maybe_unserialize(&v)).unwrap_or(Value::Null)
    }

    /// update_option() (adds it when missing). Fires `update_option_{name}`.
    pub fn update_option(&self, name: &str, value: &str) {
        if self.read_only() {
            return; // nothing is saved (and no hooks fire for a change that didn't happen)
        }
        let old = self.option(name);
        let value = crate::hooks::filter_str(self, &format!("pre_update_option_{name}"), value, &[]);
        // Saving the same value again (themes and plugins often do on every visit) changes nothing.
        if old.as_deref() == Some(value.as_str()) {
            return;
        }
        if !crate::pagecache::option_is_internal(name) {
            crate::pagecache::content_changed_by(&format!("setting {name}"));
            crate::headless::option_changed(self, name);
        }
        // Update, else add; option_name is unique, so a request that adds it at the same moment
        // makes this insert fail, and the value is then written over it.
        let n = self.db.execute("UPDATE {options} SET option_value=?1 WHERE option_name=?2", &params![value, name]).unwrap_or(0);
        if n == 0 && self.db.insert("INSERT INTO {options} (option_name, option_value, autoload) VALUES (?1, ?2, 'yes')", &params![name, value]).is_err() {
            let _ = self.db.execute("UPDATE {options} SET option_value=?1 WHERE option_name=?2", &params![value, name]);
        }
        if let Some(m) = self.options.write().as_mut() {
            m.insert(name.to_string(), value.clone());
        }
        if old.as_deref() != Some(value.as_str()) {
            // added_option / updated_option for every setting except the core's bookkeeping.
            if !crate::pagecache::option_is_internal(name) {
                let generic = if old.is_none() { "added_option" } else { "updated_option" };
                if self.hooks.has(generic) {
                    hooks::do_action(self, generic, &[json!(name), old.clone().map(Value::String).unwrap_or(Value::Null), Value::String(value.clone())]);
                }
            }
            if name == "siteurl" || name == "home" {
                // Links in content still point at the old address: Settings › General offers to update them.
                crate::search_replace::address_changed(self, name, old.as_deref().unwrap_or(""), &value);
            }
            hooks::do_action(self, &format!("update_option_{name}"), &[old.map(Value::String).unwrap_or(Value::Null), Value::String(value)]);
        }
    }

    pub fn update_option_json(&self, name: &str, value: &Value) {
        self.update_option(name, &crate::util::php_serialize(value));
    }

    pub fn delete_option(&self, name: &str) {
        if self.read_only() {
            return;
        }
        if !crate::pagecache::option_is_internal(name) {
            crate::pagecache::content_changed_by(&format!("setting {name} deleted"));
            if self.hooks.has("deleted_option") {
                hooks::do_action(self, "deleted_option", &[json!(name)]);
            }
        }
        let _ = self.db.execute("DELETE FROM {options} WHERE option_name=?1", &params![name]);
        if let Some(m) = self.options.write().as_mut() {
            m.remove(name);
        }
    }

    pub fn gmt_offset(&self) -> f64 {
        self.opt("gmt_offset").parse().unwrap_or(0.0)
    }

    // ---------------------------------------------------------------- URLs

    /// home_url(): the public address of the site plus `path`.
    pub fn home_url(&self, path: &str) -> String {
        let c = ctx();
        let base = if c.export { c.export_base } else { url_override(self.opt("home").trim_end_matches('/')) };
        let path = if path.is_empty() { "/" } else { path };
        format!("{base}{}{path}", if path.starts_with('/') { "" } else { "/" })
    }

    /// site_url(): where the software itself (/rp-admin, /rp-login) is served.
    pub fn site_url(&self, path: &str) -> String {
        let c = ctx();
        let base = if c.export { c.export_base } else { url_override(self.opt("siteurl").trim_end_matches('/')) };
        format!("{base}{}{path}", if path.starts_with('/') { "" } else { "/" })
    }

    pub fn admin_url(&self, path: &str) -> String {
        let p = crate::routes::clean_admin(path);
        self.site_url(&format!("{}/{p}", crate::routes::ADMIN))
    }

    /// Where plugins call the REST API: this server's own listening address (so the call stays on
    /// this instance, which knows the plugin's token, even behind a load balancer); the site URL
    /// when nothing is listening (command-line runs).
    pub fn plugin_api_base(&self) -> String {
        LOCAL_API.get().cloned().unwrap_or_else(|| self.rest_url("/"))
    }

    pub fn rest_url(&self, path: &str) -> String {
        self.site_url(&format!("{}/{}", crate::routes::REST, path.trim_start_matches('/')))
    }

    pub fn content_url(&self, path: &str) -> String {
        let path = path.trim_start_matches('/');
        // Media moved to other storage (S3, R2, a CDN): uploads are addressed there.
        if let Some(rest) = path.strip_prefix("uploads/") {
            let base = self.opt("rp_media_url_base");
            if !base.trim().is_empty() {
                return format!("{}/{rest}", base.trim().trim_end_matches('/'));
            }
        }
        self.local_content_url(path)
    }

    /// A content file always served by this site, even when media lives elsewhere: files the
    /// core makes itself (the site icon's sizes), which no storage plugin is told about.
    pub fn local_content_url(&self, path: &str) -> String {
        self.site_url(&format!("{}/{}", self.cfg.content_url_path(), path.trim_start_matches('/')))
    }

    pub fn blogname(&self) -> String {
        self.opt("blogname")
    }

    // A copy, so no read lock is held after: never call these while holding a registry read (a
    // second read on one thread queues behind a plugin waiting to write and never returns).
    pub fn post_type(&self, name: &str) -> Option<PostType> {
        self.registry.read().post_type(name)
    }
    pub fn taxonomy(&self, name: &str) -> Option<Taxonomy> {
        self.registry.read().taxonomy(name)
    }
}

static LOCAL_API: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static SERVED_AT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The address `rp serve` actually listens on for the site (for proxy setup instructions).
pub fn set_served_at(addr: std::net::SocketAddr) {
    let ip = match addr.ip() {
        std::net::IpAddr::V4(ip) if ip.is_unspecified() => "127.0.0.1".to_string(),
        std::net::IpAddr::V6(ip) if ip.is_unspecified() => "[::1]".to_string(),
        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
        std::net::IpAddr::V4(ip) => ip.to_string(),
    };
    let _ = SERVED_AT.set(format!("{ip}:{}", addr.port()));
}

pub fn served_at() -> Option<String> {
    SERVED_AT.get().cloned()
}

/// Record the address this server listens on (see `plugin_api_base`).
pub fn set_local_api(addr: std::net::SocketAddr) {
    let ip = match addr.ip() {
        std::net::IpAddr::V4(ip) if ip.is_unspecified() => "127.0.0.1".to_string(),
        std::net::IpAddr::V6(ip) if ip.is_unspecified() => "[::1]".to_string(),
        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
        std::net::IpAddr::V4(ip) => ip.to_string(),
    };
    let _ = LOCAL_API.set(format!("http://{ip}:{}{}/", addr.port(), crate::routes::REST));
}
