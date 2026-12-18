//! The administration screens (/rp-admin): dashboard, posts and pages, media, comments,
//! categories and tags, appearance, plugins, users, settings, tools and plugin-added pages.

pub(crate) mod ajax;
mod appearance;
pub mod cron_screen;
pub mod database_screen;
pub mod demos_screen;
pub mod directory_publish_screen;
pub mod directory_screen;
pub(crate) mod editor;
pub mod file_editor;
pub mod headless_screen;
pub mod icons;
pub mod import_export;
pub mod logs_screen;
pub mod mail_screen;
pub mod migrate_screen;
pub mod packages;
pub mod plugin_scope;
pub mod privacy_screen;
pub mod publish_screen;
pub mod realtime_screen;
pub mod redirects_screen;
pub(crate) mod screens;
pub mod seo_screen;
pub mod speed_screen;
pub mod theme_options_screen;
pub mod updates_screen;

pub use icons::svg;

use crate::app::{current_user_id, session_token, App, PRODUCT, VERSION};
use crate::hooks;
use crate::http::{Req, Resp};
use crate::posts::PostQuery;
use crate::util::{self, esc_attr, esc_html};
use serde_json::json;

/// The admin stylesheet as written: comments for people, tokens at the top.
/// Minified copy of admin.css (scripts/minify.sh).
pub const CSS: &str = include_str!("../min/admin.css");

/// The admin stylesheet as pages carry it: comments and indentation dropped.
pub fn admin_css() -> &'static str {
    // Minified at build time (scripts/minify.sh); without the version line.
    CSS.split_once('\n').map_or(CSS, |(_, rest)| rest)
}

const ADMIN_JS: &str = include_str!("../min/admin.js");
const ALPINE_JS: &str = include_str!("vendor/alpine.min.js");
/// The block editor, loaded on edit screens only.
pub const BLOCK_EDITOR_JS: &str = include_str!("../min/block-editor.js");
/// Syntax highlighting for code in the AI chat (highlight.js, BSD-3-Clause, VS 2015 theme).
pub const HLJS_JS: &str = include_str!("vendor/highlight.min.js");
pub const HLJS_CSS: &str = include_str!("vendor/hljs-vs2015.min.css");

/// Outside links in the admin (toolbar logo menu, footer): plain links, never fetched.
pub const DOCS_URL: &str = "https://rustpress.witsberry.com/docs/";
pub const COMPANY_URL: &str = "https://witsberry.com";

/// An outside link: a new tab, no referrer, and a hint for screen readers.
pub fn external_link(url: &str, text: &str) -> String {
    format!("<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{}<span class=\"screen-reader-text\"> (opens in a new tab)</span></a>", esc_attr(url), esc_html(text))
}

/// The admin colour schemes users pick in their profile (`admin_color` user meta, as in
/// WordPress). Only the accent changes; each is checked for contrast in light and dark mode
/// (tests::schemes_meet_aa). The first is the default.
pub const SCHEMES: &[(&str, &str)] = &[("rust", "Rust"), ("teal", "Teal"), ("ocean", "Ocean"), ("plum", "Plum"), ("graphite", "Graphite")];

/// A user's scheme, from the fixed list only (unknown values, and WordPress's "fresh", are Rust).
pub fn scheme_of(app: &App, uid: i64) -> &'static str {
    let v = app.user_meta(uid, "admin_color");
    SCHEMES.iter().find(|(k, _)| *k == v).map(|(k, _)| *k).unwrap_or(SCHEMES[0].0)
}

/// Light or dark admin (`admin_mode` user meta). "system" follows the device; the first is the
/// default.
pub const MODES: &[(&str, &str)] = &[("system", "Match system"), ("light", "Light"), ("dark", "Dark")];

/// A user's mode, from the fixed list only.
pub fn mode_of(app: &App, uid: i64) -> &'static str {
    let v = app.user_meta(uid, "admin_mode");
    MODES.iter().find(|(k, _)| *k == v).map(|(k, _)| *k).unwrap_or(MODES[0].0)
}

/// The stylesheet for a mode: the dark tokens always (dark), never (light), or when the device
/// is in dark mode (system). One stylesheet, so plugins' tokens follow too.
pub fn admin_css_for(mode: &str) -> &'static str {
    const WHEN_DARK: &str = "@media (prefers-color-scheme:dark){";
    static DARK: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| admin_css().replacen(WHEN_DARK, "@media all{", 1));
    static LIGHT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| admin_css().replacen(WHEN_DARK, "@media not all{", 1));
    match mode {
        "dark" => DARK.as_str(),
        "light" => LIGHT.as_str(),
        _ => admin_css(),
    }
}

/// Version tag for script URLs, so browsers fetch new scripts after an update.
/// Changes whenever the admin script or styles change (they are cached for a year).
pub fn asset_ver() -> String {
    static VER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| crate::util::sha256_hex(format!("{ADMIN_JS}{CSS}{BLOCK_EDITOR_JS}{}", crate::app::VERSION).as_bytes())[..8].to_string());
    VER.clone()
}

/// Context for one admin screen.
pub struct Screen<'a> {
    pub app: &'a App,
    pub req: &'a Req,
    pub uid: i64,
}

impl Screen<'_> {
    pub fn can(&self, cap: &str) -> bool {
        self.app.current_user_can(cap)
    }
    pub fn can_for(&self, cap: &str, id: i64) -> bool {
        self.app.current_user_can_for(cap, id)
    }
    pub fn nonce(&self, action: &str) -> String {
        self.app.create_nonce(action, self.uid, &session_token())
    }
    /// wp_nonce_field()
    pub fn nonce_field(&self, action: &str) -> String {
        format!("<input type=\"hidden\" name=\"_wpnonce\" value=\"{}\">", self.nonce(action))
    }
    /// check_admin_referer()
    pub fn check(&self, action: &str) -> bool {
        self.app.verify_nonce(&self.req.param("_wpnonce"), action, self.uid, &session_token())
    }
    pub fn url(&self, path: &str) -> String {
        self.app.admin_url(path)
    }
    /// An admin URL with a nonce, for GET actions (trash, activate…).
    pub fn action_url(&self, path: &str, action: &str) -> String {
        util::add_query_arg(&self.url(path), "_wpnonce", &self.nonce(action))
    }
}

pub fn die_forbidden(app: &App) -> Resp {
    crate::login::die(app, "Sorry, you are not allowed to access this page.", "<p>Sorry, you are not allowed to access this page.</p>", 403)
}

pub fn expired(app: &App) -> Resp {
    crate::login::die(app, "Something went wrong.", "<p>The link you followed has expired. <a href=\"javascript:history.back()\">Please try again.</a></p>", 403)
}

/// Route a /rp-admin/ request.
/// Admin requests in the user's language (and direction).
pub fn handle(app: &App, req: &Req) -> Resp {
    let locale = crate::i18n::user_locale(app, current_user_id());
    let r = {
        let _lang = crate::i18n::scope(locale.clone());
        handle_inner(app, req)
    };
    crate::i18n::localize_resp(app, r, &locale)
}

fn handle_inner(app: &App, req: &Req) -> Resp {
    // Scripts and admin-ajax.php answer before the login check (admin-ajax has its own rules).
    match req.path.as_str() {
        "/rp-admin/js/alpine.min.js" => return Resp::new(200, "application/javascript; charset=UTF-8", ALPINE_JS).header("Cache-Control", "public, max-age=31536000, immutable"),
        "/rp-admin/js/admin.js" => return Resp::new(200, "application/javascript; charset=UTF-8", ADMIN_JS).header("Cache-Control", "public, max-age=31536000, immutable"),
        "/rp-admin/js/block-editor.js" => return Resp::new(200, "application/javascript; charset=UTF-8", BLOCK_EDITOR_JS).header("Cache-Control", "public, max-age=31536000, immutable"),
        // WordPress block styles (layouts, columns, buttons…) for the editor canvas.
        "/rp-admin/css/core-blocks.css" => return Resp::new(200, "text/css; charset=UTF-8", crate::convert::css::CORE_BLOCKS).header("Cache-Control", "public, max-age=31536000, immutable"),
        // A plugin's or theme's stylesheet mirrored for right-to-left pages.
        "/rp-admin/css-rtl" => {
            return match crate::i18n::rtl_css_body(app, &req.get.str("f")) {
                Some(css) => Resp::new(200, "text/css; charset=UTF-8", css.as_bytes().to_vec()).header("Cache-Control", "public, max-age=31536000, immutable"),
                None => Resp::new(404, "text/plain; charset=UTF-8", "Not found"),
            };
        }
        // The admin's translations for text scripts add (its address carries their fingerprint).
        "/rp-admin/js/i18n.js" => {
            let locale = crate::i18n::clean(&req.get.str("l")).unwrap_or_default();
            let (_, body) = crate::i18n::admin_script_body(app, &locale);
            return Resp::new(200, "application/javascript; charset=UTF-8", body.as_bytes().to_vec()).header("Cache-Control", "public, max-age=31536000, immutable");
        }
        // The theme and plugin file editor: CodeMirror, add-ons and the editor in one cached file.
        "/rp-admin/js/file-editor.js" => return file_editor::script_resp(req.header("accept-encoding")),
        "/rp-admin/css/file-editor.css" => return file_editor::styles_resp(req.header("accept-encoding")),
        "/rp-admin/js/highlight.js" => return Resp::new(200, "application/javascript; charset=UTF-8", HLJS_JS).header("Cache-Control", "public, max-age=31536000, immutable"),
        "/rp-admin/ajax" | "/rp-admin/admin-ajax.php" => return ajax::handle(app, req),
        _ => {}
    }
    let uid = current_user_id();
    if uid == 0 {
        let to = format!("{}?redirect_to={}&reauth=1", crate::routes::LOGIN, util::url_encode(&req.full_path()));
        return Resp::redirect(&app.site_url(&to));
    }
    crate::hooks::request_init(app, true);
    let s = Screen { app, req, uid };
    let (file, _) = crate::routes::admin_screen(req.path.trim_start_matches(crate::routes::ADMIN));
    let file = file.as_str();
    // Subscribers only get their profile, as in WordPress. Roles made for a custom content type
    // (a librarian with edit_books) reach that type's screens, which check their own capabilities.
    let custom_editor = (matches!(file, "edit.php" | "post.php" | "post-new.php") && app.custom_type_editor(uid))
        // A taxonomy with its own capabilities (manage_product_terms): its screens check them.
        || (matches!(file, "edit-tags.php" | "term.php") && app.taxonomy(&req.param("taxonomy")).is_some_and(|t| !t.capabilities.is_empty()));
    if !s.can("edit_posts") && !custom_editor && !matches!(file, "profile.php" | "index.php") {
        return die_forbidden(app);
    }
    let resp = match file {
        "index.php" => {
            if !s.can("edit_posts") {
                return Resp::redirect(&s.url("profile.php"));
            }
            dashboard(&s)
        }
        "edit.php" => editor::list(&s),
        "post-new.php" => editor::edit(&s, None),
        "post.php" => editor::post_php(&s),
        "editor-shell" => editor::shell(&s),
        "upload.php" => screens::media_library(&s),
        "media-new.php" => screens::media_new(&s),
        "edit-comments.php" => screens::comments(&s),
        "comment.php" => screens::comment_action(&s),
        "edit-tags.php" => screens::terms(&s),
        "term.php" => screens::term_edit(&s),
        "users.php" => screens::users(&s),
        "user-new.php" => screens::user_new(&s),
        "user-edit.php" => screens::profile(&s, req.param("user_id").parse().unwrap_or(uid)),
        "profile.php" => screens::profile(&s, uid),
        "themes.php" => screens::themes(&s),
        "theme-install.php" => packages::theme_install(&s),
        "theme-editor.php" => file_editor::screen(&s, "theme"),
        "theme-options.php" => theme_options_screen::screen(&s),
        "theme-demos.php" => demos_screen::screen(&s),
        "plugin-editor.php" => file_editor::screen(&s, "plugin"),
        "export.php" => packages::export(&s),
        "directory-asset.php" => directory_screen::asset_route(&s),
        "directory-details.php" => directory_screen::details(&s),
        "nav-menus.php" => appearance::menus_screen(&s),
        "widgets.php" => appearance::widgets_screen(&s),
        "plugins.php" => screens::plugins(&s),
        "plugin-install.php" => screens::plugin_install(&s),
        "options-general.php" | "options-writing.php" | "options-reading.php" | "options-discussion.php" | "options-media.php" | "options-permalink.php" | "options.php" => screens::settings(&s, file),
        "tools.php" | "site-health.php" => screens::tools(&s),
        "cron.php" => cron_screen::screen(&s),
        "redirects.php" => redirects_screen::screen(&s),
        "static-publish.php" => publish_screen::screen(&s),
        "wp-migrate.php" => migrate_screen::screen(&s),
        "options-mail.php" => mail_screen::screen(&s),
        "options-headless.php" => headless_screen::screen(&s),
        "options-speed.php" => speed_screen::screen(&s),
        "options-realtime.php" => realtime_screen::screen(&s),
        "clear-cache" => clear_cache(&s),
        "options-seo.php" => seo_screen::screen(&s),
        "update-core.php" => updates_screen::screen(&s),
        "logs.php" => logs_screen::screen(&s),
        "database.php" => database_screen::screen(&s),
        "plugin-scope.php" => plugin_scope::screen(&s),
        "import.php" => import_export::import(&s),
        "export-content.php" => import_export::export(&s),
        "export-personal-data.php" => privacy_screen::screen(&s, crate::privacy::EXPORT),
        "erase-personal-data.php" => privacy_screen::screen(&s, crate::privacy::ERASE),
        "admin.php" => screens::plugin_page(&s),
        "safe-mode" => safe_mode_toggle(&s),
        "ai" => crate::ai::admin::chat(&s),
        "ai/agents" => crate::ai::admin::agents_screen(&s),
        "ai/changes" => crate::ai::admin::changes_screen(&s),
        "ai/workspace" => crate::ai::admin::workspace_screen(&s),
        "ai/skills" => crate::ai::admin::skills_screen(&s),
        "ai/connections" => crate::ai::connections::screen(&s),
        "ai/tools" => crate::ai::admin::external_tools_screen(&s),
        "ai/memory" => crate::ai::admin::memory_screen(&s),
        "ai/preview" => crate::ai::admin::preview(&s),
        "ai/browser" => crate::ai::admin::browser_screen(&s),
        "install.php" => Resp::redirect(&s.url("")),
        _ => crate::login::die(app, "Not found", "<p>This admin screen does not exist.</p>", 404),
    };
    resp.header("X-Frame-Options", "SAMEORIGIN").header("Cache-Control", "no-store")
}

struct MenuItem {
    title: String,
    url: String,
    /// Admin icon or Lucide name (icons::menu_svg).
    icon: String,
    subs: Vec<(String, String)>,
    badge: i64,
    /// WordPress menu position (2 Dashboard … 80 Settings).
    pos: f64,
}

