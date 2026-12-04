//! Read-only ("shadow") mode: browse a copy of, or the live, WordPress database without changing
//! it (`read_only = true` in the config, `rp serve --read-only` or RP_READ_ONLY=1).
//!
//! The database connection itself refuses writes (see `Db::open_with`); this is the HTTP side:
//! reading works (pages, feeds, sitemaps, REST GET, media), everything that would change
//! something gets a short "read-only" notice with 503 and Retry-After.

use crate::app::App;
use crate::http::{Req, Resp};

/// How long clients are asked to wait before trying a change again (seconds).
const RETRY_AFTER: &str = "3600";

/// The answer for a request read-only mode doesn't serve, or None to serve it as usual (all it
/// costs on a normal site is one bool read). Also drops the request's credentials: nobody is
/// signed in, as sessions need writes.
pub fn gate(app: &App, req: &mut Req) -> Option<Resp> {
    if !app.read_only() {
        return None;
    }
    // A plugin's own call back into the site while it renders a page: its writes fail in the
    // database, its reads are needed.
    if is_host_call(req) {
        return None;
    }
    req.headers.remove("authorization");
    let reading = matches!(req.method.as_str(), "GET" | "HEAD" | "OPTIONS");
    if reading && !blocked_path(&req.path) {
        return None;
    }
    Some(notice(is_rest(req)))
}

fn is_host_call(req: &Req) -> bool {
    req.method == "POST"
        && (req.path == format!("{}/rp/v1/host", crate::routes::REST) || req.path == "/wp-json/rp/v1/host")
        && req.header("authorization").strip_prefix("Bearer ").is_some_and(|t| t.contains(':'))
}

fn is_rest(req: &Req) -> bool {
    let p = req.path.as_str();
    p == crate::routes::REST || p.starts_with("/rp-json/") || p == "/wp-json" || p.starts_with("/wp-json/") || req.get.has("rest_route")
}

/// Addresses that only exist to change something or to sign in, even when asked with GET.
fn blocked_path(path: &str) -> bool {
    let under = |base: &str| path == base || path.starts_with(&format!("{base}/"));
    under(crate::routes::ADMIN)
        || under("/wp-admin")
        || path == crate::routes::LOGIN
        || path == "/wp-login.php"
        || path == crate::routes::CRON
        || path == "/wp-cron.php"
        || path == crate::logs::BROWSER_PATH
        || path == "/xmlrpc.php"
        || path == "/rp-csrf"
        || under(crate::ai::connections::ENDPOINT)
        || under("/rp-oauth")
        || path.starts_with("/.well-known/oauth-")
}

/// The "This site is in read-only mode" answer: JSON for the REST API, a short page otherwise.
pub fn notice(rest: bool) -> Resp {
    let r = if rest {
        Resp::json(503, &serde_json::json!({"code": "rp_read_only", "message": "This site is in read-only mode.", "data": {"status": 503}}))
    } else {
        Resp::html(PAGE.to_string()).with_status(503)
    };
    r.header("Retry-After", RETRY_AFTER).header("Cache-Control", "no-store").header("X-Content-Type-Options", "nosniff").header("X-Robots-Tag", "noindex")
}

const PAGE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex"><title>Read-only mode</title></head>
<body style="font:16px/1.5 system-ui,sans-serif;max-width:34rem;margin:4rem auto;padding:0 1rem;color:#1d2327">
<h1 style="font-size:1.5rem">This site is in read-only mode</h1>
<p>You can read it, but nothing can be changed right now: signing in, comments and forms are off.</p>
<p><a href="/">Back to the site</a></p>
</body></html>
"#;

#[cfg(test)]
mod tests {
    use crate::http::{Req, Resp};
    use crate::posts::PostInput;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    fn send(app: &crate::app::App, method: &str, path: &str, body: &str) -> Resp {
        let mut h = HashMap::new();
        if method == "POST" {
            h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
        }
        crate::server::dispatch(app, Req::new(method, path, h, body.as_bytes().to_vec(), "198.51.100.9"))
    }

    fn text(r: &Resp) -> String {
        String::from_utf8_lossy(&r.body).to_string()
    }

