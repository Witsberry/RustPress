//! Tools › Static publishing: push the public site to a Git repository a static host serves.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-static-publish") {
            return expired(app);
        }
        let p = &s.req.post;
        match p.str("do").as_str() {
            "save" => {
                let token = p.str("token");
                msg = match crate::publish::save(app, &p.str("repo"), &p.str("branch"), &p.str("user"), Some(&token), &p.str("base"), p.has("auto")) {
                    Ok(()) => notice("success", "Settings saved."),
                    Err(e) => notice("error", &esc_html(&e)),
                };
            }
            "publish" => {
                msg = match crate::publish::queue(app, 0) {
                    Ok(()) => {
                        crate::queue::kick(app);
                        notice(
                            "success",
                            if crate::publish::running(app) {
                                "A publish is running now; another follows it with your latest changes. Reload this page to see the results below."
                            } else {
                                "Publishing started. It runs in the background; reload this page to see the result below."
                            },
                        )
                    }
                    Err(e) => notice("error", &esc_html(&e)),
                };
            }
            "forget" => {
                crate::publish::forget(app);
                msg = notice("success", "Static publishing settings, log and working files removed. The repository itself is unchanged.");
            }
            _ => {}
        }
    }
    let st = crate::publish::settings(app);
    let set = crate::publish::configured(app);
    let nonce = s.nonce_field("rp-static-publish");
    let checks: String = crate::publish::preflight(app)
        .iter()
        .map(|c| format!("<li style=\"color:{}\">{}{}</li>", if c.blocking { "var(--rp-error)" } else { "inherit" }, if c.blocking { "<b>Needed:</b> " } else { "" }, esc_html(&c.text)))
        .collect();
    let now = chrono::Utc::now().timestamp();
    let rows: String = crate::publish::history(app)
        .iter()
        .map(|r| {
            let at = r["at"].as_i64().unwrap_or(0);
            let when = chrono::DateTime::from_timestamp(at, 0).map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_default();
            let ago = (now - at).max(0);
            let ago = if ago < 3600 { format!("{} min ago", ago / 60) } else { format!("{} h ago", ago / 3600) };
            format!(
                "<tr><td style=\"white-space:nowrap\" title=\"{}\">{}</td><td style=\"color:{}\">{}</td><td>{}</td><td>{}</td></tr>",
                esc_attr(&when),
                esc_html(&ago),
                if r["ok"].as_bool() == Some(true) { "var(--rp-success)" } else { "var(--rp-error)" },
                esc_html(r["text"].as_str().unwrap_or("")),
                r["files"].as_u64().unwrap_or(0),
                crate::util::size_format(r["sent"].as_u64().unwrap_or(0)),
            )
        })
        .collect();
    let log = if rows.is_empty() {
        "<p class=\"description\">Nothing published yet.</p>".to_string()
    } else {
        format!("<table class=\"widefat striped\" style=\"max-width:900px\"><thead><tr><th>When</th><th>Result</th><th>Files</th><th>Sent</th></tr></thead><tbody>{rows}</tbody></table>")
    };
    let running = if crate::publish::running(app) { "<p><b>A publish is running now.</b> Reload in a moment.</p>" } else { "" };
    let actions = if set {
        format!(
            r#"<p>{running}<form method="post" style="display:inline">{nonce}<input type="hidden" name="do" value="publish"><button class="button button-primary">Publish now</button></form> <form method="post" style="display:inline" onsubmit="return confirm('Remove the static publishing settings and log?')">{nonce}<input type="hidden" name="do" value="forget"><button class="button-link button-link-delete">Remove settings</button></form></p>"#
        )
    } else {
        String::new()
    };
    let body = format!(
        r#"<div class="wrap"><h1>Static publishing</h1>{msg}
<p>Publish the public site as plain files to a branch of a Git repository, served by GitHub Pages, GitLab Pages, Codeberg Pages, Netlify or Cloudflare Pages. Only what visitors may see is published: no drafts, private or password-protected posts, and only the files the pages use. You keep writing here; visitors get the fast static copy.</p>
<form method="post">{nonce}<input type="hidden" name="do" value="save">
<table class="form-table" role="presentation">
<tr><th><label for="repo">Repository</label></th><td><input name="repo" id="repo" type="url" class="regular-text" value="{repo}" placeholder="https://github.com/you/site.git"><p class="description">Its https address. The branch below belongs to RustPress: each publish replaces its files.</p></td></tr>
<tr><th><label for="branch">Branch</label></th><td><input name="branch" id="branch" type="text" class="regular-text" value="{branch}"><p class="description">GitHub Pages: <code>gh-pages</code>, then Settings › Pages › Deploy from a branch. Netlify and Cloudflare Pages: any branch, no build command, output folder <code>/</code>.</p></td></tr>
<tr><th><label for="user">User name</label></th><td><input name="user" id="user" type="text" class="regular-text" value="{user}"><p class="description">GitHub: leave <code>x-access-token</code>. GitLab: <code>oauth2</code>. Codeberg and Gitea: your user name.</p></td></tr>
<tr><th><label for="token">Access token</label></th><td><input name="token" id="token" type="password" class="regular-text" autocomplete="off" placeholder="{token_ph}"><p class="description">GitHub: a <a href="https://github.com/settings/personal-access-tokens/new" target="_blank" rel="noopener noreferrer">fine-grained token</a> for this repository only, with <b>Contents: Read and write</b> (step by step: HOSTING.md › Static publishing). Stored encrypted; plugins and agents can't read it.</p></td></tr>
<tr><th><label for="base">Public address</label></th><td><input name="base" id="base" type="url" class="regular-text" value="{base}" placeholder="https://you.github.io/site"><p class="description">Where the static site will be served. Links, the sitemap and feeds use it; a custom domain also gets a <code>CNAME</code> file.</p></td></tr>
<tr><th>Automatic</th><td><label><input type="checkbox" name="auto"{auto}> Publish a minute after every change</label></td></tr>
</table>
<p class="submit"><button class="button">Save Changes</button></p></form>
{actions}
<h2>Before you publish</h2><ul style="list-style:disc;padding-left:20px;max-width:900px">{checks}</ul>
<h2>Recent publishes</h2>{log}
<p class="description">From the command line: <code>rp publish</code> (or <code>rp publish --dry-run</code> to see what would be published). On plain CGI hosting a long publish may be stopped by the host's time limit: run <code>rp publish</code> from cron or SSH there.</p></div>"#,
        repo = esc_attr(&st.repo),
        branch = esc_attr(&st.branch),
        user = esc_attr(&st.user),
        token_ph = if st.token.is_some() { "saved; leave empty to keep it" } else { "paste the token" },
        base = esc_attr(&st.base),
        auto = if st.auto { " checked" } else { "" },
    );
    page(s, "Static publishing", "static-publish.php", &body)
}

