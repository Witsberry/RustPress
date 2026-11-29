//! Installation (wp-admin/install.php, wp_install(), populate_options(), wp_install_defaults()).

use crate::app::{App, DB_VERSION};
use crate::posts::PostInput;
use crate::util;
use serde_json::json;

pub struct InstallInput {
    pub url: String,
    pub title: String,
    pub admin_user: String,
    pub admin_password: String,
    pub admin_email: String,
    pub public: bool,
    pub sample_content: bool,
}

/// populate_options(): the defaults a fresh WordPress site starts with.
fn default_options(url: &str, title: &str, email: &str, public: bool) -> Vec<(&'static str, String)> {
    let s = |v: &str| v.to_string();
    vec![
        ("siteurl", s(url)),
        ("home", s(url)),
        ("blogname", s(title)),
        ("blogdescription", s("")),
        ("users_can_register", s("0")),
        ("admin_email", s(email)),
        ("start_of_week", s("1")),
        ("use_balanceTags", s("0")),
        ("use_smilies", s("1")),
        ("require_name_email", s("1")),
        ("comments_notify", s("1")),
        ("posts_per_rss", s("10")),
        ("rss_use_excerpt", s("0")),
        ("mailserver_url", s("mail.example.com")),
        ("default_category", s("1")),
        ("default_comment_status", s("open")),
        ("default_ping_status", s("open")),
        ("default_pingback_flag", s("1")),
        ("posts_per_page", s("10")),
        ("date_format", s("F j, Y")),
        ("time_format", s("g:i a")),
        ("links_updated_date_format", s("F j, Y g:i a")),
        ("comment_moderation", s("0")),
        ("moderation_notify", s("1")),
        ("permalink_structure", s("/%year%/%monthnum%/%day%/%postname%/")),
        ("hack_file", s("0")),
        ("blog_charset", s("UTF-8")),
        ("moderation_keys", s("")),
        ("active_plugins", s("a:0:{}")),
        ("category_base", s("")),
        ("ping_sites", s("")),
        ("comment_max_links", s("2")),
        ("gmt_offset", s("0")),
        ("default_email_category", s("1")),
        ("recently_edited", s("")),
        ("template", s(crate::themes::DEFAULT_THEME)),
        ("stylesheet", s(crate::themes::DEFAULT_THEME)),
        ("current_theme", s("Twenty Rust")),
        ("comment_registration", s("0")),
        ("html_type", s("text/html")),
        ("use_trackback", s("0")),
        ("default_role", s("subscriber")),
        ("db_version", DB_VERSION.to_string()),
        ("uploads_use_yearmonth_folders", s("1")),
        ("upload_path", s("")),
        ("blog_public", s(if public { "1" } else { "0" })),
        ("default_link_category", s("2")),
        ("show_on_front", s("posts")),
        ("tag_base", s("")),
        ("show_avatars", s("1")),
        ("avatar_rating", s("G")),
        ("upload_url_path", s("")),
        ("thumbnail_size_w", s("150")),
        ("thumbnail_size_h", s("150")),
        ("thumbnail_crop", s("1")),
        ("medium_size_w", s("300")),
        ("medium_size_h", s("300")),
        ("avatar_default", s("mystery")),
        ("large_size_w", s("1024")),
        ("large_size_h", s("1024")),
        ("image_default_link_type", s("none")),
        ("image_default_size", s("")),
        ("image_default_align", s("")),
        ("close_comments_for_old_posts", s("0")),
        ("close_comments_days_old", s("14")),
        ("thread_comments", s("1")),
        ("thread_comments_depth", s("5")),
        ("page_comments", s("0")),
        ("comments_per_page", s("50")),
        ("default_comments_page", s("newest")),
        ("comment_order", s("asc")),
        ("sticky_posts", s("a:0:{}")),
        ("timezone_string", s("")),
        ("page_for_posts", s("0")),
        ("page_on_front", s("0")),
        ("default_post_format", s("0")),
        ("link_manager_enabled", s("0")),
        ("finished_splitting_shared_terms", s("1")),
        ("site_icon", s("0")),
        ("medium_large_size_w", s("768")),
        ("medium_large_size_h", s("0")),
        ("wp_page_for_privacy_policy", s("0")),
        ("show_comments_cookies_opt_in", s("1")),
        ("admin_email_lifespan", s("0")),
        ("disallowed_keys", s("")),
        ("comment_previously_approved", s("1")),
        ("auto_plugin_theme_update_emails", s("a:0:{}")),
        ("auto_update_core_dev", s("enabled")),
        ("auto_update_core_minor", s("enabled")),
        ("auto_update_core_major", s("enabled")),
        ("wp_force_deactivated_plugins", s("a:0:{}")),
        ("wp_attachment_pages_enabled", s("0")),
        ("empty_trash_days", s("30")),
    ]
}

