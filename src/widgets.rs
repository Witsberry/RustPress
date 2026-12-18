//! Widgets (widgets.php), stored the way WordPress 5.8+ stores block widgets: the
//! `sidebars_widgets` option maps each sidebar to widget ids like `block-3`, and
//! `widget_block` holds each widget's block markup. Rendering runs the blocks, so a widget is
//! anything a block can be: search, latest posts, categories, archives, text, HTML…

use crate::app::App;
use serde_json::{json, Map, Value};

/// Sidebars the theme offers ("Sidebars:" in style.css) or the default one.
pub fn sidebars(app: &App) -> Vec<(String, String)> {
    if let Some(t) = crate::themes::active(app) {
        let mut texts = vec![std::fs::read_to_string(t.dir.join("style.css")).unwrap_or_default()];
        if !t.template.is_empty() {
            texts.push(std::fs::read_to_string(app.cfg.themes_dir().join(&t.template).join("style.css")).unwrap_or_default());
        }
        for text in texts {
            if let Some(line) = text.lines().find(|l| l.trim_start().to_lowercase().starts_with("sidebars:")) {
                let list: Vec<(String, String)> = line
                    .splitn(2, ':')
                    .nth(1)
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|p| {
                        let (k, v) = p.split_once('=')?;
                        Some((k.trim().to_string(), v.trim().to_string()))
                    })
                    .collect();
                if !list.is_empty() {
                    return list;
                }
            }
        }
    }
    vec![("sidebar-1".into(), "Blog Sidebar".into())]
}

/// Ready-made widgets offered in the admin, as block markup.
pub fn presets() -> Vec<(&'static str, &'static str, String)> {
    let titled = |title: &str, inner: &str| {
        format!("<!-- wp:heading {{\"level\":2,\"className\":\"widget-title\"}} -->\n<h2 class=\"wp-block-heading widget-title\">{title}</h2>\n<!-- /wp:heading -->\n{inner}")
    };
    vec![
        ("search", "Search", "<!-- wp:search /-->".to_string()),
        ("recent-posts", "Recent Posts", titled("Recent Posts", "<!-- wp:latest-posts {\"postsToShow\":5} /-->")),
        ("recent-comments", "Recent Comments", titled("Recent Comments", "<!-- wp:latest-comments {\"commentsToShow\":5} /-->")),
        ("archives", "Archives", titled("Archives", "<!-- wp:archives /-->")),
        ("categories", "Categories", titled("Categories", "<!-- wp:categories /-->")),
        ("tag-cloud", "Tag Cloud", titled("Tags", "<!-- wp:tag-cloud /-->")),
        ("text", "Text", "<!-- wp:paragraph -->\n<p>Write something here.</p>\n<!-- /wp:paragraph -->".to_string()),
        ("html", "Custom HTML", "<!-- wp:html -->\n<div>Custom HTML</div>\n<!-- /wp:html -->".to_string()),
    ]
}

