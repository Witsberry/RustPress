//! Converting what WordPress SEO and redirect plugins stored into RustPress's own fields, as a
//! change the owner approves (`propose_wp_conversion`). The original meta, options and tables
//! stay as they are; only empty RustPress fields are filled; undo removes what was written.

use crate::app::App;
use crate::db::params;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The most pages or redirects one conversion writes.
pub const MAX_ITEMS: usize = 20_000;

/// SEO data of one page, from whichever plugin had it (first found wins per field).
#[derive(Default, Clone, Debug)]
pub struct Seo {
    pub title: String,
    pub description: String,
    pub noindex: bool,
    pub nofollow: bool,
    pub canonical: String,
    pub og_title: String,
    pub og_description: String,
    pub og_image: String,
    pub twitter_title: String,
    pub twitter_description: String,
    pub twitter_image: String,
    pub focus_keyword: String,
    pub primary_category: String,
    pub source: &'static str,
}

/// A plugin's table, with the site's prefix, quoted.
fn plugin_table(app: &App, short: &str) -> String {
    app.db.ident(&format!("{}{short}", app.db.prefix))
}

fn table_exists(app: &App, short: &str) -> bool {
    super::table_exists(app, short)
}

/// Template variables of the SEO plugins (%%title%%, %title%, #post_title), filled from the page.
fn fill(app: &App, template: &str, post: &crate::posts::Post, sep: &str, primary: &str) -> String {
    static VAR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"%%([a-z_]+)%%|%([a-z_]+)%|#([a-z_]+)").unwrap());
    let excerpt =
        if post.excerpt.trim().is_empty() { crate::util::strip_tags(&post.content).split_whitespace().take(30).collect::<Vec<_>>().join(" ") } else { crate::util::strip_tags(&post.excerpt) };
    let out = VAR.replace_all(template, |c: &regex::Captures| {
        let v = c.get(1).or(c.get(2)).or(c.get(3)).map(|m| m.as_str()).unwrap_or("");
        match v {
            "title" | "post_title" => crate::util::strip_tags(&post.title),
            "sitename" | "sitetitle" | "site_title" | "blog_title" => app.blogname(),
            "sitedesc" | "tagline" | "site_description" | "tagline_description" => app.opt("blogdescription"),
            "sep" | "separator" | "separator_sa" => sep.to_string(),
            "excerpt" | "excerpt_only" | "post_excerpt" | "post_excerpt_only" | "wc_shortdesc" => excerpt.clone(),
            "primary_category" | "category" | "post_category" | "_category" | "categories" => primary.to_string(),
            "currentyear" | "current_year" | "year" => chrono::Utc::now().format("%Y").to_string(),
            _ => String::new(),
        }
    });
    out.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(|c: char| c == '-' || c == '|' || c.is_whitespace()).to_string()
}

/// Yoast's title separator (wpseo_titles › separator).
fn yoast_sep(app: &App) -> String {
    let t = crate::util::maybe_unserialize(&app.opt("wpseo_titles"));
    match t["separator"].as_str().unwrap_or("sc-dash") {
        "sc-ndash" => "–",
        "sc-mdash" => "—",
        "sc-middot" => "·",
        "sc-bull" => "•",
        "sc-star" => "*",
        "sc-pipe" => "|",
        "sc-tilde" => "~",
        "sc-laquo" => "«",
        "sc-raquo" => "»",
        "sc-lt" => "<",
        "sc-gt" => ">",
        _ => "-",
    }
    .to_string()
}

