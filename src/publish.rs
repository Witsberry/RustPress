//! Static publishing: export the public site (export.rs) and push it to a branch of a Git
//! repository (gitpush.rs) that a static host serves: GitHub/GitLab/Codeberg Pages, Netlify,
//! Cloudflare Pages.
//!
//! * `rp_static_publish` (secret: plugins can't read it): `{"repo", "branch", "user", "token":
//!   "<encrypted>", "base", "auto"}`.
//! * `rp_static_publish_log`: the last runs. `rp_static_publish_lock`: one publish at a time,
//!   across processes (an expiry time, taken with a compare-and-set on the row).
//! * With "after every change" on, a change to the site queues one publish a minute later (a
//!   burst of changes is published once).
//!
//! Working files live in `rp-content/static-publish/`, which is never served.

use crate::app::App;
use crate::db::Val;
use serde_json::{json, Value};

pub const OPTION: &str = "rp_static_publish";
const LOG: &str = "rp_static_publish_log";
const LOCK: &str = "rp_static_publish_lock";
pub const JOB_HOOK: &str = "static_publish";
/// A publish taking longer than this is taken to have died.
/// Longer than a job may run with its retry (2 × 30 min + 5 min), so a slow publish is never
/// joined by a second one working in the same folder.
const LOCK_SECS: i64 = 2 * 3600;
const LOG_KEEP: usize = 20;
/// Seconds after a change before the queued publish runs.
const AUTO_DELAY: i64 = 60;

#[derive(Default, Clone)]
pub struct Settings {
    pub repo: String,
    pub branch: String,
    pub user: String,
    pub token: Option<String>,
    pub base: String,
    pub auto: bool,
}

pub fn settings(app: &App) -> Settings {
    let v = app.opt_json(OPTION);
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Settings {
        repo: s("repo"),
        branch: Some(s("branch")).filter(|b| !b.is_empty()).unwrap_or_else(|| "gh-pages".into()),
        user: Some(s("user")).filter(|u| !u.is_empty()).unwrap_or_else(|| "x-access-token".into()),
        token: v["token"].as_str().and_then(|t| crate::ai::decrypt(app, t)).filter(|t| !t.is_empty()),
        base: s("base"),
        auto: v["auto"].as_bool().unwrap_or(false),
    }
}

/// Is a repository and token set?
pub fn configured(app: &App) -> bool {
    let s = settings(app);
    !s.repo.is_empty() && s.token.is_some()
}

/// Save the settings (token: None or empty keeps the saved one).
pub fn save(app: &App, repo: &str, branch: &str, user: &str, token: Option<&str>, base: &str, auto: bool) -> Result<(), String> {
    let repo = crate::gitpush::check_url(repo)?;
    let branch = if branch.trim().is_empty() { "gh-pages".to_string() } else { branch.trim().to_string() };
    crate::gitpush::check_branch(&branch)?;
    let user = if user.trim().is_empty() { "x-access-token".to_string() } else { user.trim().to_string() };
    if user.len() > 100 || !user.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@')) {
        return Err("The user name may use letters, digits, - _ . @".into());
    }
    let base = crate::export::check_base(base)?;
    let mut v = app.opt_json(OPTION);
    if !v.is_object() {
        v = json!({});
    }
    // The token was given for one repository: a new address needs it again, so it can't be
    // sent to a host nobody gave it for.
    if v["repo"].as_str().is_some_and(|old| old != repo) {
        v.as_object_mut().map(|o| o.remove("token"));
    }
    v["repo"] = json!(repo);
    v["branch"] = json!(branch);
    v["user"] = json!(user);
    v["base"] = json!(base);
    v["auto"] = json!(auto);
    if let Some(t) = token.map(str::trim).filter(|t| !t.is_empty()) {
        if t.len() > 1000 || t.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("That doesn't look like an access token.".into());
        }
        v["token"] = json!(crate::ai::encrypt(app, t));
    }
    app.update_option_json(OPTION, &v);
    Ok(())
}

/// Remove the settings, the log and the working files.
pub fn forget(app: &App) {
    app.delete_option(OPTION);
    app.delete_option(LOG);
    let _ = std::fs::remove_dir_all(work_dir(app));
}

fn work_dir(app: &App) -> std::path::PathBuf {
    app.cfg.content_path().join("static-publish")
}

