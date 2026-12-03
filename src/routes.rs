//! RustPress URLs. Clean paths (`/rp-admin/themes`, `/rp-login`, `/rp-json/`, `/rp-content/`)
//! with no `.php`. Old WordPress-style addresses still resolve, so existing links, bookmarks
//! and content keep working: `/wp-admin/x.php` and `/wp-login.php` redirect, `/wp-json/` and
//! `/wp-content/` are served as aliases.

pub const ADMIN: &str = "/rp-admin";
pub const LOGIN: &str = "/rp-login";
pub const REST: &str = "/rp-json";
pub const CONTENT: &str = "/rp-content";
pub const CRON: &str = "/rp-cron";
pub const SITEMAP: &str = "/sitemap.xml";
pub const SITEMAP_PREFIX: &str = "/sitemap-";

/// Admin screens: internal key (the screen's original file name) → clean path.
const ADMIN_MAP: &[(&str, &str)] = &[
    ("index.php", ""),
    ("edit.php", "posts"),
    ("post-new.php", "posts/new"),
    ("post.php", "post"),
    ("upload.php", "media"),
    ("media-new.php", "media/new"),
    ("edit-comments.php", "comments"),
    ("comment.php", "comment"),
    ("edit-tags.php", "terms"),
    ("term.php", "term"),
    ("users.php", "users"),
    ("user-new.php", "users/new"),
    ("user-edit.php", "users/edit"),
    ("profile.php", "profile"),
    ("themes.php", "themes"),
    ("theme-install.php", "themes/new"),
    ("theme-editor.php", "themes/editor"),
    ("theme-options.php", "themes/options"),
    ("plugin-editor.php", "plugins/editor"),
    ("export.php", "export"),
    ("nav-menus.php", "menus"),
    ("widgets.php", "widgets"),
    ("plugins.php", "plugins"),
    ("plugin-install.php", "plugins/new"),
    ("options-general.php", "settings"),
    ("options-writing.php", "settings/writing"),
    ("options-reading.php", "settings/reading"),
    ("options-discussion.php", "settings/discussion"),
    ("options-media.php", "settings/media"),
    ("options-permalink.php", "settings/permalinks"),
    ("options-mail.php", "settings/email"),
    ("options-headless.php", "settings/headless"),
    ("options-speed.php", "settings/speed"),
    ("options-seo.php", "settings/seo"),
    ("update-core.php", "updates"),
    ("logs.php", "tools/logs"),
    ("database.php", "tools/database"),
    ("plugin-scope.php", "plugins/scope"),
    ("options.php", "settings/all"),
    ("tools.php", "tools"),
    ("cron.php", "tools/cron"),
    ("import.php", "tools/import"),
    ("wp-migrate.php", "tools/migrate-wordpress"),
    ("export-content.php", "tools/export"),
    ("export-personal-data.php", "tools/export-personal-data"),
    ("erase-personal-data.php", "tools/erase-personal-data"),
    ("site-health.php", "tools/health"),
    ("admin.php", "page"),
    ("install.php", "install"),
    ("admin-ajax.php", "ajax"),
];

/// A core admin screen's address, clean ("settings", "posts?post_type=product") or old-style
/// ("options-general.php"): plugins use these as menu parents.
pub fn is_core_admin(path: &str) -> bool {
    let file = path.trim_start_matches('/').split(['?', '#']).next().unwrap_or("");
    file.ends_with(".php") || (!file.is_empty() && ADMIN_MAP.iter().any(|(_, v)| *v == file))
}

/// "edit.php?post_type=page" → "posts?post_type=page"; clean paths pass through.
pub fn clean_admin(path: &str) -> String {
    let path = path.trim_start_matches('/');
    let (file, query) = match path.split_once('?') {
        Some((f, q)) => (f, Some(q)),
        None => (path, None),
    };
    let (file, frag) = match file.split_once('#') {
        Some((f, h)) => (f, Some(h)),
        None => (file, None),
    };
    let clean = ADMIN_MAP.iter().find(|(k, _)| *k == file).map(|(_, v)| v.to_string()).unwrap_or_else(|| file.to_string());
    let mut out = clean;
    if let Some(q) = query {
        out.push('?');
        out.push_str(q);
    }
    if let Some(h) = frag {
        out.push('#');
        out.push_str(h);
    }
    out
}

/// The screen for a request path under /rp-admin/ (clean or old-style). The second value is
/// true when the address was an old `.php` one.
pub fn admin_screen(rest: &str) -> (String, bool) {
    let rest = rest.trim_matches('/');
    if rest.is_empty() {
        return ("index.php".into(), false);
    }
    if let Some((k, _)) = ADMIN_MAP.iter().find(|(_, v)| *v == rest) {
        return (k.to_string(), false);
    }
    // Old file names, also when a relative link resolved under a nested clean path.
    let last = rest.rsplit('/').next().unwrap_or(rest);
    if last.ends_with(".php") {
        return (last.to_string(), true);
    }
    (rest.to_string(), false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admin_paths() {
        assert_eq!(clean_admin("edit.php?post_type=page"), "posts?post_type=page");
        assert!(is_core_admin("settings") && is_core_admin("posts?post_type=product") && is_core_admin("options-general.php") && !is_core_admin("shop-orders") && !is_core_admin(""));
        assert_eq!(clean_admin("themes.php"), "themes");
        assert_eq!(clean_admin("index.php"), "");
        assert_eq!(clean_admin("ai/agents?edit=1#f"), "ai/agents?edit=1#f");
        assert_eq!(admin_screen("posts/new"), ("post-new.php".to_string(), false));
        assert_eq!(admin_screen("settings/options.php"), ("options.php".to_string(), true));
        assert_eq!(admin_screen(""), ("index.php".to_string(), false));
    }
}
