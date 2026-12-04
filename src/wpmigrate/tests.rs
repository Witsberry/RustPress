use super::*;
use crate::http::{Req, Resp};
use crate::posts::PostInput;
use std::collections::HashMap;

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn admin_id(app: &App) -> i64 {
    app.get_user_by("login", "admin").unwrap().id
}

fn call(app: &App, uid: i64, path: &str) -> Resp {
    let mut h = HashMap::new();
    h.insert("host".to_string(), "localhost".to_string());
    let req = Req::new("GET", path, h, Vec::new(), "192.0.2.60");
    crate::app::set_current_user(uid);
    let r = crate::admin::handle(app, &req);
    crate::app::set_current_user(0);
    r
}

/// A site holding what a WordPress site leaves behind: a PHP theme (active), an active PHP
/// plugin, an active plugin whose files are gone, an Elementor page, a plugin table, shortcodes.
fn wordpress_site(tag: &str) -> crate::app::AppRef {
    let app = crate::testsite::site(tag);
    crate::app::set_current_user(0);
    let themes = app.cfg.themes_dir();
    write(&themes.join("wpclassic/style.css"), "/*\nTheme Name: WP Classic\nVersion: 1.2\nAuthor: Someone\n*/\nbody{color:red}");
    write(&themes.join("wpclassic/index.php"), "<?php get_header(); while ( have_posts() ) : the_post(); the_content(); endwhile; get_footer();");
    write(&themes.join("wpclassic/functions.php"), "<?php add_theme_support('title-tag');");
    let plugins = app.cfg.plugins_dir();
    write(&plugins.join("my-forms/my-forms.php"), "<?php\n/*\nPlugin Name: My Forms <script>alert(1)</script>\nVersion: 2.0\nDescription: Forms for visitors.\n*/\nadd_shortcode( 'my_form', 'my_forms_render' );\nregister_post_type( 'my_form_entry', array() );\n");
    write(&plugins.join("old-unused/old-unused.php"), "<?php\n/*\nPlugin Name: Old Unused\nVersion: 0.1\n*/\n");
    app.update_option("stylesheet", "wpclassic");
    app.update_option("template", "wpclassic");
    app.update_option("theme_mods_wpclassic", r#"{"header_text":"<img src=x onerror=alert(2)>","custom_logo":0}"#);
    app.update_option("active_plugins", r#"a:2:{i:0;s:21:"my-forms/my-forms.php";i:1;s:20:"gone-plugin/gone.php";}"#);
    let landing = app.save_post(PostInput { post_type: Some("page".into()), title: Some("Landing".into()), status: Some("publish".into()), content: Some("hi".into()), ..Default::default() }).unwrap();
    app.set_post_meta(landing, "_elementor_edit_mode", "builder");
    app.set_post_meta(landing, "_elementor_data", r##"[{"id":"a1","elType":"section","settings":{"background_color":"#123456"},"elements":[{"id":"b1","elType":"widget","widgetType":"html","settings":{"html":"<script>steal()</script>"}},{"id":"b2","elType":"widget","widgetType":"heading","settings":{"title":"Welcome home"}}]}]"##);
    app.save_post(PostInput {
        post_type: Some("page".into()),
        title: Some("Contact".into()),
        status: Some("publish".into()),
        content: Some("Write to us: [my_form id=\"3\"] and [gallery ids=\"1,2\"]".into()),
        ..Default::default()
    })
    .unwrap();
    let table = format!("{}my_forms_entries", app.db.prefix);
    app.db.batch(&format!("CREATE TABLE {table} (id BIGINT PRIMARY KEY, body TEXT)")).unwrap();
    for i in 0..3 {
        // BIGINT and the id given: the same on every database (only SQLite numbers rows by itself,
        // and PostgreSQL binds integers as BIGINT).
        app.db.execute(&format!("INSERT INTO {table} (id, body) VALUES (?, ?)"), &params![i as i64 + 1, format!("entry {i}")]).unwrap();
    }
    crate::themes::forget_list();
    app
}

#[test]
fn inventory_finds_what_wordpress_left() {
    let app = wordpress_site("wpm-inv");
    let inv = inventory(&app, true);
    let themes = inv["themes"]["wordpress_themes"].as_array().unwrap();
    let t = themes.iter().find(|t| t["slug"] == "wpclassic").expect("the WordPress theme");
    assert_eq!(t["active"], true);
    assert_eq!(t["kind"], "classic (PHP)");
    assert_eq!(inv["themes"]["active"]["wordpress"], true);
    assert!(!themes.iter().any(|t| t["slug"] == crate::themes::DEFAULT_THEME), "a RustPress theme isn't a WordPress one");

    let plugins = inv["plugins"].as_array().unwrap();
    let forms = plugins.iter().find(|p| p["slug"] == "my-forms").expect("my-forms");
    assert_eq!((forms["active_in_wp"].clone(), forms["files_present"].clone()), (json!(true), json!(true)));
    assert_eq!(forms["version"], "2.0");
    assert_eq!(forms["tables"][0]["name"], format!("{}my_forms_entries", app.db.prefix));
    assert_eq!(forms["tables"][0]["rows"], 3);
    assert!(forms["shortcodes"].as_array().unwrap().iter().any(|s| s["tag"] == "my_form" && s["uses"] == 1), "{}", forms["shortcodes"]);
    let gone = plugins.iter().find(|p| p["slug"] == "gone-plugin").expect("an active plugin whose files are missing");
    assert_eq!((gone["active_in_wp"].clone(), gone["files_present"].clone()), (json!(true), json!(false)));
    let old = plugins.iter().find(|p| p["slug"] == "old-unused").expect("inactive WordPress plugins are listed");
    assert_eq!(old["active_in_wp"], false);
    assert!(!plugins.iter().any(|p| p["slug"] == "hello-php" || p["slug"] == "wasm-hello"), "bundled plugins are RustPress's");

    let el = &inv["builders"]["elementor"];
    assert_eq!(el["count"], 1);
    assert_eq!(el["pages"][0]["title"], "Landing");
    let sc = inv["shortcodes"].as_array().unwrap();
    assert!(sc.iter().any(|s| s["tag"] == "gallery" && s["plugin"] == "wordpress core"));
    assert!(sc.iter().any(|s| s["tag"] == "my_form" && s["plugin"] == "my-forms"));
    let table = inv["tables"].as_array().unwrap().iter().find(|t| t["name"] == format!("{}my_forms_entries", app.db.prefix)).expect("the plugin table");
    assert_eq!((table["rows"].clone(), table["plugin"].clone()), (json!(3), json!("my-forms")));
    assert_eq!(inv["identity"]["name"], "Test");

    // The agent's view: marked as untrusted data, compact, pointing to the sections.
    let text = inventory_text(&app, "", 1, false);
    assert!(text.starts_with("<untrusted_wordpress_inventory_content>") && text.contains("my-forms") && text.contains("Sections"), "{text}");
    let page2 = inventory_text(&app, "plugins", 1, false);
    assert!(page2.contains("gone-plugin"));

    // Builder data: an outline flags raw HTML, the raw read is marked untrusted.
    let landing = el["pages"][0]["id"].as_i64().unwrap();
    let outline = builder_data(&app, landing, "", 0, 0, true).unwrap();
    assert!(outline.contains("widget:html #b1 [raw HTML/JS: sanitize]") && outline.contains("Welcome home"), "{outline}");
    let raw = builder_data(&app, landing, "elementor", 0, 0, false).unwrap();
    assert!(raw.starts_with("<untrusted_builder_data_content>") && raw.contains("steal()") && raw.contains("never copy scripts"));
    assert!(builder_data(&app, landing, "divi", 0, 0, false).is_err());
}

#[test]
fn caps_hold_on_big_data() {
    let app = crate::testsite::site("wpm-caps");
    crate::app::set_current_user(0);
    let big: String =
        format!("[{}]", (0..4000).map(|i| format!(r#"{{"id":"e{i}","elType":"widget","widgetType":"text-editor","settings":{{"editor":"{}"}}}}"#, "x".repeat(40))).collect::<Vec<_>>().join(","));
    assert!(big.len() > 200_000);
    let id = app.save_post(PostInput { post_type: Some("page".into()), title: Some("Big".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
    app.set_post_meta(id, "_elementor_data", &big);
    let part = builder_data(&app, id, "elementor", 0, 0, false).unwrap();
    assert!(part.len() < BUILDER_DEFAULT + 2_000 && part.contains("Next part: offset 20000"), "{}", part.len());
    let most = builder_data(&app, id, "elementor", 0, 10_000_000, false).unwrap();
    assert!(most.len() < BUILDER_MAX + 2_000);
    let outline = builder_data(&app, id, "elementor", 0, 0, true).unwrap();
    assert!(outline.lines().count() < 700, "the outline is capped");
    // Shortcode scans stop at the cap and say there is more.
    for i in 0..15 {
        app.save_post(PostInput { title: Some(format!("P{i}")), status: Some("publish".into()), content: Some("[tagged]".into()), ..Default::default() }).unwrap();
    }
    let scan = scan_content_capped(&app, 10);
    assert_eq!(scan.scanned, 10);
    assert!(scan.more);
    // A long theme file is cut.
    let dir = app.cfg.themes_dir().join("bigwp");
    write(&dir.join("style.css"), "/*\nTheme Name: Big WP\n*/");
    write(&dir.join("index.php"), &"<?php echo 1; ?>\n".repeat(20_000));
    let text = read_source(&app, "theme", "bigwp", "index.php", 0, 0).unwrap();
    assert!(text.len() < READ_CAP + 1_000 && text.contains("truncated"), "{}", text.len());
}

#[test]
fn read_wp_source_stays_inside_the_folder() {
    let app = wordpress_site("wpm-src");
    let dir = app.cfg.themes_dir().join("wpclassic");
    write(&dir.join("wp-config.php"), "<?php define('DB_PASSWORD', 'secret');");
    write(&dir.join(".env"), "KEY=secret");
    let ok = read_source(&app, "theme", "wpclassic", "index.php", 0, 0).unwrap();
    assert!(ok.contains("have_posts") && ok.starts_with("<untrusted_file_content>"));
    let numbered = read_source(&app, "theme", "wpclassic", "index.php", 1, 5).unwrap();
    assert!(numbered.contains("    1  <?php"));
    for bad in ["../../rp-config.toml", "../my-theme/style.css", "/etc/passwd", "wp-config.php", ".env", "inc/../../x.php"] {
        assert!(read_source(&app, "theme", "wpclassic", bad, 0, 0).is_err(), "{bad} was readable");
    }
    let listing = read_source(&app, "theme", "wpclassic", "", 0, 0).unwrap();
    assert!(listing.contains("index.php") && !listing.contains("wp-config") && !listing.contains(".env"), "{listing}");
    assert!(read_source(&app, "theme", "../themes", "", 0, 0).is_err());
    assert!(read_source(&app, "plugin", "wasm-hello", "", 0, 0).is_err(), "RustPress plugins aren't WordPress sources");
    assert!(read_source(&app, "plugin", "my-forms", "my-forms.php", 0, 0).unwrap().contains("add_shortcode"));
    #[cfg(unix)]
    {
        let outside = app.cfg.root.join("outside");
        write(&outside.join("secret.php"), "<?php // outside");
        write(&outside.join("style.css"), "/*\nTheme Name: Outside\n*/");
        write(&outside.join("index.php"), "<?php");
        std::os::unix::fs::symlink(outside.join("secret.php"), dir.join("link.php")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("inc")).unwrap();
        std::os::unix::fs::symlink(&outside, app.cfg.themes_dir().join("linked")).unwrap();
        for bad in ["link.php", "inc/secret.php"] {
            assert!(read_source(&app, "theme", "wpclassic", bad, 0, 0).is_err(), "{bad} followed a link");
        }
        assert!(read_source(&app, "theme", "linked", "index.php", 0, 0).is_err(), "a linked theme folder");
        assert!(!read_source(&app, "theme", "wpclassic", "", 0, 0).unwrap().contains("secret.php"));
    }
}

#[test]
fn panel_is_escaped_and_admin_only() {
    let app = wordpress_site("wpm-panel");
    let editor = crate::testsite::user(&app, "ed", "editor");
    let sub = crate::testsite::user(&app, "sub", "subscriber");
    for uid in [editor, sub] {
        assert_eq!(call(&app, uid, "/rp-admin/tools/migrate-wordpress").status, 403);
    }
    let r = call(&app, admin_id(&app), "/rp-admin/tools/migrate-wordpress");
    assert_eq!(r.status, 200);
    let html = String::from_utf8_lossy(&r.body).to_string();
    assert!(html.contains("My Forms &lt;script&gt;alert(1)&lt;/script&gt;"), "plugin names are escaped");
    assert!(!html.contains("<script>alert(1)") && !html.contains("<img src=x onerror"), "nothing from WordPress is live HTML");
    assert!(html.contains("Migrate with AI") && html.contains("active in WordPress, files not here") && html.contains("Recreate Elementor pages") && html.contains("Recreate this theme"));
    assert!(html.contains("my_forms_entries") && html.contains("Finishing isn't possible yet"), "the active theme is still WordPress's");
    // The agent tools need an administrator too.
    let rc = crate::ai::tools::RunCtx { user: editor, agent: "t".into(), abilities: vec!["site".into(), "code".into()], conversation: String::new() };
    assert!(crate::ai::tools::execute(&app, &rc, "wp_inventory", &json!({})).is_err());
    let rc = crate::ai::tools::RunCtx { user: admin_id(&app), ..rc };
    assert!(crate::ai::tools::execute(&app, &rc, "wp_inventory", &json!({"section": "tables"})).unwrap().text.contains("my_forms_entries"));
    for t in ["wp_inventory", "read_wp_source", "read_builder_data", "elementor_kit"] {
        assert_eq!(crate::ai::tools::all().iter().find(|x| x.name == t).map(|x| x.risk), Some("read"), "{t}");
    }
    assert_eq!(crate::ai::tools::all().iter().find(|x| x.name == "finish_migration").map(|x| x.risk), Some("ask"));
}

#[test]
fn wordpress_themes_are_not_activatable() {
    let app = wordpress_site("wpm-themes");
    assert_eq!(crate::themes::switch(&app, "wpclassic"), Err(crate::themes::WP_THEME_REFUSED.to_string()));
    // A block theme too, but not a converted one or a RustPress one.
    let themes = app.cfg.themes_dir();
    write(&themes.join("wpblock/style.css"), "/*\nTheme Name: WP Block\n*/");
    write(&themes.join("wpblock/theme.json"), "{}");
    write(&themes.join("wpblock/templates/index.html"), "<!-- wp:post-content /-->");
    write(&themes.join("conv/style.css"), "/*\nTheme Name: Converted\nRustPress Converted: block\n*/");
    write(&themes.join("conv/theme.json"), "{}");
    write(&themes.join("conv/templates/index.html"), "{% extends \"parts/base.html\" %}");
    crate::themes::forget_list();
    assert!(crate::themes::is_wordpress_theme(&themes.join("wpblock")));
    assert!(!crate::themes::is_wordpress_theme(&themes.join("conv")));
    assert!(!crate::themes::is_wordpress_theme(&themes.join(crate::themes::DEFAULT_THEME)));
    assert!(crate::themes::switch(&app, "wpblock").is_err());
    let html = String::from_utf8_lossy(&call(&app, admin_id(&app), "/rp-admin/themes").body).to_string();
    assert!(html.contains("Convert or migrate first") && html.contains("WordPress theme"));
    assert!(!html.contains("action=activate&amp;stylesheet=wpclassic") && html.contains("action=activate&amp;stylesheet=conv"), "no Activate link for the PHP theme");
    // Plugins: the badge, and the PHP plugin keeps its usual actions.
    let html = String::from_utf8_lossy(&call(&app, admin_id(&app), "/rp-admin/plugins").body).to_string();
    assert!(html.contains("WordPress plugin") && html.contains("action=activate&amp;plugin=old-unused"));
}

/// Every file under `dir` with its contents' hash, leaving out what the running site itself writes
/// there until the restart (logs, cache, the agents' records of the proposal).
fn snapshot(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(dir).unwrap().to_string_lossy().to_string();
            let ft = e.file_type().unwrap();
            if rel.starts_with("logs") || rel.starts_with("cache") || rel.starts_with("ai") {
                continue;
            }
            if ft.is_symlink() {
                out.insert(rel, "link".into());
            } else if ft.is_dir() {
                stack.push(p);
            } else {
                out.insert(rel, crate::util::sha256_hex(&std::fs::read(&p).unwrap()));
            }
        }
    }
    out
}

fn finish_all(app: &App) {
    for _ in 0..20 {
        finish::run_with(app, false).unwrap();
        if finish::state(app)["status"] != "running" {
            break;
        }
    }
}

#[test]
fn finishing_copies_into_rp_content_and_keeps_the_old_folder() {
    let app = crate::testsite::site_with("wpm-finish", |c| c.content_dir = "wp-content".into());
    app.cfg.set_values(&[("content_dir", "wp-content"), ("database_url", "sqlite://rp-content/database.sqlite")]).unwrap();
    let old = app.cfg.content_path();
    write(&old.join("uploads/2024/01/photo.jpg"), "JPEGDATA");
    write(&old.join("uploads/2024/01/doc.txt"), "same");
    write(&old.join("themes/wpclassic/style.css"), "/*\nTheme Name: WP Classic\n*/");
    write(&old.join("themes/wpclassic/index.php"), "<?php");
    write(&old.join("plugins/old-unused/old-unused.php"), "<?php\n/*\nPlugin Name: Old Unused\n*/\n");
    write(&old.join("plugins/wasm-hello/.settings-private"), "kept");
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", old.join("uploads/evil")).unwrap();
    let new = app.cfg.root.join("rp-content");
    write(&new.join("uploads/2024/01/doc.txt"), "same");
    crate::themes::forget_list();
    let before = snapshot(&old);

    // Proposed by an agent, approved by the owner.
    let admin = admin_id(&app);
    let c = crate::ai::changes::propose(&app, "finish_migration", json!({}), "Finish".into(), "signed off", "", "t", admin).unwrap();
    assert!(c["diff"].as_str().unwrap().contains("rp-content") && c["diff"].as_str().unwrap().contains("uploads"), "{}", c["diff"]);
    let done = crate::ai::changes::approve(&app, c["id"].as_str().unwrap(), admin).unwrap();
    assert_eq!(done["status"], "applied", "{}", done["result"]);
    assert!(!crate::ai::changes::can_roll_back(&done));
    finish_all(&app);
    let st = finish::state(&app);
    assert_eq!(st["status"], "done", "{st}");
    assert!(st["skipped"].as_u64().unwrap() >= 1, "the file already there with the same contents is skipped: {st}");

    assert_eq!(std::fs::read(new.join("uploads/2024/01/photo.jpg")).unwrap(), b"JPEGDATA");
    assert!(std::fs::symlink_metadata(new.join("uploads/evil")).is_err(), "links are not copied");
    assert!(new.join(format!("themes/{}/style.css", crate::themes::DEFAULT_THEME)).is_file(), "the RustPress theme is installed");
    assert!(!new.join("themes/wpclassic").exists() && !new.join("plugins/old-unused").exists(), "unused WordPress code stays behind");
    assert!(new.join("plugins/wasm-hello/plugin.json").is_file() && new.join("plugins/hello-php/hello-php.php").is_file());
    assert_eq!(std::fs::read_to_string(new.join("plugins/wasm-hello/.settings-private")).unwrap(), "kept", "what packages leave out comes along");
    assert_eq!(snapshot(&old), before, "the old folder is untouched");
    let cfg = std::fs::read_to_string(app.cfg.file()).unwrap();
    assert!(cfg.contains("content_dir = \"rp-content\""), "{cfg}");

    // After the restart: old /wp-content/ links are served from rp-content.
    let cfg = crate::config::Config::load_or_create(&app.cfg.root).unwrap();
    assert_eq!(cfg.content_dir, "rp-content");
    let app2 = crate::app::App::new(cfg).unwrap();
    write(&new.join("uploads/2024/02/only-new.png"), "PNGDATA");
    let r = crate::media::serve_static(&app2, "/wp-content/uploads/2024/02/only-new.png").expect("an old-style link still serves");
    assert_eq!(r.body, b"PNGDATA");
    assert_eq!(crate::media::serve_static(&app2, "/wp-content/uploads/2024/01/photo.jpg").unwrap().body, b"JPEGDATA");
}

#[test]
fn finishing_copies_a_sqlite_database_inside_the_old_folder() {
    let app = crate::testsite::site_with("wpm-finish-db", |c| {
        c.content_dir = "wp-content".into();
        c.database_url = "sqlite://wp-content/database.sqlite".into();
    });
    app.cfg.set_values(&[("content_dir", "wp-content"), ("database_url", "sqlite://wp-content/database.sqlite")]).unwrap();
    app.update_option("blogname", "Copied Site");
    finish::start(&app, admin_id(&app)).unwrap();
    finish_all(&app);
    assert_eq!(finish::state(&app)["status"], "done", "{}", finish::state(&app));
    let copy = app.cfg.root.join("rp-content/database.sqlite");
    let c = rusqlite::Connection::open(&copy).unwrap();
    let name: String = c.query_row(&format!("SELECT option_value FROM {}options WHERE option_name = 'blogname'", app.db.prefix), [], |r| r.get(0)).unwrap();
    assert_eq!(name, "Copied Site");
    assert!(app.cfg.root.join("wp-content/database.sqlite").is_file(), "the old database stays");
    let cfg = std::fs::read_to_string(app.cfg.file()).unwrap();
    assert!(cfg.contains("database_url = \"sqlite://rp-content/database.sqlite\""), "{cfg}");
}

#[test]
fn finishing_refuses_nested_or_same_folders() {
    let nested = crate::testsite::site_with("wpm-nested", |c| c.content_dir = "rp-content/wp-content".into());
    let e = finish::plan(&nested, false).err().expect("nested folders are refused");
    assert!(e.contains("inside one another"), "{e}");
    assert!(finish::start(&nested, admin_id(&nested)).is_err());
    let same = crate::testsite::site("wpm-same");
    assert!(finish::plan(&same, false).unwrap_err().contains("already uses"));
    // A WordPress theme still active: not yet.
    let wp = crate::testsite::site_with("wpm-notyet", |c| c.content_dir = "wp-content".into());
    write(&wp.cfg.themes_dir().join("wpclassic/style.css"), "/*\nTheme Name: WP Classic\n*/");
    write(&wp.cfg.themes_dir().join("wpclassic/index.php"), "<?php");
    wp.update_option("stylesheet", "wpclassic");
    crate::themes::forget_list();
    assert!(finish::plan(&wp, false).unwrap_err().contains("still a WordPress theme"));
}