fn menu(s: &Screen) -> Vec<MenuItem> {
    let app = s.app;
    let mut m = Vec::new();
    let item = |title: &str, file: &str, icon: &str, subs: Vec<(String, String)>| MenuItem { title: title.into(), url: s.url(file), icon: icon.into(), subs, badge: 0, pos: 0.0 };
    if s.can("edit_posts") {
        if s.can("manage_options") {
            let mut d = item("Dashboard", "index.php", "dashboard", vec![("Home".into(), s.url("index.php")), ("Updates".into(), s.url("update-core.php"))]);
            d.badge = crate::update::available(app).is_some() as i64;
            m.push(d);
        } else {
            m.push(item("Dashboard", "index.php", "dashboard", vec![]));
        }
    }
    // Types that sit under another menu (show_in_menu "woocommerce"): added after the plugins' menus.
    let mut under: Vec<(String, (String, String))> = Vec::new();
    // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
    // waits for it, and every later request waits behind that).
    let post_types_snapshot3: Vec<_> = app.registry.read().post_types.iter().filter(|p| p.show_ui && p.name != "attachment").cloned().collect();
    for pt in post_types_snapshot3.iter() {
        // Content types with their own capabilities (capability_type) show for roles that have them.
        if !s.can(&app.type_cap(&pt.name, "edit_posts")) {
            continue;
        }
        let q = if pt.name == "post" { String::new() } else { format!("?post_type={}", pt.name) };
        let mut subs = vec![(format!("All {}", pt.label), s.url(&format!("edit.php{q}")))];
        // A type whose posts come from elsewhere (a shop's orders: create_posts "do_not_allow").
        if s.can(&app.type_cap(&pt.name, "create_posts")) {
            subs.push(("Add New".to_string(), s.url(&format!("post-new.php{q}"))));
        }
        let taxes: Vec<crate::app::Taxonomy> =
            app.registry.read().taxonomies.iter().filter(|t| t.show_ui() && (t.object_types.contains(&pt.name) || pt.taxonomies.contains(&t.name))).cloned().collect();
        for tx in taxes.iter().filter(|t| s.can(&app.tax_cap(&t.name, "manage_terms"))) {
            let extra = if pt.name == "post" { String::new() } else { format!("&post_type={}", pt.name) };
            subs.push((tx.label.clone(), s.url(&format!("edit-tags.php?taxonomy={}{extra}", tx.name))));
        }
        // Content types may name their own icon (menu_icon), as in WordPress.
        let icon: String = match pt.name.as_str() {
            "post" => "post".into(),
            "page" => "page".into(),
            _ => icons::resolve(&pt.menu_icon).unwrap_or_else(|| "folder".into()),
        };
        match &pt.show_in_menu {
            serde_json::Value::Bool(false) => continue,
            serde_json::Value::String(parent) if !parent.is_empty() => {
                under.push((parent.clone(), (pt.label.clone(), s.url(&format!("edit.php{q}")))));
                continue;
            }
            _ => {}
        }
        m.push(MenuItem { title: pt.label.clone(), url: s.url(&format!("edit.php{q}")), icon, subs, badge: 0, pos: pt.menu_position.filter(|p| p.is_finite() && *p > 0.0).unwrap_or(0.0) });
        if pt.name == "post" && s.can("upload_files") {
            m.push(item("Media", "upload.php", "media", vec![("Library".into(), s.url("upload.php")), ("Add New Media File".into(), s.url("media-new.php"))]));
        }
    }
    if s.can("moderate_comments") {
        let held = app.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE comment_approved='0'", &[]);
        let mut c = item("Comments", "edit-comments.php", "comments", vec![]);
        c.badge = held;
        m.push(c);
    }
    if s.can("switch_themes") {
        let mut sub = vec![("Themes".into(), s.url("themes.php")), ("Theme Options".into(), s.url("theme-options.php"))];
        // Only when the active theme ships demos (a folder check, nothing read).
        if s.can("import") && crate::themes::dirs(app).iter().any(|d| d.join("demos").is_dir()) {
            sub.push(("Demos".into(), s.url("theme-demos.php")));
        }
        sub.extend([
            ("Add New Theme".into(), s.url("theme-install.php")),
            ("Theme File Editor".into(), s.url("theme-editor.php")),
            ("Menus".into(), s.url("nav-menus.php")),
            ("Widgets".into(), s.url("widgets.php")),
        ]);
        m.push(item("Appearance", "themes.php", "appearance", sub));
    }
    if s.can("manage_options") {
        let mut ai_item = item(
            "AI",
            "ai",
            "ai",
            vec![
                ("Chat".into(), s.url("ai")),
                ("Agents".into(), s.url("ai/agents")),
                ("Skills".into(), s.url("ai/skills")),
                ("Memory".into(), s.url("ai/memory")),
                ("Changes".into(), s.url("ai/changes")),
                ("Workspace".into(), s.url("ai/workspace")),
                ("External tools".into(), s.url("ai/tools")),
                ("Browser".into(), s.url("ai/browser")),
                ("Connections".into(), s.url("ai/connections")),
            ],
        );
        // Changes waiting for approval plus chats with replies the owner hasn't read.
        ai_item.badge = (crate::ai::changes::pending_count(app) + crate::ai::agent::unread_chats(app, crate::app::current_user_id())) as i64;
        m.push(ai_item);
    }
    if s.can("activate_plugins") {
        let mut subs = vec![("Installed Plugins".to_string(), s.url("plugins.php"))];
        if s.can("install_plugins") && !app.cfg.disallow_file_mods {
            subs.push(("Add New Plugin".to_string(), s.url("plugin-install.php")));
            if !app.cfg.disallow_file_edit && s.can("manage_options") {
                subs.push(("Plugin File Editor".to_string(), s.url("plugin-editor.php")));
            }
        }
        m.push(item("Plugins", "plugins.php", "plugins", subs));
    }
    if s.can("list_users") {
        m.push(item("Users", "users.php", "users", vec![("All Users".into(), s.url("users.php")), ("Add New User".into(), s.url("user-new.php")), ("Profile".into(), s.url("profile.php"))]));
    } else {
        m.push(item("Profile", "profile.php", "user", vec![]));
    }
    if s.can("manage_options") {
        m.push(item(
            "Tools",
            "tools.php",
            "tools",
            vec![
                ("Site Health".into(), s.url("tools.php")),
                ("Logs".into(), s.url("logs.php")),
                ("Database".into(), s.url("database.php")),
                ("Scheduled tasks".into(), s.url("cron.php")),
                ("Redirects".into(), s.url("redirects.php")),
                ("Static publishing".into(), s.url("static-publish.php")),
                ("Import".into(), s.url("import.php")),
                ("Migrate from WordPress".into(), s.url("wp-migrate.php")),
                ("Export".into(), s.url("export-content.php")),
                ("Export Personal Data".into(), s.url("export-personal-data.php")),
                ("Erase Personal Data".into(), s.url("erase-personal-data.php")),
            ],
        ));
        m.push(item(
            "Settings",
            "options-general.php",
            "settings",
            ["General", "Writing", "Reading", "Discussion", "Media", "Permalinks", "SEO", "Speed", "Email", "Headless", "Realtime"]
                .iter()
                .map(|n| {
                    (
                        n.to_string(),
                        s.url(&format!(
                            "options-{}.php",
                            match *n {
                                "Permalinks" => "permalink".to_string(),
                                "Email" => "mail".to_string(),
                                _ => n.to_lowercase(),
                            }
                        )),
                    )
                })
                .collect(),
        ));
    }
    // WordPress's positions for the core menus; content types keep their place after Pages.
    let mut after_pages = 20.0;
    for it in m.iter_mut() {
        it.pos = match it.title.as_str() {
            "Dashboard" => 2.0,
            "Posts" => 5.0,
            "Media" => 10.0,
            "Pages" => 20.0,
            "Comments" => 25.0,
            "AI" => 58.0,
            "Appearance" => 60.0,
            "Plugins" => 65.0,
            "Users" | "Profile" => 70.0,
            "Tools" => 75.0,
            "Settings" => 80.0,
            // A content type's own menu_position.
            _ if it.pos > 0.0 => it.pos,
            _ => {
                after_pages += 0.01;
                after_pages
            }
        };
    }
    plugin_menus(s, &mut m);
    for (parent, entry) in under {
        let target = if crate::routes::is_core_admin(&parent) { s.url(&parent) } else { s.url(&format!("admin.php?page={parent}")) };
        match m.iter_mut().find(|g| g.url == target) {
            Some(g) => {
                if g.subs.is_empty() {
                    g.subs.push((g.title.clone(), g.url.clone()));
                }
                g.subs.push(entry);
            }
            // The menu it belongs to isn't shown to this user: its own entry.
            None => m.push(MenuItem { title: entry.0, url: entry.1, icon: "folder".into(), subs: vec![], badge: 0, pos: 99.0 }),
        }
    }
    m.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    m
}

/// Plugin admin pages: menus of their own (add_menu_page), items under a core menu or another
/// plugin's menu (add_submenu_page, add_options_page…), or under Plugins.
fn plugin_menus(s: &Screen, m: &mut Vec<MenuItem>) {
    let all: Vec<crate::app::AdminPage> = s.app.registry.read().admin_pages.clone();
    let pages: Vec<crate::app::AdminPage> = all.into_iter().filter(|p| s.can(&p.capability)).collect();
    let link = |slug: &str| s.url(&format!("admin.php?page={slug}"));
    for p in pages.iter().filter(|p| p.top_level) {
        m.push(MenuItem {
            title: p.menu_title.clone(),
            url: link(&p.slug),
            icon: icons::resolve(&p.icon).unwrap_or_else(|| "plugins".into()),
            subs: vec![(if p.submenu_title.is_empty() { p.menu_title.clone() } else { p.submenu_title.clone() }, link(&p.slug))],
            badge: 0,
            pos: p.position.unwrap_or(99.0),
        });
    }
    // parent "none": reachable by its address only (a builder opened from "Edit with …" links).
    for p in pages.iter().filter(|p| !p.top_level && p.parent != "none") {
        let target = if p.parent.is_empty() {
            s.url("plugins.php")
        } else if crate::routes::is_core_admin(&p.parent) {
            s.url(&p.parent)
        } else {
            link(&p.parent)
        };
        let entry = (p.menu_title.clone(), link(&p.slug));
        match m.iter_mut().find(|g| g.url == target) {
            Some(g) => {
                if g.subs.is_empty() {
                    g.subs.push((g.title.clone(), g.url.clone()));
                }
                g.subs.push(entry);
            }
            // The menu it belongs to isn't shown to this user: its own entry.
            None => m.push(MenuItem {
                title: p.menu_title.clone(),
                url: link(&p.slug),
                icon: icons::resolve(&p.icon).unwrap_or_else(|| "plugins".into()),
                subs: vec![],
                badge: 0,
                pos: p.position.unwrap_or(99.0),
            }),
        }
    }
}

/// A URL as (path, query pairs), without scheme and host.
fn url_parts(u: &str) -> (String, Vec<(String, String)>) {
    let u = u.replace("&amp;", "&");
    let rest = match u.split_once("://") {
        Some((_, r)) => r.find('/').map(|i| r[i..].to_string()).unwrap_or_else(|| "/".into()),
        None => u.to_string(),
    };
    let (path, query) = rest.split_once('?').unwrap_or((&rest, ""));
    let path = path.trim_end_matches('/').to_string();
    let q = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (k.to_string(), crate::util::url_decode(v))
        })
        .collect();
    (path, q)
}

/// Query arguments that pick a different screen (Posts vs Pages, Categories vs Tags, a plugin's
/// page): they must agree on both sides. Others (paged, s, orderby, day…) only narrow a screen.
const SCREEN_ARGS: &[&str] = &["post_type", "taxonomy", "page"];

/// How well `item` (a menu link) describes `target` (an address): None if it doesn't, else a
/// score (more matching arguments and a longer path win).
fn menu_score(item: &(String, Vec<(String, String)>), target: &(String, Vec<(String, String)>)) -> Option<usize> {
    if item.0 != target.0 {
        return None;
    }
    let get = |q: &[(String, String)], k: &str| q.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
    for (k, v) in &item.1 {
        if get(&target.1, k).as_deref() != Some(v.as_str()) {
            return None;
        }
    }
    for k in SCREEN_ARGS {
        if get(&target.1, k).is_some() && get(&item.1, k).is_none() {
            // `post_type=post` is what a plain Posts link means.
            if !(*k == "post_type" && get(&target.1, k).as_deref() == Some("post")) {
                return None;
            }
        }
    }
    Some(item.1.len() * 1000 + item.0.len())
}

/// Which menu group and item are the current screen. One rule for every screen, the core's and
/// plugins': the best-matching link for the address; else for the screen's parent page (the
/// `active` it declares: Edit User → Users); else the group whose address is the longest prefix
/// of the current one. Returns (group, (group, item)) indexes.
fn menu_current(items: &[MenuItem], current: &str, parent: &str) -> (Option<usize>, Option<(usize, usize)>) {
    for target in [current, parent] {
        let t = url_parts(target);
        let mut best: Option<(usize, (usize, usize))> = None;
        for (gi, item) in items.iter().enumerate() {
            // The group's own link counts as its first item when it has no sub-items.
            let links: Vec<&String> = if item.subs.is_empty() { vec![&item.url] } else { item.subs.iter().map(|(_, u)| u).collect() };
            for (si, u) in links.into_iter().enumerate() {
                if let Some(sc) = menu_score(&url_parts(u), &t) {
                    if best.is_none_or(|(b, _)| sc > b) {
                        best = Some((sc, (gi, si)));
                    }
                }
            }
        }
        if let Some((_, (g, si))) = best {
            return (Some(g), (!items[g].subs.is_empty()).then_some((g, si)));
        }
    }
    // A screen deeper than any link (…/users/5/sessions): the longest matching prefix.
    let (path, _) = url_parts(current);
    let mut best: Option<(usize, usize)> = None;
    for (gi, item) in items.iter().enumerate() {
        for u in std::iter::once(&item.url).chain(item.subs.iter().map(|(_, u)| u)) {
            let (p, _) = url_parts(u);
            if p.len() > crate::routes::ADMIN.len() && path.starts_with(&format!("{p}/")) && best.is_none_or(|(l, _)| p.len() > l) {
                best = Some((p.len(), gi));
            }
        }
    }
    (best.map(|(_, g)| g), None)
}

/// Screens where no plugin script runs.
pub(crate) fn sensitive_screen(path: &str) -> bool {
    let (file, _) = crate::routes::admin_screen(path.trim_start_matches(crate::routes::ADMIN));
    let file = file.as_str();
    ["plugins.php", "plugin-install.php", "plugin-editor.php", "theme-editor.php", "users.php", "user-new.php", "user-edit.php", "profile.php"].contains(&file)
}

