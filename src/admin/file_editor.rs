//! Theme File Editor and Plugin File Editor — for small manual tweaks, made safe:
//! administrators only (off with `disallow_file_edit` or `disallow_file_mods`), paths stay inside
//! the theme or plugin, only text files, syntax checked before saving (PHP lint, JSON, theme
//! templates, JavaScript), the previous version kept for undo, and an active plugin or theme that
//! stops working after a save is put back automatically.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::ai::workspace;
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};
use std::path::{Path, PathBuf};

const CM_JS: &str = include_str!("vendor/codemirror.bundle.js");
const CM_CSS: &str = include_str!("vendor/codemirror.bundle.css");
const CM_ADDONS_JS: &str = include_str!("vendor/codemirror-addons.min.js");
const CM_ADDONS_CSS: &str = include_str!("vendor/codemirror-addons.css");
// Minified copies (scripts/minify.sh); `min_tests` keeps them in step with the sources.
const EDITOR_JS: &str = include_str!("../min/file-editor.js");
const EDITOR_CSS: &str = include_str!("../min/file-editor.css");
const KEEP_BACKUPS: usize = 10;
/// Largest file the editor opens or saves.
const MAX_EDIT: usize = 2_000_000;
/// Tabs open at once; the oldest saved one closes to make room.
const MAX_TABS: usize = 12;

/// The editor's script: CodeMirror, its add-ons, the PHP names autocomplete offers and the
/// editor, one cached file (`/rp-admin/js/file-editor.js?ver=…`) instead of 400 KB in every page.
pub fn script() -> &'static str {
    static JS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let words = serde_json::to_string(php_words()).unwrap_or_else(|_| "[]".into()).replace('<', "\\u003c");
        format!("{CM_JS}\n;{CM_ADDONS_JS}\n;window.rpFeWords={words};\n{EDITOR_JS}")
    });
    &JS
}

pub fn styles() -> &'static str {
    static CSS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| format!("{CM_CSS}\n{CM_ADDONS_CSS}\n{EDITOR_CSS}"));
    &CSS
}

/// The script and styles as responses, compressed once (not again for every request).
pub fn script_resp(accept_encoding: &str) -> Resp {
    static JS: std::sync::LazyLock<crate::pagecache::Precompressed> = std::sync::LazyLock::new(|| crate::pagecache::Precompressed::new(script().as_bytes()));
    JS.respond(accept_encoding, "application/javascript; charset=UTF-8")
}

pub fn styles_resp(accept_encoding: &str) -> Resp {
    static CSS: std::sync::LazyLock<crate::pagecache::Precompressed> = std::sync::LazyLock::new(|| crate::pagecache::Precompressed::new(styles().as_bytes()));
    CSS.respond(accept_encoding, "text/css; charset=UTF-8")
}

/// Changes whenever the editor's script or styles do (they are cached for a year).
fn asset_ver() -> &'static str {
    static VER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| crate::util::sha256_hex(format!("{}{}", script(), styles()).as_bytes())[..8].to_string());
    &VER
}

/// Names autocomplete offers in PHP: the functions the PHP SDK provides (WordPress's API).
fn php_words() -> &'static [String] {
    static WORDS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        static FN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?m)^\s*function\s+([a-z][a-z0-9_]{2,60})\s*\(").unwrap());
        let src = crate::plugins::php_sdk_source();
        let mut v: Vec<String> = FN.captures_iter(&src).map(|c| c[1].to_string()).collect();
        v.sort();
        v.dedup();
        v
    });
    &WORDS
}

fn backups_dir(app: &crate::app::App, kind: &str, slug: &str, rel: &str) -> PathBuf {
    crate::ai::ai_dir(app).join("backups").join(kind).join(slug).join(backup_name(rel))
}

/// One folder name per file: `lib/x.js` is `lib__x.js` (as before); a name that has `__` or `%`
/// of its own is escaped (`%5F`, `%25`, `%2F`), so `lib__x.js` never shares `lib/x.js`'s backups.
fn backup_name(rel: &str) -> String {
    if rel.contains("__") || rel.contains('%') {
        rel.replace('%', "%25").replace('_', "%5F").replace('/', "%2F")
    } else {
        rel.replace('/', "__")
    }
}

/// One save or undo at a time per theme or plugin: the safety check turns a plugin off and on,
/// and two saves at once could leave it off.
fn target_lock(kind: &str, slug: &str) -> std::sync::Arc<std::sync::Mutex<()>> {
    static LOCKS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<std::sync::Mutex<()>>>>> = std::sync::LazyLock::new(Default::default);
    LOCKS.lock().unwrap_or_else(|e| e.into_inner()).entry(format!("{kind}/{slug}")).or_default().clone()
}

/// Whether `file` is one the editor may open: what `files_of` lists, checked for one file (an
/// editor request doesn't list the whole theme).
fn editable(t: &Target, file: &str) -> Option<PathBuf> {
    match &t.only {
        Some(f) if f != file => return None,
        Some(_) => {}
        None => {
            if file.is_empty() || file.starts_with("assets/build.css") || file.split('/').any(|p| p.starts_with('.')) {
                return None;
            }
        }
    }
    let path = workspace::resolve(&t.base, file).ok()?;
    (path.is_file() && workspace::is_text_path(&path)).then_some(path)
}

/// The file as it is now, not through a link (a plugin could swap one in), and as text.
fn read_current(path: &Path) -> Result<Vec<u8>, String> {
    if std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
        return Err("That file can't be edited.".into());
    }
    let old = std::fs::read(path).map_err(|e| e.to_string())?;
    if old.len() > MAX_EDIT {
        return Err("That file is too large to edit here.".into());
    }
    if std::str::from_utf8(&old).is_err() {
        return Err("That file isn't text (UTF-8), so it can't be edited here.".into());
    }
    Ok(old)
}

