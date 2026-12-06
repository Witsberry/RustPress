//! RSS 2.0 feeds (feed-rss2.php, feed-rss2-comments.php) and XML sitemaps (wp-sitemaps).

use crate::app::{App, PRODUCT, VERSION};
use crate::comments::CommentQuery;
use crate::db::params;
use crate::http::Resp;
use crate::posts::{Post, PostQuery};
use crate::terms::TermQuery;
use crate::util::{self, esc_html};

fn rfc822(mysql: &str) -> String {
    util::parse_mysql(mysql).map(|d| d.format("%a, %d %b %Y %H:%M:%S +0000").to_string()).unwrap_or_default()
}

fn cdata(s: &str) -> String {
    format!("<![CDATA[{}]]>", s.replace("]]>", "]]]]><![CDATA[>"))
}

impl App {
    /// get_feed_link(): "" for posts, "comments" for the comments feed.
    pub fn feed_link(&self, kind: &str) -> String {
        let pretty = !self.opt("permalink_structure").is_empty();
        match (kind, pretty) {
            ("comments", true) => self.home_url("/comments/feed/"),
            ("comments", false) => self.home_url("/?feed=comments-rss2"),
            (_, true) => self.home_url("/feed/"),
            (_, false) => self.home_url("/?feed=rss2"),
        }
    }
}

pub fn posts_rss(app: &App, posts: &[Post], title: &str, link: &str) -> Resp {
    let full = app.opt("rss_use_excerpt") != "1";
    let mut items = String::new();
    for p in posts {
        let author = app.get_user(p.author).map(|u| u.display_name).unwrap_or_default();
        let cats: String = app.object_terms(p.id, "category").iter().chain(app.object_terms(p.id, "post_tag").iter()).map(|t| format!("<category>{}</category>", cdata(&t.name))).collect();
        let permalink = app.permalink(p);
        let content = if full && p.password.is_empty() {
            format!("<content:encoded>{}</content:encoded>", cdata(&crate::hooks::filter_str(app, "the_content_feed", &app.the_content(p), &[])))
        } else {
            String::new()
        };
        // rss2_item: plugins add elements to each item (media:content, custom fields…).
        let content = format!("{content}{}", crate::hooks::do_action(app, "rss2_item", &[serde_json::json!(p.id)]));
        items.push_str(&format!(
            "<item><title>{}</title><link>{}</link><dc:creator>{}</dc:creator><pubDate>{}</pubDate>{cats}<guid isPermaLink=\"false\">{}</guid><description>{}</description>{content}<comments>{}#comments</comments><slash:comments>{}</slash:comments></item>\n",
            esc_html(&util::decode_entities(&util::strip_tags(&app.the_title(p)))),
            esc_html(&permalink),
            cdata(&author),
            rfc822(&p.date_gmt),
            esc_html(&p.guid),
            cdata(&app.the_excerpt(p)),
            esc_html(&permalink),
            p.comment_count
        ));
    }
    let last = posts.iter().map(|p| p.modified_gmt.clone()).max().unwrap_or_default();
    let feed_title = if title == app.blogname() { esc_html(title) } else { format!("{} &#8211; {}", esc_html(&app.blogname()), esc_html(&util::strip_tags(title))) };
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:atom=\"http://www.w3.org/2005/Atom\" xmlns:slash=\"http://purl.org/rss/1.0/modules/slash/\">\n<channel>\n<title>{feed_title}</title>\n<atom:link href=\"{self_link}\" rel=\"self\" type=\"application/rss+xml\" />\n<link>{link}</link>\n<description>{desc}</description>\n<lastBuildDate>{lb}</lastBuildDate>\n<language>en-US</language>\n<generator>{PRODUCT} {VERSION}</generator>\n{items}</channel>\n</rss>\n",
        self_link = esc_html(&app.feed_link("")),
        link = esc_html(link),
        desc = esc_html(&app.opt("blogdescription")),
        lb = rfc822(&last),
    );
    Resp::new(200, "application/rss+xml; charset=UTF-8", xml)
}

pub fn comments_rss(app: &App, post: Option<&Post>) -> Resp {
    let (comments, _) =
        app.query_comments(&CommentQuery { post_id: post.map(|p| p.id), status: "approve".into(), limit: app.opt_i64("posts_per_rss", 10), public_only: true, no_total: true, ..Default::default() });
    let mut items = String::new();
    for c in &comments {
        let Some(p) = app.get_post(c.post_id) else { continue };
        if p.status != "publish" || !p.password.is_empty() {
            continue;
        }
        items.push_str(&format!(
            "<item><title>{}</title><link>{}</link><dc:creator>{}</dc:creator><pubDate>{}</pubDate><guid isPermaLink=\"false\">{}</guid><description>{}</description><content:encoded>{}</content:encoded></item>\n",
            esc_html(&format!("Comment on {} by {}", util::strip_tags(&app.the_title(&p)), c.author)),
            esc_html(&app.comment_link(c)),
            cdata(&c.author),
            rfc822(&c.date_gmt),
            esc_html(&app.comment_link(c)),
            cdata(&util::trim_words(&c.content, 55, "…")),
            cdata(&app.comment_text(c))
        ));
    }
    let title = match post {
        Some(p) => format!("Comments on: {}", util::strip_tags(&app.the_title(p))),
        None => format!("Comments for {}", app.blogname()),
    };
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:atom=\"http://www.w3.org/2005/Atom\">\n<channel>\n<title>{}</title>\n<atom:link href=\"{}\" rel=\"self\" type=\"application/rss+xml\" />\n<link>{}</link>\n<description>{}</description>\n<generator>{PRODUCT} {VERSION}</generator>\n{items}</channel>\n</rss>\n",
        esc_html(&title),
        esc_html(&app.feed_link("comments")),
        esc_html(&post.map(|p| app.permalink(p)).unwrap_or_else(|| app.home_url("/"))),
        esc_html(&app.opt("blogdescription")),
    );
    Resp::new(200, "application/rss+xml; charset=UTF-8", xml)
}