/// A whole-window admin screen for a plugin (page builders): the admin's styles, scripts and API
/// settings and the plugin's assets, but no menu or toolbar (rpAdmin.dashboard links back).
pub fn bare_page(s: &Screen, title: &str, active: &str, body: &str) -> Resp {
    let app = s.app;
    crate::assets::collect(app, "admin", &[json!(active)]);
    let head_assets = crate::assets::print(app, false);
    let css = admin_css_for(mode_of(app, s.uid));
    let html = format!(
        r#"<!DOCTYPE html><html lang="en-US" class="admin-color-{scheme}"><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title} &lsaquo; {site} &#8212; {PRODUCT}</title>{fav}<style>{css}body.rp-fullscreen{{margin:0;padding:0;min-height:100vh}}</style><script>var wpApiSettings={api};var rpAdmin={admin};var ajaxurl={ajax};</script><script defer src="{admin_js}"></script><script defer src="{alpine}"></script>{head_assets}{admin_head}</head>
<body class="wp-admin rp-fullscreen">{body}{media}{footer}</body></html>"#,
        media = media_modal(s),
        scheme = scheme_of(app, s.uid),
        title = esc_html(title),
        site = esc_html(&app.blogname()),
        fav = crate::brand::icons_for(app),
        api = json!({"root": app.rest_url("/"), "nonce": s.nonce("wp_rest"), "versionString": "wp/v2/"}).to_string().replace("</", "<\\/"),
        admin = admin_config(s, true),
        ajax = json!(s.url("admin-ajax.php")),
        admin_js = esc_attr(&format!("{}?ver={}", s.url("js/admin.js"), asset_ver())),
        alpine = esc_attr(&format!("{}?ver={}", s.url("js/alpine.min.js"), asset_ver())),
        admin_head = hooks::do_action(app, "admin_head", &[]),
        footer = format!("{}{}", hooks::do_action(app, "admin_footer", &[]), crate::assets::print(app, true)),
    );
    Resp::html(crate::fingerprint::rewrite(app, &html)).header("Cache-Control", "no-store, private")
}

/// The admin page frame: toolbar, menu, notices and content.
pub fn page(s: &Screen, title: &str, active: &str, body: &str) -> Resp {
    let app = s.app;
    let user = app.get_user(s.uid).unwrap_or_default();
    let current_url = s.req.full_path();
    let items = menu(s);
    let (cur_group, cur_sub) = menu_current(&items, &current_url, &s.url(active));
    let mut menu_html = String::new();
    for (gi, item) in items.iter().enumerate() {
        let is_current = cur_group == Some(gi);
        menu_html.push_str(&format!(
            "<li class=\"{}\"><a href=\"{}\"{}><span class=\"icon\" aria-hidden=\"true\">{}</span><span>{}{}</span></a>",
            match (is_current, item.subs.is_empty()) {
                (true, true) => "current",
                (true, false) => "current has-sub",
                (false, false) => "has-sub",
                _ => "",
            },
            esc_attr(&item.url),
            if is_current && (item.subs.is_empty() || cur_sub == Some((gi, 0))) { " aria-current=\"page\"" } else { "" },
            icons::menu_svg(&item.icon, 20, "plugins"),
            esc_html(&item.title),
            if item.badge > 0 { format!("<span class=\"awaiting\">{}</span>", item.badge) } else { String::new() }
        ));
        if !item.subs.is_empty() {
            menu_html.push_str("<ul class=\"sub\">");
            for (si, (t, u)) in item.subs.iter().enumerate() {
                let cur = cur_sub == Some((gi, si));
                menu_html.push_str(&format!("<li><a href=\"{}\"{}>{}</a></li>", esc_attr(u), if cur { " class=\"current\" aria-current=\"page\"" } else { "" }, esc_html(t)));
            }
            menu_html.push_str("</ul>");
        }
        menu_html.push_str("</li>");
    }
    let mut notices = hooks::do_action(app, "admin_notices", &[]);
    // A plugin or theme the directory took back stays in view until it is removed.
    if s.can("activate_plugins") || s.can("switch_themes") {
        for (kind, name, reason, note) in crate::directory::withdrawn_notice(app) {
            let page = if kind == "theme" { "themes.php" } else { "plugins.php" };
            notices.insert_str(
                0,
                &notice(
                    "error",
                    &format!(
                        "<b>{} was withdrawn from the RustPress directory</b> because {}.{} <a href=\"{}\">Remove it</a>, or keep it only if you trust it.",
                        esc_html(&name),
                        esc_html(crate::directory::withdraw_reason(&reason)),
                        if note.is_empty() { String::new() } else { format!(" {}", esc_html(&note)) },
                        esc_attr(&s.url(page))
                    ),
                ),
            );
        }
    }
    if s.req.get.str("rp_cleared") == "1" && s.can("manage_options") {
        notices.insert_str(0, &notice("success", &esc_html(&app.opt("rp_cache_cleared_note"))));
    }
    if crate::safe_mode::active() {
        let off = if crate::safe_mode::global() {
            "Restart without <code>--safe-mode</code> (or set <code>safe_mode = false</code>) to turn it off.".to_string()
        } else {
            format!("<a href=\"{}\">Turn off safe mode</a>", esc_attr(&s.url(&format!("safe-mode?on=0&_wpnonce={}", s.nonce("rp-safe-mode")))))
        };
        notices.insert_str(
            0,
            &notice("warning", &format!("<b>Safe mode is on.</b> Plugins are off and the default theme is used{}. {off}", if crate::safe_mode::global() { "" } else { " — only for you" })),
        );
    }
    // Plugins' scripts and styles (admin_enqueue_scripts) before the page is assembled; never on
    // the screens that approve plugins, edit code or change accounts (a script there could
    // approve its own wider update or make an admin).
    if !sensitive_screen(&s.req.path) {
        crate::assets::collect(app, "admin", &[json!(active)]);
    }
    let head_assets = crate::assets::print(app, false);
    let css = admin_css_for(mode_of(app, s.uid));
    let html = format!(
        r#"<!DOCTYPE html><html lang="en-US" class="admin-color-{scheme}"><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title} &lsaquo; {site} &#8212; {PRODUCT}</title>{fav}<style>{css}</style>{head}</head>
<body class="wp-admin" x-data="{{ menu: false }}" :class="menu && 'menu-open'" @keydown.escape="menu = false">
<div id="wpadminbar"><div class="ab-left"><button id="menu-toggle" aria-label="Menu" :aria-expanded="menu" @click="menu = !menu">{i_menu}</button><details class="ab-about"><summary class="ab-logo" title="About {PRODUCT}">{logo}<span class="screen-reader-text">About {PRODUCT}</span></summary><ul class="ab-about-menu"><li><a href="{about}">About {PRODUCT}</a></li><li>{docs_link}</li><li>{company_link}</li></ul></details><a href="{home}">{i_home}<span>{site}</span></a><a href="{new}">{i_plus}<span>New</span></a></div><div class="ab-right">{clear_cache}<button type="button" id="rp-bell" class="ab-bell" aria-haspopup="dialog" aria-expanded="false" aria-controls="rp-bell-panel" title="Notifications">{i_bell}<span class="ab-count" id="rp-bell-n" hidden></span><span class="screen-reader-text">Notifications</span></button><a href="{profile}">{i_user}<span>Howdy, {name}</span></a><a href="{logout}">{i_logout}<span>Log Out</span></a></div></div><div id="rp-bell-panel" class="rp-bell-panel" role="dialog" aria-label="Notifications" hidden><div class="hd"><b>Notifications</b><span><button type="button" class="button-link" id="rp-bell-readall">Mark all read</button> · <button type="button" class="button-link" id="rp-bell-clear">Clear</button></span></div><ul id="rp-bell-list"><li class="empty">Loading…</li></ul></div><div id="rp-toasts" class="rp-toasts" aria-live="polite"></div>
<div id="adminmenuwrap"><ul id="adminmenu">{menu_html}</ul></div>
<div id="wpcontent"><div class="wrap-notices">{notices}</div>{body}
<div id="wpfooter"><p>Thank you for creating with {footer_docs} · by {company_footer}</p><p>Version {VERSION} · {db}</p></div></div>
{media}{admin_footer}{pwjs}</body></html>"#,
        media = media_modal(s),
        scheme = scheme_of(app, s.uid),
        about = esc_attr(&s.url("update-core.php")),
        docs_link = external_link(DOCS_URL, "Documentation"),
        company_link = external_link(COMPANY_URL, "Witsberry"),
        footer_docs = external_link(DOCS_URL, PRODUCT),
        company_footer = external_link(COMPANY_URL, "Witsberry"),
        admin_footer = format!("{}{}", hooks::do_action(app, "admin_footer", &[]), crate::assets::print(app, true)),
        pwjs = crate::password::script(),
        fav = crate::brand::icons_for(app),
        logo = crate::brand::logo_img(20),
        title = esc_html(title),
        site = esc_html(&app.blogname()),
        i_menu = svg("menu", 22),
        i_home = svg("home", 16),
        i_plus = svg("plus", 16),
        i_user = svg("user", 16),
        i_logout = svg("logout", 16),
        i_bell = crate::graphics::icon_svg("bell", 16, 1.8, "").unwrap_or_default(),
        head = format!(
            "{}<script>var wpApiSettings={};var rpAdmin={};var ajaxurl={};</script><script defer src=\"{}\"></script><script defer src=\"{}\"></script>{}{}",
            if app.opt_json("rp_browser_logs").as_bool().unwrap_or(true) { crate::logs::browser_script(true) } else { String::new() },
            json!({"root": app.rest_url("/"), "nonce": s.nonce("wp_rest"), "versionString": "wp/v2/"}).to_string().replace("</", "<\\/"),
            admin_config(s, false),
            json!(s.url("admin-ajax.php")),
            esc_attr(&format!("{}?ver={}", s.url("js/admin.js"), asset_ver())),
            esc_attr(&format!("{}?ver={}", s.url("js/alpine.min.js"), asset_ver())),
            head_assets,
            hooks::do_action(app, "admin_head", &[])
        ),
        home = esc_attr(&app.home_url("/")),
        new = esc_attr(&s.url("post-new.php")),
        profile = esc_attr(&s.url("profile.php")),
        clear_cache = clear_cache_button(s, "ab-clear-cache"),
        name = esc_html(&user.display_name),
        logout = esc_attr(&crate::login::logout_url(app)),
        db = esc_html(&format!("{:?}", app.db.dialect)),
    );
    Resp::html(crate::fingerprint::rewrite(app, &html))
}

/// A notice from `?message=` style redirects.
pub fn notice(kind: &str, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    format!("<div class=\"notice notice-{kind}\"><p>{text}</p></div>")
}

pub fn pagination(s: &Screen, total: i64, per: i64, page: i64) -> String {
    let pages = (total + per - 1) / per.max(1);
    let mut out = format!("<div class=\"tablenav-pages\"><span>{total} item{}</span>", if total == 1 { "" } else { "s" });
    if pages > 1 {
        let link = |n: i64| -> String {
            let mut params: Vec<(String, String)> = s.req.get.0.iter().filter(|(k, _)| k != "paged").cloned().collect();
            params.push(("paged".into(), n.to_string()));
            let qs = params.iter().map(|(k, v)| format!("{}={}", util::url_encode(k), util::url_encode(v))).collect::<Vec<_>>().join("&");
            format!("{}?{qs}", s.req.path)
        };
        if page > 1 {
            out.push_str(&format!("<a href=\"{}\">‹</a>", esc_attr(&link(page - 1))));
        }
        out.push_str(&format!("<span>{page} of {pages}</span>"));
        if page < pages {
            out.push_str(&format!("<a href=\"{}\">›</a>", esc_attr(&link(page + 1))));
        }
    }
    out.push_str("</div>");
    out
}

