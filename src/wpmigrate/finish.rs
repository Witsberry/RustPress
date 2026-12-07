//! Finishing a move from WordPress: the site leaves the old content folder (usually WordPress's
//! `wp-content`) for its own `rp-content`, once the owner signed the migration off.
//!
//! 1. The RustPress themes and plugins (and the active plugins) are installed into
//!    `rp-content/themes` and `rp-content/plugins` through the normal install paths and checks.
//! 2. Uploads and RustPress's own data (agent chats, workspaces, plugin files, languages, logs)
//!    are **copied**: never moved or deleted. A file already there with the same size and hash is
//!    skipped; links are refused. It runs as a background job, a slice at a time, and picks up
//!    where it stopped after an interruption.
//! 3. A SQLite database inside the old folder is copied with SQLite's backup API while its write
//!    lock is held, so nothing written afterwards is lost (MySQL and Postgres stay where they are).
//! 4. `content_dir` (and `database_url`) are switched in rp-config.toml and the server restarts.
//!    `/wp-content/…` links keep working (media.rs serves them from the content folder).
//! 5. The old folder is left exactly as it was, as a backup for the owner to delete.

use crate::app::App;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const TARGET: &str = "rp-content";
/// Background jobs of the core itself (no plugin slug contains `:`).
pub const JOB_SOURCE: &str = "rp:core";
pub const JOB_HOOK: &str = "wpmigrate_finish";
/// Folders copied file by file: the uploads, and what RustPress keeps in the content folder.
const DATA_DIRS: &[&str] = &["uploads", "ai", "ai-workspace", "plugin-files", "languages", "logs"];
/// One job pass works this long, then queues the next.
const BUDGET: Duration = Duration::from_secs(40);
#[cfg(not(test))]
const MAX_FILES: usize = 2_000_000;
#[cfg(test)]
pub(crate) const MAX_FILES: usize = 300;
/// Problems listed in the state (the count is kept in full).
const MAX_NOTES: usize = 50;

/// The SQLite connection holding the old database's write lock until this process is replaced.
static HELD: Mutex<Option<rusqlite::Connection>> = Mutex::new(None);
static RUNNING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn state_path(app: &App) -> PathBuf {
    app.cfg.root.join(".rp-migrate-finish.json")
}

