//! The public site: request parsing (class-wp.php, class-wp-rewrite.php), the main query and
//! template rendering (template-loader.php), feeds, sitemaps and comment posting.

use crate::app::{ctx, current_user_id, App, PRODUCT, VERSION};
use crate::comments::{CommentQuery, NewComment};
use crate::hooks;
use crate::http::{Req, Resp};
use crate::posts::{Post, PostQuery};
use crate::terms::{Term, TermQuery};
use crate::users::User;
use crate::util::{self, esc_attr, esc_html};
use regex::Regex;
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub enum View {
    Home,
    FrontPage(Post),
    PostsPage(Post),
    Single(Post),
    Term(Term),
    Author(User),
    Date(i32, Option<u32>, Option<u32>),
    Search(String),
    TypeArchive(String),
    NotFound,
}

#[derive(Debug, Clone)]
pub struct Resolved {
    pub view: View,
    pub paged: i64,
    pub feed: bool,
}

/// WP::parse_request() + WP_Query: what does this URL ask for? Plugins' rewrite rules first ("top"),
/// then the core's addresses, then their "bottom" rules for what nothing else matched.
pub fn resolve(app: &App, req: &Req) -> Resolved {
    let mut res = resolve_endpoint(app, req).unwrap_or_else(|| resolve_request(app, req));
    // A type visitors may not query (publicly_queryable off) has no pages, whatever the address
    // (?p=, ?post_type=, a plugin's rewrite rule); its editors still preview.
    if let View::Single(p) = &res.view {
        if app.post_type(&p.post_type).is_some_and(|t| !t.queryable()) && !app.current_user_can_for("edit_post", p.id) {
            res.view = View::NotFound;
        }
    }
    res
}

/// `/<address>/<endpoint>/<value>/`: the address, when it is one of the endpoint's places, with
/// the endpoint's query variable set (add_rewrite_endpoint).
fn resolve_endpoint(app: &App, req: &Req) -> Option<Resolved> {
    use crate::rewrite as rw;
    let endpoints = app.registry.read().endpoints.clone();
    if endpoints.is_empty() {
        return None;
    }
    let (prefix, e, value) = rw::split_endpoint(&endpoints, &req.path)?;
    if !crate::plugins::scope::allows(app, &e.source) {
        return None;
    }
    let mut r = req.clone();
    r.path = prefix;
    let res = resolve_request(app, &r);
    let place = match &res.view {
        View::Home => rw::EP_ROOT,
        // As in WordPress: /orders/ on a static front page is the root endpoint; a page named
        // like the endpoint keeps its address.
        View::FrontPage(_) => rw::EP_ROOT,
        View::PostsPage(_) => rw::EP_PAGES,
        View::Single(p) if p.post_type == "page" => rw::EP_PAGES,
        View::Single(p) if p.post_type == "attachment" => rw::EP_ATTACHMENT,
        View::Single(_) => rw::EP_PERMALINK,
        View::Term(t) if t.taxonomy == "category" => rw::EP_CATEGORIES,
        View::Term(t) if t.taxonomy == "post_tag" => rw::EP_TAGS,
        View::Author(_) => rw::EP_AUTHORS,
        View::Date(..) => rw::EP_DATE,
        View::Search(_) => rw::EP_SEARCH,
        _ => 0,
    };
    if e.places & place == 0 {
        return None;
    }
    rw::set_var(&e.query_var, &value);
    Some(res)
}

fn resolve_request(app: &App, req: &Req) -> Resolved {
    let rewritten = crate::rewrite::rewrite(app, req, true);
    let r = rewritten.as_ref().unwrap_or(req);
    crate::rewrite::set_vars(app, r);
    let names_content = {
        let reg = app.registry.read();
        reg.post_types.iter().filter(|p| p.source != "core").any(|p| r.get.has(&p.name)) || reg.taxonomies.iter().filter(|t| t.source != "core").any(|t| r.get.has(&t.name))
    };
    if rewritten.is_some() && !crate::rewrite::has_core_var(r) && !names_content {
        // Only the plugin's variables: the home view, which the plugin replaces (template_include).
        return Resolved { view: View::Home, paged: r.get.i64("paged").max(1), feed: false };
    }
    let res = resolve_core(app, r);
    if let View::Single(p) | View::FrontPage(p) = &res.view {
        if !["post", "page", "attachment"].contains(&p.post_type.as_str()) {
            crate::rewrite::set_var(&p.post_type, &p.name);
        }
    }
    // An address a plugin's map moved (/brand/x/ for /rpshop_attribute/brand/x/).
    if matches!(res.view, View::NotFound) {
        if let Some(inner) = crate::permalinks::unmap_path(app, &r.path) {
            let mut r3 = r.clone();
            r3.path = inner;
            let again = resolve_core(app, &r3);
            if !matches!(again.view, View::NotFound) {
                if let View::Single(p) | View::FrontPage(p) = &again.view {
                    if !["post", "page", "attachment"].contains(&p.post_type.as_str()) {
                        crate::rewrite::set_var(&p.post_type, &p.name);
                    }
                }
                return again;
            }
        }
    }
    if matches!(res.view, View::NotFound) && rewritten.is_none() {
        if let Some(r2) = crate::rewrite::rewrite(app, req, false) {
            crate::rewrite::set_vars(app, &r2);
            if !crate::rewrite::has_core_var(&r2) {
                return Resolved { view: View::Home, paged: r2.get.i64("paged").max(1), feed: false };
            }
            return resolve_core(app, &r2);
        }
    }
    res
}

/// The single post or term a request names with a plugin type's or taxonomy's query variable.
fn typed_query(app: &App, req: &Req, paged: i64, feed: bool) -> Option<Resolved> {
    let g = &req.get;
    let (types, taxes) = {
        let reg = app.registry.read();
        (
            reg.post_types.iter().filter(|p| p.source != "core" && p.has_query_var()).cloned().collect::<Vec<_>>(),
            reg.taxonomies.iter().filter(|t| t.source != "core" && t.has_query_var()).cloned().collect::<Vec<_>>(),
        )
    };
    for pt in types {
        let Some(v) = g.get(&pt.name).map(|v| v.trim_matches('/')).filter(|v| !v.is_empty()) else { continue };
        let p = if pt.hierarchical { app.get_page_by_path(v, &pt.name) } else { app.get_post_by_name(v.rsplit('/').next().unwrap_or(v), &pt.name) };
        let can_preview = |p: &Post| app.current_user_can_for("edit_post", p.id);
        let view = p.filter(|p| visible(app, p) || can_preview(p)).map(View::Single).unwrap_or(View::NotFound);
        if let View::Single(p) = &view {
            crate::rewrite::set_var(&pt.name, &p.name);
        }
        return Some(Resolved { view, paged, feed });
    }
    for tx in taxes {
        let Some(v) = g.get(&tx.name).map(|v| v.trim_matches('/')).filter(|v| !v.is_empty()) else { continue };
        let slug = v.rsplit('/').next().unwrap_or(v);
        return Some(Resolved { view: app.get_term_by("slug", slug, &tx.name).map(View::Term).unwrap_or(View::NotFound), paged, feed });
    }
    None
}

fn resolve_core(app: &App, req: &Req) -> Resolved {
    let g = &req.get;
    let mut paged = g.i64("paged").max(1);
    let mut feed = g.has("feed");
    let can_preview = |p: &Post| app.current_user_can_for("edit_post", p.id);

    // Plain query arguments work with every permalink structure.
    if g.has("p") || g.has("page_id") || g.has("attachment_id") {
        let id = [g.i64("p"), g.i64("page_id"), g.i64("attachment_id")].into_iter().find(|i| *i > 0).unwrap_or(0);
        return Resolved { view: app.get_post(id).filter(|p| visible(app, p) || can_preview(p)).map(View::Single).unwrap_or(View::NotFound), paged, feed };
    }
    if let Some(s) = g.get("s") {
        return Resolved { view: View::Search(s.to_string()), paged, feed };
    }
    // pagename=parent/child, name=slug (&post_type=…): what rewrite rules point at.
    if let Some(pn) = g.get("pagename").filter(|v| !v.is_empty()) {
        let slug = pn.trim_matches('/').rsplit('/').next().unwrap_or("").to_string();
        let (found, _) = app.query_posts(&crate::posts::PostQuery { post_type: vec!["page".into()], name: Some(slug), per_page: 1, ..Default::default() });
        return Resolved { view: found.into_iter().next().map(View::Single).unwrap_or(View::NotFound), paged, feed };
    }
    if let Some(n) = g.get("name").filter(|v| !v.is_empty()) {
        let pt = g.get("post_type").filter(|t| app.post_type(t).is_some()).unwrap_or("post").to_string();
        let (found, _) = app.query_posts(&crate::posts::PostQuery { post_type: vec![pt], name: Some(n.to_string()), per_page: 1, ..Default::default() });
        return Resolved { view: found.into_iter().next().filter(|p| visible(app, p) || can_preview(p)).map(View::Single).unwrap_or(View::NotFound), paged, feed };
    }
    // A plugin type's or taxonomy's own query variable, as in WordPress: ?product=slug (a
    // hierarchical type: parent/child), ?product_cat=slug, ?attribute=brand/dior (the last part).
    if let Some(v) = typed_query(app, req, paged, feed) {
        return v;
    }
    if g.has("cat") {
        return Resolved { view: app.get_term_in(g.i64("cat"), "category").map(View::Term).unwrap_or(View::NotFound), paged, feed };
    }
    if let Some(t) = g.get("tag") {
        return Resolved { view: app.get_term_by("slug", t, "post_tag").map(View::Term).unwrap_or(View::NotFound), paged, feed };
    }
    if g.has("author") {
        // Only authors with published posts (as the REST API): ?author=N must not list every account.
        let u = app.get_user(g.i64("author")).filter(|u| app.user_post_count(u.id) > 0 || app.current_user_can("list_users"));
        return Resolved { view: u.map(View::Author).unwrap_or(View::NotFound), paged, feed };
    }
    if let Some(m) = g.get("m") {
        let y = m.get(0..4).and_then(|x| x.parse().ok()).unwrap_or(0);
        let mo = m.get(4..6).and_then(|x| x.parse().ok());
        let d = m.get(6..8).and_then(|x| x.parse().ok());
        return Resolved { view: View::Date(y, mo, d), paged, feed };
    }
    if let Some(pt) = g.get("post_type") {
        if app.post_type(pt).is_some_and(|t| t.queryable() && t.name != "attachment") {
            return Resolved { view: View::TypeArchive(pt.to_string()), paged, feed };
        }
    }
    // Taxonomies visitors may not query (a shop's internal product_type) have no archives.
    // Collected first: the read lock would otherwise be held for the whole loop.

    let tx_list: Vec<_> = app.registry.read().taxonomies.iter().filter(|t| t.has_query_var()).cloned().collect::<Vec<_>>();

    for tx in tx_list {
        if let Some(slug) = g.get(&tx.name) {
            return Resolved { view: app.get_term_by("slug", slug, &tx.name).map(View::Term).unwrap_or(View::NotFound), paged, feed };
        }
    }

    // Pretty permalinks.
    let mut path = req.path.clone();
    if !path.ends_with('/') {
        path.push('/');
    }
    static FEED: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"^(.*/)feed/(?:rss2/|atom/|rss/)?$").unwrap());
    static PAGED: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"^(.*/)page/(\d+)/$").unwrap());
    if let Some(c) = FEED.captures(&path.clone()) {
        feed = true;
        path = c[1].to_string();
    }
    if let Some(c) = PAGED.captures(&path.clone()) {
        paged = c[2].parse().unwrap_or(1);
        path = c[1].to_string();
    }
    let segs: Vec<String> = path.trim_matches('/').split('/').filter(|s| !s.is_empty()).map(String::from).collect();
    if segs.is_empty() {
        let front = app.opt_i64("page_on_front", 0);
        if app.opt("show_on_front") == "page" && front > 0 && !feed {
            if let Some(p) = app.get_post(front).filter(|p| p.status == "publish") {
                return Resolved { view: View::FrontPage(p), paged, feed };
            }
        }
        return Resolved { view: View::Home, paged, feed };
    }
    if segs[0] == "comments" && segs.len() == 1 && feed {
        return Resolved { view: View::Home, paged, feed: true }; // the comments feed; see `render`
    }
    let cat_base = {
        let b = app.opt("category_base");
        if b.is_empty() {
            "category".to_string()
        } else {
            b.trim_matches('/').to_string()
        }
    };
    let tag_base = {
        let b = app.opt("tag_base");
        if b.is_empty() {
            "tag".to_string()
        } else {
            b.trim_matches('/').to_string()
        }
    };
    if segs[0] == cat_base && segs.len() > 1 {
        return Resolved { view: app.get_term_by("slug", segs.last().unwrap(), "category").map(View::Term).unwrap_or(View::NotFound), paged, feed };
    }
    if segs[0] == tag_base && segs.len() == 2 {
        return Resolved { view: app.get_term_by("slug", &segs[1], "post_tag").map(View::Term).unwrap_or(View::NotFound), paged, feed };
    }
    if segs[0] == "author" && segs.len() == 2 {
        let u = app.get_user_by("slug", &segs[1]).filter(|u| app.user_post_count(u.id) > 0 || app.current_user_can("list_users"));
        return Resolved { view: u.map(View::Author).unwrap_or(View::NotFound), paged, feed };
    }
    if segs[0] == "search" && segs.len() == 2 {
        return Resolved { view: View::Search(segs[1].clone()), paged, feed };
    }
    let reg_tax = app.registry.read().taxonomies.clone();
    for tx in reg_tax.iter().filter(|t| t.source != "core" && t.has_pretty_address()) {
        if segs[0] == crate::permalinks::tax_base(app, tx) && segs.len() > 1 {
            return Resolved { view: app.get_term_by("slug", segs.last().unwrap(), &tx.name).map(View::Term).unwrap_or(View::NotFound), paged, feed };
        }
    }
    let reg_pt = app.registry.read().post_types.clone();
    // Archives first: has_archive may name an address of its own (WooCommerce's "shop").
    let joined = segs.join("/");
    for pt in reg_pt.iter().filter(|p| p.source != "core") {
        if pt.archive_slug(&crate::permalinks::type_base(app, pt)).is_some_and(|a| a == joined) {
            return Resolved { view: View::TypeArchive(pt.name.clone()), paged, feed };
        }
    }
    for pt in reg_pt.iter().filter(|p| p.source != "core" && p.has_pretty_address()) {
        // The base alone isn't the archive when has_archive is off: a page may have that address.
        if segs[0] == crate::permalinks::type_base(app, pt) && segs.len() > 1 {
            // /base/slug/ (or /base/slug/2/, a page of it): nothing else after the slug.
            let extra_ok = segs.len() == 2 || segs.len() == 3 && segs[2].bytes().all(|b| b.is_ascii_digit());
            let p = if pt.hierarchical {
                app.get_page_by_path(&segs[1..].join("/"), &pt.name)
            } else if extra_ok {
                app.get_post_by_name(&segs[1], &pt.name)
            } else {
                None
            };
            return Resolved { view: p.filter(|p| visible(app, p) || can_preview(p)).map(View::Single).unwrap_or(View::NotFound), paged, feed };
        }
    }
    // The post permalink structure.
    let structure = app.opt("permalink_structure");
    if !structure.is_empty() {
        if let Some(p) = match_structure(app, &structure, &path) {
            if visible(app, &p) || can_preview(&p) {
                return Resolved { view: View::Single(p), paged, feed };
            }
        }
    }
    // Pages, by path; the posts page shows the blog.
    if let Some(p) = app.get_page_by_path(&segs.join("/"), "page") {
        if visible(app, &p) || can_preview(&p) {
            if app.opt("show_on_front") == "page" && app.opt_i64("page_for_posts", 0) == p.id {
                return Resolved { view: View::PostsPage(p), paged, feed };
            }
            return Resolved { view: View::Single(p), paged, feed };
        }
    }
    // Date archives.
    static DATE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"^/(\d{4})/(?:(\d{1,2})/)?(?:(\d{1,2})/)?$").unwrap());
    if let Some(c) = DATE.captures(&path) {
        let y = c[1].parse().unwrap_or(0);
        return Resolved { view: View::Date(y, c.get(2).and_then(|m| m.as_str().parse().ok()), c.get(3).and_then(|m| m.as_str().parse().ok())), paged, feed };
    }
    Resolved { view: View::NotFound, paged, feed }
}