pub struct Check {
    /// Publishing can't go ahead until this is fixed.
    pub blocking: bool,
    pub text: String,
}

/// What won't work, or won't be there, on a static copy of this site.
pub fn preflight(app: &App) -> Vec<Check> {
    let mut out = Vec::new();
    let mut add = |blocking: bool, text: String| out.push(Check { blocking, text });
    if app.opt("permalink_structure").is_empty() {
        add(true, "Turn on pretty permalinks (Settings › Permalinks): static hosts serve folders, not ?p=123 addresses.".into());
    }
    let s = settings(app);
    if s.repo.is_empty() || s.token.is_none() {
        add(true, "Set the repository and its access token.".into());
    }
    if s.base.is_empty() {
        add(false, "No public address set: links are written from the domain's root, so the site must be served at the root of its domain (not https://me.github.io/repo).".into());
    }
    let count = |sql: &str| app.db.query_i64(sql, &[]);
    let open = count("SELECT COUNT(*) FROM {posts} WHERE post_status = 'publish' AND comment_status = 'open'");
    if open > 0 {
        add(false, format!("Comments are open on {open} published item(s): the static copy can't take new comments."));
    }
    let locked = count("SELECT COUNT(*) FROM {posts} WHERE post_status = 'publish' AND post_password <> ''");
    if locked > 0 {
        add(false, format!("{locked} password-protected item(s) are left out: a static host can't check passwords."));
    }
    let unpublished = count("SELECT COUNT(*) FROM {posts} WHERE post_status IN ('draft', 'pending', 'private', 'future') AND post_type NOT IN ('revision', 'nav_menu_item')");
    if unpublished > 0 {
        add(false, format!("{unpublished} draft, scheduled or private item(s) aren't published (as on the live site)."));
    }
    if app.opt("blog_public") == "0" {
        add(false, "Search engines are asked not to index the site (Settings › Reading): the published robots.txt says so too.".into());
    }
    let mut dynamic: Vec<String> = Vec::new();
    {
        let reg = app.registry.read();
        dynamic.extend(reg.routes.iter().map(|r| r.source.clone()));
        dynamic.extend(reg.rewrite_rules.iter().map(|r| r.source.clone()));
    }
    dynamic.retain(|s| !s.is_empty() && s != "core");
    dynamic.sort();
    dynamic.dedup();
    if !dynamic.is_empty() {
        add(false, format!("These plugins answer requests on the server (forms, carts, search, API routes), which a static copy can't: {}.", dynamic.join(", ")));
    }
    add(false, "Search, sign-in, comment forms and anything live (chat, realtime) need the server; on the static copy they won't work.".into());
    out
}

/// One run, newest first in the log.
fn log(app: &App, ok: bool, text: &str, files: usize, sent: u64) {
    let mut v = app.opt_json(LOG);
    let mut list = v.as_array_mut().map(std::mem::take).unwrap_or_default();
    list.insert(0, json!({"at": chrono::Utc::now().timestamp(), "ok": ok, "text": text.chars().take(500).collect::<String>(), "files": files, "sent": sent}));
    list.truncate(LOG_KEEP);
    app.update_option_json(LOG, &Value::Array(list));
}

pub fn history(app: &App) -> Vec<Value> {
    app.opt_json(LOG).as_array().cloned().unwrap_or_default()
}

/// Whether a publish is running now (in any process).
pub fn running(app: &App) -> bool {
    app.db
        .row("SELECT option_value FROM {options} WHERE option_name = ?", &[Val::Text(LOCK.into())])
        .and_then(|r| r.str(0).split('.').next().and_then(|t| t.parse::<i64>().ok()))
        .is_some_and(|until| until > chrono::Utc::now().timestamp())
}

/// Take the publish lock: compare-and-set on its row, so two processes can't both win.
fn lock(app: &App) -> Option<String> {
    let now = chrono::Utc::now().timestamp();
    let current = app.db.row("SELECT option_value FROM {options} WHERE option_name = ?", &[Val::Text(LOCK.into())]).map(|r| r.str(0));
    let mine = format!("{}.{}", now + LOCK_SECS, &crate::util::random_token(8));
    match current {
        None => app.db.insert("INSERT INTO {options} (option_name, option_value, autoload) VALUES (?, ?, 'no')", &[Val::Text(LOCK.into()), Val::Text(mine.clone())]).ok().map(|_| mine),
        Some(cur) => {
            let until: i64 = cur.split('.').next().and_then(|t| t.parse().ok()).unwrap_or(0);
            if until > now {
                return None;
            }
            let n = app.db.execute("UPDATE {options} SET option_value = ? WHERE option_name = ? AND option_value = ?", &[Val::Text(mine.clone()), Val::Text(LOCK.into()), Val::Text(cur)]).unwrap_or(0);
            (n == 1).then_some(mine)
        }
    }
}

