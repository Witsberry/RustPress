//! A fresh installed site in a temporary folder, for tests that need the whole core
//! (capabilities, posts, comments, requests). `tag` keeps sites of parallel tests apart.
//!
//! The database is a SQLite file in that folder, or with `RP_TEST_DATABASE_URL` set
//! (`mysql://…`, `mariadb://…`, `postgres://…`, an empty database) that server, each site in
//! its own table prefix, so the same tests run on every database (CI runs them on each).

use crate::app::AppRef;

pub fn site(tag: &str) -> AppRef {
    site_with(tag, |_| {})
}

/// The same, with config switches changed before the site starts.
pub fn site_with(tag: &str, change: impl FnOnce(&mut crate::config::Config)) -> AppRef {
    sweep_old_sites();
    let root = std::env::temp_dir().join(format!("rp-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
    database(&mut cfg);
    change(&mut cfg);
    // Many test sites start at once against one MySQL/Postgres server: a busy server can refuse
    // a start, so try a few times and name the cause if it keeps failing.
    let app = {
        let mut tries = 0;
        loop {
            match crate::app::App::new(cfg.clone()) {
                Ok(a) => break a,
                Err(e) if tries < 4 => {
                    tries += 1;
                    eprintln!("test site {tag}: start failed ({e}), retrying");
                    std::thread::sleep(std::time::Duration::from_millis(300 * tries));
                }
                Err(e) => panic!("test site {tag} couldn't start: {e}"),
            }
        }
    };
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

/// Point a test site's config at the test database: `RP_TEST_DATABASE_URL` with a table prefix
/// of its own, or a SQLite file in the site folder.
pub fn database(cfg: &mut crate::config::Config) {
    match std::env::var("RP_TEST_DATABASE_URL").ok().filter(|u| !u.trim().is_empty()) {
        Some(url) => {
            cfg.database_url = url;
            // Lowercase letters and digits: the same name on every database (PostgreSQL folds
            // unquoted names to lowercase). New every time, so runs never meet old tables.
            cfg.table_prefix = format!("t{}_", &crate::util::sha256_hex(crate::util::random_token(16).as_bytes())[..10]);
        }
        None => cfg.database_url = "sqlite://rp-content/database.sqlite".into(),
    }
    cfg.prefix_from_default = false;
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_sites_get_their_own_tables() {
        let dir = std::env::temp_dir().join(format!("rp-test-db-{}", std::process::id()));
        let mut a = crate::config::Config::load_or_create(&dir).unwrap();
        let mut b = crate::config::Config::load_or_create(&dir).unwrap();
        super::database(&mut a);
        super::database(&mut b);
        if std::env::var("RP_TEST_DATABASE_URL").is_ok_and(|u| !u.trim().is_empty()) {
            assert_ne!(a.table_prefix, b.table_prefix);
            assert!(a.table_prefix.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
        } else {
            assert_eq!(a.database_url, "sqlite://rp-content/database.sqlite");
        }
        assert!(!a.prefix_from_default);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Test sites from earlier runs (other processes, over an hour old): removed once per run, so
/// /tmp doesn't fill up with thousands of them.
fn sweep_old_sites() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let me = format!("-{}", std::process::id());
        let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > std::time::Duration::from_secs(3600));
            if name.starts_with("rp-test-") && !name.ends_with(&me) && old {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}