/// The permalink structure as a regex and its tag names (compiled once per structure).
fn structure_regex(structure: &str) -> Option<(Regex, Vec<&'static str>)> {
    static CACHE: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, (Regex, Vec<&'static str>)>>> = std::sync::LazyLock::new(Default::default);
    if let Some(hit) = CACHE.lock().get(structure) {
        return Some(hit.clone());
    }
    static TAG: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"%([a-z_]+)%").unwrap());
    let mut re = String::from("^");
    let mut names = Vec::new();
    let tag = &*TAG;
    let mut last = 0;
    for c in tag.captures_iter(structure) {
        let m = c.get(0).unwrap();
        re.push_str(&regex::escape(&structure[last..m.start()]));
        let (pat, name) = match &c[1] {
            "year" => (r"(\d{4})", "year"),
            "monthnum" => (r"(\d{1,2})", "monthnum"),
            "day" => (r"(\d{1,2})", "day"),
            "hour" | "minute" | "second" => (r"(\d{1,2})", "time"),
            "post_id" => (r"(\d+)", "post_id"),
            "postname" => (r"([^/]+)", "postname"),
            "category" => (r"(.+?)", "category"),
            "author" => (r"([^/]+)", "author"),
            _ => (r"([^/]+)", "other"),
        };
        re.push_str(pat);
        names.push(name);
        last = m.end();
    }
    re.push_str(&regex::escape(structure[last..].trim_end_matches('/')));
    re.push_str("/?$");
    let compiled = (Regex::new(&re).ok()?, names);
    let mut c = CACHE.lock();
    if c.len() > 32 {
        c.clear();
    }
    c.insert(structure.to_string(), compiled.clone());
    Some(compiled)
}

fn match_structure(app: &App, structure: &str, path: &str) -> Option<Post> {
    let (re, names) = structure_regex(structure)?;
    let caps = re.captures(path)?;
    let get = |n: &str| names.iter().position(|x| *x == n).and_then(|i| caps.get(i + 1)).map(|m| m.as_str().to_string());
    let post = if let Some(id) = get("post_id") { app.get_post(id.parse().ok()?) } else { app.get_post_by_name(&util::url_decode(&get("postname")?), "post") }?;
    if post.post_type != "post" {
        return None;
    }
    if let Some(y) = get("year") {
        if !post.date.starts_with(&y) {
            return None;
        }
    }
    Some(post)
}

/// Can the current visitor see this post?
pub fn visible(app: &App, p: &Post) -> bool {
    visible_at(app, p, 0)
}

fn visible_at(app: &App, p: &Post, depth: u8) -> bool {
    // A type that isn't public has no public pages (as WordPress's publicly_queryable).
    if !app.post_type(&p.post_type).is_some_and(|t| t.public || t.queryable()) {
        return false;
    }
    match p.status.as_str() {
        "publish" => p.post_type != "revision",
        "private" => app.current_user_can_for("read_post", p.id),
        // Media is as visible as the post it belongs to (as in the REST API): a draft's or a
        // private post's files stay hidden from visitors. Unattached media is public.
        "inherit" if p.post_type == "attachment" => {
            if p.parent == 0 {
                return crate::media::unattached_public(app, p);
            }
            depth < 4 && app.get_post(p.parent).is_some_and(|parent| visible_at(app, &parent, depth + 1) || app.current_user_can_for("edit_post", parent.id))
        }
        _ => false,
    }
}

/// Handle a public request (the counterpart of index.php → wp-blog-header.php).
pub fn handle(app: &App, req: &Req) -> Resp {
    crate::hooks::request_init(app, false);
    let r = handle_page(app, req);
    // wp_headers: plugins may add HTTP headers to pages (not cookies: those stay the core's).
    if !app.hooks.has("wp_headers") {
        return r;
    }
    let extra = hooks::apply_filters(app, "wp_headers", json!({}), &[json!(req.path)]);
    let mut r = r;
    if let Some(m) = extra.as_object() {
        for (k, v) in m {
            let name_ok = !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !k.eq_ignore_ascii_case("set-cookie") && !k.eq_ignore_ascii_case("content-security-policy");
            if let (true, Some(v)) = (name_ok, v.as_str()) {
                r = r.header(k, &v.replace(['\r', '\n'], " "));
            }
        }
    }
    r
}

fn handle_page(app: &App, req: &Req) -> Resp {
    set_query(Value::Null);
    app.publish_due_posts_throttled();
    match req.path.as_str() {
        "/robots.txt" => return robots(app),
        // The same gates as pages: a maintenance-mode or members-only plugin redirects here too.
        "/llms.txt" | "/llms-full.txt" => {
            hooks::do_action(app, "wp", &[json!("llms"), json!(req.path)]);
            hooks::do_action(app, "template_redirect", &[]);
            return markdown_resp(if req.path == "/llms.txt" { crate::seo::llms_txt(app) } else { crate::seo::llms_full(app) });
        }
        p if p.ends_with(".md") => {
            if let Some(r) = markdown_page(app, req) {
                return r;
            }
        }
        "/sitemap.xml" => return crate::feed::sitemap_index(app),
        "/rp-comments" => return post_comment(app, req),
        "/favicon.ico" => return crate::siteicon::favicon(app),
        "/site.webmanifest" => return crate::siteicon::manifest(app),
        crate::pwa::SW_PATH => return crate::pwa::script(app),
        crate::pwa::OFFLINE_PATH => return crate::pwa::offline_page(app),
        crate::pwa::LIST_PATH => return crate::pwa::list(app),
        p if p.starts_with("/sitemap-") && p.ends_with(".xml") => return crate::feed::sitemap_page(app, p),
        _ => {}
    }
    // An address a plugin's map moved elsewhere: one address per page (301 to the new one).
    if req.method == "GET" || req.method == "HEAD" {
        if let Some(to) = crate::permalinks::moved_by_map(app, &req.path) {
            let url = app.home_url(&to);
            let url = if req.query.is_empty() { url } else { format!("{url}?{}", req.query) };
            return Resp::redirect(&url).with_status(301);
        }
    }
    let r = resolve(app, req);
    // Old addresses: only when nothing else answers, so a redirect never hides a real page.
    if matches!(r.view, View::NotFound) && (req.method == "GET" || req.method == "HEAD") {
        if let Some(resp) = crate::redirects::lookup(app, &req.path) {
            return resp;
        }
        // A plugin type's or taxonomy's address under an earlier base (or its plain name).
        if let Some(to) = crate::permalinks::moved(app, &req.path) {
            let url = app.home_url(&to);
            let url = if req.query.is_empty() { url } else { format!("{url}?{}", req.query) };
            return Resp::redirect(&url).with_status(301);
        }
    }
    hooks::do_action(app, "parse_request", &[json!(req.path)]);
    // wp: the request is understood (which page, which kind).
    hooks::do_action(app, "wp", &[json!(view_name(&r.view)), json!(req.path)]);
    if r.feed {
        return feed_for(app, req, &r);
    }
    // Canonical redirect for the front page set as a static page.
    if let View::Single(p) = &r.view {
        if p.post_type == "page" && app.opt("show_on_front") == "page" && app.opt_i64("page_on_front", 0) == p.id && req.path != "/" && !ctx().export {
            return Resp::redirect(&app.home_url("/")).with_status(301);
        }
    }
    hooks::do_action(app, "template_redirect", &[]);
    match render(app, req, &r) {
        Ok((status, html)) => Resp::html(preview_banner(app, html)).with_status(status),
        Err(e) => {
            crate::logs::error("theme", &format!("{} on {}: {e}", app.opt("stylesheet"), req.path));
            // Details only for administrators; visitors get a plain page (the log has the rest).
            let details =
                if crate::app::current_user_id() > 0 && app.current_user_can("manage_options") { format!("<pre>{}</pre><p>Also in Tools › Logs.</p>", esc_html(&e)) } else { String::new() };
            Resp::html(format!("<!doctype html><title>Something went wrong</title><h1>Something went wrong</h1><p>This page couldn't be shown. Please try again later.</p>{details}")).with_status(500)
        }
    }
}

thread_local! {
    static QUERY: std::cell::RefCell<Value> = const { std::cell::RefCell::new(Value::Null) };
}

/// The page being rendered on this thread (null outside front-end rendering).
pub fn current_query() -> Value {
    QUERY.with(|q| q.borrow().clone())
}

/// A front-end page is being rendered on this thread (not a job, cron run, REST call or admin screen).
pub fn rendering() -> bool {
    QUERY.with(|q| !q.borrow().is_null())
}