/// The meta keys the SEO plugins use, by plugin.
const SEO_KEYS: &[(&str, &str)] = &[
    ("_yoast_wpseo_title", "yoast"),
    ("_yoast_wpseo_metadesc", "yoast"),
    ("_yoast_wpseo_meta-robots-noindex", "yoast"),
    ("_yoast_wpseo_meta-robots-nofollow", "yoast"),
    ("_yoast_wpseo_canonical", "yoast"),
    ("_yoast_wpseo_opengraph-title", "yoast"),
    ("_yoast_wpseo_opengraph-description", "yoast"),
    ("_yoast_wpseo_opengraph-image", "yoast"),
    ("_yoast_wpseo_twitter-title", "yoast"),
    ("_yoast_wpseo_twitter-description", "yoast"),
    ("_yoast_wpseo_twitter-image", "yoast"),
    ("_yoast_wpseo_focuskw", "yoast"),
    ("_yoast_wpseo_primary_category", "yoast"),
    ("rank_math_title", "rankmath"),
    ("rank_math_description", "rankmath"),
    ("rank_math_robots", "rankmath"),
    ("rank_math_canonical_url", "rankmath"),
    ("rank_math_facebook_title", "rankmath"),
    ("rank_math_facebook_description", "rankmath"),
    ("rank_math_facebook_image", "rankmath"),
    ("rank_math_twitter_title", "rankmath"),
    ("rank_math_twitter_description", "rankmath"),
    ("rank_math_twitter_image", "rankmath"),
    ("rank_math_focus_keyword", "rankmath"),
    ("rank_math_primary_category", "rankmath"),
    ("_aioseo_title", "aioseo"),
    ("_aioseo_description", "aioseo"),
    ("_aioseop_title", "aioseo"),
    ("_aioseop_description", "aioseo"),
    ("_aioseop_noindex", "aioseo"),
    ("_aioseop_nofollow", "aioseo"),
    ("_aioseo_og_title", "aioseo"),
    ("_aioseo_og_description", "aioseo"),
    ("_aioseo_twitter_title", "aioseo"),
    ("_aioseo_twitter_description", "aioseo"),
    ("_aioseop_keywords", "aioseo"),
    ("_seopress_titles_title", "seopress"),
    ("_seopress_titles_desc", "seopress"),
    ("_seopress_robots_index", "seopress"),
    ("_seopress_robots_follow", "seopress"),
    ("_seopress_robots_canonical", "seopress"),
    ("_seopress_social_fb_title", "seopress"),
    ("_seopress_social_fb_desc", "seopress"),
    ("_seopress_social_fb_img", "seopress"),
    ("_seopress_social_twitter_title", "seopress"),
    ("_seopress_social_twitter_desc", "seopress"),
    ("_seopress_social_twitter_img", "seopress"),
    ("_seopress_analysis_target_kw", "seopress"),
    ("_seopress_robots_primary_cat", "seopress"),
    ("_genesis_title", "tsf"),
    ("_genesis_description", "tsf"),
    ("_genesis_noindex", "tsf"),
    ("_genesis_nofollow", "tsf"),
    ("_genesis_canonical_uri", "tsf"),
    ("_open_graph_title", "tsf"),
    ("_open_graph_description", "tsf"),
    ("_social_image_url", "tsf"),
    ("_twitter_title", "tsf"),
    ("_twitter_description", "tsf"),
];

const ORDER: &[(&str, &str)] = &[("yoast", "Yoast SEO"), ("rankmath", "Rank Math"), ("aioseo", "All in One SEO"), ("seopress", "SEOPress"), ("tsf", "The SEO Framework")];

fn set(field: &mut String, v: &str) {
    if field.is_empty() && !v.trim().is_empty() {
        *field = v.trim().to_string();
    }
}

fn truthy(v: &str) -> bool {
    matches!(v.trim(), "1" | "on" | "yes" | "true")
}

