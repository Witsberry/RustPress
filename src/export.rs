//! Static export: render the public site to plain HTML files (index.html per path), for any
//! static host (GitHub/GitLab Pages, Netlify, Cloudflare Pages, a CDN, nginx).
//!
//! Only what a visitor may see: published posts without a password, rendered as a signed-out
//! visitor, and only the files those pages use (theme and plugin assets, the uploads they show),
//! fetched through the same rules the server uses for them. Links start with the public address
//! when one is given (a custom domain or a subpath like `https://me.github.io/blog`), else they
//! are root-relative.

use crate::app::{set_ctx, App, RequestCtx};
use crate::http::Req;
use crate::posts::PostQuery;
use crate::terms::TermQuery;
use regex::Regex;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Default, Clone)]
pub struct Options {
    /// Public address the files will be served at (checked with `check_base`); empty: links
    /// are root-relative and the site must sit at the root of its domain.
    pub base: String,
}

#[derive(Default, Debug)]
pub struct Report {
    /// Every file written, as a path relative to the folder ('/'-separated).
    pub files: Vec<String>,
    /// Posts left out because they have a password.
    pub skipped_password: usize,
    /// Uploaded SVG files pages use, left out (they can't be served safely on every host).
    pub skipped_svg: usize,
}

/// Most files one export copies besides pages (a guard against a page referencing endless
/// generated addresses).
const MAX_ASSETS: usize = 50_000;
/// File types copied when a page uses them.
const ASSET_TYPES: &[&str] = &[
    "css", "js", "mjs", "map", "png", "jpg", "jpeg", "gif", "webp", "avif", "svg", "ico", "bmp", "woff", "woff2", "ttf", "otf", "eot", "mp4", "webm", "mp3", "ogg", "wav", "m4a", "pdf", "txt", "vtt",
    "md",
];

/// A public address for the export: `https://host[:port][/path]`, nothing else.
pub fn check_base(base: &str) -> Result<String, String> {
    let b = base.trim().trim_end_matches('/');
    if b.is_empty() {
        return Ok(String::new());
    }
    let bad = || Err(format!("“{b}” isn't a public address like https://example.com or https://me.github.io/blog"));
    let Ok(u) = url::Url::parse(b) else { return bad() };
    if !matches!(u.scheme(), "https" | "http") || u.host_str().is_none_or(|h| h.is_empty()) || !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() {
        return bad();
    }
    if b.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '\\' | '`')) || u.path().split('/').any(|s| s == ".." || s == ".") {
        return bad();
    }
    Ok(u.as_str().trim_end_matches('/').to_string())
}

/// `rp export DIR`: root-relative links, the number of files written.
pub fn export(app: &App, out: &Path) -> Result<usize, String> {
    export_with(app, out, &Options::default()).map(|r| r.files.len())
}

/// The caller's context and cookies are put back however the export ends.
struct CtxGuard(RequestCtx, HashMap<String, String>);
impl Drop for CtxGuard {
    fn drop(&mut self) {
        set_ctx(std::mem::take(&mut self.0));
        let cookies = std::mem::take(&mut self.1);
        crate::app::REQUEST_COOKIES.with(|c| *c.borrow_mut() = cookies);
    }
}