pub fn set_query(v: Value) {
    QUERY.with(|q| *q.borrow_mut() = v);
}

/// Render a front-end path as the current user would see it (used by agents to check themes).
pub fn render_path(app: &App, path: &str) -> Result<(u16, String), String> {
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    let req = Req::new("GET", &path, Default::default(), Vec::new(), "127.0.0.1");
    // Plugins see this page's path, query string and query variables, as on a real visit.
    let _visit = crate::visitor::begin_nested(&req);
    // The outer page's query and variables come back afterwards, even if the render panics.
    struct Restore(Value, Value);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_query(std::mem::take(&mut self.0));
            crate::rewrite::restore_vars(&self.1);
        }
    }
    let _restore = Restore(current_query(), crate::rewrite::vars());
    let r = resolve(app, &req);
    render(app, &req, &r)
}

/// A bar telling administrators they are looking at an unpublished AI theme.
fn preview_banner(app: &App, html: String) -> String {
    let Some(p) = crate::themes::preview_project(app) else { return html };
    let bar = format!(
        "<div style=\"position:fixed;bottom:12px;left:50%;transform:translateX(-50%);z-index:100000;background:#1d2327;color:#fff;font:14px/1.4 system-ui,sans-serif;padding:10px 16px;border-radius:999px;box-shadow:0 4px 16px rgba(0,0,0,.3)\">Previewing AI draft theme <b>{}</b> · only you see this · <a style=\"color:#72aee6\" href=\"{}\">Exit preview</a></div>",
        esc_html(&crate::themes::pending_change(&p).map(|id| format!("{id} (as proposed for approval)")).unwrap_or(p)),
        esc_attr(&app.admin_url("ai/preview?project=off"))
    );
    match html.rfind("</body>") {
        Some(i) => format!("{}{bar}{}", &html[..i], &html[i..]),
        None => html + &bar,
    }
}

fn feed_for(app: &App, req: &Req, r: &Resolved) -> Resp {
    if req.path.starts_with("/comments/") {
        return crate::feed::comments_rss(app, None);
    }
    match &r.view {
        View::Single(p) => crate::feed::comments_rss(app, Some(p)),
        View::NotFound => Resp::text(404, "Not found"),
        _ => {
            let (q, title, link) = listing_query(app, req, r);
            let q = PostQuery { per_page: app.opt_i64("posts_per_rss", 10), page: 1, ..q };
            let (posts, _) = app.query_posts(&q);
            crate::feed::posts_rss(app, &posts, &title, &link)
        }
    }
}

/// The query, archive title and base URL of a listing view.
fn listing_query(app: &App, req: &Req, r: &Resolved) -> (PostQuery, String, String) {
    let per_page = app.opt_i64("posts_per_page", 10);
    let base = PostQuery { per_page, page: r.paged, ..Default::default() };
    match &r.view {
        View::Term(t) => {
            let tax = app.taxonomy(&t.taxonomy);
            let types = app
                .registry
                .read()
                .post_types
                .iter()
                .filter(|p| p.taxonomies.contains(&t.taxonomy) || tax.as_ref().map(|x| x.object_types.contains(&p.name)).unwrap_or(false))
                .map(|p| p.name.clone())
                .collect::<Vec<_>>();
            let mut ids = vec![t.term_taxonomy_id];
            if tax.as_ref().map(|x| x.hierarchical).unwrap_or(false) {
                // Children's posts show in a parent category, as WordPress does.
                for (_, c) in app.terms_tree(&t.taxonomy) {
                    if is_descendant(app, &c, t.term_id) {
                        ids.push(c.term_taxonomy_id);
                    }
                }
            }
            let label = tax.map(|x| x.singular).unwrap_or_default();
            (PostQuery { tax: vec![ids], post_type: if types.is_empty() { vec!["post".into()] } else { types }, ..base }, format!("{label}: <span>{}</span>", esc_html(&t.name)), app.term_link(t))
        }
        View::Author(u) => (PostQuery { author: Some(u.id), ..base }, format!("Author: <span>{}</span>", esc_html(&u.display_name)), app.author_url(u)),
        View::Date(y, m, d) => {
            let label = match (m, d) {
                (Some(m), Some(d)) => util::parse_mysql(&format!("{y:04}-{m:02}-{d:02} 00:00:00")).map(|dt| util::php_date(&app.opt("date_format"), &dt)).unwrap_or_default(),
                (Some(m), None) => util::parse_mysql(&format!("{y:04}-{m:02}-01 00:00:00")).map(|dt| util::php_date("F Y", &dt)).unwrap_or_default(),
                _ => y.to_string(),
            };
            let link = match (m, d) {
                (Some(m), Some(d)) => app.home_url(&format!("/{y:04}/{m:02}/{d:02}/")),
                (Some(m), None) => app.home_url(&format!("/{y:04}/{m:02}/")),
                _ => app.home_url(&format!("/{y:04}/")),
            };
            let link = if app.opt("permalink_structure").is_empty() {
                app.home_url(&format!("/?m={y:04}{}{}", m.map(|m| format!("{m:02}")).unwrap_or_default(), d.map(|d| format!("{d:02}")).unwrap_or_default()))
            } else {
                link
            };
            (
                PostQuery { year: Some(*y), month: *m, day: *d, ..base },
                format!(
                    "{}: <span>{label}</span>",
                    if d.is_some() {
                        "Day"
                    } else if m.is_some() {
                        "Month"
                    } else {
                        "Year"
                    }
                ),
                link,
            )
        }
        View::Search(s) => {
            (PostQuery { search: Some(s.clone()), post_type: searchable_types(app), ..base }, format!("Search Results for “{}”", esc_html(s)), util::add_query_arg(&app.home_url("/"), "s", s))
        }
        View::TypeArchive(pt) => {
            let label = app.post_type(pt).map(|p| p.label).unwrap_or_default();
            let link = app
                .post_type(pt)
                .map(|p| match p.archive_slug(&crate::permalinks::type_base(app, &p)).filter(|_| !app.opt("permalink_structure").is_empty()) {
                    Some(a) => app.home_url(&format!("/{a}/")),
                    None => app.home_url(&format!("/?post_type={}", p.name)),
                })
                .unwrap_or_default();
            (PostQuery { post_type: vec![pt.clone()], ..base }, format!("Archives: <span>{}</span>", esc_html(&label)), link)
        }
        View::PostsPage(p) => (PostQuery { sticky_first: r.paged == 1, ..base }, app.the_title(p), app.permalink(p)),
        _ => {
            let _ = req;
            (PostQuery { sticky_first: r.paged == 1, ..base }, app.blogname(), app.home_url("/"))
        }
    }
}

fn is_descendant(app: &App, t: &Term, ancestor: i64) -> bool {
    let mut parent = t.parent;
    let mut guard = 0;
    while parent > 0 && guard < 20 {
        if parent == ancestor {
            return true;
        }
        parent = app.get_term_in(parent, &t.taxonomy).map(|p| p.parent).unwrap_or(0);
        guard += 1;
    }
    false
}

fn searchable_types(app: &App) -> Vec<String> {
    app.registry.read().post_types.iter().filter(|p| p.searchable()).map(|p| p.name.clone()).collect()
}

fn paged_url(app: &App, base: &str, n: i64) -> String {
    if n <= 1 {
        return base.to_string();
    }
    if app.opt("permalink_structure").is_empty() || base.contains('?') {
        util::add_query_arg(base, "paged", &n.to_string())
    } else {
        format!("{}/page/{n}/", base.trim_end_matches('/'))
    }
}

thread_local! {
    /// The post whose editor is asking for the theme's page around its content (0: none).
    static EDITOR_SHELL: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    /// First try of the shell: templates get the real content (a theme may choose its layout
    /// from it: `"gp-section" in post.content`); what they print of it is swapped for the mark.
    static SHELL_CONTENT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Where the content goes in the page the block editor builds its canvas from.
pub const EDITOR_MARK: &str = "<rp-editor-content></rp-editor-content>";

/// The theme's real page for a post, with `EDITOR_MARK` in place of its content: the block
/// editor copies its stylesheets and the wrappers around the content, so blocks look as on the
/// site. Rendered as the editor (drafts and protected posts too), as on the front end (not in
/// the admin), never cached. None when the theme doesn't show the content exactly once.
pub fn editor_shell(app: &App, post_id: i64) -> Option<String> {
    struct Restore(crate::app::RequestCtx);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::app::set_ctx(std::mem::take(&mut self.0));
            EDITOR_SHELL.with(|c| c.set(0));
        }
    }
    let saved = ctx();
    let mut c = saved.clone();
    c.is_admin = false;
    crate::app::set_ctx(c);
    let _restore = Restore(saved);
    EDITOR_SHELL.with(|c| c.set(post_id));
    let path = format!("/?p={post_id}&rp_frame=1");
    // The page as the theme renders it, then its content swapped for the mark: printed once,
    // unchanged. A theme that filters the content as it prints it gets the mark in its place.
    SHELL_CONTENT.with(|c| *c.borrow_mut() = Some(String::new()));
    let real = render_path(app, &path);
    let content = SHELL_CONTENT.with(|c| c.borrow_mut().take()).unwrap_or_default();
    if let Ok((200, html)) = &real {
        if content.trim().len() > 20 && html.matches(content.as_str()).count() == 1 && !html.contains(EDITOR_MARK) {
            return Some(html.replacen(content.as_str(), EDITOR_MARK, 1));
        }
    }
    match render_path(app, &path) {
        Ok((200, html)) if html.matches(EDITOR_MARK).count() == 1 => Some(html),
        _ => None,
    }
}

/// A post as templates see it.
pub fn post_card(app: &App, p: &Post, full: bool) -> Value {
    let author = app.get_user(p.author);
    let date = util::parse_mysql(&p.date);
    let shell = full && EDITOR_SHELL.with(|c| c.get()) == p.id;
    let password_required = !shell && !p.password.is_empty() && !crate::login::post_password_ok(app, p);
    let terms = |tax: &str| -> Value { json!(app.object_terms(p.id, tax).iter().map(|t| json!({"name": t.name, "url": app.term_link(t), "slug": t.slug})).collect::<Vec<_>>()) };
    let featured = app.featured_image(p.id).map(|a| {
        let mut f = json!({"url": crate::media::attachment_url(app, &a), "alt": app.post_meta(a.id, "_wp_attachment_image_alt")});
        if let Some((set, sizes, w, h)) = crate::media::srcset(app, a.id) {
            f["srcset"] = json!(set);
            f["sizes"] = json!(sizes);
            f["width"] = json!(w);
            f["height"] = json!(h);
        }
        for size in ["thumbnail", "medium", "medium_large", "large"] {
            f[size] = json!(crate::media::size_url(app, a.id, size));
        }
        f
    });
    let real_shell = shell && SHELL_CONTENT.with(|c| c.borrow().is_some());
    let content = if real_shell {
        let html = app.the_content(p);
        SHELL_CONTENT.with(|c| *c.borrow_mut() = Some(html.clone()));
        html
    } else if shell {
        EDITOR_MARK.to_string()
    } else if full && !password_required {
        app.the_content(p)
    } else {
        String::new()
    };
    let excerpt = if password_required { "<p>There is no excerpt because this is a protected post.</p>".to_string() } else { hooks::filter_str(app, "the_excerpt", &app.the_excerpt(p), &[]) };
    json!({
        "id": p.id,
        "type": p.post_type,
        "slug": p.name,
        "status": p.status,
        "title": app.the_title(p),
        "url": app.permalink(p),
        "content": content,
        "excerpt": excerpt,
        "date": date.map(|d| util::php_date(&app.opt("date_format"), &d)).unwrap_or_default(),
        "time": date.map(|d| util::php_date(&app.opt("time_format"), &d)).unwrap_or_default(),
        "date_iso": util::rest_date(&p.date),
        "modified": p.modified,
        "author": {"name": author.as_ref().map(|u| u.display_name.clone()).unwrap_or_default(), "url": author.as_ref().map(|u| app.author_url(u)).unwrap_or_default()},
        "categories": terms("category"),
        "tags": terms("post_tag"),
        "comment_count": p.comment_count,
        "comments_open": app.comments_open(p),
        "featured_image": featured,
        "sticky": p.post_type == "post" && app.is_sticky(p.id),
        "password_required": password_required,
        "password_action": app.site_url("/rp-login?action=postpass"),
        "edit_url": if app.current_user_can_for("edit_post", p.id) && !ctx().export { app.admin_url(&format!("post.php?post={}&action=edit", p.id)) } else { String::new() },
    })
}

