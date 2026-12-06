//! Core registrations: built-in post types and taxonomies (create_initial_post_types,
//! create_initial_taxonomies), default filters (default-filters.php), built-in shortcodes
//! (media.php) and dynamic blocks.

use crate::app::{App, PostType, Taxonomy, PRODUCT, VERSION};
use crate::hooks::Callback;
use crate::posts::PostQuery;
use crate::util::{self, esc_attr, esc_html};
use serde_json::{json, Value};
use std::sync::Arc;

fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub fn register_core(app: &App) {
    {
        let mut r = app.registry.write();
        r.register_post_type(PostType {
            capability_type: String::new(),
            capability_plural: String::new(),
            capabilities: Default::default(),
            name: "post".into(),
            label: "Posts".into(),
            singular: "Post".into(),
            public: true,
            hierarchical: false,
            show_ui: true,
            show_in_rest: None,
            rest_base: "posts".into(),
            supports: ["title", "editor", "author", "thumbnail", "excerpt", "comments", "revisions", "sticky"].map(String::from).to_vec(),
            taxonomies: vec!["category".into(), "post_tag".into()],
            has_archive: serde_json::Value::Bool(false),
            publicly_queryable: None,
            exclude_from_search: None,
            query_var: serde_json::Value::Null,
            rewrite_slug: String::new(),
            rewrite: serde_json::Value::Null,
            menu_icon: "post".into(),
            show_in_menu: serde_json::Value::Null,
            menu_position: None,
            source: "core".into(),
        });
        r.register_post_type(PostType {
            capability_type: String::new(),
            capability_plural: String::new(),
            capabilities: Default::default(),
            name: "page".into(),
            label: "Pages".into(),
            singular: "Page".into(),
            public: true,
            hierarchical: true,
            show_ui: true,
            show_in_rest: None,
            rest_base: "pages".into(),
            supports: ["title", "editor", "author", "thumbnail", "page-attributes", "comments", "revisions"].map(String::from).to_vec(),
            taxonomies: vec![],
            has_archive: serde_json::Value::Bool(false),
            publicly_queryable: None,
            exclude_from_search: None,
            query_var: serde_json::Value::Null,
            rewrite_slug: String::new(),
            rewrite: serde_json::Value::Null,
            menu_icon: "page".into(),
            show_in_menu: serde_json::Value::Null,
            menu_position: None,
            source: "core".into(),
        });
        r.register_post_type(PostType {
            capability_type: String::new(),
            capability_plural: String::new(),
            capabilities: Default::default(),
            name: "attachment".into(),
            label: "Media".into(),
            singular: "Media".into(),
            public: true,
            hierarchical: false,
            show_ui: false,
            show_in_rest: None,
            rest_base: "media".into(),
            supports: vec!["title".into(), "author".into(), "comments".into()],
            taxonomies: vec![],
            has_archive: serde_json::Value::Bool(false),
            publicly_queryable: None,
            exclude_from_search: None,
            query_var: serde_json::Value::Null,
            rewrite_slug: "attachment".into(),
            rewrite: serde_json::Value::Null,
            menu_icon: "media".into(),
            show_in_menu: serde_json::Value::Null,
            menu_position: None,
            source: "core".into(),
        });
        r.register_taxonomy(Taxonomy {
            capabilities: Default::default(),
            name: "category".into(),
            label: "Categories".into(),
            singular: "Category".into(),
            object_types: vec!["post".into()],
            hierarchical: true,
            public: true,
            show_ui: None,
            publicly_queryable: None,
            show_in_rest: None,
            query_var: serde_json::Value::Null,
            rest_base: "categories".into(),
            rewrite_slug: "category".into(),
            rewrite: serde_json::Value::Null,
            source: "core".into(),
        });
        r.register_taxonomy(Taxonomy {
            capabilities: Default::default(),
            name: "post_tag".into(),
            label: "Tags".into(),
            singular: "Tag".into(),
            object_types: vec!["post".into()],
            hierarchical: false,
            public: true,
            show_ui: None,
            publicly_queryable: None,
            show_in_rest: None,
            query_var: serde_json::Value::Null,
            rest_base: "tags".into(),
            rewrite_slug: "tag".into(),
            rewrite: serde_json::Value::Null,
            source: "core".into(),
        });
        // Navigation menus: items are posts, menus are terms (as in WordPress).
        r.register_post_type(PostType {
            capability_type: String::new(),
            capability_plural: String::new(),
            capabilities: Default::default(),
            name: "nav_menu_item".into(),
            label: "Navigation Menu Items".into(),
            singular: "Navigation Menu Item".into(),
            public: false,
            hierarchical: false,
            show_ui: false,
            show_in_rest: None,
            rest_base: "menu-items".into(),
            supports: vec!["title".into()],
            taxonomies: vec!["nav_menu".into()],
            has_archive: serde_json::Value::Bool(false),
            publicly_queryable: None,
            exclude_from_search: None,
            query_var: serde_json::Value::Null,
            rewrite_slug: String::new(),
            rewrite: serde_json::Value::Null,
            menu_icon: String::new(),
            show_in_menu: serde_json::Value::Null,
            menu_position: None,
            source: "core".into(),
        });
        r.register_taxonomy(Taxonomy {
            capabilities: Default::default(),
            name: "nav_menu".into(),
            label: "Navigation Menus".into(),
            singular: "Navigation Menu".into(),
            object_types: vec!["nav_menu_item".into()],
            hierarchical: false,
            public: false,
            show_ui: None,
            publicly_queryable: None,
            show_in_rest: Some(true), // /wp/v2/menus, for people who may edit the theme
            query_var: serde_json::Value::Null,
            rest_base: "menus".into(),
            rewrite_slug: String::new(),
            rewrite: serde_json::Value::Null,
            source: "core".into(),
        });
    }

    let h = &app.hooks;
    // the_content pipeline, in WordPress's priority order.
    h.add_native("the_content", 9, "do_blocks", |app, a| json!(crate::blocks::do_blocks(app, &s(&a[0]))));
    // Content a page builder saved as finished HTML starts with RAW_CONTENT: no curly quotes or
    // paragraphs added (no plugin call per post needed).
    h.add_native("the_content", 10, "wptexturize", |_, a| {
        let c = s(&a[0]);
        if is_raw_content(&c) {
            json!(c)
        } else {
            json!(util::wptexturize(&c))
        }
    });
    h.add_native("the_content", 10, "wpautop", |_, a| {
        let c = s(&a[0]);
        // Block content is already structured HTML; wpautop only runs on classic content.
        if is_raw_content(&c) || c.contains("<!-- wp:") || c.trim_start().starts_with('<') && c.contains("</p>") {
            json!(c)
        } else {
            json!(util::wpautop(&c))
        }
    });
    h.add_native("the_content", 11, "do_shortcode", |app, a| json!(crate::shortcodes::do_shortcode(app, &s(&a[0]))));
    h.add_native("the_content", 12, "wp_filter_content_tags", |app, a| json!(crate::media::filter_content_images(app, &s(&a[0]))));
    h.add_native("the_content", 99, "rp_media_url_base", |app, a| json!(crate::media::rewrite_media_urls(app, &s(&a[0]))));
    h.add_native("the_title", 10, "wptexturize", |_, a| json!(util::wptexturize(&s(&a[0]))));
    h.add_native("the_excerpt", 10, "wptexturize", |_, a| json!(util::wptexturize(&s(&a[0]))));
    h.add_native("the_excerpt", 10, "wpautop", |_, a| json!(util::wpautop(&s(&a[0]))));
    h.add_native("widget_text_content", 10, "do_shortcode", |app, a| json!(crate::shortcodes::do_shortcode(app, &s(&a[0]))));
    h.add_native("pre_comment_content", 10, "trim", |_, a| json!(s(&a[0]).trim()));

    // wp_head output (wp_generator, feed_links, rest_output_link_wp_head, rel_canonical…).
    h.add_native("wp_head", 1, "wp_generator", |_, _| json!(format!("<meta name=\"generator\" content=\"{PRODUCT} {VERSION}\" />\n")));
    h.add_native("wp_head", 2, "feed_links", |app, _| {
        let name = esc_attr(&app.blogname());
        json!(format!(
            "<link rel=\"alternate\" type=\"application/rss+xml\" title=\"{name} &raquo; Feed\" href=\"{}\" />\n<link rel=\"alternate\" type=\"application/rss+xml\" title=\"{name} &raquo; Comments Feed\" href=\"{}\" />\n",
            esc_attr(&app.feed_link("")),
            esc_attr(&app.feed_link("comments"))
        ))
    });
    h.add_native("wp_head", 3, "wp_site_icon", |app, _| {
        // The site's own icon if it has one, else the RustPress mark (inline, so browsers don't
        // ask for a missing /favicon.ico).
        match crate::siteicon::head_links(app) {
            Some(links) => json!(links),
            None => json!(format!("{}\n", crate::brand::favicon_link())),
        }
    });
    // Plugins' scripts and styles (wp_enqueue_scripts), printed in the head and before </body>.
    h.add_native("wp_head", 8, "wp_print_styles_and_head_scripts", |app, _| {
        crate::assets::collect(app, "front", &[]);
        json!(crate::assets::print(app, false))
    });
    h.add_native("wp_footer", 20, "wp_print_footer_scripts", |app, _| json!(crate::assets::print(app, true)));
    // Not in a static export: the copy has no API.
    h.add_native("wp_head", 10, "rest_output_link_wp_head", |app, _| {
        if crate::app::ctx().export {
            return json!("");
        }
        json!(format!("<link rel=\"https://api.w.org/\" href=\"{}\" />\n", esc_attr(&app.rest_url("/"))))
    });
    // Description, robots, Open Graph, Twitter cards and JSON-LD (Settings › SEO).
    h.add_native("wp_head", 1, "rp_seo", |app, _| json!(crate::seo::head(app)));
    h.add_native("pre_get_document_title", 10, "rp_seo_title", |app, a| {
        let cur = s(&a[0]);
        if !cur.trim().is_empty() || !crate::seo::enabled(app) {
            return json!(cur);
        }
        json!(crate::seo::title_override(app).unwrap_or_default())
    });
    h.add_native("wp_head", 1, "wp_robots", |app, _| if app.opt("blog_public") == "0" { json!("<meta name='robots' content='noindex, nofollow' />\n") } else { json!("") });

    // Built-in shortcodes.
    let mut reg = app.registry.write();
    reg.shortcodes.insert("gallery".into(), Callback::Native(Arc::new(gallery_shortcode)));
    reg.shortcodes.insert("caption".into(), Callback::Native(Arc::new(caption_shortcode)));
    reg.shortcodes.insert("video".into(), Callback::Native(Arc::new(|_, a: &[Value]| media_shortcode("video", a))));
    reg.shortcodes.insert("audio".into(), Callback::Native(Arc::new(|_, a: &[Value]| media_shortcode("audio", a))));

    // Dynamic core blocks.
    reg.blocks.insert("core/latest-posts".into(), Callback::Native(Arc::new(latest_posts_block)));
    reg.blocks.insert(
        "core/site-title".into(),
        Callback::Native(Arc::new(|app: &App, _: &[Value]| json!(format!("<p class=\"wp-block-site-title\"><a href=\"{}\">{}</a></p>", esc_attr(&app.home_url("/")), esc_html(&app.blogname()))))),
    );
    reg.blocks
        .insert("core/site-tagline".into(), Callback::Native(Arc::new(|app: &App, _: &[Value]| json!(format!("<p class=\"wp-block-site-tagline\">{}</p>", esc_html(&app.opt("blogdescription")))))));
    reg.blocks.insert("core/categories".into(), Callback::Native(Arc::new(categories_block)));
    reg.blocks.insert("core/archives".into(), Callback::Native(Arc::new(archives_block)));
    reg.blocks.insert("core/latest-comments".into(), Callback::Native(Arc::new(latest_comments_block)));
    reg.blocks.insert("core/tag-cloud".into(), Callback::Native(Arc::new(tag_cloud_block)));
    reg.blocks.insert("core/navigation".into(), Callback::Native(Arc::new(navigation_block)));
    reg.blocks.insert("core/search".into(), Callback::Native(Arc::new(|app: &App, _: &[Value]| {
        json!(format!(
            "<form role=\"search\" method=\"get\" class=\"wp-block-search\" action=\"{}\"><label class=\"screen-reader-text\" for=\"wp-block-search\">Search</label><input type=\"search\" id=\"wp-block-search\" name=\"s\" placeholder=\"Search…\" /><button type=\"submit\">Search</button></form>",
            esc_attr(&app.home_url("/"))
        ))
    })));
}