fn dashboard(s: &Screen) -> Resp {
    let app = s.app;
    let mut html = String::from("<div class=\"wrap\"><h1>Dashboard</h1>");
    if let Some((v, _)) = crate::update::available(app).filter(|_| s.can("manage_options")) {
        html.push_str(&notice("info", &format!("<a href=\"{}\">RustPress {} is available! Please update now.</a>", esc_attr(&s.url("update-core.php")), esc_html(&v))));
    }
    // Widgets: the core's and plugins' (wp_add_dashboard_widget), each user choosing which show
    // and where (Screen Options, move buttons, drag and drop), saved in their `rp_dashboard` meta.
    let prefs: serde_json::Value = serde_json::from_str(&app.user_meta(s.uid, DASHBOARD_PREFS)).unwrap_or(json!({}));
    let hidden: Vec<String> = prefs["hidden"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    let is_hidden = |id: &str| hidden.iter().any(|h| h == id);
    let welcome_ok = s.can("manage_options");
    if welcome_ok && s.req.get.str("welcome") != "0" && !is_hidden("welcome") {
        html.push_str(&welcome_panel(s));
    }
    enum Body {
        Core(&'static str),
        Plugin(crate::plugins::DashboardWidgetDecl),
    }
    struct Widget {
        id: String,
        title: String,
        column: String,
        rank: u8,
        body: Body,
    }
    let rank = |p: &str| match p {
        "high" => 0,
        "core" => 1,
        "default" => 2,
        _ => 3,
    };
    let mut widgets = vec![
        Widget { id: "dashboard_right_now".into(), title: "At a Glance".into(), column: "normal".into(), rank: 0, body: Body::Core("glance") },
        Widget { id: "dashboard_activity".into(), title: "Activity".into(), column: "normal".into(), rank: 1, body: Body::Core("activity") },
        Widget { id: "dashboard_quick_press".into(), title: "Quick Draft".into(), column: "side".into(), rank: 1, body: Body::Core("draft") },
        Widget { id: "rp_engine".into(), title: format!("{PRODUCT} Engine"), column: "side".into(), rank: 3, body: Body::Core("engine") },
    ];
    let declared: Vec<crate::plugins::DashboardWidgetDecl> = app.registry.read().dashboard_widgets.clone();
    for w in declared.into_iter().filter(|w| s.can(&w.capability) && crate::plugins::scope::allows(app, &w.source)) {
        widgets.push(Widget { id: format!("{}__{}", w.source, w.id), title: w.title.clone(), column: w.context.clone(), rank: rank(&w.priority), body: Body::Plugin(w) });
    }
    // Where each goes: the user's own order first (it may move a widget to the other column),
    // then the rest by priority, the core's before plugins' at the same priority.
    let order = |col: &str| -> Vec<String> { prefs["order"][col].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect() };
    let (user_normal, user_side) = (order("normal"), order("side"));
    for w in widgets.iter_mut() {
        if user_side.contains(&w.id) {
            w.column = "side".into();
        } else if user_normal.contains(&w.id) {
            w.column = "normal".into();
        }
    }
    let toggles: Vec<serde_json::Value> =
        std::iter::once(json!({"id": "welcome", "title": "Welcome"})).filter(|_| welcome_ok).chain(widgets.iter().map(|w| json!({"id": w.id, "title": w.title}))).collect();
    html.push_str(&format!(
        r#"<div x-data="dashboardPrefs('{nonce}', {hidden_json})" class="dash-prefs"><button type="button" class="button screen-options-toggle" @click="open = !open" :aria-expanded="open.toString()" aria-controls="dash-screen-options">Screen Options</button>
<div id="dash-screen-options" class="dash-screen-options" x-show="open" x-cloak><fieldset><legend>Show on the dashboard</legend>{boxes}</fieldset><p class="description">Move a box with its arrow buttons or by dragging its title. Your choices are saved for you only.</p><span class="ajax-error" x-show="error" x-text="error" x-cloak></span></div></div>"#,
        nonce = s.nonce("dashboard-prefs"),
        hidden_json = esc_attr(&json!(hidden).to_string()),
        boxes = toggles.iter().map(|t| format!(r#"<label class="dash-toggle"><input type="checkbox" :checked="shown('{id}')" @change="toggle('{id}', $event.target.checked)"> {title}</label>"#, id = esc_attr(t["id"].as_str().unwrap_or("")), title = esc_html(t["title"].as_str().unwrap_or("")))).collect::<String>(),
    ));
    html.push_str("<div id=\"dashboard-widgets\" x-data=\"dashboardBoxes()\">");
    for col in ["normal", "side"] {
        let user = if col == "normal" { &user_normal } else { &user_side };
        let mut here: Vec<&Widget> = widgets.iter().filter(|w| w.column == col).collect();
        here.sort_by_key(|w| (user.iter().position(|u| *u == w.id).unwrap_or(usize::MAX), w.rank, matches!(w.body, Body::Plugin(_))));
        html.push_str(&format!("<div class=\"dash-col\" data-col=\"{col}\" @dragover.prevent=\"over($event)\" @drop.prevent=\"drop($event)\">"));
        for w in here {
            if is_hidden(&w.id) {
                continue; // not drawn at all: a hidden plugin widget costs nothing
            }
            let body = match &w.body {
                Body::Core("glance") => glance_widget(s),
                Body::Core("activity") => activity_widget(s),
                Body::Core("draft") => quick_draft_widget(s),
                Body::Core(_) => engine_widget(s),
                Body::Plugin(d) => match app.plugins.call(app, &d.source, "dashboard_widget", &d.id, &[json!({"id": d.id, "title": d.title})]) {
                    Ok(r) => {
                        let h = r.output.or_else(|| r.result.and_then(|v| v.as_str().map(String::from))).unwrap_or_default();
                        if crate::plugins::plugin_has(app, &d.source, "admin") {
                            h
                        } else {
                            crate::util::kses_admin_page(&h)
                        }
                    }
                    Err(e) => format!("<p class=\"description\">This widget failed: {}</p>", esc_html(&e)),
                },
            };
            if body.trim().is_empty() {
                continue; // the plugin doesn't show it to this user
            }
            let extra = if w.id == "dashboard_quick_press" { format!(" x-data=\"quickDraft('{}', {})\"", s.nonce("add-post"), esc_attr(&quick_drafts_json(s))) } else { String::new() };
            html.push_str(&format!(
                r#"<div class="postbox" id="dw-{id}" data-widget="{id}" draggable="true" @dragstart="start($event)" @dragend="end()"{extra}><div class="postbox-header"><h2 class="hndle">{title}</h2><div class="handle-actions"><button type="button" class="handle-order-higher" @click="move($el, 'up')" aria-label="Move {title} up">&#9650;</button><button type="button" class="handle-order-lower" @click="move($el, 'down')" aria-label="Move {title} down">&#9660;</button><button type="button" class="handle-other-col" @click="move($el, 'other')" aria-label="Move {title} to the other column">&#8644;</button></div></div><div class="inside">{body}</div></div>"#,
                id = esc_attr(&w.id),
                title = esc_html(&w.title),
            ));
        }
        html.push_str("</div>");
    }
    // Older plugins print into the dashboard from wp_dashboard_setup.
    let legacy = hooks::do_action(app, "wp_dashboard_setup", &[]);
    if !legacy.trim().is_empty() {
        html.push_str(&format!("<div class=\"dash-col dash-legacy\">{legacy}</div>"));
    }
    html.push_str("</div></div>");
    page(s, "Dashboard", "index.php", &html)
}

/// "Clear cache" (toolbar and Settings › Speed): a small form, so it is a POST with a nonce.
pub fn clear_cache_button(s: &Screen, class: &str) -> String {
    clear_cache_form(s, class, "")
}

pub fn clear_cache_form(s: &Screen, class: &str, button_class: &str) -> String {
    if !s.can("manage_options") {
        return String::new();
    }
    let back = s.req.full_path();
    format!(
        r#"<form method="post" action="{}" class="{class}">{}<input type="hidden" name="back" value="{}"><button type="submit" class="{button_class}" title="Empty the page cache, plugins' cached data and compiled templates{}">{}<span>Clear cache</span></button></form>"#,
        esc_attr(&s.url("clear-cache")),
        s.nonce_field("rp-clear-cache"),
        esc_attr(&back),
        if crate::cdn::configured(s.app) { ", and purge Cloudflare" } else { "" },
        svg("refresh", 16),
    )
}

fn clear_cache(s: &Screen) -> Resp {
    if !s.can("manage_options") {
        return die_forbidden(s.app);
    }
    if !s.req.is_post() || !s.check("rp-clear-cache") {
        return expired(s.app);
    }
    let who = s.app.get_user(s.uid).map(|u| u.login).unwrap_or_else(|| format!("user #{}", s.uid));
    let done = crate::pagecache::clear_all(s.app, &who);
    s.app.update_option("rp_cache_cleared_note", &done);
    // Back to the screen it was pressed on (admin addresses only).
    let back = s.req.post.str("back");
    let back = if back.starts_with(crate::routes::ADMIN) && !back.starts_with("//") && !back.contains(['\r', '\n', '\\']) { back } else { format!("{}/", crate::routes::ADMIN) };
    let sep = if back.contains('?') { '&' } else { '?' };
    Resp::redirect(&s.app.site_url(&format!("{back}{sep}rp_cleared=1")))
}

/// `rpAdmin` for the admin's scripts (and plugins' admin scripts).
fn admin_config(s: &Screen, fullscreen: bool) -> String {
    let app = s.app;
    let mut c = json!({"ajaxUrl": s.url("admin-ajax.php"), "restRoot": app.rest_url("/"), "restNonce": s.nonce("wp_rest"), "editBase": s.url("post.php?post="), "uid": s.uid, "ws": app.home_url("/rp-ws/app/rp-admin"), "notificationsUrl": s.url("ai")});
    // Live updates (notifications, badges) only where a WebSocket can be held open.
    if crate::cgi::is_cgi() {
        c["ws"] = json!("");
    }
    if fullscreen {
        c["dashboard"] = json!(s.url(""));
    }
    if s.can("upload_files") {
        // rpMedia.open() (the media library dialog) uploads with this.
        c["mediaNonce"] = json!(s.nonce("media-form"));
    }
    c.to_string().replace("</", "<\\/")
}

/// The media library dialog, once per admin page (opened by rpMedia.open / wp.media()).
fn media_modal(s: &Screen) -> String {
    if !s.can("upload_files") {
        return String::new();
    }
    r##"<div class="rp-mm" x-data="mediaModal()" x-show="open" x-cloak @rp-media-open.window="start($event.detail)" @keydown.escape="close()" @keydown.tab="trap($event)">
<div class="rp-mm-backdrop" @click="close()"></div>
<div class="rp-mm-dialog" role="dialog" aria-modal="true" aria-labelledby="rp-mm-title">
<header><h2 id="rp-mm-title" x-text="opts.title || 'Media Library'"></h2><button type="button" class="rp-mm-x" @click="close()" aria-label="Close dialog">&times;</button></header>
<div class="rp-mm-tabs" role="tablist"><button type="button" role="tab" :aria-selected="(tab === 'upload').toString()" @click="tab = 'upload'">Upload files</button><button type="button" role="tab" :aria-selected="(tab === 'library').toString()" @click="tab = 'library'">Media Library</button></div>
<div class="rp-mm-body">
<section class="rp-mm-upload" x-show="tab === 'upload'" :class="drag && 'drag'" @dragover.prevent="drag = true" @dragleave.prevent="drag = false" @drop.prevent="dropped($event)">
<p class="rp-mm-big">Drop files to upload</p><p>or</p><label class="button button-primary rp-mm-pick">Select Files<input type="file" multiple :accept="accept" @change="files($event)" class="screen-reader-text"></label>
<ul class="rp-mm-uploads"><template x-for="(u, i) in uploads" :key="i"><li><span x-text="u.name"></span><progress max="100" :value="u.pct" x-show="!u.error"></progress><span class="ajax-error" x-text="u.error"></span></li></template></ul>
</section>
<section class="rp-mm-library" x-show="tab === 'library'" @dragover.prevent="tab = 'upload'; drag = true">
<div class="rp-mm-main">
<div class="rp-mm-toolbar"><select x-model="filter" @change="reload()" aria-label="Filter media by type" :disabled="!!fixedType"><option value="">All media items</option><option value="image">Images</option><option value="video">Video</option><option value="audio">Audio</option><option value="application">Documents</option></select><input type="search" class="rp-mm-search" placeholder="Search media" aria-label="Search media" x-model="q" @input.debounce.300ms="reload()"></div>
<ul class="rp-mm-grid" role="listbox" aria-label="Media items"><template x-for="(m, i) in items" :key="m.id"><li><button type="button" role="option" :aria-selected="(!!sel && sel.id === m.id).toString()" :class="sel && sel.id === m.id && 'selected'" :disabled="!allowed(m)" @click="select(m)" @dblclick="select(m); done()" @keydown="gridKey($event, i)" @keydown.enter.prevent="sel && sel.id === m.id ? done() : select(m)"><img x-show="m.thumb" :src="m.thumb" alt="" loading="lazy"><span class="rp-mm-file" x-show="!m.thumb" x-text="m.ext || 'FILE'"></span><span class="screen-reader-text" x-text="m.title"></span></button></li></template></ul>
<p class="rp-mm-note" x-show="loading">Loading…</p><p class="rp-mm-note" x-show="!loading && !items.length && !error">No media items found. <button type="button" class="button-link" @click="tab = 'upload'">Upload files</button></p><p class="ajax-error" x-show="error" x-text="error"></p>
<p x-show="more && !loading"><button type="button" class="button" @click="loadMore()">Load more</button></p>
</div>
<aside class="rp-mm-details" x-show="sel" aria-label="Attachment details"><template x-if="sel"><div>
<h3>Attachment details</h3><img x-show="sel.thumb" :src="sel.thumb" alt=""><p class="rp-mm-meta"><b x-text="sel.filename"></b><br><span x-text="sel.mime"></span><span x-show="sel.width"> · <span x-text="sel.width + ' × ' + sel.height"></span> pixels</span></p>
<label x-show="sel.isImage">Alternative text<textarea rows="2" x-model="sel.alt" @change="saveDetails('alt')" aria-describedby="rp-mm-alt-help"></textarea></label><p id="rp-mm-alt-help" class="description" x-show="sel.isImage">Describe the image for people who can't see it. Leave empty if it is only decorative.</p>
<label>Title<input type="text" x-model="sel.title" @change="saveDetails('title')"></label><p class="description" x-text="saving"></p>
<p><a :href="sel.url" target="_blank" rel="noopener">View file</a><span x-show="sel.edit"> · <a :href="sel.edit" target="_blank" rel="noopener">Edit more details</a></span></p></div></template></aside>
</section>
</div>
<footer><span class="rp-mm-hint" x-show="sel && !allowed(sel)">Choose an image.</span><button type="button" class="button" @click="close()">Cancel</button><button type="button" class="button button-primary" :disabled="!allowed(sel)" @click="done()" x-text="opts.button || 'Select'"></button></footer>
</div></div>"##
        .to_string()
}

/// The user meta that keeps a user's dashboard: `{"hidden": [ids], "order": {"normal": [ids], "side": [ids]}}`.
pub const DASHBOARD_PREFS: &str = "rp_dashboard";

fn welcome_panel(s: &Screen) -> String {
    let app = s.app;
    format!(
        "<div class=\"welcome-panel\"><h2>Welcome to {PRODUCT}!</h2><p>Fast, AI-native publishing, built in Rust. Your content, users, themes and the REST API work the way you know — and plugins can be written in PHP, JavaScript, Python or WebAssembly.</p><div class=\"welcome-columns\"><div><h3>Author rich content</h3><p><a href=\"{}\">Write your first blog post</a><br><a href=\"{}\">Add an About page</a></p></div><div><h3>Customize your site</h3><p><a href=\"{}\">Choose a theme</a><br><a href=\"{}\">View your site</a></p></div><div><h3>Extend it in any language</h3><p><a href=\"{}\">Manage plugins</a><br><a href=\"{}\">Browse the REST API</a></p></div></div></div>",
        esc_attr(&s.url("post-new.php")),
        esc_attr(&s.url("post-new.php?post_type=page")),
        esc_attr(&s.url("themes.php")),
        esc_attr(&app.home_url("/")),
        esc_attr(&s.url("plugins.php")),
        esc_attr(&app.rest_url("/")),
    )
}

/// Published posts and pages, approved and held comments. Counting reads whole tables, so the
/// answer is kept until content changes (the page cache's generation), per site, and at most a
/// minute.
fn glance_counts(app: &crate::app::App) -> [i64; 4] {
    type Kept = std::collections::HashMap<String, (i64, std::time::Instant, [i64; 4])>;
    static KEPT: std::sync::LazyLock<parking_lot::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);
    let site = format!("{}|{}", app.db.description, app.db.prefix);
    // Read before the queries: a change while they run leaves the answer under the old generation.
    let generation = crate::comments::counts_generation();
    if let Some((g, at, n)) = KEPT.lock().get(&site) {
        if *g == generation && at.elapsed() < std::time::Duration::from_secs(60) {
            return *n;
        }
    }
    let published = |t: &str| app.count_posts(t).iter().find(|(st, _)| st == "publish").map(|(_, n)| *n).unwrap_or(0);
    let n = [
        published("post"),
        published("page"),
        app.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE comment_approved='1'", &[]),
        app.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE comment_approved='0'", &[]),
    ];
    let mut kept = KEPT.lock();
    if kept.len() > 100 {
        kept.clear();
    }
    kept.insert(site, (generation, std::time::Instant::now(), n));
    n
}

fn glance_widget(s: &Screen) -> String {
    let app = s.app;
    let [posts, pages, comments, held] = glance_counts(app);
    let count = |t: &str| if t == "post" { posts } else { pages };
    let theme = crate::themes::active(app).map(|t| t.name).unwrap_or_default();
    format!(
        "<div class=\"at-a-glance\"><ul><li>{i_post}<a href=\"{}\">{} Posts</a></li><li>{i_page}<a href=\"{}\">{} Pages</a></li><li>{i_comments}<a href=\"{}\">{} Comments</a></li><li>{i_clock}<a href=\"{}\">{} in moderation</a></li></ul><p>{PRODUCT} {VERSION} running the <a href=\"{}\">{}</a> theme on {}.</p></div>",
        esc_attr(&s.url("edit.php")),
        count("post"),
        esc_attr(&s.url("edit.php?post_type=page")),
        count("page"),
        esc_attr(&s.url("edit-comments.php")),
        comments,
        esc_attr(&s.url("edit-comments.php?comment_status=moderated")),
        held,
        esc_attr(&s.url("themes.php")),
        esc_html(&theme),
        esc_html(&app.db.description.split(" at ").next().unwrap_or("").to_string()),
        i_post = svg("post", 18),
        i_page = svg("page", 18),
        i_comments = svg("comments", 18),
        i_clock = svg("clock", 18),
    )
}

fn activity_widget(s: &Screen) -> String {
    let app = s.app;
    let (recent, _) = app.query_posts(&PostQuery { per_page: 5, light: true, no_total: true, ..Default::default() });
    let (scheduled, _) = app.query_posts(&PostQuery { per_page: 5, status: vec!["future".into()], order: "ASC".into(), no_total: true, ..Default::default() });
    let (rc, _) = app.query_comments(&crate::comments::CommentQuery { status: "all".into(), limit: 5, no_total: true, ..Default::default() });
    let fmt = |p: &crate::posts::Post| util::parse_mysql(&p.date).map(|d| util::php_date("M jS, g:i a", &d)).unwrap_or_default();
    let mut html = String::new();
    if !scheduled.is_empty() {
        html.push_str("<div class=\"activity-block\"><h3>Publishing Soon</h3><ul>");
        for p in &scheduled {
            html.push_str(&format!(
                "<li><span style=\"color:var(--rp-text-muted)\">{}</span> &nbsp;<a href=\"{}\">{}</a></li>",
                fmt(p),
                esc_attr(&s.url(&format!("post.php?post={}&action=edit", p.id))),
                esc_html(&p.title)
            ));
        }
        html.push_str("</ul></div>");
    }
    html.push_str("<div class=\"activity-block\"><h3>Recently Published</h3><ul>");
    for p in &recent {
        html.push_str(&format!(
            "<li><span style=\"color:var(--rp-text-muted)\">{}</span> &nbsp;<a href=\"{}\">{}</a></li>",
            fmt(p),
            esc_attr(&s.url(&format!("post.php?post={}&action=edit", p.id))),
            esc_html(&p.title)
        ));
    }
    html.push_str("</ul></div><div class=\"activity-block\"><h3>Recent Comments</h3><ul>");
    for c in &rc {
        let title = app.get_post(c.post_id).map(|p| p.title).unwrap_or_default();
        html.push_str(&format!(
            "<li>From <b>{}</b> on <a href=\"{}\">{}</a>{}<br><span style=\"color:var(--rp-text-muted)\">{}</span></li>",
            esc_html(&c.author),
            esc_attr(&app.comment_link(c)),
            esc_html(&title),
            if c.approved == "0" { " <em>[Pending]</em>" } else { "" },
            esc_html(&util::trim_words(&c.content, 20, "…"))
        ));
    }
    html.push_str("</ul></div>");
    html
}

fn quick_drafts_json(s: &Screen) -> String {
    let fmt = |p: &crate::posts::Post| util::parse_mysql(&p.date).map(|d| util::php_date("M jS, g:i a", &d)).unwrap_or_default();
    let (drafts, _) = s.app.query_posts(&PostQuery { per_page: 3, status: vec!["draft".into()], author: Some(s.uid), no_total: true, ..Default::default() });
    serde_json::Value::Array(drafts.iter().map(|d| json!({"id": d.id, "title": if d.title.is_empty() { "(no title)".to_string() } else { d.title.clone() }, "date": fmt(d), "edit_link": s.url(&format!("post.php?post={}&action=edit", d.id))})).collect()).to_string()
}

/// Quick Draft: without JavaScript the form still posts to post.php; with Alpine it saves in the
/// background (the box carries the Alpine data).
fn quick_draft_widget(s: &Screen) -> String {
    format!(
        r#"<form method="post" action="{action}" @submit.prevent="save()">{nonce}<input type="hidden" name="action" value="quickdraft">
<p><label for="qd-title">Title</label><br><input id="qd-title" name="post_title" type="text" class="large-text" x-model="title"></p>
<p><label for="qd-content">Content</label><br><textarea id="qd-content" name="content" rows="4" class="large-text" placeholder="What’s on your mind?" x-model="content"></textarea></p>
<p class="qd-actions"><button class="button button-primary" :disabled="saving"><span x-show="!saving">Save Draft</span><span x-show="saving" x-cloak>Saving…</span></button>
<span class="qd-saved" x-show="saved" x-cloak x-transition>Draft saved.</span><span class="ajax-error" x-show="error" x-text="error" x-cloak></span></p></form>
<template x-if="drafts.length"><div><h3 style="font-size:14px;font-weight:400">Your Recent Drafts</h3><ul style="list-style:none;padding:0"><template x-for="d in drafts" :key="d.id"><li><a :href="d.edit_link" x-text="d.title"></a> <span style="color:var(--rp-text-muted)" x-text="d.date"></span></li></template></ul></div></template>"#,
        action = esc_attr(&s.url("post.php")),
        nonce = s.nonce_field("add-post"),
    )
}

fn engine_widget(s: &Screen) -> String {
    let app = s.app;
    let plugins: Vec<String> = crate::plugins::active_slugs(app)
        .iter()
        .map(|slug| format!("{} <span class=\"plugin-runtime {1}\">{1}</span>", esc_html(slug), esc_html(app.plugins.runtime_name(slug).unwrap_or("error"))))
        .collect();
    format!(
        "<p><b>Database:</b> {}<br><b>Server version:</b> {}<br><b>Active plugins:</b> {}<br><b>REST API:</b> <a href=\"{}\">{}</a></p>",
        esc_html(&app.db.description),
        esc_html(&app.db.server_version()),
        if plugins.is_empty() { "none".to_string() } else { plugins.join(", ") },
        esc_attr(&app.rest_url("/")),
        esc_html(&app.rest_url("/")),
    )
}

/// Step 1 of the installation (wp-admin/setup-config.php): choose the database. The choice is
/// tested, saved to rp-config.toml, and the server restarts on it. Skipped when the database
/// comes from RP_DATABASE_URL or the config file was already pointed somewhere else.
fn database_step(app: &App, req: &Req) -> Option<Resp> {
    let env_db = crate::config::env("RP_DATABASE_URL", "WP_RS_DATABASE_URL").is_some();
    let customised = app.cfg.database_url != crate::config::default_database_url() || app.cfg.table_prefix != crate::config::DEFAULT_PREFIX;
    let p = &req.post;
    let posted = req.is_post() && p.str("step") == "database";
    let site_form = req.is_post() && p.has("weblog_title");
    if env_db || site_form || (!posted && req.get.str("step") != "database" && (customised || req.get.str("step") == "site")) {
        return None;
    }
    let mut error = String::new();
    let driver = if posted { p.str("driver") } else { String::new() };
    if posted {
        // Only with MySQL, MariaDB or PostgreSQL (the field is hidden for SQLite). Cleared: back to
        // the usual rp-content.
        let raw_dir = if p.str("driver") == "sqlite" { String::new() } else { p.str("content_dir") };
        let content = match check_content_dir(&app.cfg.root, &raw_dir) {
            Ok(None) if p.str("driver") != "sqlite" && app.cfg.content_dir != crate::config::default_content() => Some(crate::config::default_content()),
            Ok(c) => c.filter(|c| *c != app.cfg.content_dir),
            Err(e) => {
                error = e;
                None
            }
        };
        let prefix = p.str("prefix").trim().to_string();
        let host = p.str("host").trim().to_string();
        let name = p.str("dbname").trim().to_string();
        let url = match driver.as_str() {
            "sqlite" => Ok(crate::config::default_database_url()),
            "mysql" | "mariadb" | "postgres" => {
                if name.is_empty() {
                    Err("Enter the database name.".to_string())
                } else if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c)) {
                    Err("Enter the database host, for example localhost or localhost:3307.".to_string())
                } else {
                    let enc = crate::util::url_encode;
                    let auth = match (p.str("uname").trim(), p.str("pwd")) {
                        ("", _) => String::new(),
                        (u, pw) if pw.is_empty() => format!("{}@", enc(u)),
                        (u, pw) => format!("{}:{}@", enc(u), enc(&pw)),
                    };
                    // Give up on an unreachable server after 10 seconds instead of minutes.
                    let timeout = if driver == "postgres" { "connect_timeout=10" } else { "tcp_connect_timeout_ms=10000" };
                    Ok(format!("{driver}://{auth}{host}/{}?{timeout}", enc(&name)))
                }
            }
            _ => Err("Choose a database.".to_string()),
        };
        let url = url.and_then(|u| {
            if prefix.is_empty() || !prefix.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err("The table prefix can only contain numbers, letters, and underscores.".into());
            }
            Ok(u)
        });
        match url {
            _ if !error.is_empty() => {}
            Err(e) => error = e,
            Ok(url) if url == app.cfg.database_url && prefix == app.cfg.table_prefix && content.is_none() => return Some(Resp::redirect("/rp-admin/install?step=site")),
            Ok(url) => match crate::db::Db::open(&url, &app.cfg.root, &prefix).and_then(|db| db.ping().map(|_| db)) {
                Err(e) => {
                    error = format!(
                        "Error establishing a database connection. Check the username and password, that the host is right and the database server is running, and that the database exists. ({e})"
                    )
                }
                Ok(db) => {
                    let existing = db.table_exists("users") && db.query_i64("SELECT COUNT(*) FROM {users}", &[]) > 0;
                    // A moved site still names its old address: signing in here would go there.
                    let here = format!("{}://{}", if req.header("x-forwarded-proto") == "https" { "https" } else { "http" }, req.header("host"));
                    let saved_url = if existing { db.query_string("SELECT option_value FROM {options} WHERE option_name='siteurl'", &[]).unwrap_or_default() } else { String::new() };
                    let host_of = |u: &str| u.split_once("://").map(|(_, r)| r.split('/').next().unwrap_or("").to_ascii_lowercase()).unwrap_or_default();
                    let moved = existing && !req.header("host").is_empty() && !saved_url.is_empty() && host_of(&saved_url) != req.header("host").to_ascii_lowercase();
                    let mut values = vec![("database_url", url.as_str()), ("table_prefix", prefix.as_str())];
                    if let Some(c) = &content {
                        values.push(("content_dir", c.as_str()));
                    }
                    if let Err(e) = app.cfg.set_values(&values) {
                        error = e;
                    } else {
                        drop(db);
                        crate::server::restart_soon();
                        let next = if existing { "/rp-login" } else { "/rp-admin/install?step=site" };
                        let root = app.cfg.root.display().to_string();
                        let moved_note = if moved {
                            format!(
                                "<div class=\"notice notice-warning\"><p>This site's saved address is <code>{}</code>, but you are on <code>{}</code>. Signing in here would send you to the old address. To use this address first (on a copy of the database, never the one the live site uses), run on the server, then log in:</p><pre>rp option set siteurl {} --root {}\nrp option set home {} --root {}</pre></div>",
                                esc_html(&saved_url), esc_html(&here), esc_html(&here), esc_html(&root), esc_html(&here), esc_html(&root)
                            )
                        } else {
                            String::new()
                        };
                        // Straight on to the next step once the server is back, unless there is something to read first.
                        let auto = if moved {
                            String::new()
                        } else {
                            format!("<script>(function t(){{setTimeout(()=>fetch('{next}',{{redirect:'manual'}}).then(()=>location.href='{next}').catch(t),700);}})();</script>")
                        };
                        let body = format!(
                            "<h1>Connected</h1><p>{} The settings are saved in <code>{}</code>; the server is restarting on the new database.</p>{moved_note}<p class=\"step\"><a class=\"button button-primary\" id=\"next\" href=\"{next}\">{}</a></p>{auto}",
                            esc_html(&format!("Connected to {}.", db_label(&url))),
                            esc_html(&app.cfg.file().file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()),
                            if existing { "This database already has a site: log in" } else { "Continue" }
                        );
                        return Some(install_frame(&body));
                    }
                }
            },
        }
    }
    let cur = app.cfg.database_url.to_ascii_lowercase();
    let sel = if !driver.is_empty() {
        driver.clone()
    } else if cur.starts_with("mariadb") {
        "mariadb".into()
    } else if cur.starts_with("mysql") {
        "mysql".into()
    } else if cur.starts_with("postgres") {
        "postgres".into()
    } else {
        "sqlite".into()
    };
    let v = |k: &str, d: &str| esc_attr(&if posted { p.str(k) } else { d.to_string() });
    let radio = |val: &str, title: &str, desc: &str| {
        format!("<label class=\"rp-db\"><input type=\"radio\" name=\"driver\" value=\"{val}\"{}> <b>{title}</b><span>{desc}</span></label>", if sel == val { " checked" } else { "" })
    };
    let err_html = if error.is_empty() { String::new() } else { format!("<div class=\"notice notice-error\"><p>{}</p></div>", esc_html(&error)) };
    let body = format!(
        r#"<style>.rp-db{{display:block;border:1px solid var(--rp-border);border-radius:6px;padding:10px 12px;margin:0 0 8px;cursor:pointer}}.rp-db span{{display:block;color:var(--rp-text-muted);margin:2px 0 0 24px}}.rp-db:has(input:checked){{border-color:var(--rp-accent);box-shadow:0 0 0 1px var(--rp-accent)}}</style>
<h1>Database</h1><p>Choose where {PRODUCT} keeps its content. You can change this later in <code>rp-config.toml</code>.</p>{err_html}
<form method="post" action="/rp-admin/install"><input type="hidden" name="step" value="database">
{sqlite}{mysql}{mariadb}{postgres}
<table class="form-table" id="rp-db-fields">
<tr><th><label for="dbname">Database Name</label></th><td><input name="dbname" id="dbname" type="text" class="regular-text" value="{dbname}"><p class="description">The database must already exist. To run on an existing WordPress database, enter its details and table prefix.</p></td></tr>
<tr><th><label for="uname">Username</label></th><td><input name="uname" id="uname" type="text" class="regular-text" value="{uname}" autocomplete="off"></td></tr>
<tr><th><label for="pwd">Password</label></th><td><input name="pwd" id="pwd" type="password" class="regular-text" autocomplete="new-password"></td></tr>
<tr><th><label for="host">Database Host</label></th><td><input name="host" id="host" type="text" class="regular-text" value="{host}"><p class="description">Add the port if it isn't the default, for example <code>localhost:3307</code>.</p></td></tr>
</table>
<table class="form-table"><tr><th><label for="prefix">Table Prefix</label></th><td><input name="prefix" id="prefix" type="text" class="regular-text" value="{prefix}"><p class="description">New sites use <code>rp_</code>. For an existing WordPress database, enter its prefix (usually <code>wp_</code>). Use different prefixes to run several sites in one database.</p></td></tr></table>
<details id="rp-wp"{wp_open}><summary style="cursor:pointer;margin:0 0 8px">Moving a WordPress site?</summary><table class="form-table"><tr><th><label for="content_dir">WordPress content folder</label></th><td><input name="content_dir" id="content_dir" type="text" class="regular-text" value="{content_dir}" placeholder="wp-content"><p class="description">Its <code>wp-content</code> folder, copied into the site folder (or a full path). Uploads and old <code>/wp-content/…</code> links then work. Leave empty for a new site.</p></td></tr></table></details>
<p class="step"><button type="submit" class="button button-primary" style="font-size:14px;min-height:36px">Continue</button></p></form>
<script>(function(){{const f=document.getElementById('rp-db-fields'),w=document.getElementById('rp-wp');function u(){{const d=document.querySelector('input[name=driver]:checked');f.hidden=w.hidden=!d||d.value==='sqlite';w.querySelectorAll('input').forEach(i=>i.disabled=w.hidden);}}document.querySelectorAll('input[name=driver]').forEach(r=>r.addEventListener('change',u));u();}})();</script>"#,
        sqlite = radio("sqlite", "SQLite (recommended)", "A single file in rp-content. Nothing to set up, easy to back up; right for most sites."),
        mysql = radio("mysql", "MySQL", "Your host's MySQL server, or an existing WordPress database."),
        mariadb = radio("mariadb", "MariaDB", "Same as MySQL, for MariaDB servers."),
        postgres = radio("postgres", "PostgreSQL", "A PostgreSQL server."),
        dbname = v("dbname", "rustpress"),
        uname = v("uname", ""),
        host = v("host", "localhost"),
        prefix = v("prefix", &app.cfg.table_prefix),
        wp_open = if (posted && !p.str("content_dir").trim().is_empty()) || app.cfg.content_dir != crate::config::default_content() || app.cfg.root.join("wp-content").is_dir() { " open" } else { "" },
        content_dir = v(
            "content_dir",
            if app.cfg.content_dir != crate::config::default_content() {
                &app.cfg.content_dir
            } else if app.cfg.root.join("wp-content").is_dir() {
                "wp-content"
            } else {
                ""
            }
        ),
    );
    Some(install_frame(&body))
}