/// `post.data` in templates: what plugins add to the page's posts (a product's price, a rating).
/// One `rp_post_data` filter call for the whole list, not one per post: the value is a list of
/// objects (one per post, in order) and the extra argument the posts (`id`, `type`, `slug`);
/// `where` is "list" or "single". A plugin returns the list with its fields added.
pub fn add_post_data(app: &App, cards: &mut [Value], where_: &str) {
    for c in cards.iter_mut() {
        c["data"] = json!({});
    }
    if cards.is_empty() || !app.hooks.has("rp_post_data") {
        return;
    }
    let posts: Vec<Value> = cards.iter().map(|c| json!({"id": c["id"], "type": c["type"], "slug": c["slug"]})).collect();
    let empty: Vec<Value> = cards.iter().map(|_| json!({})).collect();
    let out = hooks::apply_filters(app, "rp_post_data", json!(empty), &[json!(posts), json!(where_)]);
    match out.as_array() {
        Some(list) if list.len() == cards.len() => {
            for (c, d) in cards.iter_mut().zip(list) {
                if d.is_object() {
                    c["data"] = d.clone();
                }
            }
        }
        _ => crate::logs::warning("plugins", "rp_post_data must return one object per post, in order; ignored"),
    }
}

/// Months with published posts, newest first (at most 24), and how many each has: the sidebar's
/// and the Archives block's list. Counting them groups every published post, so the answer is
/// kept until content changes (the page cache's generation), per site, and at most a minute
/// (read-only mode: another program may be writing the database).
pub fn monthly_archives(app: &App) -> Vec<(String, i64)> {
    type Kept = std::collections::HashMap<String, (i64, std::time::Instant, Vec<(String, i64)>)>;
    static KEPT: std::sync::LazyLock<parking_lot::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);
    let site = format!("{}|{}", app.db.description, app.db.prefix);
    // Read before the query: a change while it runs leaves the answer under the old generation.
    let generation = crate::cache::page_generation();
    if let Some((g, at, months)) = KEPT.lock().get(&site) {
        if *g == generation && at.elapsed() < std::time::Duration::from_secs(60) {
            return months.clone();
        }
    }
    let months: Vec<(String, i64)> = app
        .db
        .rows("SELECT substr(post_date,1,7) AS m, COUNT(*) FROM {posts} WHERE post_type='post' AND post_status='publish' GROUP BY substr(post_date,1,7) ORDER BY m DESC LIMIT 24", &[])
        .iter()
        .map(|r| (r.str(0), r.i64(1)))
        .collect();
    KEPT.lock().insert(site, (generation, std::time::Instant::now(), months.clone()));
    months
}

fn sidebar(app: &App) -> Value {
    let (recent, _) = app.query_posts(&PostQuery { per_page: 5, light: true, no_total: true, ..Default::default() });
    let (cats, _) = app.get_terms("category", &TermQuery { hide_empty: true, ..Default::default() });
    let (comments, _) = app.query_comments(&CommentQuery { status: "approve".into(), limit: 5, public_only: true, no_total: true, ..Default::default() });
    let months: Vec<(String, i64)> = monthly_archives(app).into_iter().take(12).collect();
    let pretty = !app.opt("permalink_structure").is_empty();
    json!({
        "recent_posts": recent.iter().map(|p| json!({"title": app.the_title(p), "url": app.permalink(p)})).collect::<Vec<_>>(),
        "categories": cats.iter().map(|t| json!({"name": t.name, "url": app.term_link(t), "count": t.count})).collect::<Vec<_>>(),
        "recent_comments": comments.iter().filter_map(|c| app.get_post(c.post_id).map(|p| json!({"author": c.author, "post_title": app.the_title(&p), "url": app.comment_link(c)}))).collect::<Vec<_>>(),
        "archives": months.iter().filter_map(|(m, _)| {
            let dt = util::parse_mysql(&format!("{m}-01 00:00:00"))?;
            let url = if pretty { app.home_url(&format!("/{}/", m.replace('-', "/"))) } else { app.home_url(&format!("/?m={}", m.replace('-', ""))) };
            Some(json!({"label": util::php_date("F Y", &dt), "url": url}))
        }).collect::<Vec<_>>(),
        "extra": hooks::do_action(app, "dynamic_sidebar", &[json!("sidebar-1")]),
    })
}

fn nav(app: &App, current_url: &str) -> Value {
    // The menu assigned to the "primary" location, or (like wp_page_menu) a list of pages.
    if let Some(tree) = crate::menus::tree_for_location(app, "primary", current_url) {
        return hooks::apply_filters(app, "wp_nav_menu_objects", tree, &[]);
    }
    let (pages, _) =
        app.query_posts(&PostQuery { post_type: vec!["page".into()], parent: Some(0), per_page: 8, orderby: "menu_order".into(), order: "ASC".into(), no_total: true, ..Default::default() });
    let mut items = vec![json!({"title": "Home", "url": app.home_url("/"), "current": current_url == app.home_url("/")})];
    for p in pages {
        if app.opt("show_on_front") == "page" && app.opt_i64("page_on_front", 0) == p.id {
            continue;
        }
        let url = app.permalink(&p);
        items.push(json!({"title": app.the_title(&p), "url": url, "current": url == current_url}));
    }
    hooks::apply_filters(app, "wp_nav_menu_objects", json!(items), &[])
}

fn admin_bar(app: &App, edit: Option<(i64, &str)>) -> String {
    let uid = current_user_id();
    let Some(u) = app.get_user(uid) else { return String::new() };
    if app.user_meta(uid, "show_admin_bar_front") == "false" || ctx().export {
        return String::new();
    }
    let edit_link = edit
        .filter(|(id, _)| app.current_user_can_for("edit_post", *id))
        .map(|(id, label)| format!("<a href=\"{}\">{}Edit {}</a>", esc_attr(&app.admin_url(&format!("post.php?post={id}&action=edit"))), crate::admin::svg("edit", 14), esc_html(label)))
        .unwrap_or_default();
    let logout = crate::login::logout_url(app);
    // admin_bar_menu: plugins add toolbar links ([{"title", "href"}]).
    let extra_links: String = if app.hooks.has("admin_bar_menu") {
        hooks::apply_filters(app, "admin_bar_menu", json!([]), &[])
            .as_array()
            .map(|a| a.iter().filter_map(|i| Some(format!("<a href=\"{}\">{}</a>", esc_attr(&util::esc_url(i["href"].as_str()?)), esc_html(i["title"].as_str()?)))).collect())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let edit_link = format!("{edit_link}{extra_links}");
    format!(
        r#"<style>:root{{--wp-admin--admin-bar--height:32px}}html{{margin-top:32px!important;scroll-padding-top:32px}}#wpadminbar{{position:fixed;top:0;left:0;right:0;z-index:99999;box-sizing:border-box;display:flex;align-items:center;justify-content:space-between;gap:12px;height:32px;padding:0 12px;background:#1d2327;color:#f0f0f1;font:13px/32px -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;overflow-x:auto;white-space:nowrap}}#wpadminbar a{{color:#f0f0f1;text-decoration:none;margin-right:16px;display:inline-flex;align-items:center;gap:5px}}#wpadminbar a:hover{{color:#72aee6}}</style>{script}<div id="wpadminbar" role="navigation" aria-label="Toolbar"><div><a href="{dash}" title="RustPress" style="margin-right:10px">{logo}</a><a href="{dash}">{i_home}{site}</a><a href="{new}">{i_plus}New</a>{edit_link}</div><div><a href="{profile}">Howdy, {name}</a><a href="{logout}">Log Out</a></div></div>"#,
        dash = esc_attr(&app.admin_url("")),
        i_home = crate::admin::svg("home", 14),
        logo = crate::brand::logo_img(18),
        i_plus = crate::admin::svg("plus", 14),
        site = esc_html(&app.blogname()),
        new = esc_attr(&app.admin_url("post-new.php")),
        profile = esc_attr(&app.admin_url("profile.php")),
        name = esc_html(&u.display_name),
        logout = esc_attr(&logout),
        script = ADMIN_BAR_JS,
    )
}

/// The toolbar sits above the page (the page starts below it). Headers and bars a theme pins to
/// the top with `position: fixed` or `sticky` would sit under it: they are moved down by its
/// height, now and whenever classes change (headers that stick on scroll). Themes can do this
/// themselves with `top: var(--wp-admin--admin-bar--height, 0px)`; those are left alone.
const ADMIN_BAR_JS: &str = r#"<script>(function(){var H=32,t=null,seen=[];
function scrollsInside(el){for(var p=el.parentElement;p&&p!==document.body&&p!==document.documentElement;p=p.parentElement){var o=getComputedStyle(p).overflowY;if(o==='auto'||o==='scroll'||o==='hidden'||o==='overlay')return true;}return false;}
function scan(){t=null;var b=document.getElementById('wpadminbar');
 // Elements moved before: back to the theme's own value first, so class changes still apply.
 for(var k=0;k<seen.length;k++){if(seen[k].dataset.rpAbTop!==undefined){seen[k].style.removeProperty('top');delete seen[k].dataset.rpAbTop;}}seen=[];
 if(!b||!b.offsetHeight)return;var all=document.body.getElementsByTagName('*');
 for(var i=0;i<all.length;i++){var el=all[i];if(el===b||b.contains(el))continue;var cs=getComputedStyle(el);
  if(cs.position!=='fixed'&&cs.position!=='sticky')continue;if(cs.top==='auto'||cs.display==='none')continue;var top=parseFloat(cs.top);
  // Only what is pinned at the very top: not hidden-above headers (negative top) or lower bars.
  if(!(top>=0&&top<H))continue;if(cs.position==='fixed'&&el.getBoundingClientRect().top>=H)continue;
  if(cs.position==='sticky'&&scrollsInside(el))continue;if(el.style.top)continue;
  el.dataset.rpAbTop='1';el.style.setProperty('top',(top+H)+'px');seen.push(el);}}
function later(){if(!t)t=setTimeout(scan,300);}
if(document.readyState==='loading')document.addEventListener('DOMContentLoaded',scan);else scan();
addEventListener('load',later);addEventListener('resize',later);
new MutationObserver(function(m){for(var i=0;i<m.length;i++){var n=m[i].target;if(n.dataset&&n.dataset.rpAbTop!==undefined&&m[i].attributeName==='style')continue;later();return;}}).observe(document.documentElement,{subtree:true,childList:true,attributes:true,attributeFilter:['class']});})();</script>"#;

