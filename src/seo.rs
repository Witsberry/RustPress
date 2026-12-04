//! Search and sharing, built in: every page gets a description, robots rules, Open Graph and
//! Twitter cards and a JSON-LD graph (WebSite, the Organization or Person behind the site,
//! WebPage, Article, BreadcrumbList), from the site's own content. Settings › SEO configures it;
//! the editor's "Search & sharing" box overrides a page's title, description or indexing.
//!
//! Plugins extend the graph with the `rp_schema_graph` filter (a shop adds Product nodes) and can
//! take over entirely (`rp_seo_output` → false, or Settings › SEO › "Another plugin handles SEO").
//! Themes print `{{ wp_head }}` and never their own meta description, Open Graph or JSON-LD.

use crate::app::App;
use crate::util::{esc_attr, strip_tags};
use serde_json::{json, Map, Value};

pub const OPTION: &str = "rp_seo";

/// Per-page overrides (core-only keys: plugins can't write them).
pub const META_TITLE: &str = "_rp_seo_title";
pub const META_DESCRIPTION: &str = "_rp_seo_description";
pub const META_NOINDEX: &str = "_rp_seo_noindex";

pub fn settings(app: &App) -> Value {
    crate::reqcache::value("seo_settings", || settings_uncached(app))
}

fn settings_uncached(app: &App) -> Value {
    let mut s = app.opt_json(OPTION);
    if !s.is_object() {
        s = json!({});
    }
    let defaults = json!({
        "enabled": true,
        "description": "",
        "og_image": 0,
        "twitter": "",
        "entity": {"type": "Organization", "name": "", "same_as": [], "email": "", "phone": "", "address": {}},
        "noindex_search": true,
        "ai_crawlers": "allow",
        "robots_extra": "",
        "llms": {"enabled": true, "summary": "", "details": "", "full": true, "types": ["page", "post"]},
    });
    merge(defaults, s)
}

fn merge(mut base: Value, over: Value) -> Value {
    if let (Some(b), Value::Object(o)) = (base.as_object_mut(), over) {
        for (k, v) in o {
            let nv = match (b.remove(&k), v) {
                (Some(bv @ Value::Object(_)), v @ Value::Object(_)) => merge(bv, v),
                (_, v) => v,
            };
            b.insert(k, nv);
        }
    }
    base
}

pub fn enabled(app: &App) -> bool {
    settings(app)["enabled"] != false && crate::hooks::filter_bool(app, "rp_seo_output", true, &[])
}

/// Plain text, one line, at most `n` characters (cut at a word).
pub fn clip(s: &str, n: usize) -> String {
    // Entities become characters: these values are escaped once more where they're printed.
    let t = crate::util::decode_entities(&strip_tags(s)).split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= n {
        return t;
    }
    let cut: String = t.chars().take(n).collect();
    // A word that ends exactly at the limit stays; one cut in half goes.
    let whole_word = t.chars().nth(n).is_some_and(|c| c == ' ');
    let cut = if whole_word { cut } else { cut.rsplit_once(' ').map(|(a, _)| a.to_string()).unwrap_or(cut) };
    format!("{}…", cut.trim_end_matches([',', '.', ';', ':']))
}

/// The title override of a singular page, if its editor set one.
pub fn title_override(app: &App) -> Option<String> {
    let q = crate::frontend::current_query();
    let id = q["post"]["id"].as_i64()?;
    let t = app.post_meta(id, META_TITLE);
    (!t.trim().is_empty()).then(|| strip_tags(&t))
}

/// The description of the page being rendered.
pub fn description(app: &App, q: &Value) -> String {
    let s = settings(app);
    if let Some(id) = q["post"]["id"].as_i64() {
        let own = app.post_meta(id, META_DESCRIPTION);
        if !own.trim().is_empty() {
            return clip(&own, 300);
        }
        let ex = q["post"]["excerpt"].as_str().unwrap_or("");
        if !ex.trim().is_empty() && !ex.contains("protected post") {
            return clip(ex, 160);
        }
    }
    if q["is"]["front_page"] == true || q["is"]["home"] == true {
        let d = s["description"].as_str().unwrap_or("").to_string();
        return clip(if d.trim().is_empty() { app.opt("blogdescription") } else { d }.as_str(), 160);
    }
    if let Some(d) = q["archive"]["description"].as_str().filter(|d| !d.trim().is_empty()) {
        return clip(d, 160);
    }
    String::new()
}