    fn header<'a>(r: &'a Resp, name: &str) -> Option<&'a str> {
        r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// Every file under `dir` with its size and modification time.
    fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(dir) else { return out };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(snapshot(&p));
            } else if let Ok(m) = std::fs::metadata(&p) {
                out.push((p, m.len(), m.modified().unwrap()));
            }
        }
        out.sort();
        out
    }

    /// A copy of a site's database, opened read-only: the site is shown (home, a post, the feed,
    /// the sitemap, REST GET, media) and nothing changes on disk; changes get 503.
    #[test]
    fn shadow_mode_reads_and_never_writes() {
        // SQLite on every run: the copy is made from its file.
        let site = crate::testsite::site_with("ro-shadow", |c| c.database_url = "sqlite://rp-content/database.sqlite".into());
        crate::app::set_current_user(0);
        let id = site
            .save_post(PostInput {
                title: Some("Shadow post".into()),
                content: Some("Hello from the copy.".into()),
                status: Some("publish".into()),
                comment_status: Some("open".into()),
                ..Default::default()
            })
            .unwrap();
        let post = site.get_post(id).unwrap();
        let link = site.permalink(&post);
        let path = link.strip_prefix("http://localhost").unwrap_or(&link).to_string();
        // The same page on the normal site has the comment form (so its absence below means something).
        // (Another address than the one asked below: both sites share this process's page cache.)
        assert!(text(&send(&site, "GET", &format!("{path}?normal=1"), "")).contains("name=\"comment\""));
        let uploads = site.cfg.uploads_dir().join("2026/01");
        std::fs::create_dir_all(&uploads).unwrap();
        std::fs::write(uploads.join("pic.jpg"), b"\xff\xd8\xff\xe0 not really a photo").unwrap();
        // The copy: everything written so far is in the main file.
        site.db.batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let root = std::env::temp_dir().join(format!("rp-test-ro-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let db_file = root.join("copy.sqlite");
        std::fs::copy(site.cfg.root.join("rp-content/database.sqlite"), &db_file).unwrap();

        let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
        cfg.database_url = format!("sqlite://{}", db_file.display());
        cfg.content_dir = site.cfg.content_path().display().to_string();
        cfg.table_prefix = site.db.prefix.clone();
        cfg.read_only = true;
        let before = (std::fs::read(&db_file).unwrap(), std::fs::metadata(&db_file).unwrap().modified().unwrap());
        let no_logs = |v: Vec<(PathBuf, u64, std::time::SystemTime)>| v.into_iter().filter(|(p, ..)| !p.components().any(|c| c.as_os_str() == "logs")).collect::<Vec<_>>();
        let content_before = no_logs(snapshot(&site.cfg.content_path()));

        let ro = crate::app::App::new(cfg).unwrap();
        assert!(ro.read_only() && ro.db.read_only);
        let home = send(&ro, "GET", "/", "");
        assert_eq!(home.status, 200, "{}", text(&home));
        assert!(text(&home).contains("Shadow post"));
        let page = send(&ro, "GET", &path, "");
        assert_eq!(page.status, 200);
        assert!(text(&page).contains("Hello from the copy."));
        assert!(!text(&page).contains("name=\"comment\""), "no comment form in read-only mode");
        let feed = send(&ro, "GET", "/feed/", "");
        assert_eq!(feed.status, 200);
        assert!(text(&feed).contains("Shadow post"));
        assert_eq!(send(&ro, "GET", "/sitemap.xml", "").status, 200);
        let rest = send(&ro, "GET", "/rp-json/wp/v2/posts", "");
        assert_eq!(rest.status, 200, "{}", text(&rest));
        assert!(text(&rest).contains("Shadow post"));
        let media = send(&ro, "GET", "/rp-content/uploads/2026/01/pic.jpg", "");
        assert_eq!(media.status, 200);
        assert_eq!(send(&ro, "HEAD", "/", "").status, 200);

        // Changes, sign-in and the admin: the notice, 503 with Retry-After.
        let post = send(&ro, "POST", &path, "comment=hi&author=A&email=a%40example.com");
        assert_eq!(post.status, 503);
        assert!(header(&post, "retry-after").is_some());
        assert!(text(&post).contains("This site is in read-only mode"));
        let api = send(&ro, "POST", "/rp-json/wp/v2/posts", "{}");
        assert_eq!(api.status, 503);
        assert!(header(&api, "content-type").unwrap_or("").contains("json"));
        assert!(text(&api).contains("rp_read_only"));
        for p in ["/rp-login", "/wp-login.php", "/rp-admin", "/rp-admin/edit.php", "/wp-admin/", "/wp-cron.php", "/rp-cron", "/rp-mcp"] {
            let r = send(&ro, "GET", p, "");
            assert_eq!(r.status, 503, "{p}");
            assert!(header(&r, "retry-after").is_some(), "{p}");
        }
        for m in ["PUT", "DELETE", "PATCH"] {
            assert_eq!(send(&ro, m, "/rp-json/wp/v2/posts/1", "").status, 503, "{m}");
        }

        // Writes through the core fail with an error, never a panic.
        assert!(ro.save_post(PostInput { title: Some("New".into()), status: Some("publish".into()), ..Default::default() }).is_err());
        ro.update_option("blogname", "Changed");
        ro.delete_option("blogname");
        assert_eq!(ro.blogname(), "Test");

        drop(ro);
        let after = (std::fs::read(&db_file).unwrap(), std::fs::metadata(&db_file).unwrap().modified().unwrap());
        assert!(before.0 == after.0, "the database file's bytes changed");
        assert_eq!(before.1, after.1, "the database file's modification time changed");
        assert_eq!(content_before, no_logs(snapshot(&site.cfg.content_path())), "the content folder changed");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Writes straight through the database layer: an error (from the guard, and from the
    /// read-only connection itself for a statement that gets past it), never a panic.
    #[test]
    fn direct_writes_error_without_panicking() {
        // SQLite on every run: the read-only connection opens its file.
        let site = crate::testsite::site_with("ro-direct", |c| c.database_url = "sqlite://rp-content/database.sqlite".into());
        site.db.batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let file = site.cfg.root.join("rp-content/database.sqlite");
        let db = crate::db::Db::open_with(&format!("sqlite://{}", file.display()), &site.cfg.root, &site.db.prefix, true).unwrap();
        assert_eq!(db.query_string("SELECT option_value FROM {options} WHERE option_name='blogname'", &[]).as_deref(), Some("Test"));
        assert_eq!(db.execute("UPDATE {options} SET option_value='x' WHERE option_name='blogname'", &[]).unwrap_err(), crate::db::READ_ONLY_ERROR);
        assert!(db.insert("INSERT INTO {options} (option_name, option_value, autoload) VALUES ('a', 'b', 'yes')", &[]).is_err());
        assert!(db.batch("DELETE FROM {options}").is_err());
        assert!(db.create_schema().is_err());
        assert!(db.transaction(|| Ok(())).is_err());
        db.update_meta(crate::db::MetaType::Post, 1, "k", "v");
        // Past the guard (a query that writes): the connection itself refuses it.
        let e = db.try_rows("INSERT INTO {options} (option_name, option_value, autoload) VALUES ('a', 'b', 'yes') RETURNING option_id", &[]).unwrap_err().to_ascii_lowercase();
        assert!(e.contains("readonly") || e.contains("read-only") || e.contains("read only"), "{e}");
        assert_eq!(site.opt("blogname"), "Test");
    }

    /// A database with no site in it: a clear error, not a panic, and nothing is created.
    #[test]
    fn refuses_to_start_without_a_site() {
        let root = std::env::temp_dir().join(format!("rp-test-ro-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("empty.sqlite");
        rusqlite::Connection::open(&file).unwrap().execute_batch("CREATE TABLE other (x INTEGER)").unwrap();
        let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
        cfg.database_url = format!("sqlite://{}", file.display());
        cfg.read_only = true;
        let err = crate::app::App::new(cfg.clone()).err().expect("no site: refused").to_string();
        assert!(err.contains("read-only mode"), "{err}");
        assert!(!root.join("rp-content").exists(), "nothing written to the content folder");
        // No database file: refused too (and not created).
        cfg.database_url = format!("sqlite://{}", root.join("missing.sqlite").display());
        assert!(crate::app::App::new(cfg).is_err());
        assert!(!root.join("missing.sqlite").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn normal_mode_is_untouched() {
        let site = crate::testsite::site("ro-normal");
        let mut req = Req::new("POST", "/", HashMap::new(), Vec::new(), "1.1.1.1");
        assert!(super::gate(&site, &mut req).is_none());
        assert!(!site.db.read_only);
    }
}