/// Run the template hierarchy and render the page.
pub fn render(app: &App, req: &Req, r: &Resolved) -> Result<(u16, String), String> {
    let _lang = crate::i18n::scope(crate::i18n::site_locale(app));
    // What plugins see while the page's content is prepared (filled in fully before the template).
    set_query(json!({"url": app.home_url(&req.path), "paged": r.paged, "vars": crate::rewrite::vars()}));
    let mut status = 200;
    let mut c = serde_json::Map::new();
    let mut candidates: Vec<String> = Vec::new();
    let mut body_class: Vec<String> = Vec::new();
    let mut title_parts: Vec<String> = Vec::new();
    let mut is =
        json!({"home": false, "front_page": false, "single": false, "page": false, "singular": false, "archive": false, "search": false, "404": false, "paged": r.paged > 1, "preview": false});
    let mut current_url = app.home_url(&req.path);
    let mut edit: Option<(i64, String)> = None;
    let mut show_sidebar = true;
    let mut forced: Option<String> = None;

    match &r.view {
        View::FrontPage(p) | View::Single(p) => {
            let pt = app.post_type(&p.post_type);
            let card = post_card(app, p, true);
            current_url = app.permalink(p);
            is["singular"] = json!(true);
            if matches!(r.view, View::FrontPage(_)) {
                is["front_page"] = json!(true);
                candidates.push("front-page".into());
                body_class.push("home".into());
            }
            let tpl = app.post_meta(p.id, "_wp_page_template");
            // The core canvas or a plugin's declared template for this type: used as is.
            forced = crate::themes::chosen_template(app, &p.post_type, &tpl);
            if p.post_type == "page" {
                is["page"] = json!(true);
                // A theme template name, never a path (the meta is editable by anyone who can edit the page).
                if forced.is_none() && !tpl.is_empty() && tpl != "default" && !tpl.contains("..") && !tpl.starts_with('/') && !tpl.contains(['\\', '\0', ':']) {
                    candidates.push(tpl.trim_end_matches(".html").to_string());
                }
                candidates.extend([format!("page-{}", p.name), format!("page-{}", p.id), "page".into()]);
                body_class.extend(["page".into(), format!("page-id-{}", p.id)]);
                show_sidebar = false;
            } else {
                is["single"] = json!(true);
                if p.post_type == "attachment" {
                    candidates.push("attachment".into());
                }
                candidates.extend([format!("single-{}-{}", p.post_type, p.name), format!("single-{}", p.post_type), "single".into()]);
                body_class.extend(["single".into(), format!("single-{}", p.post_type), format!("postid-{}", p.id)]);
            }
            candidates.extend(["singular".into(), "index".into()]);
            if !matches!(r.view, View::FrontPage(_)) {
                title_parts.push(util::strip_tags(&app.the_title(p)));
            }
            edit = Some((p.id, pt.as_ref().map(|x| x.singular.clone()).unwrap_or_else(|| "Post".into())));
            let mut one = [card];
            add_post_data(app, &mut one, "single");
            let [card] = one;
            c.insert("post".into(), card);
            if p.post_type == "post" {
                c.insert("post_nav".into(), post_nav(app, p));
            }
            if pt.map(|x| x.supports.iter().any(|s| s == "comments")).unwrap_or(false) && (app.comments_open(p) || p.comment_count > 0) && p.password.is_empty() {
                let mut cc = comments_ctx(app, req, p);
                // Fields plugins add to the comment form (captcha, consent…): {{ comments.form_extra|safe }}.
                cc["form_extra"] = json!(hooks::do_action(app, "comment_form", &[json!(p.id)]));
                c.insert("comments".into(), cc);
            }
            hooks::do_action(app, "the_post", &[json!(p.id)]);
        }
        View::NotFound => {
            status = 404;
            is["404"] = json!(true);
            candidates.extend(["404".into(), "index".into()]);
            body_class.push("error404".into());
            title_parts.push("Page not found".into());
            c.insert("posts".into(), json!([]));
        }
        _ => {
            let (q, archive_title, base) = listing_query(app, req, r);
            // pre_get_posts: plugins may change the main query (post types, per page, order…).
            let q = if app.hooks.has("pre_get_posts") {
                let v = hooks::apply_filters(app, "pre_get_posts", serde_json::to_value(&q).unwrap_or_default(), &[json!(view_name(&r.view))]);
                serde_json::from_value::<crate::posts::PostQuery>(v)
                    .ok()
                    .map(|mut nq| {
                        nq.per_page = nq.per_page.clamp(1, 200); // a plugin can't make one page unbounded
                        nq
                    })
                    .unwrap_or(q)
            } else {
                q
            };
            let (posts, total) = app.query_posts(&q);
            let per = q.per_page.max(1);
            let pages = (total + per - 1) / per;
            if r.paged > 1 && posts.is_empty() {
                status = 404;
            }
            current_url = base.clone();
            let mut cards: Vec<Value> = posts.iter().map(|p| post_card(app, p, false)).collect();
            add_post_data(app, &mut cards, "list");
            c.insert("posts".into(), json!(cards));
            c.insert("found".into(), json!(total));
            c.insert(
                "pagination".into(),
                json!({"current": r.paged, "total": pages,
                    "prev": if r.paged > 1 { json!(paged_url(app, &base, r.paged - 1)) } else { Value::Null },
                    "next": if r.paged < pages { json!(paged_url(app, &base, r.paged + 1)) } else { Value::Null }}),
            );
            match &r.view {
                View::Home | View::PostsPage(_) => {
                    is["home"] = json!(true);
                    if matches!(r.view, View::Home) {
                        is["front_page"] = json!(true);
                        candidates.push("front-page".into());
                    } else {
                        title_parts.push(util::strip_tags(&archive_title));
                    }
                    candidates.extend(["home".into(), "index".into()]);
                    body_class.extend(["home".into(), "blog".into()]);
                }
                View::Search(s) => {
                    is["search"] = json!(true);
                    candidates.extend(["search".into(), "index".into()]);
                    body_class.push("search".into());
                    c.insert("search_query".into(), json!(s));
                    title_parts.push(format!("Search Results for “{s}”"));
                }
                other => {
                    is["archive"] = json!(true);
                    // What the archive is about, as data (issue #6): the term, author, type or date.
                    let name = archive_title.split_once("<span>").map(|(_, n)| n.trim_end_matches("</span>")).unwrap_or(&archive_title);
                    let mut about = json!({"name": util::decode_entities(&util::strip_tags(name)), "link": base.clone(), "kind": match other { View::Term(_) => "term", View::Author(_) => "author", View::Date(..) => "date", View::TypeArchive(_) => "post_type", _ => "archive" }, "term": null, "taxonomy": null, "post_type": null, "author": null});
                    match other {
                        View::Term(t) => {
                            let tax = app.taxonomy(&t.taxonomy);
                            about["term"] = json!({"id": t.term_id, "name": t.name, "slug": t.slug, "taxonomy": t.taxonomy, "parent": t.parent, "count": t.count, "description": t.description, "link": app.term_link(t)});
                            about["taxonomy"] = json!({"name": t.taxonomy, "label": tax.as_ref().map(|x| x.label.clone()).unwrap_or_default(), "singular": tax.as_ref().map(|x| x.singular.clone()).unwrap_or_default(), "hierarchical": tax.as_ref().is_some_and(|x| x.hierarchical)});
                            about["post_type"] = json!(q.post_type.first());
                        }
                        View::Author(u) => {
                            about["author"] = json!({"id": u.id, "name": u.display_name, "slug": u.nicename, "link": app.author_url(u)});
                        }
                        View::TypeArchive(pt) => {
                            about["post_type"] = json!(pt);
                        }
                        _ => {}
                    }
                    match other {
                        View::Term(t) => {
                            let kind = match t.taxonomy.as_str() {
                                "category" => "category".to_string(),
                                "post_tag" => "tag".to_string(),
                                _ => "taxonomy".to_string(),
                            };
                            if kind == "taxonomy" {
                                candidates.extend([format!("taxonomy-{}-{}", t.taxonomy, t.slug), format!("taxonomy-{}", t.taxonomy), "taxonomy".into()]);
                            } else {
                                candidates.extend([format!("{kind}-{}", t.slug), format!("{kind}-{}", t.term_id), kind.clone()]);
                            }
                            body_class.extend(["archive".into(), kind, format!("term-{}", t.slug)]);
                            if !t.description.is_empty() {
                                c.insert("archive_description".into(), json!(util::wpautop(&t.description)));
                            }
                        }
                        View::Author(u) => {
                            candidates.extend([format!("author-{}", u.nicename), format!("author-{}", u.id), "author".into()]);
                            body_class.extend(["archive".into(), "author".into()]);
                        }
                        View::Date(..) => {
                            candidates.push("date".into());
                            body_class.extend(["archive".into(), "date".into()]);
                        }
                        View::TypeArchive(pt) => {
                            candidates.push(format!("archive-{pt}"));
                            body_class.extend(["archive".into(), format!("post-type-archive-{pt}")]);
                        }
                        _ => {}
                    }
                    candidates.extend(["archive".into(), "index".into()]);
                    title_parts.push(util::strip_tags(&archive_title));
                    let description = c.get("archive_description").cloned().unwrap_or(Value::Null);
                    about["title"] = json!(archive_title);
                    about["description"] = description;
                    c.insert("archive".into(), about);
                }
            }
        }
    }
    if r.paged > 1 {
        title_parts.push(format!("Page {}", r.paged));
        body_class.push("paged".into());
    }
    // Inside the Theme Options preview the page is shown as visitors see it: no toolbar.
    let framed = (req.method == "POST" && req.post.str("rp_customize") == "1") || req.param("rp_frame") == "1";
    // Not a visit (the block editor's canvas, Theme Options, a signed-in preview): analytics and
    // view counters skip it (is_preview() in PHP).
    is["preview"] = json!(framed || EDITOR_SHELL.with(|c| c.get()) != 0 || (req.param("preview") == "true" && current_user_id() > 0));
    if current_user_id() > 0 && !ctx().export {
        body_class.push("logged-in".into());
        if !framed {
            body_class.push("admin-bar".into());
        }
    }
    title_parts.push(app.blogname());
    if is["front_page"] == json!(true) && !app.opt("blogdescription").is_empty() {
        title_parts.push(app.opt("blogdescription"));
    }

    let locale = crate::i18n::site_locale(app);
    c.insert("is_rtl".into(), json!(crate::i18n::is_rtl(&locale)));
    c.insert("site".into(), crate::themes::site_globals(app, &locale));
    // What plugins see as `context.query` while this page renders (SEO, analytics…).
    let post = c.get("post").cloned().unwrap_or(Value::Null);
    let template = match forced {
        Some(t) => t,
        None => crate::themes::locate(app, &candidates).ok_or("The active theme has no index template.")?,
    };
    set_query(json!({
        "url": current_url,
        "is": is.clone(),
        "title": Value::Null,
        "template": template,
        "status": status,
        "post": if post.is_null() { Value::Null } else { json!({"id": post["id"], "type": post["type"], "slug": post["slug"], "title": post["title"], "url": post["url"], "excerpt": post["excerpt"], "date": post["date_iso"], "modified": post["modified"], "author": post["author"], "categories": post["categories"], "tags": post["tags"], "featured_image": post["featured_image"]}) },
        "archive": c.get("archive").cloned().unwrap_or(Value::Null),
        "search": c.get("search_query").cloned().unwrap_or(Value::Null),
        "paged": r.paged,
        // The plugins' query variables of this request (get_query_var).
        "vars": crate::rewrite::vars(),
    }));
    // template_include sees the finished query (and the plugins' query variables).
    let chosen = hooks::filter_str(app, "template_include", &template, &[]);
    let template = if chosen == template || crate::themes::template_exists(app, &chosen) {
        chosen
    } else {
        crate::logs::warning("themes", &format!("template_include chose “{chosen}”, which doesn't exist; using {template}"));
        template
    };
    QUERY.with(|qr| {
        if let Some(o) = qr.borrow_mut().as_object_mut() {
            o.insert("template".into(), json!(template));
        }
    });
    // pre_get_document_title short-circuits; document_title filters the built title.
    let pre = hooks::filter_str(app, "pre_get_document_title", "", &[]);
    let page_title = if pre.trim().is_empty() { hooks::filter_str(app, "document_title", &title_parts.join(" – "), &[]) } else { pre };
    c.insert("page_title".into(), json!(page_title));
    c.insert("stylesheet_url".into(), json!(crate::themes::asset_url(app, "style.css")));
    // What plugin templates extend: {% extends layout %}{% block main %}…{% endblock %}.
    c.insert("layout".into(), json!(crate::themes::layout(app)));
    c.insert("theme_url".into(), json!(crate::themes::asset_url(app, "")));
    c.insert("theme_uri".into(), json!(crate::themes::asset_url(app, "").trim_end_matches('/')));
    // Tailwind themes: rebuild the compiled CSS if a template changed, then link it.
    if let Some(t) = crate::themes::active(app) {
        if crate::tailwind::input(&t.dir).is_some() {
            crate::tailwind::ensure_built(app, &t.dir);
            c.insert(
                "theme_css".into(),
                json!(format!(
                    "{}?v={}",
                    crate::themes::asset_url(app, crate::tailwind::OUTPUT),
                    std::fs::metadata(t.dir.join(crate::tailwind::OUTPUT)).and_then(|m| m.modified()).ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
                )),
            );
        }
    }
    c.entry("theme_css").or_insert_with(|| json!(crate::themes::asset_url(app, "style.css")));
    // Theme options (theme-options.json): `options.*` in templates, colours as CSS variables.
    let mut options_css = String::new();
    if let Some(t) = crate::themes::active(app) {
        let dir = if crate::theme_options::schema(&t.dir).is_some() || t.template.is_empty() { t.dir.clone() } else { app.cfg.themes_dir().join(&t.template) };
        // The customizer's live preview posts unsaved values; only the administrator sees them.
        let overrides = (req.method == "POST"
            && req.post.str("rp_customize") == "1"
            && current_user_id() > 0
            && app.current_user_can("manage_options")
            && app.verify_nonce(&req.post.str("_wpnonce"), "theme-options", current_user_id(), &crate::app::session_token()))
        .then(|| crate::theme_options::schema(&dir).map(|s| crate::theme_options::from_form(app, &s, &req.post)))
        .flatten();
        let (opts, css) = crate::theme_options::context_with(app, &dir, &t.slug, overrides);
        c.insert("options".into(), opts);
        options_css = css;
    }
    c.insert("theme_options_css".into(), json!(options_css));
    // Converted WordPress themes use query loops and widgets anywhere in their templates.
    if crate::themes::active(app).is_some_and(|t| !t.converted.is_empty()) {
        let (recent, _) = app.query_posts(&PostQuery { per_page: 12, ..Default::default() });
        c.insert("latest_posts".into(), json!(recent.iter().map(|p| post_card(app, p, false)).collect::<Vec<_>>()));
        if !c.contains_key("sidebar") {
            c.insert("sidebar".into(), sidebar(app));
        }
    }
    c.insert("nav".into(), nav(app, &current_url));
    c.insert("footer_nav".into(), crate::menus::tree_for_location(app, "footer", &current_url).unwrap_or(Value::Null));
    c.insert("is".into(), is);
    // A plugin or theme may turn the sidebar on where the core wouldn't (pages): its data
    // follows the filtered value, or the template would include a sidebar without it.
    let show_sidebar = hooks::filter_bool(app, "show_sidebar", show_sidebar, &[]);
    c.insert("show_sidebar".into(), json!(show_sidebar));
    // The built-in sidebar costs several queries: only for themes whose templates use it.
    if show_sidebar {
        // Widgets chosen in Appearance › Widgets replace the built-in sidebar, which is only
        // built for themes whose templates use it.
        // An emptied widget area (or a migrated `"sidebar-1": []`) renders nothing: the theme
        // then shows its own sidebar, as WordPress themes do when dynamic_sidebar() is false.
        let widgets = if crate::widgets::is_configured(app, "sidebar-1") { crate::widgets::render(app, "sidebar-1") } else { String::new() };
        if !widgets.trim().is_empty() {
            c.insert("sidebar_html".into(), json!(widgets));
        } else if !c.contains_key("sidebar") && crate::themes::templates_mention(app, "sidebar") {
            c.insert("sidebar".into(), sidebar(app));
        }
    }
    // Never undefined: a template reading `sidebar.*` where it wasn't built gets nothing, not a 500.
    c.entry("sidebar").or_insert(json!({}));
    c.entry("search_query").or_insert(json!(""));
    c.insert("body_class".into(), json!(hooks::filter_str(app, "body_class", &body_class.join(" "), &[])));
    c.insert("admin_bar".into(), json!(if framed { String::new() } else { admin_bar(app, edit.as_ref().map(|(i, l)| (*i, l.as_str()))) }));
    c.insert("year".into(), json!(chrono::Utc::now().format("%Y").to_string()));
    c.insert("generator".into(), json!(format!("{PRODUCT} {VERSION}")));
    // Actions that print markup run last, so plugins see the finished query.
    let final_title = c.get("page_title").cloned().unwrap_or(Value::Null);
    QUERY.with(|q| {
        if let Some(o) = q.borrow_mut().as_object_mut() {
            o.insert("title".into(), final_title);
        }
    });
    let head = hooks::do_action(app, "wp_head", &[]);
    // A theme's rtl.css (as in WordPress) follows its styles on right-to-left sites.
    let head = match crate::themes::active(app).filter(|t| {
        crate::i18n::is_rtl(&crate::i18n::site_locale(app)) && (t.dir.join("rtl.css").is_file() || (!t.template.is_empty() && app.cfg.themes_dir().join(&t.template).join("rtl.css").is_file()))
    }) {
        Some(_) => format!("{head}<link rel=\"stylesheet\" id=\"theme-rtl\" href=\"{}\">\n", util::esc_attr(&crate::themes::asset_url(app, "rtl.css"))),
        None => head,
    };
    let head = if options_css.is_empty() { head } else { format!("<style id=\"rp-theme-options\">{options_css}</style>\n{head}") };
    let head = format!("{}{head}{}", crate::pwa::head(app), crate::speculation::head(app, req));
    // JavaScript errors on the site's pages go to Tools › Logs (Settings › General can turn this off).
    let head = if app.opt_json("rp_browser_logs").as_bool().unwrap_or(true) && !crate::app::ctx().export { format!("{}{head}", crate::logs::browser_script(false)) } else { head };
    c.insert("wp_head".into(), json!(head));
    c.insert("wp_body_open".into(), json!(hooks::do_action(app, "wp_body_open", &[])));
    c.insert("wp_footer".into(), json!(hooks::do_action(app, "wp_footer", &[])));
    // A header or footer builder's markup: themes print `parts.header` / `parts.footer` in place
    // of their own (one call for both; nothing when no plugin hooks it).
    let parts = if app.hooks.has("rp_template_parts") { hooks::apply_filters(app, "rp_template_parts", json!({}), &[json!(template)]) } else { json!({}) };
    let parts: serde_json::Map<String, Value> =
        ["header", "footer"].iter().filter_map(|k| parts.get(*k).and_then(|v| v.as_str()).filter(|v| !v.trim().is_empty()).map(|v| (k.to_string(), json!(v)))).collect();
    c.insert("parts".into(), Value::Object(parts));
    let ctx_value = hooks::apply_filters(app, "template_context", Value::Object(c), &[json!(template)]);
    let html = crate::themes::render(app, &template, &ctx_value)?;
    Ok((status, html))
}