/// Each page's SEO data, from the plugins' meta and tables. At most MAX_ITEMS pages.
pub fn collect(app: &App) -> (BTreeMap<i64, Seo>, bool) {
    let keys: Vec<String> = SEO_KEYS.iter().map(|(k, _)| k.to_string()).collect();
    let marks = vec!["?"; keys.len()].join(", ");
    let vals: Vec<crate::db::Val> = keys.iter().map(|k| crate::db::Val::Text(k.clone())).collect();
    let rows = app.db.rows(&format!("SELECT m.post_id, m.meta_key, m.meta_value FROM {{postmeta}} m WHERE m.meta_key IN ({marks}) ORDER BY m.post_id LIMIT 400000"), &vals);
    // (post, plugin) → key → value
    let mut raw: BTreeMap<i64, BTreeMap<&'static str, BTreeMap<String, String>>> = BTreeMap::new();
    for r in &rows {
        let key = r.str(1);
        let Some((_, plugin)) = SEO_KEYS.iter().find(|(k, _)| *k == key) else { continue };
        raw.entry(r.i64(0)).or_default().entry(plugin).or_default().insert(key, r.str(2));
    }
    // Yoast's indexables and All in One SEO's table hold the same when the meta is gone.
    if table_exists(app, "yoast_indexable") {
        for r in app.db.rows(&format!("SELECT object_id, title, description, is_robots_noindex, is_robots_nofollow, canonical, open_graph_title, open_graph_description, open_graph_image, twitter_title, twitter_description, twitter_image, primary_focus_keyword FROM {} WHERE object_type = 'post' AND (title IS NOT NULL OR description IS NOT NULL OR is_robots_noindex = 1) LIMIT 200000", plugin_table(app, "yoast_indexable")), &[]) {
            let e = raw.entry(r.i64(0)).or_default().entry("yoast").or_default();
            for (i, k) in [(1, "_yoast_wpseo_title"), (2, "_yoast_wpseo_metadesc"), (5, "_yoast_wpseo_canonical"), (6, "_yoast_wpseo_opengraph-title"), (7, "_yoast_wpseo_opengraph-description"), (8, "_yoast_wpseo_opengraph-image"), (9, "_yoast_wpseo_twitter-title"), (10, "_yoast_wpseo_twitter-description"), (11, "_yoast_wpseo_twitter-image"), (12, "_yoast_wpseo_focuskw")] {
                let v = r.str(i);
                if !v.is_empty() {
                    e.entry(k.to_string()).or_insert(v);
                }
            }
            if r.i64(3) == 1 {
                e.entry("_yoast_wpseo_meta-robots-noindex".into()).or_insert("1".into());
            }
            if r.i64(4) == 1 {
                e.entry("_yoast_wpseo_meta-robots-nofollow".into()).or_insert("1".into());
            }
        }
    }
    if table_exists(app, "aioseo_posts") {
        for r in app.db.rows(&format!("SELECT post_id, title, description, robots_noindex, robots_nofollow, canonical_url, og_title, og_description, og_image_custom_url, twitter_title, twitter_description, keyphrases FROM {} LIMIT 200000", plugin_table(app, "aioseo_posts")), &[]) {
            let e = raw.entry(r.i64(0)).or_default().entry("aioseo").or_default();
            for (i, k) in [(1, "_aioseo_title"), (2, "_aioseo_description"), (5, "canonical"), (6, "_aioseo_og_title"), (7, "_aioseo_og_description"), (8, "og_image"), (9, "_aioseo_twitter_title"), (10, "_aioseo_twitter_description")] {
                let v = r.str(i);
                if !v.is_empty() {
                    e.entry(k.to_string()).or_insert(v);
                }
            }
            if r.i64(3) == 1 {
                e.insert("_aioseop_noindex".into(), "1".into());
            }
            if r.i64(4) == 1 {
                e.insert("_aioseop_nofollow".into(), "1".into());
            }
            let kp: Value = serde_json::from_str(&r.str(11)).unwrap_or(Value::Null);
            if let Some(k) = kp["focus"]["keyphrase"].as_str() {
                e.insert("_aioseop_keywords".into(), k.to_string());
            }
        }
    }
    let more = raw.len() > MAX_ITEMS;
    let ysep = yoast_sep(app);
    let mut out = BTreeMap::new();
    for (id, by) in raw.into_iter().take(MAX_ITEMS) {
        let Some(post) = app.get_post(id) else { continue };
        let cat_name = |v: &str| v.trim().parse::<i64>().ok().and_then(|t| app.db.row("SELECT name FROM {terms} WHERE term_id = ?", &params![t])).map(|r| r.str(0)).unwrap_or_default();
        let mut s = Seo::default();
        for (plugin, _) in ORDER {
            let Some(m) = by.get(plugin) else { continue };
            let g = |k: &str| m.get(k).cloned().unwrap_or_default();
            if s.source.is_empty() {
                s.source = plugin;
            }
            match *plugin {
                "yoast" => {
                    let primary = cat_name(&g("_yoast_wpseo_primary_category"));
                    set(&mut s.title, &fill(app, &g("_yoast_wpseo_title"), &post, &ysep, &primary));
                    set(&mut s.description, &fill(app, &g("_yoast_wpseo_metadesc"), &post, &ysep, &primary));
                    s.noindex |= g("_yoast_wpseo_meta-robots-noindex") == "1";
                    s.nofollow |= g("_yoast_wpseo_meta-robots-nofollow") == "1";
                    set(&mut s.canonical, &g("_yoast_wpseo_canonical"));
                    set(&mut s.og_title, &fill(app, &g("_yoast_wpseo_opengraph-title"), &post, &ysep, &primary));
                    set(&mut s.og_description, &g("_yoast_wpseo_opengraph-description"));
                    set(&mut s.og_image, &g("_yoast_wpseo_opengraph-image"));
                    set(&mut s.twitter_title, &g("_yoast_wpseo_twitter-title"));
                    set(&mut s.twitter_description, &g("_yoast_wpseo_twitter-description"));
                    set(&mut s.twitter_image, &g("_yoast_wpseo_twitter-image"));
                    set(&mut s.focus_keyword, &g("_yoast_wpseo_focuskw"));
                    set(&mut s.primary_category, &primary);
                }
                "rankmath" => {
                    let primary = cat_name(&g("rank_math_primary_category"));
                    set(&mut s.title, &fill(app, &g("rank_math_title"), &post, "-", &primary));
                    set(&mut s.description, &fill(app, &g("rank_math_description"), &post, "-", &primary));
                    let robots = crate::util::maybe_unserialize(&g("rank_math_robots"));
                    let has = |w: &str| robots.as_array().is_some_and(|a| a.iter().any(|x| x == w)) || robots.as_object().is_some_and(|o| o.values().any(|x| x == w));
                    s.noindex |= has("noindex");
                    s.nofollow |= has("nofollow");
                    set(&mut s.canonical, &g("rank_math_canonical_url"));
                    set(&mut s.og_title, &g("rank_math_facebook_title"));
                    set(&mut s.og_description, &g("rank_math_facebook_description"));
                    set(&mut s.og_image, &g("rank_math_facebook_image"));
                    set(&mut s.twitter_title, &g("rank_math_twitter_title"));
                    set(&mut s.twitter_description, &g("rank_math_twitter_description"));
                    set(&mut s.twitter_image, &g("rank_math_twitter_image"));
                    set(&mut s.focus_keyword, g("rank_math_focus_keyword").split(',').next().unwrap_or(""));
                    set(&mut s.primary_category, &primary);
                }
                "aioseo" => {
                    let t = if g("_aioseo_title").is_empty() { g("_aioseop_title") } else { g("_aioseo_title") };
                    let d = if g("_aioseo_description").is_empty() { g("_aioseop_description") } else { g("_aioseo_description") };
                    set(&mut s.title, &fill(app, &t, &post, "-", ""));
                    set(&mut s.description, &fill(app, &d, &post, "-", ""));
                    s.noindex |= truthy(&g("_aioseop_noindex"));
                    s.nofollow |= truthy(&g("_aioseop_nofollow"));
                    set(&mut s.canonical, &g("canonical"));
                    set(&mut s.og_title, &g("_aioseo_og_title"));
                    set(&mut s.og_description, &g("_aioseo_og_description"));
                    set(&mut s.og_image, &g("og_image"));
                    set(&mut s.twitter_title, &g("_aioseo_twitter_title"));
                    set(&mut s.twitter_description, &g("_aioseo_twitter_description"));
                    set(&mut s.focus_keyword, &g("_aioseop_keywords"));
                }
                "seopress" => {
                    let primary = cat_name(&g("_seopress_robots_primary_cat"));
                    set(&mut s.title, &fill(app, &g("_seopress_titles_title"), &post, "-", &primary));
                    set(&mut s.description, &fill(app, &g("_seopress_titles_desc"), &post, "-", &primary));
                    s.noindex |= g("_seopress_robots_index") == "yes";
                    s.nofollow |= g("_seopress_robots_follow") == "yes";
                    set(&mut s.canonical, &g("_seopress_robots_canonical"));
                    set(&mut s.og_title, &g("_seopress_social_fb_title"));
                    set(&mut s.og_description, &g("_seopress_social_fb_desc"));
                    set(&mut s.og_image, &g("_seopress_social_fb_img"));
                    set(&mut s.twitter_title, &g("_seopress_social_twitter_title"));
                    set(&mut s.twitter_description, &g("_seopress_social_twitter_desc"));
                    set(&mut s.twitter_image, &g("_seopress_social_twitter_img"));
                    set(&mut s.focus_keyword, &g("_seopress_analysis_target_kw"));
                    set(&mut s.primary_category, &primary);
                }
                _ => {
                    set(&mut s.title, &g("_genesis_title"));
                    set(&mut s.description, &g("_genesis_description"));
                    s.noindex |= truthy(&g("_genesis_noindex"));
                    s.nofollow |= truthy(&g("_genesis_nofollow"));
                    set(&mut s.canonical, &g("_genesis_canonical_uri"));
                    set(&mut s.og_title, &g("_open_graph_title"));
                    set(&mut s.og_description, &g("_open_graph_description"));
                    set(&mut s.og_image, &g("_social_image_url"));
                    set(&mut s.twitter_title, &g("_twitter_title"));
                    set(&mut s.twitter_description, &g("_twitter_description"));
                }
            }
        }
        out.insert(id, s);
    }
    (out, more)
}