fn gallery_shortcode(app: &App, a: &[Value]) -> Value {
    let atts = crate::shortcodes::atts(&[("ids", ""), ("columns", "3"), ("size", "medium")], &a[0]);
    let cols: usize = atts["columns"].as_str().unwrap_or("3").parse().unwrap_or(3).clamp(1, 9);
    let ids: Vec<i64> = atts["ids"].as_str().unwrap_or("").split(',').filter_map(|x| x.trim().parse().ok()).take(200).collect();
    let items: String = ids
        .iter()
        .filter_map(|id| app.get_post(*id))
        // Only images the reader may see: not those of private or draft posts, or hidden agent media.
        .filter(|p| p.post_type == "attachment" && p.mime_type.starts_with("image/") && (crate::frontend::visible(app, p) || app.current_user_can_for("edit_post", p.id)))
        .map(|p| {
            let alt = app.post_meta(p.id, "_wp_attachment_image_alt");
            let cap = if p.excerpt.is_empty() { String::new() } else { format!("<figcaption>{}</figcaption>", esc_html(&p.excerpt)) };
            format!(
                "<figure class=\"gallery-item\"><a href=\"{0}\"><img src=\"{0}\" alt=\"{1}\" loading=\"lazy\" /></a>{cap}</figure>",
                esc_attr(&crate::media::attachment_url(app, &p)),
                esc_attr(&alt)
            )
        })
        .collect();
    json!(format!("<div class=\"gallery gallery-columns-{cols}\" style=\"display:grid;grid-template-columns:repeat({cols},1fr);gap:12px\">{items}</div>"))
}

