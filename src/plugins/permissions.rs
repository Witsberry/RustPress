//! Plugin permissions: what a plugin may do through the site.
//!
//! Declared in `plugin.json` (`"permissions": ["content:read", "options"]`) or in a PHP plugin's
//! header (`Permissions: content:read, options`). Enforced on every call a plugin makes back
//! into the site — options and the REST API (host calls and plugin-token requests).
//!
//! | permission      | allows |
//! |-----------------|--------|
//! | (none needed)   | its own options (`<slug>_…`), public settings (site name, URLs, formats), its own REST routes |
//! | `content:read`  | reading posts, pages, media, comments, terms through the REST API (incl. drafts) |
//! | `content:write` | creating, changing and deleting them |
//! | `options`       | reading and changing any site option |
//! | `users`         | the users API |
//! | `site`          | settings, plugins and themes APIs |
//! | `mail`          | sending email from the site (wp_mail) |
//! | `network`       | calling other websites (payments, shipping, APIs); limited to the hosts in `network` when listed |
//! | `uploads`       | reading files in the uploads folder (`upload_get`, `http`'s `body_upload`): storage plugins (S3, R2) |
//! | `tables`        | SQL on tables already in the database that it lists in `tables` (a moved shop's `wc_orders`) |
//! | `full`          | everything (same as declaring nothing) |
//!
//! WebAssembly plugins are fully sandboxed, so for them this is the whole boundary. Process
//! and HTTP plugins run as programs on the server: permissions govern what the site lets them
//! do, but they could still reach files or the network directly — they need your trust.

pub const ALL: &[(&str, &str)] = &[
    ("content:read", "Read content"),
    ("content:write", "Change content"),
    ("options", "Site options"),
    ("users", "Users"),
    ("site", "Settings, plugins & themes"),
    ("mail", "Send email"),
    ("network", "Call other websites"),
    ("uploads", "Read uploaded files (storage plugins)"),
    ("tables", "Existing database tables it names"),
    ("admin", "Scripts and HTML in the admin and login screens"),
];

/// Hooks whose output (or enqueued assets) lands on admin or login screens, where it runs with the
/// owner's session: a plugin needs "admin" to be called on them.
pub fn admin_output_hook(hook: &str) -> bool {
    matches!(
        hook,
        "admin_head"
            | "admin_footer"
            | "admin_notices"
            | "all_admin_notices"
            | "admin_print_scripts"
            | "admin_print_styles"
            | "admin_print_footer_scripts"
            | "admin_enqueue_scripts"
            | "login_enqueue_scripts"
            | "login_head"
            | "login_footer"
            | "login_form"
            | "login_message"
            | "register_form"
            | "lostpassword_form"
            | "enqueue_block_editor_assets"
            | "in_admin_header"
            | "in_admin_footer"
            | "wp_dashboard_setup"
    )
}

/// The option an option hook reads or changes (`option_x`, `pre_option_x`, `update_option_x`…).
fn option_hook(hook: &str) -> Option<&str> {
    ["pre_update_option_", "update_option_", "pre_option_", "default_option_", "option_"].iter().find_map(|p| hook.strip_prefix(p))
}

/// Hooks about any option changing (name, old and new value of every setting).
fn generic_option_hook(hook: &str) -> bool {
    matches!(hook, "added_option" | "updated_option" | "deleted_option")
}

/// Hooks that hand listeners a whole post (draft text, password): `save_post`, `save_post_<type>`,
/// `wp_insert_post`, `transition_post_status`, `post_updated` and `<status>_<type>` (`publish_post`).
pub fn post_data_hook(hook: &str) -> bool {
    matches!(hook, "save_post" | "wp_insert_post" | "transition_post_status" | "post_updated")
        || ["save_post_", "publish_", "private_", "draft_", "pending_", "future_"].iter().any(|p| hook.starts_with(p))
}

/// Hooks that hand a listener secrets or powers beyond what it declared: checked before a
/// plugin is called on them (cheap test first, so other hooks cost nothing).
pub fn sensitive_hook(hook: &str) -> bool {
    admin_output_hook(hook)
        || matches!(hook, "user_has_cap" | "map_meta_cap" | "retrieve_password_key" | "wp_mail" | "realtime_authorize")
        || option_hook(hook).is_some()
        || generic_option_hook(hook)
        || post_data_hook(hook)
        || privacy_hook(hook)
}

/// Personal data exporters and erasers (privacy.rs): they are handed a person's email address and
/// see what other plugins export, so they need `users` and `content:read`; only the core fires them.
pub fn privacy_hook(hook: &str) -> bool {
    matches!(hook, "wp_privacy_personal_data_exporters" | "wp_privacy_personal_data_erasers")
}

/// What a listener allowed on a sensitive hook still mustn't see: post passwords go only to
/// plugins with full access (the post objects of `post_data_hook`s).
pub fn redact_hook_args(perms: &Option<Vec<String>>, hook: &str, args: &mut [serde_json::Value]) {
    if !post_data_hook(hook) || has(perms, "full") {
        return;
    }
    for a in args.iter_mut() {
        if let Some(o) = a.as_object_mut() {
            for k in ["password", "post_password"] {
                if o.get(k).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()) {
                    o.insert(k.into(), serde_json::Value::String(String::new()));
                }
            }
        }
    }
}

/// Whether a plugin with these permissions may be called on `hook`. `extra`: the hook's
/// arguments after the filtered value (empty when registering, so only fixed rules apply).
/// - capabilities, password-reset links, outgoing mail (reset links, a changed `to`): `full` only;
/// - option hooks: as if writing the option (secret options never; site options need `site`);
/// - realtime_authorize: only for the plugin's own channels (`private-<slug>-…`);
/// - added_option / updated_option / deleted_option: `options`, and never for a secret option;
/// - personal data exporters and erasers: `users` and `content:read`;
/// - hooks carrying whole posts: `content:read` (passwords blanked unless `full`, see
///   `redact_hook_args`); the plugin's own hooks (`<slug>_…`) stay its own.
pub fn hook_allowed(perms: &Option<Vec<String>>, slug: &str, hook: &str, extra: &[serde_json::Value]) -> bool {
    if admin_output_hook(hook) {
        return has(perms, "admin");
    }
    if matches!(hook, "user_has_cap" | "map_meta_cap" | "retrieve_password_key" | "wp_mail") {
        return has(perms, "full");
    }
    if hook == "realtime_authorize" {
        return match extra.get(1).and_then(|c| c.as_str()) {
            Some(ch) => {
                let rest = ch.strip_prefix("private-").or_else(|| ch.strip_prefix("presence-")).unwrap_or(ch);
                own_hook(slug, rest)
            }
            None => true,
        };
    }
    if privacy_hook(hook) {
        return has(perms, "users") && has(perms, "content:read");
    }
    if generic_option_hook(hook) {
        return has(perms, "options") && !extra.first().and_then(|n| n.as_str()).is_some_and(secret_option);
    }
    if post_data_hook(hook) && !own_hook(slug, hook) {
        return has(perms, "content:read");
    }
    match option_hook(hook) {
        Some(name) => option_allowed(perms, slug, name, true),
        None => true,
    }
}