/// wp_install()
pub fn install(app: &App, input: &InstallInput) -> Result<i64, String> {
    if app.is_installed() {
        return Err("Already installed. To reinstall, clear your database tables first.".into());
    }
    if input.title.trim().is_empty() {
        return Err("Please provide a site title.".into());
    }
    if let Some(e) = crate::password::problem(&input.admin_password, &[&input.admin_user, &input.admin_email, &input.title]) {
        return Err(e);
    }
    app.db.create_schema()?;
    let url = input.url.trim_end_matches('/').to_string();
    for (k, v) in default_options(&url, input.title.trim(), &input.admin_email, input.public) {
        if app.db.query_i64("SELECT COUNT(*) FROM {options} WHERE option_name=?1", &crate::db::params![k]) == 0 {
            let _ = app.db.insert("INSERT INTO {options} (option_name, option_value, autoload) VALUES (?1, ?2, 'yes')", &crate::db::params![k, v]);
        }
    }
    let roles_key = format!("{}user_roles", app.db.prefix);
    let _ = app.db.insert("INSERT INTO {options} (option_name, option_value, autoload) VALUES (?1, ?2, 'yes')", &crate::db::params![roles_key, util::php_serialize(&crate::users::default_roles())]);
    app.reload_options();

    crate::themes::ensure_bundled(app);
    crate::plugins::ensure_bundled(app);
    crate::plugins::write_bundled_plugins(app);

    let admin_id = app.insert_user(&input.admin_user, &input.admin_email, &input.admin_password, "administrator", "")?;
    crate::app::set_current_user(admin_id);

    // wp_install_defaults(): the default category, a first post, a comment and a page.
    let cat = app.insert_term("Uncategorized", "category", "uncategorized", "", 0)?;
    app.update_option("default_category", &cat.term_id.to_string());
    if input.sample_content {
        sample_content(app, admin_id, cat.term_id)?;
    }
    crate::widgets::install_defaults(app);
    app.update_option("fresh_site", "1");
    app.update_option("initial_db_version", &DB_VERSION.to_string());
    crate::app::set_current_user(0);
    Ok(admin_id)
}

