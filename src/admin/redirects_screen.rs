//! Tools › Redirects: old addresses that send visitors on (redirects.rs).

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
        if !s.check("rp-redirects") {
            return expired(app);
        }
        let p = &s.req.post;
        msg = match p.str("do").as_str() {
            "save" => match crate::redirects::save(app, p.i64("id"), &p.str("source"), &p.str("target"), p.str("code").parse().unwrap_or(301), &p.str("note")) {
                Ok(_) => notice("success", if p.i64("id") > 0 { "Redirect updated." } else { "Redirect added." }),
                Err(e) => notice("error", &esc_html(&e)),
            },
            "delete" => match crate::redirects::delete(app, p.i64("id")) {
                Ok(true) => notice("success", "Redirect deleted."),
                _ => notice("error", "That redirect no longer exists."),
            },
            "import" => {
                let (n, errs) = crate::redirects::import_csv(app, &p.str("csv"));
                let mut m = notice(if errs.is_empty() { "success" } else { "warning" }, &format!("Imported {n} redirect(s)."));
                if !errs.is_empty() {
                    m.push_str(&notice("error", &errs.iter().take(20).map(|e| esc_html(e)).collect::<Vec<_>>().join("<br>")));
                }
                m
            }
            _ => String::new(),
        };
    }
    let nonce = s.nonce_field("rp-redirects");
    let search = s.req.param("s");
    let paged = s.req.param("paged").parse::<i64>().unwrap_or(1).max(1);
    let per = 50;
    let (list, total) = crate::redirects::list(app, &search, per, (paged - 1) * per);
    let editing = s.req.param("edit").parse::<i64>().ok().and_then(|id| crate::redirects::get(app, id));
    let fmt = |ts: i64| {
        if ts <= 0 {
            "—".to_string()
        } else {
            chrono::DateTime::from_timestamp(ts + (app.gmt_offset() * 3600.0) as i64, 0).map(|d| d.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
        }
    };
    let rows: String = list
        .iter()
        .map(|r| {
            let target = if r.code == 410 {
                "<em>Gone (410)</em>".to_string()
            } else {
                let full = if r.target.starts_with('/') { app.home_url(&r.target) } else { r.target.clone() };
                format!("<a href=\"{}\" target=\"_blank\" rel=\"noopener\">{}</a>", esc_attr(&full), esc_html(&r.target))
            };
            format!(
                "<tr><td><a href=\"{}\" target=\"_blank\" rel=\"noopener\"><code>{}</code></a>{}</td><td>{target}</td><td><span class=\"chip\">{}</span></td><td>{}</td><td>{}</td><td style=\"white-space:nowrap\"><a class=\"button\" href=\"{}\">Edit</a> <form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"delete\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"button button-link-delete\" onclick=\"return confirm('Delete this redirect?')\">Delete</button></form></td></tr>",
                esc_attr(&app.home_url(&r.source)),
                esc_html(&r.source),
                if r.note.is_empty() { String::new() } else { format!("<br><small style=\"color:var(--rp-text-muted)\">{}</small>", esc_html(&r.note)) },
                r.code,
                r.hits,
                fmt(r.last_hit),
                esc_attr(&s.url(&format!("redirects.php?edit={}", r.id))),
                r.id,
            )
        })
        .collect();
    let rows = if rows.is_empty() {
        format!(
            "<tr><td colspan=\"6\">{}</td></tr>",
            if search.is_empty() { "No redirects yet. When a published page's address changes, its old address is added here automatically." } else { "No matches." }
        )
    } else {
        rows
    };
    let pages = (total + per - 1) / per;
    let pager = if pages > 1 {
        (1..=pages.min(40))
            .map(|n| {
                if n == paged {
                    format!("<span class=\"button disabled\">{n}</span>")
                } else {
                    format!("<a class=\"button\" href=\"{}\">{n}</a>", esc_attr(&s.url(&format!("redirects.php?paged={n}&s={}", crate::util::url_encode(&search)))))
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        String::new()
    };
    let e = editing.clone();
    let code_opts: String = [
        (301, "301 Moved permanently (recommended)"),
        (302, "302 Found (temporary)"),
        (307, "307 Temporary, keeps the method"),
        (308, "308 Permanent, keeps the method"),
        (410, "410 Gone (removed for good)"),
    ]
    .iter()
    .map(|(c, l)| format!("<option value=\"{c}\"{}>{l}</option>", if e.as_ref().map(|r| r.code).unwrap_or(301) == *c { " selected" } else { "" }))
    .collect();
    let body = format!(
        r#"<div class="wrap"><h1 class="wp-heading-inline">Redirects</h1><hr class="wp-header-end">{msg}
<p class="description">Old addresses that send visitors (and search engines) to the right page. They apply only where no page answers, so a redirect never hides a real page.</p>
<form method="post" class="postbox" style="padding:12px 16px;max-width:900px">{nonce}<input type="hidden" name="do" value="save"><input type="hidden" name="id" value="{id}">
<h2 style="margin-top:0">{form_title}</h2>
<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:12px">
<label>Old address<br><input type="text" name="source" class="large-text code" placeholder="/old-page" value="{source}" required></label>
<label>Send to<br><input type="text" name="target" class="large-text code" placeholder="/new-page or https://…" value="{target}"></label>
<label>Type<br><select name="code">{code_opts}</select></label>
<label>Note<br><input type="text" name="note" class="large-text" value="{note}" placeholder="Why (optional)"></label>
</div>
<p><button class="button button-primary">{save_label}</button>{cancel}</p></form>
<form method="get" style="margin:16px 0;display:flex;gap:6px;max-width:500px;flex-wrap:wrap"><input type="search" name="s" value="{search_v}" class="regular-text" placeholder="Search redirects"><button class="button">Search</button></form>
<div style="overflow-x:auto;max-width:100%"><table class="widefat striped" style="min-width:640px;background:var(--rp-surface);border-collapse:collapse"><thead><tr><th>Old address</th><th>Sends to</th><th>Type</th><th>Hits</th><th>Last used</th><th></th></tr></thead><tbody>{rows}</tbody></table></div>
<p>{total} redirect(s). {pager}</p>
<details class="postbox" style="padding:10px 16px;max-width:900px"><summary><b>Import from CSV</b></summary>
<form method="post">{nonce}<input type="hidden" name="do" value="import"><p class="description">One per line: <code>old,new</code> or <code>old,new,code</code> (301, 302, 307, 308, 410).</p><textarea name="csv" rows="6" class="large-text code" placeholder="/old-page,/new-page,301"></textarea><p><button class="button">Import</button></p></form></details>
</div>"#,
        id = e.as_ref().map(|r| r.id).unwrap_or(0),
        form_title = if e.is_some() { "Edit redirect" } else { "Add a redirect" },
        source = esc_attr(&e.as_ref().map(|r| r.source.clone()).unwrap_or_default()),
        target = esc_attr(&e.as_ref().map(|r| r.target.clone()).unwrap_or_default()),
        note = esc_attr(&e.as_ref().map(|r| r.note.clone()).unwrap_or_default()),
        save_label = if e.is_some() { "Update redirect" } else { "Add redirect" },
        cancel = if e.is_some() { format!(" <a class=\"button\" href=\"{}\">Cancel</a>", esc_attr(&s.url("redirects.php"))) } else { String::new() },
        search_v = esc_attr(&search),
    );
    page(s, "Redirects", "redirects.php", &body)
}
