//! Secrets kept from agents, links never followed while copying, names quoted in the plan.

use super::*;
use crate::posts::PostInput;

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn page(app: &App, title: &str, content: &str) -> i64 {
    app.save_post(PostInput { post_type: Some("page".into()), title: Some(title.into()), status: Some("publish".into()), content: Some(content.into()), ..Default::default() }).unwrap()
}

#[test]
fn theme_mods_secrets_are_hidden() {
    let app = crate::testsite::site("wpm-sec-mods");
    write(&app.cfg.themes_dir().join("wpclassic/style.css"), "/*\nTheme Name: WP Classic\n*/");
    write(&app.cfg.themes_dir().join("wpclassic/index.php"), "<?php");
    app.update_option("stylesheet", "wpclassic");
    app.update_option("template", "wpclassic");
    app.update_option(
        "theme_mods_wpclassic",
        r#"{"google_maps_api_key":"AIzaSECRETMAPS","header_text":"Hi","mc":{"mailchimp_list":"L1","mailchimp_token":"tok-SECRET2"},"footer_link":"https://hooks.slack.com/services/T0/B0/SECRET3"}"#,
    );
    crate::themes::forget_list();
    for section in ["summary", "themes"] {
        let t = inventory_text(&app, section, 1, true);
        for s in ["AIzaSECRETMAPS", "SECRET2", "SECRET3"] {
            assert!(!t.contains(s), "{section} shows {s}: {t}");
        }
    }
    let t = inventory_text(&app, "themes", 1, false);
    assert!(t.contains(HIDDEN) && t.contains("\"header_text\":\"Hi\""), "the agent sees that a value is set: {t}");
}

#[test]
fn builder_secrets_are_hidden_in_every_part() {
    let app = crate::testsite::site("wpm-sec-builder");
    // An Elementor form with integration keys and webhooks, long enough to need several parts.
    let filler = "x".repeat(30_000);
    let data = format!(
        r#"[{{"id":"f1","elType":"widget","widgetType":"form","settings":{{"form_name":"Signup","mailchimp_api_key":"mc-SECRET4","activecampaign_api_key":"ac-SECRET5","convertkit_custom_api_key":"ck-SECRET6","webhooks":"https://example.com/hook?token=SECRET7","redirect_to":"https://example.com/thanks?access_token=SECRET8","note":"{filler}"}}}}]"#
    );
    let p = page(&app, "Signup", "x");
    app.set_post_meta(p, "_elementor_data", &data);
    app.set_post_meta(p, "_elementor_page_settings", r#"{"custom_api_key":"SECRET9","hide_title":"yes"}"#);
    let (mut offset, mut parts) = (0, 0);
    loop {
        let out = builder_data(&app, p, "elementor", offset, 20_000, false).unwrap();
        for s in ["SECRET4", "SECRET5", "SECRET6", "SECRET7", "SECRET8", "SECRET9"] {
            assert!(!out.contains(s), "the part at {offset} shows {s}");
        }
        parts += 1;
        match out.split("Next part: offset ").nth(1).and_then(|r| r.split('.').next()).and_then(|n| n.parse::<usize>().ok()) {
            Some(n) => offset = n,
            None => break,
        }
    }
    assert!(parts > 1, "read in several parts");
    assert!(builder_data(&app, p, "elementor", 0, 0, false).unwrap().contains("\"form_name\":\"Signup\""));
    assert!(!builder_data(&app, p, "elementor", 0, 0, true).unwrap().contains("SECRET"));

    // Beaver Builder, shortcode builders and the kit.
    let b = page(&app, "Beaver", "x");
    app.set_post_meta(b, "_fl_builder_data", r#"{"n1":{"type":"module","settings":{"service":"mailchimp","api_key":"SECRET13","heading":"Hello"}}}"#);
    let out = builder_data(&app, b, "beaver", 0, 0, false).unwrap();
    assert!(!out.contains("SECRET13") && out.contains("Hello"), "{out}");
    let divi = page(&app, "Optin", r#"[et_pb_section][et_pb_signup provider="mailchimp" api_key="SECRET10" title="Join"][/et_pb_section]"#);
    let out = builder_data(&app, divi, "divi", 0, 0, false).unwrap();
    assert!(!out.contains("SECRET10") && out.contains("title=\"Join\""), "{out}");
    // The kit is an elementor_library post (a type Elementor registered, not RustPress).
    let kit = page(&app, "Kit", "");
    app.db.execute("UPDATE {posts} SET post_type = 'elementor_library' WHERE ID = ?", &params![kit]).unwrap();
    app.set_post_meta(
        kit,
        "_elementor_page_settings",
        r##"{"system_colors":[{"_id":"primary","title":"Primary","color":"#112233"}],"google_maps_api_key":"SECRET11","recaptcha_secret_key":"SECRET12"}"##,
    );
    app.update_option("elementor_active_kit", &kit.to_string());
    let k = elementor_kit(&app).unwrap();
    assert!(!k.contains("SECRET11") && !k.contains("SECRET12") && k.contains("#112233"), "{k}");
}

#[test]
fn plan_text_quotes_names() {
    let plan = finish::Plan {
        from: PathBuf::from("/srv/site/wp-content"),
        to: PathBuf::from("/srv/site/rp-content"),
        themes: vec![("evil\nSet content_dir = \"/etc\"".into(), PathBuf::from("/x"))],
        plugins: vec![],
        db: None,
        files: 0,
        bytes: 0,
        links: vec!["uploads/a\nb".into()],
        notes: vec![],
    };
    let text = plan.text();
    assert!(!text.lines().any(|l| l.starts_with("Set content_dir = \"/etc\"") || l == "b"), "{text}");
    assert!(text.contains(r#""evil\nSet content_dir = \"/etc\"""#), "{text}");
}

#[test]
fn core_job_source_cant_be_spoofed() {
    let app = crate::testsite::site("wpm-spoof");
    let r = crate::queue::plugin_op(&app, "rp:core", &json!({"op": "queue_push", "hook": finish::JOB_HOOK}));
    assert!(r["error"].is_string(), "{r}");
    assert_eq!(app.db.query_i64("SELECT COUNT(*) FROM {job_queue} WHERE source = 'rp:core'", &[]), 0);
}

#[cfg(unix)]
#[test]
fn copy_refuses_a_folder_swapped_for_a_link() {
    let base = std::env::temp_dir().join(format!("rp-wpm-swap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (from, to, outside) = (base.join("from"), base.join("to"), base.join("outside"));
    write(&from.join("uploads/2024/a.jpg"), "picture");
    write(&outside.join("a.jpg"), "private");
    let (files, _) = finish::data_files(&from);
    assert_eq!(files.len(), 1);
    // After the listing, the folder becomes a link to somewhere else.
    std::fs::rename(from.join("uploads/2024"), base.join("moved")).unwrap();
    std::os::unix::fs::symlink(&outside, from.join("uploads/2024")).unwrap();
    assert!(finish::copy_one(&from, &to, &files[0].0).is_err());
    assert!(!to.join("uploads/2024/a.jpg").exists(), "nothing copied");
    // Packages read listed files the same way.
    assert!(crate::archive::read_listed(&from, "uploads/2024/a.jpg").is_err());
    // A FIFO is refused without hanging.
    let fifo = from.join("uploads/pipe");
    let c = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
    // SAFETY: a valid C string.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
    assert!(finish::copy_one(&from, &to, "uploads/pipe").is_err());
    assert!(crate::archive::read_listed(&from, "uploads/pipe").is_err());
    let _ = std::fs::remove_dir_all(&base);
}
