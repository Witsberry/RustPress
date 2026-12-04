//! `rp bench`: a reproducible benchmark. By default it builds a throwaway site in a temporary
//! folder (SQLite; posts, comments, terms and a few pages, the same every run), then sends a set
//! of requests through the core's request handler (`server::dispatch`, the code every request
//! runs after the HTTP layer) on several threads, and reports requests per second, latency
//! percentiles and peak memory.
//!
//! With `--root DIR` it measures an existing site instead, opened read-only: nothing is seeded
//! and nothing is written (the signed-in admin test is skipped, since signing in writes a session).
//!
//! The HTTP layer (axum, sockets) is not measured: the numbers are what the core can do, the
//! ceiling a real server approaches.

use crate::app::{App, AppRef};
use crate::db::params;
use crate::http::{Req, Resp};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

pub struct Options {
    pub posts: usize,
    pub comments: usize,
    pub requests: usize,
    pub concurrency: usize,
    /// An existing site to measure (read-only). None: a seeded throwaway site.
    pub root: Option<PathBuf>,
    /// Also every other kind of page, REST route and admin screen (`--all`), each with a
    /// quarter of `requests`.
    pub all: bool,
    /// Only these tests (`--only a,b`; with `--all`, any of them). Empty: every test.
    pub only: Vec<String>,
    /// Keep the seeded site in this folder instead of deleting it (`--keep DIR`), to serve it
    /// with `rp serve --root DIR` and measure over HTTP.
    pub keep: Option<PathBuf>,
    /// Seed into this MySQL or PostgreSQL database instead of SQLite (`--database URL`), under
    /// a new random table prefix whose tables are dropped afterwards.
    pub database: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options { posts: 10_000, comments: 50_000, requests: 2_000, concurrency: 8, root: None, all: false, only: Vec::new(), keep: None, database: None }
    }
}

/// The word the seeded search looks for: in every 20th post.
const SEARCH_WORD: &str = "lighthouse";
const WORDS: &[&str] = &[
    "river", "stone", "garden", "window", "morning", "letter", "harbor", "bridge", "candle", "forest", "silver", "market", "winter", "meadow", "pocket", "ladder", "thunder", "orchard", "canvas",
    "anchor", "valley", "compass", "lantern", "pebble", "summer", "mirror", "basket", "violet", "copper", "island", "feather", "marble", "kettle", "ribbon", "saddle", "timber", "velvet", "willow",
    "harvest", "quiet",
];

/// A small deterministic generator (the same text every run, no dependency).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn words(&mut self, n: usize) -> String {
        (0..n).map(|_| WORDS[self.next() as usize % WORDS.len()]).collect::<Vec<_>>().join(" ")
    }
}