fn unlock(app: &App, mine: &str) {
    let _ = app.db.execute("UPDATE {options} SET option_value = '0' WHERE option_name = ? AND option_value = ?", &[Val::Text(LOCK.into()), Val::Text(mine.into())]);
}

#[derive(Debug)]
pub struct Done {
    pub files: usize,
    pub bytes: u64,
    /// None: nothing changed (or a dry run).
    pub commit: Option<String>,
    pub sent: u64,
}

/// Export and push now. `dry_run`: export and count only.
pub fn publish(app: &App, dry_run: bool) -> Result<Done, String> {
    if app.read_only() {
        return Err(crate::db::READ_ONLY_ERROR.into());
    }
    if let Some(c) = preflight(app).into_iter().find(|c| c.blocking && !(dry_run && c.text.starts_with("Set the repository"))) {
        return Err(c.text);
    }
    let Some(mine) = lock(app) else { return Err("A publish is already running; it will pick up these changes too, or run again when it ends.".into()) };
    struct Unlock<'a>(&'a App, String);
    impl Drop for Unlock<'_> {
        fn drop(&mut self) {
            unlock(self.0, &self.1);
        }
    }
    let _unlock = Unlock(app, mine);
    let s = settings(app);
    let site = work_dir(app).join("site");
    let _ = std::fs::remove_dir_all(&site);
    // Rendering pages mustn't count as a change to publish again.
    let report = crate::pagecache::quietly(|| crate::export::export_with(app, &site, &crate::export::Options { base: s.base.clone() }));
    let report = match report {
        Ok(r) => r,
        Err(e) => {
            if !dry_run {
                log(app, false, &format!("Export failed: {e}"), 0, 0);
            }
            return Err(e);
        }
    };
    // GitLab Pages builds a site only from a CI job: send the plain-HTML job with the files.
    if let Some(ci) = gitlab_ci(&s.repo, &s.branch) {
        if let Err(e) = std::fs::write(site.join(".gitlab-ci.yml"), ci) {
            return Err(e.to_string());
        }
    }
    let bytes: u64 = report.files.iter().filter_map(|f| std::fs::metadata(site.join(f)).ok()).map(|m| m.len()).sum();
    if dry_run {
        return Ok(Done { files: report.files.len(), bytes, commit: None, sent: 0 });
    }
    let remote = crate::gitpush::Remote { url: s.repo.clone(), user: s.user.clone(), token: s.token.clone().unwrap_or_default(), branch: s.branch.clone() };
    // No redirects: a 3xx can't hand the token to another host.
    let agent = crate::util::public_http_with(600, 0);
    let name = Some(app.blogname()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "RustPress".into());
    let message = format!("Publish from RustPress ({} pages and files)", report.files.len());
    match crate::gitpush::push_dir(&agent, &remote, &site, &work_dir(app).join("git"), &message, &name, crate::gitpush::NO_EMAIL) {
        Ok(o) => {
            let text = match &o.commit {
                Some(c) => format!("Published commit {} to {} ({} new objects).", &c[..7], s.branch, o.objects_sent),
                None => "Up to date: nothing changed since the last publish.".into(),
            };
            let text = if report.skipped_svg > 0 { format!("{text} {} uploaded SVG file(s) left out (a static host can't serve them sandboxed).", report.skipped_svg) } else { text };
            log(app, true, &text, report.files.len(), o.bytes_sent);
            Ok(Done { files: report.files.len(), bytes, commit: o.commit, sent: o.bytes_sent })
        }
        Err(e) => {
            log(app, false, &e, report.files.len(), 0);
            Err(e)
        }
    }
}