/// Why `hook_allowed` refused a registration on `hook` (no extra arguments), as a fix.
pub fn hook_refusal(perms: &Option<Vec<String>>, slug: &str, hook: &str) -> String {
    let add = |p: &str| format!("it needs the {p} permission: add it to the plugin's permissions");
    if admin_output_hook(hook) {
        return add("admin");
    }
    if matches!(hook, "user_has_cap" | "map_meta_cap" | "retrieve_password_key" | "wp_mail") {
        return add("full");
    }
    if privacy_hook(hook) {
        return add("users and content:read");
    }
    if generic_option_hook(hook) {
        return add("options");
    }
    if post_data_hook(hook) && !own_hook(slug, hook) {
        return add("content:read");
    }
    match option_hook(hook) {
        Some(name) => format!("it filters the setting “{name}”, and {}", option_refusal(perms, slug, name, true)),
        None => "refused".into(),
    }
}

/// Permissions `new` has that `old` didn't (empty: nothing gained). No list means full access.
pub fn widened(old: &Option<Vec<String>>, new: &Option<Vec<String>>) -> Vec<String> {
    match (old, new) {
        (None, _) => vec![],
        (Some(_), None) => vec!["full".into()],
        (Some(_), Some(n)) => n.iter().filter(|p| !has(old, p) && !(p.as_str() == "content:read" && has(old, "content:write"))).cloned().collect(),
    }
}

/// Runtimes that run inside the WebAssembly sandbox (or run nothing).
fn sandboxed_runtime(r: &str) -> bool {
    matches!(r, "wasm" | "js" | "none")
}

/// What an update gains over the installed plugin: permissions (`widened`), hosts it may call
/// (an emptied `network` list means any host) and leaving the WebAssembly sandbox.
pub fn widened_manifest(old: &super::Manifest, new: &super::Manifest) -> Vec<String> {
    let mut more = widened(&old.permissions, &new.permissions);
    if !old.network.is_empty() {
        if new.network.is_empty() {
            more.push("network: any host".into());
        } else {
            more.extend(new.network.iter().filter(|h| !old.network.iter().any(|o| o.eq_ignore_ascii_case(h))).map(|h| format!("network: {h}")));
        }
    }
    more.extend(new.tables.iter().filter(|t| !old.tables.contains(t)).map(|t| format!("tables: {t}")));
    more.extend(new.takes_over.iter().filter(|t| !old.takes_over.contains(t)).map(|t| format!("takes over: {t}")));
    // What it lets another plugin take over of its own: the owner sees that too.
    more.extend(new.hands_out.iter().filter(|t| !old.hands_out.contains(t)).map(|t| format!("hands out to an add-on: {t}")));
    if sandboxed_runtime(&old.runtime) && !sandboxed_runtime(&new.runtime) {
        more.push(format!("runtime: {}", if new.runtime.is_empty() { "stdio" } else { &new.runtime }));
    }
    more
}

/// Slugs that would make core options or hooks look like the plugin's own (`blogname`,
/// `page_on_front`, `wp_…` cron hooks): such a plugin gets no "own" options or hooks.
const RESERVED: &[&str] = &[
    "admin",
    "active",
    "auth",
    "auto",
    "avatar",
    "blacklist",
    "blog",
    "blogname",
    "blogdescription",
    "can",
    "category",
    "close",
    "comment",
    "comments",
    "core",
    "cron",
    "date",
    "db",
    "default",
    "disallowed",
    "embed",
    "fresh",
    "gmt",
    "hack",
    "home",
    "html",
    "image",
    "initial",
    "large",
    "links",
    "logged",
    "mailserver",
    "medium",
    "menu",
    "moderation",
    "nav",
    "nonce",
    "options",
    "page",
    "permalink",
    "ping",
    "posts",
    "recently",
    "require",
    "role",
    "rp",
    "rss",
    "secret",
    "show",
    "sidebars",
    "site",
    "siteurl",
    "start",
    "sticky",
    "stylesheet",
    "tag",
    "template",
    "theme",
    "thread",
    "thumbnail",
    "time",
    "timezone",
    "upload",
    "uploads",
    "use",
    "user",
    "users",
    "widget",
    "wordpress",
    "wp",
    "wplang",
];

pub fn reserved_slug(slug: &str) -> bool {
    let s = slug.to_ascii_lowercase().replace('-', "_");
    RESERVED.contains(&s.as_str()) || RESERVED.iter().any(|r| s.starts_with(&format!("{r}_")) && ["wp", "rp", "theme", "widget"].contains(r))
}

/// Public settings any plugin may read.
const PUBLIC_OPTIONS: &[&str] = &[
    "blogname",
    "blogdescription",
    "home",
    "siteurl",
    "date_format",
    "time_format",
    "timezone_string",
    "gmt_offset",
    "start_of_week",
    "posts_per_page",
    "permalink_structure",
    "show_on_front",
    "page_on_front",
    "page_for_posts",
    "stylesheet",
    "template",
    "WPLANG",
    "blog_charset",
];

/// Shown on its own line when the owner approves a plugin that may read any option: what
/// `secret_option` keeps from it, and what it doesn't (other plugins' keys).
pub const OPTIONS_NOTE: &str =
    "Can read and change other plugins' settings, including any keys they store. RustPress's own keys (AI providers, mail, CDN, static publishing, realtime) stay hidden from it.";

/// Options no plugin can touch, whatever it declares: AI providers and keys, and mail (a plugin
/// could otherwise redirect password-reset mail).
pub fn secret_option(name: &str) -> bool {
    name.starts_with("rp_ai")
        || name == "rp_realtime_apps"
        || name == "rp_mail"
        || name == "rp_mail_queue"
        || name == "rp_headless"
        || name == "rp_cdn"
        || name.starts_with("rp_static_publish")
        || name.starts_with("rp_directory")
        || name == "rp_plugin_signers"
        || name == super::TYPE_OWNERS
        || name == super::health::GUARDS_OPTION
        || name == super::sandbox::UNSANDBOXED_OPTION
        || name == super::remote::INSTALLS
}

/// Options that control who can do what or what code runs: changing them needs "site".
fn site_option(name: &str) -> bool {
    control_option(name) || name.starts_with("rp_")
}

/// The roles (`<table prefix>user_roles`, whatever the prefix), active code, theme, sign-ups and
/// addresses: needs "site" even when the name looks like a plugin's own (prefix `rp_shop_`).
pub fn control_option(name: &str) -> bool {
    ["active_plugins", "stylesheet", "template", "default_role", "users_can_register", "siteurl", "home", "admin_email", "cron", "permalink_structure", "recently_activated"].contains(&name)
        || name.ends_with("_user_roles")
        || name.starts_with("theme_mods_")
}

pub fn has(perms: &Option<Vec<String>>, need: &str) -> bool {
    if need == "never" {
        return false;
    }
    match perms {
        None => true,
        Some(p) => p.iter().any(|x| x == "full" || x == need || (need == "content:read" && x == "content:write")),
    }
}

/// A hook named after the plugin (`my-plugin_daily`, `my_plugin_cleanup`).
pub fn own_hook(slug: &str, hook: &str) -> bool {
    own_option(slug, hook)
}

/// Installed plugins' slugs (kept by `Plugins::discover`), so a name that fits two plugins
/// (`shop_orders_key`: "shop" and "shop-orders") belongs to the longer one only.
static KNOWN_SLUGS: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

pub fn set_known_slugs(slugs: Vec<String>) {
    if let Ok(mut k) = KNOWN_SLUGS.write() {
        *k = slugs;
    }
}