fn caption_shortcode(_: &App, a: &[Value]) -> Value {
    let atts = crate::shortcodes::atts(&[("caption", ""), ("width", ""), ("align", "alignnone"), ("id", "")], &a[0]);
    let content = s(&a[1]);
    // A number only: the attribute goes into a style, where text could add other CSS.
    let width = atts["width"].as_str().unwrap_or("").trim().parse::<u32>().ok().filter(|w| *w > 0);
    let style = width.map(|w| format!(" style=\"width:{w}px\"")).unwrap_or_default();
    json!(format!(
        "<figure class=\"wp-caption {}\"{style}>{content}<figcaption class=\"wp-caption-text\">{}</figcaption></figure>",
        esc_attr(atts["align"].as_str().unwrap_or("")),
        esc_html(atts["caption"].as_str().unwrap_or(""))
    ))
}

fn media_shortcode(kind: &str, a: &[Value]) -> Value {
    let atts = crate::shortcodes::atts(&[("src", ""), ("mp4", ""), ("mp3", ""), ("width", "640")], &a[0]);
    let src = [atts["src"].as_str(), atts["mp4"].as_str(), atts["mp3"].as_str()].into_iter().flatten().find(|s| !s.is_empty()).unwrap_or("").to_string();
    json!(format!("<{kind} class=\"wp-{kind}-shortcode\" controls preload=\"metadata\" src=\"{}\" style=\"max-width:100%\"></{kind}>", util::esc_url(&src)))
}

