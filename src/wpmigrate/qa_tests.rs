//! Finishing under FastCGI and cron, big sites, child and network themes.
use super::*;
use crate::http::{Req, Resp};
use std::collections::HashMap;

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn admin_id(app: &App) -> i64 {
    app.get_user_by("login", "admin").unwrap().id
}

fn panel(app: &App) -> String {
    let mut h = HashMap::new();
    h.insert("host".to_string(), "localhost".to_string());
    let req = Req::new("GET", "/rp-admin/tools/migrate-wordpress", h, Vec::new(), "192.0.2.61");
    crate::app::set_current_user(admin_id(app));
    let r: Resp = crate::admin::handle(app, &req);
    crate::app::set_current_user(0);
    String::from_utf8_lossy(&r.body).to_string()
}

/// A site still in wp-content, its database in rp-content (or in wp-content with `db_inside`).
fn old_site(tag: &str, db_inside: bool) -> crate::app::AppRef {
    let db = if db_inside { "sqlite://wp-content/database.sqlite" } else { "sqlite://rp-content/database.sqlite" };
    let app = crate::testsite::site_with(tag, |c| {
        c.content_dir = "wp-content".into();
        if db_inside {
            c.database_url = db.into();
        }
    });
    app.cfg.set_values(&[("content_dir", "wp-content"), ("database_url", db)]).unwrap();
    crate::themes::forget_list();
    app
}

fn finish_all(app: &App, live: bool) {
    for _ in 0..20 {
        let _ = finish::run_with(app, live);
        if finish::state(app)["status"] != "running" {
            break;
        }
    }
}

#[test]
fn installing_into_another_folder_restarts_nothing() {
    let app = crate::testsite::site("wpm-qa-bump");
    let other = app.cfg.root.join("elsewhere/plugins");
    std::fs::create_dir_all(&other).unwrap();
    let before = crate::cgi::state_time(&app);
    app.plugins.install_upload_into(&app, &other, "tiny.php", b"<?php\n/*\nPlugin Name: Tiny\n*/\n", false).unwrap();
    assert!(other.join("tiny.php").is_file() || other.join("tiny").is_dir(), "installed");
    assert_eq!(crate::cgi::state_time(&app), before, "FastCGI processes (the finishing job's own) aren't told to restart");
}

#[test]
fn a_stopped_finish_offers_resume_and_a_crash_says_so() {
    let app = old_site("wpm-qa-stall", false);
    let old = (chrono::Utc::now() - chrono::Duration::seconds(1000)).to_rfc3339();
    let st = json!({"status": "running", "phase": "files", "files_done": 3, "files_total": 9, "updated": old});
    std::fs::write(app.cfg.root.join(".rp-migrate-finish.json"), st.to_string()).unwrap();
    assert!(finish::stalled(&finish::state(&app)));
    let html = panel(&app);
    assert!(html.contains("stopped") && html.contains(">Resume</button>"), "a run killed with the process can be resumed");

    // A fresh run isn't stalled; a crash (a panic the queue caught) marks it failed, with Resume.
    let mut st = json!({"status": "running", "phase": "files"});
    finish::save(&app, &mut st);
    assert!(!finish::stalled(&finish::state(&app)));
    finish::crashed(&app);
    let st = finish::state(&app);
    assert_eq!(st["status"], "failed", "{st}");
    assert!(panel(&app).contains(">Resume</button>"));
}

#[test]
fn finishing_from_a_command_refuses_a_held_database_and_tells_processes_otherwise() {
    // The SQLite database inside the old folder: from `rp cron run` its lock can't be held until
    // the server switches, so the command refuses.
    let app = old_site("wpm-qa-cli-db", true);
    finish::start(&app, admin_id(&app)).unwrap();
    finish_all(&app, true);
    let st = finish::state(&app);
    assert_eq!(st["status"], "failed", "{st}");
    assert!(st["error"].as_str().unwrap().contains("rp cron run"), "{st}");
    assert!(app.cfg.root.join("wp-content/database.sqlite").is_file());
    assert!(!app.cfg.root.join("rp-content/database.sqlite").exists(), "nothing copied");

    // With the database elsewhere it finishes, and the state stamp moves so FastCGI processes
    // (and the server, told by signal) restart into the new folder.
    let app = old_site("wpm-qa-cli", false);
    let before = crate::cgi::state_time(&app);
    finish::start(&app, admin_id(&app)).unwrap();
    finish_all(&app, true);
    let st = finish::state(&app);
    assert_eq!(st["status"], "done", "{st}");
    let after = crate::cgi::state_time(&app);
    assert!(after.is_some() && after != before, "the state stamp moved");
    assert!(st["notes"].to_string().contains("running server"), "{st}");
}