/// Extra content for the demo site (`wp-rs demo`): categories, posts, pages and a comment.
pub fn demo_content(app: &App) -> Result<(), String> {
    let author = 1;
    crate::app::set_current_user(author);
    app.update_option("blogdescription", "Fast, AI-native publishing");
    app.update_option("permalink_structure", "/%postname%/");
    let engine = app.insert_term("Engine", "category", "", "How the Rust core works.", 0)?.term_id;
    let plugins = app.insert_term("Plugins", "category", "", "Extending the site in any language.", 0)?.term_id;
    let guides = app.insert_term("Guides", "category", "", "Step-by-step help.", 0)?.term_id;
    let day = |n: i64| util::mysql(&(util::now_local(app.gmt_offset()) - chrono::Duration::days(n)));
    let post = |title: &str, cat: i64, tags: &str, days: i64, body: &str| -> Result<i64, String> {
        let tag_ids = app.term_ids_from_names(tags, "post_tag");
        app.save_post(PostInput {
            post_type: Some("post".into()),
            title: Some(title.into()),
            content: Some(body.into()),
            status: Some("publish".into()),
            date: Some(day(days)),
            terms: vec![("category".into(), vec![cat]), ("post_tag".into(), tag_ids)],
            ..Default::default()
        })
    };
    let p1 = post(
        "Plugins in any language",
        plugins,
        "php, webassembly, javascript",
        1,
        "<!-- wp:paragraph -->\n<p>Every plugin talks to the core with the same small JSON protocol. Pick the runtime that suits it:</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:list -->\n<ul class=\"wp-block-list\"><li><strong>WebAssembly</strong> — runs sandboxed inside the core, with a fuel limit.</li><li><strong>Process</strong> — PHP, Python, Node or any program, started per request.</li><li><strong>HTTP service</strong> — a long-running server in any language.</li></ul>\n<!-- /wp:list -->\n\n<!-- wp:paragraph -->\n<p>Classic PHP plugins keep working: <code>add_filter</code>, <code>add_action</code> and <code>add_shortcode</code> are provided. This line comes from one: [hello name=\"reader\"]. And this one from WebAssembly: [wasm_hello]</p>\n<!-- /wp:paragraph -->",
    )?;
    post(
        "One core, four databases",
        engine,
        "database, mysql, postgresql",
        3,
        "<!-- wp:paragraph -->\n<p>The same site runs on SQLite, MySQL, MariaDB or PostgreSQL. Choose with one line in <code>rp-config.toml</code>.</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:html -->\n<table><thead><tr><th>Database</th><th>Address</th></tr></thead><tbody><tr><td>SQLite (default)</td><td><code>sqlite://rp-content/database.sqlite</code></td></tr><tr><td>MySQL</td><td><code>mysql://user:pass@host/db</code></td></tr><tr><td>MariaDB</td><td><code>mariadb://user:pass@host/db</code></td></tr><tr><td>PostgreSQL</td><td><code>postgres://user:pass@host/db</code></td></tr></tbody></table>\n<!-- /wp:html -->\n\n<!-- wp:paragraph -->\n<p>On MySQL and MariaDB it uses WordPress's own tables, so an existing WordPress database works as it is — and stays readable by PHP WordPress.</p>\n<!-- /wp:paragraph -->",
    )?;
    post(
        "Talking to the REST API",
        guides,
        "rest-api",
        5,
        "<!-- wp:paragraph -->\n<p>The REST API keeps the familiar routes and shapes, so headless front ends and apps work unchanged.</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:code -->\n<pre class=\"wp-block-code\"><code>curl https://example.com/rp-json/wp/v2/posts?per_page=3\ncurl -u admin:\"xxxx xxxx xxxx xxxx\" -X POST \\\n  -d 'title=Hello&amp;status=publish' https://example.com/rp-json/wp/v2/posts</code></pre>\n<!-- /wp:code -->\n\n<!-- wp:quote -->\n<blockquote class=\"wp-block-quote\"><p>Application passwords, login cookies with nonces and plugin tokens are all supported.</p></blockquote>\n<!-- /wp:quote -->",
    )?;
    post(
        "Themes and the template hierarchy",
        guides,
        "themes",
        8,
        "<!-- wp:paragraph -->\n<p>A theme is a folder with a <code>style.css</code> header and HTML templates. The core picks the most specific template first — <code>single-post-my-slug</code>, then <code>single-post</code>, <code>single</code>, <code>singular</code> and finally <code>index</code> — exactly like WordPress.</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:paragraph -->\n<p>Child themes override only the files they contain. Switch between the bundled light and dark themes under Appearance.</p>\n<!-- /wp:paragraph -->",
    )?;
    let about = app.save_post(PostInput {
        post_type: Some("page".into()),
        title: Some("About".into()),
        content: Some("<!-- wp:paragraph -->\n<p>This site is a demo of RustPress, a publishing core written in Rust: posts, pages, comments, users, themes, the REST API and plugins in any language.</p>\n<!-- /wp:paragraph -->".into()),
        status: Some("publish".into()),
        menu_order: Some(1),
        ..Default::default()
    })?;
    app.save_post(PostInput {
        post_type: Some("page".into()),
        title: Some("Roadmap".into()),
        content: Some("<!-- wp:list -->\n<ul class=\"wp-block-list\"><li>Image sizes and cropping</li><li>Navigation menus and widgets</li><li>Multisite networks</li><li>Translations</li></ul>\n<!-- /wp:list -->".into()),
        status: Some("publish".into()),
        parent: Some(about),
        menu_order: Some(2),
        ..Default::default()
    })?;
    let now_local = util::mysql(&util::now_local(app.gmt_offset()));
    let now_gmt = util::mysql(&util::now_gmt());
    let _ = app.db.insert(
        "INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_date, comment_date_gmt, comment_content, comment_approved, comment_type) VALUES (?1,'Sam',?2,'',?3,?4,?5,'1','comment')",
        &crate::db::params![p1, "sam@example.com", now_local, now_gmt, "Writing a plugin in Python took five minutes. Nice!"],
    );
    app.update_comment_count(p1);
    crate::app::set_current_user(0);
    Ok(())
}

