//! Housekeeping: clears stale working files and old content, like WordPress's daily
//! `wp_scheduled_delete` and `wp_delete_auto_drafts`, plus RustPress's own folders.
//! Runs once a day from the scheduler, `rp cleanup [--dry-run]`, or Tools › Site Health.
//!
//! What goes, and when:
//! * AI temporary files (`ai/tmp`) and build sources (`ai/build/src`): after a day.
//! * The Rust build cache (`ai/build/target`): when it passes 1 GB (rebuilt on the next build).
//! * Uploaded WordPress zips for agents to study (`ai/imports`): after 30 days.
//! * Per-chat CLI settings (`ai/cli`, `ai/mcp`): when the chat is gone or idle for 7 days.
//! * AI workspace projects: once installed and untouched for 30 days (the live copy stays), or
//!   never installed and untouched for 90 days. Projects with a change waiting for approval stay.
//! * Rollback copies (`ai/snapshots`): after 90 days, except the newest change of each project.
//! * File-editor backups: after 90 days.
//! * Logs (`ai/audit.log`, `debug.log`): rotated past 5 MB (one older copy kept).
//! * Older Tailwind CLI downloads, and install folders left by an interrupted install.
//! * Content: trashed posts and comments after 30 days, spam after 30 days, auto-drafts after 7.

use crate::app::App;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DAY: u64 = 86_400;
const LAST_RUN: &str = "rp_housekeeping";

#[derive(Default)]
pub struct Report {
    pub lines: Vec<String>,
    pub bytes: u64,
}

impl Report {
    fn add(&mut self, what: String, bytes: u64) {
        self.bytes += bytes;
        self.lines.push(if bytes > 0 { format!("{what} ({})", human(bytes)) } else { what });
    }
}

pub fn human(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{} KB", b >> 10),
        b => format!("{b} bytes"),
    }
}

/// Size of a file or folder (links not followed).
pub fn size(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else { return 0 };
    if !m.is_dir() {
        return m.len();
    }
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| size(&e.path())).sum()).unwrap_or(0)
}

/// Newest modification time anywhere inside (a project counts as touched when any file is).
pub fn newest(p: &Path) -> SystemTime {
    let Ok(m) = std::fs::symlink_metadata(p) else { return SystemTime::UNIX_EPOCH };
    let own = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    if !m.is_dir() {
        return own;
    }
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| newest(&e.path())).fold(own, |a, b| a.max(b))).unwrap_or(own)
}

fn older_than(p: &Path, days: u64) -> bool {
    SystemTime::now().duration_since(newest(p)).unwrap_or_default() > Duration::from_secs(days * DAY)
}