/// Syntax check before saving. Err = refuse the save.
fn validate(app: &crate::app::App, path: &Path, text: &str, kind: &str) -> Result<(), String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let tmp_check = |args: &[&str], bin: &str, suffix: &str| -> Result<(), String> {
        let tmp = crate::ai::ai_dir(app).join("tmp").join(format!("check-{}{suffix}", crate::util::random_token(8)));
        crate::ai::write_atomic(&tmp, text.as_bytes())?;
        // Run in the temp folder with a time limit; a checker that hangs doesn't hold the request.
        let out = (|| -> Option<std::process::Output> {
            let mut child = std::process::Command::new(bin)
                .args(args)
                .arg(&tmp)
                .current_dir(tmp.parent()?)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .ok()?;
            let start = std::time::Instant::now();
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return child.wait_with_output().ok(),
                    Ok(None) if start.elapsed() < std::time::Duration::from_secs(10) => std::thread::sleep(std::time::Duration::from_millis(20)),
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                }
            }
        })()
        .ok_or(());
        let _ = std::fs::remove_file(&tmp);
        match out {
            Ok(o) if !o.status.success() => {
                let msg = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                Err(msg
                    .replace(&tmp.to_string_lossy().to_string(), &path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())
                    .lines()
                    .filter(|l| !l.trim().is_empty() && !l.contains("Errors parsing"))
                    .take(4)
                    .collect::<Vec<_>>()
                    .join(" "))
            }
            _ => Ok(()), // checker missing: don't block
        }
    };
    match ext.as_str() {
        "php" => tmp_check(&["-l"], &crate::plugins::process::php(), ".php"),
        "js" | "mjs" => tmp_check(&["--check"], "node", ".js"),
        // -I: isolated (no current folder or user site packages on the import path).
        "py" => tmp_check(&["-I", "-c", "import ast,sys\ntry:\n ast.parse(open(sys.argv[1],encoding='utf-8').read())\nexcept SyntaxError as e:\n print(f'{e.msg} on line {e.lineno}');sys.exit(1)\nexcept Exception as e:\n print(f'Could not be read as Python: {type(e).__name__}');sys.exit(1)"], "python3", ".py"),
        "json" => serde_json::from_str::<serde_json::Value>(text).map(|_| ()).map_err(|e| format!("Invalid JSON: {e}")),
        "html" if kind == "theme" => {
            let mut env = minijinja::Environment::new();
            env.add_filter("date", |v: String, _f: String| v);
            env.add_filter("excerpt", |v: String, _n: Option<usize>| v);
            env.add_filter("striptags", |v: String| v);
            env.add_filter("truncate", |v: String, _n: Option<usize>| v);
            env.template_from_str(text).map(|_| ()).map_err(|e| format!("Template error: {e}"))
        }
        _ => Ok(()),
    }
}

/// The line an error message points at (PHP, Node, JSON, templates, Python).
fn error_line(msg: &str) -> Option<usize> {
    static LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)\bline (\d+)|\.(?:js|mjs):(\d+)|<string>:(\d+)").unwrap());
    let c = LINE.captures(msg)?;
    (1..=3).find_map(|i| c.get(i)).and_then(|m| m.as_str().parse().ok())
}

struct Target {
    base: PathBuf,
    slug: String,
    name: String,
    /// Single-file plugin: only this file may be edited.
    only: Option<String>,
}

fn targets(app: &crate::app::App, kind: &str) -> Vec<Target> {
    if kind == "theme" {
        crate::themes::list(app).into_iter().map(|t| Target { base: t.dir, slug: t.slug, name: t.name, only: None }).collect()
    } else {
        let pdir = app.cfg.plugins_dir();
        app.plugins
            .discover(app)
            .into_iter()
            .map(|p| {
                if p.dir == pdir {
                    Target { base: pdir.clone(), slug: p.slug.clone(), name: p.manifest.name.clone(), only: Some(format!("{}.php", p.slug)) }
                } else {
                    Target { base: p.dir.clone(), slug: p.slug.clone(), name: p.manifest.name.clone(), only: None }
                }
            })
            .collect()
    }
}

fn files_of(t: &Target) -> Vec<String> {
    match &t.only {
        Some(f) => vec![f.clone()],
        None => workspace::walk(&t.base, 2000).into_iter().map(|(f, _)| f).filter(|f| workspace::is_text_path(Path::new(f)) && !f.starts_with("assets/build.css")).collect(),
    }
}

/// After saving: an active plugin is reloaded and an active theme re-rendered; a failure puts the
/// previous version back. Returns a message when it had to roll back.
fn safety_check(app: &crate::app::App, kind: &str, slug: &str) -> Result<(), String> {
    if kind == "plugin" {
        if !app.plugins.is_active(slug) {
            return Ok(());
        }
        // A remote plugin goes back on without asking only while its vendor is the same.
        let before = crate::plugins::remote::installed_url(app, slug);
        app.plugins.deactivate(app, slug);
        let same_vendor = before.is_some() && app.plugins.find(app, slug).and_then(|p| p.manifest.url) == before;
        if same_vendor { app.plugins.activate_consented(app, slug) } else { app.plugins.activate(app, slug) }.map_err(|e| format!("the plugin failed to load: {e}"))?;
    } else {
        let active = crate::themes::active(app).map(|t| (t.slug, t.template)).unwrap_or_default();
        if active.0 != slug && active.1 != slug {
            return Ok(());
        }
        if let Some(t) = crate::themes::list(app).into_iter().find(|t| t.slug == slug) {
            if crate::tailwind::input(&t.dir).is_some() {
                crate::tailwind::build(app, &t.dir).map_err(|e| format!("the theme's CSS failed to build: {e}"))?;
            }
        }
    }
    crate::ai::changes::health_check(app).map_err(|e| format!("the site stopped working ({e})"))
}