fn post_nav(app: &App, p: &Post) -> Value {
    let one = |cmp: &str, order: &str| -> Value {
        let id = app.db.query_i64(
            &format!(
                "SELECT ID FROM {{posts}} WHERE post_type='post' AND post_status='publish' AND (post_date {cmp} ?1 OR (post_date = ?1 AND ID {cmp} ?2)) ORDER BY post_date {order}, ID {order} LIMIT 1"
            ),
            &crate::db::params![p.date, p.id],
        );
        app.get_post(id).map(|x| json!({"title": app.the_title(&x), "url": app.permalink(&x)})).unwrap_or(Value::Null)
    };
    json!({"prev": one("<", "DESC"), "next": one(">", "ASC")})
}

fn comments_ctx(app: &App, req: &Req, p: &Post) -> Value {
    let (mut list, _) = app.query_comments(&CommentQuery { post_id: Some(p.id), status: "approve".into(), order: "ASC".into(), ..Default::default() });
    // Visitors see their own comments while they wait for moderation: only the ones this browser
    // sent (their ids, signed in a cookie set on submit). Not by email: anyone can type anyone's.
    let held: Vec<crate::comments::Comment> = held_ids(app, req).into_iter().filter_map(|id| app.get_comment(id)).filter(|c| c.post_id == p.id && c.approved == "0").collect();
    if !held.is_empty() {
        list.extend(held);
        list.sort_by(|a, b| a.date_gmt.cmp(&b.date_gmt).then(a.id.cmp(&b.id)));
    }
    let threaded = app.opt_bool("thread_comments");
    let max_depth = if threaded { app.opt_i64("thread_comments_depth", 5) } else { 1 };
    // Order as a thread: children right after their parent.
    let mut ordered: Vec<(i64, &crate::comments::Comment)> = Vec::new();
    // Threads in order, without recursion and in linear time (a very deep or long thread can't
    // exhaust the stack or the CPU): children by parent, then a depth-first walk with a stack.
    let max = max_depth.max(1);
    let mut children: std::collections::HashMap<i64, Vec<&crate::comments::Comment>> = std::collections::HashMap::new();
    for c in &list {
        children.entry(c.parent).or_default().push(c);
    }
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<(i64, &crate::comments::Comment)> = children.get(&0).map(|v| v.iter().rev().map(|c| (0, *c)).collect()).unwrap_or_default();
    while let Some((depth, c)) = stack.pop() {
        if !seen.insert(c.id) {
            continue;
        }
        ordered.push((depth.min(max - 1), c));
        if let Some(kids) = children.get(&c.id) {
            stack.extend(kids.iter().rev().map(|k| (depth + 1, *k)));
        }
    }
    // Replies whose parent isn't shown (held, deleted) go at the top level.
    for c in &list {
        if !seen.contains(&c.id) {
            ordered.push((0, c));
        }
    }
    let uid = current_user_id();
    let user = app.get_user(uid);
    let reply_to = req.get.i64("replytocom");
    json!({
        "count": list.iter().filter(|c| c.approved == "1").count(),
        "open": app.comments_open(p),
        "max_depth": max_depth,
        "list": ordered.iter().map(|(depth, c)| json!({
            "id": c.id,
            "depth": if threaded { *depth } else { 0 },
            "author": c.author,
            // Only web links (imported or edited comments could hold javascript: or data: URLs).
            "author_url": if c.author_url.starts_with("http://") || c.author_url.starts_with("https://") { c.author_url.as_str() } else { "" },
            "avatar": app.avatar(&c.author_email, &c.author, 40),
            "date": util::parse_mysql(&c.date).map(|d| format!("{} at {}", util::php_date(&app.opt("date_format"), &d), util::php_date(&app.opt("time_format"), &d))).unwrap_or_default(),
            "date_iso": util::rest_date(&c.date),
            // Safe HTML: cleaned here too, not only when saved (imported and edited comments skip that).
            "content": util::kses(&app.comment_text(c)),
            "pending": c.approved == "0",
        })).collect::<Vec<_>>(),
        "action": app.site_url("/rp-comments"),
        "user_name": user.as_ref().map(|u| u.display_name.clone()),
        "logout_url": crate::login::logout_url(app),
        "login_url": app.site_url(&format!("/rp-login?redirect_to={}", util::url_encode(&app.permalink(p)))),
        "must_log_in": uid == 0 && app.opt_bool("comment_registration"),
        "require_name_email": app.opt_bool("require_name_email"),
        "reply_to": if reply_to > 0 { app.get_comment(reply_to).map(|c| json!(c.author)).unwrap_or(Value::Null) } else { Value::Null },
        "reply_to_id": reply_to.max(0),
    })
}

/// The cookie naming the comments this browser sent (`id.id.id~signature`).
const HELD_COOKIE: &str = "rp_commenter_held";
/// How many of a browser's latest comments it can see while they are held.
const HELD_MAX: usize = 20;

fn held_cookie(app: &App, ids: &[i64]) -> String {
    let list = ids[ids.len().saturating_sub(HELD_MAX)..].iter().map(i64::to_string).collect::<Vec<_>>().join(".");
    format!("{list}~{}", util::hmac_hex(&app.cfg.secret_key, &format!("comment_held|{list}")))
}

/// The comment ids in this browser's signed cookie (none if missing or not signed by us).
fn held_ids(app: &App, req: &Req) -> Vec<i64> {
    let Some(raw) = req.cookie(HELD_COOKIE) else { return Vec::new() };
    let Some((list, sig)) = raw.split_once('~') else { return Vec::new() };
    if list.is_empty() || !util::ct_eq(sig.as_bytes(), util::hmac_hex(&app.cfg.secret_key, &format!("comment_held|{list}")).as_bytes()) {
        return Vec::new();
    }
    list.split('.').filter_map(|s| s.parse().ok()).take(HELD_MAX).collect()
}