#[test]
fn a_stylesheet_only_child_theme_is_what_its_parent_is() {
    let app = old_site("wpm-qa-child", false);
    let themes = app.cfg.themes_dir();
    write(&themes.join("wpparent/style.css"), "/*\nTheme Name: WP Parent\n*/");
    write(&themes.join("wpparent/index.php"), "<?php");
    write(&themes.join("wpparent/functions.php"), "<?php");
    write(&themes.join("kid/style.css"), "/*\nTheme Name: Kid\nTemplate: wpparent\n*/\nbody{color:red}");
    write(&themes.join("orphan/style.css"), "/*\nTheme Name: Orphan\nTemplate: gone-parent\n*/");
    write(&themes.join("rpkid/style.css"), &format!("/*\nTheme Name: RP Kid\nTemplate: {}\n*/", crate::themes::DEFAULT_THEME));
    crate::themes::forget_list();
    assert!(crate::themes::is_wordpress_theme(&themes.join("kid")));
    assert!(!crate::themes::is_wordpress_theme(&themes.join("orphan")), "no parent here: nothing says it's WordPress");
    assert!(!crate::themes::is_wordpress_theme(&themes.join("rpkid")), "a child of a RustPress theme is RustPress");
    assert!(crate::themes::switch(&app, "kid").is_err());
    let mut h = HashMap::new();
    h.insert("host".to_string(), "localhost".to_string());
    crate::app::set_current_user(admin_id(&app));
    let r = crate::admin::handle(&app, &Req::new("GET", "/rp-admin/themes", h, Vec::new(), "192.0.2.61"));
    crate::app::set_current_user(0);
    let html = String::from_utf8_lossy(&r.body).to_string();
    assert!(!html.contains("action=activate&amp;stylesheet=kid&"), "no Activate link for the WordPress child theme");
    // Finishing refuses while it is the active theme.
    app.update_option("stylesheet", "kid");
    let e = finish::plan(&app, false).unwrap_err();
    assert!(e.contains("still a WordPress theme"), "{e}");
}

#[test]
fn packages_are_replaced_when_a_stopped_run_left_them_half_done() {
    let app = old_site("wpm-qa-retry", false);
    let old = app.cfg.content_path();
    let new = app.cfg.root.join("rp-content");
    let theme = crate::themes::DEFAULT_THEME;
    // What a run that died mid-install left behind.
    write(&new.join("plugins/hello-php/hello-php.php"), "<?php // half");
    write(&new.join(format!("themes/{theme}/style.css")), "half");
    finish::start(&app, admin_id(&app)).unwrap();
    finish_all(&app, false);
    let st = finish::state(&app);
    assert_eq!(st["status"], "done", "{st}");
    assert_eq!(std::fs::read(new.join("plugins/hello-php/hello-php.php")).unwrap(), std::fs::read(old.join("plugins/hello-php/hello-php.php")).unwrap());
    assert_eq!(std::fs::read(new.join(format!("themes/{theme}/style.css"))).unwrap(), std::fs::read(old.join(format!("themes/{theme}/style.css"))).unwrap());
}

#[test]
fn unreadable_uploads_are_listed_and_too_many_files_refused() {
    let app = old_site("wpm-qa-unread", false);
    let old = app.cfg.content_path();
    write(&old.join("uploads/2024/ok.jpg"), "OK");
    let locked = old.join("uploads/2024/locked.jpg");
    write(&locked, "SECRET");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    if std::fs::read(&locked).is_ok() {
        return; // running as root (or not on Unix): nothing is unreadable
    }
    finish::start(&app, admin_id(&app)).unwrap();
    finish_all(&app, false);
    let st = finish::state(&app);
    assert_eq!(st["status"], "done", "one unreadable upload doesn't stop the move: {st}");
    assert_eq!(st["unreadable_count"], 1, "{st}");
    assert_eq!(st["unreadable"][0]["file"], "uploads/2024/locked.jpg");
    assert!(app.cfg.root.join("rp-content/uploads/2024/ok.jpg").is_file());
    assert!(panel(&app).contains("uploads/2024/locked.jpg"));

    let app = old_site("wpm-qa-many", false);
    let up = app.cfg.content_path().join("uploads/many");
    std::fs::create_dir_all(&up).unwrap();
    for i in 0..finish::MAX_FILES {
        std::fs::write(up.join(format!("{i}.txt")), "x").unwrap();
    }
    let e = finish::plan(&app, false).unwrap_err();
    assert!(e.contains("more than") && e.contains("rsync"), "{e}");
}