thread_local! {
    static ONLY: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Run the benchmark; the report as JSON (see HOSTING.md, "Benchmarks").
pub fn run(opts: &Options) -> Result<Value, String> {
    ONLY.with(|o| *o.borrow_mut() = opts.only.clone());
    let requests = opts.requests.max(1);
    let concurrency = opts.concurrency.clamp(1, 256);
    let started = Instant::now();
    let (app, throwaway) = match &opts.root {
        Some(root) => (open_existing(root)?, None),
        None => {
            if opts.database.as_deref().is_some_and(|u| !(u.starts_with("mysql://") || u.starts_with("postgres://") || u.starts_with("postgresql://"))) {
                return Err("--database takes a mysql:// or postgres:// address".into());
            }
            if opts.keep.is_some() && opts.database.is_some() {
                return Err("--keep works with the SQLite site only".into());
            }
            let (app, dir) = seed(opts.posts, opts.comments, opts.database.as_deref())?;
            (app, Some(dir))
        }
    };
    let seed_seconds = started.elapsed().as_secs_f64();
    let result = measure(&app, requests, concurrency, throwaway.is_some(), opts.all);
    app.plugins.stop_all();
    if opts.database.is_some() && opts.root.is_none() {
        drop_bench_tables(&app);
    }
    drop(app);
    if let Some(dir) = throwaway {
        // Kept only in a new folder: an existing one is never replaced.
        let kept = opts.keep.as_ref().map(|to| match to.exists() {
            true => Err(format!("{} already exists; the seeded site wasn't kept", to.display())),
            false => std::fs::rename(&dir, to).map_err(|e| format!("can't keep the site in {}: {e}", to.display())),
        });
        if !matches!(kept, Some(Ok(()))) {
            let _ = std::fs::remove_dir_all(&dir);
        }
        if let Some(Err(e)) = kept {
            return Err(e);
        }
    }
    let (scenarios, info) = result?;
    Ok(json!({
        "rustpress": crate::app::VERSION,
        "method": "in-process (server::dispatch on worker threads; no HTTP layer)",
        "site": if opts.root.is_some() { "existing (read-only)" } else { "seeded" },
        "database": info.database,
        "posts": info.posts,
        "comments": info.comments,
        "requests": requests,
        "concurrency": concurrency,
        "setup_seconds": round(seed_seconds),
        "peak_rss_kb": peak_rss_kb(),
        "scenarios": scenarios,
    }))
}

/// The JSON report as a table.
pub fn print_text(r: &Value) {
    println!(
        "RustPress {} bench: {} site, {}, {} posts, {} comments",
        r["rustpress"].as_str().unwrap_or(""),
        r["site"].as_str().unwrap_or(""),
        r["database"].as_str().unwrap_or(""),
        r["posts"],
        r["comments"]
    );
    println!("{} requests per test at concurrency {}, {}", r["requests"], r["concurrency"], r["method"].as_str().unwrap_or(""));
    println!("Setup took {:.1} s.\n", r["setup_seconds"].as_f64().unwrap_or(0.0));
    println!("{:<20} {:>10} {:>9} {:>9} {:>9} {:>7}", "test", "req/s", "p50 ms", "p95 ms", "p99 ms", "errors");
    for s in r["scenarios"].as_array().into_iter().flatten() {
        let name = s["name"].as_str().unwrap_or("");
        if let Some(why) = s["skipped"].as_str() {
            if why != "not in --only" {
                println!("{name:<20} skipped: {why}");
            }
            continue;
        }
        let f = |k: &str| s[k].as_f64().unwrap_or(0.0);
        println!("{name:<20} {:>10.0} {:>9.2} {:>9.2} {:>9.2} {:>7}", f("rps"), f("p50_ms"), f("p95_ms"), f("p99_ms"), s["errors"]);
    }
    match r["peak_rss_kb"].as_u64() {
        Some(kb) => println!("\nPeak memory (VmHWM, the whole run including setup): {:.1} MB", kb as f64 / 1024.0),
        None => println!("\nPeak memory: not available on this system"),
    }
}

/// An existing site, read-only: its config must exist (nothing is created).
fn open_existing(root: &std::path::Path) -> Result<AppRef, String> {
    if !root.join("rp-config.toml").is_file() && !root.join("wp-config.toml").is_file() {
        return Err(format!("{} has no rp-config.toml: not a RustPress site", root.display()));
    }
    let mut cfg = crate::config::Config::load_or_create(root).map_err(|e| e.to_string())?;
    cfg.read_only = true;
    let app = App::new(cfg).map_err(|e| e.to_string())?;
    crate::server::start_local_host_api(app.clone());
    Ok(app)
}

static SITES: AtomicUsize = AtomicUsize::new(0);

/// Drop the seeded site's tables (only those with its own random `rpbench…_` prefix).
fn drop_bench_tables(app: &App) {
    let prefix = app.db.prefix.clone();
    if !prefix.starts_with("rpbench") {
        return;
    }
    let q = match app.db.dialect {
        crate::db::Dialect::Mysql => "SELECT table_name FROM information_schema.tables WHERE table_schema=DATABASE()",
        crate::db::Dialect::Postgres => "SELECT table_name FROM information_schema.tables WHERE table_schema=current_schema()",
        crate::db::Dialect::Sqlite => return,
    };
    for name in app.db.rows(q, &[]).iter().map(|r| r.str(0)).filter(|n| n.starts_with(&prefix)) {
        let _ = app.db.execute(&format!("DROP TABLE IF EXISTS {}", app.db.ident(&name)), &[]);
    }
}

/// A throwaway site (SQLite, or `--database`) with `posts` posts, `comments` comments, 10 categories, 40 tags and
/// 5 pages. Always the same content for the same sizes.
fn seed(posts: usize, comments: usize, database: Option<&str>) -> Result<(AppRef, PathBuf), String> {
    let dir = std::env::temp_dir().join(format!("rp-bench-{}-{}", std::process::id(), SITES.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut cfg = crate::config::Config::load_or_create(&dir).map_err(|e| e.to_string())?;
    // Never the database or prefix from the environment ($RP_DATABASE_URL may name a real site).
    match database {
        // A mysql:// or postgres:// address (run() checked).
        Some(url) => {
            cfg.database_url = url.to_string();
            // New every time, lower case (PostgreSQL folds names): never another site's tables.
            cfg.table_prefix = format!("rpbench{}_", &crate::util::sha256_hex(crate::util::random_token(16).as_bytes())[..8]);
        }
        None => {
            cfg.database_url = "sqlite://rp-content/database.sqlite".into();
            cfg.table_prefix = "rp_".into();
        }
    }
    cfg.prefix_from_default = false;
    cfg.cache_url = String::new();
    cfg.read_only = false;
    let app = App::new(cfg).map_err(|e| e.to_string())?;
    crate::install::install(
        &app,
        &crate::install::InstallInput {
            url: "http://localhost".into(),
            title: "Bench".into(),
            admin_user: "admin".into(),
            admin_password: crate::util::random_token(16),
            admin_email: "admin@example.com".into(),
            public: true,
            sample_content: false,
        },
    )?;
    // Plugin programs call back through it. One per process: in tests it belongs to the other
    // tests' sites, so the bench's throwaway site doesn't take it over.
    if !cfg!(test) {
        crate::server::start_local_host_api(app.clone());
    }
    let mut rng = Lcg(0x5eed);
    let mut cats = Vec::new();
    for i in 0..10 {
        cats.push(app.insert_term(&format!("Topic {i}"), "category", &format!("topic-{i}"), "", 0)?.term_taxonomy_id);
    }
    let mut tags = Vec::new();
    for i in 0..40 {
        tags.push(app.insert_term(&format!("Tag {i}"), "post_tag", &format!("tag-{i}"), "", 0)?.term_taxonomy_id);
    }
    for i in 0..5 {
        let content = format!("<!-- wp:paragraph -->\n<p>{}</p>\n<!-- /wp:paragraph -->", rng.words(60));
        app.save_post(crate::posts::PostInput { post_type: Some("page".into()), title: Some(format!("Page {i}")), content: Some(content), status: Some("publish".into()), ..Default::default() })?;
    }
    let base = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
    let fmt = |t: chrono::NaiveDateTime| t.format("%Y-%m-%d %H:%M:%S").to_string();
    let db = &app.db;
    let mut ids = Vec::with_capacity(posts);
    // One emptying of the page cache at the end, not one per row.
    crate::pagecache::quietly(|| {
        db.transaction(|| {
        for i in 0..posts {
            let date = fmt(base + chrono::Duration::hours(i as i64));
            let mut paras: Vec<String> = (0..3).map(|_| rng.words(45)).collect();
            if i % 20 == 0 {
                paras[1].push_str(&format!(" {SEARCH_WORD}"));
            }
            let content = paras.iter().map(|p| format!("<!-- wp:paragraph -->\n<p>{p}</p>\n<!-- /wp:paragraph -->")).collect::<Vec<_>>().join("\n\n");
            let title = format!("{} {i}", rng.words(4));
            let id = db.insert(
                "INSERT INTO {posts} (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_password, post_name, to_ping, pinged, post_modified, post_modified_gmt, post_content_filtered, post_parent, guid, menu_order, post_type, post_mime_type, comment_count) \
                 VALUES (1, ?1, ?1, ?2, ?3, '', 'publish', 'open', 'open', '', ?4, '', '', ?1, ?1, '', 0, '', 0, 'post', '', 0)",
                &params![date, content, title, format!("bench-post-{i}")],
            )?;
            db.execute("INSERT INTO {term_relationships} (object_id, term_taxonomy_id, term_order) VALUES (?1, ?2, 0)", &params![id, cats[i % cats.len()]])?;
            for k in 0..3 {
                db.execute("INSERT INTO {term_relationships} (object_id, term_taxonomy_id, term_order) VALUES (?1, ?2, 0)", &params![id, tags[(i * 3 + k) % tags.len()]])?;
            }
            ids.push((id, base + chrono::Duration::hours(i as i64)));
        }
        if !ids.is_empty() {
            for c in 0..comments {
                let (post, when) = ids[rng.next() as usize % ids.len()];
                let date = fmt(when + chrono::Duration::minutes(1 + (c % 600) as i64));
                db.execute(
                    "INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_karma, comment_approved, comment_agent, comment_type, comment_parent, user_id) \
                     VALUES (?1, ?2, ?3, '', '127.0.0.1', ?4, ?4, ?5, 0, '1', 'rp-bench', 'comment', 0, 0)",
                    &params![post, format!("Reader {}", c % 500), format!("reader{}@example.com", c % 500), date, rng.words(25)],
                )?;
            }
        }
        db.execute("UPDATE {posts} SET comment_count = (SELECT COUNT(*) FROM {comments} c WHERE c.comment_post_ID = {posts}.ID AND c.comment_approved = '1') WHERE post_type = 'post'", &[])?;
        Ok(())
    })
    })?;
    app.recount_all_terms();
    // Measured as a settled site: the planner has seen the tables (PostgreSQL, unlike SQLite and
    // InnoDB, has no statistics for freshly filled ones until autovacuum gets to them).
    crate::dbtools::analyze(&app)?;
    crate::cache::flush_objects();
    crate::pagecache::content_changed_by("bench seeded");
    Ok((app, dir))
}

struct Info {
    database: String,
    posts: i64,
    comments: i64,
}

fn measure(app: &AppRef, requests: usize, concurrency: usize, seeded: bool, all: bool) -> Result<(Vec<Value>, Info), String> {
    let info = Info {
        database: app.db.description.clone(),
        posts: app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type = 'post' AND post_status = 'publish'", &[]),
        comments: app.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE comment_approved = '1'", &[]),
    };
    let home = app.opt("home");
    let host = home.split("://").nth(1).unwrap_or("localhost").split('/').next().unwrap_or("localhost").to_string();
    // Any `rp_` cookie keeps a request out of the page cache: the "uncached" tests render.
    let uncached = Some("rp_bench=1".to_string());
    let mut out = Vec::new();

    out.push(scenario(app, "cached_home", &["/".to_string()], None, &host, requests, concurrency));

    let ids = app.db.col_i64("SELECT ID FROM {posts} WHERE post_type = 'post' AND post_status = 'publish' ORDER BY ID LIMIT ?1", &params![requests.max(1) as i64]);
    let singles: Vec<String> = ids.iter().filter_map(|id| app.get_post(*id)).map(|p| path_of(&app.permalink(&p))).collect();
    out.push(if singles.is_empty() {
        skipped("uncached_single", "the site has no published posts")
    } else {
        scenario(app, "uncached_single", &singles, uncached.clone(), &host, requests, concurrency)
    });

    // The category with the most posts, page 50 (deep paging: a large OFFSET).
    let cat = app.db.query_i64("SELECT term_id FROM {term_taxonomy} WHERE taxonomy = 'category' ORDER BY count DESC, term_id LIMIT 1", &[]);
    let archive = app.get_term_by("id", &cat.to_string(), "category").map(|t| {
        let link = path_of(&app.term_link(&t));
        if link.contains('?') {
            format!("{link}&paged=50")
        } else {
            format!("{}/page/50/", link.trim_end_matches('/'))
        }
    });
    out.push(match archive {
        Some(p) => scenario(app, "archive_page_50", &[p], uncached.clone(), &host, requests, concurrency),
        None => skipped("archive_page_50", "the site has no categories"),
    });

    let word = if seeded { SEARCH_WORD } else { "the" };
    out.push(scenario(app, "search", &[format!("/?s={word}")], uncached.clone(), &host, requests, concurrency));

    out.push(scenario(app, "rest_posts", &["/wp-json/wp/v2/posts".to_string()], None, &host, requests, concurrency));

    if app.read_only() {
        out.push(skipped("admin_dashboard", "read-only site (signing in would write a session)"));
    } else {
        let admin = app.db.query_i64("SELECT MIN(ID) FROM {users}", &[]);
        let set_cookie = app.create_session(admin, false, "127.0.0.1", "rp-bench");
        let cookie = set_cookie.split(';').next().unwrap_or("").to_string();
        out.push(scenario(app, "admin_dashboard", &["/rp-admin/".to_string()], Some(cookie.clone()), &host, requests, concurrency));
        if all {
            out.extend(admin_screens(app, &cookie, &host, (requests / 4).max(1), concurrency));
        }
    }
    if all {
        out.extend(every_page(app, uncached.as_deref(), &host, (requests / 4).max(1), concurrency, word));
    }
    Ok((out, info))
}

/// `--all`: every other kind of page and REST route, signed out (rendered: no page cache).
fn every_page(app: &AppRef, uncached: Option<&str>, host: &str, requests: usize, concurrency: usize, word: &str) -> Vec<Value> {
    let first = |q: &str| app.db.query_i64(q, &[]);
    let post = first("SELECT ID FROM {posts} WHERE post_type = 'post' AND post_status = 'publish' ORDER BY post_date DESC, ID DESC LIMIT 1");
    let page = first("SELECT ID FROM {posts} WHERE post_type = 'page' AND post_status = 'publish' ORDER BY ID LIMIT 1");
    let author = first("SELECT post_author FROM {posts} WHERE post_type = 'post' AND post_status = 'publish' ORDER BY ID LIMIT 1");
    let link = |id: i64| app.get_post(id).map(|p| path_of(&app.permalink(&p)));
    let term = |tax: &str| {
        let id = app.db.query_i64("SELECT term_id FROM {term_taxonomy} WHERE taxonomy = ?1 ORDER BY count DESC, term_id LIMIT 1", &params![tax]);
        app.get_term_by("id", &id.to_string(), tax).map(|t| path_of(&app.term_link(&t)))
    };
    let month = app.get_post(post).map(|p| p.date.get(..7).unwrap_or("").replace('-', "")).unwrap_or_default();
    let mut list: Vec<(&str, Option<String>)> = vec![
        ("front_page", Some("/".into())),
        ("page", link(page)),
        ("category", term("category")),
        ("tag", term("post_tag")),
        ("author", Some(format!("/?author={author}"))),
        ("month", Some(format!("/?m={month}"))),
        ("not_found", Some("/no-such-page-rp-bench/".into())),
        ("feed", Some("/?feed=rss2".into())),
        ("comments_feed", Some("/?feed=comments-rss2".into())),
        ("sitemap", Some(crate::routes::SITEMAP.into())),
        ("robots", Some("/robots.txt".into())),
        ("rest_index", Some("/wp-json/".into())),
        ("rest_post", Some(format!("/wp-json/wp/v2/posts/{post}"))),
        ("rest_pages", Some("/wp-json/wp/v2/pages".into())),
        ("rest_categories", Some("/wp-json/wp/v2/categories".into())),
        ("rest_tags", Some("/wp-json/wp/v2/tags".into())),
        ("rest_comments", Some(format!("/wp-json/wp/v2/comments?post={post}"))),
        ("rest_users", Some("/wp-json/wp/v2/users".into())),
        ("rest_media", Some("/wp-json/wp/v2/media".into())),
        ("rest_search", Some(format!("/wp-json/wp/v2/search?search={word}"))),
        ("rest_types", Some("/wp-json/wp/v2/types".into())),
    ];
    if let Some(single) = link(post) {
        list.push(("single_with_comments", Some(single)));
    }
    list.into_iter()
        .map(|(name, path)| match path {
            // 404 is the answer the not-found test wants: counted as an error, timed the same.
            Some(p) => scenario(app, name, &[p], uncached.map(String::from), host, requests, concurrency),
            None => skipped(name, "nothing of this kind on the site"),
        })
        .collect()
}

/// `--all`: the admin screens, signed in as the first user.
fn admin_screens(app: &AppRef, cookie: &str, host: &str, requests: usize, concurrency: usize) -> Vec<Value> {
    let post = app.db.query_i64("SELECT ID FROM {posts} WHERE post_type = 'post' AND post_status = 'publish' ORDER BY ID LIMIT 1", &[]);
    [
        ("admin_posts", "edit.php".to_string()),
        ("admin_pages", "edit.php?post_type=page".to_string()),
        ("admin_edit_post", format!("post.php?post={post}&action=edit")),
        ("admin_new_post", "post-new.php".to_string()),
        ("admin_comments", "edit-comments.php".to_string()),
        ("admin_media", "upload.php".to_string()),
        ("admin_categories", "edit-tags.php?taxonomy=category".to_string()),
        ("admin_users", "users.php".to_string()),
        ("admin_profile", "profile.php".to_string()),
        ("admin_settings", "options-general.php".to_string()),
        ("admin_plugins", "plugins.php".to_string()),
        ("admin_themes", "themes.php".to_string()),
        ("admin_menus", "nav-menus.php".to_string()),
        ("admin_widgets", "widgets.php".to_string()),
        ("admin_site_health", "site-health.php".to_string()),
    ]
    .into_iter()
    .map(|(name, screen)| scenario(app, name, &[path_of(&app.admin_url(&screen))], Some(cookie.to_string()), host, requests, concurrency))
    .collect()
}

fn skipped(name: &str, why: &str) -> Value {
    json!({"name": name, "skipped": why})
}

/// The path and query of a link (`http://host/a/?b` → `/a/?b`).
fn path_of(url: &str) -> String {
    match url.split_once("://") {
        Some((_, rest)) => rest.find('/').map(|i| rest[i..].to_string()).unwrap_or_else(|| "/".into()),
        None if url.starts_with('/') => url.to_string(),
        None => format!("/{url}"),
    }
}

fn one(app: &App, path: &str, cookie: Option<&str>, host: &str) -> Resp {
    let mut h = HashMap::new();
    h.insert("host".to_string(), host.to_string());
    h.insert("user-agent".to_string(), "rp-bench".to_string());
    if let Some(c) = cookie {
        h.insert("cookie".to_string(), c.to_string());
    }
    crate::rest::AS_USER.with(|a| a.set(None));
    let req = Req::new("GET", path, h, Vec::new(), "127.0.0.1");
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::server::dispatch(app, req))).unwrap_or_else(|_| Resp::text(500, "Internal error"))
}

/// `requests` GETs over `paths` (in turn) from `concurrency` threads, after a short warm-up.
/// An error is any answer other than 200.
fn scenario(app: &AppRef, name: &str, paths: &[String], cookie: Option<String>, host: &str, requests: usize, concurrency: usize) -> Value {
    if ONLY.with(|o| !o.borrow().is_empty() && !o.borrow().iter().any(|n| n == name)) {
        return skipped(name, "not in --only");
    }
    for p in paths.iter().take(1).cycle().take(concurrency.min(5)) {
        one(app, p, cookie.as_deref(), host);
    }
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let results: Vec<(Vec<u64>, usize, Option<u16>)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..concurrency)
            .map(|_| {
                let (next, cookie) = (&next, cookie.as_deref());
                s.spawn(move || {
                    let (mut lat, mut errors, mut bad) = (Vec::new(), 0usize, None);
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= requests {
                            break;
                        }
                        let t = Instant::now();
                        let r = one(app, &paths[i % paths.len()], cookie, host);
                        lat.push(t.elapsed().as_nanos() as u64);
                        if r.status != 200 {
                            errors += 1;
                            bad.get_or_insert(r.status);
                        }
                    }
                    (lat, errors, bad)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    let wall = start.elapsed().as_secs_f64();
    let mut lat: Vec<u64> = results.iter().flat_map(|r| r.0.iter().copied()).collect();
    lat.sort_unstable();
    let errors: usize = results.iter().map(|r| r.1).sum();
    let pct = |p: f64| -> f64 {
        if lat.is_empty() {
            return 0.0;
        }
        let i = ((p * lat.len() as f64).ceil() as usize).clamp(1, lat.len()) - 1;
        round(lat[i] as f64 / 1e6)
    };
    let mut v = json!({
        "name": name,
        "path": paths[0],
        "requests": lat.len(),
        "errors": errors,
        "seconds": round(wall),
        "rps": round(lat.len() as f64 / wall.max(1e-9)),
        "p50_ms": pct(0.50),
        "p95_ms": pct(0.95),
        "p99_ms": pct(0.99),
    });
    if let Some(status) = results.iter().find_map(|r| r.2) {
        v["first_error_status"] = json!(status);
    }
    v
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Peak resident memory of this process (Linux: VmHWM in /proc/self/status), in KiB.
fn peak_rss_kb() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    s.lines().find_map(|l| l.strip_prefix("VmHWM:")).and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
}

/// `rp bench` arguments: --posts N --comments N --requests N --concurrency N --root DIR.
pub fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let num = |name: &str, default: usize| -> Result<usize, String> {
        match args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)) {
            Some(v) => v.parse::<usize>().map_err(|_| format!("{name} takes a number")),
            None => Ok(default),
        }
    };
    o.posts = num("--posts", o.posts)?;
    o.comments = num("--comments", o.comments)?;
    o.requests = num("--requests", o.requests)?;
    o.concurrency = num("--concurrency", o.concurrency)?;
    o.root = args.iter().position(|a| a == "--root").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    o.all = args.iter().any(|a| a == "--all");
    o.database = args.iter().position(|a| a == "--database").and_then(|i| args.get(i + 1)).cloned();
    o.keep = args.iter().position(|a| a == "--keep").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    o.only = args.iter().position(|a| a == "--only").and_then(|i| args.get(i + 1)).map(|v| v.split(',').map(|n| n.trim().to_string()).collect()).unwrap_or_default();
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_bench_reports_every_test() {
        let r = run(&Options { posts: 50, comments: 120, requests: 20, concurrency: 2, root: None, all: false, only: Vec::new(), keep: None, database: None }).unwrap();
        assert_eq!(r["site"], "seeded");
        assert_eq!(r["posts"], 50);
        assert_eq!(r["comments"], 120);
        assert_eq!(r["requests"], 20);
        assert_eq!(r["concurrency"], 2);
        assert!(r["database"].as_str().unwrap().starts_with("SQLite"));
        if cfg!(target_os = "linux") {
            assert!(r["peak_rss_kb"].as_u64().unwrap() > 0);
        }
        let names: Vec<&str> = r["scenarios"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["cached_home", "uncached_single", "archive_page_50", "search", "rest_posts", "admin_dashboard"]);
        for s in r["scenarios"].as_array().unwrap() {
            let name = s["name"].as_str().unwrap();
            if name == "archive_page_50" {
                // 50 posts over 10 categories: page 50 doesn't exist (a 404 is still timed).
                assert_eq!(s["requests"], 20);
                continue;
            }
            assert_eq!(s["errors"], 0, "{name}: {s}");
            assert_eq!(s["requests"], 20);
            for k in ["rps", "p50_ms", "p95_ms", "p99_ms"] {
                assert!(s[k].as_f64().unwrap() >= 0.0, "{name} {k}");
            }
            assert!(s["p50_ms"].as_f64() <= s["p99_ms"].as_f64());
            assert!(s["rps"].as_f64().unwrap() > 0.0);
        }
        // The throwaway site is gone.
        assert!(!std::env::temp_dir().join(format!("rp-bench-{}-0", std::process::id())).exists());
    }

    #[test]
    fn root_must_be_a_site_and_nothing_is_created() {
        let dir = std::env::temp_dir().join(format!("rp-bench-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let e = run(&Options { root: Some(dir.clone()), requests: 1, ..Default::default() }).unwrap_err();
        assert!(e.contains("not a RustPress site"), "{e}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--keep DIR` keeps the seeded site in a new folder, and never replaces one that exists.
    #[test]
    fn keep_only_into_a_new_folder() {
        let base = std::env::temp_dir().join(format!("rp-bench-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let tiny = |keep: &std::path::Path| Options { posts: 5, comments: 5, requests: 2, concurrency: 1, only: vec!["cached_home".into()], keep: Some(keep.to_path_buf()), ..Default::default() };
        let kept = base.join("site");
        run(&tiny(&kept)).unwrap();
        assert!(std::fs::read_dir(&kept).unwrap().count() > 0, "the site is kept");
        let mine = base.join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("keep.txt"), "x").unwrap();
        let e = run(&tiny(&mine)).unwrap_err();
        assert!(e.contains("already exists"), "{e}");
        assert_eq!(std::fs::read_to_string(mine.join("keep.txt")).unwrap(), "x", "an existing folder is left alone");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn options_and_paths() {
        let a: Vec<String> = ["rp", "bench", "--posts", "7", "--concurrency", "3", "--json"].iter().map(|s| s.to_string()).collect();
        let o = options(&a).unwrap();
        assert_eq!((o.posts, o.comments, o.concurrency, o.requests), (7, 50_000, 3, 2_000));
        assert!(o.root.is_none() && o.keep.is_none() && o.database.is_none());
        assert_eq!(options(&["rp".into(), "--database".into(), "postgres://x/y".into()]).unwrap().database.as_deref(), Some("postgres://x/y"));
        let e = run(&Options { database: Some("sqlite://other.sqlite".into()), requests: 1, ..Default::default() }).unwrap_err();
        assert!(e.contains("mysql:// or postgres://"), "{e}");
        assert_eq!(options(&["rp".into(), "--keep".into(), "/tmp/x".into()]).unwrap().keep, Some(PathBuf::from("/tmp/x")));
        assert!(options(&["rp".into(), "--posts".into(), "x".into()]).is_err());
        assert_eq!(path_of("http://localhost/2024/01/01/a/"), "/2024/01/01/a/");
        assert_eq!(path_of("https://example.com"), "/");
        assert_eq!(path_of("http://localhost/?cat=3"), "/?cat=3");
    }
}