/// /rp-comments: comment form submissions
fn post_comment(app: &App, req: &Req) -> Resp {
    if !req.is_post() {
        return Resp::text(405, "Method not allowed").header("Allow", "POST");
    }
    if !crate::csrf::site_exempt(app, "/rp-comments") && !crate::csrf::check_req(app, req) {
        return crate::csrf::rejected(app, false);
    }
    let p = &req.post;
    let c = NewComment {
        post_id: p.i64("comment_post_ID"),
        author: p.str("author"),
        email: p.str("email"),
        url: p.str("url"),
        content: p.str("comment"),
        parent: p.i64("comment_parent"),
        ip: req.remote.clone(),
        agent: req.user_agent(),
        comment_type: String::new(),
        meta: Vec::new(),
        fields: json!(p
            .0
            .iter()
            .filter(|(k, _)| !["comment_post_ID", "author", "email", "url", "comment", "comment_parent"].contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect::<serde_json::Map<_, _>>()),
        trusted_context: false,
    };
    let email = c.email.clone();
    let author = c.author.clone();
    match app.submit_comment(c) {
        Ok(id) => {
            let link = app.get_comment(id).map(|c| app.comment_link(&c)).unwrap_or_else(|| app.home_url("/"));
            // 303: the standard answer to a form post (Turbo and fetch read it as "now GET this").
            let mut r = Resp::redirect(&link).with_status(303);
            if current_user_id() == 0 {
                // Remember the commenter (the "comment cookies" WordPress sets).
                r = r
                    .cookie(&format!("rp_commenter_email={}; Path=/; Max-Age=31536000; SameSite=Lax", util::url_encode(&email)))
                    .cookie(&format!("rp_commenter={}; Path=/; Max-Age=31536000; SameSite=Lax", util::url_encode(&author)));
                let mut ids = held_ids(app, req);
                ids.retain(|i| *i != id);
                ids.push(id);
                r = r.cookie(&format!("{HELD_COOKIE}={}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax", held_cookie(app, &ids)));
                // The old email-wide signature (it showed every held comment with that email).
                r = r.cookie("rp_commenter_sig=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax");
            }
            r
        }
        Err(e) => crate::login::die(app, "Comment Submission Failure", &format!("<p>{e}</p><p><a href=\"javascript:history.back()\">« Back</a></p>"), 400),
    }
}

fn robots(app: &App) -> Resp {
    let out = crate::seo::robots_txt(app);
    Resp::new(200, "text/plain; charset=UTF-8", hooks::filter_str(app, "robots_txt", &out, &[]))
}

fn markdown_resp(text: Option<String>) -> Resp {
    match text {
        Some(t) => Resp::new(200, "text/markdown; charset=UTF-8", t.into_bytes()).header("X-Robots-Tag", "noindex"),
        None => Resp::new(404, "text/plain; charset=UTF-8", b"Not found".to_vec()),
    }
}

/// `/about.md`: the page at `/about/` as Markdown, for AI agents (llms.txt links here).
fn markdown_page(app: &App, req: &Req) -> Option<Resp> {
    let stem = req.path.strip_suffix(".md")?;
    if stem.is_empty() || stem == "/" || stem.starts_with("/rp-") || stem.starts_with("/wp-") {
        return None;
    }
    let mut r = req.clone();
    r.path = format!("{stem}/");
    let Resolved { view: View::Single(p), .. } = resolve(app, &r) else { return None };
    // As for the page itself: plugins see the request and may redirect (login, paywall, maintenance).
    hooks::do_action(app, "wp", &[json!("single"), json!(r.path)]);
    hooks::do_action(app, "template_redirect", &[]);
    let ok = crate::seo::markdown_allowed(app, &p);
    Some(markdown_resp(ok.then(|| crate::seo::markdown_of(app, &p))))
}

/// The kind of listing, for hooks (home, category, tag, taxonomy, author, date, search, archive…).
fn view_name(v: &View) -> &'static str {
    match v {
        View::Single(_) => "single",
        View::Author(_) => "author",
        View::Date(..) => "date",
        View::Search(_) => "search",
        View::NotFound => "404",
        _ => "archive",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::posts::PostInput;
    use std::collections::HashMap;

    fn get(app: &App, path: &str, cookie: &str) -> Resp {
        let mut h = HashMap::new();
        if !cookie.is_empty() {
            h.insert("cookie".to_string(), cookie.to_string());
        }
        handle(app, &Req::new("GET", path, h, Vec::new(), "198.51.100.7"))
    }

    /// A filter turning the sidebar on for a page (the core leaves it off there) gets the
    /// sidebar's data too, instead of a template error (#40).
    #[test]
    fn sidebar_turned_on_for_a_page_renders() {
        let app = crate::testsite::site("fe-page-sidebar");
        crate::app::set_current_user(1);
        app.save_post(PostInput { title: Some("Recent one".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        let page = app.save_post(PostInput { post_type: Some("page".into()), title: Some("About".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        crate::app::set_current_user(0);
        app.hooks.add_native("show_sidebar", 10, "t", |_, _| serde_json::json!(true));
        let r = get(&app, &app.permalink(&app.get_post(page).unwrap()).replace(&app.home_url("/"), "/"), "");
        let body = String::from_utf8_lossy(&r.body).to_string();
        assert_eq!(r.status, 200, "{body}");
        assert!(body.contains("has-sidebar") && body.contains("Recent one"), "{body}");
    }

    /// An emptied widget area doesn't break the theme's sidebar (it shows its own).
    #[test]
    fn empty_widget_sidebar_renders() {
        let app = crate::testsite::site("fe-empty-widgets");
        crate::app::set_current_user(1);
        let id = app.save_post(PostInput { title: Some("Hello there".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        crate::widgets::save(&app, "sidebar-1", &[]);
        crate::app::set_current_user(0);
        let r = get(&app, &app.permalink(&app.get_post(id).unwrap()).replace(&app.home_url("/"), "/"), "");
        let body = String::from_utf8_lossy(&r.body).to_string();
        assert_eq!(r.status, 200, "{body}");
        assert!(body.contains("has-sidebar") && body.contains("Hello there"));
    }

    /// The kept monthly list follows every change: a new post, a trashed one, a new date.
    #[test]
    fn monthly_archives_follow_changes() {
        let app = crate::testsite::site("fe-months");
        crate::app::set_current_user(1);
        let post = |date: &str| app.save_post(PostInput { title: Some("M".into()), status: Some("publish".into()), date: Some(date.into()), ..Default::default() }).unwrap();
        let a = post("2021-03-04 10:00:00");
        post("2021-03-20 10:00:00");
        let month = |m: &str| monthly_archives(&app).into_iter().find(|(k, _)| k == m).map(|(_, n)| n);
        assert_eq!(month("2021-03"), Some(2));
        assert_eq!(monthly_archives(&app), monthly_archives(&app), "kept between calls");
        let b = post("2019-07-01 10:00:00");
        assert_eq!(month("2019-07"), Some(1), "a new post shows at once");
        app.trash_post(a);
        assert_eq!(month("2021-03"), Some(1), "a trashed post is gone at once");
        app.save_post(PostInput { id: b, date: Some("2018-01-01 10:00:00".into()), ..Default::default() }).unwrap();
        assert_eq!((month("2019-07"), month("2018-01")), (None, Some(1)), "a new date moves it");
        // The sidebar and the Archives block use the same list.
        assert!(text_of(&get(&app, "/", "")).contains("March 2021"));
    }

    /// Page builders: the core's blank canvas and a plugin's declared template are chosen per
    /// post; anything else in `_wp_page_template` is ignored; a header/footer plugin replaces the
    /// theme's header and footer through `rp_template_parts`, and wp_footer still prints.
    #[test]
    fn canvas_plugin_templates_and_template_parts() {
        let app = crate::testsite::site("fe-builder");
        crate::app::set_current_user(0);
        let dir = app.cfg.content_path().join("plugins/zz-pb/templates");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("landing.html"), "{% extends \"rp/canvas.html\" %}{% block main %}<div class=\"zz-landing\">{{ post.content|safe }}</div>{% endblock %}").unwrap();
        std::fs::write(dir.join("secret.html"), "SECRET-TEMPLATE").unwrap();
        app.update_option("active_plugins", r#"["zz-pb"]"#);
        app.registry.write().page_templates.push(crate::app::PageTemplate {
            file: "landing.html".into(),
            label: "Landing".into(),
            post_types: vec!["page".into(), "post".into()],
            source: "zz-pb".into(),
        });
        app.hooks.add_native("wp_footer", 10, "t", |_, _| Value::String("<!--zz-footer-hook-->".into()));
        let mk = |ty: &str, tpl: &str| {
            let id = app
                .save_post(PostInput { post_type: Some(ty.into()), title: Some("Builder".into()), content: Some("<p>Built body</p>".into()), status: Some("publish".into()), ..Default::default() })
                .unwrap();
            if !tpl.is_empty() {
                app.set_post_meta(id, "_wp_page_template", tpl);
            }
            text_of(&get(&app, &format!("/?p={id}&post_type={ty}"), ""))
        };
        let normal = mk("page", "");
        assert!(normal.contains("site-header") && normal.contains("Built body") && normal.contains("zz-footer-hook"));
        let canvas = mk("page", "rp/canvas.html");
        assert!(canvas.contains("Built body") && canvas.contains("rp-canvas") && canvas.contains("zz-footer-hook"), "{canvas}");
        assert!(!canvas.contains("site-header") && !canvas.contains("site-footer"));
        for ty in ["page", "post"] {
            let landing = mk(ty, "plugins/zz-pb/templates/landing.html");
            assert!(landing.contains("<div class=\"zz-landing\"><p>Built body</p>") && !landing.contains("site-header"), "{ty}: {landing}");
        }
        // Undeclared files, other paths, and declared templates for other types are ignored.
        for bad in ["plugins/zz-pb/templates/secret.html", "plugins/zz-pb/templates/../templates/landing.html", "rp/layout.html", "/etc/passwd"] {
            let html = mk("page", bad);
            assert!(!html.contains("SECRET-TEMPLATE") && html.contains("site-header"), "{bad}");
        }
        app.registry.write().page_templates[0].post_types = vec!["page".into()];
        assert!(mk("post", "plugins/zz-pb/templates/landing.html").contains("site-header"));
        // The editor offers the declared template and the canvas.
        let choices = crate::themes::page_templates(&app, "page");
        assert!(choices.iter().any(|(v, l)| v == "plugins/zz-pb/templates/landing.html" && l == "Landing"));
        assert!(choices.iter().any(|(v, _)| v == "rp/canvas.html"));
        assert!(!crate::themes::page_templates(&app, "post").iter().any(|(v, _)| v.starts_with("plugins/")));
        // A header and footer builder.
        app.hooks.add_native(
            "rp_template_parts",
            10,
            "t",
            |_, _| serde_json::json!({"header": "<header class=\"zz-hdr\">H</header>", "footer": "<footer class=\"zz-ftr\">F</footer>", "sidebar": "<x>"}),
        );
        let built = mk("page", "");
        assert!(built.contains("zz-hdr") && built.contains("zz-ftr") && built.contains("Built body") && built.contains("zz-footer-hook"));
        assert!(!built.contains("class=\"site-header") && !built.contains("class=\"site-footer"));
    }

    fn text_of(r: &Resp) -> String {
        String::from_utf8_lossy(&r.body).to_string()
    }

    #[test]
    fn media_of_unpublished_posts_hidden() {
        let app = crate::testsite::site("fe-media");
        crate::app::set_current_user(0);
        let post = |status: &str| app.save_post(PostInput { title: Some(format!("P {status}")), status: Some(status.into()), ..Default::default() }).unwrap();
        let media = |parent: i64| {
            app.save_post(PostInput {
                post_type: Some("attachment".into()),
                title: Some("m".into()),
                status: Some("inherit".into()),
                parent: Some(parent),
                mime_type: Some("image/png".into()),
                ..Default::default()
            })
            .unwrap()
        };
        let (draft, private, public) = (post("draft"), post("private"), post("publish"));
        for parent in [draft, private] {
            let m = media(parent);
            assert!(!visible(&app, &app.get_post(m).unwrap()));
            assert_eq!(get(&app, &format!("/?attachment_id={m}"), "").status, 404);
        }
        let m = media(public);
        assert!(visible(&app, &app.get_post(m).unwrap()));
        assert_eq!(get(&app, &format!("/?attachment_id={m}"), "").status, 200);
    }

    #[test]
    fn hidden_types_loops_authors_and_comment_limits() {
        let app = crate::testsite::site("fe-wpsurface");
        crate::app::set_current_user(0);
        // A plugin type that isn't public: no public page, archive or REST list for visitors.
        let pt: crate::app::PostType = serde_json::from_value(serde_json::json!({"name": "zz_order", "label": "Orders", "public": false, "rest_base": "zz_order"})).unwrap();
        app.registry.write().post_types.push(pt);
        let order = app.save_post(PostInput { post_type: Some("zz_order".into()), title: Some("Order 1".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        assert_eq!(get(&app, &format!("/?p={order}"), "").status, 404);
        assert!(!visible(&app, &app.get_post(order).unwrap()));
        // An attachment can't be its own parent (reading it recursed until the process crashed).
        let m = app
            .save_post(PostInput { post_type: Some("attachment".into()), title: Some("m".into()), status: Some("inherit".into()), mime_type: Some("image/png".into()), ..Default::default() })
            .unwrap();
        assert!(app.save_post(PostInput { id: m, parent: Some(m), ..Default::default() }).is_err());
        // Author pages only for people with published posts.
        let quiet = crate::testsite::user(&app, "quiet", "subscriber");
        assert_eq!(get(&app, &format!("/?author={quiet}"), "").status, 404);
        // Comments: a reply's parent must be on the same post; a flood is refused.
        let a = app.save_post(PostInput { title: Some("A".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        let b = app.save_post(PostInput { title: Some("B".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        let c = |post: i64, parent: i64, text: &str, ip: &str| {
            app.submit_comment(crate::comments::NewComment { post_id: post, author: "V".into(), email: "v@example.com".into(), content: text.into(), parent, ip: ip.into(), ..Default::default() })
        };
        let first = c(a, 0, "hello", "203.0.113.50").unwrap();
        assert!(c(b, first, "reply elsewhere", "203.0.113.51").is_err());
        // The count lives in the shared cache per minute: a new minute or another test emptying
        // the cache meanwhile starts it over, so a few rounds from fresh addresses.
        let refused = (0..3).any(|round| {
            let flood: Vec<bool> = (0..8).map(|i| c(a, 0, &format!("spam {round} {i}"), &format!("203.0.113.{}", 60 + round)).is_ok()).collect();
            flood.iter().filter(|ok| **ok).count() <= 5
        });
        assert!(refused, "a flood is refused");
    }

    #[test]
    fn held_comments_only_for_the_browser_that_sent_them() {
        let app = crate::testsite::site("fe-held");
        crate::app::set_current_user(0);
        app.update_option("comment_moderation", "1");
        let p = app.save_post(PostInput { title: Some("Hello".into()), status: Some("publish".into()), comment_status: Some("open".into()), ..Default::default() }).unwrap();
        let send = |email: &str, text: &str, ip: &str, cookie: &str| {
            let body = format!("comment_post_ID={p}&author=A&email={}&comment={text}", util::url_encode(email));
            let mut h = HashMap::new();
            h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
            if !cookie.is_empty() {
                h.insert("cookie".to_string(), cookie.to_string());
                h.insert("sec-fetch-site".to_string(), "same-origin".to_string());
            }
            let r = post_comment(&app, &Req::new("POST", "/rp-comments", h, body.into_bytes(), ip));
            assert_eq!(r.status, 303, "post, then GET the page");
            let held = r.headers.iter().find_map(|(k, v)| v.strip_prefix(&format!("{HELD_COOKIE}=")).filter(|_| k == "Set-Cookie")).unwrap();
            held.split(';').next().unwrap().to_string()
        };
        let victim = send("victim@example.com", "secret+one", "203.0.113.1", "");
        let attacker = send("victim@example.com", "mine", "203.0.113.2", "");
        let pending = |cookie: &str| -> Vec<String> {
            let req = Req::new("GET", "/", [("cookie".to_string(), cookie.to_string())].into_iter().collect(), Vec::new(), "1.1.1.1");
            comments_ctx(&app, &req, &app.get_post(p).unwrap())["list"].as_array().unwrap().iter().map(|c| c["content"].as_str().unwrap().to_string()).collect()
        };
        let victim_email = "rp_commenter_email=victim%40example.com";
        // Same email, the old email signature: only the attacker's own comment.
        let a = pending(&format!("{victim_email}; {HELD_COOKIE}={attacker}; rp_commenter_sig={}", util::hmac_hex(&app.cfg.secret_key, "comment|victim@example.com")));
        assert!(a.iter().any(|c| c.contains("mine")) && !a.iter().any(|c| c.contains("secret")), "{a:?}");
        let v = pending(&format!("{HELD_COOKIE}={victim}"));
        assert!(v.iter().any(|c| c.contains("secret one")) && !v.iter().any(|c| c.contains("mine")), "{v:?}");
        // A forged list is ignored.
        let first_id = victim.split('~').next().unwrap().to_string();
        assert!(pending(&format!("{HELD_COOKIE}={first_id}~00")).is_empty());
        // The cookie keeps a browser's earlier comments.
        let both = send("x@example.com", "second", "203.0.113.3", &format!("{HELD_COOKIE}={victim}"));
        assert_eq!(pending(&format!("{HELD_COOKIE}={both}")).len(), 2);
    }

    /// The sidebar's lists, the page menu and the feeds skip totals they don't show; the recent
    /// comments list is the same: approved comments on published posts without a password only.
    #[test]
    fn widget_lists_unchanged_without_totals() {
        use crate::comments::CommentQuery;
        use crate::db::params;
        let app = crate::testsite::site("fe-nototal");
        crate::app::set_current_user(0);
        let post = |status: &str, password: &str| {
            app.save_post(PostInput { title: Some(format!("P {status}{password}")), status: Some(status.into()), password: Some(password.into()), ..Default::default() }).unwrap()
        };
        let (public, protected, draft) = (post("publish", ""), post("publish", "secret"), post("draft", ""));
        let mut expected = Vec::new();
        for (i, (pid, approved)) in [(public, "1"), (protected, "1"), (draft, "1"), (public, "0"), (public, "1"), (protected, "1"), (public, "1")].into_iter().enumerate() {
            let d = format!("2025-01-01 10:00:{i:02}");
            let id = app
                .db
                .insert(
                    "INSERT INTO {comments} (comment_post_ID, comment_author, comment_date, comment_date_gmt, comment_content, comment_approved) VALUES (?1,'A',?2,?2,'c',?3)",
                    &params![pid, d, approved],
                )
                .unwrap();
            if pid == public && approved == "1" {
                expected.push(id);
            }
        }
        expected.reverse(); // newest first
        let q = CommentQuery { status: "approve".into(), limit: 5, public_only: true, ..Default::default() };
        let (list, total) = app.query_comments(&q);
        assert_eq!(list.iter().map(|c| c.id).collect::<Vec<_>>(), expected);
        assert_eq!(total, 3);
        let (list2, total2) = app.query_comments(&CommentQuery { no_total: true, ..q });
        assert_eq!(list2.iter().map(|c| c.id).collect::<Vec<_>>(), expected);
        assert_eq!(total2, 0);
        // A visitor's search keeps the same rule.
        let (found, n) = app.query_comments(&CommentQuery { status: "approve".into(), search: Some("c".into()), public_only: true, ..Default::default() });
        assert_eq!((found.len(), n), (3, 3));
        // Moderators (not public_only) see every approved comment.
        let (_, all) = app.query_comments(&CommentQuery { status: "approve".into(), ..Default::default() });
        assert_eq!(all, 6);

        // Posts: the same list with or without the total.
        for i in 0..3 {
            app.save_post(PostInput { post_type: Some("page".into()), title: Some(format!("Page {i}")), status: Some("publish".into()), menu_order: Some(3 - i), ..Default::default() }).unwrap();
        }
        let pq = PostQuery { post_type: vec!["page".into()], parent: Some(0), per_page: 8, orderby: "menu_order".into(), order: "ASC".into(), ..Default::default() };
        let (a, total) = app.query_posts(&pq);
        let (b, zero) = app.query_posts(&PostQuery { no_total: true, ..pq });
        assert_eq!(a.iter().map(|p| p.id).collect::<Vec<_>>(), b.iter().map(|p| p.id).collect::<Vec<_>>());
        assert_eq!((total, zero), (3, 0));
        let titles: Vec<String> = nav(&app, "").as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap().to_string()).collect();
        assert_eq!(titles, ["Home", "Page 2", "Page 1", "Page 0"]);
        // The sidebar shows the same recent comments.
        crate::reqcache::begin();
        let side = sidebar(&app);
        crate::reqcache::end();
        assert_eq!(side["recent_comments"].as_array().unwrap().len(), 3);
    }

    /// Page views look for due scheduled posts at most once per window, across processes sharing
    /// the cache; cron always does.
    #[test]
    fn scheduled_posts_checked_once_per_window() {
        let app = crate::testsite::site("fe-due");
        crate::app::set_current_user(0);
        let due = |title: &str| {
            let id = app.save_post(PostInput { title: Some(title.into()), status: Some("publish".into()), ..Default::default() }).unwrap();
            // Scheduled for a time that has passed.
            app.db.execute("UPDATE {posts} SET post_status='future', post_date_gmt='2000-01-01 00:00:00' WHERE ID=?1", &crate::db::params![id]).unwrap();
            id
        };
        let a = due("A");
        // The first page view of a window publishes it (a fresh site: its first window).
        let window = chrono::Utc::now().timestamp().div_euclid(crate::posts::DUE_CHECK_SECS);
        get(&app, "/", "");
        assert_eq!(app.get_post(a).unwrap().status, "publish");
        let b = due("B");
        // Within the same window (unless it just ended), no second check.
        get(&app, "/", "");
        if chrono::Utc::now().timestamp().div_euclid(crate::posts::DUE_CHECK_SECS) == window {
            assert_eq!(app.get_post(b).unwrap().status, "future");
        }
        // Cron publishes whatever is due.
        crate::cron::run_due(&app);
        assert_eq!(app.get_post(b).unwrap().status, "publish");
        // The window logic itself, with fixed times.
        let w = crate::posts::DUE_CHECK_SECS;
        let site = format!("due-test-{}", crate::util::random_token(8));
        let t = 1_700_000_000 - 1_700_000_000 % w;
        assert!(crate::posts::due_check_turn(&site, t));
        assert!(!crate::posts::due_check_turn(&site, t + 1));
        assert!(crate::posts::due_check_turn(&site, t + w));
        // Another process already checked this window (its counter is set in the shared cache).
        let other = format!("due-test-{}", crate::util::random_token(8));
        let key = format!("publish-due:{}:{}", &crate::util::sha256_hex(other.as_bytes())[..16], (t + 2 * w).div_euclid(w));
        crate::cache::get().incr_ttl(&key, 1, 60);
        assert!(!crate::posts::due_check_turn(&other, t + 2 * w));
        assert!(crate::posts::due_check_turn(&other, t + 3 * w));
        // Two sites sharing one content folder (different table prefixes) each get a turn.
        let mut db = app.due_site();
        assert!(db.ends_with(&format!("|{}", app.db.prefix)), "{db}");
        db.push('x'); // the other prefix
        let (s1, s2) = (app.due_site(), db);
        assert!(crate::posts::due_check_turn(&s1, t + 5 * w));
        assert!(crate::posts::due_check_turn(&s2, t + 5 * w));
    }

    /// The REST posts list counts revisions for the whole page in one query; every item is the
    /// same as when each post counts its own (before: by loading all its revisions).
    #[test]
    fn rest_list_revision_counts_batched() {
        let app = crate::testsite::site("fe-revcount");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        crate::app::set_current_user(admin);
        let mut ids = Vec::new();
        for i in 0..4 {
            let id = app.save_post(PostInput { title: Some(format!("R {i}")), content: Some("v0".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
            for v in 0..i {
                app.save_post(PostInput { id, content: Some(format!("v{}", v + 1)), ..Default::default() }).unwrap();
            }
            ids.push(id);
        }
        crate::app::set_current_user(0);
        let counts: Vec<usize> = ids.iter().map(|id| app.revisions(*id).len()).collect();
        assert!(counts.iter().any(|n| *n > 0), "{counts:?}");
        let list_req = |n: usize| Req::new("GET", &format!("/wp-json/wp/v2/posts?per_page={n}"), HashMap::new(), Vec::new(), "198.51.100.7");
        let resp = crate::server::dispatch(&app, list_req(10));
        assert_eq!(resp.status, 200);
        let list: Value = serde_json::from_slice(&resp.body).unwrap();
        let list = list.as_array().unwrap();
        assert_eq!(list.len(), 4);
        for item in list {
            let id = item["id"].as_i64().unwrap();
            let i = ids.iter().position(|x| *x == id).unwrap();
            assert_eq!(item["_links"]["version-history"][0]["count"], serde_json::json!(counts[i]));
            // Each post on its own, outside a request (no batch, no cache): the same JSON.
            let alone = crate::rest::content::post_json(&app, &app.get_post(id).unwrap(), false, false);
            assert_eq!(item, &alone);
        }
        // Not a count per post: after the list primes them, the four counts cost no query (before:
        // two queries each). Checked in a short window, retried: a write in any other test running
        // at the same time empties every thread's request cache.
        let fewest = (0..50)
            .map(|_| {
                crate::reqcache::begin();
                app.prime_revision_counts(&ids);
                let _ = crate::db::take_stats();
                let got: Vec<i64> = ids.iter().map(|id| app.revision_count(*id)).collect();
                let n = crate::db::take_stats().0;
                crate::reqcache::end();
                assert_eq!(got, counts.iter().map(|n| *n as i64).collect::<Vec<_>>());
                n
            })
            .min()
            .unwrap();
        assert_eq!(fewest, 0, "revision counts read one by one after priming");
        assert_eq!(app.revision_count(ids[3]), counts[3] as i64);
    }
}