/// The file list as nested folders (`<details>`), the current file's folders open.
fn tree_html(files: &[String], current: &str, url: &dyn Fn(&str) -> String) -> String {
    #[derive(Default)]
    struct Dir {
        dirs: std::collections::BTreeMap<String, Dir>,
        files: Vec<String>,
    }
    let mut root = Dir::default();
    for f in files {
        let mut d = &mut root;
        let parts: Vec<&str> = f.split('/').collect();
        for p in &parts[..parts.len() - 1] {
            d = d.dirs.entry(p.to_string()).or_default();
        }
        d.files.push(f.clone());
    }
    fn badge(f: &str) -> (&'static str, &'static str) {
        match f.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
            "php" => ("php", "PHP"),
            "js" | "mjs" => ("js", "JS"),
            "css" | "scss" => ("css", "CSS"),
            "html" | "htm" => ("html", "<>"),
            "json" => ("json", "{}"),
            "md" => ("md", "MD"),
            "py" => ("py", "PY"),
            "rs" => ("rs", "RS"),
            "svg" => ("svg", "SVG"),
            "toml" => ("json", "TML"),
            "txt" => ("md", "TXT"),
            _ => ("", "·"),
        }
    }
    fn walk(d: &Dir, prefix: &str, current: &str, url: &dyn Fn(&str) -> String, out: &mut String) {
        out.push_str("<ul>");
        for (name, sub) in &d.dirs {
            let path = format!("{prefix}{name}/");
            let open = if current.starts_with(&path) { " open" } else { "" };
            out.push_str(&format!("<li class=\"d\"><details{open}><summary>{}</summary>", esc_html(name)));
            walk(sub, &path, current, url, out);
            out.push_str("</details></li>");
        }
        for f in &d.files {
            let (cls, label) = badge(f);
            let name = f.rsplit('/').next().unwrap_or(f);
            out.push_str(&format!(
                "<li class=\"f\" data-path=\"{}\"><a href=\"{}\"{}><span class=\"ft {cls}\" aria-hidden=\"true\">{}</span>{}</a></li>",
                esc_attr(f),
                esc_attr(&url(f)),
                if f == current { " class=\"cur\" aria-current=\"page\"" } else { "" },
                esc_html(label),
                esc_html(name)
            ));
        }
        out.push_str("</ul>");
    }
    let mut out = String::new();
    walk(&root, "", current, url, &mut out);
    out
}

/// The nonce for one theme or plugin: every file of it (the editor keeps several open).
fn nonce_action(kind: &str, slug: &str) -> String {
    format!("edit-{kind}_{slug}")
}

/// A file's modification time, to notice it changed on the server since it was opened.
fn mtime(path: &Path) -> String {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos().to_string()).unwrap_or_default()
}

/// Why a save didn't go through.
enum SaveError {
    /// Syntax error (message, line): nothing was written.
    Invalid(String, Option<usize>),
    /// Written, then the site broke: the old file is back.
    Reverted(String),
    /// Changed on the server since it was opened.
    Conflict,
    Failed(String),
}