fn remove(p: &Path, dry: bool) -> u64 {
    let n = size(p);
    if !dry {
        let ok = if p.is_dir() { std::fs::remove_dir_all(p).is_ok() } else { std::fs::remove_file(p).is_ok() };
        if !ok {
            return 0;
        }
    }
    n
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

/// Remove the entries of `dir` not touched for `days`; returns (count, bytes).
fn sweep(dir: &Path, days: u64, dry: bool) -> (usize, u64) {
    let mut n = (0, 0);
    for p in entries(dir) {
        if older_than(&p, days) {
            n.0 += 1;
            n.1 += remove(&p, dry);
        }
    }
    n
}

fn rotate(path: &Path, max: u64, dry: bool) -> Option<u64> {
    let len = std::fs::metadata(path).ok()?.len();
    if len <= max {
        return None;
    }
    let old = path.with_extension("log.1");
    let freed = size(&old);
    if !dry {
        let _ = std::fs::rename(path, &old);
    }
    Some(freed)
}

pub fn run(app: &App, dry: bool) -> Report {
    let mut r = Report::default();
    let ai = crate::ai::ai_dir(app);

    let (n, b) = sweep(&ai.join("tmp"), 1, dry);
    if n > 0 {
        r.add(format!("{n} temporary file(s)"), b);
    }
    let (n, b) = sweep(&ai.join("build/src"), 1, dry);
    if n > 0 {
        r.add(format!("{n} plugin build folder(s)"), b);
    }
    let cache = ai.join("build/target");
    if size(&cache) > 1 << 30 {
        r.add("the Rust build cache (over 1 GB; rebuilt when needed)".into(), remove(&cache, dry));
    }
    // Files agents deleted (restore_file brings them back): kept 30 days, per project.
    let mut t = (0, 0);
    for project in entries(&ai.join("trash")) {
        let (n, b) = sweep(&project, 30, dry);
        t = (t.0 + n, t.1 + b);
        if !dry && entries(&project).is_empty() {
            let _ = std::fs::remove_dir(&project);
        }
    }
    if t.0 > 0 {
        r.add(format!("{} file(s) agents deleted over 30 days ago", t.0), t.1);
    }
    let (n, b) = sweep(&crate::ai::workspace::imports_root(app), 30, dry);
    if n > 0 {
        r.add(format!("{n} uploaded WordPress zip(s) older than 30 days"), b);
    }

    // Per-chat CLI settings whose chat is gone or idle.
    for (dir, strip) in [(ai.join("cli"), ""), (ai.join("mcp"), ".json")] {
        let mut n = (0, 0);
        for p in entries(&dir) {
            let id = p.file_name().map(|f| f.to_string_lossy().trim_end_matches(strip).to_string()).unwrap_or_default();
            if crate::ai::agent::is_running(&id) {
                continue;
            }
            if crate::ai::agent::load_meta(app, &id).is_none() || older_than(&p, 7) {
                n.0 += 1;
                n.1 += remove(&p, dry);
            }
        }
        if n.0 > 0 {
            r.add(format!("{} idle agent tool setting(s)", n.0), n.1);
        }
    }

    // Workspace projects.
    let changes = crate::ai::changes::list(app, 100_000);
    let project_of = |c: &Value| c["args"]["project"].as_str().map(String::from);
    for p in entries(&crate::ai::workspace::root(app)) {
        if !p.is_dir() {
            continue;
        }
        let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let mine: Vec<&Value> = changes.iter().filter(|c| project_of(c).as_deref() == Some(name.as_str())).collect();
        if mine.iter().any(|c| c["status"] == "pending") {
            continue;
        }
        let installed = mine.iter().any(|c| c["status"] == "applied" && c["kind"] == "install");
        let days = if installed { 30 } else { 90 };
        if older_than(&p, days) {
            r.add(format!("AI workspace project “{name}” ({}untouched for {days} days)", if installed { "installed, " } else { "never installed, " }), remove(&p, dry));
        }
    }

    // Rollback copies: keep the newest applied change of each project, and the last 90 days.
    let mut newest_per_project: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for c in changes.iter().filter(|c| c["status"] == "applied") {
        if let Some(p) = project_of(c) {
            newest_per_project.entry(p).or_insert_with(|| c["id"].as_str().unwrap_or("").to_string());
            // list is newest first
        }
    }
    let keep: std::collections::HashSet<&String> = newest_per_project.values().collect();
    let mut n = (0, 0);
    for p in entries(&ai.join("snapshots")) {
        let id = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        if keep.contains(&id) || !older_than(&p, 90) {
            continue;
        }
        n.0 += 1;
        n.1 += remove(&p, dry);
        if !dry {
            if let Some(mut c) = crate::ai::changes::get(app, &id) {
                c["snapshot_removed"] = json!(crate::ai::now());
                let _ = crate::ai::changes::save(app, &c);
            }
        }
    }
    if n.0 > 0 {
        r.add(format!("{} rollback copies older than 90 days (the newest change of each project keeps its copy)", n.0), n.1);
    }

    // Frozen copies of proposals that were decided (normally removed at once).
    for p in entries(&ai.join("changes")) {
        let Some(id) = p.file_name().and_then(|f| f.to_str()).and_then(|f| f.strip_suffix(".payload")).map(String::from) else { continue };
        if crate::ai::changes::get(app, &id).is_none_or(|c| c["status"] != "pending") {
            r.add(format!("frozen copy of decided change {id}"), remove(&p, dry));
        }
    }

    // File-editor backups.
    let mut n = (0, 0);
    for kind in entries(&ai.join("backups")) {
        for item in entries(&kind) {
            for file in entries(&item) {
                let (c, b) = sweep(&file, 90, dry);
                n.0 += c;
                n.1 += b;
            }
        }
    }
    if n.0 > 0 {
        r.add(format!("{} file-editor backup(s) older than 90 days", n.0), n.1);
    }

    if !dry {
        // The file cache (CGI/FastCGI): expired entries, and the oldest past 512 MB.
        let (n, b) = crate::cache::sweep_files(512 << 20);
        if n > 0 {
            r.add(format!("{n} expired cache file(s)"), b);
        }
    }
    let (n, b) = crate::logs::prune(30, dry);
    if n > 0 {
        r.add(format!("{n} log file(s) older than 30 days"), b);
    }
    for log in [ai.join("audit.log"), app.cfg.content_path().join("debug.log")] {
        if let Some(b) = rotate(&log, 5 << 20, dry) {
            r.add(format!("rotated {} (over 5 MB)", log.file_name().unwrap_or_default().to_string_lossy()), b);
        }
    }

    // Older Tailwind CLI downloads (the newest is the one in use).
    let mut tw: Vec<PathBuf> = entries(&app.cfg.content_path().join("tools")).into_iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("tailwindcss-v"))).collect();
    tw.sort();
    tw.pop();
    for p in tw {
        r.add(format!("old Tailwind CLI {}", p.file_name().unwrap_or_default().to_string_lossy()), remove(&p, dry));
    }

    // Folders left by an interrupted install.
    for dir in [app.cfg.themes_dir(), app.cfg.plugins_dir()] {
        for p in entries(&dir) {
            let n = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            if n.starts_with(".installing-") && SystemTime::now().duration_since(newest(&p)).unwrap_or_default() > Duration::from_secs(3600) {
                r.add(format!("interrupted install folder {n}"), remove(&p, dry));
            }
        }
    }

    if app.is_installed() {
        content(app, dry, &mut r);
        for l in crate::dbtools::clean_orphans(app, dry).lines {
            r.add(l, 0);
        }
    }
    r
}

