//! Settings › Headless: run the site's front end elsewhere (Next.js, Astro, an app) and use
//! RustPress for the admin and the API.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::headless::{self, Webhook};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    let mut shown_secret: Option<String> = None;
    let mut st = headless::settings(app);
    if s.req.is_post() {
        if !s.check("rp-headless") {
            return expired(app);
        }
        let p = &s.req.post;
        match p.str("do").as_str() {
            "save" => {
                st.frontend_url = p.str("frontend_url").trim().trim_end_matches('/').to_string();
                st.preview_path = p.str("preview_path").trim().to_string();
                if !st.preview_path.is_empty() && !st.preview_path.starts_with('/') {
                    st.preview_path = format!("/{}", st.preview_path);
                }
                st.origins = p.str("origins").lines().filter_map(headless::origin_of).take(20).collect();
                let urls: Vec<String> = p.str("webhooks").lines().map(|l| l.trim().to_string()).filter(|l| headless::origin_of(l).is_some()).take(10).collect();
                // Keep the secret of a webhook that stays; new ones get a fresh secret (shown once).
                let mut hooks = Vec::new();
                for u in urls {
                    match st.webhooks.iter().find(|w| w.url == u) {
                        Some(w) => hooks.push(w.clone()),
                        None => {
                            let secret = crate::util::random_token(40);
                            shown_secret = Some(secret.clone());
                            hooks.push(Webhook { url: u, secret });
                        }
                    }
                }
                st.webhooks = hooks;
                let want = p.has("enabled");
                match headless::set_enabled(app, &mut st, want) {
                    Ok(()) => msg = notice("success", if want { "Saved. Headless mode is on: pages and links go to your front end." } else { "Saved." }),
                    Err(e) => {
                        headless::save(app, &st);
                        msg = notice("error", &esc_html(&e));
                    }
                }
            }
            "rotate" => {
                let u = p.str("url");
                if let Some(w) = st.webhooks.iter_mut().find(|w| w.url == u) {
                    w.secret = crate::util::random_token(40);
                    shown_secret = Some(w.secret.clone());
                }
                headless::save(app, &st);
                msg = notice("success", "New secret made; update your front end.");
            }
            "test" => {
                headless::test(app);
                msg = notice("info", "Sent a ping to every webhook. Failures show in Tools › Logs (source: webhooks).");
            }
            _ => {}
        }
    }
    let nonce = s.nonce_field("rp-headless");
    let secret_notice = shown_secret
        .map(|sec| {
            notice(
                "warning",
                &format!(
                    "Webhook signing secret (shown once; store it in your front end's environment as e.g. <code>RP_WEBHOOK_SECRET</code>): <code style=\"user-select:all\">{}</code>",
                    esc_html(&sec)
                ),
            )
        })
        .unwrap_or_default();
    let hooks_list: String = st
        .webhooks
        .iter()
        .map(|w| format!("<li><code>{}</code> <form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"rotate\"><input type=\"hidden\" name=\"url\" value=\"{}\"><button class=\"button-link\">New secret</button></form></li>", esc_html(&w.url), esc_attr(&w.url)))
        .collect();
    let api = app.rest_url("/");
    let body = format!(
        r#"<div class="wrap"><h1>Headless</h1>{msg}{secret_notice}
<p>Build the public site with another front end (Next.js, Astro, SvelteKit, a mobile app) and keep RustPress for writing, the admin and the API: <code>{api}wp/v2/posts</code>, <code>…/pages</code>, <code>…/media</code>, <code>…/categories</code>, menus and search. Server-side front ends read public content without a key; for drafts, private content or writing, use an application password (Users › Profile) kept on the server, never in the browser.</p>
<form method="post">{nonce}<input type="hidden" name="do" value="save"><table class="form-table">
<tr><th><label for="frontend_url">Front end address</label></th><td><input id="frontend_url" name="frontend_url" type="url" class="regular-text" placeholder="https://www.example.com" value="{fe}"></td></tr>
<tr><th>Headless mode</th><td><label><input type="checkbox" name="enabled" value="1"{on}> Use the front end for the public site</label><p class="description">The theme's pages here are turned off: visitors are redirected to the same address on the front end, and links (permalinks, sitemaps, “View”) point there. Media stays on this server. Turning it off restores the previous site address.</p></td></tr>
<tr><th><label for="origins">Allowed browser origins</label></th><td><textarea id="origins" name="origins" rows="3" class="large-text code" placeholder="https://www.example.com&#10;http://localhost:3000">{origins}</textarea><p class="description">Only for JavaScript running in visitors' browsers that calls the API directly (CORS). Exact origins, one per line; never cookies. Server-side front ends don't need this.</p></td></tr>
<tr><th><label for="preview_path">Preview page</label></th><td><input id="preview_path" name="preview_path" class="regular-text code" placeholder="/api/preview" value="{preview}"><p class="description">“Preview” on a draft opens <code>front end + this path?id=…&amp;type=…&amp;token=…</code>. Fetch <code>{api}wp/v2/&lt;type&gt;/&lt;id&gt;?preview_token=&lt;token&gt;</code> there: the token reads that one draft for 10 minutes.</p></td></tr>
<tr><th><label for="webhooks">Webhooks</label></th><td><textarea id="webhooks" name="webhooks" rows="2" class="large-text code" placeholder="https://www.example.com/api/revalidate">{hooks}</textarea><p class="description">Called when posts, pages, terms, menus, comments or site settings change (batched each second), so the front end can rebuild or revalidate. Each request is signed: <code>X-RP-Signature: sha256=HMAC_SHA256(secret, X-RP-Timestamp + "." + body)</code>; reject old timestamps.</p></td></tr>
</table><p class="submit"><button class="button button-primary">Save</button></p></form>
{hooks_block}</div>"#,
        fe = esc_attr(&st.frontend_url),
        on = if st.enabled { " checked" } else { "" },
        origins = esc_html(&st.origins.join("\n")),
        preview = esc_attr(&st.preview_path),
        hooks = esc_html(&st.webhooks.iter().map(|w| w.url.clone()).collect::<Vec<_>>().join("\n")),
        hooks_block = if st.webhooks.is_empty() {
            String::new()
        } else {
            format!("<h2>Webhooks</h2><ul>{hooks_list}</ul><form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"test\"><button class=\"button\">Send a test ping</button></form>")
        },
    );
    page(s, "Headless", "options-headless.php", &body)
}