/// Where the last finish run got to (Null when it never ran).
pub fn state(app: &App) -> Value {
    std::fs::read_to_string(state_path(app)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

pub(crate) fn save(app: &App, st: &mut Value) {
    st["updated"] = json!(chrono::Utc::now().to_rfc3339());
    let _ = crate::config::write_private(&state_path(app), serde_json::to_string_pretty(st).unwrap_or_default().as_bytes());
}

/// An absolute, link-free form of `p`, also when it doesn't exist yet (its parent's form + name).
fn canonical(p: &Path) -> Result<PathBuf, String> {
    if let Ok(c) = crate::config::real_path(p) {
        return Ok(c);
    }
    let parent = p.parent().ok_or("A folder without a parent.")?;
    let name = p.file_name().ok_or("A folder without a name.")?;
    Ok(crate::config::real_path(parent).map_err(|e| format!("{}: {e}", parent.display()))?.join(name))
}

/// The SQLite file of a `database_url`, if it is SQLite.
fn sqlite_file(app: &App) -> Option<PathBuf> {
    let url = &app.cfg.database_url;
    let rel = url.strip_prefix("sqlite://").or((!url.contains("://")).then_some(url.as_str()))?;
    let rel = rel.split('?').next().unwrap_or(rel);
    if rel.is_empty() || rel == ":memory:" {
        return None;
    }
    Some(app.cfg.root.join(rel))
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub from: PathBuf,
    pub to: PathBuf,
    pub themes: Vec<(String, PathBuf)>,
    /// (slug, folder or single .php file)
    pub plugins: Vec<(String, PathBuf)>,
    /// (old file, new file, new database_url)
    pub db: Option<(PathBuf, PathBuf, String)>,
    pub files: usize,
    /// Bytes still to copy (files already in place with the same size don't count).
    pub bytes: u64,
    pub links: Vec<String>,
    /// Things the owner should know (free space not checkable, files skipped last time).
    pub notes: Vec<String>,
}

static PLAN_CACHE: Mutex<Option<(PathBuf, Instant, Result<Plan, String>)>> = Mutex::new(None);

/// The plan for showing on the panel: walking the uploads is costly, so the result is reused
/// for two minutes (finishing itself always plans afresh).
pub fn plan_cached(app: &App) -> Result<Plan, String> {
    let root = app.cfg.root.clone();
    if let Some((r, at, p)) = PLAN_CACHE.lock().as_ref() {
        if *r == root && at.elapsed() < Duration::from_secs(120) {
            return p.clone();
        }
    }
    let p = plan(app, false);
    *PLAN_CACHE.lock() = Some((root, Instant::now(), p.clone()));
    p
}

fn forget_plan() {
    *PLAN_CACHE.lock() = None;
}

/// A name or path from the folders, as one quoted line: control characters (a newline in a
/// folder name could fake a line of the plan the owner approves) are escaped.
pub fn quoted(s: &str) -> String {
    format!("{:?}", s.strip_prefix(r"\\?\").unwrap_or(s))
}

pub fn quoted_path(p: &Path) -> String {
    quoted(&p.display().to_string())
}

impl Plan {
    pub fn text(&self) -> String {
        let names = |l: &[(String, PathBuf)]| if l.is_empty() { "none".to_string() } else { l.iter().map(|t| quoted(&t.0)).collect::<Vec<_>>().join(", ") };
        let mut s = format!(
            "Move the site's files from {} to {} (copied; the old folder stays as a backup).\n\nInstall into {TARGET}/themes: {}\nInstall into {TARGET}/plugins: {}\nCopy {} files ({} still to copy): {}\n",
            quoted_path(&self.from),
            quoted_path(&self.to),
            names(&self.themes),
            names(&self.plugins),
            self.files,
            crate::util::size_format(self.bytes),
            DATA_DIRS.join(", "),
        );
        match &self.db {
            Some((from, to, url)) => s.push_str(&format!("Copy the SQLite database {} to {} (backup API) and set database_url = {}.\n", quoted_path(from), quoted_path(to), quoted(url))),
            None => s.push_str("The database stays where it is.\n"),
        }
        s.push_str(&format!("Set content_dir = \"{TARGET}\" in rp-config.toml, then restart. /wp-content/… links keep working.\n"));
        if !self.links.is_empty() {
            s.push_str(&format!("Links that will not be followed ({}): {}\n", self.links.len(), self.links.iter().take(10).map(|l| quoted(l)).collect::<Vec<_>>().join(", ")));
        }
        for n in &self.notes {
            s.push_str(&format!("Note: {}\n", n.replace(['\n', '\r'], " ")));
        }
        s
    }
}

/// Regular files under `dir` (relative to `root`), never through links; links are listed apart.
fn walk(root: &Path, dir: &str, out: &mut Vec<(String, u64)>, links: &mut Vec<String>) {
    let mut stack = vec![root.join(dir)];
    if std::fs::symlink_metadata(&stack[0]).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        links.push(dir.to_string());
        return;
    }
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            let rel = p.strip_prefix(root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            if ft.is_symlink() {
                if links.len() < 1000 {
                    links.push(rel);
                }
            } else if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() && out.len() < MAX_FILES {
                out.push((rel, e.metadata().map(|m| m.len()).unwrap_or(0)));
            }
        }
    }
}

pub(crate) fn data_files(from: &Path) -> (Vec<(String, u64)>, Vec<String>) {
    let mut files = Vec::new();
    let mut links = Vec::new();
    for d in DATA_DIRS {
        walk(from, d, &mut files, &mut links);
    }
    files.sort();
    (files, links)
}

/// What finishing would do, or why it can't (every refusal is checked here).
pub fn plan(app: &App, check_space: bool) -> Result<Plan, String> {
    if app.read_only() {
        return Err("The site is in read-only mode.".into());
    }
    if app.cfg.disallow_file_mods {
        return Err("Installing themes and plugins is turned off on this site (disallow_file_mods), and finishing installs them into the new folder.".into());
    }
    let from = crate::config::real_path(app.cfg.content_path()).map_err(|e| format!("The content folder can't be read: {e}"))?;
    let to = canonical(&app.cfg.root.join(TARGET))?;
    if from == to {
        return Err(format!("The site already uses {TARGET}; there's nothing to move."));
    }
    if to.starts_with(&from) || from.starts_with(&to) {
        return Err(format!("{} and {} are inside one another; move the site's folder so they are separate folders.", from.display(), to.display()));
    }
    if std::fs::symlink_metadata(app.cfg.root.join(TARGET)).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        return Err(format!("{TARGET} is a link; make it a real folder."));
    }
    // The active theme must already be a RustPress one: a WordPress theme would show broken.
    let stylesheet = app.opt("stylesheet");
    let themes = crate::themes::list(app);
    let active = themes.iter().find(|t| t.slug == stylesheet).ok_or_else(|| format!("The active theme “{stylesheet}” isn't installed. Activate the recreated theme first."))?;
    if crate::themes::is_wordpress_theme(&active.dir) {
        return Err(format!("The active theme “{stylesheet}” is still a WordPress theme. Recreate it as a RustPress theme and activate that first."));
    }
    let mut links = Vec::new();
    let link = |p: &Path| std::fs::symlink_metadata(p).map(|m| m.file_type().is_symlink()).unwrap_or(true);
    let mut theme_list = Vec::new();
    for t in &themes {
        if crate::themes::is_wordpress_theme(&t.dir) {
            continue;
        }
        if link(&t.dir) {
            links.push(format!("themes/{}", t.slug));
            continue;
        }
        theme_list.push((t.slug.clone(), t.dir.clone()));
    }
    // A list, or the object form some WordPress sites keep (and the network-wide ones).
    let active_plugins: Vec<String> = super::active_wp_plugins(app);
    let mut plugin_list = Vec::new();
    for e in std::fs::read_dir(app.cfg.plugins_dir()).into_iter().flatten().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let slug = name.trim_end_matches(".php").to_string();
        if name.starts_with('.') || (p.is_file() && !name.ends_with(".php")) {
            continue;
        }
        if !(active_plugins.contains(&slug) || !super::is_wordpress_plugin(&p)) {
            continue; // a WordPress plugin not in use: left in the old folder
        }
        let manifest = if p.is_dir() { crate::plugins::read_manifest(&p) } else { crate::plugins::php_header_manifest(&p) };
        if manifest.is_none() {
            continue; // not a plugin
        }
        if link(&p) {
            links.push(format!("plugins/{name}"));
            continue;
        }
        plugin_list.push((slug, p));
    }
    plugin_list.sort();
    let db = match sqlite_file(app) {
        Some(f) => {
            let f = crate::config::real_path(&f).unwrap_or(f);
            if f.starts_with(&from) {
                if std::env::var_os("RP_DATABASE_URL").is_some() || std::env::var_os("WP_RS_DATABASE_URL").is_some() {
                    return Err("The database is set by the RP_DATABASE_URL environment variable and lives in the old folder: copy it and change that variable instead.".into());
                }
                let rel = f.strip_prefix(&from).map_err(|e| e.to_string())?.to_path_buf();
                let dest = to.join(&rel);
                let url = match dest.strip_prefix(crate::config::real_path(&app.cfg.root).unwrap_or(app.cfg.root.clone())) {
                    Ok(r) => format!("sqlite://{}", r.to_string_lossy().replace('\\', "/")),
                    Err(_) => format!("sqlite://{}", dest.display()),
                };
                if dest.exists() && state(app)["db_copied"] != true {
                    return Err(format!("{} already exists; move it away first (it would be replaced by the site's database).", dest.display()));
                }
                Some((f, dest, url))
            } else {
                None
            }
        }
        None => None,
    };
    let (files, mut data_links) = data_files(&from);
    if files.len() >= MAX_FILES {
        return Err(format!("The content folder holds more than {MAX_FILES} files; copy it with the host's tools instead (rsync), then set content_dir."));
    }
    links.append(&mut data_links);
    let mut notes = Vec::new();
    let last = state(app);
    if let Some(n) = last["unreadable_count"].as_u64().filter(|n| *n > 0) {
        notes.push(format!(
            "{n} file(s) couldn't be read last time and were skipped: {}",
            last["unreadable"].as_array().into_iter().flatten().take(10).map(|x| quoted(x["file"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ")
        ));
    }
    let mut bytes: u64 = files.iter().filter(|(rel, size)| std::fs::symlink_metadata(to.join(rel)).map(|m| m.len() != *size).unwrap_or(true)).map(|(_, s)| *s).sum();
    let pack_size = |p: &Path| -> u64 {
        crate::archive::files(p).iter().map(|f| std::fs::metadata(p.join(f)).map(|m| m.len()).unwrap_or(0)).sum::<u64>()
            + if p.is_file() { std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) } else { 0 }
    };
    bytes += theme_list.iter().filter(|(s, _)| !to.join("themes").join(s).exists()).map(|(_, p)| pack_size(p)).sum::<u64>();
    bytes += plugin_list.iter().filter(|(s, _)| !to.join("plugins").join(s).exists()).map(|(_, p)| pack_size(p)).sum::<u64>();
    if let Some((f, _, _)) = &db {
        bytes += std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    }
    if check_space {
        let mut probe = to.clone();
        while !probe.exists() {
            if !probe.pop() {
                break;
            }
        }
        let need = bytes + bytes / 20 + (50 << 20);
        match crate::hostcheck::free_space(&probe) {
            Some((free, _)) if free < need => {
                return Err(format!("Not enough free disk space: copying needs about {}, and {} is free.", crate::util::size_format(need), crate::util::size_format(free)));
            }
            Some(_) => {}
            None => notes.push(format!("Free disk space can't be checked on this system: make sure about {} is free.", crate::util::size_format(need))),
        }
    }
    Ok(Plan { from, to, themes: theme_list, plugins: plugin_list, db, files: files.len(), bytes, links, notes })
}

/// Start finishing (after the owner's sign-off): checks everything, then queues the work.
pub fn start(app: &App, user: i64) -> Result<String, String> {
    let st = state(app);
    if st["status"] == "running" && !stalled(&st) {
        return Err("Finishing the migration is already under way.".into());
    }
    forget_plan();
    let plan = plan(app, true)?;
    let mut st = json!({
        "status": "running", "phase": "packages", "from": plan.from, "to": plan.to,
        "files_total": plan.files, "files_done": 0, "copied": 0, "skipped": 0, "bytes_copied": 0,
        "cursor": "", "links_refused": plan.links.len(), "notes": [], "started": chrono::Utc::now().to_rfc3339(), "user": user,
        "db_copied": st["db_copied"] == true && st["to"] == json!(plan.to),
    });
    save(app, &mut st);
    queue_next(app)?;
    app.log(&format!("finishing the WordPress migration: {} → {}", plan.from.display(), plan.to.display()));
    Ok(format!(
        "Started. The files are copied in the background (Tools › Migrate from WordPress shows the progress); then the site switches to {TARGET} and restarts. The old folder is kept as it is."
    ))
}

fn queue_next(app: &App) -> Result<i64, String> {
    crate::queue::push(app, crate::queue::NewJob { source: JOB_SOURCE.into(), hook: JOB_HOOK.into(), timeout: 900, attempts: 3, ..Default::default() })
}

fn fail(app: &App, st: &mut Value, e: String) -> Result<(), String> {
    st["status"] = json!("failed");
    st["error"] = json!(e);
    save(app, st);
    crate::logs::error("migration", &format!("finishing the WordPress migration stopped: {e}"));
    crate::notify::push_admins(app, "error", "Finishing the migration stopped", &e, &app.admin_url("wp-migrate.php"), "wpmigrate-finish");
    Ok(())
}

fn note(st: &mut Value, n: String) {
    if let Some(a) = st["notes"].as_array_mut() {
        if a.len() < MAX_NOTES {
            a.push(json!(n));
        }
    }
}

/// One pass of the background job. Fatal problems end the run (status "failed", shown on the
/// screen); otherwise the next pass is queued until everything is done.
pub fn run(app: &App) -> Result<(), String> {
    run_with(app, !cfg!(test))
}

pub fn run_with(app: &App, live: bool) -> Result<(), String> {
    // One pass at a time per site in this process (the queue already runs each job once).
    let root = app.cfg.root.clone();
    {
        let mut busy = RUNNING.lock();
        if busy.contains(&root) {
            return Ok(());
        }
        busy.push(root.clone());
    }
    struct Done(PathBuf);
    impl Drop for Done {
        fn drop(&mut self) {
            RUNNING.lock().retain(|r| *r != self.0);
        }
    }
    let _one = Done(root);
    let mut st = state(app);
    if st["status"] != "running" {
        return Ok(());
    }
    let plan = match plan(app, false) {
        Ok(p) => p,
        Err(e) => return fail(app, &mut st, e),
    };
    if st["to"] != json!(plan.to) || st["from"] != json!(plan.from) {
        return fail(app, &mut st, "The folders changed since this was started; start it again.".into());
    }
    // From `rp cron run`, a SQLite database's lock would be let go when the command exits, maybe
    // before the server switched: writes in between would be lost. The running site does it.
    if live && !crate::server::serving() && !crate::cgi::is_cgi() && plan.db.is_some() {
        return fail(app, &mut st, "The SQLite database is copied while its write lock is held until the server restarts, which `rp cron run` can't guarantee. Resume it from Tools › Migrate from WordPress while the site runs (rp serve).".into());
    }
    let started = Instant::now();
    if st["phase"] == "packages" {
        if let Err(e) = packages(app, &plan, &mut st) {
            return fail(app, &mut st, e);
        }
        st["phase"] = json!("files");
        save(app, &mut st);
    }
    if st["phase"] == "files" {
        let (files, _) = data_files(&plan.from);
        st["files_total"] = json!(files.len());
        let cursor = st["cursor"].as_str().unwrap_or("").to_string();
        let mut since_save = 0;
        for (rel, _) in files.iter().filter(|(r, _)| cursor.is_empty() || r.as_str() > cursor.as_str()) {
            match copy_one(&plan.from, &plan.to, rel) {
                Ok(Some(n)) => {
                    st["copied"] = json!(st["copied"].as_u64().unwrap_or(0) + 1);
                    st["bytes_copied"] = json!(st["bytes_copied"].as_u64().unwrap_or(0) + n);
                }
                Ok(None) => st["skipped"] = json!(st["skipped"].as_u64().unwrap_or(0) + 1),
                // One unreadable upload doesn't stop the move: it is listed for the owner.
                Err(e) if e.starts_with(UNREADABLE) => unreadable(&mut st, rel, &e),
                Err(e) => return fail(app, &mut st, format!("{rel}: {e}")),
            }
            st["files_done"] = json!(st["files_done"].as_u64().unwrap_or(0) + 1);
            st["cursor"] = json!(rel);
            since_save += 1;
            if since_save >= 200 {
                save(app, &mut st);
                since_save = 0;
            }
            if started.elapsed() > BUDGET {
                save(app, &mut st);
                return queue_next(app).map(|_| ());
            }
        }
        st["phase"] = json!("switch");
        save(app, &mut st);
    }
    if st["phase"] == "switch" {
        // Files added or changed while the copy ran (new uploads): a quick pass by size and
        // modification time (copies keep the original's), right before the switch.
        let (files, _) = data_files(&plan.from);
        for (rel, size) in &files {
            if changed(&plan.from, &plan.to, rel, *size) {
                match copy_one(&plan.from, &plan.to, rel) {
                    Ok(_) => {}
                    Err(e) if e.starts_with(UNREADABLE) => unreadable(&mut st, rel, &e),
                    Err(e) => return fail(app, &mut st, format!("{rel}: {e}")),
                }
            }
        }
        // The admins hear it now: once a SQLite database is copied, the old one stays locked until
        // the restart, so a notice written after that would wait on the lock and be lost.
        crate::notify::push_admins(
            app,
            "success",
            "The migration is finished",
            &format!("The site now runs from {TARGET}. The old folder {} is kept as a backup: delete it yourself once you're happy.", quoted_path(&plan.from)),
            &app.admin_url("wp-migrate.php"),
            "wpmigrate-finish",
        );
        if let Some((from, to, _)) = &plan.db {
            if let Err(e) = copy_sqlite(from, to, live) {
                return fail(app, &mut st, format!("Copying the database: {e}"));
            }
            st["db_copied"] = json!(true);
            save(app, &mut st);
        }
        let mut values: Vec<(&str, &str)> = vec![("content_dir", TARGET)];
        if let Some((_, _, url)) = &plan.db {
            values.push(("database_url", url.as_str()));
        }
        if let Err(e) = app.cfg.set_values(&values) {
            release_hold();
            return fail(app, &mut st, format!("Saving rp-config.toml: {e}"));
        }
        // Switch right away: nothing else is written to the old database from here on.
        if live {
            crate::server::restart_app(app);
            if !crate::server::serving() {
                // From `rp cron run`: the running server (if any) is told to hand over.
                let told = crate::update::signal_servers(&app.cfg.root, &crate::update::current_exe());
                note(&mut st, format!("Asked {told} running server(s) to restart."));
            }
        }
        st["status"] = json!("done");
        st["phase"] = json!("done");
        st["finished"] = json!(chrono::Utc::now().to_rfc3339());
        save(app, &mut st);
        super::forget();
        forget_plan();
        app.log(&format!("WordPress migration finished: the site now uses {TARGET}; {} is kept as a backup", quoted_path(&plan.from)));
    }
    Ok(())
}

/// The start of a copy error about the source (it couldn't be read): listed, not fatal.
const UNREADABLE: &str = "can't read it";
const MAX_UNREADABLE: usize = 200;

fn unreadable(st: &mut Value, rel: &str, e: &str) {
    if !st["unreadable"].is_array() {
        st["unreadable"] = json!([]);
    }
    if let Some(a) = st["unreadable"].as_array_mut() {
        // The catch-up pass meets it again: counted once.
        if a.iter().any(|x| x["file"] == rel) {
            return;
        }
        if a.len() < MAX_UNREADABLE {
            a.push(json!({"file": rel, "error": e.chars().take(200).collect::<String>()}));
        }
    }
    st["unreadable_count"] = json!(st["unreadable_count"].as_u64().unwrap_or(0) + 1);
}

/// Whether the copy of `rel` differs from the original by size or modification time.
pub(crate) fn changed(from: &Path, to: &Path, rel: &str, size: u64) -> bool {
    let (Ok(a), Ok(b)) = (std::fs::symlink_metadata(from.join(rel)), std::fs::symlink_metadata(to.join(rel))) else { return true };
    b.len() != size || a.len() != size || a.modified().ok() != b.modified().ok()
}

/// A run that stopped (its process crashed or was killed mid-run): it may be started again.
pub fn stalled(st: &Value) -> bool {
    st["status"] == "running"
        && chrono::DateTime::parse_from_rfc3339(st["updated"].as_str().unwrap_or("")).map(|t| chrono::Utc::now().signed_duration_since(t).num_seconds() >= STALE_SECS).unwrap_or(true)
}

const STALE_SECS: i64 = 900;

/// The job crashed (a panic the queue caught): say so instead of staying "running".
pub fn crashed(app: &App) {
    release_hold();
    let mut st = state(app);
    if st["status"] == "running" {
        let _ = fail(app, &mut st, "The finishing job crashed; Resume starts it again where it stopped.".into());
    }
}

/// Install the RustPress themes and plugins into the new folder through the normal install
/// paths, then copy what packages leave out (hidden files, node_modules) beside them. The new
/// folder isn't live yet, so a package already there (from a run that stopped) is replaced.
/// A package too big to zip in memory is copied file by file instead.
fn packages(app: &App, plan: &Plan, st: &mut Value) -> Result<(), String> {
    let themes_dir = plan.to.join("themes");
    let plugins_dir = plan.to.join("plugins");
    std::fs::create_dir_all(&themes_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&plugins_dir).map_err(|e| e.to_string())?;
    let size = |p: &Path| -> u64 { crate::archive::files(p).iter().map(|f| std::fs::symlink_metadata(p.join(f)).map(|m| m.len()).unwrap_or(0)).sum() };
    for (slug, dir) in &plan.themes {
        if size(dir) > PACK_MAX {
            copy_tree(dir, &themes_dir.join(slug))?;
            note(st, format!("Theme {} copied file by file (over {} to pack).", quoted(slug), crate::util::size_format(PACK_MAX)));
            continue;
        }
        let zip = crate::archive::pack(&[(slug.clone(), dir.clone())])?;
        crate::themes::install_upload_into(app, &themes_dir, &format!("{slug}.zip"), &zip, true, false).map_err(|e| format!("Theme {slug}: {e}"))?;
        drop(zip);
        copy_rest(dir, &themes_dir.join(slug))?;
    }
    for (slug, path) in &plan.plugins {
        if path.is_file() {
            let data = crate::archive::read_listed(path.parent().ok_or("no folder")?, &format!("{slug}.php"))?;
            app.plugins.install_upload_into(app, &plugins_dir, &format!("{slug}.php"), &data, true).map_err(|e| format!("Plugin {slug}: {e}"))?;
            continue;
        }
        if size(path) > PACK_MAX {
            copy_tree(path, &plugins_dir.join(slug))?;
            note(st, format!("Plugin {} copied file by file (over {} to pack).", quoted(slug), crate::util::size_format(PACK_MAX)));
            continue;
        }
        let zip = crate::archive::pack(&[(slug.clone(), path.clone())])?;
        app.plugins.install_upload_into(app, &plugins_dir, &format!("{slug}.zip"), &zip, true).map_err(|e| format!("Plugin {slug}: {e}"))?;
        drop(zip);
        copy_rest(path, &plugins_dir.join(slug))?;
    }
    note(st, format!("Installed {} theme(s) and {} plugin(s) into {TARGET}.", plan.themes.len(), plan.plugins.len()));
    Ok(())
}

/// Packages bigger than this aren't zipped in memory.
const PACK_MAX: u64 = 64 << 20;

/// Every file of `from` into `to` (the same ones skipped), without following links.
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    let mut links = Vec::new();
    let parent = from.parent().ok_or("no parent")?;
    let name = from.file_name().ok_or("no name")?.to_string_lossy().to_string();
    walk(parent, &name, &mut files, &mut links);
    let to_parent = to.parent().ok_or("no parent")?;
    for (rel, _) in files {
        copy_one(parent, to_parent, &rel)?;
    }
    Ok(())
}

/// Files of `from` missing in `to` (what a package leaves out), copied without following links.
fn copy_rest(from: &Path, to: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    let mut links = Vec::new();
    let parent = from.parent().ok_or("no parent")?;
    let name = from.file_name().ok_or("no name")?.to_string_lossy().to_string();
    walk(parent, &name, &mut files, &mut links);
    let to_parent = to.parent().ok_or("no parent")?;
    for (rel, _) in files {
        if !to_parent.join(&rel).exists() {
            copy_one(parent, to_parent, &rel)?;
        }
    }
    Ok(())
}

fn hash_file(f: &mut std::fs::File) -> std::io::Result<Vec<u8>> {
    use sha2::Digest;
    use std::io::Read;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().to_vec())
}