/// noindex for this page? (search results and 404s by default, pages their editor excluded)
fn noindex(app: &App, q: &Value) -> bool {
    let s = settings(app);
    if q["is"]["404"] == true || (q["is"]["search"] == true && s["noindex_search"] != false) {
        return true;
    }
    q["post"]["id"].as_i64().is_some_and(|id| crate::util::truthy(&json!(app.post_meta(id, META_NOINDEX))))
}

fn image_of(app: &App, id: i64) -> Option<Value> {
    let p = app.get_post(id).filter(|p| p.post_type == "attachment" && p.mime_type.starts_with("image/"))?;
    let meta = crate::media::metadata(app, id);
    Some(json!({"url": crate::media::attachment_url(app, &p), "width": meta["width"], "height": meta["height"], "alt": app.post_meta(id, "_wp_attachment_image_alt")}))
}

/// The share image: the featured image, else Settings › SEO's default, else the site logo.
fn share_image(app: &App, q: &Value) -> Option<Value> {
    let f = &q["post"]["featured_image"];
    if f["url"].is_string() {
        return Some(json!({"url": f["url"], "width": f["width"], "height": f["height"], "alt": f["alt"]}));
    }
    let s = settings(app);
    s["og_image"].as_i64().filter(|i| *i > 0).and_then(|i| image_of(app, i)).or_else(|| app.opt_i64("site_logo", 0).gt(&0).then(|| image_of(app, app.opt_i64("site_logo", 0))).flatten())
}

/// Structured data is read as plain text: entities in titles and names become characters.
fn decode_strings(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(crate::util::decode_entities(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(decode_strings).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, decode_strings(v))).collect()),
        other => other,
    }
}

fn meta(out: &mut String, attr: &str, key: &str, value: &str) {
    if !value.is_empty() {
        // Titles and descriptions may hold entities (&#39;, &amp;): decode, then escape once, so
        // share previews show "Men's", not "Men&#39;s".
        out.push_str(&format!("<meta {attr}=\"{}\" content=\"{}\" />\n", esc_attr(key), esc_attr(&crate::util::decode_entities(value))));
    }
}

/// Everything for the head of a page (wp_head).
pub fn head(app: &App) -> String {
    if !enabled(app) {
        return String::new();
    }
    let q = crate::frontend::current_query();
    if q.is_null() {
        return String::new();
    }
    let s = settings(app);
    let mut out = String::new();
    let desc = description(app, &q);
    meta(&mut out, "name", "description", &desc);
    if app.opt("blog_public") != "0" {
        // (A private site already says noindex, nofollow.)
        let robots = if noindex(app, &q) { "noindex, follow" } else { "index, follow, max-image-preview:large, max-snippet:-1, max-video-preview:-1" };
        meta(&mut out, "name", "robots", robots);
    }
    let url = q["url"].as_str().unwrap_or("").to_string();
    let title = q["title"].as_str().map(strip_tags).unwrap_or_else(|| app.blogname());
    let article = q["post"]["type"] == "post";
    meta(&mut out, "property", "og:locale", "en_US");
    meta(&mut out, "property", "og:type", if article { "article" } else { "website" });
    meta(&mut out, "property", "og:title", &q["post"]["title"].as_str().map(strip_tags).unwrap_or_else(|| title.clone()));
    meta(&mut out, "property", "og:description", &desc);
    meta(&mut out, "property", "og:url", &url);
    meta(&mut out, "property", "og:site_name", &app.blogname());
    if article {
        meta(&mut out, "property", "article:published_time", q["post"]["date"].as_str().unwrap_or(""));
    }
    let image = share_image(app, &q);
    if let Some(img) = &image {
        meta(&mut out, "property", "og:image", img["url"].as_str().unwrap_or(""));
        if let Some(w) = img["width"].as_i64() {
            meta(&mut out, "property", "og:image:width", &w.to_string());
        }
        if let Some(h) = img["height"].as_i64() {
            meta(&mut out, "property", "og:image:height", &h.to_string());
        }
        meta(&mut out, "property", "og:image:alt", img["alt"].as_str().unwrap_or(""));
    }
    meta(&mut out, "name", "twitter:card", if image.is_some() { "summary_large_image" } else { "summary" });
    let handle = s["twitter"].as_str().unwrap_or("").trim().trim_start_matches('@').to_string();
    if !handle.is_empty() && handle.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        meta(&mut out, "name", "twitter:site", &format!("@{handle}"));
    }
    if let Some(id) = q["post"]["id"].as_i64() {
        // The same page as Markdown, for AI agents.
        if settings(app)["llms"]["enabled"] != false && app.opt("blog_public") != "0" && app.post_meta(id, META_NOINDEX).is_empty() {
            let md = markdown_url(&url);
            if !md.is_empty() {
                out.push_str(&format!("<link rel=\"alternate\" type=\"text/markdown\" href=\"{}\" />\n", esc_attr(&md)));
            }
        }
    }
    let graph = graph(app, &q, &desc, image.as_ref());
    let graph = crate::hooks::apply_filters(app, "rp_schema_graph", graph, &[q.clone()]);
    if graph.as_array().is_some_and(|g| !g.is_empty()) {
        let graph = decode_strings(graph);
        let text = json!({"@context": "https://schema.org", "@graph": graph}).to_string();
        // Safe inside <script>: nothing can close it or open a comment.
        let text = text.replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026");
        out.push_str(&format!("<script type=\"application/ld+json\" class=\"rp-schema\">{text}</script>\n"));
    }
    out
}