/// The CI job GitLab Pages needs to serve the pushed files (GitLab's plain HTML example: the
/// files moved into `public`), for a repository on a GitLab host; run only for the publish branch.
fn gitlab_ci(repo: &str, branch: &str) -> Option<String> {
    let host = url::Url::parse(repo).ok()?.host_str()?.to_ascii_lowercase();
    if !host.split('.').any(|p| p == "gitlab") {
        return None;
    }
    // Branch names are letters, digits and . _ - / only (gitpush::check_branch): safe in YAML.
    Some(format!(
        "# Written by RustPress static publishing: GitLab Pages serves what this job puts in public/.\npages:\n  image: alpine:latest\n  script:\n    - mkdir /tmp/site && cp -a . /tmp/site && rm -rf /tmp/site/.git public && mv /tmp/site public\n  artifacts:\n    paths:\n      - public\n  rules:\n    - if: '$CI_COMMIT_BRANCH == \"{branch}\"'\n"
    ))
}

/// Queue a publish (the admin's button, and after changes): one waits at a time.
///
/// Only a waiting job counts as "already queued": a running one may have exported before the
/// change, so another is queued behind it. A publish asked for now brings a waiting one forward.
pub fn queue(app: &App, delay: i64) -> Result<(), String> {
    let src = Val::Text(crate::wpmigrate::finish::JOB_SOURCE.into());
    let hook = Val::Text(JOB_HOOK.into());
    let waiting = app.db.query_i64("SELECT COUNT(*) FROM {job_queue} WHERE source = ? AND hook = ? AND status = 'pending'", &[src.clone(), hook.clone()]);
    if waiting > 0 {
        if delay == 0 {
            let _ = app.db.execute("UPDATE {job_queue} SET available_at = ? WHERE source = ? AND hook = ? AND status = 'pending'", &[Val::Int(chrono::Utc::now().timestamp()), src, hook]);
        }
        return Ok(());
    }
    crate::queue::push(
        app,
        crate::queue::NewJob { source: crate::wpmigrate::finish::JOB_SOURCE.into(), hook: JOB_HOOK.into(), delay, attempts: 2, backoff: vec![300], timeout: 1800, ..Default::default() },
    )
    .map(|_| ())
}

/// The queued job.
pub fn run_job(app: &App) -> Result<(), String> {
    match publish(app, false) {
        Ok(_) => Ok(()),
        // Another run holds the lock and may have exported before the change that queued this
        // one: try again after it.
        Err(e) if e.starts_with("A publish is already running") => queue(app, AUTO_DELAY),
        Err(e) => Err(e),
    }
}

/// Pages went stale (server::fire_purged): publish a minute later when that's switched on.
pub fn changed(app: &App) {
    if app.read_only() || !settings(app).auto || !configured(app) {
        return;
    }
    if let Err(e) = queue(app, AUTO_DELAY) {
        crate::logs::warning("publish", &format!("Couldn't queue a static publish: {e}"));
    }
}

#[cfg(test)]
mod tests {
    /// GitLab Pages needs a CI job to serve the files; other hosts get none.
    #[test]
    fn gitlab_gets_its_pages_job() {
        let ci = super::gitlab_ci("https://gitlab.com/me/site.git", "pages").unwrap();
        assert!(ci.contains("pages:") && ci.contains("- public") && ci.contains("$CI_COMMIT_BRANCH == \"pages\""), "{ci}");
        assert!(super::gitlab_ci("https://gitlab.example.org/me/site.git", "gh-pages").is_some());
        assert!(super::gitlab_ci("https://github.com/me/site.git", "gh-pages").is_none());
        assert!(super::gitlab_ci("https://codeberg.org/me/pages.git", "pages").is_none());
        assert!(super::gitlab_ci("https://notgitlab.com/me/site.git", "pages").is_none());
    }

