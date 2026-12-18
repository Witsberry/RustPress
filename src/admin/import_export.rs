//! Tools › Import (WordPress WXR files) and Tools › Export (WXR download).

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

pub fn import(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("import") && !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-import") {
            return expired(app);
        }
        match s.req.files.iter().find(|f| f.field == "import") {
            None => msg = notice("error", "Choose a WordPress export file (.xml) to upload."),
            Some(f) => {
                // A .zip with the XML inside works too.
                let data: Result<Vec<u8>, String> = if f.data.starts_with(b"PK\x03\x04") {
                    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&f.data)).map_err(|e| e.to_string());
                    z.as_mut().map_err(|e| e.clone()).and_then(|z| {
                        let names: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|n| n.to_string())).filter(|n| n.ends_with(".xml")).map(String::from).collect();
                        let n = names.first().ok_or("The zip has no .xml file in it.")?.clone();
                        let mut buf = Vec::new();
                        use std::io::Read;
                        z.by_name(&n).map_err(|e| e.to_string())?.take(512 << 20).read_to_end(&mut buf).map_err(|e| e.to_string())?;
                        Ok(buf)
                    })
                } else {
                    Ok(f.data.clone())
                };
                match data.and_then(|d| crate::importer::parse(std::io::Cursor::new(d))) {
                    Err(e) => msg = notice("error", &esc_html(&e)),
                    Ok((nodes, base)) => {
                        let p = &s.req.post;
                        let opts = crate::importer::Options {
                            assign_to: if p.str("authors") == "me" { Some(s.uid) } else { None },
                            create_users: p.str("authors") == "create",
                            fetch_attachments: p.has("attachments"),
                            allow_local: p.has("attachments") && p.has("allow_local"),
                            ..Default::default()
                        };
                        // Runs in the background (big sites take a while to download); this page
                        // shows its progress.
                        match crate::ai::app_ref().ok_or_else(|| "Imports run from the web server.".to_string()).and_then(|a| crate::importer::start_background(a, nodes, base, opts, s.uid)) {
                            Ok(()) => return Resp::redirect(&s.url("import.php")),
                            Err(e) => msg = notice("error", &esc_html(&e)),
                        }
                    }
                }
            }
        }
    }
    // Progress for the page's polling.
    if s.req.get.has("status") {
        return Resp::json(200, &serde_json::to_value(crate::importer::progress()).unwrap_or_default()).header("Cache-Control", "no-store");
    }
    let progress = crate::importer::progress();
    let status_html = match &progress {
        Some(p) if p.running => format!(
            "<div class=\"postbox\" style=\"max-width:760px\" id=\"rp-import-progress\"><div class=\"inside\"><h2 style=\"margin-top:0\">Importing…</h2><p id=\"rp-ip-phase\">{}</p><progress id=\"rp-ip-bar\" max=\"{}\" value=\"{}\" style=\"width:100%;height:18px\"></progress><p class=\"description\">You can leave this page; the import keeps going in the background.</p></div></div>\
             <script>(function t(){{setTimeout(()=>fetch({url},{{credentials:'same-origin',cache:'no-store'}}).then(r=>r.json()).then(p=>{{if(!p||!p.running){{location.reload();return;}}document.getElementById('rp-ip-phase').textContent=p.phase+' ('+p.done+' of '+p.total+')';const b=document.getElementById('rp-ip-bar');b.max=Math.max(p.total,1);b.value=p.done;t();}}).catch(t),1500);}})();</script>",
            esc_html(&p.phase),
            p.total.max(1),
            p.done,
            url = serde_json::to_string(&s.url("import.php?status=1")).unwrap_or_default().replace("</", "<\\/")
        ),
        Some(p) if !p.error.is_empty() => notice("error", &esc_html(&p.error)),
        Some(p) if p.finished > 0 => {
            let mut h = notice("success", &format!("<b>All done.</b> {}", esc_html(&p.summary)));
            if !p.notes.is_empty() {
                h.push_str(&notice("warning", &format!("<ul style=\"margin:.5em 0 .5em 1.2em;list-style:disc\">{}</ul>", p.notes.iter().take(100).map(|n| format!("<li>{}</li>", esc_html(n))).collect::<String>())));
            }
            h
        }
        _ => String::new(),
    };
    let running = progress.as_ref().is_some_and(|p| p.running);
    let msg = format!("{msg}{status_html}");
    let body = format!(
        r#"<div class="wrap"><h1>Import</h1><hr class="wp-header-end">{msg}
<div class="postbox" style="max-width:760px"><h2 class="hndle">WordPress</h2><div class="inside">
<p>Import posts, pages, custom post types, comments, categories, tags, custom fields, featured images, menus and media from a WordPress export file (WordPress: Tools › Export › All content). Items already on this site are skipped, so running it again is safe.</p>
<form method="post" enctype="multipart/form-data">{nonce}
<p><input type="file" name="import" accept=".xml,.zip,text/xml,application/xml" required></p>
<p><b>Authors</b><br>
<label><input type="radio" name="authors" value="create" checked> Match existing users by username, create the missing ones (as Authors)</label><br>
<label><input type="radio" name="authors" value="match"> Match existing users; assign the rest to me</label><br>
<label><input type="radio" name="authors" value="me"> Assign everything to me</label></p>
<p><label><input type="checkbox" name="attachments" value="1" checked> Download and import file attachments</label><br><small style="color:var(--rp-text-muted)">Media is copied from the old site into the Media Library (thumbnails are made), and links in your content are updated. Big sites take a while; the import runs in the background.</small></p>
<p><label><input type="checkbox" name="allow_local" value="1"> The old site is on this computer or my local network</label><br><small style="color:var(--rp-text-muted)">Only for an export you made from your own site: it lets the import download from private addresses (localhost, 192.168.…).</small></p>
<p><button class="button button-primary"{disabled}>Upload file and import</button></p></form></div></div>
<p>Moving a whole WordPress site, including users, settings and plugin data? You can also point RustPress at the WordPress MySQL database directly (<code>database_url</code> in <code>rp-config.toml</code>).</p></div>"#,
        nonce = s.nonce_field("rp-import"),
        disabled = if running { " disabled" } else { "" },
    );
    page(s, "Import", "import.php", &body)
}