/// The JSON-LD nodes for this page.
fn graph(app: &App, q: &Value, desc: &str, image: Option<&Value>) -> Value {
    let s = settings(app);
    let home = app.home_url("/");
    let site_id = format!("{home}#website");
    let entity_id = format!("{home}#{}", if s["entity"]["type"] == "Person" { "person" } else { "organization" });
    let mut g: Vec<Value> = Vec::new();

    // Who is behind the site.
    let e = &s["entity"];
    let etype = match e["type"].as_str().unwrap_or("Organization") {
        "Person" => "Person",
        "LocalBusiness" => "LocalBusiness",
        _ => "Organization",
    };
    let ename = e["name"].as_str().filter(|n| !n.trim().is_empty()).map(String::from).unwrap_or_else(|| app.blogname());
    let mut ent = json!({"@type": etype, "@id": entity_id, "name": ename, "url": home});
    let same: Vec<Value> = e["same_as"].as_array().into_iter().flatten().filter_map(|u| u.as_str()).map(crate::util::esc_url_raw).filter(|u| !u.is_empty()).map(Value::from).collect();
    if !same.is_empty() {
        ent["sameAs"] = json!(same);
    }
    if let Some(logo) = image_of(app, app.opt_i64("site_logo", 0)).or_else(|| crate::siteicon::url(app, 512).map(|u| json!({"url": u, "width": 512, "height": 512}))) {
        let key = if etype == "Person" { "image" } else { "logo" };
        ent[key] = json!({"@type": "ImageObject", "url": logo["url"], "width": logo["width"], "height": logo["height"]});
    }
    if etype != "Person" {
        if let Some(em) = e["email"].as_str().filter(|x| crate::util::is_email(x)) {
            ent["email"] = json!(em);
        }
        if let Some(ph) = e["phone"].as_str().filter(|x| !x.trim().is_empty()) {
            ent["telephone"] = json!(strip_tags(ph));
        }
    }
    if etype == "LocalBusiness" {
        let a = &e["address"];
        let mut addr = Map::new();
        for (k, sk) in [("street", "streetAddress"), ("city", "addressLocality"), ("region", "addressRegion"), ("postal", "postalCode"), ("country", "addressCountry")] {
            if let Some(v) = a[k].as_str().filter(|v| !v.trim().is_empty()) {
                addr.insert(sk.into(), json!(strip_tags(v)));
            }
        }
        if !addr.is_empty() {
            addr.insert("@type".into(), json!("PostalAddress"));
            ent["address"] = Value::Object(addr);
        }
    }
    g.push(ent);

    g.push(json!({
        "@type": "WebSite", "@id": site_id, "url": home, "name": app.blogname(),
        "description": app.opt("blogdescription"), "publisher": {"@id": entity_id}, "inLanguage": "en-US",
        "potentialAction": {"@type": "SearchAction", "target": {"@type": "EntryPoint", "urlTemplate": format!("{home}?s={{search_term_string}}")}, "query-input": "required name=search_term_string"},
    }));

    if q["is"]["404"] == true {
        return json!(g);
    }
    let url = q["url"].as_str().unwrap_or(&home).to_string();
    let page_id = format!("{url}#webpage");
    let page_type = if q["is"]["search"] == true {
        "SearchResultsPage"
    } else if q["is"]["archive"] == true || q["is"]["home"] == true && q["is"]["front_page"] != true {
        "CollectionPage"
    } else {
        "WebPage"
    };
    let mut page =
        json!({"@type": page_type, "@id": page_id, "url": url, "name": q["title"].as_str().map(strip_tags).unwrap_or_else(|| app.blogname()), "isPartOf": {"@id": site_id}, "inLanguage": "en-US"});
    if !desc.is_empty() {
        page["description"] = json!(desc);
    }
    if let Some(img) = image {
        page["primaryImageOfPage"] = json!({"@type": "ImageObject", "url": img["url"]});
    }
    let post = &q["post"];
    if post.is_object() {
        if let Some(d) = post["date"].as_str() {
            page["datePublished"] = json!(d);
        }
        if let Some(m) = post["modified"].as_str() {
            page["dateModified"] = json!(crate::util::rest_date(m));
        }
    }

    // Breadcrumbs: home › (category or parent pages) › this page.
    if q["is"]["front_page"] != true {
        let mut crumbs = vec![(app.blogname(), home.clone())];
        if let Some(id) = post["id"].as_i64() {
            if let Some(p) = app.get_post(id) {
                if p.post_type == "post" {
                    if let Some(c) = post["categories"].as_array().and_then(|c| c.first()) {
                        crumbs.push((c["name"].as_str().unwrap_or("").to_string(), c["url"].as_str().unwrap_or("").to_string()));
                    }
                } else {
                    let mut anc = app.post_ancestors(&p);
                    anc.reverse();
                    for a in anc {
                        crumbs.push((strip_tags(&a.title), app.permalink(&a)));
                    }
                }
            }
            crumbs.push((post["title"].as_str().map(strip_tags).unwrap_or_default(), url.clone()));
        } else if let Some(t) = q["archive"]["title"].as_str() {
            crumbs.push((strip_tags(t), url.clone()));
        }
        if crumbs.len() > 1 {
            let bid = format!("{url}#breadcrumb");
            page["breadcrumb"] = json!({"@id": bid});
            g.push(json!({"@type": "BreadcrumbList", "@id": bid, "itemListElement": crumbs.iter().enumerate().map(|(i, (n, u))| json!({"@type": "ListItem", "position": i + 1, "name": n, "item": u})).collect::<Vec<_>>()}));
        }
    }
    g.push(page);

    if post["type"] == "post" {
        let mut art = json!({
            "@type": "BlogPosting", "@id": format!("{url}#article"), "headline": post["title"].as_str().map(|t| clip(t, 110)).unwrap_or_default(),
            "isPartOf": {"@id": page_id}, "mainEntityOfPage": {"@id": page_id}, "publisher": {"@id": entity_id},
            "author": {"@type": "Person", "name": post["author"]["name"], "url": post["author"]["url"]},
            "inLanguage": "en-US",
        });
        if let Some(d) = post["date"].as_str() {
            art["datePublished"] = json!(d);
        }
        if let Some(m) = post["modified"].as_str() {
            art["dateModified"] = json!(crate::util::rest_date(m));
        }
        if let Some(img) = image {
            art["image"] = json!({"@type": "ImageObject", "url": img["url"], "width": img["width"], "height": img["height"]});
        }
        if !desc.is_empty() {
            art["description"] = json!(desc);
        }
        let kw: Vec<Value> = post["tags"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).map(Value::from).collect();
        if !kw.is_empty() {
            art["keywords"] = json!(kw);
        }
        if let Some(c) = post["categories"].as_array().and_then(|c| c.first()).and_then(|c| c["name"].as_str()) {
            art["articleSection"] = json!(c);
        }
        g.push(art);
    }
    json!(g)
}