fn sample_content(app: &App, author: i64, cat: i64) -> Result<(), String> {
    let first = app.save_post(PostInput {
        post_type: Some("post".into()),
        title: Some("Hello world!".into()),
        content: Some("<!-- wp:paragraph -->\n<p>Welcome to your new site, running on a Rust core. This is your first post. Edit or delete it, then start writing!</p>\n<!-- /wp:paragraph -->".into()),
        status: Some("publish".into()),
        author: Some(author),
        terms: vec![("category".into(), vec![cat])],
        ..Default::default()
    })?;
    let now_local = util::mysql(&util::now_local(app.gmt_offset()));
    let now_gmt = util::mysql(&util::now_gmt());
    let _ = app.db.insert(
        "INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_date, comment_date_gmt, comment_content, comment_approved, comment_type) VALUES (?1,'A Commenter','commenter@example.com','',?2,?3,?4,'1','comment')",
        &crate::db::params![first, now_local, now_gmt, "Hi, this is a comment.\nTo get started with moderating, editing, and deleting comments, visit the Comments screen in the dashboard."],
    );
    app.update_comment_count(first);
    let page = app.save_post(PostInput {
        post_type: Some("page".into()),
        title: Some("Sample Page".into()),
        content: Some(
            "<!-- wp:paragraph -->\n<p>This is an example page. It's different from a blog post because it stays in one place and shows up in your site navigation. Most people start with an About page that introduces them to visitors.</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:quote -->\n<blockquote class=\"wp-block-quote\"><p>Shortcodes from plugins work here too: [hello name=\"visitor\"] [wasm_hello]</p></blockquote>\n<!-- /wp:quote -->"
                .into(),
        ),
        status: Some("publish".into()),
        author: Some(author),
        ..Default::default()
    })?;
    let _ = page;
    let _ = app.save_post(PostInput {
        post_type: Some("page".into()),
        title: Some("Privacy Policy".into()),
        content: Some("<!-- wp:heading -->\n<h2>Who we are</h2>\n<!-- /wp:heading -->\n<!-- wp:paragraph -->\n<p>Our website address is: [site_url]. Describe here what data you collect and why.</p>\n<!-- /wp:paragraph -->".replace("[site_url]", &app.home_url("/"))),
        status: Some("draft".into()),
        author: Some(author),
        ..Default::default()
    })?;
    // Activate the example plugins that need nothing extra (PHP and WebAssembly).
    for slug in ["hello-php", "wasm-hello"] {
        if let Err(e) = app.plugins.activate(app, slug) {
            app.log(&format!("example plugin {slug} not activated: {e}"));
        }
    }
    let _ = json!(null);
    Ok(())
}