/// A block's "how many" attribute: 1 to 100 (-1 or a huge number would load every row, and
/// contributors can render blocks in the editor preview).
fn how_many(a: &Value, key: &str, default: i64) -> i64 {
    a.get(key).and_then(|v| v.as_i64()).unwrap_or(default).clamp(1, 100)
}

fn latest_posts_block(app: &App, a: &[Value]) -> Value {
    let n = how_many(&a[0], "postsToShow", 5);
    let show_excerpt = a[0].get("displayPostContent").and_then(|v| v.as_bool()).unwrap_or(false);
    // Titles and links: terms are loaded ahead only when links name the category.
    let light = !app.opt("permalink_structure").contains("%category%");
    let (posts, _) = app.query_posts(&PostQuery { per_page: n, light, no_total: true, ..Default::default() });
    let items: String = posts
        .iter()
        .map(|p| {
            let ex = if show_excerpt { format!("<div class=\"wp-block-latest-posts__post-excerpt\">{}</div>", esc_html(&app.the_excerpt(p))) } else { String::new() };
            format!("<li><a href=\"{}\">{}</a>{ex}</li>", esc_attr(&app.permalink(p)), app.the_title(p))
        })
        .collect();
    json!(format!("<ul class=\"wp-block-latest-posts__list wp-block-latest-posts\">{items}</ul>"))
}

