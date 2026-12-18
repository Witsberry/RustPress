//! WordPress export file (WXR 1.2): Tools › Export. The same format WordPress writes, so content
//! moves to WordPress, to another RustPress site, or into a backup.

use crate::app::App;
use crate::posts::PostQuery;
use crate::terms::TermQuery;

fn cdata(s: &str) -> String {
    format!("<![CDATA[{}]]>", s.replace("]]>", "]]]]><![CDATA[>"))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `content`: "all", or one post type (post, page, attachment…).
pub fn export(app: &App, content: &str) -> String {
    let mut x = String::new();
    let now = chrono::Utc::now();
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<!-- WordPress eXtended RSS export from RustPress. Import with Tools › Import in WordPress or RustPress. -->\n");
    x.push_str("<rss version=\"2.0\" xmlns:excerpt=\"http://wordpress.org/export/1.2/excerpt/\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\" xmlns:wfw=\"http://wellformedweb.org/CommentAPI/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:wp=\"http://wordpress.org/export/1.2/\">\n<channel>\n");
    x.push_str(&format!(
        "<title>{}</title>\n<link>{}</link>\n<description>{}</description>\n<pubDate>{}</pubDate>\n<language>en-US</language>\n<wp:wxr_version>1.2</wp:wxr_version>\n<wp:base_site_url>{}</wp:base_site_url>\n<wp:base_blog_url>{}</wp:base_blog_url>\n",
        esc(&app.blogname()),
        esc(&app.home_url("/")),
        esc(&app.opt("blogdescription")),
        now.to_rfc2822(),
        esc(app.opt("siteurl").trim_end_matches('/')),
        esc(app.opt("home").trim_end_matches('/'))
    ));
    let types: Vec<String> = if content == "all" { app.registry.read().post_types.iter().filter(|p| p.name != "revision").map(|p| p.name.clone()).collect() } else { vec![content.to_string()] };
    let (posts, _) = app.query_posts(&PostQuery {
        post_type: types.clone(),
        status: vec!["publish".into(), "draft".into(), "pending".into(), "private".into(), "future".into(), "inherit".into()],
        per_page: 1_000_000,
        orderby: "ID".into(),
        order: "ASC".into(),
        ..Default::default()
    });
    // Authors of the exported posts.
    let mut author_ids: Vec<i64> = posts.iter().map(|p| p.author).collect();
    author_ids.sort();
    author_ids.dedup();
    for id in author_ids {
        if let Some(u) = app.get_user(id) {
            x.push_str(&format!(
                "<wp:author><wp:author_id>{}</wp:author_id><wp:author_login>{}</wp:author_login><wp:author_email>{}</wp:author_email><wp:author_display_name>{}</wp:author_display_name><wp:author_first_name>{}</wp:author_first_name><wp:author_last_name>{}</wp:author_last_name></wp:author>\n",
                u.id, cdata(&u.login), cdata(&u.email), cdata(&u.display_name), cdata(&app.user_meta(u.id, "first_name")), cdata(&app.user_meta(u.id, "last_name"))
            ));
        }
    }
    if content == "all" || content == "post" {
        for (_, t) in app.terms_tree("category") {
            let parent = if t.parent > 0 { app.get_term(t.parent).map(|p| p.slug).unwrap_or_default() } else { String::new() };
            x.push_str(&format!("<wp:category><wp:term_id>{}</wp:term_id><wp:category_nicename>{}</wp:category_nicename><wp:category_parent>{}</wp:category_parent><wp:cat_name>{}</wp:cat_name><wp:category_description>{}</wp:category_description></wp:category>\n", t.term_id, cdata(&t.slug), cdata(&parent), cdata(&t.name), cdata(&t.description)));
        }
        let (tags, _) = app.get_terms("post_tag", &TermQuery { hide_empty: false, ..Default::default() });
        for t in tags {
            x.push_str(&format!(
                "<wp:tag><wp:term_id>{}</wp:term_id><wp:tag_slug>{}</wp:tag_slug><wp:tag_name>{}</wp:tag_name><wp:tag_description>{}</wp:tag_description></wp:tag>\n",
                t.term_id,
                cdata(&t.slug),
                cdata(&t.name),
                cdata(&t.description)
            ));
        }
    }
    let other_tax: Vec<String> = app.registry.read().taxonomies.iter().filter(|t| !["category", "post_tag", "post_format"].contains(&t.name.as_str())).map(|t| t.name.clone()).collect();
    for tax in &other_tax {
        let (terms, _) = app.get_terms(tax, &TermQuery { hide_empty: false, ..Default::default() });
        for t in terms {
            let parent = if t.parent > 0 { app.get_term(t.parent).map(|p| p.slug).unwrap_or_default() } else { String::new() };
            x.push_str(&format!("<wp:term><wp:term_id>{}</wp:term_id><wp:term_taxonomy>{}</wp:term_taxonomy><wp:term_slug>{}</wp:term_slug><wp:term_parent>{}</wp:term_parent><wp:term_name>{}</wp:term_name><wp:term_description>{}</wp:term_description></wp:term>\n", t.term_id, cdata(tax), cdata(&t.slug), cdata(&parent), cdata(&t.name), cdata(&t.description)));
        }
    }
    let sticky = app.sticky_posts();
    let all_tax: Vec<String> = app.registry.read().taxonomies.iter().map(|t| t.name.clone()).collect();
    for p in &posts {
        x.push_str(&item(app, p, &sticky, &all_tax, false));
    }
    x.push_str("</channel>\n</rss>\n");
    x
}

/// One `<item>`. `demo`: for a theme demo that ships publicly: no author, comments or private
/// custom fields.
fn item(app: &App, p: &crate::posts::Post, sticky: &[i64], all_tax: &[String], demo: bool) -> String {
    let mut x = String::new();
    let author = if demo { String::new() } else { app.get_user(p.author).map(|u| u.login).unwrap_or_default() };
    let link = if p.post_type == "attachment" { crate::media::attachment_url(app, p) } else { app.permalink(p) };
    x.push_str(&format!(
        "<item>\n<title>{}</title>\n<link>{}</link>\n<pubDate>{}</pubDate>\n<dc:creator>{}</dc:creator>\n<guid isPermaLink=\"false\">{}</guid>\n<description></description>\n<content:encoded>{}</content:encoded>\n<excerpt:encoded>{}</excerpt:encoded>\n<wp:post_id>{}</wp:post_id>\n<wp:post_date>{}</wp:post_date>\n<wp:post_date_gmt>{}</wp:post_date_gmt>\n<wp:post_modified>{}</wp:post_modified>\n<wp:post_modified_gmt>{}</wp:post_modified_gmt>\n<wp:comment_status>{}</wp:comment_status>\n<wp:ping_status>{}</wp:ping_status>\n<wp:post_name>{}</wp:post_name>\n<wp:status>{}</wp:status>\n<wp:post_parent>{}</wp:post_parent>\n<wp:menu_order>{}</wp:menu_order>\n<wp:post_type>{}</wp:post_type>\n<wp:post_password>{}</wp:post_password>\n<wp:is_sticky>{}</wp:is_sticky>\n",
        esc(&p.title),
        esc(&link),
        crate::util::parse_mysql(&p.date_gmt).map(|d| d.and_utc().to_rfc2822()).unwrap_or_default(),
        cdata(&author),
        esc(&p.guid),
        cdata(&p.content),
        cdata(&p.excerpt),
        p.id,
        cdata(&p.date),
        cdata(&p.date_gmt),
        cdata(&p.modified),
        cdata(&p.modified_gmt),
        cdata(&p.comment_status),
        cdata(&p.ping_status),
        cdata(&p.name),
        cdata(&p.status),
        p.parent,
        p.menu_order,
        cdata(&p.post_type),
        cdata(if demo { "" } else { &p.password }),
        if sticky.contains(&p.id) { 1 } else { 0 }
    ));
    if p.post_type == "attachment" {
        x.push_str(&format!("<wp:attachment_url>{}</wp:attachment_url>\n", cdata(&link)));
    }
    for tax in all_tax {
        for t in app.object_terms(p.id, tax) {
            x.push_str(&format!("<category domain=\"{}\" nicename=\"{}\">{}</category>\n", esc(tax), esc(&t.slug), cdata(&t.name)));
        }
    }
    for (k, v) in app.db.rows("SELECT meta_key, meta_value FROM {postmeta} WHERE post_id=?1 ORDER BY meta_id", &crate::db::params![p.id]).iter().map(|r| (r.str(0), r.str(1))) {
        if k == "_edit_lock" || k == "_edit_last" || (demo && !demo_meta(&k)) {
            continue;
        }
        x.push_str(&format!("<wp:postmeta><wp:meta_key>{}</wp:meta_key><wp:meta_value>{}</wp:meta_value></wp:postmeta>\n", cdata(&k), cdata(&v)));
    }
    let comments = if demo {
        Vec::new()
    } else {
        app.db.rows("SELECT comment_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_approved, comment_type, comment_parent, user_id FROM {comments} WHERE comment_post_ID=?1 AND comment_approved NOT IN ('spam','trash') ORDER BY comment_ID", &crate::db::params![p.id])
    };
    for r in comments.iter() {
        x.push_str(&format!(
            "<wp:comment><wp:comment_id>{}</wp:comment_id><wp:comment_author>{}</wp:comment_author><wp:comment_author_email>{}</wp:comment_author_email><wp:comment_author_url>{}</wp:comment_author_url><wp:comment_author_IP>{}</wp:comment_author_IP><wp:comment_date>{}</wp:comment_date><wp:comment_date_gmt>{}</wp:comment_date_gmt><wp:comment_content>{}</wp:comment_content><wp:comment_approved>{}</wp:comment_approved><wp:comment_type>{}</wp:comment_type><wp:comment_parent>{}</wp:comment_parent><wp:comment_user_id>{}</wp:comment_user_id></wp:comment>\n",
            r.i64(0), cdata(&r.str(1)), cdata(&r.str(2)), cdata(&r.str(3)), cdata(&r.str(4)), cdata(&r.str(5)), cdata(&r.str(6)), cdata(&r.str(7)), cdata(&r.str(8)), cdata(&r.str(9)), r.i64(10), r.i64(11)
        ));
    }
    x.push_str("</item>\n");
    x
}

/// Custom fields a demo carries: the content's own, by name. Underscore (private) fields only
/// from a known list (images, page template, menu items, a shop's prices); never anything that
/// looks like a secret, an address or an order's (a form's recipients, paid download links).
fn demo_meta(k: &str) -> bool {
    const KNOWN: &[&str] = &[
        "_thumbnail_id",
        "_wp_page_template",
        "_wp_attachment_image_alt",
        "_price",
        "_regular_price",
        "_sale_price",
        "_sku",
        "_stock_status",
        "_visibility",
        "_featured",
        "_weight",
        "_length",
        "_width",
        "_height",
    ];
    let l = k.to_ascii_lowercase();
    let allowed = if l.starts_with('_') { KNOWN.contains(&l.as_str()) || l.starts_with("_menu_item_") } else { !l.starts_with("rp_") };
    allowed && !["pass", "secret", "token", "api_key", "apikey", "private", "email", "mail", "phone", "_ip", "license", "download", "order", "customer", "user"].iter().any(|w| l.contains(w))
}

/// A theme demo's content.xml: these items only (published content, their media, menu items),
/// with no author, password, comments or private custom fields, so it can ship in a theme.
pub fn export_demo(app: &App, posts: &[crate::posts::Post]) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<!-- A RustPress theme demo (WordPress eXtended RSS). Imported with Appearance › Demos. -->\n");
    x.push_str("<rss version=\"2.0\" xmlns:excerpt=\"http://wordpress.org/export/1.2/excerpt/\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\" xmlns:wfw=\"http://wellformedweb.org/CommentAPI/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:wp=\"http://wordpress.org/export/1.2/\">\n<channel>\n");
    x.push_str(&format!(
        "<wp:wxr_version>1.2</wp:wxr_version>\n<wp:base_site_url>{}</wp:base_site_url>\n<wp:base_blog_url>{}</wp:base_blog_url>\n",
        esc(app.opt("siteurl").trim_end_matches('/')),
        esc(app.opt("home").trim_end_matches('/'))
    ));
    // Category parents first, so the hierarchy comes along.
    let mut cats: Vec<crate::terms::Term> = Vec::new();
    for p in posts {
        for t in app.object_terms(p.id, "category") {
            let mut cur = Some(t);
            while let Some(c) = cur.take() {
                if cats.iter().any(|x| x.term_id == c.term_id) || cats.len() > 500 {
                    break;
                }
                cur = (c.parent > 0).then(|| app.get_term(c.parent)).flatten();
                cats.push(c);
            }
        }
    }
    for t in cats.iter().rev() {
        let parent = if t.parent > 0 { app.get_term(t.parent).map(|p| p.slug).unwrap_or_default() } else { String::new() };
        x.push_str(&format!("<wp:category><wp:term_id>{}</wp:term_id><wp:category_nicename>{}</wp:category_nicename><wp:category_parent>{}</wp:category_parent><wp:cat_name>{}</wp:cat_name><wp:category_description>{}</wp:category_description></wp:category>\n", t.term_id, cdata(&t.slug), cdata(&parent), cdata(&t.name), cdata(&t.description)));
    }
    let sticky = app.sticky_posts();
    let all_tax: Vec<String> = app.registry.read().taxonomies.iter().map(|t| t.name.clone()).collect();
    for p in posts {
        x.push_str(&item(app, p, &sticky, &all_tax, true));
    }
    x.push_str("</channel>\n</rss>\n");
    x
}