/// The setup wizard's "WordPress content folder": empty for none, else a folder (relative to the
/// site folder, or a full path) that looks like `wp-content` (has uploads, plugins or themes).
fn check_content_dir(root: &std::path::Path, raw: &str) -> Result<Option<String>, String> {
    let given = raw.trim();
    let raw = if given.len() > 1 { given.trim_end_matches(['/', '\\']) } else { given };
    if given.is_empty() {
        return Ok(None);
    }
    let bad = || {
        Err(format!("The WordPress content folder “{raw}” wasn't found. Copy the old site's wp-content folder into the site folder ({}) and enter its name, or leave the field empty.", root.display()))
    };
    // "//" or "C:\" trimmed to nothing or a bare drive: not a folder anyone meant.
    if raw.is_empty() || raw.ends_with(':') || raw.chars().any(|c| c.is_control()) || raw.len() > 4096 {
        return bad();
    }
    let dir = root.join(raw);
    if !dir.is_dir() {
        return bad();
    }
    if crate::config::real_path(&dir).ok() == crate::config::real_path(root).ok() {
        return Err("The WordPress content folder can't be the site folder itself: enter the wp-content folder inside it.".into());
    }
    if !["uploads", "plugins", "themes"].iter().any(|d| dir.join(d).is_dir()) {
        return Err(format!("“{raw}” doesn't look like a WordPress content folder: it has no uploads, plugins or themes folder."));
    }
    Ok(Some(raw.to_string()))
}