/// core/archives: monthly archive links.
fn archives_block(app: &App, a: &[Value]) -> Value {
    let show_counts = a[0].get("showPostCounts").and_then(|v| v.as_bool()).unwrap_or(false);
    let months = crate::frontend::monthly_archives(app);
    let pretty = !app.opt("permalink_structure").is_empty();
    let items: String = months
        .iter()
        .filter_map(|(m, n)| {
            let dt = util::parse_mysql(&format!("{m}-01 00:00:00"))?;
            let url = if pretty { app.home_url(&format!("/{}/", m.replace('-', "/"))) } else { app.home_url(&format!("/?m={}", m.replace('-', ""))) };
            Some(format!("<li><a href=\"{}\">{}</a>{}</li>", esc_attr(&url), util::php_date("F Y", &dt), if show_counts { format!(" ({n})") } else { String::new() }))
        })
        .collect();
    json!(format!("<ul class=\"wp-block-archives-list wp-block-archives\">{items}</ul>"))
}

/// core/latest-comments: "Author on Post" links.
fn latest_comments_block(app: &App, a: &[Value]) -> Value {
    let n = how_many(&a[0], "commentsToShow", 5);
    let (comments, _) = app.query_comments(&crate::comments::CommentQuery { status: "approve".into(), limit: n, public_only: true, no_total: true, ..Default::default() });
    let items: String = comments
        .iter()
        .filter_map(|c| {
            let p = app.get_post(c.post_id).filter(|p| p.status == "publish" && p.password.is_empty())?;
            Some(format!("<li class=\"wp-block-latest-comments__comment\">{} on <a href=\"{}\">{}</a></li>", esc_html(&c.author), esc_attr(&app.comment_link(c)), app.the_title(&p)))
        })
        .collect();
    json!(format!("<ol class=\"wp-block-latest-comments\">{items}</ol>"))
}

/// core/tag-cloud: tags sized by how often they are used.
fn tag_cloud_block(app: &App, a: &[Value]) -> Value {
    let tax = a[0].get("taxonomy").and_then(|v| v.as_str()).unwrap_or("post_tag").to_string();
    // The most used ones (45, as WordPress shows), in name order.
    let q = crate::terms::TermQuery { hide_empty: true, orderby: "count".into(), order: "DESC".into(), limit: how_many(&a[0], "numberOfTags", 45), ..Default::default() };
    let (mut terms, _) = app.get_terms(&tax, &q);
    terms.sort_by_key(|t| t.name.to_lowercase());
    let max = terms.iter().map(|t| t.count).max().unwrap_or(1).max(1) as f64;
    let min = terms.iter().map(|t| t.count).min().unwrap_or(1) as f64;
    let links: Vec<String> = terms
        .iter()
        .map(|t| {
            let scale = if max > min { (t.count as f64 - min) / (max - min) } else { 0.5 };
            format!("<a href=\"{}\" class=\"tag-cloud-link\" style=\"font-size:{:.1}pt\">{}</a>", esc_attr(&app.term_link(t)), 8.0 + scale * 14.0, esc_html(&t.name))
        })
        .collect();
    json!(format!("<p class=\"wp-block-tag-cloud\">{}</p>", links.join(" ")))
}