    #[test]
    fn settings_lock_and_secrecy() {
        let app = crate::testsite::site("publish");
        // Bad addresses are refused when saving.
        for bad in ["http://github.com/a/b", "https://127.0.0.1/a", "https://10.0.0.1/a", "https://u:p@github.com/a/b", "file:///tmp/x"] {
            assert!(super::save(&app, bad, "", "", Some("tok_abc"), "", false).is_err(), "{bad}");
        }
        assert!(super::save(&app, "https://github.com/me/site.git", "a..b", "", Some("tok_abc"), "", false).is_err());
        assert!(super::save(&app, "https://github.com/me/site.git", "", "", Some("tok_abc"), "https://x.com/?q", false).is_err());
        super::save(&app, "https://github.com/me/site.git", "", "", Some("tok_SECRET_42"), "https://me.github.io/site", true).unwrap();
        let s = super::settings(&app);
        assert_eq!((s.branch.as_str(), s.user.as_str(), s.token.as_deref(), s.auto), ("gh-pages", "x-access-token", Some("tok_SECRET_42"), true));
        // An empty token keeps the saved one; it is stored encrypted.
        super::save(&app, "https://github.com/me/site.git", "main", "", Some(""), "", true).unwrap();
        assert_eq!(super::settings(&app).token.as_deref(), Some("tok_SECRET_42"));
        assert!(!app.opt(super::OPTION).contains("tok_SECRET_42"));
        // Another repository: the token isn't carried over to it.
        super::save(&app, "https://evil.example.com/x/y.git", "main", "", None, "", true).unwrap();
        assert!(super::settings(&app).token.is_none());
        super::save(&app, "https://github.com/me/site.git", "main", "", Some("tok_SECRET_42"), "", true).unwrap();
        // Plugins can't read or change any of it.
        for name in [super::OPTION, super::LOG, super::LOCK] {
            assert!(!crate::plugins::permissions::option_allowed(&Some(vec!["options".into(), "site".into()]), "zz", name, false), "{name}");
        }
        // Its own writes don't count as content changes (they'd publish again forever).
        assert!(crate::pagecache::option_is_internal(super::OPTION) && crate::pagecache::option_is_internal(super::LOG));
        // One publish at a time; a stale lock is taken over.
        let a = super::lock(&app).unwrap();
        assert!(super::running(&app));
        assert!(super::lock(&app).is_none());
        assert!(super::publish(&app, false).unwrap_err().starts_with("A publish is already running"));
        super::unlock(&app, &a);
        assert!(!super::running(&app));
        let b = super::lock(&app).unwrap();
        app.db.execute("UPDATE {options} SET option_value = '5.x' WHERE option_name = ?", &[crate::db::Val::Text(super::LOCK.into())]).unwrap();
        let c = super::lock(&app).expect("stale lock taken over");
        super::unlock(&app, &b); // the old holder can't release the new one
        assert!(super::running(&app));
        super::unlock(&app, &c);
        // Changes queue one publish, however many.
        for _ in 0..10 {
            super::changed(&app);
        }
        let n = app.db.query_i64("SELECT COUNT(*) FROM {job_queue} WHERE hook = ? AND status = 'pending'", &[crate::db::Val::Text(super::JOB_HOOK.into())]);
        assert_eq!(n, 1);
        // A change while that publish runs queues one more behind it.
        app.db.execute("UPDATE {job_queue} SET status = 'running' WHERE hook = ?", &[crate::db::Val::Text(super::JOB_HOOK.into())]).unwrap();
        super::changed(&app);
        super::changed(&app);
        let pending = || app.db.query_i64("SELECT COUNT(*) FROM {job_queue} WHERE hook = ? AND status = 'pending'", &[crate::db::Val::Text(super::JOB_HOOK.into())]);
        assert_eq!(pending(), 1);
        // "Publish now" brings the waiting one forward instead of queuing another.
        super::queue(&app, 0).unwrap();
        assert_eq!(pending(), 1);
        let at = app.db.query_i64("SELECT available_at FROM {job_queue} WHERE hook = ? AND status = 'pending'", &[crate::db::Val::Text(super::JOB_HOOK.into())]);
        assert!(at <= chrono::Utc::now().timestamp());
        // The export's own renders (a plugin counting views) don't count as a change.
        app.hooks.add_native("wp_footer", 10, "views", |app, _| {
            let n = app.opt_i64("zz_views", 0) + 1;
            app.update_option("zz_views", &n.to_string());
            serde_json::Value::Null
        });
        let before = crate::pagecache::SIGNALLED.with(|n| n.get());
        // A dry run exports without the repository being reachable.
        let d = super::publish(&app, true).unwrap();
        assert!(d.files > 3 && d.bytes > 0 && d.commit.is_none());
        assert!(app.opt_i64("zz_views", 0) > 0, "the counter ran");
        assert_eq!(crate::pagecache::SIGNALLED.with(|n| n.get()), before, "export renders requeued a publish");
        assert!(!crate::plugins::permissions::option_allowed(&None, "zz", super::OPTION, false));
        super::forget(&app);
        assert!(super::settings(&app).token.is_none() && !super::work_dir(&app).exists());
    }
}