pub fn export_with(app: &App, out: &Path, opts: &Options) -> Result<Report, String> {
    if !app.is_installed() {
        return Err("The site is not installed yet.".into());
    }
    if app.opt("permalink_structure").is_empty() {
        return Err("Static export needs pretty permalinks (Settings › Permalinks).".into());
    }
    let base = check_base(&opts.base)?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    // The live address, for links typed into content as full URLs (read before export mode).
    let live: Vec<String> = {
        let mut v = vec![app.home_url("").trim_end_matches('/').to_string(), app.site_url("").trim_end_matches('/').to_string()];
        v.retain(|s| s.starts_with("http"));
        v.dedup();
        v
    };
    let _ctx = CtxGuard(crate::app::ctx(), crate::app::REQUEST_COOKIES.with(|c| c.borrow().clone()));
    set_ctx(RequestCtx { user_id: 0, export: true, export_base: base.clone(), ..Default::default() });
    crate::app::REQUEST_COOKIES.with(|c| c.borrow_mut().clear());
    let mut w = Writer { app, out: out.to_path_buf(), base: base.clone(), live, files: BTreeSet::new(), assets: BTreeSet::new(), queue: Vec::new(), skipped_svg: 0 };
    let mut report = Report::default();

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
        if !p.password.is_empty() {
            report.skipped_password += 1;
            continue;
        }
        urls.insert(w.local(&app.permalink(p)));
    }
    let taxes: Vec<String> = app.registry.read().taxonomies.iter().filter(|t| t.public).map(|t| t.name.clone()).collect();
    for tax in taxes {
        for t in app.get_terms(&tax, &TermQuery { hide_empty: true, ..Default::default() }).0 {
            urls.insert(w.local(&app.term_link(&t)));
        }
    }
    for u in app.users(None, None, -1, 0).0 {
        if app.user_post_count(u.id) > 0 {
            urls.insert(w.local(&app.author_url(&u)));
        }
    }
    let mut months = BTreeSet::new();
    for p in posts.iter().filter(|p| p.post_type == "post") {
        months.insert(format!("/{}/{}/", &p.date[0..4], &p.date[5..7]));
    }
    urls.extend(months);
    // Every listing, then the further pages each one links to (/category/x/page/2/ …).
    let mut todo: Vec<String> = urls.iter().rev().cloned().collect();
    let mut seen: BTreeSet<String> = urls.clone();
    while let Some(url) = todo.pop() {
        let path = url.split(['?', '#']).next().unwrap_or("/").to_string();
        let resp = crate::frontend::handle(app, &get(&path));
        if resp.status != 200 {
            continue;
        }
        for c in PAGED.captures_iter(&String::from_utf8_lossy(&resp.body)) {
            let p = w.local(&crate::util::decode_entities(&c[1]));
            if p.starts_with('/') && !p.starts_with("//") && seen.len() < 100_000 && seen.insert(p.clone()) {
                todo.push(p);
            }
        }
        urls.insert(path.clone());
        w.page(&path, &resp.body)?;
    }
    // 404 page, feed (served as feed/index.html by hosts that only look for that, with its type
    // set in _headers where hosts read it), sitemaps, robots.
    let nf = crate::frontend::handle(app, &get("/this-page-does-not-exist/"));
    w.text_file("404.html", &nf.body, "/")?;
    let feed = crate::frontend::handle(app, &get("/feed/"));
    if feed.status == 200 {
        w.text_file("feed/index.html", &feed.body, "/feed/")?;
        w.text_file("feed/index.xml", &feed.body, "/feed/")?;
    }
    let cfeed = crate::frontend::handle(app, &get("/comments/feed/"));
    if cfeed.status == 200 {
        w.text_file("comments/feed/index.html", &cfeed.body, "/comments/feed/")?;
        w.text_file("comments/feed/index.xml", &cfeed.body, "/comments/feed/")?;
    }
    let sm = crate::frontend::handle(app, &get("/sitemap.xml"));
    if sm.status == 200 {
        let body = w.text_file("sitemap.xml", &sm.body, "/")?;
        for loc in LOC.captures_iter(&body).map(|c| c[1].to_string()).collect::<Vec<_>>() {
            let path = w.local(&crate::util::decode_entities(&loc));
            if path.starts_with("/sitemap-") && path.ends_with(".xml") && !path[1..].contains('/') {
                let r = crate::frontend::handle(app, &get(&path));
                if r.status == 200 {
                    w.text_file(path.trim_start_matches('/'), &r.body, "/")?;
                }
            }
        }
    }
    let robots = crate::frontend::handle(app, &get("/robots.txt"));
    if robots.status == 200 {
        w.text_file("robots.txt", &robots.body, "/")?;
    }
    w.redirects(&urls)?;
    w.host_files()?;
    // Files the pages use (and the files their stylesheets use).
    while let Some(path) = w.queue.pop() {
        if w.assets.len() >= MAX_ASSETS {
            break;
        }
        w.asset(&path)?;
    }
    report.skipped_svg = w.skipped_svg;
    report.files = w.files.into_iter().collect();
    Ok(report)
}

