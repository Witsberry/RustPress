//! Speculative loading, as in WordPress 6.8: a visitor's browser fetches the next page's HTML when
//! the pointer rests on a link (or when it is pressed), so the page opens at once. Prefetch only:
//! nothing runs and no images load until the visitor really goes there. Only for visitors who
//! aren't signed in and carry none of the site's cookies, whose pages come from the page cache.
//! Browsers without Speculation Rules ignore the script.

use crate::app::App;
use serde_json::{json, Value};

/// Settings › Reading: "moderate" (on hover, the default), "conservative" (on press) or "off".
pub const OPTION: &str = "rp_speculation";

pub fn mode(app: &App) -> &'static str {
    match app.opt(OPTION).as_str() {
        "off" => "off",
        "conservative" => "conservative",
        _ => "moderate",
    }
}

/// The `<script type="speculationrules">` for the page head. None for signed-in users or
/// visitors with the site's cookies (a commenter): their pages aren't cached, so each hover would
/// cost a full render.
pub fn head(app: &App, req: &crate::http::Req) -> String {
    let mode = mode(app);
    if mode == "off" || crate::app::current_user_id() > 0 || crate::pagecache::personal_cookie(req.cookies().keys()) {
        return String::new();
    }
    let path_of = |u: String| url::Url::parse(&u).map(|u| u.path().trim_end_matches('/').to_string()).unwrap_or_default();
    let (home, site) = (path_of(app.home_url("/")), path_of(app.site_url("/")));
    // The admin, sign-in, REST and files live under the site address; feeds under home.
    let mut paths: Vec<String> =
        ["/rp-admin/*", "/rp-login*", "/rp-json/*", "/rp-content/*", "/wp-admin/*", "/wp-login.php*", "/wp-json/*", "/wp-content/*"].iter().map(|p| format!("{site}{p}")).collect();
    paths.extend(["/feed/*", "/*/feed/*", "/comments/feed/*"].iter().map(|p| format!("{home}{p}")));
    // Plugins add their own paths (cart actions, downloads), with WordPress's filter name.
    if app.hooks.has("wp_speculation_rules_href_exclude_paths") {
        let extra = crate::hooks::apply_filters(app, "wp_speculation_rules_href_exclude_paths", json!([]), &[json!("prefetch")]);
        for p in extra.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|p| p.starts_with('/') && p.len() <= 200).take(50) {
            paths.push(format!("{home}{p}"));
        }
    }
    let rules = json!({"prefetch": [{
        "source": "document",
        "where": {"and": [
            {"href_matches": format!("{home}/*")},
            {"not": {"href_matches": paths}},
            // Links with a query string (actions, nonces, sign-out), downloads, new tabs, nofollow
            // and anything a theme or plugin marks with .no-prefetch.
            {"not": {"selector_matches": "a[href*=\"?\"], area[href*=\"?\"], a[download], a[target=\"_blank\"], a[rel~=\"nofollow\"], .no-prefetch, .no-prefetch a"}}
        ]},
        "eagerness": mode
    }]});
    format!("<script type=\"speculationrules\">{}</script>\n", rules.to_string().replace('<', "\\u003c"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rules_for_visitors_only() {
        let app = crate::testsite::site("speculation");
        let visitor = crate::http::Req::new("GET", "/", Default::default(), Vec::new(), "127.0.0.1");
        crate::app::set_current_user(0);
        let h = super::head(&app, &visitor);
        assert!(h.starts_with("<script type=\"speculationrules\">") && h.contains("\"eagerness\":\"moderate\"") && h.contains("/rp-admin/*") && h.contains("a[href*=\\\"?\\\"]"), "{h}");
        let rules: serde_json::Value = serde_json::from_str(h.trim_start_matches("<script type=\"speculationrules\">").trim_end().trim_end_matches("</script>")).unwrap();
        assert_eq!(rules["prefetch"][0]["source"], "document");
        app.update_option(super::OPTION, "conservative");
        assert!(super::head(&app, &visitor).contains("\"eagerness\":\"conservative\""));
        app.update_option(super::OPTION, "off");
        assert_eq!(super::head(&app, &visitor), "");
        app.update_option(super::OPTION, "");
        // WordPress in its own folder: the admin and sign-in under the site address.
        let (home, site) = (app.opt("home"), app.opt("siteurl"));
        app.update_option("siteurl", &format!("{}/wp", home.trim_end_matches('/')));
        let h = super::head(&app, &visitor);
        assert!(h.contains("/wp/rp-admin/*") && h.contains("\"/feed/*\""), "{h}");
        app.update_option("siteurl", &site);
        let mut with_cookie = std::collections::HashMap::new();
        with_cookie.insert("cookie".to_string(), "rp_commenter=Ann".to_string());
        assert_eq!(super::head(&app, &crate::http::Req::new("GET", "/", with_cookie, Vec::new(), "127.0.0.1")), "", "a commenter's pages aren't cached");
        let admin = crate::testsite::user(&app, "spec-admin", "administrator");
        crate::app::set_current_user(admin);
        assert_eq!(super::head(&app, &visitor), "", "signed-in users' pages aren't cached: no prefetch");
        crate::app::set_current_user(0);
    }
}