/// "MySQL at localhost, database x" without the password.
fn db_label(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("sqlite", url));
    let kind = match scheme {
        "mysql" => "MySQL",
        "mariadb" => "MariaDB",
        "postgres" | "postgresql" => "PostgreSQL",
        _ => return "the SQLite database".into(),
    };
    let rest = rest.rsplit_once('@').map(|(_, r)| r).unwrap_or(rest);
    let (host, db) = rest.split_once('/').unwrap_or((rest, ""));
    format!("{kind} at {host}, database {}", crate::util::url_decode(db.split('?').next().unwrap_or("")))
}

/// The one-time key that guards the setup wizard (until the site is installed, anyone who can
/// reach the server could otherwise set it up, or point it at their own database).
pub fn setup_key(app: &App) -> String {
    let p = app.cfg.root.join(".rp-setup-key");
    if let Ok(k) = std::fs::read_to_string(&p) {
        if k.trim().len() >= 16 {
            return k.trim().to_string();
        }
    }
    let k = crate::util::random_token(24);
    let _ = std::fs::remove_file(&p);
    let _ = crate::config::write_private(&p, k.as_bytes());
    k
}

const SETUP_COOKIE: &str = "rp_setup";

/// wp-admin/install.php: the famous five-minute installation.
pub fn install_page(app: &App, req: &Req) -> Resp {
    let key = setup_key(app);
    let given = req.get.str("key");
    let cookie_ok = req.cookie(SETUP_COOKIE).is_some_and(|c| crate::util::ct_eq(crate::util::hmac_hex(&key, "setup").as_bytes(), c.as_bytes()));
    if !cookie_ok {
        if !given.is_empty() && crate::util::ct_eq(given.trim().as_bytes(), key.as_bytes()) {
            return Resp::redirect("/rp-admin/install").cookie(&format!("{SETUP_COOKIE}={}; Path=/rp-admin/install; HttpOnly; SameSite=Strict", crate::util::hmac_hex(&key, "setup")));
        }
        let wrong = if given.is_empty() { String::new() } else { "<div class=\"notice notice-error\"><p>That isn't the setup key.</p></div>".to_string() };
        return install_frame(&format!(
            "<h1>Setup key</h1>{wrong}<p>To make sure you are the one setting up this site, enter the setup key. <code>rp serve</code> printed it when it started (look for “setup key”), and it is in the file <code>.rp-setup-key</code> in the site folder.</p><form method=\"get\" action=\"/rp-admin/install\"><p><input name=\"key\" class=\"regular-text\" autocomplete=\"off\" autofocus required></p><p class=\"step\"><button class=\"button button-primary\">Continue</button></p></form>"
        ));
    }
    if let Some(r) = database_step(app, req) {
        return r;
    }
    let mut error = String::new();
    let host = req.header("host");
    let scheme = if req.header("x-forwarded-proto") == "https" { "https" } else { "http" };
    let url = if host.is_empty() { "http://127.0.0.1:8080".to_string() } else { format!("{scheme}://{host}") };
    if req.is_post() {
        let p = &req.post;
        if p.str("admin_password") != p.str("admin_password2") {
            error = "Your passwords do not match. Please try again.".into();
        } else {
            let input = crate::install::InstallInput {
                url: url.clone(),
                title: p.str("weblog_title"),
                admin_user: p.str("user_name"),
                admin_password: p.str("admin_password"),
                admin_email: p.str("admin_email"),
                public: p.has("blog_public"),
                sample_content: true,
            };
            match crate::install::install(app, &input) {
                Ok(_) => {
                    let _ = std::fs::remove_file(app.cfg.root.join(".rp-setup-key"));
                    let body = format!(
                        "<h1>Success!</h1><p>{PRODUCT} has been installed. Thank you, and enjoy!</p><table class=\"form-table\"><tr><th>Username</th><td>{}</td></tr><tr><th>Password</th><td><em>Your chosen password.</em></td></tr><tr><th>Database</th><td>{}</td></tr></table><p class=\"step\"><a href=\"/rp-login\" class=\"button button-primary\">Log In</a></p>",
                        esc_html(&input.admin_user),
                        esc_html(&app.db.description)
                    );
                    return install_frame(&body);
                }
                Err(e) => error = e,
            }
        }
    }
    let p = &req.post;
    let err_html = if error.is_empty() { String::new() } else { format!("<div class=\"notice notice-error\"><p><strong>Error:</strong> {}</p></div>", esc_html(&error)) };
    let body = format!(
        r#"<h1>Welcome</h1><p>Welcome to the famous five-minute installation process. Just fill in the information below and you’ll be on your way to using the most extendable publishing platform, rebuilt in Rust.</p>
{err_html}<h2>Information needed</h2><p>Please provide the following information. Don’t worry, you can always change these settings later.</p>
<form method="post" action="/rp-admin/install?step=site"><table class="form-table">
<tr><th><label for="weblog_title">Site Title</label></th><td><input name="weblog_title" id="weblog_title" type="text" class="regular-text" value="{title}" required></td></tr>
<tr><th><label for="user_login">Username</label></th><td><input name="user_name" id="user_login" type="text" class="regular-text" value="{user}" required><p class="description">Usernames can have only alphanumeric characters, spaces, underscores, hyphens, periods, and the @ symbol.</p></td></tr>
<tr><th><label for="pass1">Password</label></th><td><input name="admin_password" id="pass1" type="password" class="regular-text" minlength="8" autocomplete="new-password" required><p class="description"><strong>Important:</strong> You will need this password to log in. Please store it in a secure location.</p></td></tr>
<tr><th><label for="pass2">Repeat Password</label></th><td><input name="admin_password2" id="pass2" type="password" class="regular-text" minlength="8" autocomplete="new-password" required></td></tr>
<tr><th><label for="admin_email">Your Email</label></th><td><input name="admin_email" id="admin_email" type="email" class="regular-text" value="{email}" required><p class="description">Double-check your email address before continuing.</p></td></tr>
<tr><th>Search engine visibility</th><td><label><input name="blog_public" type="checkbox" value="1" checked> Allow search engines to index this site</label></td></tr>
<tr><th>Database</th><td>{db}{db_change}</td></tr>
</table><p class="step"><button type="submit" class="button button-primary" style="font-size:14px;min-height:36px">Install {PRODUCT}</button></p></form>"#,
        title = esc_attr(&p.str("weblog_title")),
        user = esc_attr(&p.str("user_name")),
        email = esc_attr(&p.str("admin_email")),
        db = esc_html(&app.db.description),
        db_change = if crate::config::env("RP_DATABASE_URL", "WP_RS_DATABASE_URL").is_some() {
            " <p class=\"description\">Set by <code>RP_DATABASE_URL</code>.</p>".to_string()
        } else {
            " <a href=\"/rp-admin/install?step=database\">Change</a>".to_string()
        },
    );
    install_frame(&body)
}

fn install_frame(body: &str) -> Resp {
    let css = admin_css();
    Resp::html(format!(
        "<!DOCTYPE html><html lang=\"en-US\"><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex,nofollow\"><title>{PRODUCT} &rsaquo; Installation</title>{}<style>{css} body{{padding:0 12px}} .install-wrap h1{{border-bottom:1px solid var(--rp-border);padding-bottom:7px;font-size:24px;font-weight:400}}</style></head><body><div class=\"install-wrap\"><div class=\"install-logo\">{}</div>{body}</div>{}</body></html>",
        crate::brand::favicon_link(),
        crate::brand::logo_img(84),
        crate::password::script()
    ))
}

/// safe-mode?on=1|0 — turn safe mode on or off for this administrator (a cookie).
fn safe_mode_toggle(s: &Screen) -> Resp {
    if !s.can("manage_options") {
        return die_forbidden(s.app);
    }
    let on = s.req.param("on") != "0";
    // Typing the address still works for recovery, but it asks first unless the link carries this
    // admin's nonce (so another site can't switch it for you).
    if !s.check("rp-safe-mode") {
        let body = format!(
            "<div class=\"wrap\"><h1>Safe mode</h1><p>{}</p><form method=\"post\">{}<input type=\"hidden\" name=\"on\" value=\"{}\"><button class=\"button button-primary\">{}</button></form></div>",
            if on { "Turn safe mode on for you? Plugins are switched off and the default theme is used, only for your browser, until you turn it off." } else { "Turn safe mode off?" },
            s.nonce_field("rp-safe-mode"),
            if on { "1" } else { "0" },
            if on { "Turn on safe mode" } else { "Turn off safe mode" }
        );
        return page(s, "Safe mode", "plugins.php", &body);
    }
    let secure = if s.app.opt("home").starts_with("https://") { "; Secure" } else { "" };
    let cookie = if on {
        format!("{}=1; Path=/; HttpOnly; SameSite=Lax{secure}", crate::safe_mode::COOKIE)
    } else {
        format!("{}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax{secure}", crate::safe_mode::COOKIE)
    };
    crate::ai::audit(s.app, json!({"event": if on { "safe_mode_on" } else { "safe_mode_off" }, "user": s.uid}));
    Resp::redirect(&s.url(if on { "plugins.php" } else { "" })).cookie(&cookie)
}

#[cfg(test)]
mod menu_tests {
    use super::{menu_current, MenuItem};

    fn item(url: &str, subs: &[&str]) -> MenuItem {
        MenuItem {
            title: String::new(),
            url: format!("http://x/rp-admin/{url}"),
            icon: String::new(),
            subs: subs.iter().map(|s| (String::new(), format!("http://x/rp-admin/{s}"))).collect(),
            badge: 0,
            pos: 0.0,
        }
    }

    #[test]
    fn marks_the_right_group_and_item() {
        let m = vec![
            item("", &["", "updates"]),
            item("posts", &["posts", "posts/new", "terms?taxonomy=category"]),
            item("posts?post_type=page", &["posts?post_type=page", "posts/new?post_type=page"]),
            item("users", &["users", "users/new", "profile"]),
            item("page?page=shop", &[]),
        ];
        let at = |cur: &str, parent: &str| menu_current(&m, &format!("/rp-admin/{cur}"), &format!("http://x/rp-admin/{parent}"));
        assert_eq!(at("users/new", "users"), (Some(3), Some((3, 1))));
        assert_eq!(at("users", "users"), (Some(3), Some((3, 0))));
        assert_eq!(at("users?paged=2&s=bob", "users"), (Some(3), Some((3, 0))));
        // Pages aren't Posts.
        assert_eq!(at("posts?post_type=page", "posts"), (Some(2), Some((2, 0))));
        assert_eq!(at("posts/new?post_type=page", "posts"), (Some(2), Some((2, 1))));
        assert_eq!(at("posts?post_type=post", "posts"), (Some(1), Some((1, 0))));
        // A screen with no link of its own: its parent (Edit User → Users).
        assert_eq!(at("user-edit?user_id=5", "users"), (Some(3), Some((3, 0))));
        // Deeper than any link: the closest group.
        assert_eq!(at("users/5/sessions", "nowhere"), (Some(3), None));
        // A plugin's page.
        assert_eq!(at("page?page=shop", "page?page=shop"), (Some(4), None));
        assert_eq!(at("updates", ""), (Some(0), Some((0, 1))));
    }