#[cfg(not(unix))]
fn open_nofollow(p: &Path) -> std::io::Result<std::fs::File> {
    if std::fs::symlink_metadata(p)?.file_type().is_symlink() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "a link"));
    }
    std::fs::File::open(p)
}

/// Copy one file (`rel` under both roots); None when the same file (size and hash) is there.
/// Written beside its place and renamed in, so a stopped copy never leaves half a file.
/// Both sides are opened one folder at a time from their roots without following a link, so a
/// folder swapped for a link after the listing is refused, and a FIFO can't hang the job.
#[cfg(unix)]
pub(crate) fn copy_one(from_root: &Path, to_root: &Path, rel: &str) -> Result<Option<u64>, String> {
    use crate::plugins::files::at;
    use std::io::Seek;
    let mut sf = at::open_file_under(from_root, rel).map_err(|e| format!("can't read it ({e}); links are not followed"))?;
    let meta = sf.metadata().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(to_root).map_err(|e| e.to_string())?;
    let (dir, name) = at::parent_under(to_root, rel, true).map_err(|e| format!("can't write it ({e}); links are not followed"))?;
    if let Some(size) = at::file_size(&dir, &name) {
        if size == meta.len() {
            let mut df = at::open(&dir, &name, libc::O_RDONLY | libc::O_NONBLOCK).map_err(|e| e.to_string())?;
            if hash_file(&mut df).map_err(|e| e.to_string())? == hash_file(&mut sf).map_err(|e| e.to_string())? {
                return Ok(None);
            }
            sf.seek(std::io::SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        }
    }
    let tmp = format!(".{name}.rpmig");
    let _ = at::unlink(&dir, &tmp, false);
    let mut out = at::open(&dir, &tmp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL).map_err(|e| e.to_string())?;
    let n = std::io::copy(&mut sf, &mut out).map_err(|e| e.to_string())?;
    if let Ok(m) = meta.modified() {
        let _ = out.set_modified(m);
    }
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = out.set_permissions(std::fs::Permissions::from_mode(meta.permissions().mode() & 0o777));
    }
    out.sync_all().map_err(|e| e.to_string())?;
    drop(out);
    // renameat replaces a file (or a link) at the name itself, never what a link points at.
    at::rename(&dir, &tmp, &name).map_err(|e| format!("{e}: is a folder in the way?"))?;
    Ok(Some(n))
}