// ------------------------------------------------------------------ robots.txt, llms.txt, Markdown

/// Crawlers that collect pages to train AI models (not search engines or assistants answering a
/// person's question).
const AI_TRAINING_BOTS: &[&str] =
    &["GPTBot", "Google-Extended", "CCBot", "ClaudeBot", "anthropic-ai", "Applebot-Extended", "Bytespider", "meta-externalagent", "cohere-training-data-crawler", "Diffbot", "Omgilibot"];
/// AI search and assistant fetchers (a person asked about the page).
const AI_ASSISTANT_BOTS: &[&str] = &["OAI-SearchBot", "ChatGPT-User", "Claude-SearchBot", "Claude-User", "PerplexityBot", "Perplexity-User", "MistralAI-User"];

pub fn robots_txt(app: &App) -> String {
    let s = settings(app);
    let mut out = String::from("User-agent: *\n");
    if app.opt("blog_public") == "0" {
        out.push_str("Disallow: /\n");
        return out;
    }
    out.push_str("Disallow: /rp-admin/\nAllow: /rp-admin/admin-ajax.php\nDisallow: /rp-login\nDisallow: /?s=\nDisallow: /search/\n");
    let blocked: Vec<&str> = match s["ai_crawlers"].as_str().unwrap_or("allow") {
        "block_training" => AI_TRAINING_BOTS.to_vec(),
        "block_all" => AI_TRAINING_BOTS.iter().chain(AI_ASSISTANT_BOTS).copied().collect(),
        _ => Vec::new(),
    };
    for bot in blocked {
        out.push_str(&format!("\nUser-agent: {bot}\nDisallow: /\n"));
    }
    let extra = s["robots_extra"].as_str().unwrap_or("").trim();
    if !extra.is_empty() {
        out.push('\n');
        // Only robots.txt lines: no HTML, no control characters.
        for line in extra.lines().take(200) {
            let l: String = line.chars().filter(|c| !c.is_control()).take(500).collect();
            out.push_str(&l);
            out.push('\n');
        }
    }
    out.push_str(&format!("\nSitemap: {}\n", app.home_url("/sitemap.xml")));
    if s["llms"]["enabled"] != false {
        out.push_str(&format!("# AI-readable summary of this site: {}\n", app.home_url("/llms.txt")));
    }
    out
}