/// core/navigation: a menu by id (`ref`) or the menu at a location.
fn navigation_block(app: &App, a: &[Value]) -> Value {
    let menu = a[0].get("ref").and_then(|v| v.as_i64()).or_else(|| {
        let loc = a[0].get("location").and_then(|v| v.as_str()).unwrap_or("primary");
        crate::menus::assigned(app).into_iter().find(|(k, _)| k == loc).map(|(_, id)| id)
    });
    let Some(menu) = menu else { return json!("") };
    let items = crate::menus::items(app, menu);
    fn list(items: &[crate::menus::MenuItem], parent: i64) -> String {
        let li: String = items
            .iter()
            .filter(|i| i.parent == parent)
            .map(|i| {
                let sub = list(items, i.id);
                format!("<li><a href=\"{}\">{}</a>{}</li>", esc_attr(&i.resolved_url), esc_html(&i.label), if sub.is_empty() { String::new() } else { format!("<ul class=\"sub-menu\">{sub}</ul>") })
            })
            .collect();
        li
    }
    json!(format!("<nav class=\"wp-block-navigation\"><ul>{}</ul></nav>", list(&items, 0)))
}

fn categories_block(app: &App, _: &[Value]) -> Value {
    let (terms, _) = app.get_terms("category", &crate::terms::TermQuery { hide_empty: true, ..Default::default() });
    let items: String = terms.iter().map(|t| format!("<li class=\"cat-item\"><a href=\"{}\">{}</a> ({})</li>", esc_attr(&app.term_link(t)), esc_html(&t.name), t.count)).collect();
    json!(format!("<ul class=\"wp-block-categories\">{items}</ul>"))
}

/// Marks content a page builder saved as finished HTML (`<!-- rp:raw -->` first): `the_content`
/// adds no paragraphs or curly quotes to it.
pub const RAW_CONTENT: &str = "<!-- rp:raw -->";

pub fn is_raw_content(c: &str) -> bool {
    c.trim_start().starts_with(RAW_CONTENT)
}

#[cfg(test)]
mod raw_content_tests {
    /// Builder output marked raw keeps its quotes and line breaks; other content is unchanged.
    #[test]
    fn raw_content_skips_autop_and_texturize() {
        let app = crate::testsite::site("raw-content");
        let raw = "<!-- rp:raw -->\n<div class=\"b\">It's \"x\"\n\nline</div>";
        let out = crate::hooks::filter_str(&app, "the_content", raw, &[]);
        assert!(out.contains("It's \"x\"\n\nline") && !out.contains("<p>") && !out.contains('\u{2019}'), "{out}");
        let classic = "It's here\n\nsecond";
        let out = crate::hooks::filter_str(&app, "the_content", classic, &[]);
        assert!(out.contains("<p>") && out.contains('\u{2019}'), "{out}");
        // Kept through an author's save (kses keeps comments).
        assert!(crate::util::kses(raw).starts_with(super::RAW_CONTENT));
    }
}

#[cfg(test)]
mod block_count_tests {
    /// "How many" block attributes stay between 1 and 100: `-1` would load every post, and
    /// contributors render blocks in the editor preview.
    #[test]
    fn dynamic_block_counts_are_capped() {
        use serde_json::json;
        assert_eq!(super::how_many(&json!({"postsToShow": -1}), "postsToShow", 5), 1);
        assert_eq!(super::how_many(&json!({"postsToShow": 100000}), "postsToShow", 5), 100);
        assert_eq!(super::how_many(&json!({}), "postsToShow", 5), 5);
        let app = crate::testsite::site("block-counts");
        let out = super::latest_posts_block(&app, &[json!({"postsToShow": -1})]);
        assert!(out.as_str().unwrap().matches("<li>").count() <= 1, "{out}");
    }
}