/// WordPress's own cleanup: trash and spam after 30 days, auto-drafts after 7.
fn content(app: &App, dry: bool, r: &mut Report) {
    let now = chrono::Utc::now();
    let cutoff = (now - chrono::Duration::days(30)).timestamp();
    // Compared here, not in SQL: the column is text and casting differs between databases.
    let trashed: Vec<i64> = app
        .db
        .rows("SELECT post_id, meta_value FROM {postmeta} WHERE meta_key='_wp_trash_meta_time'", &[])
        .iter()
        .filter(|r| r.str(1).trim().parse::<i64>().is_ok_and(|t| t < cutoff))
        .map(|r| r.i64(0))
        .collect();
    if !trashed.is_empty() {
        if !dry {
            for id in &trashed {
                app.delete_post(*id, true);
            }
        }
        r.add(format!("{} post(s) in the trash for over 30 days", trashed.len()), 0);
    }
    let drafts_before = (now - chrono::Duration::days(7)).format("%Y-%m-%d %H:%M:%S").to_string();
    let drafts: Vec<i64> = app.db.col_i64("SELECT ID FROM {posts} WHERE post_status='auto-draft' AND post_date_gmt < ?1", &crate::db::params![drafts_before]);
    if !drafts.is_empty() {
        if !dry {
            for id in &drafts {
                app.delete_post(*id, true);
            }
        }
        r.add(format!("{} auto-draft(s) older than 7 days", drafts.len()), 0);
    }
    let month_ago = (now - chrono::Duration::days(30)).format("%Y-%m-%d %H:%M:%S").to_string();
    let comments: Vec<i64> = app.db.col_i64("SELECT comment_ID FROM {comments} WHERE comment_approved IN ('trash','spam') AND comment_date_gmt < ?1", &crate::db::params![month_ago]);
    if !comments.is_empty() {
        if !dry {
            for id in &comments {
                app.delete_comment(*id, true);
            }
        }
        r.add(format!("{} spam or trashed comment(s) older than 30 days", comments.len()), 0);
    }
}

/// Once a day, from the scheduler thread.
pub fn daily(app: &App) {
    if app.read_only() {
        return; // read-only mode: no background work (it all writes)
    }
    let last = app.opt_i64(LAST_RUN, 0);
    let now = chrono::Utc::now().timestamp();
    if now - last < DAY as i64 {
        return;
    }
    app.update_option(LAST_RUN, &now.to_string());
    let r = run(app, false);
    crate::dbtools::weekly(app);
    if !r.lines.is_empty() {
        app.log(&format!("Cleanup: {} (freed {})", r.lines.join("; "), human(r.bytes)));
    }
    app.update_option_json("rp_housekeeping_report", &json!({"at": now, "lines": r.lines, "bytes": r.bytes}));
}

/// Folder sizes for Site Health.
pub fn storage(app: &App) -> Vec<(String, u64)> {
    let ai = crate::ai::ai_dir(app);
    let c = app.cfg.content_path();
    vec![
        ("Uploads".into(), size(&c.join("uploads"))),
        ("Themes".into(), size(&app.cfg.themes_dir())),
        ("Plugins".into(), size(&app.cfg.plugins_dir())),
        ("AI workspace projects".into(), size(&crate::ai::workspace::root(app))),
        ("AI uploads to study".into(), size(&crate::ai::workspace::imports_root(app))),
        ("Rollback copies".into(), size(&ai.join("snapshots"))),
        ("AI chats".into(), size(&ai.join("conversations"))),
        ("Rust build cache".into(), size(&ai.join("build"))),
        ("Logs".into(), size(&c.join("logs")) + size(&ai.join("audit.log")) + size(&ai.join("audit.log.1")) + size(&c.join("debug.log")) + size(&c.join("debug.log.1"))),
    ]
}
