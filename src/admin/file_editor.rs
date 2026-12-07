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

pub const CM_JS: &str = include_str!("vendor/codemirror.bundle.js");
pub const CM_CSS: &str = include_str!("vendor/codemirror.bundle.css");
const KEEP_BACKUPS: usize = 10;

fn backups_dir(app: &crate::app::App, kind: &str, slug: &str, rel: &str) -> PathBuf {
    crate::ai::ai_dir(app).join("backups").join(kind).join(slug).join(rel.replace('/', "__"))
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
    let files = files_of(t);
    let want_file = s.req.param("file");
    let file = if files.contains(&want_file) {
        want_file
    } else {
        files.iter().find(|f| *f == "style.css" || f.ends_with(&format!("{}.php", t.slug))).cloned().or_else(|| files.first().cloned()).unwrap_or_default()
    };
    let mut msg = String::new();
    let mut content_override: Option<String> = None;
    if s.req.is_post() && !file.is_empty() {
        if !s.check(&format!("edit-{kind}_{}_{file}", t.slug)) {
            return expired(app);
        }
        let path = match workspace::resolve(&t.base, &file) {
            Ok(p) if p.is_file() && workspace::is_text_path(&p) => p,
            _ => return page(s, title, screen_file, &notice("error", "That file can't be edited.")),
        };
        // Checked as the owner types: the error and its line, so it can be fixed before saving.
        if s.req.post.str("do") == "check" {
            let text = s.req.post.str("content").replace("\r\n", "\n");
            let r = if text.len() > 2_000_000 { Ok(()) } else { validate(app, &path, &text, kind) };
            return Resp::json(
                200,
                &match r {
                    Ok(()) => serde_json::json!({"ok": true}),
                    Err(e) => serde_json::json!({"ok": false, "error": e, "line": error_line(&e)}),
                },
            );
        }
        let bdir = backups_dir(app, kind, &t.slug, &file);
        match s.req.post.str("do").as_str() {
            "save" => {
                let text = s.req.post.str("content").replace("\r\n", "\n");
                if text.len() > 2_000_000 {
                    msg = notice("error", "That file is too large to edit here.");
                } else if let Err(e) = validate(app, &path, &text, kind) {
                    msg = notice("error", &format!("<b>Not saved — there is an error:</b> {}", esc_html(&e)));
                    content_override = Some(text);
                } else {
                    let old = std::fs::read(&path).unwrap_or_default();
                    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S%3f").to_string();
                    let _ = std::fs::create_dir_all(&bdir);
                    let _ = std::fs::write(bdir.join(&stamp), &old);
                    let mut olds: Vec<PathBuf> = std::fs::read_dir(&bdir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
                    olds.sort();
                    while olds.len() > KEEP_BACKUPS {
                        let _ = std::fs::remove_file(olds.remove(0));
                    }
                    let was_active = kind == "plugin" && app.plugins.is_active(&t.slug);
                    match crate::ai::write_atomic(&path, text.as_bytes()) {
                        Err(e) => msg = notice("error", &esc_html(&e)),
                        Ok(()) => match safety_check(app, kind, &t.slug) {
                            Ok(()) => {
                                crate::ai::audit(app, serde_json::json!({"event": "file_edited", "kind": kind, "slug": t.slug, "file": file, "user": s.uid}));
                                // Cached pages show the old file's name (and the old template).
                                crate::pagecache::content_changed_by(&format!("{kind} file {file} edited"));
                                msg = notice("success", "File saved. The previous version was kept — use “Undo last save” to go back.");
                            }
                            Err(problem) => {
                                let _ = std::fs::write(&path, &old);
                                let _ = std::fs::remove_file(bdir.join(&stamp));
                                // Bring the plugin back the way it was before the save.
                                if was_active && !app.plugins.is_active(&t.slug) {
                                    // As it was, approved before.
                                    let _ = app.plugins.activate_consented(app, &t.slug);
                                } else {
                                    let _ = safety_check(app, kind, &t.slug);
                                }
                                crate::ai::audit(app, serde_json::json!({"event": "file_edit_reverted", "kind": kind, "slug": t.slug, "file": file, "user": s.uid, "reason": problem}));
                                msg = notice("error", &format!("<b>Your change was undone</b> because {}. The file is back to how it was; your edit is still in the editor.", esc_html(&problem)));
                                content_override = Some(text);
                            }
                        },
                    }
                }
            }
            "undo" => {
                let mut olds: Vec<PathBuf> = std::fs::read_dir(&bdir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
                olds.sort();
                match olds.pop() {
                    Some(last) => {
                        let data = std::fs::read(&last).unwrap_or_default();
                        if crate::ai::write_atomic(&path, &data).is_ok() {
                            let _ = std::fs::remove_file(&last);
                            let _ = safety_check(app, kind, &t.slug);
                            crate::ai::audit(app, serde_json::json!({"event": "file_edit_undone", "kind": kind, "slug": t.slug, "file": file, "user": s.uid}));
                            crate::pagecache::content_changed_by(&format!("{kind} file {file} restored"));
                            msg = notice("success", "Restored the previous version.");
                        }
                    }
                    None => msg = notice("warning", "There is no earlier version to restore."),
                }
            }
            _ => {}
        }
    }
    let content = content_override.unwrap_or_else(|| workspace::resolve(&t.base, &file).ok().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default());
    let backups = std::fs::read_dir(backups_dir(app, kind, &t.slug, &file)).map(|r| r.count()).unwrap_or(0);
    let ext = Path::new(&file).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mode = match ext.as_str() {
        "php" => "application/x-httpd-php",
        "html" | "htm" => {
            if kind == "theme" {
                "jinja2"
            } else {
                "htmlmixed"
            }
        }
        "css" | "scss" => "css",
        "js" | "mjs" => "javascript",
        "json" => "application/json",
        "py" => "python",
        "md" => "markdown",
        "xml" | "svg" => "xml",
        _ => "text/plain",
    };
    let screen_url = |slug: &str, f: &str| s.url(&format!("{screen_file}?slug={}&file={}", crate::util::url_encode(slug), crate::util::url_encode(f)));
    let picker: String = all.iter().map(|x| format!("<option value=\"{}\"{}>{}</option>", esc_attr(&x.slug), if x.slug == t.slug { " selected" } else { "" }, esc_html(&x.name))).collect();
    // A nested, collapsible file tree (folders are <details>, open along the current file's path).
    let tree = tree_html(&files, &file, &|f: &str| screen_url(&t.slug, f));
    let active_note = if kind == "plugin" && app.plugins.is_active(&t.slug) || kind == "theme" && crate::themes::active(app).is_some_and(|a| a.slug == t.slug || a.template == t.slug) {
        "<span class=\"rp-vs-live\" title=\"After saving, the site is checked; if it breaks, your change is undone automatically.\">Live</span>"
    } else {
        ""
    };
    let lang = match ext.as_str() {
        "php" => "PHP",
        "html" | "htm" => {
            if kind == "theme" {
                "Jinja HTML"
            } else {
                "HTML"
            }
        }
        "css" => "CSS",
        "scss" => "SCSS",
        "js" | "mjs" => "JavaScript",
        "json" => "JSON",
        "py" => "Python",
        "md" => "Markdown",
        "xml" => "XML",
        "svg" => "SVG",
        "rs" => "Rust",
        "toml" => "TOML",
        _ => "Plain text",
    };
    let body = format!(
        r#"<style>{cm_css}
.rp-vs{{--tree-w:260px;display:flex;flex-direction:column;height:calc(100vh - 150px);min-height:440px;border:1px solid #2b2f36;border-radius:8px;overflow:hidden;background:#1e1f24;color:#c9ccd3;position:relative}}
.rp-vs-bar{{display:flex;align-items:center;gap:6px;padding:6px 8px;background:#25272d;border-bottom:1px solid #2b2f36;flex-wrap:wrap}}
.rp-vs-bar .button{{min-height:28px;line-height:26px}}
.rp-vs-ib{{display:inline-flex;align-items:center;justify-content:center;width:32px;height:30px;border:0;border-radius:6px;background:transparent;color:#c9ccd3;cursor:pointer}}.rp-vs-ib:hover,.rp-vs-ib[aria-pressed=true]{{background:#33363e;color:#fff}}.rp-vs-ib:focus-visible{{outline:2px solid #4f9cf0}}
.rp-vs-bar select{{background:#1e1f24;color:#e6e8ec;border:1px solid #3a3e47;border-radius:6px;min-height:30px;max-width:220px}}
.rp-vs-tab{{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border-radius:6px 6px 0 0;background:#1e1f24;color:#fff;font:12px/1.6 ui-monospace,SFMono-Regular,Menlo,monospace;max-width:40vw;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.rp-vs-dot{{width:8px;height:8px;border-radius:50%;background:#e2b340;display:none}}.rp-vs.dirty .rp-vs-dot{{display:inline-block}}
.rp-vs-live{{font-size:11px;padding:1px 7px;border-radius:999px;background:#12391f;color:#7ee2a0;border:1px solid #1f6b3a}}
.rp-vs-sp{{flex:1}}
.rp-vs-main{{flex:1;display:grid;grid-template-columns:var(--tree-w) 4px minmax(0,1fr);grid-template-rows:minmax(0,1fr);min-height:0}}
.rp-vs.notree .rp-vs-main{{grid-template-columns:0 0 minmax(0,1fr)}}.rp-vs.notree .rp-vs-tree,.rp-vs.notree .rp-vs-resize{{display:none}}
.rp-vs-tree{{background:#202227;border-right:1px solid #2b2f36;display:flex;flex-direction:column;min-width:0;min-height:0}}
.rp-vs-tree input{{margin:8px;background:#16171b;color:#e6e8ec;border:1px solid #3a3e47;border-radius:6px;padding:5px 8px;font-size:12px}}
.rp-vs-tree nav{{overflow:auto;padding:0 4px 12px;flex:1}}
.rp-vs-tree ul{{list-style:none;margin:0;padding:0 0 0 10px}}.rp-vs-tree nav>ul{{padding-left:0}}
.rp-vs-tree summary{{cursor:pointer;padding:3px 6px;border-radius:4px;font-size:12px;color:#9aa0ab;list-style:none;display:flex;gap:6px;align-items:center;white-space:nowrap}}
.rp-vs-tree summary::-webkit-details-marker{{display:none}}.rp-vs-tree summary::before{{content:'›';display:inline-block;width:10px;transition:transform .12s}}.rp-vs-tree details[open]>summary::before{{transform:rotate(90deg)}}
.rp-vs-tree summary:hover,.rp-vs-tree a:hover{{background:#2a2d34;color:#fff}}
.rp-vs-tree a{{display:flex;gap:6px;align-items:center;padding:3px 6px;border-radius:4px;color:#c9ccd3;text-decoration:none;font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}
.rp-vs-tree a.cur{{background:#2f4a6d;color:#fff}}
.rp-vs-tree .ft{{flex:none;font:600 9px/14px ui-monospace,monospace;width:26px;text-align:center;border-radius:3px;background:#30333a;color:#aab}}
.ft.php{{color:#a5b4fc}}.ft.js{{color:#fde047}}.ft.css{{color:#7dd3fc}}.ft.html{{color:#fb923c}}.ft.json{{color:#fbbf24}}.ft.md{{color:#93c5fd}}.ft.py{{color:#86efac}}.ft.rs{{color:#fca5a5}}.ft.svg{{color:#f0abfc}}
.rp-vs-resize{{cursor:col-resize;background:transparent}}.rp-vs-resize:hover,.rp-vs-resize.drag{{background:#4f9cf0}}
/* The editor fills its pane and scrolls inside it (it must not grow with the file). */
/* Scrollbars blend into the dark panes; the thumb stays clearly visible. */
.rp-vs .CodeMirror-vscrollbar,.rp-vs .CodeMirror-hscrollbar,.rp-vs-tree nav,.rp-vs-ed textarea{{scrollbar-color:#5c6370 transparent;scrollbar-width:thin}}
.rp-vs ::-webkit-scrollbar{{width:12px;height:12px;background:transparent}}
.rp-vs ::-webkit-scrollbar-track{{background:transparent}}
.rp-vs ::-webkit-scrollbar-thumb{{background:#5c6370;border-radius:8px;border:3px solid transparent;background-clip:padding-box}}
.rp-vs ::-webkit-scrollbar-thumb:hover{{background-color:#8b93a1}}
.rp-vs ::-webkit-scrollbar-corner,.rp-vs .CodeMirror-scrollbar-filler,.rp-vs .CodeMirror-gutter-filler{{background:#1e1f24}}
.rp-vs-ed{{min-width:0;min-height:0;position:relative}}
.rp-vs-ed .CodeMirror{{position:absolute;inset:0;height:auto;font:13px/1.55 ui-monospace,SFMono-Regular,Menlo,monospace}}
.rp-vs-ed textarea{{position:absolute;inset:0;box-sizing:border-box;width:100%;height:100%;resize:none;border:0;background:#1e1f24;color:#e6e8ec;font:13px/1.5 ui-monospace,monospace;padding:10px}}
.rp-err-line{{background:rgba(239,68,68,.22)!important}}
.rp-vs.haserr .rp-vs-status{{background:#8b1d1d}}#rp-vs-state{{max-width:60vw;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.rp-vs-status{{display:flex;gap:14px;align-items:center;padding:3px 10px;background:#2f4a6d;color:#e8eefb;font-size:11.5px;flex-wrap:wrap}}.rp-vs-status .sp{{flex:1}}
@media(max-width:900px){{
 .rp-vs{{height:calc(100dvh - 160px)}}
 .rp-vs-main,.rp-vs.notree .rp-vs-main{{grid-template-columns:minmax(0,1fr)}}.rp-vs-resize{{display:none!important}}
 .rp-vs-tree{{position:absolute;z-index:5;top:44px;bottom:24px;left:0;width:min(82vw,320px);box-shadow:6px 0 24px rgba(0,0,0,.5);transform:translateX(-105%);transition:transform .18s}}
 .rp-vs.drawer .rp-vs-tree{{transform:none;display:flex}}.rp-vs.notree .rp-vs-tree{{display:flex}}
 .rp-vs-tree a,.rp-vs-tree summary{{padding:8px 8px;font-size:14px}}
 .rp-vs-bar select{{max-width:46vw}}.rp-vs-hint{{display:none}}
}}
@media (prefers-reduced-motion:reduce){{.rp-vs-tree{{transition:none}}}}</style>
<div class="wrap"><h1>{title}</h1><hr class="wp-header-end">{msg}
<form method="post" id="rp-ed-form">{nonce}<input type="hidden" name="slug" value="{slug}"><input type="hidden" name="file" value="{file_attr}"><input type="hidden" name="do" value="save" id="rp-ed-do">
<div class="rp-vs" id="rp-vs">
 <div class="rp-vs-bar">
  <button type="button" class="rp-vs-ib" id="rp-vs-toggle" aria-pressed="true" aria-controls="rp-vs-tree" title="Show or hide files (Ctrl+B)"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg><span class="screen-reader-text">Files</span></button>
  <select aria-label="Select {kind} to edit" id="rp-ed-slug">{picker}</select>
  <span class="rp-vs-tab" title="{file_html}"><span class="rp-vs-dot" aria-hidden="true"></span>{file_name}</span>{active_note}
  <span class="rp-vs-sp"></span>
  {undo}<button class="button button-primary" id="rp-vs-save">Save</button>
 </div>
 <div class="rp-vs-main">
  <aside class="rp-vs-tree" id="rp-vs-tree" aria-label="Files"><input type="search" id="rp-vs-filter" placeholder="Filter files" aria-label="Filter files"><nav>{tree}</nav></aside>
  <div class="rp-vs-resize" id="rp-vs-resize" role="separator" aria-orientation="vertical" aria-label="Resize file list" tabindex="0"></div>
  <div class="rp-vs-ed"><textarea name="content" id="rp-ed-content" spellcheck="false">{content}</textarea></div>
 </div>
 <div class="rp-vs-status"><span>{lang}</span><span id="rp-vs-pos">Ln 1, Col 1</span><span>{indent_label}</span><span class="sp"></span><span id="rp-vs-state">Saved</span><span class="rp-vs-hint">Ctrl+S save · Ctrl+B files</span></div>
</div></form></div>
<script>{cm_js}</script>
<script>(function(){{
var vs=document.getElementById('rp-vs'),form=document.getElementById('rp-ed-form'),ta=document.getElementById('rp-ed-content'),tog=document.getElementById('rp-vs-toggle'),state=document.getElementById('rp-vs-state');
var mobile=function(){{return window.matchMedia('(max-width:900px)').matches;}};
var store={{get:function(k){{try{{return localStorage.getItem(k);}}catch(_){{return null;}}}},set:function(k,v){{try{{localStorage.setItem(k,v);}}catch(_){{}}}}}};
var w=parseInt(store.get('rp-vs-tree-w')||'',10);if(w>=160&&w<=600)vs.style.setProperty('--tree-w',w+'px');
function setTree(open){{if(mobile()){{vs.classList.toggle('drawer',open);}}else{{vs.classList.toggle('notree',!open);store.set('rp-vs-tree',open?'1':'0');}}tog.setAttribute('aria-pressed',String(open));if(cm)setTimeout(function(){{cm.refresh();}},200);}}
function treeOpen(){{return mobile()?vs.classList.contains('drawer'):!vs.classList.contains('notree');}}
if(!mobile()&&store.get('rp-vs-tree')==='0')setTree(false);if(mobile())tog.setAttribute('aria-pressed','false');
tog.addEventListener('click',function(){{setTree(!treeOpen());}});
// Resize the file list by dragging (or arrow keys on the handle).
var rz=document.getElementById('rp-vs-resize');
rz.addEventListener('pointerdown',function(e){{e.preventDefault();rz.classList.add('drag');var x0=e.clientX,w0=document.getElementById('rp-vs-tree').offsetWidth;
 function mv(ev){{var nw=Math.max(160,Math.min(600,w0+ev.clientX-x0));vs.style.setProperty('--tree-w',nw+'px');}}
 function up(){{rz.classList.remove('drag');document.removeEventListener('pointermove',mv);document.removeEventListener('pointerup',up);store.set('rp-vs-tree-w',String(document.getElementById('rp-vs-tree').offsetWidth));if(cm)cm.refresh();}}
 document.addEventListener('pointermove',mv);document.addEventListener('pointerup',up);}});
rz.addEventListener('keydown',function(e){{if(e.key!=='ArrowLeft'&&e.key!=='ArrowRight')return;var cur=document.getElementById('rp-vs-tree').offsetWidth+(e.key==='ArrowRight'?20:-20);cur=Math.max(160,Math.min(600,cur));vs.style.setProperty('--tree-w',cur+'px');store.set('rp-vs-tree-w',String(cur));}});
// Filter: show matching files and open their folders.
document.getElementById('rp-vs-filter').addEventListener('input',function(){{var q=this.value.trim().toLowerCase();
 vs.querySelectorAll('.rp-vs-tree li.f').forEach(function(li){{li.hidden=q&&li.dataset.path.toLowerCase().indexOf(q)<0;}});
 vs.querySelectorAll('.rp-vs-tree details').forEach(function(d){{var any=d.querySelector('li.f:not([hidden])');d.parentElement.hidden=q&&!any;if(q&&any)d.open=true;}});}});
document.getElementById('rp-ed-slug').addEventListener('change',function(){{location.href={picker_url}+encodeURIComponent(this.value);}});
var dirty=false,bad=null,errLine=null,checkT=null,checkN=0,saveBtn=document.getElementById('rp-vs-save');
function mark(d){{dirty=d;vs.classList.toggle('dirty',d);if(!bad)state.textContent=d?'Unsaved changes':'Saved';if(d)queueCheck();}}
// Syntax is checked shortly after each change (the same check the save runs): the error shows in
// the status bar with its line marked, and Save waits until it's fixed.
function showError(e,line){{bad=e;state.textContent=e?('Error'+(line?' on line '+line:'')+': '+e):(dirty?'Unsaved changes':'Saved');state.title=e||'';vs.classList.toggle('haserr',!!e);saveBtn.disabled=!!e;
 if(cm){{if(errLine!==null)cm.removeLineClass(errLine,'background','rp-err-line');errLine=null;if(e&&line&&line<=cm.lineCount()){{errLine=line-1;cm.addLineClass(errLine,'background','rp-err-line');}}}}}}
function queueCheck(){{clearTimeout(checkT);checkT=setTimeout(runCheck,700);}}
function runCheck(){{var n=++checkN;var fd=new FormData(form);fd.set('do','check');fd.set('content',cm?cm.getValue():ta.value);
 fetch(location.href,{{method:'POST',body:fd,credentials:'same-origin',headers:{{'X-RP-Ajax':'1'}}}}).then(function(r){{return r.json();}}).then(function(j){{if(n!==checkN)return;showError(j.ok?null:j.error,j.line);}}).catch(function(){{}});}}
function save(){{if(bad){{state.textContent='Fix the error first: '+bad;if(cm&&errLine!==null){{cm.setCursor(errLine,0);cm.focus();}}return;}}if(cm)cm.save();dirty=false;form.submit();}}
var cm=null;
if(window.CodeMirror){{cm=CodeMirror.fromTextArea(ta,{{mode:{mode},theme:'material-darker',lineNumbers:true,indentUnit:{indent},indentWithTabs:{tabs},lineWrapping:false,matchBrackets:true,extraKeys:{{'Ctrl-S':save,'Cmd-S':save,'Ctrl-B':function(){{setTree(!treeOpen());}},'Cmd-B':function(){{setTree(!treeOpen());}}}}}});
 cm.on('change',function(){{mark(true);}});cm.on('cursorActivity',function(){{var c=cm.getCursor();document.getElementById('rp-vs-pos').textContent='Ln '+(c.line+1)+', Col '+(c.ch+1);}});}}
else ta.addEventListener('input',function(){{mark(true);}});
document.addEventListener('keydown',function(e){{var k=e.key&&e.key.toLowerCase();if((e.ctrlKey||e.metaKey)&&k==='s'){{e.preventDefault();save();}}else if((e.ctrlKey||e.metaKey)&&k==='b'){{e.preventDefault();setTree(!treeOpen());}}else if(e.key==='Escape'&&mobile()&&treeOpen())setTree(false);}});
form.addEventListener('submit',function(){{if(cm)cm.save();dirty=false;}});
vs.querySelectorAll('.rp-vs-tree a').forEach(function(a){{a.addEventListener('click',function(e){{if(dirty&&!confirm('You have unsaved changes. Leave this file?'))e.preventDefault();else dirty=false;}});}});
window.addEventListener('beforeunload',function(e){{if(dirty){{e.preventDefault();e.returnValue='';}}}});
var cur=vs.querySelector('.rp-vs-tree a.cur');if(cur)cur.scrollIntoView({{block:'center'}});
}})();</script>"#,
        cm_css = CM_CSS,
        cm_js = CM_JS.replace("</script", "<\\/script"),
        nonce = s.nonce_field(&format!("edit-{kind}_{}_{file}", t.slug)),
        slug = esc_attr(&t.slug),
        file_attr = esc_attr(&file),
        file_html = esc_attr(&format!("{}/{}", t.slug, file)),
        file_name = esc_html(file.rsplit('/').next().unwrap_or(&file)),
        content = esc_html(&content),
        undo = if backups > 0 {
            format!("<button class=\"button\" type=\"submit\" onclick=\"document.getElementById('rp-ed-do').value='undo';return confirm('Restore the version before your last save?')\">Undo last save</button>")
        } else {
            String::new()
        },
        picker_url = serde_json::to_string(&format!("{}?slug=", s.url(screen_file))).unwrap_or_default().replace("</", "<\\/"),
        mode = serde_json::to_string(mode).unwrap_or_default(),
        indent = if ext == "php" { 4 } else { 2 },
        indent_label = if content.contains("\n\t") { "Tabs".to_string() } else { format!("Spaces: {}", if ext == "php" { 4 } else { 2 }) },
        tabs = if content.contains("\n\t") { "true" } else { "false" },
    );
    page(s, title, screen_file, &body)
}