#[cfg(not(unix))]
pub(crate) fn copy_one(from_root: &Path, to_root: &Path, rel: &str) -> Result<Option<u64>, String> {
    let src = from_root.join(rel);
    let dst = to_root.join(rel);
    let mut sf = open_nofollow(&src).map_err(|e| format!("can't read it ({e}); links are not followed"))?;
    let meta = sf.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    if let Ok(dm) = std::fs::symlink_metadata(&dst) {
        if !dm.file_type().is_file() {
            return Err(format!("{} is in the way (a link or folder)", dst.display()));
        }
        if dm.len() == meta.len() {
            let mut df = open_nofollow(&dst).map_err(|e| e.to_string())?;
            if hash_file(&mut df).map_err(|e| e.to_string())? == hash_file(&mut sf).map_err(|e| e.to_string())? {
                return Ok(None);
            }
            use std::io::Seek;
            sf.seek(std::io::SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        }
    }
    let parent = dst.parent().ok_or("no parent")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = parent.join(format!(".{}.rpmig", dst.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
    let _ = std::fs::remove_file(&tmp);
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| e.to_string())?;
    let n = std::io::copy(&mut sf, &mut out).map_err(|e| e.to_string())?;
    if let Ok(m) = meta.modified() {
        let _ = out.set_modified(m);
    }
    out.sync_all().map_err(|e| e.to_string())?;
    drop(out);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(meta.permissions().mode() & 0o777));
    }
    std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
    Ok(Some(n))
}