    /// The design tokens of admin.css for a scheme in light or dark mode, `var()` resolved.
    fn tokens(dark: bool, scheme: &str) -> std::collections::HashMap<String, String> {
        let css = super::CSS;
        let dark_at = css.find("@media (prefers-color-scheme:dark){").expect("dark block");
        let block = |sel: &str, after: usize| -> Vec<(String, String)> {
            let i = css[after..].find(&format!("{sel}{{")).map(|i| after + i + sel.len() + 1).unwrap_or_else(|| panic!("no {sel}"));
            let body = &css[i..i + css[i..].find('}').unwrap()];
            body.split(';').filter_map(|d| d.trim().split_once(':')).filter(|(k, _)| k.starts_with("--rp-")).map(|(k, v)| (k.to_string(), v.trim().to_string())).collect()
        };
        let mut t = std::collections::HashMap::new();
        t.extend(block(":root", 0));
        if dark {
            t.extend(block(":root", dark_at));
        }
        t.extend(block(&format!(".admin-color-{scheme}"), 0));
        if dark {
            t.extend(block(&format!(".admin-color-{scheme}"), dark_at));
        }
        let get = |k: &str| -> String {
            let mut v = t[k].clone();
            while let Some(r) = v.strip_prefix("var(").and_then(|r| r.strip_suffix(')')).filter(|r| !r.contains([' ', '('])) {
                v = t[r].clone();
            }
            v
        };
        t.keys().map(|k| (k.clone(), get(k))).collect()
    }