#[cfg(test)]
mod tests {
    use crate::http::Req;
    use std::collections::HashMap;

    fn get(app: &crate::app::App, uid: i64) -> crate::http::Resp {
        let mut h = HashMap::new();
        h.insert("host".to_string(), "localhost".to_string());
        crate::app::set_current_user(uid);
        let r = crate::admin::handle(app, &Req::new("GET", "/rp-admin/static-publish.php", h, Vec::new(), "192.0.2.61"));
        crate::app::set_current_user(0);
        r
    }

    /// Administrators only; the saved token never comes back to the page.
    #[test]
    fn screen_is_for_admins_and_hides_the_token() {
        let app = crate::testsite::site("publish-screen");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        let editor = crate::testsite::user(&app, "ed", "editor");
        crate::publish::save(&app, "https://github.com/me/site.git", "", "", Some("tok_SHOWN_NEVER"), "https://me.github.io/site", false).unwrap();
        assert_eq!(get(&app, editor).status, 403);
        let r = get(&app, admin);
        let body = String::from_utf8_lossy(&r.body);
        assert_eq!(r.status, 200);
        assert!(body.contains("https://github.com/me/site.git") && body.contains("saved; leave empty to keep it") && body.contains("Publish now"), "{body}");
        assert!(!body.contains("tok_SHOWN_NEVER"));
    }
}
