//! Export (download) themes, plugins and AI workspace projects as zips, and install themes
//! from a zip — so work moves between sites and can be backed up.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

pub const NONCE: &str = "rp-export";

/// A download link for `kind` (theme, plugin, project, themes, plugins, all) and `slug`.
pub fn export_url(s: &Screen, kind: &str, slug: &str) -> String {
    s.action_url(&format!("export.php?kind={kind}&slug={}", crate::util::url_encode(slug)), NONCE)
}

/// export?kind=…&slug=… — send the zip.
pub fn export(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    if !s.check(NONCE) {
        return expired(app);
    }
    let kind = s.req.get.str("kind");
    let slug = s.req.get.str("slug");
    let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let site = crate::ai::workspace::slug(&app.blogname());
    let site = if site.is_empty() { "site".to_string() } else { site };
    let res: Result<(String, Vec<u8>), String> = match kind.as_str() {
        "theme" => crate::themes::package(app, &slug).map(|d| (format!("{slug}.zip"), d)),
        "plugin" => app.plugins.package(app, &slug).map(|d| (format!("{slug}.zip"), d)),
        "project" => crate::ai::workspace::project_dir(app, &slug)
            .and_then(|d| if d.is_dir() { Ok(d) } else { Err("No such project.".into()) })
            .and_then(|d| crate::archive::pack(&[(slug.clone(), d)]))
            .map(|d| (format!("{slug}.zip"), d)),
        // Plugins ticked on the Plugins screen, as one package that installs them together.
        "package" => {
            let wanted: Vec<String> = s.req.get.str("slugs").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).take(50).collect();
            let pdir = app.cfg.plugins_dir();
            let all = app.plugins.discover(app);
            let chosen: Vec<_> = all.iter().filter(|p| wanted.contains(&p.slug)).collect();
            if chosen.is_empty() {
                Err("Tick the plugins to download first.".to_string())
            } else {
                let order = crate::plugins::installer::activation_order(app, &chosen.iter().map(|p| p.slug.clone()).collect::<Vec<_>>());
                let manifest = serde_json::json!({
                    "type": "rustpress-package",
                    "name": chosen.first().map(|p| p.manifest.name.clone()).unwrap_or_default(),
                    "plugins": order.iter().filter_map(|sl| chosen.iter().find(|p| &p.slug == sl)).map(|p| serde_json::json!({"slug": p.slug, "name": p.manifest.name, "version": p.manifest.version})).collect::<Vec<_>>(),
                    "created": chrono::Utc::now().to_rfc3339(),
                    "from": crate::app::VERSION,
                });
                let tmp_dir = std::env::temp_dir().join(format!("rp-package-{}", crate::util::random_token(12)));
                let tmp = tmp_dir.join("package.json");
                let r = std::fs::create_dir_all(&tmp_dir).and_then(|_| std::fs::write(&tmp, serde_json::to_string_pretty(&manifest).unwrap_or_default())).map_err(|e| e.to_string()).and_then(|_| {
                    let mut items = vec![(String::new(), tmp.clone())];
                    for p in &chosen {
                        // Single-file PHP plugins go in a folder of their own name.
                        let src = if p.dir == pdir { pdir.join(format!("{}.php", p.slug)) } else { p.dir.clone() };
                        items.push((p.slug.clone(), src));
                    }
                    crate::archive::pack(&items)
                });
                let _ = std::fs::remove_dir_all(&tmp_dir);
                let first = chosen.first().map(|p| p.slug.clone()).unwrap_or_else(|| "plugins".into());
                r.map(|d| (format!("{first}-{date}.package.zip"), d))
            }
        }
        "themes" | "plugins" | "all" => {
            let mut items = Vec::new();
            if kind != "plugins" {
                for t in crate::themes::list(app) {
                    items.push((format!("themes/{}", t.slug), t.dir));
                }
            }
            if kind != "themes" {
                let pdir = app.cfg.plugins_dir();
                for p in app.plugins.discover(app) {
                    let src = if p.dir == pdir { pdir.join(format!("{}.php", p.slug)) } else { p.dir.clone() };
                    items.push((format!("plugins/{}", p.slug), src));
                }
            }
            crate::archive::pack(&items).map(|d| (format!("{site}-{kind}-{date}.zip"), d))
        }
        _ => Err("Unknown export.".into()),
    };
    match res {
        Ok((name, data)) => {
            crate::ai::audit(app, serde_json::json!({"event": "export", "kind": kind, "slug": slug, "user": s.uid, "bytes": data.len()}));
            crate::archive::download(&name, data)
        }
        Err(e) => crate::login::die(app, "Export", &format!("<p>{}</p>", esc_html(&e)), 404),
    }
}