    fn luminance(hex: &str) -> f64 {
        let h = hex.trim_start_matches('#');
        let h = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
        let ch = |i: usize| {
            let c = u8::from_str_radix(&h[i..i + 2], 16).unwrap() as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(0) + 0.7152 * ch(2) + 0.0722 * ch(4)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Every colour scheme, light and dark, keeps WCAG AA for text and 3:1 for controls; a change
    /// to a token that breaks it fails here.
    #[test]
    fn schemes_meet_aa() {
        let mut pairs: Vec<(&str, &str, f64)> = Vec::new();
        for b in ["surface", "canvas", "surface-2", "accent-tint", "hover"] {
            pairs.push(("accent", b, 4.5));
        }
        for b in ["accent", "accent-hover", "accent-active"] {
            pairs.push(("text-on-accent", b, 4.5));
        }
        for f in ["text", "text-strong", "text-muted"] {
            for b in ["canvas", "surface", "surface-2", "hover"] {
                pairs.push((f, b, 4.5));
            }
        }
        for k in ["success", "warning", "error"] {
            pairs.push((
                k,
                if k == "success" {
                    "success-tint"
                } else if k == "warning" {
                    "warning-tint"
                } else {
                    "error-tint"
                },
                4.5,
            ));
            pairs.push((k, "surface", 4.5));
        }
        for f in ["menu-text", "menu-text-muted"] {
            for b in ["menu-bg", "menu-sub", "menu-current", "menu-hover"] {
                pairs.push((f, b, 4.5));
            }
        }
        pairs.extend([("menu-accent", "menu-bg", 3.0), ("menu-accent", "menu-current", 3.0), ("text-on-menu-accent", "menu-accent", 4.5), ("field-border", "surface", 3.0)]);
        let mut bad = Vec::new();
        for (scheme, _) in super::SCHEMES {
            for dark in [false, true] {
                let t = tokens(dark, scheme);
                for (f, b, min) in &pairs {
                    let c = contrast(&t[&format!("--rp-{f}")], &t[&format!("--rp-{b}")]);
                    if c < *min {
                        bad.push(format!("{scheme} {} {f} on {b}: {c:.2}", if dark { "dark" } else { "light" }));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Raw colours live only in the token blocks at the top of admin.css; rules use tokens.
    #[test]
    fn admin_css_uses_tokens() {
        let css = include_str!("admin.css");
        let rules = &css[css.find("*{box-sizing").unwrap()..];
        let hex = regex::Regex::new(r"#[0-9a-fA-F]{3,8}\b").unwrap();
        let found: Vec<&str> = rules.lines().filter(|l| hex.is_match(l) && !l.contains("data:image")).collect();
        assert!(found.is_empty(), "{found:#?}");
    }

    /// Pages carry the stylesheet without comments or indentation; strings stay whole.
    #[test]
    fn served_css_is_minified() {
        let css = super::admin_css();
        // Smaller than the source (the binary carries the build-time minified copy, src/min/).
        assert!(!css.contains("/*") && css.contains("--rp-accent:") && css.len() < include_str!("admin.css").len() * 97 / 100);
    }

    /// Every core screen fits a phone: no inline width over 320px (a wide table may set a
    /// min-width only inside its own scrolling box), no light-only inline background (dark mode),
    /// and the page carries the user's scheme.
    #[test]
    fn screens_have_no_wide_inline_widths() {
        let app = crate::testsite::site("admin-widths");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        app.set_user_meta(admin, "admin_color", "ocean");
        let wide = regex::Regex::new(r#"(?i)<(\w+)[^>]*\bstyle="(?:[^"]*[;\s])?(min-)?width:\s*(\d+)px"#).unwrap();
        let light = regex::Regex::new(r#"(?i)\bstyle="[^"]*background(?:-color)?:\s*#[c-f][0-9a-f]{2}(?:[0-9a-f]{3})?\b[^"]*""#).unwrap();
        let screens = [
            "",
            "posts",
            "post-new.php",
            "edit.php?post_type=page",
            "upload.php",
            "media-new.php",
            "edit-comments.php",
            "edit-tags.php?taxonomy=category",
            "themes.php",
            "nav-menus.php",
            "widgets.php",
            "plugins.php",
            "plugin-install.php",
            "users.php",
            "user-new.php",
            "profile.php",
            "tools.php",
            "logs.php",
            "database.php",
            "cron.php",
            "redirects.php",
            "import.php",
            "export-content.php",
            "export-personal-data.php",
            "erase-personal-data.php",
            "options-general.php",
            "options-writing.php",
            "options-reading.php",
            "options-discussion.php",
            "options-media.php",
            "options-permalink.php",
            "options-seo.php",
            "options-speed.php",
            "options-mail.php",
            "options-headless.php",
            "options-realtime.php",
            "update-core.php",
            "ai",
            "ai/agents",
            "ai/skills",
            "ai/memory",
            "ai/changes",
            "ai/workspace",
            "ai/tools",
            "ai/browser",
            "tools/migrate-wordpress",
        ];
        let mut bad = Vec::new();
        for s in screens {
            let mut h = std::collections::HashMap::new();
            h.insert("host".to_string(), "localhost".to_string());
            let req = crate::http::Req::new("GET", &format!("/rp-admin/{s}"), h, Vec::new(), "192.0.2.60");
            crate::app::set_current_user(admin);
            let r = super::handle(&app, &req);
            crate::app::set_current_user(0);
            let html = String::from_utf8_lossy(&r.body);
            if r.status == 200 && html.contains("<div id=\"wpadminbar\">") {
                assert!(html.contains("<html lang=\"en-US\" class=\"admin-color-ocean\">"), "{s}");
            }
            for c in wide.captures_iter(&html) {
                let px: u32 = c[3].parse().unwrap_or(0);
                let start = c.get(0).unwrap().start();
                let scrolls = html[html.floor_char_boundary(start.saturating_sub(300))..start].contains("overflow-x:auto");
                if px > 320 && !(c.get(2).is_some() && &c[1] == "table" && scrolls) {
                    bad.push(format!("{s}: {}", &c[0][..c[0].len().min(120)]));
                }
            }
            // Light-only backgrounds glare in dark mode: use the --rp-* tokens. Avatars and theme
            // thumbnails show their own colours.
            for c in light.find_iter(&html) {
                let before = &html[html.floor_char_boundary(c.start().saturating_sub(900))..c.start()];
                let tag = &before[before.rfind('<').unwrap_or(0)..];
                if tag.contains("class=\"avatar\"") || before.contains("class=\"shot\"") {
                    continue;
                }
                bad.push(format!("{s}: {}", &c.as_str()[..c.as_str().len().min(120)]));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn scheme_is_from_the_fixed_list() {
        let app = crate::testsite::site("admin-scheme");
        let uid = crate::testsite::user(&app, "painter", "editor");
        assert_eq!(super::scheme_of(&app, uid), "rust");
        app.set_user_meta(uid, "admin_color", "teal");
        assert_eq!(super::scheme_of(&app, uid), "teal");
        app.set_user_meta(uid, "admin_color", "x\"><script>");
        assert_eq!(super::scheme_of(&app, uid), "rust");
    }

    /// Light and Dark pin the mode whatever the device says; Match system leaves it to the device.
    #[test]
    fn mode_pins_light_or_dark() {
        let app = crate::testsite::site("admin-mode");
        let uid = crate::testsite::user(&app, "nightowl", "editor");
        assert_eq!(super::mode_of(&app, uid), "system");
        app.set_user_meta(uid, "admin_mode", "dark\"><x>");
        assert_eq!(super::mode_of(&app, uid), "system", "fixed list only");
        let when = "@media (prefers-color-scheme:dark){";
        assert!(super::admin_css_for("system").contains(when));
        let (dark, light) = (super::admin_css_for("dark"), super::admin_css_for("light"));
        assert!(!dark.contains(when) && dark.contains("@media all{:root{color-scheme:dark;"), "dark tokens always");
        assert!(!light.contains(when) && light.contains("@media not all{:root{color-scheme:dark;"), "dark tokens never");
        // The page carries the chosen stylesheet.
        app.set_user_meta(uid, "admin_mode", "dark");
        let mut h = std::collections::HashMap::new();
        h.insert("host".to_string(), "localhost".to_string());
        let req = crate::http::Req::new("GET", "/rp-admin/profile.php", h, Vec::new(), "192.0.2.61");
        crate::app::set_current_user(uid);
        let r = super::handle(&app, &req);
        crate::app::set_current_user(0);
        let html = String::from_utf8_lossy(&r.body);
        assert!(html.contains("@media all{:root{color-scheme:dark;") && !html.contains(when), "status {}", r.status);
        assert!(html.contains("name=\"admin_mode\" value=\"dark\" checked"), "the profile shows the choice");
    }
}

#[cfg(test)]
mod glance_tests {
    /// The dashboard's counts are kept, and a new post or a comment changing status shows at once.
    #[test]
    fn glance_counts_follow_changes() {
        let app = crate::testsite::site("glance");
        let [posts, pages, comments, held] = super::glance_counts(&app);
        assert_eq!(super::glance_counts(&app), [posts, pages, comments, held]);
        let p = app.save_post(crate::posts::PostInput { title: Some("Glance".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        assert_eq!(super::glance_counts(&app), [posts + 1, pages, comments, held]);
        let c = app
            .db
            .insert(
                "INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_karma, comment_approved, comment_agent, comment_type, comment_parent, user_id) \
                 VALUES (?1, 'A', 'a@example.com', '', '127.0.0.1', '2024-01-01 00:00:00', '2024-01-01 00:00:00', 'Hi', 0, '0', '', 'comment', 0, 0)",
                &crate::params![p],
            )
            .unwrap();
        assert_eq!(super::glance_counts(&app), [posts + 1, pages, comments, held + 1]);
        assert!(app.set_comment_status(c, "approve"));
        assert_eq!(super::glance_counts(&app), [posts + 1, pages, comments + 1, held]);
    }
}

#[cfg(test)]
mod asset_screen_tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Plugins' admin scripts load on their screens and the content lists, never on the plugin,
    /// code editor or account screens.
    #[test]
    fn no_plugin_scripts_on_sensitive_screens() {
        let app = crate::testsite::site("admin-sensitive");
        static FIRED: AtomicUsize = AtomicUsize::new(0);
        app.hooks.add_native("admin_enqueue_scripts", 10, "t", |_, _| {
            FIRED.fetch_add(1, Ordering::SeqCst);
            serde_json::Value::Null
        });
        let get = |path: &str| {
            let mut h = HashMap::new();
            h.insert("host".to_string(), "localhost".to_string());
            crate::app::set_current_user(1);
            let before = FIRED.load(Ordering::SeqCst);
            let r = super::handle(&app, &crate::http::Req::new("GET", &format!("{}{path}", crate::routes::ADMIN), h, Vec::new(), "192.0.2.9"));
            crate::app::set_current_user(0);
            (r.status, FIRED.load(Ordering::SeqCst) > before)
        };
        for p in ["/plugins", "/users", "/profile"] {
            let (status, fired) = get(p);
            assert!(status == 200 && !fired, "{p}: {status} {fired}");
            assert!(super::sensitive_screen(&format!("{}{p}", crate::routes::ADMIN)));
        }
        let (status, fired) = get("/posts");
        assert!(status == 200 && fired, "content list: {status} {fired}");
    }
}

#[cfg(test)]
mod block_editor_tests {
    use std::collections::HashMap;

    fn req(app: &crate::app::App, method: &str, path: &str, body: &str) -> crate::http::Resp {
        let mut h = HashMap::new();
        h.insert("host".to_string(), "localhost".to_string());
        if method == "POST" {
            h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
        }
        crate::app::set_current_user(1);
        let r = super::handle(app, &crate::http::Req::new(method, &format!("{}{path}", crate::routes::ADMIN), h, body.as_bytes().to_vec(), "192.0.2.9"));
        crate::app::set_current_user(0);
        r
    }

    /// Appearance › Demos: listed only with demos, previewed before anything is written, imported
    /// with a valid form only, and a theme's missing plugins offered for install.
    #[test]
    fn theme_demos_screen() {
        let app = crate::testsite::site("theme-demos-screen");
        let theme = crate::themes::active(&app).unwrap();
        let menu = |app: &crate::app::App| String::from_utf8_lossy(&req(app, "GET", "/themes.php", "").body).contains("theme-demos.php");
        assert!(!menu(&app), "no Demos item without demos");
        crate::demos::tests::write_demo(&theme.dir, "cafe");
        assert!(menu(&app));
        let list = String::from_utf8_lossy(&req(&app, "GET", "/theme-demos.php", "").body).to_string();
        assert!(list.contains("Café") && list.contains("demos/cafe/screenshot.webp") && list.contains("theme-demos.php?demo=cafe"), "{list}");
        let pages = app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='page'", &[]);
        let preview = String::from_utf8_lossy(&req(&app, "GET", "/theme-demos.php?demo=cafe", "").body).to_string();
        assert!(preview.contains("2 pages") && preview.contains("gone.png") && preview.contains("Front page") && preview.contains("Import demo"), "{preview}");
        assert_eq!(app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='page'", &[]), pages, "a preview writes nothing");
        let r = req(&app, "POST", "/theme-demos.php", "demo=cafe&_wpnonce=nope");
        assert!(r.status == 403 || String::from_utf8_lossy(&r.body).contains("expired"));
        assert_eq!(app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='page'", &[]), pages);
        let nonce = app.create_nonce("theme-demo", 1, &crate::app::session_token());
        let done = String::from_utf8_lossy(&req(&app, "POST", "/theme-demos.php", &format!("demo=cafe&_wpnonce={nonce}")).body).to_string();
        assert!(done.contains("imported") && done.contains("front page"), "{done}");
        assert_eq!(app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='page'", &[]), pages + 2);
        // A demo needing a plugin that isn't here: Import is off and the fix is offered.
        let json = theme.dir.join("demos/cafe/demo.json");
        std::fs::write(&json, std::fs::read_to_string(&json).unwrap().replacen("{", "{\"requires\": [\"zz-not-here\"], ", 1)).unwrap();
        let preview = String::from_utf8_lossy(&req(&app, "GET", "/theme-demos.php?demo=cafe", "").body).to_string();
        assert!(preview.contains("Needs these plugins first") && preview.contains("zz-not-here") && preview.contains("Import demo</button>") && preview.contains(" disabled>Import demo"), "{preview}");
        let _ = std::fs::remove_dir_all(theme.dir.join("demos"));
    }

    /// The Install buttons on the Themes and Demos screens install only for users who may install
    /// plugins (the screens themselves need less).
    #[test]
    fn plugin_install_buttons_need_install_plugins() {
        let app = crate::testsite::site("demo-install-cap");
        let mut roles = app.roles();
        roles["zz_designer"] = serde_json::json!({"name": "Designer", "capabilities": {"read": true, "edit_posts": true, "switch_themes": true, "edit_theme_options": true, "import": true}});
        app.update_option_json(&format!("{}user_roles", app.db.prefix), &roles);
        let uid = crate::testsite::user(&app, "designer", "zz_designer");
        crate::reqcache::invalidate();
        let nonce = app.create_nonce(super::directory_screen::NONCE, uid, &crate::app::session_token());
        for page in ["/themes.php", "/theme-demos.php"] {
            let mut h = HashMap::new();
            h.insert("host".to_string(), "localhost".to_string());
            h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
            crate::app::set_current_user(uid);
            let r = super::handle(
                &app,
                &crate::http::Req::new("POST", &format!("{}{page}", crate::routes::ADMIN), h, format!("directory=1&slug=zz-some-plugin&overwrite=1&_wpnonce={nonce}").into_bytes(), "192.0.2.9"),
            );
            crate::app::set_current_user(0);
            let body = String::from_utf8_lossy(&r.body);
            assert!(body.contains("aren't allowed to install") && !body.contains("isn't in the directory"), "{page}: {body}");
        }
    }

    /// The editor's model (parse, serialize, insert, remove) keeps Gutenberg content byte for byte:
    /// block-editor.test.js, run with Node when it is installed.
    #[test]
    fn model_round_trips_gutenberg_markup() {
        if std::process::Command::new("node").arg("--version").output().is_err() {
            eprintln!("node not installed: block editor model tests skipped");
            return;
        }
        let out = std::process::Command::new("node").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/src/admin/block-editor.test.js")).output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }

    /// The edit screen mounts the editor with its settings; its script and canvas styles are served.
    #[test]
    fn edit_screen_mounts_the_editor() {
        let app = crate::testsite::site("block-editor-screen");
        let r = req(&app, "GET", "/post-new.php", "");
        let body = String::from_utf8_lossy(&r.body).to_string();
        assert_eq!(r.status, 200);
        assert!(body.contains("<div id=\"rp-be\" class=\"rp-be\" x-ignore></div>"), "{body}");
        assert!(body.contains("id=\"rp-be-config\"") && body.contains("css/core-blocks.css?ver=") && body.contains("\"icons\":{\"align-center\":\"\\u003csvg"));
        assert!(body.contains("js/block-editor.js?ver="));
        let start = body.find("id=\"rp-be-config\">").unwrap() + "id=\"rp-be-config\">".len();
        let cfg: serde_json::Value = serde_json::from_str(&body[start..start + body[start..].find("</script>").unwrap()]).unwrap();
        assert!(cfg["tokens"].is_object() && cfg["previewNonce"].as_str().is_some_and(|n| !n.is_empty()));
        assert_eq!(cfg["sections"], serde_json::json!([]), "the bundled theme ships no sections");
        // A theme's sections (patterns/*.html) come with the editor's settings, `</script>` and all
        // kept inside the JSON.
        let dir = crate::themes::active(&app).unwrap().dir.join("patterns");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hero.html"), "<!--\nTitle: Hero\nKeywords: banner\n-->\n<!-- wp:html -->\n<script>x()</script><img src=\"{{ theme_uri }}/a.png\">\n<!-- /wp:html -->").unwrap();
        let body = String::from_utf8_lossy(&req(&app, "GET", "/post-new.php", "").body).to_string();
        let start = body.find("id=\"rp-be-config\">").unwrap() + "id=\"rp-be-config\">".len();
        let raw = &body[start..start + body[start..].find("</script>").unwrap()];
        let cfg: serde_json::Value = serde_json::from_str(raw).unwrap();
        let hero = &cfg["sections"][0];
        assert_eq!((hero["name"].as_str(), hero["title"].as_str(), hero["keywords"].as_str()), (Some("hero"), Some("Hero"), Some("banner")));
        let markup = hero["markup"].as_str().unwrap();
        assert!(markup.starts_with("<!-- wp:html -->") && markup.contains("<script>x()</script>") && markup.contains("/themes/") && !markup.contains("{{"), "{markup}");
        for (path, kind) in [("/js/block-editor.js", "javascript"), ("/css/core-blocks.css", "text/css")] {
            let r = req(&app, "GET", path, "");
            assert!(r.status == 200 && r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.contains(kind)), "{path}");
        }
    }

    /// Blocks the canvas can't show from saved HTML are rendered by the server as on the site.
    #[test]
    fn preview_renders_block_markup() {
        let app = crate::testsite::site("block-editor-preview");
        app.update_option("blogname", "Preview <Site>");
        let nonce = app.create_nonce("block-preview", 1, &crate::app::session_token());
        let post = |markup: &str, nonce: &str| {
            let body = format!("action=rp-block-preview&_ajax_nonce={nonce}&post_type=post&markup={}", crate::util::url_encode(markup));
            let r = req(&app, "POST", "/admin-ajax.php", &body);
            (r.status, serde_json::from_slice::<serde_json::Value>(&r.body).unwrap_or_default())
        };
        let (status, v) = post("<!-- wp:site-title /-->", &nonce);
        assert_eq!(status, 200, "{v}");
        let html = v["data"]["html"].as_str().unwrap();
        assert!(html.contains("Preview &lt;Site&gt;"), "{html}");
        // Static blocks come back as saved.
        let (_, v) = post("<!-- wp:group -->\n<div class=\"wp-block-group\"><!-- wp:paragraph -->\n<p>In</p>\n<!-- /wp:paragraph --></div>\n<!-- /wp:group -->", &nonce);
        assert!(v["data"]["html"].as_str().unwrap().contains("<p>In</p>"), "{v}");
        // A bad nonce or an oversized block is refused.
        assert_eq!(post("<!-- wp:site-title /-->", "nope").0, 403);
        assert_eq!(post(&"x".repeat(200_001), &nonce).0, 413);
        // A plugin kept to the front end doesn't run its blocks in the admin, plain `blocks` included.
        app.registry.write().blocks.insert("acme/legacy".into(), crate::hooks::Callback::Plugin("acme".into()));
        crate::plugins::scope::save_owner_scope(&app, "acme", Some(&crate::plugins::scope::Scope { areas: vec!["front".into()], ..Default::default() }));
        crate::plugins::scope::begin_request("/rp-admin/admin-ajax.php");
        let (status, _) = post("<!-- wp:group -->\n<div class=\"wp-block-group\"><!-- wp:acme/legacy /--></div>\n<!-- /wp:group -->", &nonce);
        crate::plugins::scope::end_request();
        assert_eq!(status, 404);
    }
}

#[cfg(test)]
mod content_dir_tests {
    /// The wizard's WordPress content folder: empty is none; a real wp-content folder is taken;
    /// a missing one, the site folder itself, or a folder without uploads/plugins/themes is refused.
    #[test]
    fn wizard_content_folder_is_checked() {
        let root = std::env::temp_dir().join(format!("rp-cdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("wp-content/uploads")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::create_dir_all(root.join("plugins")).unwrap();
        let c = |s: &str| super::check_content_dir(&root, s);
        assert_eq!(c("  "), Ok(None));
        assert_eq!(c("wp-content/"), Ok(Some("wp-content".into())));
        let abs = root.join("wp-content").display().to_string();
        assert_eq!(c(&abs), Ok(Some(abs.clone())));
        assert!(c("missing").unwrap_err().contains("wasn't found"));
        assert!(c("empty").unwrap_err().contains("doesn't look like"));
        assert!(c(".").unwrap_err().contains("site folder itself"));
        assert!(c("wp-content\n").is_ok() && c("wp\u{1}content").is_err());
        assert!(c("//").is_err() && c("C:\\").is_err(), "a bare root or drive is refused");
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod hidden_taxonomy_tests {
    use crate::app::Taxonomy;

    fn tax(name: &str, show_ui: Option<bool>, public: bool) -> Taxonomy {
        Taxonomy {
            capabilities: Default::default(),
            name: name.into(),
            label: format!("Label {name}"),
            singular: name.into(),
            object_types: vec!["post".into()],
            hierarchical: true,
            public,
            show_ui,
            publicly_queryable: None,
            show_in_rest: None,
            query_var: serde_json::Value::Null,
            rest_base: name.into(),
            rewrite_slug: name.into(),
            rewrite: serde_json::Value::Null,
            source: String::new(),
        }
    }

    /// `show_ui` off (or unset on a private taxonomy) keeps it out of the menu and the editor's
    /// boxes, as in WordPress (#22); its terms survive a save from the editor.
    #[test]
    fn hidden_taxonomies_stay_out_of_the_admin() {
        let app = crate::testsite::site("hidden-tax");
        {
            let mut r = app.registry.write();
            r.register_taxonomy(tax("zz_hidden", Some(false), true));
            r.register_taxonomy(tax("zz_private", None, false));
            r.register_taxonomy(tax("zz_shown", None, true));
            r.register_taxonomy(tax("zz_forced", Some(true), false));
        }
        let get = |path: &str| {
            let mut h = std::collections::HashMap::new();
            h.insert("host".to_string(), "localhost".to_string());
            crate::app::set_current_user(1);
            let r = super::handle(&app, &crate::http::Req::new("GET", &format!("{}{path}", crate::routes::ADMIN), h, vec![], "192.0.2.9"));
            crate::app::set_current_user(0);
            assert_eq!(r.status, 200, "{path}");
            String::from_utf8_lossy(&r.body).to_string()
        };
        for body in [get("/edit.php"), get("/post-new.php")] {
            assert!(body.contains("taxonomy=zz_shown") && body.contains("taxonomy=zz_forced"), "shown ones listed");
            assert!(!body.contains("taxonomy=zz_hidden") && !body.contains("taxonomy=zz_private"), "hidden ones not listed");
        }
        // Its own screens refuse it, as WordPress does; shown ones open.
        let status = |path: &str| {
            let mut h = std::collections::HashMap::new();
            h.insert("host".to_string(), "localhost".to_string());
            crate::app::set_current_user(1);
            let r = super::handle(&app, &crate::http::Req::new("GET", &format!("{}{path}", crate::routes::ADMIN), h, vec![], "192.0.2.9"));
            crate::app::set_current_user(0);
            r.status
        };
        assert_eq!(status("/edit-tags.php?taxonomy=zz_hidden"), 403);
        assert_eq!(status("/edit-tags.php?taxonomy=zz_shown"), 200);
        assert!(!get("/edit.php").contains("Label zz_hidden"), "no list column");
        let editor = get("/post-new.php");
        assert!(editor.contains("tax_present_zz_shown") && editor.contains("tax_present_zz_forced"));
        assert!(!editor.contains("tax_present_zz_hidden") && !editor.contains("tax_present_zz_private"));
    }
}

#[cfg(test)]
mod submenu_title_tests {
    /// A plugin names its menu's first sub-item (WordPress: add_submenu_page with the menu's own
    /// slug); unset, it repeats the menu title.
    #[test]
    fn first_sub_item_takes_the_plugins_label() {
        let app = crate::testsite::site("submenu-title");
        let d: crate::plugins::Describe = serde_json::from_value(serde_json::json!({"admin_pages": [
            {"slug": "zzshop", "title": "Shop", "top_level": true, "submenu_title": "Orders"},
            {"slug": "zzshop-settings", "title": "Settings", "parent": "zzshop"},
            {"slug": "zzforms", "title": "Forms", "top_level": true}
        ]}))
        .unwrap();
        crate::plugins::register_for_test(&app, "zzshop", d);
        let mut h = std::collections::HashMap::new();
        h.insert("host".to_string(), "localhost".to_string());
        crate::app::set_current_user(1);
        let r = super::handle(&app, &crate::http::Req::new("GET", &format!("{}/", crate::routes::ADMIN), h, vec![], "192.0.2.9"));
        crate::app::set_current_user(0);
        let body = String::from_utf8_lossy(&r.body).to_string();
        let menu = |slug: &str| body.matches(&format!("page={slug}\"")).count();
        assert!(body.contains(">Orders<"), "first item renamed");
        assert!(menu("zzshop") >= 2 && body.contains(">Forms<"), "{}", menu("zzshop"));
    }
}

#[cfg(test)]
mod type_menu_tests {
    use serde_json::json;

    /// show_in_menu false / a parent menu, and menu_position, as in WordPress.
    #[test]
    fn content_types_choose_their_menu() {
        let app = crate::testsite::site("type-menus");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        for t in [
            json!({"name": "zz_hidden_menu", "label": "Hidden Things", "show_in_menu": false, "source": "zz"}),
            json!({"name": "zz_under", "label": "Under Tools", "show_in_menu": "tools.php", "source": "zz"}),
            json!({"name": "zz_first", "label": "First Things", "menu_position": 3, "source": "zz"}),
        ] {
            let ty: crate::app::PostType = serde_json::from_value(t).unwrap();
            app.registry.write().register_post_type(ty);
        }
        let mut h = std::collections::HashMap::new();
        h.insert("host".to_string(), "localhost".to_string());
        let req = crate::http::Req::new("GET", "/rp-admin/index.php", h, Vec::new(), "192.0.2.60");
        crate::app::set_current_user(admin);
        let html = String::from_utf8_lossy(&super::handle(&app, &req).body).to_string();
        crate::app::set_current_user(0);
        assert!(!html.contains("Hidden Things"), "show_in_menu false: no entry");
        let tools = html.find("Site Health").unwrap();
        let under = html.find("Under Tools").unwrap();
        assert!(under > tools, "listed with the Tools items");
        let first = html.find("First Things").unwrap();
        assert!(first < html.find(">Posts<").unwrap(), "menu_position 3 comes before Posts (5)");
    }
}