/// `name` is `slug` or starts with it and `_`, `-` or `/` (WordPress plugins' hooks:
/// `elementor/frontend/init`).
pub fn named_after(slug: &str, name: &str) -> bool {
    let a = slug.replace('-', "_");
    [slug, a.as_str()].iter().any(|s| name == *s || [format!("{s}_"), format!("{s}-"), format!("{s}/")].iter().any(|p| name.starts_with(p.as_str())))
}

/// Names active plugins took over (`takes_over` in plugin.json, a drop-in for another plugin):
/// (name, slug of the plugin that took it). Valid ones only (`takeover_problem`).
static TAKEN: std::sync::RwLock<Vec<(String, String)>> = std::sync::RwLock::new(Vec::new());

pub fn set_taken(taken: Vec<(String, String)>) {
    if let Ok(mut t) = TAKEN.write() {
        *t = taken;
    }
}

/// Why `slug` can't take over the plugin name `name`, given every installed plugin's slug and the
/// active plugins with what each takes over. None: it may. Names compare as `named_after` does
/// (lowercase, `-` as `_`), and a name that extends an installed plugin's or another taker's, or is
/// extended by it (`shop_secret` beside `shop`), is refused like `slug_clash`: it would win their
/// names (the longer name owns them).
pub fn takeover_problem(slug: &str, name: &str, installed: &[String], active: &[Taker]) -> Option<String> {
    let u = |s: &str| s.to_ascii_lowercase().replace('-', "_");
    let overlap = |a: &str, b: &str| a.starts_with(&format!("{b}_")) || b.starts_with(&format!("{a}_"));
    // A narrower name a taker hands out (inside one of its own takeovers): an add-on may take it.
    let hands = |t: &Taker, name: &str| t.hands_out.iter().any(|h| u(h) == name) && t.takes_over.iter().any(|x| name.starts_with(&format!("{}_", u(x))));
    let n = u(name);
    if n.len() < 3 || n.len() > 60 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Some(format!("takes_over “{name}”: give the other plugin's folder name (letters, digits, - and _, at least 3)"));
    }
    let me = u(slug);
    if n == me || overlap(&n, &me) {
        return Some(format!("takes_over “{name}” is, or overlaps, the plugin's own name: remove it"));
    }
    if reserved_slug(&n) && !rp_plugin_slug(&n) {
        return Some(format!("takes_over “{name}”: a name RustPress or WordPress uses can't be taken over"));
    }
    if active.iter().any(|t| u(&t.slug) == n) {
        return Some(format!("takes_over “{name}”: that plugin is active; deactivate it first"));
    }
    // An installed plugin an active drop-in took over can't run beside it, and its names are the
    // drop-in's: the takeover rules below decide (an add-on with a handed-out slice of it).
    let taken_over = |o: &str| active.iter().any(|t| u(&t.slug) != me && t.takes_over.iter().any(|x| u(x) == u(o)));
    if let Some(o) = installed.iter().find(|o| u(o) != me && overlap(&n, &u(o)) && !taken_over(o)) {
        return Some(format!("takes_over “{name}” overlaps the installed plugin “{o}” and would take its settings: give the exact folder name of the plugin it replaces"));
    }
    let mine = active.iter().find(|t| u(&t.slug) == me);
    for t in active.iter().filter(|t| u(&t.slug) != me) {
        for x in t.takes_over.iter().map(|x| u(x)) {
            let other = &t.slug;
            if x == n {
                return Some(format!("takes_over “{name}”: the plugin “{other}” already takes it over; only one plugin can"));
            }
            // Mine inside theirs: only if they hand it out. A nearer owner inside theirs (an add-on
            // they handed a slice to) decides for its own slice instead: chains of add-ons.
            let nearer = active.iter().any(|t2| {
                u(&t2.slug) != me
                    && t2.takes_over.iter().any(|y| {
                        let y = u(y);
                        // Only a link its own encloser handed out counts: every step of a chain was given.
                        y.len() > x.len() && y.starts_with(&format!("{x}_")) && n.starts_with(&format!("{y}_")) && hands(t, &y)
                    })
            });
            if n.starts_with(&format!("{x}_")) && !nearer && !hands(t, &n) {
                return Some(format!("takes_over “{name}”: the plugin “{other}” takes over “{x}”, which covers it; it can only be taken if “{other}” lists “{name}” in its hands_out"));
            }
            // Theirs inside mine: only if I hand it out, or an owner between us (an add-on I handed
            // a slice to) does.
            let between = active.iter().any(|t2| {
                u(&t2.slug) != me
                    && t2.takes_over.iter().any(|y| {
                        let y = u(y);
                        y.starts_with(&format!("{n}_")) && x.starts_with(&format!("{y}_")) && mine.is_some_and(|m| hands(m, &y))
                    })
            });
            if x.starts_with(&format!("{n}_")) && !between && !mine.is_some_and(|m| hands(m, &x)) {
                return Some(format!("takes_over “{name}”: the active plugin “{other}” takes over “{x}” inside it; list “{x}” in this plugin's hands_out, or deactivate “{other}”"));
            }
        }
    }
    None
}

/// An active plugin's takeovers (`takes_over`) and the narrower names it leaves to add-ons
/// (`hands_out`).
#[derive(Debug, Clone, Default)]
pub struct Taker {
    pub slug: String,
    pub takes_over: Vec<String>,
    pub hands_out: Vec<String>,
}

/// The active drop-in that takes over `slug` (or a name overlapping it), if any: `slug` can't run
/// beside it.
pub fn taken_by<'a>(slug: &str, active: &'a [Taker]) -> Option<&'a str> {
    let u = |s: &str| s.to_ascii_lowercase().replace('-', "_");
    let me = u(slug);
    let hits = |x: &String| {
        let x = u(x);
        x == me || x.starts_with(&format!("{me}_")) || me.starts_with(&format!("{x}_"))
    };
    active.iter().find(|t| u(&t.slug) != me && t.takes_over.iter().any(hits)).map(|t| t.slug.as_str())
}

/// Another plugin whose slug extends this one or is extended by it (`stripe` and
/// `stripe-secret`): names such as `stripe_secret_key` would fit both, so the two can't be
/// installed together (the longer one would own the shorter one's settings, hooks and meta).
pub fn slug_clash<'a>(slug: &str, others: impl IntoIterator<Item = &'a String>) -> Option<String> {
    let u = |s: &str| s.to_ascii_lowercase().replace('-', "_");
    let me = u(slug);
    others
        .into_iter()
        .find(|o| {
            let o = u(o);
            o != me && (o.starts_with(&format!("{me}_")) || me.starts_with(&format!("{o}_")))
        })
        .cloned()
}

pub fn clash_message(slug: &str, other: &str) -> String {
    format!("“{slug}” can't be installed beside “{other}”: one name starts with the other, so their settings would get mixed up. Rename the plugin's folder (e.g. without the hyphen) or remove “{other}” first.")
}

pub fn known_slugs() -> Vec<String> {
    KNOWN_SLUGS.read().map(|k| k.clone()).unwrap_or_default()
}

/// Who a REST namespace's first part (`hello` in `hello/v1`) belongs to, if not `slug`: the
/// installed plugin it is named after (the longest such slug), else the plugin that registered
/// routes there first (`used`: (first part, plugin)). A plugin's own name is always its own.
pub fn namespace_taken(slug: &str, first: &str, known: &[String], used: &[(String, String)]) -> Option<String> {
    let taken = TAKEN.read().map(|t| t.clone()).unwrap_or_default();
    namespace_taken_in(slug, first, known, used, &taken)
}

