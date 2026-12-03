//! A fresh installed site in a temporary folder, for tests that need the whole core
//! (capabilities, posts, comments, requests). `tag` keeps sites of parallel tests apart.

use crate::app::AppRef;

pub fn site(tag: &str) -> AppRef {
    site_with(tag, |_| {})
}

/// The same, with config switches changed before the site starts.
pub fn site_with(tag: &str, change: impl FnOnce(&mut crate::config::Config)) -> AppRef {
    let root = std::env::temp_dir().join(format!("rp-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
    cfg.database_url = "sqlite://rp-content/database.sqlite".into();
    change(&mut cfg);
    let app = crate::app::App::new(cfg).unwrap();
    crate::install::install(
        &app,
        &crate::install::InstallInput {
            url: "http://localhost".into(),
            title: "Test".into(),
            admin_user: "admin".into(),
            admin_password: crate::util::random_token(16),
            admin_email: "admin@example.com".into(),
            public: true,
            sample_content: false,
        },
    )
    .unwrap();
    app
}

/// A user with `role`; returns the id.
pub fn user(app: &crate::app::App, login: &str, role: &str) -> i64 {
    app.insert_user(login, &format!("{login}@example.com"), &crate::util::random_token(16), role, "").unwrap()
}