/// What a conversion writes: (post id, meta key, value), only where RustPress's field is empty.
pub fn seo_writes(app: &App) -> (Vec<(i64, String, String)>, BTreeMap<&'static str, usize>, bool) {
    let (pages, more) = collect(app);
    let mut writes = Vec::new();
    let mut unmapped: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (id, s) in &pages {
        let mut put = |k: &str, v: String| {
            if !v.is_empty() && app.post_meta(*id, k).trim().is_empty() {
                writes.push((*id, k.to_string(), v));
            }
        };
        put(crate::seo::META_TITLE, crate::util::strip_tags(&s.title).chars().take(120).collect());
        put(crate::seo::META_DESCRIPTION, crate::util::strip_tags(&s.description).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect());
        if s.noindex {
            put(crate::seo::META_NOINDEX, "1".into());
        }
        for (name, has) in [
            ("focus keyword", !s.focus_keyword.is_empty()),
            ("nofollow", s.nofollow),
            ("canonical URL", !s.canonical.is_empty()),
            ("Open Graph title", !s.og_title.is_empty()),
            ("Open Graph description", !s.og_description.is_empty()),
            ("Open Graph image", !s.og_image.is_empty()),
            ("Twitter title", !s.twitter_title.is_empty()),
            ("Twitter description", !s.twitter_description.is_empty()),
            ("Twitter image", !s.twitter_image.is_empty()),
            ("primary category", !s.primary_category.is_empty()),
        ] {
            if has {
                *unmapped.entry(name).or_default() += 1;
            }
        }
    }
    (writes, unmapped, more)
}