fn sidebars_widgets(app: &App) -> Map<String, Value> {
    match app.opt_json("sidebars_widgets") {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn widget_blocks(app: &App) -> Map<String, Value> {
    match app.opt_json("widget_block") {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// The widgets in a sidebar: (widget id, block markup). Only block widgets are understood;
/// classic widgets from an old WordPress database are listed as unsupported.
pub fn widgets(app: &App, sidebar: &str) -> Vec<(String, String)> {
    let blocks = widget_blocks(app);
    sidebars_widgets(app)
        .get(sidebar)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|w| w.as_str())
                .map(|w| {
                    let content = w
                        .strip_prefix("block-")
                        .and_then(|n| blocks.get(n))
                        .and_then(|b| b["content"].as_str())
                        .map(String::from)
                        .unwrap_or_else(|| format!("<!-- wp:html -->\n<p><em>Classic widget “{w}” isn’t supported; replace it with a block.</em></p>\n<!-- /wp:html -->"));
                    (w.to_string(), content)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_configured(app: &App, sidebar: &str) -> bool {
    sidebars_widgets(app).contains_key(sidebar)
}

/// Replace a sidebar's widgets with these block contents, in order.
pub fn save(app: &App, sidebar: &str, contents: &[String]) {
    let mut blocks = widget_blocks(app);
    let mut map = sidebars_widgets(app);
    // Drop this sidebar's old widgets from widget_block.
    if let Some(old) = map.get(sidebar).and_then(|v| v.as_array()) {
        for w in old.iter().filter_map(|w| w.as_str()) {
            if let Some(n) = w.strip_prefix("block-") {
                blocks.remove(n);
            }
        }
    }
    let mut next = blocks.keys().filter_map(|k| k.parse::<i64>().ok()).max().unwrap_or(1) + 1;
    let mut ids = Vec::new();
    // As WP_Widget_Block::update: raw HTML only from people allowed to post it.
    let uid = crate::app::current_user_id();
    let filter = uid > 0 && !app.user_can(uid, "unfiltered_html", None);
    for c in contents.iter().filter(|c| !c.trim().is_empty()) {
        let c = if filter { crate::util::kses(c) } else { c.clone() };
        blocks.insert(next.to_string(), json!({"content": c}));
        ids.push(json!(format!("block-{next}")));
        next += 1;
    }
    blocks.insert("_multiwidget".into(), json!(1));
    map.insert(sidebar.to_string(), Value::Array(ids));
    map.entry("wp_inactive_widgets").or_insert(json!([]));
    map.insert("array_version".into(), json!(3));
    app.update_option_json("widget_block", &Value::Object(blocks));
    app.update_option_json("sidebars_widgets", &Value::Object(map));
}

/// dynamic_sidebar(): each widget wrapped like WordPress does.
pub fn render(app: &App, sidebar: &str) -> String {
    // A sidebar looks the same on every page for visitors (latest posts, categories, archives):
    // kept until content or settings change, at most a minute. Only when it ran no plugin
    // code, which could depend on the page or the visitor; never for a visitor with a RustPress
    // cookie (a protected post's password shows its excerpt to them only).
    let personal = crate::app::REQUEST_COOKIES.with(|c| crate::pagecache::personal_cookie(c.borrow().keys()));
    let key = (crate::app::current_user_id() == 0 && !personal && crate::themes::preview_project(app).is_none())
        .then(|| format!("{}|{}|{}|{}|{}|{sidebar}", app.db.description, app.db.prefix, app.home_url("/"), app.opt("stylesheet"), crate::safe_mode::active()));
    if let Some(html) = key.as_deref().and_then(kept) {
        return html;
    }
    let generation = crate::cache::page_generation();
    let calls = crate::plugins::calls_so_far();
    let html: String = widgets(app, sidebar)
        .iter()
        .map(|(id, content)| format!("<section id=\"{}\" class=\"widget widget_block\">{}</section>", crate::util::esc_attr(id), crate::blocks::do_blocks(app, content)))
        .collect();
    if let Some(key) = key.filter(|_| crate::plugins::calls_so_far() == calls) {
        keep(key, generation, &html);
    }
    html
}

type Kept = std::collections::HashMap<String, (i64, std::time::Instant, String)>;
static KEPT: std::sync::LazyLock<parking_lot::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);

fn kept(key: &str) -> Option<String> {
    let generation = crate::cache::page_generation();
    let kept = KEPT.lock();
    let (g, at, html) = kept.get(key)?;
    (*g == generation && at.elapsed() < std::time::Duration::from_secs(60)).then(|| html.clone())
}

/// Kept under the generation read before it was rendered: a change meanwhile leaves it stale.
fn keep(key: String, generation: i64, html: &str) {
    let mut kept = KEPT.lock();
    if kept.len() >= 64 {
        kept.clear();
    }
    kept.insert(key, (generation, std::time::Instant::now(), html.to_string()));
}

/// The widgets a fresh site starts with.
fn defaults() -> [String; 5] {
    let p = presets();
    let pick = |k: &str| p.iter().find(|(id, _, _)| *id == k).map(|(_, _, c)| c.clone()).unwrap_or_default();
    ["search", "recent-posts", "recent-comments", "archives", "categories"].map(pick)
}

/// The default sidebar of a fresh site (the same widgets the theme showed before).
pub fn install_defaults(app: &App) {
    save(app, "sidebar-1", &defaults());
}

/// The owner hasn't chosen this sidebar's widgets: none set, or still a fresh site's.
pub fn unchosen(app: &App, sidebar: &str) -> bool {
    !is_configured(app, sidebar) || (sidebar == "sidebar-1" && widgets(app, sidebar).into_iter().map(|(_, c)| c).collect::<Vec<_>>() == defaults())
}

#[cfg(test)]
mod tests {
    #[test]
    fn widget_html_needs_unfiltered_html() {
        let app = crate::testsite::site_with("widgets-kses", |c| c.disallow_unfiltered_html = true);
        let admin = app.get_user_by("login", "admin").unwrap().id;
        crate::app::set_current_user(admin);
        super::save(&app, "sidebar-1", &["<p>Hi</p><script>alert(1)</script>".to_string()]);
        crate::app::set_current_user(0);
        let html = super::render(&app, "sidebar-1");
        assert!(html.contains("Hi") && !html.contains("<script"), "{html}");
    }

    /// A visitor's sidebar is kept until content changes, never for a signed-in user, and shows
    /// a new post at once.
    #[test]
    fn sidebar_kept_for_visitors_until_content_changes() {
        let app = crate::testsite::site("widgets-kept");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        crate::app::set_current_user(admin);
        super::save(&app, "sidebar-1", &["<!-- wp:latest-posts /-->".to_string()]);
        crate::app::set_current_user(0);
        let first = super::render(&app, "sidebar-1");
        let key = format!("{}|{}|{}|{}|{}|sidebar-1", app.db.description, app.db.prefix, app.home_url("/"), app.opt("stylesheet"), crate::safe_mode::active());
        // Kept (other tests' writes move the generation meanwhile: try a few times).
        let kept = (0..50).any(|_| {
            super::render(&app, "sidebar-1");
            super::kept(&key).is_some_and(|h| h == first)
        });
        assert!(kept, "a visitor's sidebar is kept");
        app.save_post(crate::posts::PostInput { title: Some("Brand New Widget Post".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        let after = super::render(&app, "sidebar-1");
        assert!(after.contains("Brand New Widget Post"), "a new post shows at once: {after}");
        // A sidebar that ran plugin code (a plugin's shortcode) isn't kept.
        // A sidebar that ran plugin code (here a title filter) isn't kept: it could depend on
        // the page or the visitor.
        let dir = app.cfg.plugins_dir().join("zz-widget-title");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), r#"{"name": "ZZ Widget Title", "runtime": "js", "entry": "plugin.js"}"#).unwrap();
        std::fs::write(dir.join("plugin.js"), "const wp = require('rustpress')();\nwp.addFilter('the_title', (v) => v + '!', 10);\nwp.run();").unwrap();
        app.plugins.activate(&app, "zz-widget-title").unwrap();
        let calls = crate::plugins::calls_so_far();
        let html = super::render(&app, "sidebar-1");
        assert!(crate::plugins::calls_so_far() > calls && html.contains("Brand New Widget Post!"), "{html}");
        assert!(super::kept(&key).is_none(), "not kept");
        app.plugins.deactivate(&app, "zz-widget-title");
        // Signed in: rendered for the user, never from the store.
        super::keep(key.clone(), crate::cache::page_generation(), "KEPT");
        crate::app::set_current_user(admin);
        assert_ne!(super::render(&app, "sidebar-1"), "KEPT");
        crate::app::set_current_user(0);
    }

    /// A visitor who entered a protected post's password sees its excerpt; that sidebar is never
    /// kept, so the next visitor (no password) can't be served it.
    #[test]
    fn protected_excerpt_never_kept_for_others() {
        let app = crate::testsite::site("widgets-postpass");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        crate::app::set_current_user(admin);
        super::save(&app, "sidebar-1", &[r#"<!-- wp:latest-posts {"displayPostContent":true,"postsToShow":20} /-->"#.to_string()]);
        app.save_post(crate::posts::PostInput {
            title: Some("Locked".into()),
            content: Some("<p>Secret zebra words.</p>".into()),
            password: Some("pw".into()),
            status: Some("publish".into()),
            ..Default::default()
        })
        .unwrap();
        crate::app::set_current_user(0);
        let key = format!("{}|{}|{}|{}|{}|sidebar-1", app.db.description, app.db.prefix, app.home_url("/"), app.opt("stylesheet"), crate::safe_mode::active());
        let cookies = |on: bool| {
            crate::app::REQUEST_COOKIES.with(|c| {
                let mut c = c.borrow_mut();
                c.clear();
                if on {
                    c.insert(crate::login::postpass_cookie(&app), crate::login::postpass_sig(&app, "pw"));
                }
            })
        };
        cookies(true);
        let theirs = super::render(&app, "sidebar-1");
        assert!(theirs.contains("Secret zebra"), "the visitor with the password sees it: {theirs}");
        assert!(super::kept(&key).is_none_or(|h| !h.contains("Secret zebra")), "not kept");
        // Even something kept earlier isn't served to a visitor with a cookie.
        super::keep(key.clone(), crate::cache::page_generation(), "KEPT");
        assert_ne!(super::render(&app, "sidebar-1"), "KEPT");
        cookies(false);
        let others = super::render(&app, "sidebar-1");
        assert!(!others.contains("Secret zebra"), "{others}");
    }
}
