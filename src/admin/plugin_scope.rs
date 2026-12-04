//! Plugins › Where it runs: limit a plugin's filters and actions to the requests that need it.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::plugins::scope::{self, Scope};
use crate::util::{esc_attr, esc_html};

const PAGES: &[(&str, &str)] =
    &[("front_page", "Front page"), ("home", "Blog home"), ("single", "Single posts"), ("page", "Pages"), ("archive", "Archives"), ("search", "Search results"), ("404", "Not found")];

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("activate_plugins") {
        return die_forbidden(app);
    }
    let slug = s.req.param("plugin");
    let Some(info) = app.plugins.find(app, &slug) else { return page(s, "Where it runs", "plugins.php", "<div class=\"wrap\"><h1>Where it runs</h1><p>No such plugin.</p></div>") };
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-plugin-scope") {
            return expired(app);
        }
        let p = &s.req.post;
        if p.str("do") == "reset" {
            scope::save_owner_scope(app, &slug, None);
            msg = notice("success", "Back to the plugin's own setting.");
        } else {
            let lines = |k: &str| p.str(k).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && l.starts_with('/') || l.starts_with('*')).take(50).collect::<Vec<_>>();
            let sc = Scope {
                areas: ["front", "admin", "rest"].iter().filter(|a| p.has(&format!("area_{a}"))).map(|a| a.to_string()).collect(),
                paths: lines("paths"),
                exclude_paths: lines("exclude_paths"),
                post_types: p.all("post_types").into_iter().filter(|t| app.post_type(t).is_some()).collect(),
                pages: p.all("pages").into_iter().filter(|k| PAGES.iter().any(|(x, _)| x == k)).collect(),
            };
            // All three areas ticked is the same as no limit on areas.
            let sc = if sc.areas.len() == 3 { Scope { areas: vec![], ..sc } } else { sc };
            scope::save_owner_scope(app, &slug, Some(&sc));
            msg = notice("success", &format!("Saved. {} now runs: {}.", esc_html(&info.manifest.name), esc_html(&sc.describe())));
        }
    }
    let owner = scope::owner_scope(app, &slug);
    let own = info.manifest.scope.clone().unwrap_or_default();
    let cur = owner.clone().unwrap_or_else(|| own.clone());
    let area = |a: &str, label: &str| {
        format!(
            "<label style=\"margin-right:14px\"><input type=\"checkbox\" name=\"area_{a}\" value=\"1\"{}> {label}</label>",
            if cur.areas.is_empty() || cur.areas.iter().any(|x| x == a) { " checked" } else { "" }
        )
    };
    let types: String = app
        .registry
        .read()
        .post_types
        .iter()
        .filter(|t| t.public && t.name != "attachment")
        .map(|t| {
            format!(
                "<label style=\"margin-right:14px\"><input type=\"checkbox\" name=\"post_types[]\" value=\"{}\"{}> {}</label>",
                esc_attr(&t.name),
                if cur.post_types.contains(&t.name) { " checked" } else { "" },
                esc_html(&t.label)
            )
        })
        .collect();
    let pages: String = PAGES
        .iter()
        .map(|(k, label)| {
            format!("<label style=\"margin-right:14px\"><input type=\"checkbox\" name=\"pages[]\" value=\"{k}\"{}> {label}</label>", if cur.pages.iter().any(|x| x == k) { " checked" } else { "" })
        })
        .collect();
    let body = format!(
        r#"<div class="wrap"><h1>Where “{name}” runs</h1>{msg}
<p>Its filters and actions (content changes, things added to every page's head or footer) run only where you allow, so pages that don't need it don't pay for it. Its shortcodes, blocks, REST routes, admin pages and scheduled tasks still work wherever they're used.</p>
<p><b>Now:</b> {now} ({source}). <b>The plugin's own setting:</b> {own}.</p>
<form method="post">{nonce}<table class="form-table">
<tr><th>Areas</th><td>{a1}{a2}{a3}</td></tr>
<tr><th><label for="paths">Only at these addresses</label></th><td><textarea id="paths" name="paths" rows="3" class="large-text code" placeholder="/shop/*&#10;/cart">{paths}</textarea><p class="description">Public pages only. One per line, starting with <code>/</code>; <code>*</code> matches anything. Empty: every address.</p></td></tr>
<tr><th><label for="exclude_paths">Never at these addresses</label></th><td><textarea id="exclude_paths" name="exclude_paths" rows="2" class="large-text code" placeholder="/checkout/*">{exclude}</textarea></td></tr>
<tr><th>Only for these content types</th><td>{types}<p class="description">Pages that show a single item of these types. None ticked: any.</p></td></tr>
<tr><th>Only on these kinds of page</th><td>{pages}<p class="description">None ticked: any.</p></td></tr>
</table><p class="submit"><button class="button button-primary">Save</button> <a class="button" href="{back}">Back to plugins</a></p></form>
<form method="post">{nonce}<input type="hidden" name="do" value="reset"><button class="button-link">Use the plugin's own setting</button></form></div>"#,
        name = esc_html(&info.manifest.name),
        now = esc_html(&cur.describe()),
        source = if owner.is_some() { "your setting" } else { "the plugin's setting" },
        own = esc_html(&own.describe()),
        nonce = s.nonce_field("rp-plugin-scope"),
        a1 = area("front", "Public pages"),
        a2 = area("admin", "Admin"),
        a3 = area("rest", "REST API"),
        paths = esc_html(&cur.paths.join("\n")),
        exclude = esc_html(&cur.exclude_paths.join("\n")),
        back = esc_attr(&s.url("plugins.php")),
    );
    page(s, "Where it runs", "plugins.php", &body)
}