/// Save one file: syntax check, backup, write, then check the site and put the old file back if
/// it broke. `base`: the modification time the editor opened it at (empty: don't compare).
fn save_file(s: &Screen, kind: &str, t: &Target, file: &str, path: &Path, text: &str, base: &str) -> Result<(), SaveError> {
    let app = s.app;
    if text.len() > MAX_EDIT {
        return Err(SaveError::Failed("That file is too large to edit here.".into()));
    }
    let lock = target_lock(kind, &t.slug);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !base.is_empty() && mtime(path) != base {
        return Err(SaveError::Conflict);
    }
    let old = read_current(path).map_err(SaveError::Failed)?;
    if let Err(e) = validate(app, path, text, kind) {
        let line = error_line(&e);
        return Err(SaveError::Invalid(e, line));
    }
    let bdir = backups_dir(app, kind, &t.slug, file);
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S%3f").to_string();
    let _ = std::fs::create_dir_all(&bdir);
    let _ = std::fs::write(bdir.join(&stamp), &old);
    let mut olds: Vec<PathBuf> = std::fs::read_dir(&bdir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    olds.sort();
    while olds.len() > KEEP_BACKUPS {
        let _ = std::fs::remove_file(olds.remove(0));
    }
    let was_active = kind == "plugin" && app.plugins.is_active(&t.slug);
    crate::ai::write_atomic(path, text.as_bytes()).map_err(SaveError::Failed)?;
    match safety_check(app, kind, &t.slug) {
        Ok(()) => {
            crate::ai::audit(app, serde_json::json!({"event": "file_edited", "kind": kind, "slug": t.slug, "file": file, "user": s.uid}));
            // Cached pages show the old file's name (and the old template).
            crate::pagecache::content_changed_by(&format!("{kind} file {file} edited"));
            Ok(())
        }
        Err(problem) => {
            // Replaces the file (never writes through a link put there meanwhile).
            let _ = crate::ai::write_atomic(path, &old);
            let _ = std::fs::remove_file(bdir.join(&stamp));
            // Bring the plugin back the way it was before the save.
            if was_active && !app.plugins.is_active(&t.slug) {
                // As it was, approved before.
                let _ = app.plugins.activate_consented(app, &t.slug);
            } else {
                let _ = safety_check(app, kind, &t.slug);
            }
            crate::ai::audit(app, serde_json::json!({"event": "file_edit_reverted", "kind": kind, "slug": t.slug, "file": file, "user": s.uid, "reason": problem}));
            Err(SaveError::Reverted(problem))
        }
    }
}

/// Put back the version before the last save. None: there is none. `base` as for `save_file`.
/// If the restored version breaks the site, the file stays as it was (and the backup is kept).
fn undo_file(s: &Screen, kind: &str, t: &Target, file: &str, path: &Path, base: &str) -> Option<Result<(), SaveError>> {
    let app = s.app;
    let lock = target_lock(kind, &t.slug);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut olds: Vec<PathBuf> = std::fs::read_dir(backups_dir(app, kind, &t.slug, file)).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    olds.sort();
    let last = olds.pop()?;
    if !base.is_empty() && mtime(path) != base {
        return Some(Err(SaveError::Conflict));
    }
    let data = match std::fs::read(&last) {
        Ok(d) => d,
        Err(e) => return Some(Err(SaveError::Failed(format!("The earlier version couldn't be read ({e}).")))),
    };
    let now = match read_current(path) {
        Ok(d) => d,
        Err(e) => return Some(Err(SaveError::Failed(e))),
    };
    let was_active = kind == "plugin" && app.plugins.is_active(&t.slug);
    if let Err(e) = crate::ai::write_atomic(path, &data) {
        return Some(Err(SaveError::Failed(e)));
    }
    if let Err(problem) = safety_check(app, kind, &t.slug) {
        let _ = crate::ai::write_atomic(path, &now);
        if was_active && !app.plugins.is_active(&t.slug) {
            let _ = app.plugins.activate_consented(app, &t.slug);
        } else {
            let _ = safety_check(app, kind, &t.slug);
        }
        crate::ai::audit(app, serde_json::json!({"event": "file_edit_reverted", "kind": kind, "slug": t.slug, "file": file, "user": s.uid, "reason": problem}));
        return Some(Err(SaveError::Reverted(problem)));
    }
    let _ = std::fs::remove_file(&last);
    crate::ai::audit(app, serde_json::json!({"event": "file_edit_undone", "kind": kind, "slug": t.slug, "file": file, "user": s.uid}));
    crate::pagecache::content_changed_by(&format!("{kind} file {file} restored"));
    Some(Ok(()))
}

fn backup_count(app: &crate::app::App, kind: &str, slug: &str, file: &str) -> usize {
    std::fs::read_dir(backups_dir(app, kind, slug, file)).map(|r| r.count()).unwrap_or(0)
}

/// Matches per search, in all, and per file; bytes read; time. Past any of them the answer says
/// it stopped early.
const SEARCH_MAX: usize = 2000;
const SEARCH_MAX_FILE: usize = 300;
const SEARCH_MAX_BYTES: u64 = 64 << 20;
const SEARCH_MAX_FILE_BYTES: u64 = 1 << 20;

/// Search the files of one theme or plugin, as VS Code's Search does: plain text or a regular
/// expression (linear-time engine: no pattern can hang the server), case, whole word, and
/// "files to include" (comma-separated parts of the path). Columns count UTF-16 units, as the
/// browser's editor does.
fn search(t: &Target, files: &[String], q: &str, case: bool, word: bool, re: bool, include: &str) -> serde_json::Value {
    use serde_json::json;
    if q.is_empty() {
        return json!({"ok": true, "files": [], "total": 0, "truncated": false});
    }
    if q.len() > 500 {
        return json!({"ok": false, "error": "The search is too long."});
    }
    let pat = if re { q.to_string() } else { regex::escape(q) };
    // ASCII word boundaries, as the browser's find has (and the fast engine keeps working on
    // non-ASCII text).
    let pat = if word { format!(r"(?-u:\b)(?:{pat})(?-u:\b)") } else { pat };
    let rx = match regex::RegexBuilder::new(&pat).case_insensitive(!case).multi_line(true).size_limit(1 << 20).dfa_size_limit(4 << 20).build() {
        Ok(r) => r,
        Err(e) => return json!({"ok": false, "error": format!("Not a valid regular expression: {}", e.to_string().lines().last().unwrap_or(""))}),
    };
    let includes: Vec<String> = include.split(',').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
    let u16len = |s: &str| s.encode_utf16().count();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let (mut out, mut total, mut bytes, mut truncated, mut skipped) = (Vec::new(), 0usize, 0u64, false, 0usize);
    for f in files {
        if !includes.is_empty() && !includes.iter().any(|p| f.to_lowercase().contains(p.as_str())) {
            continue;
        }
        if total >= SEARCH_MAX || bytes > SEARCH_MAX_BYTES || std::time::Instant::now() > deadline {
            truncated = true;
            break;
        }
        let Ok(path) = workspace::resolve(&t.base, f) else { continue };
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if !meta.is_file() {
            continue;
        }
        if meta.len() > SEARCH_MAX_FILE_BYTES {
            skipped += 1;
            continue;
        }
        bytes += meta.len();
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let (mut matches, mut line, mut line_start, mut scanned) = (Vec::new(), 0usize, 0usize, 0usize);
        for m in rx.find_iter(&text) {
            if m.start() == m.end() {
                continue;
            }
            if matches.len() >= SEARCH_MAX_FILE || total >= SEARCH_MAX || (matches.len() % 64 == 63 && std::time::Instant::now() > deadline) {
                truncated = true;
                break;
            }
            // Count lines up to the match, from where the last one was.
            for (i, b) in text.as_bytes()[scanned..m.start()].iter().enumerate() {
                if *b == b'\n' {
                    line += 1;
                    line_start = scanned + i + 1;
                }
            }
            scanned = m.start();
            let line_end = text[m.start()..].find('\n').map(|i| m.start() + i).unwrap_or(text.len());
            let full = &text[line_start..line_end];
            // Long lines: a window around the match.
            let (from, to) = if full.len() <= 300 {
                (line_start, line_end)
            } else {
                let mut a = m.start().saturating_sub(80).max(line_start);
                while !text.is_char_boundary(a) {
                    a -= 1;
                }
                let mut b = (a + 300).min(line_end);
                while !text.is_char_boundary(b) {
                    b -= 1;
                }
                (a, b)
            };
            let preview = text[from..to].trim_end_matches('\r');
            let end = m.end().min(line_end);
            matches.push(json!({
                "line": line,
                "ch": u16len(&text[line_start..m.start()]),
                "len": u16len(&text[m.start()..end]),
                "text": preview,
                "at": u16len(&text[from..m.start()]),
                "prefix": from > line_start,
            }));
            total += 1;
        }
        if !matches.is_empty() {
            out.push(json!({"file": f, "matches": matches}));
        }
    }
    json!({"ok": true, "files": out, "total": total, "truncated": truncated, "skipped": skipped})
}

/// The editor's requests (X-RP-Ajax): open, check, save, undo, search. The file must be one of
/// the theme's or plugin's own text files.
fn api(s: &Screen, kind: &str, t: &Target) -> Resp {
    use serde_json::json;
    let app = s.app;
    let action = s.req.post.str("do");
    if action == "search" {
        let p = &s.req.post;
        return Resp::json(200, &search(t, &files_of(t), &p.str("q"), p.str("case") == "1", p.str("word") == "1", p.str("regex") == "1", &p.str("include")));
    }
    let file = s.req.post.str("file");
    let Some(path) = editable(t, &file) else {
        return Resp::json(200, &json!({"ok": false, "error": "That file can't be edited."}));
    };
    let text = || s.req.post.str("content").replace("\r\n", "\n");
    let opened = |extra: serde_json::Value| {
        let meta = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if meta > MAX_EDIT as u64 {
            return json!({"ok": false, "error": "That file is too large to edit here."});
        }
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                let mut v = json!({"ok": true, "file": file, "content": content, "mtime": mtime(&path), "backups": backup_count(app, kind, &t.slug, &file)});
                if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
                    o.extend(e.clone());
                }
                v
            }
            Err(_) => json!({"ok": false, "error": "That file isn't text (UTF-8)."}),
        }
    };
    let out = match action.as_str() {
        "open" => opened(json!({})),
        // Checked as the owner types: the error and its line, so it can be fixed before saving.
        "check" => {
            let text = text();
            match if text.len() > MAX_EDIT { Ok(()) } else { validate(app, &path, &text, kind) } {
                Ok(()) => json!({"ok": true}),
                Err(e) => json!({"ok": false, "error": e, "line": error_line(&e)}),
            }
        }
        "save" => {
            let base = if s.req.post.str("force") == "1" { String::new() } else { s.req.post.str("mtime") };
            match save_file(s, kind, t, &file, &path, &text(), &base) {
                Ok(()) => json!({"ok": true, "mtime": mtime(&path), "backups": backup_count(app, kind, &t.slug, &file)}),
                Err(SaveError::Invalid(e, line)) => json!({"ok": false, "error": e, "line": line}),
                Err(SaveError::Reverted(problem)) => {
                    json!({"ok": false, "reverted": true, "mtime": mtime(&path), "error": format!("Your change was undone because {problem}. The file is back to how it was; your edit is still in the editor.")})
                }
                Err(SaveError::Conflict) => json!({"ok": false, "conflict": true, "error": "This file changed on the server since you opened it."}),
                Err(SaveError::Failed(e)) => json!({"ok": false, "error": e}),
            }
        }
        "undo" => match undo_file(s, kind, t, &file, &path, &s.req.post.str("mtime")) {
            None => json!({"ok": false, "error": "There is no earlier version to restore."}),
            Some(Err(SaveError::Conflict)) => json!({"ok": false, "conflict": true, "error": "This file changed on the server since you opened it."}),
            Some(Err(SaveError::Reverted(problem))) => {
                json!({"ok": false, "mtime": mtime(&path), "error": format!("The earlier version wasn't restored because {problem}. The file is as it was.")})
            }
            Some(Err(SaveError::Invalid(e, _) | SaveError::Failed(e))) => json!({"ok": false, "error": e}),
            Some(Ok(())) => opened(json!({"message": "Restored the version before your last save."})),
        },
        _ => json!({"ok": false, "error": "Unknown request."}),
    };
    Resp::json(200, &out)
}