const SITEMAP_PAGE: i64 = 2000;

pub fn sitemap_index(app: &App) -> Resp {
    if !crate::hooks::filter_bool(app, "wp_sitemaps_enabled", true, &[]) {
        return Resp::text(404, "Not found");
    }
    if app.opt("blog_public") == "0" {
        return Resp::text(404, "Sitemaps are disabled while search engines are discouraged.");
    }
    let mut entries = Vec::new();
    // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
    // waits for it, and every later request waits behind that).
    let post_types_snapshot1: Vec<_> = app.registry.read().post_types.iter().filter(|p| p.queryable() && p.name != "attachment").cloned().collect();
    for pt in post_types_snapshot1.iter() {
        let n = app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type=?1 AND post_status='publish'", &params![&pt.name]);
        for page in 1..=((n + SITEMAP_PAGE - 1) / SITEMAP_PAGE) {
            entries.push(app.home_url(&format!("/sitemap-posts-{}-{page}.xml", pt.name)));
        }
    }
    // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
    // waits for it, and every later request waits behind that).
    let taxonomies_snapshot2: Vec<_> = app.registry.read().taxonomies.iter().filter(|t| t.queryable()).cloned().collect();
    for tx in taxonomies_snapshot2.iter() {
        if app.db.query_i64("SELECT COUNT(*) FROM {term_taxonomy} WHERE taxonomy=?1 AND count>0", &params![&tx.name]) > 0 {
            entries.push(app.home_url(&format!("/sitemap-taxonomies-{}-1.xml", tx.name)));
        }
    }
    // Authors (people who have published something): one sitemap per SITEMAP_PAGE of them.
    let authors = app.published_authors(None, None, None, 0, 0).1;
    for page in 1..=((authors + SITEMAP_PAGE - 1) / SITEMAP_PAGE).max(1) {
        entries.push(app.home_url(&format!("/sitemap-users-{page}.xml")));
    }
    let body: String = entries.iter().map(|e| format!("<sitemap><loc>{}</loc></sitemap>", esc_html(e))).collect();
    Resp::new(200, "application/xml; charset=UTF-8", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">{body}</sitemapindex>\n"))
}

pub fn sitemap_page(app: &App, path: &str) -> Resp {
    if !crate::hooks::filter_bool(app, "wp_sitemaps_enabled", true, &[]) {
        return Resp::text(404, "Not found");
    }
    let name = path.trim_start_matches("/sitemap-").trim_end_matches(".xml");
    let (kind, rest) = name.split_once('-').unwrap_or(("", ""));
    let (sub, page) = rest.rsplit_once('-').unwrap_or((rest, "1"));
    let page: i64 = page.parse().unwrap_or(1);
    // Only public post types and taxonomies are listed.
    let public = match kind {
        "posts" => app.post_type(sub).is_some_and(|p| p.queryable() && p.name != "attachment"),
        "taxonomies" => app.taxonomy(sub).is_some_and(|t| t.queryable()),
        _ => true,
    };
    if !public {
        return Resp::text(404, "Not found");
    }
    let urls: Vec<(String, Option<String>)> = match kind {
        "posts" => {
            let (posts, _) = app.query_posts(&PostQuery { post_type: vec![sub.to_string()], per_page: SITEMAP_PAGE, page, orderby: "id".into(), order: "ASC".into(), ..Default::default() });
            // Password-protected posts aren't listed (WordPress: has_password => false).
            posts.iter().filter(|p| p.password.is_empty()).map(|p| (app.permalink(p), Some(util::rest_date(&p.modified_gmt)))).collect()
        }
        "taxonomies" => app.get_terms(sub, &TermQuery { hide_empty: true, ..Default::default() }).0.iter().map(|t| (app.term_link(t), None)).collect(),
        // `/sitemap-users-2.xml`: the page number is what follows `users-`.
        "users" => {
            let page = rest.parse::<i64>().unwrap_or(1).clamp(1, crate::posts::MAX_PAGE);
            app.published_authors(None, None, None, SITEMAP_PAGE, (page - 1) * SITEMAP_PAGE).0.iter().map(|u| (app.author_url(u), None)).collect()
        }
        _ => return Resp::text(404, "Not found"),
    };
    // Plugins may add, drop or change entries: [{"loc", "lastmod"}], with the sitemap's kind and subtype.
    let list = serde_json::json!(urls.iter().map(|(u, m)| serde_json::json!({"loc": u, "lastmod": m})).collect::<Vec<_>>());
    let list = crate::hooks::apply_filters(app, "wp_sitemaps_urls", list.clone(), &[serde_json::json!(kind), serde_json::json!(sub)]);
    let urls: Vec<(String, Option<String>)> =
        list.as_array().map(|a| a.iter().filter_map(|e| Some((e["loc"].as_str()?.to_string(), e["lastmod"].as_str().map(String::from)))).collect()).unwrap_or(urls);
    let body: String = urls.iter().map(|(u, m)| format!("<url><loc>{}</loc>{}</url>", esc_html(u), m.as_ref().map(|m| format!("<lastmod>{m}</lastmod>")).unwrap_or_default())).collect();
    Resp::new(200, "application/xml; charset=UTF-8", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">{body}</urlset>\n"))
}
