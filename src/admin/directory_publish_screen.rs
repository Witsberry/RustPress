//! Plugins › Add New › Publish and Themes › Add New › Publish: connect GitHub once, then publish
//! an installed plugin or theme to the directory in one click (directory_publish.rs).

use super::{expired, notice, page, Screen};
use crate::directory_publish as dp;
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

const NONCE: &str = "rp-directory-publish";

pub fn screen(s: &Screen, kind: &str, page_name: &str) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return super::die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check(NONCE) {
            return expired(app);
        }
        let what = s.req.post.str("do");
        let audit = |event: &str, extra: serde_json::Value| crate::ai::audit(app, serde_json::json!({"event": event, "user": s.uid, "detail": extra}));
        match what.as_str() {
            "connect" => match dp::connect(app, &s.req.post.str("token")) {
                Ok(login) => {
                    audit("directory_connect", serde_json::json!({"login": login}));
                    msg = notice("success", &format!("Connected to GitHub as <b>{}</b>.", esc_html(&login)));
                }
                Err(e) => msg = notice("error", &esc_html(&e)),
            },
            "disconnect" => {
                dp::disconnect(app);
                audit("directory_disconnect", serde_json::json!({}));
                msg = notice("success", "GitHub disconnected. Your publisher key stays on this site.");
            }
            "key" => {
                // The backup of the private key: only for someone who may manage the site.
                return match dp::key_backup(app) {
                    Some(pem) => {
                        audit("directory_key_download", serde_json::json!({}));
                        Resp::new(200, "application/x-pem-file", pem.into_bytes())
                            .header("Content-Disposition", "attachment; filename=\"rustpress-publisher-key.pem\"")
                            .header("Cache-Control", "no-store")
                    }
                    None => crate::login::die(app, "Publisher key", "<p>There is no publisher key yet.</p>", 404),
                };
            }
            "import" => match dp::import_key(app, &s.req.post.str("pem")) {
                Ok(k) => {
                    audit("directory_key_import", serde_json::json!({"key": k}));
                    msg = notice("success", &format!("Publisher key {} is in use.", esc_html(&crate::plugins::signing::fingerprint(&k))));
                }
                Err(e) => msg = notice("error", &esc_html(&e)),
            },
            "contribute" => {
                let slug = s.req.post.str("slug");
                let (fp, repo) = (s.req.post.str("fingerprint"), s.req.post.str("repo"));
                match crate::directory_custom::contribute(app, kind, &slug, &s.req.post.str("title"), &s.req.post.str("description"), Some((&fp, &repo))) {
                    Ok(url) => {
                        audit("directory_contribute", serde_json::json!({"kind": kind, "slug": slug, "pr": url}));
                        msg = notice("success", &format!("Sent to the publisher: {}", linkify(&url)));
                    }
                    Err(e) => msg = notice("error", &format!("<strong>Not sent:</strong> {}", esc_html(&e))),
                }
            }
            "publish" => {
                let slug = s.req.post.str("slug");
                match dp::publish(app, kind, &slug, None) {
                    Ok(out) => {
                        let it = dp::item(app, kind, &slug);
                        audit("directory_publish", serde_json::json!({"kind": kind, "slug": slug, "release": out.release_url}));
                        let text = it.map(|it| out.message(&it)).unwrap_or_default();
                        msg = notice("success", &linkify(&text));
                    }
                    Err(e) => msg = notice("error", &format!("<strong>Not published:</strong> {}", esc_html(&e))),
                }
            }
            _ => {}
        }
    }
    let form = |inner: &str| format!("<form method=\"post\" action=\"{}\">{}{inner}</form>", esc_attr(&s.url(&format!("{page_name}?tab=publish"))), s.nonce_field(NONCE));
    let account = match dp::user(app) {
        Some(login) => format!(
            "<p>Connected as <b>{}</b>. Packages go to <code>github.com/{}/&lt;name&gt;</code>.</p>{}",
            esc_html(&login),
            esc_html(&login),
            form("<input type=\"hidden\" name=\"do\" value=\"disconnect\"><button class=\"button\">Disconnect</button>")
        ),
        None => format!(
            "<p>RustPress keeps each package in a public repository of your GitHub account and publishes a release for each version. To connect:</p>\
             <ol><li>No GitHub account yet? <a href=\"https://github.com/signup\" target=\"_blank\" rel=\"noopener noreferrer\">Sign up</a> (free).</li>\
             <li>Open <a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">GitHub › New token</a>. The note and the <code>public_repo</code> permission are filled in; leave everything else unticked.</li>\
             <li>Pick an <b>Expiration</b> (90 days is a good default; connect again when it runs out), then press <b>Generate token</b> at the bottom.</li>\
             <li>Copy the token (it starts with <code>ghp_</code> and is shown only once) and paste it below.</li></ol>\
             <p class=\"description\">The token can create repositories and releases in your account only. It is stored encrypted on this site, sent only to GitHub, and never shown again. Revoke it any time in GitHub › Settings › Developer settings › Tokens.</p>{}",
            esc_attr(dp::TOKEN_URL),
            form("<p><label for=\"rp-gh-token\" class=\"screen-reader-text\">GitHub token</label><input type=\"password\" id=\"rp-gh-token\" name=\"token\" class=\"regular-text\" autocomplete=\"off\" placeholder=\"ghp_…\" required> <input type=\"hidden\" name=\"do\" value=\"connect\"><button class=\"button button-primary\">Connect GitHub</button></p>")
        ),
    };
    let key = match dp::public_key(app) {
        Some(k) => format!(
            "<p>Releases are signed with publisher key <code>{}</code>. Sites that install your package remember it and accept updates only with it: download a backup and keep it safe; without it you can't update what you published.</p><div style=\"display:flex;gap:8px;flex-wrap:wrap\">{}</div>",
            esc_html(&crate::plugins::signing::fingerprint(&k)),
            form("<input type=\"hidden\" name=\"do\" value=\"key\"><button class=\"button\">Download key backup</button>")
        ),
        None => "<p>A publisher key is made when you connect GitHub.</p>".to_string(),
    };
    let import = form(
        "<details><summary>Use a key you already have</summary><p class=\"description\">From another site's backup or <code>rp plugin keygen</code>. Packages you already published keep needing their old key.</p><p><label for=\"rp-pem\" class=\"screen-reader-text\">Key file contents</label><textarea id=\"rp-pem\" name=\"pem\" rows=\"5\" class=\"large-text code\" placeholder=\"-----BEGIN PRIVATE KEY-----\" required></textarea></p><input type=\"hidden\" name=\"do\" value=\"import\"><button class=\"button\">Use this key</button></details>",
    );
    let items: Vec<dp::Item> = if kind == "theme" {
        crate::themes::list(app).into_iter().filter_map(|t| dp::item(app, "theme", &t.slug).ok()).collect()
    } else {
        app.plugins.discover(app).into_iter().filter(|p| !crate::plugins::is_bundled_plugin(&p.slug)).filter_map(|p| dp::item(app, "plugin", &p.slug).ok()).collect()
    };
    let rows: String = items
        .iter()
        .map(|it| {
            let rec = dp::record(app, kind, &it.slug);
            let status = match (rec["version"].as_str(), rec["pr"].as_str()) {
                (None, _) => "Not published".to_string(),
                (Some(v), Some(pr)) if crate::directory::find(kind, &it.slug).is_none() => {
                    format!("{} published · listing <a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">waiting for review</a>", esc_html(v), esc_attr(&crate::util::esc_url(pr)))
                }
                (Some(v), _) => format!("{} published · in the directory", esc_html(v)),
            };
            let files = match dp::files_to_publish(&it.dir) {
                Ok((keep, left)) => format!(
                    "<details><summary>{} files go public{}</summary><p class=\"description\">{}</p>{}</details>",
                    keep.len(),
                    if left.is_empty() { String::new() } else { format!(", {} stay private", left.len()) },
                    esc_html(&keep.join(", ")),
                    if left.is_empty() {
                        String::new()
                    } else {
                        format!("<p class=\"description\"><b>Stay private</b> (settings, records, logs, keys, hidden files): {}</p>", esc_html(&left.join(", ")))
                    }
                ),
                Err(e) => format!("<p class=\"description\">{}</p>", esc_html(&e)),
            };
            let problems = dp::problems(app, it);
            let action = if problems.is_empty() {
                form(&format!(
                    "<input type=\"hidden\" name=\"do\" value=\"publish\"><input type=\"hidden\" name=\"slug\" value=\"{}\"><button class=\"button button-primary\">Publish {}</button>",
                    esc_attr(&it.slug),
                    esc_html(&it.version)
                ))
            } else {
                format!("<span class=\"description\">{}</span>", esc_html(&problems.join(" ")))
            };
            format!("<tr><td><b>{}</b> <span class=\"description\">{} · {}</span></td><td>{status}{files}</td><td>{action}</td></tr>", esc_html(&it.name), esc_html(&it.slug), esc_html(&it.version))
        })
        .collect();
    let what = if kind == "theme" { "theme" } else { "plugin" };
    let table = if rows.is_empty() {
        format!("<p>No {what}s to publish yet.</p>")
    } else {
        format!("<table class=\"widefat striped\"><thead><tr><th>{}</th><th>Directory</th><th></th></tr></thead><tbody>{rows}</tbody></table>", if kind == "theme" { "Theme" } else { "Plugin" })
    };
    // Directory packages this site changed: send the changes back to their publisher.
    let theirs: Vec<(String, String, String)> = if kind == "theme" {
        crate::themes::list(app).into_iter().map(|t| (t.slug, t.name, String::new())).collect()
    } else {
        app.plugins.discover(app).into_iter().map(|p| (p.slug, p.manifest.name, p.manifest.plugin_uri)).collect()
    };
    // Cheap per row (a stat, then the remembered checksums); the diff only for the one reviewed.
    let review = s.req.get.str("review");
    let contrib: String = theirs
        .iter()
        .filter(|(slug, _, _)| crate::directory_custom::base(app, kind, slug).is_some())
        .filter(|(slug, _, _)| dp::record(app, kind, slug)["repo"].is_null())
        .filter_map(|(slug, name, _)| {
            let n = crate::directory_custom::changed_count(app, kind, slug);
            if n == 0 {
                return None;
            }
            let repo = crate::directory::repo_of(app, kind, slug, "")?;
            let head = format!("<b>{}</b> <span class=\"description\">{} · github.com/{} · {n} file{} changed</span>", esc_html(name), esc_html(slug), esc_html(&repo), if n == 1 { "" } else { "s" });
            if review != *slug {
                return Some(format!("<tr><td>{head}</td><td><a class=\"button\" href=\"{}\">Review changes</a></td></tr>", esc_attr(&s.url(&format!("{page_name}?tab=publish&review={}#contrib", crate::util::url_encode(slug))))));
            }
            let row = match crate::directory_custom::contribution_diff(app, kind, slug) {
                Err(e) => format!("<p class=\"description\">{}</p>", esc_html(&e)),
                Ok((version, diff)) => format!(
                    "<p>Your changes to version {}: exactly what is sent.</p><pre style=\"max-height:420px;overflow:auto;font-size:12px\">{}</pre>{}",
                    esc_html(&version),
                    esc_html(&diff),
                    form(&format!(
                        "<input type=\"hidden\" name=\"do\" value=\"contribute\"><input type=\"hidden\" name=\"slug\" value=\"{}\"><input type=\"hidden\" name=\"fingerprint\" value=\"{}\"><input type=\"hidden\" name=\"repo\" value=\"{}\"><p><label>Title<br><input type=\"text\" name=\"title\" class=\"regular-text\" maxlength=\"140\" required></label></p><p><label>What it does and why<br><textarea name=\"description\" rows=\"3\" class=\"large-text\" maxlength=\"3000\"></textarea></label></p><button class=\"button button-primary\"{}>Suggest to the publisher</button>",
                        esc_attr(slug),
                        esc_attr(crate::directory_custom::fingerprint(&diff).unwrap_or("")),
                        esc_attr(&repo),
                        if dp::user(app).is_none() { " disabled title=\"Connect GitHub first\"" } else { "" }
                    ))
                ),
            };
            Some(format!("<tr><td>{head}{row}</td><td></td></tr>"))
        })
        .collect();
    let contrib = if contrib.is_empty() {
        String::new()
    } else {
        format!("<h2 id=\"contrib\">Changes to others' {what}s</h2><p>You changed these {what}s from the directory. Send your changes to their publisher as a pull request (public on GitHub; only the files shown).</p><table class=\"widefat striped\"><tbody>{contrib}</tbody></table>")
    };
    let title = if kind == "theme" { "Add Themes" } else { "Add Plugins" };
    let body = format!(
        "<div class=\"wrap\"><h1>{title}</h1><hr class=\"wp-header-end\">{tabs}{msg}\
         <p>Share a {what} with every RustPress site. The first version is reviewed before it is listed; after that each new version you publish reaches sites within two hours.</p>\
         <h2>GitHub</h2>{account}<h2>Publisher key</h2>{key}{import}<h2>Your {what}s</h2>{table}{contrib}\
         <p class=\"description\">Publishing sends the {what}'s files (without <code>.git</code>, agent notes, <code>.env</code> or key files) to GitHub. Raise the version each time.</p></div>",
        tabs = super::directory_screen::tabs(s, page_name, "publish"),
    );
    page(s, title, if kind == "theme" { "themes.php" } else { page_name }, &body)
}