pub fn screen(s: &Screen, kind: &str) -> Resp {
    let app = s.app;
    let cap = if kind == "theme" { "edit_themes" } else { "edit_plugins" };
    if !s.can("manage_options") || (!s.can(cap) && !s.can("manage_options")) {
        return die_forbidden(app);
    }
    let (title, screen_file) = if kind == "theme" { ("Theme File Editor", "theme-editor.php") } else { ("Plugin File Editor", "plugin-editor.php") };
    if app.cfg.disallow_file_mods || app.cfg.disallow_file_edit {
        return page(
            s,
            title,
            screen_file,
            &format!("<div class=\"wrap\"><h1>{title}</h1>{}</div>", notice("warning", "File editing is turned off on this site (<code>disallow_file_edit</code> in <code>rp-config.toml</code>).")),
        );
    }
    let all = targets(app, kind);
    if all.is_empty() {
        return page(s, title, screen_file, &format!("<div class=\"wrap\"><h1>{title}</h1><p>Nothing to edit.</p></div>"));
    }
    let want = s.req.param("slug");
    let default_slug = if kind == "theme" { crate::themes::active(app).map(|t| t.slug).unwrap_or_default() } else { String::new() };
    let t = all.iter().find(|t| t.slug == want).or_else(|| all.iter().find(|t| t.slug == default_slug)).unwrap_or(&all[0]);
    let ajax = s.req.header("x-rp-ajax") == "1";
    if s.req.is_post() {
        if !s.check(&nonce_action(kind, &t.slug)) {
            return if ajax { Resp::json(200, &serde_json::json!({"ok": false, "expired": true, "error": "Your session expired. Reload the page (copy your changes first)."})) } else { expired(app) };
        }
        if ajax {
            return api(s, kind, t);
        }
    }
    let files = files_of(t);
    let want_file = s.req.param("file");
    let file = if files.contains(&want_file) {
        want_file
    } else {
        files.iter().find(|f| *f == "style.css" || f.ends_with(&format!("{}.php", t.slug))).cloned().or_else(|| files.first().cloned()).unwrap_or_default()
    };
    // Without script (the plain text box), saving and undo post the form.
    let mut msg = String::new();
    let mut content_override: Option<String> = None;
    if s.req.is_post() && !file.is_empty() {
        let Some(path) = editable(t, &file) else {
            return page(s, title, screen_file, &notice("error", "That file can't be edited."));
        };
        match s.req.post.str("do").as_str() {
            "save" => {
                let text = s.req.post.str("content").replace("\r\n", "\n");
                match save_file(s, kind, t, &file, &path, &text, "") {
                    Ok(()) => msg = notice("success", "File saved. The previous version was kept — use “Undo last save” to go back."),
                    Err(SaveError::Invalid(e, _)) => {
                        msg = notice("error", &format!("<b>Not saved — there is an error:</b> {}", esc_html(&e)));
                        content_override = Some(text);
                    }
                    Err(SaveError::Reverted(problem)) => {
                        msg = notice("error", &format!("<b>Your change was undone</b> because {}. The file is back to how it was; your edit is still in the editor.", esc_html(&problem)));
                        content_override = Some(text);
                    }
                    Err(SaveError::Conflict) => {}
                    Err(SaveError::Failed(e)) => msg = notice("error", &esc_html(&e)),
                }
            }
            "undo" => match undo_file(s, kind, t, &file, &path, "") {
                Some(Ok(())) => msg = notice("success", "Restored the previous version."),
                Some(Err(SaveError::Reverted(problem))) => msg = notice("error", &format!("The earlier version wasn't restored because {}. The file is as it was.", esc_html(&problem))),
                Some(Err(SaveError::Invalid(e, _) | SaveError::Failed(e))) => msg = notice("error", &esc_html(&e)),
                Some(Err(SaveError::Conflict)) => {}
                None => msg = notice("warning", "There is no earlier version to restore."),
            },
            _ => {}
        }
    }
    let path = workspace::resolve(&t.base, &file).ok();
    let too_big = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.len() > MAX_EDIT as u64);
    let disk = if too_big { None } else { path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) };
    // Not UTF-8 (or unreadable): shown read-only and empty, never saved over.
    let not_text = !too_big && path.is_some() && disk.is_none();
    let disk = disk.unwrap_or_default();
    let dirty = content_override.as_ref().is_some_and(|c| *c != disk);
    let content = content_override.unwrap_or(disk);
    let screen_url = |slug: &str, f: &str| s.url(&format!("{screen_file}?slug={}&file={}", crate::util::url_encode(slug), crate::util::url_encode(f)));
    let picker: String = all.iter().map(|x| format!("<option value=\"{}\"{}>{}</option>", esc_attr(&x.slug), if x.slug == t.slug { " selected" } else { "" }, esc_html(&x.name))).collect();
    // A nested, collapsible file tree (folders are <details>, open along the current file's path).
    let tree = tree_html(&files, &file, &|f: &str| screen_url(&t.slug, f));
    let live = kind == "plugin" && app.plugins.is_active(&t.slug) || kind == "theme" && crate::themes::active(app).is_some_and(|a| a.slug == t.slug || a.template == t.slug);
    let config = serde_json::json!({
        "kind": kind,
        "slug": t.slug,
        "files": files,
        "file": file,
        "asked": files.contains(&s.req.param("file")),
        "dirty": dirty,
        "tooBig": too_big,
        "notText": not_text,
        "mtime": path.as_ref().map(|p| mtime(p)).unwrap_or_default(),
        "backups": backup_count(app, kind, &t.slug, &file),
        "nonce": s.nonce(&nonce_action(kind, &t.slug)),
        "base": s.url(&format!("{screen_file}?slug={}&file=", crate::util::url_encode(&t.slug))),
        "picker": s.url(&format!("{screen_file}?slug=")),
        "maxTabs": MAX_TABS,
    });
    let ver = asset_ver();
    let body = format!(
        r#"<link rel="stylesheet" href="{css}">
<div class="wrap rp-fe-wrap"><h1>{title}</h1><hr class="wp-header-end">{msg}
<form method="post" id="rp-ed-form">{nonce}<input type="hidden" name="slug" value="{slug}"><input type="hidden" name="file" value="{file_attr}"><input type="hidden" name="do" value="save" id="rp-ed-do">
<div class="rp-vs" id="rp-vs">
 <div class="rp-vs-bar">
  <button type="button" class="rp-vs-ib" id="rp-vs-toggle" aria-pressed="true" aria-controls="rp-vs-tree" title="Show or hide the side bar (Ctrl+B)"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg><span class="screen-reader-text">Side bar</span></button>
  <select aria-label="Select {kind} to edit" id="rp-ed-slug">{picker}</select>{live}
  <div class="rp-fe-tabs" id="rp-fe-tabs" role="tablist" aria-label="Open files"><span class="rp-vs-tab" title="{file_html}">{file_name}</span></div>
  <span class="rp-fe-actions"><button type="submit" class="button" id="rp-fe-undo" formnovalidate onclick="var d=document.getElementById('rp-ed-do');d.value=confirm('Restore the version before your last save?')?'undo':'save';return d.value==='undo'"{undo_hidden}>Undo last save</button><button class="button button-primary" id="rp-vs-save">Save</button><button type="button" class="rp-vs-ib" id="rp-fe-full" aria-pressed="false" title="Full screen" hidden><svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></svg><span class="screen-reader-text">Full screen</span></button><button type="button" class="rp-vs-ib" id="rp-fe-more" aria-haspopup="menu" title="More actions" hidden><svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/></svg><span class="screen-reader-text">More actions</span></button></span>
 </div>
 <div class="rp-vs-main">
  <aside class="rp-vs-tree" id="rp-vs-tree" aria-label="Side bar">
   <div class="rp-fe-views" role="tablist" aria-label="Side bar view" hidden><button type="button" role="tab" id="rp-fe-v-files" aria-selected="true" title="Files (Ctrl+Shift+E)">Files</button><button type="button" role="tab" id="rp-fe-v-search" aria-selected="false" title="Search in files (Ctrl+Shift+F)">Search</button></div>
   <div id="rp-fe-explorer" class="rp-fe-pane"><input type="search" id="rp-vs-filter" placeholder="Filter files" aria-label="Filter files"><nav>{tree}</nav></div>
   <div id="rp-fe-search" class="rp-fe-pane" hidden></div>
  </aside>
  <div class="rp-vs-resize" id="rp-vs-resize" role="separator" aria-orientation="vertical" aria-label="Resize side bar" tabindex="0"></div>
  <div class="rp-vs-ed" id="rp-fe-ed"><textarea name="content" id="rp-ed-content" spellcheck="false" aria-label="File contents"{readonly}>
{content}</textarea></div>
 </div>
 <div class="rp-fe-keybar" id="rp-fe-keybar" role="toolbar" aria-label="Coding keys" hidden></div>
 <div class="rp-vs-status"><span id="rp-vs-lang"></span><span id="rp-vs-pos">Ln 1, Col 1</span><span id="rp-vs-indent"></span><span class="sp"></span><span id="rp-vs-state">Saved</span><span class="rp-vs-hint" id="rp-vs-hint">Ctrl+S save · Ctrl+P open file · Ctrl+Shift+F search · F1 shortcuts</span></div>
</div></form></div>
<script type="application/json" id="rp-fe-config">{config}</script>
<script src="{js}" defer></script>"#,
        css = esc_attr(&format!("{}?ver={ver}", s.url("css/file-editor.css"))),
        js = esc_attr(&format!("{}?ver={ver}", s.url("js/file-editor.js"))),
        nonce = s.nonce_field(&nonce_action(kind, &t.slug)),
        slug = esc_attr(&t.slug),
        file_attr = esc_attr(&file),
        file_html = esc_attr(&format!("{}/{}", t.slug, file)),
        file_name = esc_html(file.rsplit('/').next().unwrap_or(&file)),
        content = esc_html(&content),
        readonly = if too_big || not_text { " readonly" } else { "" },
        live = if live { "<span class=\"rp-vs-live\" title=\"After saving, the site is checked; if it breaks, your change is undone automatically.\">Live</span>" } else { "" },
        undo_hidden = if backup_count(app, kind, &t.slug, &file) > 0 { "" } else { " hidden" },
        // JSON inside <script>: every "<" escaped, so nothing in a file can close it early.
        config = config.to_string().replace('<', "\\u003c"),
    );
    page(s, title, screen_file, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn target(files: &[(&str, &str)]) -> (Target, Vec<String>) {
        let dir = std::env::temp_dir().join(format!("rp-fe-{}", crate::util::random_token(8)));
        for (f, t) in files {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), t).unwrap();
        }
        let t = Target { base: dir, slug: "zz".into(), name: "zz".into(), only: None };
        let list = files_of(&t);
        (t, list)
    }

    #[test]
    fn search_finds_like_vs_code() {
        let long = format!("{}needle{}", "x".repeat(500), "y".repeat(500));
        let (t, files) = target(&[("a.php", "<?php\nadd_action('init', 'Needle');\n// needles\n"), ("css/s.css", "/* 😀 needle */\n"), ("long.js", &long)]);
        let r = search(&t, &files, "needle", false, false, false, "");
        assert_eq!(r["total"], 4, "{r}");
        let r = search(&t, &files, "needle", true, true, false, "");
        assert_eq!(r["total"], 1, "case and whole word: {r}");
        // Columns in UTF-16 units: the emoji counts as two.
        let r = search(&t, &files, "needle", false, false, false, ".css");
        let m = &r["files"][0]["matches"][0];
        assert_eq!((m["line"].as_u64(), m["ch"].as_u64(), m["len"].as_u64()), (Some(0), Some(6), Some(6)), "{r}");
        // A long line comes back as a window around the match.
        let r = search(&t, &files, "needle", false, false, false, "long");
        let m = &r["files"][0]["matches"][0];
        let text = m["text"].as_str().unwrap();
        assert!(text.len() <= 300 && m["prefix"] == true && &text[m["at"].as_u64().unwrap() as usize..][..6] == "needle", "{m}");
        assert_eq!(m["ch"], 500);
        let r = search(&t, &files, "add_\\w+\\(", false, false, true, "");
        assert_eq!(r["total"], 1, "{r}");
        let r = search(&t, &files, "(unclosed", false, false, true, "");
        assert_eq!(r["ok"], false);
        // A pattern that backtracks forever elsewhere finishes at once here.
        let (t2, f2) = target(&[("x.txt", &format!("{}b", "a".repeat(200_000)))]);
        let start = std::time::Instant::now();
        let r = search(&t2, &f2, "(a+)+$", false, false, true, "");
        assert!(start.elapsed() < std::time::Duration::from_secs(2) && r["ok"] == true, "{r}");
        // Empty matches are skipped, not looped on.
        let r = search(&t2, &f2, "x*", false, false, true, "");
        assert_eq!(r["total"], 0);
        let _ = std::fs::remove_dir_all(&t.base);
        let _ = std::fs::remove_dir_all(&t2.base);
    }

    fn post(app: &crate::app::App, path: &str, body: &str, ajax: bool) -> crate::http::Resp {
        let mut h = std::collections::HashMap::new();
        h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
        h.insert("sec-fetch-site".to_string(), "same-origin".to_string());
        h.insert("host".to_string(), "localhost".to_string());
        if ajax {
            h.insert("x-rp-ajax".to_string(), "1".to_string());
        }
        crate::admin::handle(app, &crate::http::Req::new("POST", path, h, body.as_bytes().to_vec(), "127.0.0.1"))
    }

    /// The editor's requests: only the plugin's own files, only with its nonce, only for
    /// administrators; a save over a newer file is refused; file text can't break the page.
    #[test]
    fn editor_requests_stay_inside_the_plugin() {
        let app = crate::testsite::site("file-editor");
        let dir = app.cfg.plugins_dir().join("zz-fe");
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(dir.join("plugin.json"), r#"{"name":"FE","version":"1.0.0","runtime":"js","entry":"plugin.js","permissions":[]}"#).unwrap();
        std::fs::write(dir.join("plugin.js"), "// </script><script>alert(1)</script>\nconst a = 1;\n").unwrap();
        std::fs::write(dir.join("lib/util.js"), "export const needle = 2;\n").unwrap();
        let admin = crate::testsite::user(&app, "fe-admin", "administrator");
        crate::app::set_current_user(admin);
        let n = app.create_nonce("edit-plugin_zz-fe", admin, &crate::app::session_token());
        let url = "/rp-admin/plugin-editor.php?slug=zz-fe";
        let call = |body: String| -> Value { serde_json::from_slice(&post(&app, url, &body, true).body).unwrap() };
        let enc = crate::util::url_encode;

        // The page carries the file once, escaped in the text box (not again in the JSON).
        let page = crate::admin::handle(&app, &crate::http::Req::new("GET", "/rp-admin/plugin-editor.php?slug=zz-fe&file=plugin.js", Default::default(), Vec::new(), "127.0.0.1"));
        let html = String::from_utf8_lossy(&page.body);
        assert!(html.contains("rp-fe-config") && !html.contains("<script>alert(1)") && html.matches("&lt;/script&gt;&lt;script&gt;alert(1)").count() == 1, "page");

        let j = call(format!("_wpnonce={n}&do=open&file=lib%2Futil.js"));
        assert_eq!(j["content"], "export const needle = 2;\n", "{j}");
        let mtime = j["mtime"].as_str().unwrap().to_string();
        for bad in ["../../rp-config.toml", "/etc/passwd", "lib/../plugin.json/../../x", "nope.js"] {
            let j = call(format!("_wpnonce={n}&do=open&file={}", enc(bad)));
            assert_eq!(j["ok"], false, "{bad}: {j}");
        }
        let j = call("_wpnonce=bad&do=open&file=plugin.js".to_string());
        assert!(j["ok"] == false && j["expired"] == true, "{j}");
        // Another plugin's nonce doesn't open this one.
        let other = app.create_nonce("edit-plugin_other", admin, &crate::app::session_token());
        assert_eq!(call(format!("_wpnonce={other}&do=open&file=plugin.js"))["ok"], false);

        let j = call(format!("_wpnonce={n}&do=save&file=lib%2Futil.js&mtime={mtime}&content={}", enc("export const needle = 3;\n")));
        assert_eq!(j["ok"], true, "{j}");
        assert_eq!(std::fs::read_to_string(dir.join("lib/util.js")).unwrap(), "export const needle = 3;\n");
        // Saved again from the old copy: refused, then allowed when forced.
        let j = call(format!("_wpnonce={n}&do=save&file=lib%2Futil.js&mtime={mtime}&content=x"));
        assert!(j["ok"] == false && j["conflict"] == true, "{j}");
        let j = call(format!("_wpnonce={n}&do=save&file=lib%2Futil.js&mtime={mtime}&force=1&content={}", enc("export const needle = 4;\n")));
        assert_eq!(j["ok"], true, "{j}");
        // Undo checks the file wasn't changed meanwhile, like a save.
        let j = call(format!("_wpnonce={n}&do=undo&file=lib%2Futil.js&mtime={mtime}"));
        assert!(j["ok"] == false && j["conflict"] == true, "{j}");
        let j = call(format!("_wpnonce={n}&do=undo&file=lib%2Futil.js"));
        assert!(j["ok"] == true && j["content"] == "export const needle = 3;\n", "{j}");
        let j = call(format!("_wpnonce={n}&do=search&q=needle"));
        assert!(j["total"] == 1 && j["files"][0]["file"] == "lib/util.js", "{j}");
        // Hidden files and the theme's built CSS aren't the editor's, even named directly.
        std::fs::write(dir.join(".secret.js"), "x").unwrap();
        assert_eq!(call(format!("_wpnonce={n}&do=open&file=.secret.js"))["ok"], false);
        // A file that isn't UTF-8 isn't opened, and a save doesn't replace it.
        std::fs::write(dir.join("lib/latin1.js"), b"// caf\xe9\n").unwrap();
        assert_eq!(call(format!("_wpnonce={n}&do=open&file=lib%2Flatin1.js"))["ok"], false);
        let j = call(format!("_wpnonce={n}&do=save&file=lib%2Flatin1.js&content=x"));
        assert_eq!(j["ok"], false, "{j}");
        assert_eq!(std::fs::read(dir.join("lib/latin1.js")).unwrap(), b"// caf\xe9\n");
        // Search says which files it skipped as too large.
        std::fs::write(dir.join("big.js"), format!("// needle\n{}", "a".repeat(1 << 20))).unwrap();
        let j = call(format!("_wpnonce={n}&do=search&q=needle"));
        assert!(j["total"] == 1 && j["skipped"] == 1, "{j}");
        // JSON is checked before it is written.
        std::fs::write(dir.join("data.json"), "{}").unwrap();
        let j = call(format!("_wpnonce={n}&do=save&file=data.json&content={}", enc("{\"a\":")));
        assert_eq!(j["ok"], false, "{j}");
        assert_eq!(std::fs::read_to_string(dir.join("data.json")).unwrap(), "{}");

        // Not for other roles.
        let editor = crate::testsite::user(&app, "fe-editor", "editor");
        crate::app::set_current_user(editor);
        let n2 = app.create_nonce("edit-plugin_zz-fe", editor, &crate::app::session_token());
        let r = post(&app, url, &format!("_wpnonce={n2}&do=open&file=plugin.js"), true);
        assert!(!String::from_utf8_lossy(&r.body).contains("const a"), "editor read the file");
        crate::app::set_current_user(0);
    }

    /// Each file has its own backups: `lib/x.js` and `lib__x.js` never share them.
    #[test]
    fn backup_names_never_collide() {
        let names = ["lib/x.js", "lib__x.js", "lib%2Fx.js", "lib%5F%5Fx.js", "a/b/c.php", "a__b/c.php", "a/b__c.php", "x_y.js"];
        let mapped: std::collections::HashSet<String> = names.iter().map(|n| backup_name(n)).collect();
        assert_eq!(mapped.len(), names.len(), "{mapped:?}");
        assert_eq!(backup_name("lib/x.js"), "lib__x.js", "existing backups keep their names");
        assert!(mapped.iter().all(|m| !m.contains('/')));
    }

    #[test]
    fn script_and_words_are_ready() {
        assert!(script().contains("CodeMirror") && script().contains("rp-fe-config") && script().contains("selectNextOccurrence"));
        assert!(styles().contains(".rp-fe-tab"));
        assert!(php_words().iter().any(|w| w == "add_action") && php_words().iter().any(|w| w == "get_option"));
        assert!(script().contains("window.rpFeWords=[") && script().contains("\"add_action\""));
        // Served compressed once, as the browser asks; plain when it can't take either.
        let enc = |r: &Resp| r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-encoding")).map(|(_, v)| v.clone());
        let br = script_resp("gzip, deflate, br");
        assert!(enc(&br).as_deref() == Some("br") && br.body.len() < script().len() / 3);
        assert_eq!(enc(&script_resp("gzip")).as_deref(), Some("gzip"));
        let plain = script_resp("");
        assert!(enc(&plain).is_none() && plain.body == script().as_bytes());
        assert_eq!(enc(&styles_resp("br;q=0, gzip")).as_deref(), Some("gzip"));
    }
}