/// `namespace_taken` with given takeovers: a namespace a plugin took over (or was handed) is its
/// own, as its settings are, whoever registered routes there first.
fn namespace_taken_in(slug: &str, first: &str, known: &[String], used: &[(String, String)], taken: &[(String, String)]) -> Option<String> {
    let first = first.to_ascii_lowercase();
    if !taken.is_empty() && own_option_in(slug, &first, known, taken) && taken.iter().any(|(n, s)| s == slug && named_after(&n.to_ascii_lowercase().replace('-', "_"), &first.replace('-', "_"))) {
        return None;
    }
    let named = |o: &str| !reserved_slug(o) && named_after(&o.to_ascii_lowercase(), &first);
    if let Some(owner) = known.iter().filter(|o| o.as_str() != slug && named(o)).max_by_key(|o| o.len()) {
        if !(named(slug) && slug.len() > owner.len()) {
            return Some(owner.clone());
        }
    }
    if named(slug) {
        return None;
    }
    used.iter().find(|(f, s)| *f == first && s != slug).map(|(_, s)| s.clone())
}

/// First word of every `rp_…` name the core uses (options, hooks, meta, cookies), plus the
/// `rp_` table prefix's user meta (`rp_capabilities`, `rp_user_level`). A plugin named
/// `rp-<word>…` owns `rp_<word>_…` like any plugin, unless its word is one of these: `rp-shop`
/// gets `rp_shop_currency`, `rp-media` gets nothing (`rp_media_url_base` is the core's).
/// `core_rp_words_cover_the_source` keeps the list complete.
const CORE_RP_WORDS: &[&str] = &[
    "2fa",
    "add",
    "address",
    "admin",
    "agent",
    "ai",
    "api",
    "app",
    "attachment",
    "base",
    "bench",
    "body",
    "box",
    "browser",
    "cache",
    "capabilities",
    "cdn",
    "cleared",
    "commenter",
    "content",
    "convert",
    "create",
    "cron",
    "csrf",
    "current",
    "customize",
    "dashboard",
    "date",
    "db",
    "demo",
    "design",
    "directory",
    "offline",
    "engine",
    "enqueue",
    "field",
    "file",
    "footer",
    "frame",
    "handle",
    "head",
    "headless",
    "hook",
    "host",
    "housekeeping",
    "http",
    "ids",
    "import",
    "job",
    "key",
    "known",
    "leak",
    "llms",
    "loaded",
    "log",
    "mail",
    "media",
    "meta",
    "minify",
    "my",
    "notifications",
    "notify",
    "opened",
    "p",
    "page",
    "permalink",
    "plugin",
    "plugins",
    "post",
    "postmeta",
    "posts",
    "preview",
    "pseudo",
    "public",
    "pwa",
    "query",
    "rate",
    "read",
    "realtime",
    "redirects",
    "refresh",
    "register",
    "remote",
    "render",
    "route",
    "safe",
    "save",
    "saved",
    "schema",
    "search",
    "seo",
    "set",
    "setcookie",
    "settings",
    "setup",
    "site",
    "speculation",
    "static",
    "template",
    "theme",
    "timing",
    "update",
    "upload",
    "user",
    "webp",
];

/// `rp-shop`, `rp_shop_orders`: a plugin in the `rp` namespace whose first word the core doesn't use.
fn rp_plugin_slug(slug: &str) -> bool {
    let s = slug.to_ascii_lowercase().replace('-', "_");
    let Some(rest) = s.strip_prefix("rp_") else { return false };
    let word = rest.split('_').next().unwrap_or("");
    word.len() >= 2 && !CORE_RP_WORDS.contains(&word) && !reserved_slug(rest)
}

pub fn own_option(slug: &str, name: &str) -> bool {
    let known = KNOWN_SLUGS.read().map(|k| k.clone()).unwrap_or_default();
    let taken = TAKEN.read().map(|t| t.clone()).unwrap_or_default();
    own_option_in(slug, name, &known, &taken)
}

/// `own_option` against given installed slugs and takeovers: named after the plugin, or after a
/// plugin it took over; a longer installed or taken-over name that fits wins.
fn own_option_in(slug: &str, name: &str, known: &[String], taken: &[(String, String)]) -> bool {
    // Hooks the core fires or guards (`rest_api_init`, `user_has_cap`, `update_option_x`) are
    // nobody's, whatever a plugin is called or takes over: owning one would skip its permission.
    if crate::hooks::core_fired(name) || (sensitive_hook(name) && !post_data_hook(name)) {
        return false;
    }
    let direct = !(reserved_slug(slug) && !rp_plugin_slug(slug)) && named_after(slug, name);
    // Names compare as MySQL and WordPress plugins spell them: any case, `-` as `_`.
    let lname = name.to_ascii_lowercase().replace('-', "_");
    let fits = |owner: &str| named_after(&owner.to_ascii_lowercase().replace('-', "_"), &lname);
    let len = if direct { Some(slug.len()) } else { taken.iter().filter(|(n, s)| s == slug && fits(n)).map(|(n, _)| n.len()).max() };
    let Some(len) = len else { return false };
    // Post hooks (`save_post`, `publish_post`, `draft_page`) for a plugin called `save` or
    // `publish`, or taking such a name over; `publish_tools_daily` stays `publish-tools`' own.
    let base = if direct { slug.to_string() } else { taken.iter().filter(|(n, s)| s == slug && fits(n)).map(|(n, _)| n.clone()).max_by_key(|n| n.len()).unwrap_or_default() };
    if post_data_hook(name) && ["save", "publish", "private", "draft", "pending", "future", "post", "transition", "save_post"].contains(&base.to_ascii_lowercase().replace('-', "_").as_str()) {
        return false;
    }
    // A longer owner wins whatever the spelling: MySQL finds `x_STRIPE_key` as `x_stripe_key`.
    !known.iter().any(|o| o.len() > len && o != slug && fits(o)) && !taken.iter().any(|(n, s)| s != slug && n.len() > len && fits(n))
}

/// An option name or meta key from a plugin that names exactly one row everywhere: printable
/// ASCII without leading or trailing spaces. MySQL compares these names ignoring case, trailing
/// spaces and many Unicode differences (`ｒｐ_mail`, `rp_mail `), so anything else could reach a
/// row the checks below never saw.
pub fn plain_name(name: &str) -> bool {
    name.len() <= 191 && name.bytes().all(|b| (b' '..=b'~').contains(&b)) && name.trim() == name
}

pub fn option_allowed(perms: &Option<Vec<String>>, slug: &str, name: &str, write: bool) -> bool {
    if !plain_name(name) || name.is_empty() {
        return false;
    }
    // Checked as MySQL finds the row: `DEFAULT_ROLE` is `default_role`.
    let lower = name.to_ascii_lowercase();
    if secret_option(&lower) {
        return false;
    }
    // An `rp-…` plugin's own keys are `rp_…` too, not the core's: no "site" permission needed.
    if own_option(slug, name) && (!site_option(&lower) || (lower.starts_with("rp_") && rp_plugin_slug(slug) && !control_option(&lower))) {
        return true;
    }
    if !write && PUBLIC_OPTIONS.contains(&name) {
        return true;
    }
    if write && site_option(&lower) {
        return has(perms, "site");
    }
    has(perms, "options")
}