/// A page's content as Markdown (for agents and llms-full.txt).
pub fn markdown_of(app: &App, p: &crate::posts::Post) -> String {
    let html = app.the_content(p);
    let body = htmd::convert(&html).unwrap_or_else(|_| strip_tags(&html));
    let mut out = format!("# {}\n\n", strip_tags(&app.the_title(p)).replace('\n', " "));
    out.push_str(&format!("URL: {}\n", app.permalink(p)));
    if p.post_type == "post" {
        out.push_str(&format!("Published: {}\n", crate::util::rest_date(&p.date)));
    }
    let desc = {
        let own = app.post_meta(p.id, META_DESCRIPTION);
        if own.trim().is_empty() {
            clip(&app.the_excerpt(p), 300)
        } else {
            clip(&own, 300)
        }
    };
    if !desc.is_empty() {
        out.push_str(&format!("\n> {desc}\n"));
    }
    out.push_str("\n");
    out.push_str(body.trim());
    out.push('\n');
    out
}

/// Pages an AI may read: published, public types, not password-protected, not hidden from search.
fn readable(app: &App, p: &crate::posts::Post) -> bool {
    p.status == "publish" && p.password.is_empty() && !crate::util::truthy(&json!(app.post_meta(p.id, META_NOINDEX))) && app.registry.read().post_type(&p.post_type).is_some_and(|t| t.public)
}

/// One page's Markdown twin may be served: readable, and no plugin (members-only content, a paywall)
/// says otherwise through `rp_ai_readable` (bool, post id, post type).
pub fn markdown_allowed(app: &App, p: &crate::posts::Post) -> bool {
    settings(app)["llms"]["enabled"] != false && app.opt("blog_public") != "0" && readable(app, p) && crate::hooks::filter_bool(app, "rp_ai_readable", true, &[json!(p.id), json!(p.post_type)])
}

/// The address of a page's Markdown version: `/about/` → `/about.md`.
pub fn markdown_url(url: &str) -> String {
    let base = url.split(['?', '#']).next().unwrap_or(url);
    let trimmed = base.trim_end_matches('/');
    if trimmed.ends_with(".md") || trimmed.matches('/').count() < 3 {
        // The home page has no Markdown twin; llms.txt describes the site.
        return String::new();
    }
    format!("{trimmed}.md")
}