/// themes/new — upload a theme zip.
pub fn theme_install(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("switch_themes") || !s.can("manage_options") {
        return die_forbidden(app);
    }
    if app.cfg.disallow_file_mods {
        return page(
            s,
            "Add Themes",
            "themes.php",
            &format!(
                "<div class=\"wrap\"><h1>Add Themes</h1>{}</div>",
                notice("warning", "Installing themes is turned off on this site (<code>disallow_file_mods</code> in <code>rp-config.toml</code>).")
            ),
        );
    }
    let mut msg = String::new();
    let current = super::directory_screen::current_tab(s);
    let upload_tab = current == "upload";
    if current == "publish" {
        return super::directory_publish_screen::screen(s, "theme", "theme-install.php");
    }
    if let Some(m) = super::directory_screen::handle_post(s, "theme") {
        msg = m;
    } else if s.req.is_post() {
        if !s.check("theme-upload") {
            return expired(app);
        }
        match s.req.files.iter().find(|f| f.field == "themezip") {
            None => msg = notice("error", "Please choose a theme file to upload."),
            Some(f) => match crate::themes::install_upload_opts(app, &f.filename, &f.data, s.req.post.has("replace"), s.req.post.has("convert")) {
                Err(e) => msg = notice("error", &format!("<strong>Installation failed:</strong> {}", esc_html(&e))),
                Ok(done) => {
                    msg.push_str(&notice("success", &format!("Theme “{}” {} successfully.", esc_html(&done.name), if done.replaced { "updated" } else { "installed" })));
                    if let Some(w) = &done.warning {
                        msg.push_str(&notice("warning", &esc_html(w)));
                    }
                    if s.req.post.has("activate") {
                        msg.push_str(&match crate::themes::switch(app, &done.slug) {
                            Ok(()) => notice("success", &format!("Activated. <a href=\"{}\">Visit site</a>", esc_attr(&app.home_url("/")))),
                            Err(e) => notice("error", &esc_html(&e)),
                        });
                    }
                }
            },
        }
    }
    let tabs = super::directory_screen::tabs(s, "theme-install.php", current);
    if !upload_tab {
        return page(
            s,
            "Add Themes",
            "themes.php",
            &format!(
                "<div class=\"wrap\"><h1>Add Themes</h1> <a href=\"{}\" class=\"page-title-action\">Installed Themes</a><hr class=\"wp-header-end\">{tabs}{msg}{}</div>",
                esc_attr(&s.url("themes.php")),
                super::directory_screen::browse(s, "theme", "theme-install.php")
            ),
        );
    }
    let body = format!(
        r#"<div class="wrap"><h1>Add Themes</h1> <a href="{back}" class="page-title-action">Installed Themes</a><hr class="wp-header-end">{tabs}{msg}
<div class="upload-ui"><h2 style="font-weight:400;margin-top:0">Upload Theme</h2><p>Upload a RustPress theme in .zip format — for example one exported from another RustPress site.</p>
<form method="post" enctype="multipart/form-data" style="display:inline-flex;flex-direction:column;gap:12px;align-items:center">{nonce}
<input type="file" name="themezip" accept=".zip,application/zip" required aria-label="Theme file">
<label><input type="checkbox" name="activate" value="1"> Activate after installing</label>
<label><input type="checkbox" name="convert" value="1" checked> Convert WordPress themes automatically</label>
<label><input type="checkbox" name="replace" value="1"> Replace the existing theme with the uploaded version</label>
<button class="button button-primary">Install Now</button></form></div>
<div class="postbox"><h2 class="hndle">From WordPress?</h2><div class="inside"><p>WordPress <b>block themes</b> (theme.json, block templates — e.g. Twenty Twenty-Five) convert automatically: styles, templates, parts and patterns. <b>Classic PHP themes</b> keep their stylesheet, fonts and images on RustPress starter templates. Each converted theme has a <code>CONVERSION.md</code> listing what was left out. For a closer match, upload it in <a href="{ai}">AI › Chat</a> and an agent refines the result.</p></div></div></div>"#,
        back = esc_attr(&s.url("themes.php")),
        ai = esc_attr(&s.url("ai")),
        nonce = s.nonce_field("theme-upload"),
    );
    page(s, "Add Themes", "themes.php", &body)
}