pub fn export(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("export") && !s.can("manage_options") {
        return die_forbidden(app);
    }
    if s.req.get.has("download") {
        if !s.check("rp-export-content") {
            return expired(app);
        }
        let content = s.req.get.str("content");
        let content = if content.is_empty() { "all".to_string() } else { content };
        let xml = crate::wxr::export(app, &content);
        let site = crate::ai::workspace::slug(&app.blogname());
        let name = format!("{}.wordpress.{}.xml", if site.is_empty() { "site".into() } else { site }, chrono::Utc::now().format("%Y-%m-%d"));
        crate::ai::audit(app, serde_json::json!({"event": "export_wxr", "user": s.uid, "content": content}));
        return Resp::new(200, "application/xml; charset=UTF-8", xml.into_bytes()).header("Content-Disposition", &format!("attachment; filename=\"{name}\"")).header("Cache-Control", "no-store");
    }
    let types: String = app
        .registry
        .read()
        .post_types
        .iter()
        .filter(|p| p.show_ui || p.name == "attachment")
        .map(|p| format!("<label><input type=\"radio\" name=\"content\" value=\"{}\"> {}</label><br>", esc_attr(&p.name), esc_html(&p.label)))
        .collect();
    let body = format!(
        r#"<div class="wrap"><h1>Export</h1><hr class="wp-header-end">
<div class="postbox" style="max-width:760px"><div class="inside">
<p>Download a WordPress export file (WXR) with your content. It imports into WordPress or another RustPress site with Tools › Import.</p>
<form method="get" action="{action}"><input type="hidden" name="download" value="1"><input type="hidden" name="_wpnonce" value="{nonce}">
<p><b>Choose what to export</b><br><label><input type="radio" name="content" value="all" checked> All content</label><br>{types}</p>
<p><button class="button button-primary">Download Export File</button></p></form></div></div>
<p>Themes and plugins are exported from their own screens; <code>rp backup</code> saves all of them at once.</p></div>"#,
        action = esc_attr(&s.url("export-content.php")),
        nonce = esc_attr(&s.nonce("rp-export-content")),
    );
    page(s, "Export", "export-content.php", &body)
}