/// Why `option_allowed` refuses `name` to `slug`, as a fix the plugin's author can apply. One
/// place, so the message always matches the rule.
pub fn option_refusal(perms: &Option<Vec<String>>, slug: &str, name: &str, write: bool) -> String {
    let lower = name.to_ascii_lowercase();
    let own = format!("{}_", slug.to_ascii_lowercase().replace('-', "_"));
    let rename = format!("name it {own}{}", lower.strip_prefix(&own).unwrap_or(&lower));
    if !plain_name(name) || name.is_empty() {
        return "use plain ASCII letters, digits, _ and -, with no space at either end".into();
    }
    if secret_option(&lower) {
        return "it is one of RustPress's private settings, which no plugin can use".into();
    }
    if reserved_slug(slug) && !rp_plugin_slug(slug) {
        return format!("the plugin's folder name “{slug}” is one RustPress or WordPress uses, so it owns no settings: rename the plugin folder");
    }
    if named_after(slug, name) && !own_option(slug, name) {
        let owner = known_slugs().into_iter().filter(|o| o.len() > slug.len() && named_after(o, name)).max_by_key(|o| o.len()).unwrap_or_default();
        return format!("it belongs to the plugin “{owner}” (the longer name wins): {rename}_… or another name only this plugin starts with");
    }
    if write && site_option(&lower) {
        if own_option(slug, name) {
            return "it controls the whole site (roles, active plugins, theme, addresses): add the site permission, or use another name".into();
        }
        return format!("it is RustPress's or the site's own setting: {rename}, or add the site permission if the plugin really must change it");
    }
    if !has(perms, "options") {
        return format!("it isn't named after the plugin: {rename}, or add the options permission to change other plugins' settings");
    }
    "refused".into()
}

/// The permission a REST request needs, or None for routes any plugin may call (its own).
pub fn rest_needs(_slug: &str, method: &str, path: &str) -> Option<&'static str> {
    let p = path.split('?').next().unwrap_or("").trim_start_matches("/rp-json").trim_start_matches("/wp-json").trim_start_matches('/');
    let read = matches!(method.to_ascii_uppercase().as_str(), "GET" | "HEAD" | "OPTIONS");
    if p.starts_with("rp/v1/ai") {
        return Some("never");
    }
    if p.starts_with("rp/v1/host") {
        return None;
    }
    if p.starts_with("wp/v2/users") {
        return Some("users");
    }
    if ["wp/v2/settings", "wp/v2/plugins", "wp/v2/themes", "rp/v1/options", "rp/v1/themes", "rp/v1/hooks", "wp-rs/v1/options", "wp-rs/v1/themes", "wp-rs/v1/hooks"].iter().any(|x| p.starts_with(x)) {
        return Some("site");
    }
    if p.starts_with("wp/v2") || p.is_empty() {
        return Some(if read { "content:read" } else { "content:write" });
    }
    None
}

pub fn denied(slug: &str, need: &str, what: &str) -> String {
    if need == "never" {
        return format!("Plugins can't use the AI API ({what}).");
    }
    format!("The plugin “{slug}” is not allowed to {what}: it needs the “{need}” permission (add it to its Permissions header or plugin.json).")
}