fn get(path: &str) -> Req {
    Req::new("GET", path, HashMap::new(), Vec::new(), "127.0.0.1")
}

static REFS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(?:src|href|poster|data-src|content)\s*=\s*["']([^"'<>]+)["']|\bsrcset\s*=\s*["']([^"'<>]+)["']|url\(\s*["']?([^"')]+)["']?\s*\)|@import\s+["']([^"']+)["']"#).unwrap()
});
static ATTR_ROOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(\b(?:href|src|action|poster|data-src)\s*=\s*["'])/([^/"'])"#).unwrap());
static SRCSET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(\bsrcset\s*=\s*["'])([^"'<>]*)"#).unwrap());
static CSS_ROOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(url\(\s*["']?)/([^/"')])"#).unwrap());
static PAGED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\bhref\s*=\s*["']([^"'<>?#]*/page/[0-9]{1,6}/)["']"#).unwrap());
static LOC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<loc>\s*([^<\s]+)\s*</loc>").unwrap());

struct Writer<'a> {
    app: &'a App,
    out: PathBuf,
    base: String,
    live: Vec<String>,
    files: BTreeSet<String>,
    assets: BTreeSet<String>,
    queue: Vec<String>,
    skipped_svg: usize,
}

impl Writer<'_> {
    /// The path part of a link to this site ("/a/b/"), whatever form it was written in.
    fn local(&self, link: &str) -> String {
        let mut l = link;
        if !self.base.is_empty() {
            if let Some(rest) = strip_at(l, &self.base) {
                l = rest;
            } else if let Some(rest) = base_path(&self.base).and_then(|p| strip_at(l, p)) {
                l = rest;
            }
        }
        for h in &self.live {
            if let Some(rest) = strip_at(l, h) {
                l = rest;
            }
        }
        if l.is_empty() {
            "/".into()
        } else {
            l.to_string()
        }
    }

    /// Full links to the live site point at the public address instead.
    fn rewrite(&self, body: &str) -> String {
        let mut s = body.to_string();
        for h in &self.live {
            if *h == self.base {
                continue;
            }
            // Only the whole address (`https://example.co` isn't `https://example.com`), plain
            // and JSON-escaped.
            for (from, to) in [(h.clone(), self.base.clone()), (h.replace('/', "\\/"), self.base.replace('/', "\\/"))] {
                let re = Regex::new(&format!(r#"{}([/?#"'\s<>)\\,]|$)"#, regex::escape(&from))).unwrap();
                s = re.replace_all(&s, |c: &regex::Captures| format!("{to}{}", &c[1])).to_string();
            }
        }
        s
    }

    /// Under a subpath (`https://me.github.io/blog`), links written from the site's root in
    /// content and stylesheets (`/about/`, `url(/fonts/x.woff2)`) get the subpath in front.
    fn prefix_root(&self, text: &str) -> String {
        let Some(bp) = base_path(&self.base) else { return text.to_string() };
        let s = ATTR_ROOT.replace_all(text, |c: &regex::Captures| format!("{}{bp}/{}", &c[1], &c[2]));
        let s = SRCSET.replace_all(&s, |c: &regex::Captures| {
            let set = c[2].split(',').map(|part| {
                let t = part.trim_start();
                if t.starts_with('/') && !t.starts_with("//") && !t.starts_with(&format!("{bp}/")) {
                    format!("{}{bp}{t}", &part[..part.len() - t.len()])
                } else {
                    part.to_string()
                }
            });
            format!("{}{}", &c[1], set.collect::<Vec<_>>().join(","))
        });
        CSS_ROOT.replace_all(&s, |c: &regex::Captures| format!("{}{bp}/{}", &c[1], &c[2])).to_string()
    }

    /// A safe file path inside the folder for a site path, or None.
    fn target(&self, rel: &str) -> Option<PathBuf> {
        let rel = crate::util::url_decode(rel.trim_start_matches('/').replace('+', "%2B").as_str());
        // Plain names only: no `..`, hidden files, backslashes or drive letters (`C:/x` would
        // replace the folder on Windows), and the result must stay inside the folder.
        if rel.contains(['\0', '\\', ':']) || rel.split('/').any(|s| s == ".." || s == "." || s.starts_with('.') && !s.is_empty()) || rel.starts_with('/') {
            return None;
        }
        // Names Windows can't hold: devices (CON, nul.txt) and trailing dots or spaces.
        let device = |s: &str| {
            let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
            matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
                || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit())
        };
        if rel.split('/').any(|s| s.ends_with(['.', ' ']) || device(s)) {
            return None;
        }
        let p = std::path::Path::new(&rel);
        if !p.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            return None;
        }
        Some(self.out.join(p))
    }

    fn write(&mut self, rel: &str, data: &[u8]) -> Result<(), String> {
        let Some(dest) = self.target(rel) else { return Ok(()) };
        // A path already taken the other way (a page folder `x.md/` where a file `x.md` goes,
        // or a file where a folder goes): the first one written stays, the export goes on.
        let taken = dest.is_dir() || dest.ancestors().skip(1).take_while(|a| a.starts_with(&self.out) && *a != self.out).any(|a| a.is_file());
        if taken {
            return Ok(());
        }
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&dest, data).map_err(|e| format!("{}: {e}", dest.display()))?;
        let shown = dest.strip_prefix(&self.out).unwrap_or(&dest).to_string_lossy().replace('\\', "/");
        self.files.insert(shown);
        Ok(())
    }

    fn page(&mut self, path: &str, body: &[u8]) -> Result<(), String> {
        if reserved(path) {
            return Ok(());
        }
        let rel = format!("{}index.html", if path.ends_with('/') { path.to_string() } else { format!("{path}/") });
        self.text_file(rel.trim_start_matches('/'), body, path).map(|_| ())
    }

    /// A text file: links rewritten, the files it uses queued. Returns the text written.
    fn text_file(&mut self, rel: &str, body: &[u8], from: &str) -> Result<String, String> {
        let text = self.rewrite(&String::from_utf8_lossy(body));
        self.collect(&text, from);
        let text = if rel.ends_with(".html") { self.prefix_root(&text) } else { text };
        self.write(rel, text.as_bytes())?;
        Ok(text)
    }

    /// Queue the site files `text` (at site path `from`) refers to.
    fn collect(&mut self, text: &str, from: &str) {
        for c in REFS.captures_iter(text) {
            if let Some(set) = c.get(2) {
                for part in set.as_str().split(',') {
                    if let Some(u) = part.split_whitespace().next() {
                        self.want(u, from);
                    }
                }
            }
            for i in [1, 3, 4] {
                if let Some(m) = c.get(i) {
                    self.want(m.as_str(), from);
                }
            }
        }
    }

    fn want(&mut self, link: &str, from: &str) {
        let link = crate::util::decode_entities(link.trim());
        if link.is_empty() || link.starts_with('#') || link.starts_with("//") || link.starts_with("data:") || link.contains("${") {
            return;
        }
        let local = self.local(&link);
        let path = if local.starts_with('/') {
            local
        } else if local.contains(':') {
            return; // another site, mailto:, javascript:
        } else {
            // Relative to the file it is in.
            let dir = &from[..from.rfind('/').map(|i| i + 1).unwrap_or(0)];
            normalize(&format!("{dir}{local}"))
        };
        let path = path.split(['?', '#']).next().unwrap_or("").to_string();
        let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        if path.ends_with('/') || !ASSET_TYPES.contains(&ext.as_str()) || self.assets.contains(&path) {
            return;
        }
        self.assets.insert(path.clone());
        self.queue.push(path);
    }

    /// Copy one file a page uses, served exactly as the server would serve it to a visitor.
    fn asset(&mut self, path: &str) -> Result<(), String> {
        // An uploaded SVG opened on its own is a page in the site's origin; the live site serves
        // it sandboxed, which GitHub/GitLab Pages can't. Left out.
        if (path.starts_with("/rp-content/uploads/") || path.starts_with("/wp-content/uploads/")) && path.to_ascii_lowercase().ends_with(".svg") {
            self.skipped_svg += 1;
            return Ok(());
        }
        let resp = if path.starts_with("/rp-content/") || path.starts_with("/wp-content/") {
            crate::media::serve_static(self.app, path)
        } else if path.ends_with(".md") {
            // A post's Markdown copy (linked from its page for agents and readers).
            Some(crate::frontend::handle(self.app, &get(path)))
        } else if path == "/rp-admin/css/core-blocks.css" {
            Some(crate::http::Resp::new(200, "text/css; charset=UTF-8", crate::convert::css::CORE_BLOCKS))
        } else {
            None
        };
        let Some(resp) = resp.filter(|r| r.status == 200) else { return Ok(()) };
        if path.ends_with(".css") {
            let text = self.rewrite(&String::from_utf8_lossy(&resp.body));
            self.collect(&text, path);
            let text = self.prefix_root(&text);
            return self.write(path, text.as_bytes());
        }
        if path.ends_with(".md") {
            let text = self.rewrite(&String::from_utf8_lossy(&resp.body));
            return self.write(path, text.as_bytes());
        }
        self.write(path, &resp.body)
    }

    /// `_redirects` (Netlify, Cloudflare Pages) and, for hosts that read no such file (GitHub
    /// Pages), a page at each old address that sends the browser on.
    fn redirects(&mut self, pages: &BTreeSet<String>) -> Result<(), String> {
        let mut lines = String::new();
        let mut offset = 0;
        loop {
            let (list, total) = crate::redirects::list(self.app, "", 500, offset);
            if list.is_empty() {
                break;
            }
            offset += list.len() as i64;
            for r in list {
                let src = r.source.trim();
                let ok = |s: &str| !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control());
                if !src.starts_with('/') || src.starts_with("//") || !ok(src) || src.contains(['?', '*', '\\']) || src.split('/').any(|s| s == "..") {
                    continue;
                }
                if matches!(r.code, 410 | 451) {
                    lines.push_str(&format!("{src} /404.html 404\n"));
                    continue;
                }
                let to = self.rewrite(r.target.trim());
                let to_ok = ok(&to) && (to.starts_with('/') && !to.starts_with("//") || to.starts_with("https://") || to.starts_with("http://"));
                if !to_ok {
                    continue;
                }
                let code = if matches!(r.code, 301 | 302 | 303 | 307 | 308) { r.code } else { 301 };
                // The live site only redirects addresses it has nothing at: a page or file the
                // export wrote (a post, /robots.txt, /feed/) keeps being served, so no redirect.
                let page = if src.ends_with('/') { src.to_string() } else { format!("{src}/") };
                let bare = src.trim_start_matches('/').trim_end_matches('/');
                let ext_page = bare.rsplit('/').next().is_some_and(|f| f.ends_with(".html") || f.ends_with(".htm"));
                let rel = if ext_page { bare.to_string() } else { format!("{}index.html", page.trim_start_matches('/')) };
                let parts: Vec<&str> = rel.split('/').collect();
                let served =
                    pages.contains(&page) || pages.contains(src) || self.files.contains(bare) || self.files.contains(&rel) || (1..parts.len()).any(|i| self.files.contains(&parts[..i].join("/")));
                if served {
                    continue;
                }
                // _redirects is read by hosts that serve the site at a domain's root (Netlify,
                // Cloudflare Pages): its paths are from that root, like _headers'.
                lines.push_str(&format!("{src} {to} {code}\n"));
                // Hosts without redirects (GitHub Pages): a page that sends the browser on.
                let asset_like = bare.rsplit_once('.').is_some_and(|(_, e)| ASSET_TYPES.contains(&e.to_ascii_lowercase().as_str()));
                if !rel.starts_with("rp-content/") && !rel.starts_with("wp-content/") && !reserved(src) && !asset_like {
                    let to = if to.starts_with('/') { format!("{}{to}", base_path(&self.base).unwrap_or("")) } else { to };
                    let a = crate::util::esc_attr(&to);
                    let html = format!("<!doctype html><meta charset=\"utf-8\"><meta name=\"robots\" content=\"noindex\"><link rel=\"canonical\" href=\"{a}\"><meta http-equiv=\"refresh\" content=\"0; url={a}\"><a href=\"{a}\">{a}</a>\n");
                    let _ = self.write(&rel, html.as_bytes());
                }
            }
            if offset >= total {
                break;
            }
        }
        if !lines.is_empty() {
            self.write("_redirects", lines.as_bytes())?;
        }
        Ok(())
    }

    /// `_headers` (the feed's type), `.nojekyll` (GitHub Pages: serve every file as it is) and
    /// `CNAME` for a custom domain at its root.
    fn host_files(&mut self) -> Result<(), String> {
        // Uploads are content, never scripts in the site's origin (as on the live site).
        let mut headers = format!("/rp-content/uploads/*\n  X-Content-Type-Options: nosniff\n  Content-Security-Policy: script-src 'none'; object-src 'none'; base-uri 'none'\n");
        if self.files.contains("feed/index.html") {
            headers.push_str(&format!("/feed/*\n  Content-Type: application/rss+xml; charset=UTF-8\n"));
        }
        self.write("_headers", headers.as_bytes())?;
        let dest = self.out.join(".nojekyll");
        std::fs::write(&dest, b"").map_err(|e| e.to_string())?;
        self.files.insert(".nojekyll".into());
        if let Ok(u) = url::Url::parse(&self.base) {
            let host = u.host_str().unwrap_or("");
            if base_path(&self.base).is_none()
                && !host.ends_with(".github.io")
                && !host.ends_with(".gitlab.io")
                && !host.ends_with(".codeberg.page")
                && !host.ends_with(".pages.dev")
                && !host.ends_with(".netlify.app")
            {
                self.write("CNAME", format!("{host}\n").as_bytes())?;
            }
        }
        Ok(())
    }
}

/// Top-level names the export writes for the host: a page or redirect there would take them.
fn reserved(path: &str) -> bool {
    let first = path.trim_start_matches('/').split('/').next().unwrap_or("").to_ascii_lowercase();
    matches!(first.as_str(), "_headers" | "_redirects" | "cname" | "404.html" | "robots.txt" | ".nojekyll") || (first.starts_with("sitemap") && first.ends_with(".xml"))
}

/// `l` without `prefix` when the prefix ends at a path boundary (`/blog` in `/blog/x`, not in
/// `/blogroll`).
fn strip_at<'a>(l: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = l.strip_prefix(prefix)?;
    (rest.is_empty() || rest.starts_with(['/', '?', '#'])).then_some(rest)
}

/// The path of a public address ("/blog" for https://me.github.io/blog), None at a domain root.
fn base_path(base: &str) -> Option<&str> {
    let rest = base.split_once("://")?.1;
    let i = rest.find('/')?;
    Some(&rest[i..]).filter(|p| !p.is_empty() && *p != "/")
}

/// "/a/b/../c" → "/a/c"; never above the root.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for s in path.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    format!("/{}", parts.join("/"))
}

#[cfg(test)]
mod tests {
    use crate::posts::PostInput;

    fn post(app: &crate::app::App, title: &str, slug: &str, status: &str, password: &str, content: &str) -> i64 {
        app.save_post(PostInput {
            title: Some(title.into()),
            name: Some(slug.into()),
            status: Some(status.into()),
            password: (!password.is_empty()).then(|| password.into()),
            content: Some(content.into()),
            ..Default::default()
        })
        .unwrap()
    }

    fn read(out: &std::path::Path, rel: &str) -> String {
        std::fs::read_to_string(out.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    /// Only what visitors may see, links to the public address, only files the pages use.
    #[test]
    fn export_is_public_only_and_hostable() {
        let app = crate::testsite::site("export-static");
        app.update_option("permalink_structure", "/%postname%/");
        let live = app.home_url("").trim_end_matches('/').to_string();
        let up = app.cfg.uploads_dir();
        std::fs::create_dir_all(up.join("2026/12")).unwrap();
        std::fs::write(up.join("2026/12/shown.png"), b"png").unwrap();
        std::fs::write(up.join("2026/12/private.pdf"), b"secret").unwrap();
        std::fs::write(up.join("2026/12/evil.php"), b"<?php").unwrap();
        post(&app, "Open", "open-post", "publish", "", &format!("<p><img src=\"{live}/rp-content/uploads/2026/12/shown.png\"><a href=\"{live}/open-post/\">self</a><a href=\"/about/\">about</a><img srcset=\"/rp-content/a.png 1x, /rp-content/b.png 2x\"><img src=\"/rp-content/uploads/2026/12/evil.svg\"></p>"));
        post(&app, "Draft", "draft-post", "draft", "", "<p>draft text</p>");
        post(&app, "Private", "private-post", "private", "", "<a href=\"/rp-content/uploads/2026/12/private.pdf\">x</a>");
        post(&app, "Locked", "locked-post", "publish", "pw", "<p>locked text</p>");
        crate::redirects::save(&app, 0, "/old-page/", "/open-post/", 301, "").unwrap();
        crate::redirects::save(&app, 0, "/gone/", "", 410, "").unwrap();
        crate::redirects::save(&app, 0, "/open-post/", "/elsewhere/", 301, "").unwrap();
        app.update_option("posts_per_page", "1");
        // Sources on files the export writes, or that aren't plain paths: never break the export.
        post(&app, "Headers", "_headers", "publish", "", "<p>slug clash</p>");
        for src in ["/robots.txt", "/feed/", "/sitemap.xml/x", "/C:/Users/Public/x", "/rp-content/uploads/2026/12/shown.png", "/_redirects", "/open-post.md", "/CON/x"] {
            let _ = crate::redirects::save(&app, 0, src, "/open-post/", 301, "");
        }
        std::fs::write(up.join("2026/12/evil.svg"), b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>").unwrap();
        let out = std::env::temp_dir().join(format!("rp-export-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let base = "https://me.github.io/blog";
        let r = super::export_with(&app, &out, &super::Options { base: base.into() }).unwrap();
        assert_eq!(r.skipped_password, 1);
        // Uploaded SVG left out; uploads keep the live site's protections where hosts read _headers.
        assert_eq!(r.skipped_svg, 1);
        assert!(!out.join("rp-content/uploads/2026/12/evil.svg").exists());
        assert!(read(&out, "_headers").contains("/rp-content/uploads/*\n  X-Content-Type-Options: nosniff"));
        assert!(read(&out, "robots.txt").starts_with("User-agent") || !read(&out, "robots.txt").contains("refresh"));
        assert!(!read(&out, "feed/index.html").contains("http-equiv"));
        assert!(!out.join("C:").exists() && !std::path::Path::new("/C:").exists());
        for f in ["_headers", "_redirects"] {
            assert!(out.join(f).is_file(), "{f} must stay a file");
        }
        assert!(!out.join("CON").exists());
        let all = r.files.join("\n");
        // Visitors' content only.
        assert!(out.join("open-post/index.html").is_file(), "{all}");
        for gone in ["draft-post", "private-post", "locked-post"] {
            assert!(!out.join(gone).exists(), "{gone} exported:\n{all}");
        }
        let everything: String = r.files.iter().filter_map(|f| std::fs::read_to_string(out.join(f)).ok()).collect();
        assert!(!everything.contains("draft text") && !everything.contains("locked text"));
        // Links and canonical at the public address; the live address is gone.
        let page = read(&out, "open-post/index.html");
        assert!(page.contains(&format!("{base}/open-post/")), "{page}");
        assert!(page.contains(&format!("{base}/rp-content/uploads/2026/12/shown.png")), "{page}");
        assert!(page.contains("href=\"/blog/about/\"") && page.contains("srcset=\"/blog/rp-content/a.png 1x, /blog/rp-content/b.png 2x\""), "root links get the subpath: {page}");
        assert!(!everything.contains(&live), "the live address leaked");
        let sitemap = read(&out, "sitemap.xml");
        assert!(sitemap.contains(&format!("<loc>{base}/")), "{sitemap}");
        assert!(!everything.contains("locked-post/</loc>"), "password-protected posts aren't in sitemaps");
        for loc in super::LOC.captures_iter(&sitemap) {
            let child = loc[1].strip_prefix(base).unwrap();
            if child.starts_with("/sitemap-") {
                assert!(out.join(child.trim_start_matches('/')).is_file(), "child sitemap {child} missing");
            }
        }
        // Only the files pages use; never code or private uploads.
        assert_eq!(std::fs::read(out.join("rp-content/uploads/2026/12/shown.png")).unwrap(), b"png");
        assert!(!out.join("rp-content/uploads/2026/12/private.pdf").exists());
        assert!(!out.join("rp-content/uploads/2026/12/evil.php").exists());
        assert!(r.files.iter().any(|f| f.starts_with("rp-content/themes/") && f.ends_with(".css")), "{all}");
        assert!(!r.files.iter().any(|f| f.ends_with(".php") || f.ends_with(".html") && f.starts_with("rp-content/")), "{all}");
        // Host files: 404, feed, redirects, .nojekyll, no CNAME on a subpath.
        assert!(out.join("404.html").is_file() && out.join("feed/index.html").is_file() && out.join(".nojekyll").is_file());
        assert!(!out.join("CNAME").exists());
        let red = read(&out, "_redirects");
        assert!(red.contains("/old-page /open-post/ 301") && red.contains("/gone /404.html 404"), "{red}");
        assert!(!red.contains("/robots.txt ") && !red.contains("/feed") && !red.contains("/open-post/ /"), "served paths aren't redirected: {red}");
        // Pages of every listing, the comments feed; no API link on a copy without one.
        assert!(out.join("category/uncategorized/page/2/index.html").is_file(), "{all}");
        assert!(out.join("comments/feed/index.xml").is_file());
        assert!(!page.contains("api.w.org"));
        assert!(read(&out, "old-page/index.html").contains("url=/blog/open-post/"));
        // A base path that is a prefix of /rp-content: files are still found.
        let out4 = out.with_extension("d");
        let _ = std::fs::remove_dir_all(&out4);
        super::export_with(&app, &out4, &super::Options { base: "https://me.github.io/rp".into() }).unwrap();
        assert!(out4.join("rp-content/uploads/2026/12/shown.png").is_file());
        assert!(read(&out4, "open-post/index.html").contains("src=\"https://me.github.io/rp/rp-content/uploads/2026/12/shown.png\""));
        let _ = std::fs::remove_dir_all(&out4);
        // A custom domain at its root gets CNAME; no base keeps root-relative links.
        let out2 = out.with_extension("b");
        let _ = std::fs::remove_dir_all(&out2);
        super::export_with(&app, &out2, &super::Options { base: "https://www.example.com/".into() }).unwrap();
        assert_eq!(read(&out2, "CNAME"), "www.example.com\n");
        let out3 = out.with_extension("c");
        let _ = std::fs::remove_dir_all(&out3);
        super::export(&app, &out3).unwrap();
        assert!(read(&out3, "open-post/index.html").contains("href=\"/open-post/\""));
        for d in [out, out2, out3] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn public_address_is_checked() {
        for bad in ["ftp://x.com", "https://user:pw@x.com", "https://x.com/?a=1", "https://x.com/#a", "https://x.com/a b", "https://x.com/\"", "javascript:alert(1)", "https://", "x.com"] {
            assert!(super::check_base(bad).is_err(), "{bad}");
        }
        assert_eq!(super::check_base("https://me.github.io/blog/").unwrap(), "https://me.github.io/blog");
        assert_eq!(super::check_base("").unwrap(), "");
        assert_eq!(super::normalize("/a/b/../../../c/./d"), "/c/d");
        let w = super::Writer {
            app: &crate::testsite::site("export-target"),
            out: "/tmp/x".into(),
            base: String::new(),
            live: vec![],
            files: Default::default(),
            assets: Default::default(),
            queue: vec![],
            skipped_svg: 0,
        };
        for bad in ["C:/x", "/D:x", "%43:/x", "a/%2e%2e/b", "a\\b", ".git/config", "a/../../b", "%00", "CON/index.html", "nul.txt", "a./b", "a /b", "lpt1"] {
            assert!(w.target(bad).is_none(), "{bad}");
        }
        assert_eq!(w.target("/a/b/index.html").unwrap(), std::path::PathBuf::from("/tmp/x/a/b/index.html"));
    }
}
