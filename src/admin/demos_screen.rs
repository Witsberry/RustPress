//! Appearance › Demos: the sample sites the active theme ships (demos.rs). Pick one, see what it
//! adds and changes, import it.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

const NONCE: &str = "theme-demo";

/// The plugins a theme or demo needs that aren't installed and on, each with what fixes it:
/// Install (and turn on) from the directory, Activate, or Upload when the directory hasn't it.
/// Forms post to `page`, which hands them to `directory_screen::handle_post`.
pub fn needs_html(s: &Screen, requires: &[String], page: &str) -> String {
    let mut rows = String::new();
    for r in requires {
        let (slug, min) = crate::plugins::deps::parse(r);
        if slug.is_empty() || crate::plugins::deps::missing(s.app, std::slice::from_ref(r), "").is_empty() {
            continue;
        }
        let installed = s.app.plugins.find(s.app, &slug);
        let action = match &installed {
            Some(p) if min.as_ref().is_none_or(|m| crate::plugins::deps::at_least(&p.manifest.version, m)) => {
                if s.can("activate_plugins") {
                    format!("<a class=\"button\" href=\"{}\">Activate</a>", esc_attr(&s.action_url(&format!("plugins.php?action=activate&plugin={slug}"), &format!("activate-plugin_{slug}"))))
                } else {
                    "Installed, not active".into()
                }
            }
            _ if !s.can("install_plugins") => "Ask an administrator to install it".into(),
            _ => match crate::directory::find("plugin", &slug) {
                Some(p) => format!(
                    "<form method=\"post\" action=\"{}\" style=\"display:inline\">{}<input type=\"hidden\" name=\"directory\" value=\"1\"><input type=\"hidden\" name=\"slug\" value=\"{}\"><input type=\"hidden\" name=\"activate\" value=\"1\">{}<button class=\"button button-primary\">{} from the directory</button></form>",
                    esc_attr(&s.url(page)),
                    s.nonce_field(super::directory_screen::NONCE),
                    esc_attr(&p.slug),
                    if installed.is_some() { "<input type=\"hidden\" name=\"overwrite\" value=\"1\">" } else { "" },
                    if installed.is_some() { "Update" } else { "Install and activate" }
                ),
                None => format!("<a class=\"button\" href=\"{}\">Upload it</a> <span class=\"description\">(not in the directory)</span>", esc_attr(&s.url("plugin-install.php?tab=upload"))),
            },
        };
        let name = installed.map(|p| p.manifest.name).filter(|n| !n.is_empty()).unwrap_or_else(|| slug.clone());
        let need = min.map(|m| format!(" {m} or newer")).unwrap_or_default();
        rows.push_str(&format!("<li><b>{}</b>{} — {action}</li>", esc_html(&name), esc_html(&need)));
    }
    if rows.is_empty() {
        String::new()
    } else {
        format!("<div class=\"notice notice-warning inline\"><p>Needs these plugins first:</p><ul style=\"margin-left:1.2em;list-style:disc\">{rows}</ul></div>")
    }
}

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("edit_theme_options") || !s.can("import") {
        return die_forbidden(app);
    }
    let mut msg = super::directory_screen::handle_post(s, "plugin").unwrap_or_default();
    let demos = crate::demos::for_active(app);
    let theme = crate::themes::active(app).map(|t| t.name).unwrap_or_default();
    if s.req.is_post() && s.req.post.str("directory") != "1" {
        if !s.check(NONCE) {
            return expired(app);
        }
        let remove = s.req.post.str("remove");
        if !remove.is_empty() {
            // Remove an imported demo's content (only marks this site recorded).
            msg = match crate::demos::imported(app).into_iter().find(|(m, _, _)| *m == remove) {
                Some((m, title, _)) => {
                    let (gone, kept) = crate::demos::remove(app, &m);
                    let kept = if kept.is_empty() { String::new() } else { format!(" Kept because you changed or use them: {}.", kept.iter().take(20).cloned().collect::<Vec<_>>().join(", ")) };
                    notice("success", &esc_html(&format!("Removed {gone} items of the demo “{title}”.{kept}")))
                }
                None => notice("error", "That demo wasn't imported here."),
            };
        } else {
            match demos.iter().find(|d| d.slug == s.req.post.str("demo")) {
                None => msg = notice("error", "That demo isn't in the active theme."),
                Some(d) => match crate::demos::import(app, d, s.req.post.has("replace") && s.can("manage_options"), s.req.post.has("remove_previous")) {
                    Ok(done) => {
                        let notes = if done.notes.is_empty() {
                            String::new()
                        } else {
                            format!("<ul style=\"margin-left:1.2em;list-style:disc\">{}</ul>", done.notes.iter().take(30).map(|n| format!("<li>{}</li>", esc_html(n))).collect::<String>())
                        };
                        let changed = if done.changed.is_empty() { "No settings changed.".to_string() } else { format!("Set: {}.", done.changed.join(", ")) };
                        msg = format!(
                            "{}{notes}",
                            notice(
                                "success",
                                &format!(
                                    "<b>{}</b> imported. {} {} <a href=\"{}\" target=\"_blank\">View site</a>",
                                    esc_html(&d.title),
                                    esc_html(&done.summary),
                                    esc_html(&changed),
                                    esc_attr(&app.home_url("/"))
                                )
                            )
                        );
                    }
                    Err(e) => msg = notice("error", &esc_html(&e)),
                },
            }
        }
    }
    let shot = |d: &crate::demos::Demo| {
        if d.screenshot.is_empty() {
            "<div class=\"shot\" aria-hidden=\"true\"></div>".to_string()
        } else {
            format!("<div class=\"shot\" style=\"padding:0\"><img src=\"{}\" alt=\"\" width=\"1200\" height=\"900\" loading=\"lazy\" decoding=\"async\" style=\"width:100%;height:100%;object-fit:cover;object-position:top;display:block\"></div>", esc_attr(&d.screenshot))
        }
    };
    // One demo: what it adds and changes, then Import.
    if let Some(d) = demos.iter().find(|d| d.slug == s.req.get.str("demo")) {
        let body = match crate::demos::plan(app, d) {
            Err(e) => notice("error", &esc_html(&e)),
            Ok(p) => {
                let adds = p.counts.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", ");
                let already = if p.already > 0 { format!(" {} of them are already here (from an earlier import) and are skipped.", p.already) } else { String::new() };
                let missing = if p.missing_media.is_empty() {
                    String::new()
                } else {
                    format!("<p class=\"description\">Media files missing from the demo, left out: {}.</p>", esc_html(&p.missing_media.join(", ")))
                };
                let rows: String = p
                    .changes
                    .iter()
                    .map(|c| {
                        format!(
                            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                            esc_html(&c.what),
                            esc_html(&c.now),
                            esc_html(&c.demo),
                            if c.unset { "Set" } else { "Kept, unless you replace" }
                        )
                    })
                    .collect();
                let table = if rows.is_empty() {
                    String::new()
                } else {
                    format!("<h2>Settings</h2><table class=\"widefat striped\"><thead><tr><th>Setting</th><th>Now</th><th>In the demo</th><th>On import</th></tr></thead><tbody>{rows}</tbody></table>")
                };
                let ready = p.missing_plugins.is_empty();
                // Replacing the owner's own settings (site title, front page) takes their rights.
                let replace = if s.can("manage_options") {
                    "<p><label><input type=\"checkbox\" name=\"replace\" value=\"1\"> Also replace the front page, menus, theme options, widgets and site title I chose myself</label></p>"
                } else {
                    ""
                };
                let previous = if p.previous.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<p><label><input type=\"checkbox\" name=\"remove_previous\" value=\"1\" checked> First remove the content of {} (what you haven't changed since)</label></p>",
                        esc_html(&p.previous.iter().map(|(_, t, n)| format!("“{t}” ({n} items)")).collect::<Vec<_>>().join(", "))
                    )
                };
                format!(
                    "<div style=\"display:grid;grid-template-columns:minmax(0,360px) 1fr;gap:24px;align-items:start\" class=\"rp-demo\"><div class=\"theme\">{}</div><div><p>{}</p><h2>Adds</h2><p>{}.{already}</p>{missing}{table}{}\
                     <form method=\"post\" action=\"{}\" style=\"margin-top:16px\">{}<input type=\"hidden\" name=\"demo\" value=\"{}\">{previous}{replace}\
                     <p><button class=\"button button-primary\"{}>Import demo</button> <a class=\"button\" href=\"{}\">Back</a></p><p class=\"description\">Your own content stays. Running it again adds nothing twice; what you changed stays yours.</p></form></div></div>",
                    shot(d),
                    esc_html(&d.description),
                    esc_html(if adds.is_empty() { "nothing" } else { &adds }),
                    needs_html(s, &d.requires, &format!("theme-demos.php?demo={}", d.slug)),
                    esc_attr(&s.url("theme-demos.php")),
                    s.nonce_field(NONCE),
                    esc_attr(&d.slug),
                    if ready { "" } else { " disabled" },
                    esc_attr(&s.url("theme-demos.php")),
                )
            }
        };
        return page(s, "Demos", "theme-demos.php", &format!("<div class=\"wrap\"><h1>{}</h1>{msg}{body}</div>", esc_html(&d.title)));
    }
    let imported = crate::demos::imported(app);
    let theme_slug = crate::themes::active(app).map(|t| t.slug).unwrap_or_default();
    let cards: String = demos
        .iter()
        .map(|d| {
            let m = crate::demos::mark(&theme_slug, &d.slug);
            let here = imported.iter().find(|(x, _, n)| *x == m && *n > 0);
            let remove = here
                .map(|(_, _, n)| {
                    format!(
                        "<form method=\"post\" action=\"{}\" style=\"padding:0 15px 12px\">{}<input type=\"hidden\" name=\"remove\" value=\"{}\"><span class=\"description\">Imported ({n} items here). </span><button class=\"button-link-delete\" onclick=\"return confirm('Remove this demo’s content you haven’t changed?')\">Remove its content</button></form>",
                        esc_attr(&s.url("theme-demos.php")),
                        s.nonce_field(NONCE),
                        esc_attr(&m)
                    )
                })
                .unwrap_or_default();
            format!(
                "<div class=\"theme\">{}<div class=\"theme-name\"><span>{}</span><a class=\"button button-primary\" href=\"{}\">Preview import</a></div><p style=\"padding:0 15px 12px;margin:0;color:var(--rp-text-muted)\">{}{}</p>{remove}</div>",
                shot(d),
                esc_html(&d.title),
                esc_attr(&s.url(&format!("theme-demos.php?demo={}", d.slug))),
                esc_html(&d.description),
                if d.requires.is_empty() { String::new() } else { format!("<br><span style=\"font-size:12px\">Needs: {}</span>", esc_html(&d.requires.join(", "))) }
            )
        })
        .collect();
    // Demos imported while another theme was active: removable here too.
    let others: String = imported
        .iter()
        .filter(|(m, _, n)| *n > 0 && !m.starts_with(&format!("{theme_slug}/")))
        .map(|(m, title, n)| {
            format!(
                "<li><form method=\"post\" action=\"{}\">{}<input type=\"hidden\" name=\"remove\" value=\"{}\"><b>{}</b> ({}, {n} items) <button class=\"button-link-delete\" onclick=\"return confirm('Remove this demo’s content you haven’t changed?')\">Remove its content</button></form></li>",
                esc_attr(&s.url("theme-demos.php")),
                s.nonce_field(NONCE),
                esc_attr(m),
                esc_html(title),
                esc_html(m.split('/').next().unwrap_or(""))
            )
        })
        .collect();
    let others = if others.is_empty() { String::new() } else { format!("<h2>Imported with other themes</h2><ul>{others}</ul>") };
    let body = if demos.is_empty() {
        format!("<p>The active theme, <b>{}</b>, ships no demos. Themes add sample sites in <code>demos/</code>; agents make them with save_demo.</p>", esc_html(&theme))
    } else {
        format!("<p>Sample sites from <b>{}</b>: pages, posts, menus, media and settings that make your site look like the theme's pictures. Preview one to see what it adds and changes before anything is written.</p><div class=\"theme-browser\">{cards}</div>", esc_html(&theme))
    };
    page(s, "Demos", "theme-demos.php", &format!("<div class=\"wrap\"><h1>Demos</h1>{msg}{body}{others}</div>"))
}