/// Escape a message and make its https links clickable. Punctuation around a link stays text:
/// "(code: https://github.com/a/b)." links only the address; a ")" stays in the link only when
/// the link has its own "(" (as GitHub links them).
fn linkify(text: &str) -> String {
    text.split(' ')
        .map(|w| {
            let (head, rest) = match w.find("https://") {
                Some(i) if w[..i].chars().all(|c| matches!(c, '(' | '[' | '"' | '\'' | '<')) => w.split_at(i),
                _ => return esc_html(w),
            };
            let mut url = rest;
            while let Some(c) = url.chars().last() {
                let unbalanced = c == ')' && url.matches(')').count() > url.matches('(').count();
                if unbalanced || matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ']' | '"' | '\'' | '>') {
                    url = &url[..url.len() - c.len_utf8()];
                } else {
                    break;
                }
            }
            let tail = &rest[url.len()..];
            format!("{h}<a href=\"{u}\" target=\"_blank\" rel=\"noopener noreferrer\">{u}</a>{t}", h = esc_html(head), u = esc_html(url), t = esc_html(tail))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    /// Brackets and full stops around a link aren't part of it (the published message ends
    /// "(code: https://github.com/a/b).").
    #[test]
    fn links_leave_punctuation_out() {
        let html = super::linkify("Plugin 1.0 is published: https://github.com/a/b/releases/tag/v1.0 (code: https://github.com/a/b).");
        assert!(html.contains("href=\"https://github.com/a/b/releases/tag/v1.0\""), "{html}");
        assert!(html.contains("href=\"https://github.com/a/b\"") && html.ends_with("</a>)."), "{html}");
        // A link's own brackets stay.
        assert!(super::linkify("see https://en.wikipedia.org/wiki/Rust_(language).").contains("href=\"https://en.wikipedia.org/wiki/Rust_(language)\""));
        // Text is escaped, and only https links become links.
        assert_eq!(super::linkify("<b> http://x.test"), "&lt;b&gt; http://x.test");
        assert_eq!(
            super::linkify("(https://x.test/\"onmouseover=1)"),
            "(<a href=\"https://x.test/&quot;onmouseover=1\" target=\"_blank\" rel=\"noopener noreferrer\">https://x.test/&quot;onmouseover=1</a>)"
        );
    }
}