#[test]
fn the_catch_up_pass_sees_a_changed_file_of_the_same_size() {
    let dir = std::env::temp_dir().join(format!("rp-test-wpm-qa-mtime-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write(&dir.join("from/uploads/a.txt"), "AAAA");
    finish::copy_one(&dir.join("from"), &dir.join("to"), "uploads/a.txt").unwrap();
    assert!(!finish::changed(&dir.join("from"), &dir.join("to"), "uploads/a.txt", 4), "the copy keeps the time");
    let f = std::fs::OpenOptions::new().write(true).open(dir.join("from/uploads/a.txt")).unwrap();
    std::io::Write::write_all(&mut &f, b"BBBB").unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
    assert!(finish::changed(&dir.join("from"), &dir.join("to"), "uploads/a.txt", 4));
}

#[test]
fn network_plugins_subsites_must_use_and_drop_ins_are_listed() {
    let app = crate::testsite::site("wpm-qa-net");
    let p = app.db.prefix.clone();
    write(&app.cfg.plugins_dir().join("foo-bar/foo-bar.php"), "<?php\n/*\nPlugin Name: Foo Bar\nNetwork: true\n*/\n");
    app.update_option("active_plugins", "a:0:{}");
    app.db
        .batch(&format!(
            "CREATE TABLE {p}sitemeta (meta_id BIGINT PRIMARY KEY, site_id BIGINT, meta_key VARCHAR(255), meta_value TEXT);
         CREATE TABLE {p}blogs (blog_id BIGINT PRIMARY KEY, domain VARCHAR(200));
         CREATE TABLE {p}2_posts (ID BIGINT PRIMARY KEY);
         CREATE TABLE {p}2_options (option_id BIGINT PRIMARY KEY);"
        ))
        .unwrap();
    app.db
        .execute(
            &format!("INSERT INTO {p}sitemeta (meta_id, site_id, meta_key, meta_value) VALUES (1, 1, 'active_sitewide_plugins', ?)"),
            &params![r#"a:1:{s:19:"foo-bar/foo-bar.php";i:1700000000;}"#],
        )
        .unwrap();
    // The plugin's options: exact name, prefix_…; a longer word is someone else's.
    app.update_option("foo_bar", "1");
    app.update_option("foo_bar_settings", "{}");
    app.update_option("foo_barista", "1");
    let content = app.cfg.content_path();
    write(&content.join("mu-plugins/site-rules.php"), "<?php\n/*\nPlugin Name: Site Rules\n*/\nregister_post_type( 'recipe' );\n");
    write(&content.join("object-cache.php"), "<?php");

    let inv = inventory(&app, true);
    let plugins = inv["plugins"].as_array().unwrap();
    let foo = plugins.iter().find(|x| x["slug"] == "foo-bar").expect("a Network: true plugin is a WordPress plugin");
    assert_eq!(foo["active_in_wp"], true, "network-wide active (sitemeta)");
    assert_eq!(foo["options"]["count"], 2, "{}", foo["options"]);
    let mu = plugins.iter().find(|x| x["slug"] == "mu-plugins/site-rules.php").expect("must-use plugins are listed");
    assert_eq!(mu["must_use"], true);
    assert!(inv["dropins"].as_array().unwrap().iter().any(|d| d["file"] == "object-cache.php"));
    let tables = inv["tables"].as_array().unwrap();
    assert!(tables.iter().any(|t| t["name"] == format!("{p}blogs") && t["owner"] == "WordPress multisite"));
    assert!(!tables.iter().any(|t| t["name"] == format!("{p}2_posts")), "subsite tables are grouped");
    assert_eq!(inv["subsites"][0]["blog_id"], 2);
    assert_eq!(inv["subsites"][0]["tables"], 2);
    assert!(tables.iter().all(|t| t["estimated"] == false), "SQLite counts exactly");
    let html = panel(&app);
    assert!(html.contains("(drop-in)") && html.contains("Subsite 2"));

    // The object form of active_plugins (and the network-wide list), once each.
    app.update_option("active_plugins", r#"{"3":"foo-bar/foo-bar.php","7":"other/other.php"}"#);
    assert_eq!(active_wp_plugins(&app), vec!["foo-bar".to_string(), "other".to_string()]);
}

#[test]
fn deep_plugin_files_can_be_read() {
    let base = std::env::temp_dir().join(format!("rp-test-wpm-qa-deep-{}", std::process::id()));
    let rel = "a/b/c/d/e/f/g/h/i/j/k/l/deep.php";
    write(&base.join(rel), "<?php // deep");
    assert!(crate::ai::workspace::clean_rel(rel).is_err(), "projects stay at 8");
    let (data, _) = read_confined(&base, rel, 1000).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(data, b"<?php // deep");
}