/// The host of a redirect target that leaves this site (`redirects_found` has already made this
/// site's own addresses relative), lowercased; None for a path on this site.
pub fn off_site_host(to: &str) -> Option<String> {
    let t = to.trim();
    let lower = t.to_ascii_lowercase();
    let rest = ["https://", "http://", "//"].iter().find_map(|p| lower.strip_prefix(p))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("");
    let host = if host.starts_with('[') { host.split_inclusive(']').next().unwrap_or("") } else { host.split(':').next().unwrap_or("") };
    Some(if host.is_empty() { "(no host)".to_string() } else { host.to_string() })
}

/// A redirect found in WordPress: (old path, target, code, from).
pub type Found = (String, String, i64, &'static str);

/// Redirects the plugins and `_wp_old_slug` hold; regular-expression and wildcard rules are
/// counted apart (they need a person).
pub fn redirects_found(app: &App) -> (Vec<Found>, Vec<String>) {
    let mut out: Vec<Found> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let site = |u: &str| -> String {
        let home = app.opt("home");
        let u = u.trim();
        let u = u.strip_prefix(home.trim_end_matches('/')).unwrap_or(u);
        if u.is_empty() {
            "/".into()
        } else {
            u.to_string()
        }
    };
    if table_exists(app, "redirection_items") {
        for r in app.db.rows(&format!("SELECT url, action_data, action_code, regex, action_type, status, match_type FROM {} ORDER BY id LIMIT 50000", plugin_table(app, "redirection_items")), &[]) {
            if r.str(5) != "enabled" {
                continue;
            }
            let (url, data, code) = (r.str(0), r.str(1), r.i64(2));
            if r.i64(3) == 1 || r.str(6) != "url" || !matches!(r.str(4).as_str(), "url" | "error") {
                skipped.push(format!("Redirection: {url} (regex or a condition)"));
                continue;
            }
            let target = if data.trim_start().starts_with("a:") || data.trim_start().starts_with('{') { crate::util::maybe_unserialize(&data)["url"].as_str().unwrap_or("").to_string() } else { data };
            out.push((url, site(&target), if r.str(4) == "error" { 410 } else { code }, "Redirection"));
        }
    }
    if table_exists(app, "rank_math_redirections") {
        for r in app.db.rows(&format!("SELECT sources, url_to, header_code, status FROM {} ORDER BY id LIMIT 50000", plugin_table(app, "rank_math_redirections")), &[]) {
            if r.str(3) != "active" {
                continue;
            }
            for src in crate::util::maybe_unserialize(&r.str(0)).as_array().into_iter().flatten() {
                let pat = src["pattern"].as_str().unwrap_or("");
                if src["comparison"].as_str().unwrap_or("exact") != "exact" {
                    skipped.push(format!("Rank Math: {pat} ({})", src["comparison"].as_str().unwrap_or("")));
                    continue;
                }
                out.push((format!("/{}", pat.trim_start_matches('/')), site(&r.str(1)), r.i64(2), "Rank Math"));
            }
        }
    }
    for opt in ["wpseo-premium-redirects-base", "wpseo-premium-redirects-export-plain"] {
        let v = crate::util::maybe_unserialize(&app.opt(opt));
        let items: Vec<(String, Value)> = match &v {
            Value::Array(a) => a.iter().map(|x| (x["origin"].as_str().unwrap_or("").to_string(), x.clone())).collect(),
            Value::Object(o) => o.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
            _ => Vec::new(),
        };
        for (origin, x) in items {
            if x["format"].as_str().unwrap_or("plain") != "plain" {
                skipped.push(format!("Yoast: {origin} (regex)"));
                continue;
            }
            let code = x["type"].as_i64().or_else(|| x["type"].as_str().and_then(|s| s.parse().ok())).unwrap_or(301);
            out.push((format!("/{}", origin.trim_start_matches('/')), site(x["url"].as_str().unwrap_or("")), code, "Yoast Premium"));
        }
    }
    for r in app.db.rows("SELECT p.ID FROM {posts} p WHERE p.post_type = 'redirect_rule' AND p.post_status = 'publish' ORDER BY p.ID LIMIT 20000", &[]) {
        let id = r.i64(0);
        let m = |k: &str| app.post_meta(id, k);
        if truthy(&m("_redirect_rule_from_regex")) {
            skipped.push(format!("Safe Redirect Manager: {} (regex)", m("_redirect_rule_from")));
            continue;
        }
        out.push((m("_redirect_rule_from"), site(&m("_redirect_rule_to")), m("_redirect_rule_status_code").parse().unwrap_or(301), "Safe Redirect Manager"));
    }
    // Old addresses WordPress remembered after a slug change.
    for r in app
        .db
        .rows("SELECT m.post_id, m.meta_value FROM {postmeta} m JOIN {posts} p ON p.ID = m.post_id WHERE m.meta_key = '_wp_old_slug' AND p.post_status = 'publish' ORDER BY m.meta_id LIMIT 20000", &[])
    {
        let Some(p) = app.get_post(r.i64(0)) else { continue };
        let now = site(&app.permalink(&p));
        let old = r.str(1);
        if old.is_empty() || old == p.name {
            continue;
        }
        let trail = now.ends_with('/');
        let base = now.trim_end_matches('/');
        let Some((dir, last)) = base.rsplit_once('/') else { continue };
        if last != p.name {
            continue;
        }
        out.push((format!("{dir}/{old}{}", if trail { "/" } else { "" }), now, 301, "old slug"));
    }
    out.truncate(MAX_ITEMS);
    skipped.truncate(200);
    (out, skipped)
}

/// What `propose_wp_conversion` shows the owner.
pub fn plan_text(app: &App, what: &str) -> Result<String, String> {
    match what {
        "seo" => {
            let (writes, unmapped, more) = seo_writes(app);
            if writes.is_empty() {
                return Err("No WordPress SEO data to convert (or every page already has its RustPress SEO fields).".into());
            }
            let pages: std::collections::BTreeSet<i64> = writes.iter().map(|w| w.0).collect();
            let mut s = format!(
                "Fill the “Search & sharing” fields of {} page(s) from the WordPress SEO plugin's data ({} value(s)). Fields already set in RustPress are left alone; the plugin's meta is kept.\n",
                pages.len(),
                writes.len()
            );
            for (id, k, v) in writes.iter().take(40) {
                s.push_str(&format!("+ #{id} {k} = {}\n", super::finish::quoted(&v.chars().take(100).collect::<String>())));
            }
            if writes.len() > 40 {
                s.push_str(&format!("…and {} more\n", writes.len() - 40));
            }
            if more {
                s.push_str(&format!("Only the first {MAX_ITEMS} pages; run it again for the rest.\n"));
            }
            if !unmapped.is_empty() {
                s.push_str(&format!(
                    "Not converted (RustPress has no per-page field for them yet; kept in the old meta): {}\n",
                    unmapped.iter().map(|(k, n)| format!("{k} ({n})")).collect::<Vec<_>>().join(", ")
                ));
            }
            Ok(s)
        }
        "redirects" => {
            let (found, skipped) = redirects_found(app);
            if found.is_empty() {
                return Err("No WordPress redirects to import.".into());
            }
            let mut s = format!("Add {} redirect(s) to Tools › Redirects. Old addresses that already redirect are left alone; the plugin's data is kept.\n", found.len());
            // The whole list in numbers, so what is approved is clear past the first 40 lines.
            let hosts: Vec<String> = found.iter().filter_map(|(_, to, _, _)| off_site_host(to)).collect();
            let mut distinct: Vec<&String> = hosts.iter().collect::<BTreeSet<_>>().into_iter().collect();
            distinct.truncate(20);
            s.push_str(&format!("{} in all: {} to this site, {} to other sites", found.len(), found.len() - hosts.len(), hosts.len()));
            if !distinct.is_empty() {
                let n = hosts.iter().collect::<BTreeSet<_>>().len();
                s.push_str(&format!(
                    " ({}{})",
                    distinct.iter().map(|h| super::finish::quoted(h)).collect::<Vec<_>>().join(", "),
                    if n > 20 { format!(", and {} more host(s)", n - 20) } else { String::new() }
                ));
            }
            s.push_str(".\n");
            for (from, to, code, src) in found.iter().take(40) {
                s.push_str(&format!("+ {} → {} ({code}, {src})\n", super::finish::quoted(from), super::finish::quoted(to)));
            }
            if found.len() > 40 {
                s.push_str(&format!("…and {} more\n", found.len() - 40));
            }
            if !skipped.is_empty() {
                s.push_str(&format!(
                    "Not imported (regular expressions or conditions: recreate by hand): {}\n",
                    skipped.iter().take(20).map(|x| super::finish::quoted(x)).collect::<Vec<_>>().join(", ")
                ));
            }
            Ok(s)
        }
        _ => Err("what is seo or redirects.".into()),
    }
}

/// Apply an approved conversion. Returns the message and what undo needs.
pub fn apply(app: &App, what: &str) -> Result<(String, Value), String> {
    match what {
        "seo" => {
            let (writes, _, _) = seo_writes(app);
            let mut done = Vec::new();
            for (id, k, v) in writes {
                app.set_post_meta(id, &k, &v);
                done.push(json!([id, k, v]));
            }
            Ok((format!("Filled {} SEO value(s); the WordPress plugin's meta is kept.", done.len()), json!({"written": done})))
        }
        "redirects" => {
            let (found, _) = redirects_found(app);
            let (mut ids, mut failed) = (Vec::new(), 0);
            for (from, to, code, src) in found {
                if crate::redirects::find(app, &from).is_some() {
                    continue;
                }
                match crate::redirects::save(app, 0, &from, &to, code, &format!("from WordPress ({src})")) {
                    Ok(id) => ids.push(id),
                    Err(_) => failed += 1,
                }
            }
            Ok((
                format!("Added {} redirect(s){}.", ids.len(), if failed > 0 { format!("; {failed} couldn't be added (invalid, looping or pointing at themselves)") } else { String::new() }),
                json!({"redirects": ids}),
            ))
        }
        _ => Err("what is seo or redirects.".into()),
    }
}

/// Undo: remove what the conversion wrote (values the owner changed since are kept).
pub fn undo(app: &App, undo: &Value) -> Result<String, String> {
    let mut n = 0;
    for w in undo["written"].as_array().into_iter().flatten() {
        let (id, k, v) = (w[0].as_i64().unwrap_or(0), w[1].as_str().unwrap_or(""), w[2].as_str().unwrap_or(""));
        if k.starts_with("_rp_seo_") && app.post_meta(id, k) == v {
            app.delete_post_meta(id, k);
            n += 1;
        }
    }
    for id in undo["redirects"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
        if crate::redirects::delete(app, id)? {
            n += 1;
        }
    }
    Ok(format!("Removed {n} converted value(s)."))
}