fn listed(app: &App) -> Vec<(String, Vec<crate::posts::Post>)> {
    let s = settings(app);
    let types: Vec<String> = s["llms"]["types"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
    let mut out = Vec::new();
    for t in types.iter().take(10) {
        let Some(pt) = app.registry.read().post_type(t) else { continue };
        if !pt.public {
            continue;
        }
        let (posts, _) = app.query_posts(&crate::posts::PostQuery {
            post_type: vec![t.clone()],
            per_page: if t == "page" { 300 } else { 100 },
            orderby: if t == "page" { "menu_order".into() } else { "date".into() },
            order: if t == "page" { "ASC".into() } else { "DESC".into() },
            light: true,
            ..Default::default()
        });
        let gated = app.hooks.has("rp_ai_readable");
        let posts: Vec<_> = posts.into_iter().filter(|p| readable(app, p) && (!gated || crate::hooks::filter_bool(app, "rp_ai_readable", true, &[json!(p.id), json!(p.post_type)]))).collect();
        // One call per type, not per page: `rp_llms_posts` (ids, post type) returns the ids to list.
        let ids: Vec<i64> = posts.iter().map(|p| p.id).collect();
        let keep = crate::hooks::apply_filters(app, "rp_llms_posts", json!(ids), &[json!(t)]);
        let keep: std::collections::HashSet<i64> = keep.as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        let posts: Vec<_> = posts.into_iter().filter(|p| keep.contains(&p.id)).collect();
        if !posts.is_empty() {
            out.push((pt.label.clone(), posts));
        }
    }
    out
}

/// /llms.txt (llmstxt.org): what the site is and where its content is, for AI assistants.
pub fn llms_txt(app: &App) -> Option<String> {
    let s = settings(app);
    if s["llms"]["enabled"] == false || app.opt("blog_public") == "0" {
        return None;
    }
    let summary = s["llms"]["summary"].as_str().filter(|x| !x.trim().is_empty()).map(String::from).unwrap_or_else(|| app.opt("blogdescription"));
    let mut out = format!("# {}\n\n", strip_tags(&app.blogname()));
    if !summary.trim().is_empty() {
        out.push_str(&format!("> {}\n\n", clip(&summary, 500)));
    }
    let details = s["llms"]["details"].as_str().unwrap_or("").trim();
    if !details.is_empty() {
        out.push_str(&strip_tags(details));
        out.push_str("\n\n");
    }
    for (label, posts) in listed(app) {
        out.push_str(&format!("## {label}\n\n"));
        for p in posts {
            let url = app.permalink(&p);
            let md = markdown_url(&url);
            let desc = {
                let own = app.post_meta(p.id, META_DESCRIPTION);
                clip(if own.trim().is_empty() { p.excerpt.as_str() } else { own.as_str() }, 160)
            };
            let title = strip_tags(&app.the_title(&p)).replace(['[', ']'], "");
            out.push_str(&format!("- [{title}]({}){}\n", if md.is_empty() { url } else { md }, if desc.is_empty() { String::new() } else { format!(": {desc}") }));
        }
        out.push('\n');
    }
    out.push_str("## Optional\n\n");
    if s["llms"]["full"] != false {
        out.push_str(&format!("- [Full content]({}): every page above in one Markdown file\n", app.home_url("/llms-full.txt")));
    }
    out.push_str(&format!("- [Sitemap]({}): every public address\n", app.home_url("/sitemap.xml")));
    Some(crate::hooks::filter_str(app, "rp_llms_txt", &out, &[]))
}

/// /llms-full.txt: the content of the pages llms.txt lists, as Markdown (at most 4 MB).
pub fn llms_full(app: &App) -> Option<String> {
    let s = settings(app);
    if s["llms"]["enabled"] == false || s["llms"]["full"] == false || app.opt("blog_public") == "0" {
        return None;
    }
    let mut out = format!("# {}\n\n", strip_tags(&app.blogname()));
    for (_, posts) in listed(app) {
        for p in posts {
            let md = markdown_of(app, &p);
            if out.len() + md.len() > 4 * 1024 * 1024 {
                out.push_str("\n(More pages are listed in /llms.txt.)\n");
                return Some(out);
            }
            out.push_str(&md);
            out.push_str("\n---\n\n");
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clips_at_words() {
        assert_eq!(clip("<p>Hello   big world</p>", 9), "Hello big…");
        assert_eq!(clip("short", 50), "short");
        let m = merge(json!({"a": 1, "o": {"x": 1, "y": 2}}), json!({"o": {"y": 3}, "b": 2}));
        assert_eq!(m, json!({"a": 1, "o": {"x": 1, "y": 3}, "b": 2}));
        assert_eq!(markdown_url("https://x.com/about/"), "https://x.com/about.md");
        assert_eq!(markdown_url("https://x.com/2026/01/02/hi/?a=1"), "https://x.com/2026/01/02/hi.md");
        assert_eq!(markdown_url("https://x.com/"), "");
    }
}
