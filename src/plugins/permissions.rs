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
    ("admin", "Scripts and HTML in the admin and login screens"),
];

/// Hooks whose output (or enqueued assets) lands on admin or login screens, where it runs with the
/// owner's session: a plugin needs "admin" to be called on them.
pub fn admin_output_hook(hook: &str) -> bool {
    matches!(hook, "admin_head" | "admin_footer" | "admin_notices" | "all_admin_notices" | "admin_print_scripts" | "admin_print_styles" | "admin_print_footer_scripts" | "admin_enqueue_scripts" | "login_enqueue_scripts" | "login_head" | "login_footer" | "login_form" | "login_message" | "register_form" | "lostpassword_form" | "enqueue_block_editor_assets" | "in_admin_header" | "in_admin_footer")
}

/// The option an option hook reads or changes (`option_x`, `pre_option_x`, `update_option_x`…).
fn option_hook(hook: &str) -> Option<&str> {
    ["pre_update_option_", "update_option_", "pre_option_", "default_option_", "option_"].iter().find_map(|p| hook.strip_prefix(p))
}

/// Hooks that hand a listener secrets or powers beyond what it declared: checked before a
/// plugin is called on them (cheap test first, so other hooks cost nothing).
pub fn sensitive_hook(hook: &str) -> bool {
    admin_output_hook(hook) || matches!(hook, "user_has_cap" | "retrieve_password_key" | "wp_mail" | "realtime_authorize") || option_hook(hook).is_some()
}

/// Whether a plugin with these permissions may be called on `hook`. `extra`: the hook's
/// arguments after the filtered value (empty when registering, so only fixed rules apply).
/// - capabilities, password-reset links, outgoing mail (reset links, a changed `to`): `full` only;
/// - option hooks: as if writing the option (secret options never; site options need `site`);
/// - realtime_authorize: only for the plugin's own channels (`private-<slug>-…`).
pub fn hook_allowed(perms: &Option<Vec<String>>, slug: &str, hook: &str, extra: &[serde_json::Value]) -> bool {
    if admin_output_hook(hook) {
        return has(perms, "admin");
    }
    if matches!(hook, "user_has_cap" | "retrieve_password_key" | "wp_mail") {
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
    match option_hook(hook) {
        Some(name) => option_allowed(perms, slug, name, true),
        None => true,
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

/// Slugs that would make core options or hooks look like the plugin's own (`blogname`,
/// `page_on_front`, `wp_…` cron hooks): such a plugin gets no "own" options or hooks.
const RESERVED: &[&str] = &[
    "admin", "active", "auth", "auto", "avatar", "blacklist", "blog", "blogname", "blogdescription", "can", "category", "close", "comment", "comments", "core", "cron", "date", "db", "default", "disallowed", "embed",
    "fresh", "gmt", "hack", "home", "html", "image", "initial", "large", "links", "logged", "mailserver", "medium", "menu", "moderation", "nav", "nonce", "options", "page", "permalink", "ping", "posts", "recently",
    "require", "role", "rp", "rss", "secret", "show", "sidebars", "site", "siteurl", "start", "sticky", "stylesheet", "tag", "template", "theme", "thread", "thumbnail", "time", "timezone", "upload", "uploads", "use",
    "user", "users", "widget", "wordpress", "wp", "wplang",
];

pub fn reserved_slug(slug: &str) -> bool {
    let s = slug.to_ascii_lowercase().replace('-', "_");
    RESERVED.contains(&s.as_str()) || RESERVED.iter().any(|r| s.starts_with(&format!("{r}_")) && ["wp", "rp", "theme", "widget"].contains(r))
}

/// Public settings any plugin may read.
const PUBLIC_OPTIONS: &[&str] = &["blogname", "blogdescription", "home", "siteurl", "date_format", "time_format", "timezone_string", "gmt_offset", "start_of_week", "posts_per_page", "permalink_structure", "show_on_front", "page_on_front", "page_for_posts", "stylesheet", "template", "WPLANG", "blog_charset"];

/// Options no plugin can touch, whatever it declares: AI providers and keys, and mail (a plugin
/// could otherwise redirect password-reset mail).
fn secret_option(name: &str) -> bool {
    name.starts_with("rp_ai") || name == "rp_realtime_apps" || name == "rp_mail" || name == "rp_mail_queue" || name == "rp_headless" || name == "rp_cdn" || name == super::sandbox::UNSANDBOXED_OPTION
}

/// Options that control who can do what or what code runs: changing them needs "site".
fn site_option(name: &str) -> bool {
    ["active_plugins", "stylesheet", "template", "default_role", "users_can_register", "siteurl", "home", "admin_email", "cron", "permalink_structure", "recently_activated"].contains(&name)
        || name.ends_with("_user_roles")
        || name.starts_with("rp_")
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

fn named_after(slug: &str, name: &str) -> bool {
    let a = slug.replace('-', "_");
    [slug, a.as_str()].iter().any(|s| name == *s || name.starts_with(&format!("{s}_")) || name.starts_with(&format!("{s}-")))
}

pub fn own_option(slug: &str, name: &str) -> bool {
    if reserved_slug(slug) || !named_after(slug, name) {
        return false;
    }
    let known = KNOWN_SLUGS.read().map(|k| k.clone()).unwrap_or_default();
    !known.iter().any(|o| o.len() > slug.len() && o != slug && named_after(o, name))
}

pub fn option_allowed(perms: &Option<Vec<String>>, slug: &str, name: &str, write: bool) -> bool {
    if secret_option(name) {
        return false;
    }
    if own_option(slug, name) && !site_option(name) {
        return true;
    }
    if !write && PUBLIC_OPTIONS.contains(&name) {
        return true;
    }
    if write && site_option(name) {
        return has(perms, "site");
    }
    has(perms, "options")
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

    #[test]
    fn a_longer_slug_owns_its_names() {
        set_known_slugs(vec!["shop".into(), "shop-orders".into()]);
        assert!(own_option("shop", "shop_color"));
        assert!(!own_option("shop", "shop_orders_api_key") && !own_option("shop", "shop-orders-x") && !own_hook("shop", "shop_orders_daily"));
        assert!(own_option("shop-orders", "shop_orders_api_key"));
        set_known_slugs(vec![]);
    }

    /// Hooks that hand out secrets or powers need the matching permission (audit 2026-12).
    #[test]
    fn sensitive_hooks_need_permissions() {
        use serde_json::json;
        let none: Option<Vec<String>> = Some(vec![]);
        let opts: Option<Vec<String>> = Some(vec!["options".into()]);
        let full: Option<Vec<String>> = Some(vec!["full".into()]);
        for h in ["user_has_cap", "retrieve_password_key", "wp_mail"] {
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
    }

    #[test]
    fn widened_permissions() {
        let p = |v: &[&str]| Some(v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(widened(&p(&["content:read"]), &p(&["content:read"])).is_empty());
        assert_eq!(widened(&p(&["content:read"]), &None), vec!["full"]);
        assert_eq!(widened(&p(&["content:read"]), &p(&["content:read", "users"])), vec!["users"]);
        assert!(widened(&None, &p(&["users"])).is_empty() && widened(&p(&["content:write"]), &p(&["content:read"])).is_empty());
    }
}
