//! Static export: render the public site to plain HTML files (index.html per path), with
//! root-relative links, theme assets and uploads, so it can be hosted anywhere.

use crate::app::{set_ctx, App, RequestCtx};
use crate::http::Req;
use crate::posts::PostQuery;
use crate::terms::TermQuery;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

fn copy_dir(from: &Path, to: &Path, count: &mut usize, skip_ext: &[&str]) -> std::io::Result<()> {
    if !from.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        let dest = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &dest, count, skip_ext)?;
        } else if !skip_ext.iter().any(|x| p.extension().map(|e| e == *x).unwrap_or(false)) {
            std::fs::copy(&p, &dest)?;
            *count += 1;
        }
    }
    Ok(())
}

pub fn export(app: &App, out: &Path) -> Result<usize, String> {
    if !app.is_installed() {
        return Err("The site is not installed yet.".into());
    }
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    set_ctx(RequestCtx { user_id: 0, is_admin: false, export: true, plugin: None, safe: false });
    let pretty = !app.opt("permalink_structure").is_empty();
    if !pretty {
        set_ctx(RequestCtx::default());
        return Err("Static export needs pretty permalinks (Settings › Permalinks).".into());
    }
    let mut urls: BTreeSet<String> = BTreeSet::new();
    urls.insert("/".into());
    let per_page = app.opt_i64("posts_per_page", 10).max(1);
    let (_, total) = app.query_posts(&PostQuery { per_page: 1, ..Default::default() });
    for n in 2..=((total + per_page - 1) / per_page) {
        urls.insert(format!("/page/{n}/"));
    }
    let public_types: Vec<String> = app.registry.read().post_types.iter().filter(|p| p.public && p.name != "attachment").map(|p| p.name.clone()).collect();
    let (posts, _) = app.query_posts(&PostQuery { post_type: public_types, per_page: -1, ..Default::default() });
    for p in &posts {
        urls.insert(app.permalink(p));
    }
    let taxes: Vec<String> = app.registry.read().taxonomies.iter().filter(|t| t.public).map(|t| t.name.clone()).collect();
    for tax in taxes {
        for t in app.get_terms(&tax, &TermQuery { hide_empty: true, ..Default::default() }).0 {
            urls.insert(app.term_link(&t));
        }
    }
    for u in app.users(None, None, -1, 0).0 {
        if app.user_post_count(u.id) > 0 {
            urls.insert(app.author_url(&u));
        }
    }
    let mut months = BTreeSet::new();
    for p in posts.iter().filter(|p| p.post_type == "post") {
        months.insert(format!("/{}/{}/", &p.date[0..4], &p.date[5..7]));
    }
    urls.extend(months);
    let mut count = 0;
    for url in &urls {
        let path = url.split('?').next().unwrap_or("/").to_string();
        let req = Req::new("GET", &path, HashMap::new(), Vec::new(), "127.0.0.1");
        let resp = crate::frontend::handle(app, &req);
        if resp.status != 200 {
            continue;
        }
        let dir = out.join(path.trim_start_matches('/'));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("index.html"), &resp.body).map_err(|e| e.to_string())?;
        count += 1;
    }
    // 404 page, feed, sitemap, robots.
    let nf = crate::frontend::handle(app, &Req::new("GET", "/this-page-does-not-exist/", HashMap::new(), Vec::new(), "127.0.0.1"));
    std::fs::write(out.join("404.html"), &nf.body).map_err(|e| e.to_string())?;
    for (path, file) in [("/feed/", "feed/index.xml"), ("/sitemap.xml", "sitemap.xml"), ("/robots.txt", "robots.txt")] {
        let r = crate::frontend::handle(app, &Req::new("GET", path, HashMap::new(), Vec::new(), "127.0.0.1"));
        if r.status == 200 {
            let dest = out.join(file);
            let _ = std::fs::create_dir_all(dest.parent().unwrap());
            std::fs::write(dest, &r.body).map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    let content = app.cfg.content_path();
    copy_dir(&content.join("themes"), &out.join("rp-content/themes"), &mut count, &["php", "html"]).map_err(|e| e.to_string())?;
    copy_dir(&content.join("uploads"), &out.join("rp-content/uploads"), &mut count, &["php"]).map_err(|e| e.to_string())?;
    set_ctx(RequestCtx::default());
    Ok(count)
}