/// Copy a SQLite database with the backup API while holding its write lock: nothing can be
/// written to the old file after the copy (with `hold`, until this process is replaced by the
/// restart, so a late write fails instead of being lost).
fn copy_sqlite(from: &Path, to: &Path, hold: bool) -> Result<(), String> {
    // One connection takes the write lock and holds it; another one reads the copy (a backup
    // can't read through the connection that holds the write transaction).
    let lock = rusqlite::Connection::open_with_flags(from, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(|e| e.to_string())?;
    lock.busy_timeout(Duration::from_secs(30)).map_err(|e| e.to_string())?;
    lock.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let src = rusqlite::Connection::open_with_flags(from, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        src.busy_timeout(Duration::from_secs(30)).map_err(|e| e.to_string())?;
        let tmp = to.with_extension("rpmig");
        let _ = std::fs::remove_file(&tmp);
        {
            let mut dst = rusqlite::Connection::open(&tmp).map_err(|e| e.to_string())?;
            let b = rusqlite::backup::Backup::new(&src, &mut dst).map_err(|e| e.to_string())?;
            // Bounded: a source that stays busy is an error, never an endless wait.
            let started = Instant::now();
            loop {
                match b.step(-1).map_err(|e| e.to_string())? {
                    rusqlite::backup::StepResult::Done => break,
                    _ if started.elapsed() > Duration::from_secs(60) => return Err("the database stayed busy for a minute".into()),
                    _ => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        }
        crate::config::private_file(&tmp);
        std::fs::rename(&tmp, to).map_err(|e| e.to_string())
    })();
    if result.is_ok() && hold {
        *HELD.lock() = Some(lock);
    } else {
        let _ = lock.execute_batch("ROLLBACK");
    }
    result
}

/// Let go of the old database's write lock (when the switch failed).
fn release_hold() {
    if let Some(c) = HELD.lock().take() {
        let _ = c.execute_batch("ROLLBACK");
    }
}
