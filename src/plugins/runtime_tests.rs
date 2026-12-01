//! Plugins in every runtime, through the real hook path, on a temporary site: sandboxed
//! JavaScript always; PHP, Python and Node when they are installed (skipped otherwise).
//!
//! Each plugin answers the same contract:
//! * `zz_title` filter registered three times (two at priority 10, one at 20) appending
//!   `+a`, `+b` and `+c:<blogname>` (a call back into the core): each must run exactly once;
//! * `zz_batch` filter appending `!`, answered for many values in one `filter_batch` call;
//! * `zz_meta` filter reading two meta fields of post 1 (the SDK's per-call meta cache).

use crate::app::{App, AppRef};
use serde_json::{json, Value};
use std::path::Path;

fn site() -> (AppRef, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("rp-runtimes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
    cfg.database_url = "sqlite://rp-content/database.sqlite".into();
    let app = crate::app::App::new(cfg).unwrap();
    crate::install::install(
        &app,
        &crate::install::InstallInput {
            url: "http://localhost".into(),
            title: "Runtime Test".into(),
            admin_user: "admin".into(),
            admin_password: crate::util::random_token(16),
            admin_email: "admin@example.com".into(),
            public: true,
            sample_content: true,
        },
    )
    .unwrap();
    crate::plugins::ensure_bundled(&app);
    crate::server::start_local_host_api(app.clone());
    app.set_post_meta(1, "zz_a", "1");
    app.set_post_meta(1, "zz_b", "2");
    (app, root)
}

fn have(bin: &str) -> bool {
    std::process::Command::new(bin).arg("--version").output().is_ok_and(|o| o.status.success())
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    std::fs::create_dir_all(dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
}

/// The contract, checked for one active plugin.
fn check(app: &App, slug: &str) {
    let title = crate::hooks::apply_filters(app, "zz_title", json!("T"), &[]);
    assert_eq!(title, json!("T+a+b+c:Runtime Test"), "{slug}: every callback once, in priority order");
    let _ = crate::plugins::take_call_stats();
    let items: Vec<(Value, Vec<Value>)> = (0..5).map(|i| (json!(format!("v{i}")), vec![])).collect();
    let out = crate::hooks::apply_filters_batch(app, "zz_batch", items);
    assert_eq!(out, (0..5).map(|i| json!(format!("v{i}!"))).collect::<Vec<_>>(), "{slug}: batch results");
    let (calls, _) = crate::plugins::take_call_stats();
    assert_eq!(calls, 1, "{slug}: five values in one call");
    let meta = crate::hooks::apply_filters(app, "zz_meta", json!(""), &[]);
    assert_eq!(meta, json!("1,2"), "{slug}: meta read through the SDK");
}

/// Archive templates get the term as data, and posts get what plugins add in one call (#6).
fn archive_data(app: &App) {
    write(&app.cfg.themes_dir().join("zz-theme"), &[("style.css", "/*\nTheme Name: ZZ\n*/")]);
    write(&app.cfg.themes_dir().join("zz-theme/templates"), &[("index.html", "{{ archive|tojson }}|{{ posts[0].data|tojson }}")]);
    crate::themes::switch(app, "zz-theme").unwrap();
    let _ = crate::plugins::take_call_stats();
    let (status, html) = crate::frontend::render_path(app, "/?cat=1").unwrap();
    assert_eq!(status, 200, "{html}");
    let (archive, data) = html.trim().split_once('|').unwrap();
    let archive: Value = serde_json::from_str(archive).unwrap();
    assert_eq!(archive["kind"], json!("term"));
    assert_eq!(archive["name"], json!("Uncategorized"));
    assert_eq!(archive["term"]["slug"], json!("uncategorized"));
    assert_eq!(archive["term"]["taxonomy"], json!("category"));
    assert_eq!(archive["taxonomy"]["name"], json!("category"));
    let data: Value = serde_json::from_str(data).unwrap();
    assert_eq!(data["where"], json!("list"));
    assert!(data["n"].as_i64().is_some_and(|n| n > 0), "{data}");
    crate::themes::switch(app, "twentyrust").unwrap();
}

#[test]
fn every_runtime_answers_the_contract() {
    let (app, root) = site();
    let plugins = app.cfg.plugins_dir();

    // Sandboxed JavaScript: always.
    write(&plugins.join("zz-js"), &[
        ("plugin.json", r#"{"name": "ZZ JS", "runtime": "js", "entry": "plugin.js", "permissions": ["content:read"]}"#),
        ("plugin.js", r#"const wp = require('rustpress')();
wp.addFilter('zz_title', (v) => v + '+a', 10);
wp.addFilter('zz_title', (v) => v + '+b', 10);
wp.addAction('zz_title', () => {}, 10); // an action on the same hook and priority: still one call
wp.addFilter('zz_title', async (v) => v + '+c:' + (await wp.getOption('blogname')), 20);
const { bang } = require('./lib/bang'); // the plugin's own files, as in Node
wp.addFilter('zz_batch', bang);
wp.addFilter('zz_meta', async () => [await wp.getPostMeta(1, 'zz_a'), await wp.getPostMeta(1, 'zz_b')].join(','));
wp.addFilter('rp_post_data', (data, posts, where) => data.map((d, i) => ({ ...d, n: posts[i].id, where })), 10, 3);
wp.run();"#),
    ]);
    write(&plugins.join("zz-js/lib"), &[
        ("bang.js", "const { mark } = require('../data/mark.json');\nexports.bang = (v) => v + mark;"),
    ]);
    write(&plugins.join("zz-js/data"), &[("mark.json", r#"{"mark": "!"}"#)]);
    // Browser code next to it isn't part of the sandboxed bundle.
    write(&plugins.join("zz-js/assets/js"), &[("front.js", "import x from './x.js'; fetch('/'); export default x;")]);
    write(&plugins.join("zz-js"), &[("tsconfig.json", "{ // comments are fine here\n}")]);
    app.plugins.activate(&app, "zz-js").unwrap();
    check(&app, "zz-js");
    archive_data(&app);
    app.plugins.deactivate(&app, "zz-js");

    if have(&crate::plugins::process::php()) {
        write(&plugins.join("zz-php"), &[(
            "zz-php.php",
            r#"<?php
/**
 * Plugin Name: ZZ PHP
 * Permissions: content:read
 */
add_filter( 'zz_title', function ( $v ) { return $v . '+a'; }, 10 );
add_filter( 'zz_title', function ( $v ) { return $v . '+b'; }, 10 );
add_filter( 'zz_title', function ( $v ) { return $v . '+c:' . get_option( 'blogname' ); }, 20 );
add_filter( 'zz_batch', function ( $v ) { return $v . '!'; } );
add_filter( 'zz_meta', function () { return get_post_meta( 1, 'zz_a', true ) . ',' . get_post_meta( 1, 'zz_b', true ); } );
"#,
        )]);
        app.plugins.activate(&app, "zz-php").unwrap();
        check(&app, "zz-php");
        app.plugins.deactivate(&app, "zz-php");
    } else {
        eprintln!("PHP not installed: skipped");
    }

    if have("python3") {
        write(&plugins.join("zz-py"), &[
            ("plugin.json", r#"{"name": "ZZ Python", "runtime": "stdio", "entry": "main.py", "permissions": ["content:read"]}"#),
            ("main.py", r#"import os, sys
sys.path.insert(0, os.path.join(os.environ["WP_RS_SDK"], "python"))
import wp_plugin as wp
wp.add_filter("zz_title", lambda v: v + "+a", 10)
wp.add_filter("zz_title", lambda v: v + "+b", 10)
wp.add_filter("zz_title", lambda v: v + "+c:" + str(wp.get_option("blogname")), 20)
wp.add_filter("zz_batch", lambda v: v + "!")
wp.add_filter("zz_meta", lambda v: "%s,%s" % (wp.get_post_meta(1, "zz_a"), wp.get_post_meta(1, "zz_b")))
wp.run()
"#),
        ]);
        app.plugins.activate(&app, "zz-py").unwrap();
        check(&app, "zz-py");
        app.plugins.deactivate(&app, "zz-py");
    } else {
        eprintln!("Python not installed: skipped");
    }

    if have("node") {
        write(&plugins.join("zz-node"), &[
            ("plugin.json", r#"{"name": "ZZ Node", "runtime": "http", "serve": ["node", "server.js"], "permissions": ["content:read"]}"#),
            ("server.js", r#"const wp = require(process.env.WP_RS_SDK + '/js/wp-plugin.js')();
wp.addFilter('zz_title', (v) => v + '+a', 10);
wp.addFilter('zz_title', (v) => v + '+b', 10);
wp.addFilter('zz_title', async (v) => v + '+c:' + (await wp.getOption('blogname')), 20);
wp.addFilter('zz_batch', (v) => v + '!');
wp.addFilter('zz_meta', async () => [await wp.getPostMeta(1, 'zz_a'), await wp.getPostMeta(1, 'zz_b')].join(','));
wp.run();"#),
        ]);
        app.plugins.activate(&app, "zz-node").unwrap();
        check(&app, "zz-node");
        app.plugins.deactivate(&app, "zz-node");
    } else {
        eprintln!("Node not installed: skipped");
    }

    workspace_copies(&app);
    app.plugins.stop_all();
    let _ = std::fs::remove_dir_all(&root);
}

/// Changing an installed plugin starts from a copy of it; private files never reach the copy and
/// survive the install; a copy older than the installed version is flagged.
fn workspace_copies(app: &App) {
    use crate::ai::workspace as ws;
    let live = app.cfg.plugins_dir().join("zz-ws");
    write(&live, &[
        ("plugin.json", r#"{"name": "ZZ WS", "runtime": "js", "entry": "plugin.js", "version": "1.2.0"}"#),
        ("plugin.js", "const wp = require('rustpress')(); wp.run();"),
        ("config.php", "<?php $key = 'secret';"),
        ("config.js", "module.exports = { key: 'secret' };"),
        ("service-account.json", r#"{"private_key": "x"}"#),
        (".env", "TOKEN=x"),
    ]);
    write(&live.join("data"), &[("orders.json", "[1,2]")]);
    write(&live.join("node_modules/dep"), &[("index.js", "module.exports = 1;")]);
    let note = ws::ensure_project(app, "zz-ws").expect("copied");
    assert!(note.contains("1.2.0") && note.contains("config.php"), "{note}");
    let copy = ws::project_dir(app, "zz-ws").unwrap();
    assert!(copy.join("plugin.js").is_file());
    for private in ["config.php", "config.js", "service-account.json", "data/orders.json", ".env", "node_modules/dep/index.js"] {
        assert!(!copy.join(private).exists(), "{private} must stay with the installed copy");
        assert!(!ws::agent_visible(private), "{private} is private");
    }
    assert!(ws::agent_visible("lib/orders.js") && ws::agent_visible("languages/zz-ws-ar.json") && ws::agent_visible("assets/logo.png"));
    assert!(ws::stale(app, "zz-ws").is_none());
    // An install of the copy keeps the private files.
    std::fs::write(copy.join("plugin.js"), "const wp = require('rustpress')(); /* new */ wp.run();").unwrap();
    let aside = std::env::temp_dir().join(format!("rp-ws-aside-{}", std::process::id()));
    ws::keep_private(&live, &aside).unwrap();
    std::fs::remove_dir_all(&live).unwrap();
    for (rel, _) in ws::walk(&copy, 100) {
        let to = live.join(&rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(copy.join(&rel), to).unwrap();
    }
    ws::restore_private(&live, &aside).unwrap();
    assert!(!aside.exists());
    assert!(std::fs::read_to_string(live.join("plugin.js")).unwrap().contains("new"));
    for private in ["config.php", "config.js", "service-account.json", "data/orders.json", ".env", "node_modules/dep/index.js"] {
        assert!(live.join(private).is_file(), "{private} kept on install");
    }
    // The install recorded what went live; the owner then edits the installed code by hand and
    // the agent's copy (untouched since) picks it up.
    let installed = ws::file_hashes(&live).unwrap();
    ws::write_origin(&copy, "plugin", "1.2.0", &installed, &[]).unwrap();
    std::fs::write(live.join("plugin.js"), "const wp = require('rustpress')(); /* owner edit */ wp.run();").unwrap();
    std::fs::write(live.join("extra.js"), "exports.x = 1;").unwrap();
    let note = ws::ensure_project(app, "zz-ws").expect("pulled");
    assert!(note.contains("plugin.js") && note.contains("extra.js"), "{note}");
    assert!(std::fs::read_to_string(copy.join("plugin.js")).unwrap().contains("owner edit"));
    assert!(copy.join("extra.js").is_file());
    assert!(ws::stale(app, "zz-ws").is_none());
    assert!(ws::ensure_project(app, "zz-ws").is_none(), "nothing new");
    // Both sides change the same file: a conflict until the agent writes its merge.
    std::fs::write(copy.join("plugin.js"), "const wp = require('rustpress')(); /* agent */ wp.run();").unwrap();
    std::fs::write(live.join("plugin.js"), "const wp = require('rustpress')(); /* owner again */ wp.run();").unwrap();
    let note = ws::ensure_project(app, "zz-ws").expect("conflict");
    assert!(note.contains("changed both") && note.contains("plugin.js"), "{note}");
    assert!(std::fs::read_to_string(copy.join("plugin.js")).unwrap().contains("agent"), "the agent's work is never overwritten");
    assert!(ws::stale(app, "zz-ws").is_some());
    ws::resolved(app, "zz-ws", "plugin.js");
    assert!(ws::stale(app, "zz-ws").is_none());
    ws::delete_project(app, "zz-ws").unwrap();
    assert!(!copy.exists());
}
