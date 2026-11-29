//! Tools › Database: tables and their owners, optimisation, and data left by removed plugins.
//! Administrators only. Shows structure and row counts, never row contents.

use super::{die_forbidden, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-database") {
            return super::expired(app);
        }
        let p = &s.req.post;
        match p.str("do").as_str() {
            "optimize" => {
                let keep = p.has("revisions").then(|| p.str("keep").parse::<usize>().unwrap_or(5).clamp(1, 100));
                let r = crate::dbtools::optimize(app, keep, false);
                msg = super::notice("success", &format!("Optimized: {}.", esc_html(&r.lines.join("; "))));
            }
            "remove_leftover" => {
                let slug = p.str("slug");
                if app.plugins.find(app, &slug).is_some() {
                    msg = super::notice("error", "That plugin is installed; remove its data from the Plugins screen when you remove it.");
                } else {
                    let d = crate::dbtools::remove_plugin_data(app, &slug);
                    msg = super::notice("success", &format!("Removed the data of {}: {}.", esc_html(&slug), esc_html(&d.summary())));
                }
            }
            _ => {}
        }
    }
    let tables = crate::dbtools::schema(app);
    let rows: String = tables
        .iter()
        .map(|t| {
            let cols: String = t.columns.iter().map(|c| format!("<code>{}</code> {}", esc_html(&c.name), esc_html(&c.kind.to_ascii_lowercase()))).collect::<Vec<_>>().join(", ");
            format!(
                "<tr><td><strong>{}</strong><details><summary>{} columns</summary><p style=\"margin:6px 0 0\">{cols}</p></details></td><td>{}</td><td style=\"text-align:right\">{}</td></tr>",
                esc_html(&t.name),
                t.columns.len(),
                esc_html(&t.owner),
                t.rows
            )
        })
        .collect();
    let leftovers = crate::dbtools::leftovers(app);
    let nonce = s.nonce_field("rp-database");
    let left_html: String = if leftovers.is_empty() {
        "<p>No data from removed plugins.</p>".into()
    } else {
        leftovers
            .iter()
            .map(|(slug, d)| {
                format!(
                    "<form method=\"post\" style=\"margin:8px 0\" onsubmit=\"return confirm('Delete this data for good?')\">{nonce}<input type=\"hidden\" name=\"do\" value=\"remove_leftover\"><input type=\"hidden\" name=\"slug\" value=\"{}\"><strong>{}</strong>: {} <button class=\"button button-link-delete\">Delete it</button></form>",
                    esc_attr(slug),
                    esc_html(slug),
                    esc_html(&d.summary())
                )
            })
            .collect()
    };
    let unknown = crate::dbtools::unknown_tables(app);
    let unknown_html = if unknown.is_empty() {
        String::new()
    } else {
        format!(
            "<p class=\"description\">Tables no installed plugin or the core owns (an imported site's plugins, for example): {}. They're left alone; drop them in your database tool once you're sure nothing needs them.</p>",
            unknown.iter().map(|(t, n)| format!("<code>{}</code> ({n} rows)", esc_html(t))).collect::<Vec<_>>().join(", ")
        )
    };
    let last = app.opt_i64("rp_db_optimized", 0);
    let body = format!(
        r#"<div class="wrap"><h1>Database</h1>{msg}
<p>{desc}. Last optimized: {last}. Optimizing runs by itself every week; data nothing points to any more is cleared daily.</p>
<form method="post" style="margin:12px 0">{nonce}<input type="hidden" name="do" value="optimize">
<label><input type="checkbox" name="revisions" value="1"> Also delete old revisions, keeping the newest <input type="number" name="keep" value="5" min="1" max="100" style="width:60px"> of each post</label><br><br>
<button class="button button-primary">Optimize now</button> <span class="description">Removes metadata of deleted items and expired transients, then compacts the tables.</span></form>
<h2>Data from removed plugins</h2>{left_html}{unknown_html}
<h2>Tables</h2><table class="widefat striped"><thead><tr><th>Table</th><th>Owner</th><th style="text-align:right">Rows</th></tr></thead><tbody>{rows}</tbody></table></div>"#,
        desc = esc_html(&app.db.description),
        last = if last > 0 { chrono::DateTime::from_timestamp(last, 0).map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_default() } else { "never".into() },
    );
    page(s, "Database", "database.php", &body)
}
