//! Plugin failures that must never open the door, on a temporary site:
//! * security hooks fail closed (a plugin that errors on `authenticate`, `user_has_cap` or
//!   `rest_authentication_errors` refuses, it isn't skipped);
//! * only failing to start turns a plugin off, never a hook failing for visitors, and never a
//!   plugin guarding a security hook;
//! * signed packages: tampering, wrong keys and signed-to-unsigned updates are refused.

use crate::app::{App, AppRef};
use serde_json::json;
use std::path::{Path, PathBuf};

const PASSWORD: &str = "guard-test-Password-9183";

fn site(name: &str) -> (AppRef, PathBuf) {
    let root = std::env::temp_dir().join(format!("rp-guard-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
    crate::testsite::database(&mut cfg);
    let app = crate::app::App::new(cfg).unwrap();
    crate::install::install(
        &app,
        &crate::install::InstallInput {
            url: "http://localhost".into(),
            title: "Guard Test".into(),
            admin_user: "admin".into(),
            admin_password: PASSWORD.into(),
            admin_email: "admin@example.com".into(),
            public: true,
            sample_content: false,
        },
    )
    .unwrap();
    crate::plugins::ensure_bundled(&app);
    (app, root)
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    std::fs::create_dir_all(dir).unwrap();
    for (name, text) in files {
        if let Some(p) = dir.join(name).parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(dir.join(name), text).unwrap();
    }
}

/// The login form, posted from `ip`: true when it signed in (a redirect with a cookie).
fn form_login(app: &App, ip: &str) -> (bool, String) {
    crate::app::set_ctx(crate::app::RequestCtx::default());
    let mut h = std::collections::HashMap::new();
    h.insert("host".to_string(), "localhost".to_string());
    let mut req = crate::http::Req::new("POST", "/rp-login.php", h, vec![], ip);
    req.post = crate::http::Params::parse(&format!("log=admin&pwd={PASSWORD}"));
    let r = crate::login::handle(app, &req);
    (r.status == 302, String::from_utf8_lossy(&r.body).to_string())
}

/// App sign-in (POST /rp/v1/token): the status.
fn app_login(app: &App, ip: &str) -> u16 {
    crate::app::set_ctx(crate::app::RequestCtx::default());
    let params = json!({"username": "admin", "password": PASSWORD, "device": "test"});
    crate::apptokens::rest(app, "POST", "", params.as_object().unwrap(), ip, true, None).0
}

fn rest_status(app: &App) -> u16 {
    crate::app::set_ctx(crate::app::RequestCtx::default());
    let mut h = std::collections::HashMap::new();
    h.insert("host".to_string(), "localhost".to_string());
    crate::rest::handle(app, &crate::http::Req::new("GET", "/wp-json/wp/v2/types", h, vec![], "10.9.0.1")).status
}

#[test]
fn security_hooks_fail_closed() {
    let (app, root) = site("closed");
    let app: &App = &app;
    // Before: everything works.
    assert!(form_login(app, "10.1.0.1").0);
    assert_eq!(app_login(app, "10.1.0.2"), 200);
    assert!(app.user_can(1, "edit_posts", None));
    assert_eq!(rest_status(app), 200);
    // A security plugin whose checks fail (an error here; a time-out or a stopped service is the
    // same error to the core).
    write(
        &app.cfg.plugins_dir().join("zz-guard"),
        &[
            ("plugin.json", r#"{"name": "ZZ Guard", "runtime": "js", "entry": "plugin.js", "permissions": ["full"]}"#),
            (
                "plugin.js",
                r#"const wp = require('rustpress')();
const down = () => { throw new Error('guard is down'); };
wp.addFilter('authenticate', down);
wp.addFilter('user_has_cap', down);
wp.addFilter('rest_authentication_errors', down);
wp.addFilter('zz_harmless', down);
wp.run();"#,
            ),
        ],
    );
    app.plugins.activate(app, "zz-guard").unwrap();
    let (ok, page) = form_login(app, "10.1.0.3");
    assert!(!ok, "the login form must refuse when the second factor fails");
    assert!(page.contains("security check"), "says why");
    assert_eq!(app_login(app, "10.1.0.4"), 401, "app sign-in refuses too");
    assert!(!app.user_can(1, "edit_posts", None), "a failed user_has_cap denies");
    assert_eq!(rest_status(app), 503, "a failed rest_authentication_errors refuses the request");
    // Ordinary filters stay fault tolerant: the value passes through unchanged.
    assert_eq!(crate::hooks::apply_filters(app, "zz_harmless", json!("v"), &[]), json!("v"));
    // Visitors' requests failing a hook many times never switch the plugin off.
    for _ in 0..20 {
        assert!(!app.user_can(1, "edit_posts", None));
    }
    assert!(app.plugins.is_active("zz-guard"));
    // Even failing to start, a plugin guarding sign-in stays on (turning it off would let
    // everyone through); its checks keep refusing.
    for _ in 0..crate::plugins::health::START_FAILURES + 1 {
        crate::plugins::health::start_failed(app, "zz-guard", "the plugin service exited early (exit status: 1)");
    }
    assert!(app.plugins.is_active("zz-guard") && crate::plugins::active_slugs(app).contains(&"zz-guard".to_string()));
    app.plugins.deactivate(app, "zz-guard");
    assert!(form_login(app, "10.1.0.5").0);
    app.plugins.stop_all();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn start_failures_turn_a_plugin_off_and_the_owner_can_turn_it_on() {
    let (app, root) = site("autooff");
    let app: &App = &app;
    use crate::plugins::health;
    write(&app.cfg.plugins_dir().join("zz-crashy"), &[("plugin.json", r#"{"name": "ZZ Crashy", "runtime": "none"}"#)]);
    app.plugins.activate(app, "zz-crashy").unwrap();
    // Starts that failed for want of memory or time don't count (a flood could cause them).
    for _ in 0..5 {
        health::start_failed(app, "zz-crashy", "spawn failed: Resource temporarily unavailable (os error 11)");
    }
    assert!(app.plugins.is_active("zz-crashy"));
    health::start_failed(app, "zz-crashy", "describe failed: SyntaxError");
    health::start_failed(app, "zz-crashy", "describe failed: SyntaxError");
    assert!(app.plugins.is_active("zz-crashy"));
    health::start_failed(app, "zz-crashy", "describe failed: SyntaxError\x1b[31m");
    assert!(!app.plugins.is_active("zz-crashy"), "third start failure in ten minutes");
    assert!(!crate::plugins::active_slugs(app).contains(&"zz-crashy".to_string()));
    let (reason, error, _) = health::auto_off(app, "zz-crashy").expect("the reason is kept");
    assert!(reason.contains("failed to start"));
    assert_eq!(error, "describe failed: SyntaxError [31m", "control characters stripped");
    // A breaker trip of a background job leaves a notice too.
    health::record_trip(app, "zz-crashy", "zz_sync", "HTTP 500 <script>", chrono::Utc::now().timestamp() + 60, 1);
    assert_eq!(health::notices(app, "zz-crashy").len(), 1);
    // The Plugins screen shows both, escaped.
    let page = plugins_screen(app);
    assert!(page.contains("Turned off by RustPress") && page.contains("zz_sync") && page.contains("HTTP 500 &lt;script&gt;") && !page.contains("<script>\""), "notices on the Plugins screen");
    // The owner turns it on again: the notices are done with.
    app.plugins.activate(app, "zz-crashy").unwrap();
    assert!(health::auto_off(app, "zz-crashy").is_none() && health::notices(app, "zz-crashy").is_empty());
    app.plugins.deactivate(app, "zz-crashy");
    let _ = std::fs::remove_dir_all(root);
}

fn plugins_screen(app: &App) -> String {
    let admin = app.get_user(1).unwrap();
    crate::app::set_ctx(crate::app::RequestCtx { user_id: admin.id, ..Default::default() });
    let mut h = std::collections::HashMap::new();
    h.insert("host".to_string(), "localhost".to_string());
    let req = crate::http::Req::new("GET", "/rp-admin/plugins.php", h, vec![], "127.0.0.1");
    let s = crate::admin::Screen { app, req: &req, uid: admin.id };
    String::from_utf8_lossy(&crate::admin::screens::plugins(&s).body).to_string()
}

fn zip_of(slug: &str, dir: &Path) -> Vec<u8> {
    crate::archive::pack(&[(slug.to_string(), dir.to_path_buf())]).unwrap()
}

#[test]
fn signed_packages_pin_their_key() {
    use crate::plugins::signing;
    let (app, root) = site("signed");
    let app: &App = &app;
    let work = root.join("work");
    let (ka, kb) = (work.join("a.pem"), work.join("b.pem"));
    std::fs::create_dir_all(&work).unwrap();
    let pub_a = signing::keygen(&ka).unwrap();
    signing::keygen(&kb).unwrap();
    let (a, b) = (signing::load_key(&ka).unwrap(), signing::load_key(&kb).unwrap());
    let src = work.join("zz-signed");
    write(&src, &[("plugin.json", r#"{"name": "ZZ Signed", "runtime": "none", "version": "1.0.0"}"#), ("lib/x.txt", "one")]);
    signing::sign_dir(&a, &src).unwrap();

    // Valid signature: installed, shown, key pinned.
    let done = app.plugins.install_upload(app, "zz-signed.zip", &zip_of("zz-signed", &src), false).unwrap();
    assert_eq!(done.signer.as_deref(), Some(signing::fingerprint(&pub_a).as_str()));
    assert!(done.signed_label().starts_with("Signed by key "));
    assert_eq!(signing::pinned(app, "zz-signed").as_deref(), Some(pub_a.as_str()));

    // An update signed by the same key: fine.
    write(&src, &[("lib/x.txt", "two")]);
    signing::sign_dir(&a, &src).unwrap();
    assert!(app.plugins.install_upload(app, "zz-signed.zip", &zip_of("zz-signed", &src), true).unwrap().replaced);

    // Wrong key on update: refused, the installed files untouched.
    write(&src, &[("lib/x.txt", "evil")]);
    signing::sign_dir(&b, &src).unwrap();
    let e = app.plugins.install_upload(app, "zz-signed.zip", &zip_of("zz-signed", &src), true).unwrap_err();
    assert!(e.contains("signed by key") && e.contains("refused"), "{e}");
    assert_eq!(std::fs::read_to_string(app.cfg.plugins_dir().join("zz-signed/lib/x.txt")).unwrap(), "two");

    // Signed to unsigned: refused (also as part of a package).
    std::fs::remove_file(src.join(signing::SIG_FILE)).unwrap();
    let e = app.plugins.install_upload(app, "zz-signed.zip", &zip_of("zz-signed", &src), true).unwrap_err();
    assert!(e.contains("unsigned"), "{e}");
    write(&work, &[("package.json", r#"{"type": "rustpress-package"}"#)]);
    let pkg = crate::archive::pack(&[(String::new(), work.join("package.json")), ("zz-signed".into(), src.clone())]).unwrap();
    assert!(app.plugins.install_package(app, &pkg, true).unwrap_err().contains("unsigned"));

    // Tampered after signing, or a file added after signing: refused (a new plugin, no pin).
    let t = work.join("zz-tampered");
    write(&t, &[("plugin.json", r#"{"name": "ZZ Tampered", "runtime": "none"}"#), ("code.js", "good")]);
    signing::sign_dir(&a, &t).unwrap();
    write(&t, &[("code.js", "bad")]);
    let e = app.plugins.install_upload(app, "zz-tampered.zip", &zip_of("zz-tampered", &t), false).unwrap_err();
    assert!(e.contains("doesn't match") && e.contains("changed: code.js"), "{e}");
    write(&t, &[("code.js", "good"), ("extra.js", "added")]);
    let e = app.plugins.install_upload(app, "zz-tampered.zip", &zip_of("zz-tampered", &t), false).unwrap_err();
    assert!(e.contains("added: extra.js"), "{e}");
    assert!(!app.cfg.plugins_dir().join("zz-tampered").exists());

    // Unsigned to unsigned: still allowed. Unsigned to signed pins the key.
    let u = work.join("zz-plain");
    write(&u, &[("plugin.json", r#"{"name": "ZZ Plain", "runtime": "none"}"#)]);
    let done = app.plugins.install_upload(app, "zz-plain.zip", &zip_of("zz-plain", &u), false).unwrap();
    assert!(done.signer.is_none() && done.signed_label() == "Unsigned");
    write(&u, &[("readme.txt", "v2")]);
    assert!(app.plugins.install_upload(app, "zz-plain.zip", &zip_of("zz-plain", &u), true).is_ok());
    signing::sign_dir(&b, &u).unwrap();
    assert!(app.plugins.install_upload(app, "zz-plain.zip", &zip_of("zz-plain", &u), true).unwrap().signer.is_some());
    assert!(signing::pinned(app, "zz-plain").is_some());

    // Removing the plugin forgets the key: an unsigned copy installs fresh.
    app.plugins.delete(app, "zz-signed").unwrap();
    assert!(signing::pinned(app, "zz-signed").is_none());
    assert!(app.plugins.install_upload(app, "zz-signed.zip", &zip_of("zz-signed", &src), false).unwrap().signer.is_none());

    // A zip holding the same file twice is refused outright.
    // (Written under two names, then one renamed in place: zip writers refuse to do it.)
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in [("zz-twice/plugin.json", "{\"name\": \"Twice\", \"runtime\": \"none\"}"), ("zz-twice/plugin.jsoX", "{\"name\": \"Other\", \"runtime\": \"none\"}")] {
        use std::io::Write;
        w.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        w.write_all(body.as_bytes()).unwrap();
    }
    let mut data = w.finish().unwrap().into_inner();
    let needle = b"plugin.jsoX";
    while let Some(i) = data.windows(needle.len()).position(|x| x == needle) {
        data[i + needle.len() - 1] = b'n';
    }
    let e = app.plugins.install_upload(app, "zz-twice.zip", &data, false).unwrap_err();
    assert!(e.contains("twice") || e.contains("valid zip"), "{e}");
    assert!(!app.cfg.plugins_dir().join("zz-twice").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_security_plugin_that_fails_to_load_still_refuses() {
    let (app, root) = site("unloaded");
    let app: &App = &app;
    let dir = app.cfg.plugins_dir().join("zz-2fa");
    write(
        &dir,
        &[
            ("plugin.json", r#"{"name": "ZZ 2FA", "runtime": "js", "entry": "plugin.js", "permissions": ["full"]}"#),
            ("plugin.js", "const wp = require('rustpress')();\nwp.addFilter('authenticate', (u) => u);\nwp.run();"),
        ],
    );
    app.plugins.activate(app, "zz-2fa").unwrap();
    assert!(form_login(app, "10.2.0.1").0, "loaded and passing: sign-in works");
    // A bad update: the plugin no longer loads, so its hooks are gone.
    write(&dir, &[("plugin.js", "this is not javascript (")]);
    assert!(app.plugins.reload(app, "zz-2fa").is_err());
    assert!(!app.plugins.is_active("zz-2fa") && crate::plugins::active_slugs(app).contains(&"zz-2fa".to_string()));
    assert!(!form_login(app, "10.2.0.2").0, "its check must not silently disappear");
    // Failing to start again and again never turns it off.
    for _ in 0..crate::plugins::health::START_FAILURES + 1 {
        crate::plugins::health::start_failed(app, "zz-2fa", "the plugin service exited early (exit status: 1)");
    }
    assert!(crate::plugins::active_slugs(app).contains(&"zz-2fa".to_string()));
    // Turned off on purpose (CLI, safe mode): its checks go with it.
    app.plugins.deactivate(app, "zz-2fa");
    assert!(form_login(app, "10.2.0.3").0);
    app.plugins.stop_all();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn signatures_cover_every_unpacked_file_and_refuse_downgrades() {
    use crate::plugins::signing;
    let (app, root) = site("sigjunk");
    let app: &App = &app;
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let key = work.join("k.pem");
    signing::keygen(&key).unwrap();
    let k = signing::load_key(&key).unwrap();
    let src = work.join("zz-junk");
    write(&src, &[("plugin.json", r#"{"name": "ZZ Junk", "runtime": "none", "version": "2.0.0"}"#)]);
    signing::sign_dir(&k, &src).unwrap();
    app.plugins.install_upload(app, "zz-junk.zip", &zip_of("zz-junk", &src), false).unwrap();
    // A file whose name only starts like macOS litter is unpacked, so it must be signed.
    write(&src, &[("__MACOSXevil.php", "<?php\n/* Plugin Name: Evil */")]);
    let e = app.plugins.install_upload(app, "zz-junk.zip", &zip_of("zz-junk", &src), true).unwrap_err();
    assert!(e.contains("__MACOSXevil.php"), "{e}");
    assert!(!app.cfg.plugins_dir().join("zz-junk/__MACOSXevil.php").exists());
    std::fs::remove_file(src.join("__MACOSXevil.php")).unwrap();
    // Real litter (a __MACOSX folder, .DS_Store) is left out on both sides.
    write(&src, &[("__MACOSX/._plugin.json", "x"), (".DS_Store", "x")]);
    assert!(app.plugins.install_upload(app, "zz-junk.zip", &zip_of("zz-junk", &src), true).is_ok());
    // An older version, even signed by the same key: refused.
    write(&src, &[("plugin.json", r#"{"name": "ZZ Junk", "runtime": "none", "version": "1.0.0"}"#)]);
    signing::sign_dir(&k, &src).unwrap();
    let e = app.plugins.install_upload(app, "zz-junk.zip", &zip_of("zz-junk", &src), true).unwrap_err();
    assert!(e.contains("older"), "{e}");
    let _ = std::fs::remove_dir_all(root);
}