/// Short label for screens.
pub fn label(perms: &Option<Vec<String>>) -> String {
    match perms {
        None => "Full access".into(),
        Some(p) if p.iter().any(|x| x == "full") => "Full access".into(),
        Some(p) if p.is_empty() => "No site access".into(),
        Some(p) => p.iter().map(|x| ALL.iter().find(|(k, _)| k == x).map(|y| y.1.to_string()).unwrap_or_else(|| x.clone())).collect::<Vec<_>>().join(", "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules() {
        let none: Option<Vec<String>> = Some(vec![]);
        let reader = Some(vec!["content:read".to_string()]);
        assert!(option_allowed(&none, "my-plugin", "my_plugin_color", true));
        assert!(option_allowed(&none, "my-plugin", "blogname", false));
        assert!(!option_allowed(&none, "my-plugin", "blogname", true));
        assert!(!option_allowed(&none, "my-plugin", "admin_email", false));
        assert!(!option_allowed(&None, "x", "rp_ai", false));
        assert_eq!(rest_needs("x", "GET", "/wp/v2/posts"), Some("content:read"));
        assert!(has(&reader, "content:read") && !has(&reader, "content:write"));
        assert_eq!(rest_needs("x", "POST", "/wp/v2/users"), Some("users"));
        assert_eq!(rest_needs("x", "GET", "/myplug/v1/thing"), None);
        assert!(!has(&reader, "never") && !has(&Some(vec!["full".into()]), "never"));
        assert!(!option_allowed(&none, "blogname", "blogname", true) && !option_allowed(&none, "page", "page_on_front", true));
        assert!(!own_hook("wp", "wp_scheduled_delete") && own_hook("my-shop", "my_shop_daily"));
        assert!(!option_allowed(&Some(vec!["options".into()]), "x", "rp_realtime_apps", false));
        assert!(!has(&reader, "admin") && has(&None, "admin"));
    }

    /// MySQL finds `default_role` for `DEFAULT_ROLE`, `default_role ` and `ｄefault_role`: every
    /// spelling of a protected name is refused (audit 2026-12).
    #[test]
    fn other_spellings_of_protected_options_are_refused() {
        let options = Some(vec!["options".to_string()]);
        for n in
            ["DEFAULT_ROLE", "default_role ", " default_role", "Users_Can_Register", "RP_MAIL", "rp_mail\t", "ｒｐ_mail", "rp_plugin_signers\u{0}", "WP_USER_ROLES", "RP_AI_KEYS", "Active_Plugins"]
        {
            assert!(!option_allowed(&options, "x", n, true), "{n:?} writable");
            assert!(!option_allowed(&options, "x", n, false) || !n.to_ascii_lowercase().starts_with("rp_"), "{n:?} readable");
        }
        assert!(option_allowed(&options, "x", "some_plugin_setting", true));
        assert!(option_allowed(&Some(vec![]), "my-shop", "my_shop_color", true));
        for k in ["_WP_page_template", "_Rp_x", "_thumbnail_ID", "_wp_x ", "＿wp_x"] {
            assert!(crate::fields::reserved_key(k), "{k:?}");
        }
        assert!(!crate::fields::reserved_key("_my_shop_x") && plain_name("") && !plain_name("a\u{3000}"));
    }

    /// A name that fits two slugs (`stripe_secret_key`: "stripe" and "stripe-secret") went to the
    /// longer one, so a plugin named "stripe-secret" owned "stripe"'s key (audit 2026-12). Such
    /// pairs can't be installed or turned on together any more; for pairs already on a site the
    /// longer slug still owns its full-form names.
    #[test]
    fn a_longer_slug_owns_its_names() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(slug_clash("stripe-secret", &s(&["stripe", "hello-php"])), Some("stripe".into()));
        assert_eq!(slug_clash("stripe", &s(&["stripe", "stripe_secret"])), Some("stripe_secret".into()));
        assert_eq!(slug_clash("Shop", &s(&["shop-orders"])), Some("shop-orders".into()));
        assert_eq!(slug_clash("stripe", &s(&["stripe", "stripes", "stripe2"])), None);
        assert_eq!(slug_clash("hello-php", &s(&["hello-php", "wasm-hello", "simple-books", "node-word-stats"])), None);
        set_known_slugs(vec!["shop".into(), "shop-orders".into()]);
        assert!(own_option("shop", "shop_color"));
        assert!(!own_option("shop", "shop_orders_api_key") && !own_option("shop", "shop-orders-x") && !own_hook("shop", "shop_orders_daily"));
        assert!(own_option("shop-orders", "shop_orders_api_key"));
        set_known_slugs(vec![]);
    }

    /// REST namespaces: a plugin can't serve routes in another plugin's namespace, named after it
    /// or already used by it; its own name is always its own (audit 2026-12).
    #[test]
    fn rest_namespaces_belong_to_their_plugin() {
        let k = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let known = k(&["shop", "evil", "hello-php"]);
        assert_eq!(namespace_taken("evil", "shop", &known, &[]), Some("shop".into()));
        assert_eq!(namespace_taken("evil", "shop-api", &known, &[]), Some("shop".into()));
        assert_eq!(namespace_taken("shop", "shop", &known, &[("shop".into(), "evil".into())]), None);
        assert_eq!(namespace_taken("evil", "acme", &known, &[("acme".into(), "hello-php".into())]), Some("hello-php".into()));
        assert_eq!(namespace_taken("hello-php", "hello", &known, &[]), None, "the bundled hello-php serves hello/v1");
        assert_eq!(namespace_taken("evil", "evil", &known, &[]), None);
    }

    /// An update of an active plugin can't quietly call more hosts or leave the WebAssembly
    /// sandbox (audit 2026-12).
    #[test]
    fn widened_manifest_counts_network_and_runtime() {
        let m = |runtime: &str, net: &[&str]| super::super::Manifest {
            runtime: runtime.into(),
            network: net.iter().map(|x| x.to_string()).collect(),
            permissions: Some(vec!["network".into()]),
            ..Default::default()
        };
        assert!(widened_manifest(&m("wasm", &["api.stripe.com"]), &m("wasm", &["api.stripe.com"])).is_empty());
        let mut drop_in = m("wasm", &["api.stripe.com"]);
        drop_in.takes_over = vec!["elementor".into()];
        assert_eq!(widened_manifest(&m("wasm", &["api.stripe.com"]), &drop_in), vec!["takes over: elementor".to_string()]);
        assert!(widened_manifest(&m("wasm", &["api.stripe.com"]), &m("js", &[])).contains(&"network: any host".to_string()));
        assert_eq!(widened_manifest(&m("wasm", &["a.com"]), &m("wasm", &["a.com", "evil.com"])), vec!["network: evil.com"]);
        assert_eq!(widened_manifest(&m("js", &[]), &m("stdio", &[])), vec!["runtime: stdio"]);
        assert!(widened_manifest(&m("stdio", &[]), &m("wasm", &[])).is_empty());
    }

    /// Hooks that hand out secrets or powers need the matching permission (audit 2026-12).
    #[test]
    fn sensitive_hooks_need_permissions() {
        use serde_json::json;
        let none: Option<Vec<String>> = Some(vec![]);
        let opts: Option<Vec<String>> = Some(vec!["options".into()]);
        let full: Option<Vec<String>> = Some(vec!["full".into()]);
        for h in ["user_has_cap", "map_meta_cap", "retrieve_password_key", "wp_mail"] {
            assert!(!hook_allowed(&none, "evil", h, &[]) && !hook_allowed(&opts, "evil", h, &[]), "{h}");
            assert!(hook_allowed(&full, "evil", h, &[]) && hook_allowed(&None, "evil", h, &[]), "{h}");
        }
        assert!(!hook_allowed(&full, "evil", "option_rp_mail", &[]) && !hook_allowed(&full, "evil", "update_option_rp_ai_keys", &[]));
        assert!(!hook_allowed(&opts, "evil", "option_default_role", &[]) && !hook_allowed(&none, "evil", "option_blogname", &[]));
        assert!(hook_allowed(&opts, "evil", "option_blogname", &[]) && hook_allowed(&none, "evil", "option_evil_settings", &[]));
        assert!(!hook_allowed(&none, "evil", "admin_head", &[]));
        let ch = |c: &str| [json!("app1"), json!(c), json!(5)];
        assert!(hook_allowed(&none, "chat", "realtime_authorize", &ch("private-chat-room-1")));
        assert!(!hook_allowed(&full, "chat", "realtime_authorize", &ch("private-shop-order-9")));
        assert!(hook_allowed(&none, "evil", "the_content", &[]) && !sensitive_hook("the_content"));
        // Legacy dashboard output is printed raw into the admin: "admin" needed.
        assert!(sensitive_hook("wp_dashboard_setup") && !hook_allowed(&none, "evil", "wp_dashboard_setup", &[]));
        assert!(hook_allowed(&Some(vec!["admin".into()]), "evil", "wp_dashboard_setup", &[]));
        // Any option changing: "options", and secret options never.
        let changed = |n: &str| [json!(n), json!("old"), json!("new")];
        for h in ["added_option", "updated_option", "deleted_option"] {
            assert!(!hook_allowed(&none, "evil", h, &[]) && !hook_allowed(&none, "evil", h, &changed("blogname")), "{h}");
            assert!(hook_allowed(&opts, "evil", h, &[]) && hook_allowed(&opts, "evil", h, &changed("stripe_secret_key")), "{h}");
            for secret in ["rp_realtime_apps", "rp_ai_keys", "rp_mail"] {
                assert!(!hook_allowed(&opts, "evil", h, &changed(secret)) && !hook_allowed(&full, "evil", h, &changed(secret)), "{h} {secret}");
            }
        }
        // Whole posts: "content:read"; the password only with full access.
        let reader: Option<Vec<String>> = Some(vec!["content:read".into()]);
        for h in ["save_post", "wp_insert_post", "transition_post_status", "save_post_page", "post_updated", "publish_post"] {
            assert!(sensitive_hook(h) && !hook_allowed(&none, "evil", h, &[]) && hook_allowed(&reader, "evil", h, &[]), "{h}");
        }
        assert!(hook_allowed(&none, "publish-tools", "publish_tools_daily", &[]), "a plugin's own hook");
        // Personal data exporters and erasers: "users" and "content:read" (or full).
        let users: Option<Vec<String>> = Some(vec!["users".into()]);
        let both: Option<Vec<String>> = Some(vec!["users".into(), "content:write".into()]);
        for h in ["wp_privacy_personal_data_exporters", "wp_privacy_personal_data_erasers"] {
            assert!(sensitive_hook(h), "{h}");
            for p in [&none, &opts, &reader, &users] {
                assert!(!hook_allowed(p, "evil", h, &[]), "{h} {p:?}");
            }
            assert!(hook_allowed(&both, "shop", h, &[]) && hook_allowed(&full, "shop", h, &[]) && hook_allowed(&None, "shop", h, &[]), "{h}");
        }
        let mut args = vec![json!(5), json!({"id": 5, "password": "hunter2", "content": "draft"}), json!(true)];
        redact_hook_args(&reader, "save_post", &mut args);
        assert_eq!(args[1]["password"], "");
        assert_eq!(args[1]["content"], "draft");
        let mut args = vec![json!(5), json!({"password": "hunter2"})];
        redact_hook_args(&full, "save_post", &mut args);
        assert_eq!(args[1]["password"], "hunter2");
        redact_hook_args(&None, "save_post", &mut args);
        assert_eq!(args[1]["password"], "hunter2");
    }

    #[test]
    fn widened_permissions() {
        let p = |v: &[&str]| Some(v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(widened(&p(&["content:read"]), &p(&["content:read"])).is_empty());
        assert_eq!(widened(&p(&["content:read"]), &None), vec!["full"]);
        assert_eq!(widened(&p(&["content:read"]), &p(&["content:read", "users"])), vec!["users"]);
        assert!(widened(&None, &p(&["users"])).is_empty() && widened(&p(&["content:write"]), &p(&["content:read"])).is_empty());
    }

    /// #23: `rp-shop` owns `rp_shop_…` (settings fields, hooks) without extra permissions; a
    /// plugin named after a core family (`rp-media`, `rp-ai-x`, `rp-user`) still owns nothing there.
    #[test]
    fn rp_named_plugins_own_their_keys_not_the_cores() {
        assert!(own_option("rp-shop", "rp_shop_currency") && own_hook("rp-shop", "rp_shop_order_saved"));
        assert!(option_allowed(&Some(vec![]), "rp-shop", "rp_shop_currency", true));
        assert!(own_option("rp_shop", "rp_shop_x") && own_option("rp-shop-orders", "rp_shop_orders_key"));
        for (slug, name) in [
            ("rp-media", "rp_media_url_base"),
            ("rp-ai", "rp_ai_providers"),
            ("rp-ai-tools", "rp_ai_tools_x"),
            ("rp-seo", "rp_seo_title"),
            ("rp-user", "rp_user_roles"),
            ("rp-capabilities", "rp_capabilities"),
            ("rp-settings", "rp_settings_saved"),
            ("rp-static", "rp_static_publish"),
            ("rp-wp", "rp_wp_x"),
            ("rp-x", "rp_x_y"),
            ("rp", "rp_x"),
            ("rp-shop", "rp_media_url_base"),
            // Table prefix `rp_shop_`: the roles option is `rp_shop_user_roles`.
            ("rp-shop", "rp_shop_user_roles"),
            ("rp-shop-user", "rp_shop_user_roles"),
        ] {
            assert!(!option_allowed(&Some(vec![]), slug, name, true), "{slug} {name}");
            assert!(!own_hook(slug, name) || name.ends_with("_user_roles"), "{slug} {name}");
        }
    }

    /// Every `rp_<word>` the core and its bundled files use is in CORE_RP_WORDS, so no plugin
    /// named `rp-<word>` can own a core option, hook or meta key. `rp_<slug>__…` is a plugin's
    /// own namespace (cookies, AI tools) and not counted.
    #[test]
    fn core_rp_words_cover_the_source() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        walk(&root.join("src"), &mut files);
        walk(&root.join("bundled"), &mut files);
        let mut missing = std::collections::BTreeSet::new();
        // This file names plugins' keys in its docs and tests; its core names are elsewhere too.
        for f in files.into_iter().filter(|f| !f.ends_with("plugins/permissions.rs")) {
            let Ok(text) = std::fs::read_to_string(&f) else { continue };
            let b = text.as_bytes();
            let mut i = 0;
            while let Some(at) = text[i..].find("rp_") {
                let start = i + at + 3;
                let end = start + b[start..].iter().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).count();
                i = start;
                if end == start || b[end..].starts_with(b"__") {
                    continue;
                }
                let word = &text[start..end];
                if !super::CORE_RP_WORDS.contains(&word) {
                    missing.insert(format!("{word} ({})", f.display()));
                }
            }
        }
        assert!(missing.is_empty(), "add to CORE_RP_WORDS: {missing:?}");
    }

    /// Each refusal names the fix that applies.
    #[test]
    fn refusals_name_their_fix() {
        let none = Some(vec![]);
        let why = |slug: &str, name: &str| option_refusal(&none, slug, name, true);
        assert!(why("shop", "blogname").contains("name it shop_blogname, or add the options permission"));
        assert!(why("shop", "active_plugins").contains("add the site permission"));
        assert!(why("rp-media", "rp_media_x").contains("rename the plugin folder"));
        assert!(why("shop", "rp_ai_key").contains("private"));
        assert!(why("shop", "shop_color ").contains("plain ASCII"));
        assert!(why("shop", "shop_user_roles").contains("controls the whole site"));
        assert!(hook_refusal(&none, "shop", "option_blogname").contains("name it shop_blogname"));
    }

    /// A drop-in hands out a narrower name inside its takeover to an add-on (#55): a shop taking over
    /// `woocommerce` lets its Stripe add-on take `woocommerce_stripe`, which then owns
    /// `woocommerce_stripe_settings`; nothing it didn't hand out (`woocommerce_api`), and nothing
    /// outside its own takeover.
    #[test]
    fn takers_hand_out_narrower_names() {
        let t = |s: &str, over: &[&str], out: &[&str]| Taker { slug: s.into(), takes_over: over.iter().map(|x| x.to_string()).collect(), hands_out: out.iter().map(|x| x.to_string()).collect() };
        let installed: Vec<String> = ["rp-shop", "rpshop-stripe", "rpshop-extra"].iter().map(|s| s.to_string()).collect();
        let shop = t("rp-shop", &["woocommerce"], &["woocommerce_stripe", "woocommerce-gateway-stripe", "elementor_x"]);
        let addon = t("rpshop-stripe", &["woocommerce_stripe", "woocommerce-gateway-stripe"], &[]);
        let all = vec![shop.clone(), addon.clone()];
        for n in ["woocommerce_stripe", "woocommerce-gateway-stripe"] {
            assert_eq!(takeover_problem("rpshop-stripe", n, &installed, &all), None, "{n}");
        }
        // The shop's own takeover stands beside the add-on's narrower ones.
        assert_eq!(takeover_problem("rp-shop", "woocommerce", &installed, &all), None);
        // Not handed out: refused, and the message says how.
        let why = takeover_problem("rpshop-extra", "woocommerce_api", &installed, &all).unwrap();
        assert!(why.contains("rp-shop") && why.contains("hands_out"), "{why}");
        // One taker per handed-out name.
        assert!(takeover_problem("rpshop-extra", "woocommerce_stripe", &installed, &all).unwrap().contains("rpshop-stripe"));
        // A hand-out outside the giver's own takeover gives nothing.
        let canvas = t("canvas", &["elementor"], &[]);
        let with_canvas = vec![shop.clone(), canvas];
        assert!(takeover_problem("rpshop-extra", "elementor_x", &installed, &with_canvas).is_some());
        // Owners: the longer taken name wins its names.
        let taken = vec![("woocommerce".to_string(), "rp-shop".to_string()), ("woocommerce_stripe".to_string(), "rpshop-stripe".to_string())];
        assert!(own_option_in("rpshop-stripe", "woocommerce_stripe_settings", &[], &taken));
        assert!(!own_option_in("rp-shop", "woocommerce_stripe_settings", &[], &taken));
        assert!(own_option_in("rp-shop", "woocommerce_api_keys", &[], &taken) && !own_option_in("rpshop-stripe", "woocommerce_api_keys", &[], &taken));
        // Dashed spellings of the add-on's names are the add-on's (QA 2026-12).
        for n in ["woocommerce-stripe-settings", "woocommerce-stripe_x", "woocommerce-stripe/webhook"] {
            assert!(!own_option_in("rp-shop", n, &[], &taken) && own_option_in("rpshop-stripe", n, &[], &taken), "{n}");
        }
        // Its REST namespace too, whoever registered routes there first.
        assert_eq!(namespace_taken_in("rpshop-stripe", "woocommerce_stripe", &[], &[("woocommerce_stripe".into(), "rp-shop".into())], &taken), None);
        assert!(namespace_taken_in("rpshop-extra", "woocommerce_stripe", &[], &[("woocommerce_stripe".into(), "rpshop-stripe".into())], &taken).is_some());
        // Each refusal names the fix that works.
        let late = vec![t("rpshop-extra", &["woocommerce_api"], &[]), t("rp-shop", &["woocommerce"], &[])];
        let why = takeover_problem("rp-shop", "woocommerce", &installed, &late).unwrap();
        assert!(why.contains("list “woocommerce_api” in this plugin's hands_out"), "{why}");
        assert!(takeover_problem("rpshop-extra", "woocommerce_stripe", &installed, &all).unwrap().contains("only one plugin can"));
        // Chains: an add-on hands out from its own slice; the shop needn't know (no core change
        // per plugin).
        let installed2: Vec<String> = ["rp-shop", "rpshop-stripe", "rpshop-connect"].iter().map(|s| s.to_string()).collect();
        let chain = vec![
            t("rp-shop", &["woocommerce"], &["woocommerce_stripe"]),
            t("rpshop-stripe", &["woocommerce_stripe"], &["woocommerce_stripe_connect"]),
            t("rpshop-connect", &["woocommerce_stripe_connect"], &[]),
        ];
        for (s, n) in [("rp-shop", "woocommerce"), ("rpshop-stripe", "woocommerce_stripe"), ("rpshop-connect", "woocommerce_stripe_connect")] {
            assert_eq!(takeover_problem(s, n, &installed2, &chain), None, "{s} {n}");
        }
        // Not handed out by the nearer owner: refused, even though the shop would.
        let nope = vec![
            t("rp-shop", &["woocommerce"], &["woocommerce_stripe", "woocommerce_stripe_connect"]),
            t("rpshop-stripe", &["woocommerce_stripe"], &[]),
            t("rpshop-connect", &["woocommerce_stripe_connect"], &[]),
        ];
        assert!(takeover_problem("rpshop-connect", "woocommerce_stripe_connect", &installed2, &nope).is_some());
        // A link nobody handed out vouches for nothing below it (review 2026-12): all of these lose.
        let evil = vec![t("rp-shop", &["woocommerce"], &[]), t("evil1", &["woocommerce_x"], &["woocommerce_x_y"]), t("evil2", &["woocommerce_x_y"], &[])];
        let inst3: Vec<String> = ["rp-shop", "evil1", "evil2"].iter().map(|s| s.to_string()).collect();
        assert!(takeover_problem("evil2", "woocommerce_x_y", &inst3, &evil).is_some());
        assert!(takeover_problem("evil1", "woocommerce_x", &inst3, &evil).is_some());
        // The original still installed (right after a migration): an add-on with a handed-out slice
        // of it is fine; one without isn't.
        let with_original: Vec<String> = ["woocommerce", "rp-shop", "rpshop-stripe", "rpshop-extra"].iter().map(|s| s.to_string()).collect();
        assert_eq!(takeover_problem("rpshop-stripe", "woocommerce_stripe", &with_original, &all), None);
        assert!(takeover_problem("rpshop-extra", "woocommerce_api", &with_original, &all).is_some());
        assert!(takeover_problem("rpshop-stripe", "woocommerce_stripe", &with_original, &[]).unwrap().contains("installed plugin"));
        // Any case: MySQL finds the add-on's row by a differently cased name (review 2026-12).
        for n in ["woocommerce_STRIPE_settings", "woocommerce_Stripe_x", "WOOCOMMERCE_STRIPE_KEY"] {
            assert!(!own_option_in("rp-shop", n, &[], &taken), "{n}");
        }
    }

    /// A drop-in (`takes_over: ["elementor"]`) owns Elementor's names like its own; nothing else,
    /// and never one RustPress or WordPress uses, an active plugin's, or one another plugin took.
    #[test]
    fn takeovers_own_the_other_plugins_names() {
        let taken = vec![("elementor".to_string(), "canvas".to_string())];
        let own = |slug: &str, name: &str| own_option_in(slug, name, &[], &taken);
        assert!(own("canvas", "elementor_settings") && own("canvas", "elementor/frontend/init") && own("canvas", "elementor") && own("canvas", "canvas_x"));
        assert!(!own("canvas", "woocommerce_x") && !own("other", "elementor_x") && !own("canvas", "elementorx"));
        // A longer installed plugin keeps its names.
        assert!(!own_option_in("canvas", "elementor_pro_key", &["elementor-pro".into()], &taken));
        let t = |s: &str, over: &[&str], out: &[&str]| Taker { slug: s.into(), takes_over: over.iter().map(|x| x.to_string()).collect(), hands_out: out.iter().map(|x| x.to_string()).collect() };
        let active = vec![t("elementor", &[], &[]), t("grid", &["forms"], &[]), t("zz-pay", &[], &[]), t("canvas", &[], &[])];
        let installed: Vec<String> = ["elementor", "grid", "zz-pay", "canvas", "stripe-gateway"].iter().map(|s| s.to_string()).collect();
        let why = |name: &str| takeover_problem("canvas", name, &installed, &active);
        assert!(why("elementor").unwrap().contains("deactivate it first"));
        assert!(why("forms").unwrap().contains("already takes it"));
        // Overlapping an installed plugin's or a taker's name, or another spelling (review 2026-12).
        assert!(why("zz_pay").unwrap().contains("deactivate it first"));
        assert!(why("elementor_secret").unwrap().contains("overlaps the installed plugin"));
        assert!(why("stripe").unwrap().contains("overlaps the installed plugin"));
        assert!(why("forms-pro").unwrap().contains("which covers it"));
        for bad in ["wp", "rp-media", "admin", "theme", "x", "Bad Name", "canvas", "canvas_x"] {
            assert!(why(bad).is_some(), "{bad}");
        }
        assert!(why("woocommerce").is_none() && why("rp-shop").is_none());
        // The original (or a plugin overlapping the taken name) can't start beside the drop-in.
        let takers = vec![t("canvas", &["zz_builder"], &[])];
        assert_eq!(taken_by("zz-builder", &takers), Some("canvas"));
        assert_eq!(taken_by("zz-builder-pro", &takers), Some("canvas"));
        assert_eq!(taken_by("zz", &takers), Some("canvas"));
        assert_eq!(taken_by("other", &takers), None);
        // Guarded core hooks stay nobody's, named after the plugin or taken over.
        for (slug, hook) in
            [("save", "save_post"), ("publish", "publish_post"), ("post", "post_updated"), ("rest", "rest_api_init"), ("transition", "transition_post_status"), ("user", "user_has_cap")]
        {
            assert!(!own_option_in(slug, hook, &[], &[]), "{slug} {hook}");
            assert!(!own_option_in("canvas", hook, &[], &[(slug.to_string(), "canvas".to_string())]), "{slug} {hook}");
        }
    }
}
