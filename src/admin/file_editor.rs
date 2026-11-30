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
        let out = std::process::Command::new(bin).args(args).arg(&tmp).output();
        let _ = std::fs::remove_file(&tmp);
        match out {
            Ok(o) if !o.status.success() => {
                let msg = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                Err(msg.replace(&tmp.to_string_lossy().to_string(), &path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()).lines().filter(|l| !l.trim().is_empty() && !l.contains("Errors parsing")).take(4).collect::<Vec<_>>().join(" "))
            }
            _ => Ok(()), // checker missing: don't block
        }
    };
    match ext.as_str() {
        "php" => tmp_check(&["-l"], &crate::plugins::process::php(), ".php"),
        "js" | "mjs" => tmp_check(&["--check"], "node", ".js"),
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
            .map(|p| if p.dir == pdir { Target { base: pdir.clone(), slug: p.slug.clone(), name: p.manifest.name.clone(), only: Some(format!("{}.php", p.slug)) } } else { Target { base: p.dir.clone(), slug: p.slug.clone(), name: p.manifest.name.clone(), only: None } })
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
        app.plugins.deactivate(app, slug);
        app.plugins.activate(app, slug).map_err(|e| format!("the plugin failed to load: {e}"))?;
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

pub fn screen(s: &Screen, kind: &str) -> Resp {
    let app = s.app;
    let cap = if kind == "theme" { "edit_themes" } else { "edit_plugins" };
    if !s.can("manage_options") || (!s.can(cap) && !s.can("manage_options")) {
        return die_forbidden(app);
    }
    let (title, screen_file) = if kind == "theme" { ("Theme File Editor", "theme-editor.php") } else { ("Plugin File Editor", "plugin-editor.php") };
    if app.cfg.disallow_file_mods || app.cfg.disallow_file_edit {
        return page(s, title, screen_file, &format!("<div class=\"wrap\"><h1>{title}</h1>{}</div>", notice("warning", "File editing is turned off on this site (<code>disallow_file_edit</code> in <code>rp-config.toml</code>).")));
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
                                    let _ = app.plugins.activate(app, &t.slug);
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
        "html" | "htm" => if kind == "theme" { "jinja2" } else { "htmlmixed" },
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
    // Files grouped by folder.
    let mut tree = String::new();
    let mut last_dir = String::new();
    for f in &files {
        let dir = f.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        if dir != last_dir {
            if !dir.is_empty() {
                tree.push_str(&format!("<li class=\"dir\">{}/</li>", esc_html(&dir)));
            }
            last_dir = dir.clone();
        }
        let name = f.rsplit('/').next().unwrap_or(f);
        tree.push_str(&format!("<li class=\"{}{}\"><a href=\"{}\">{}</a></li>", if dir.is_empty() { "" } else { "in " }, if *f == file { "cur" } else { "" }, esc_attr(&screen_url(&t.slug, f)), esc_html(name)));
    }
    let active_note = if kind == "plugin" && app.plugins.is_active(&t.slug) || kind == "theme" && crate::themes::active(app).is_some_and(|a| a.slug == t.slug || a.template == t.slug) {
        "<p class=\"description\">This is live on your site. After saving, it is checked; if it breaks the site, your change is undone automatically.</p>"
    } else {
        ""
    };
    let body = format!(
        r#"<style>{cm_css}
.rp-ed{{display:grid;grid-template-columns:1fr 240px;gap:16px;align-items:start}}@media(max-width:900px){{.rp-ed{{grid-template-columns:1fr}}}}
.rp-ed .CodeMirror{{height:calc(100vh - 290px);min-height:380px;border-radius:6px;font:13px/1.55 ui-monospace,SFMono-Regular,Menlo,monospace}}
.rp-ed textarea{{width:100%;min-height:420px;font:13px/1.5 ui-monospace,monospace}}
.rp-files{{background:#fff;border:1px solid #dcdcde;border-radius:6px;list-style:none;margin:0;padding:6px;max-height:calc(100vh - 290px);overflow:auto}}
.rp-files li a{{display:block;padding:4px 8px;border-radius:4px;text-decoration:none;color:#1d2327;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.rp-files li.in a{{padding-left:20px}}.rp-files li.cur a{{background:#2271b1;color:#fff}}.rp-files li a:hover{{background:#f0f0f1}}.rp-files li.cur a:hover{{background:#135e96}}
.rp-files li.dir{{padding:8px 8px 2px;color:#646970;font-size:12px}}</style>
<div class="wrap"><h1>{title}</h1><hr class="wp-header-end">{msg}
<form method="get" action="{action}" style="margin:8px 0 14px;display:flex;gap:8px;align-items:center;flex-wrap:wrap"><label for="rp-ed-slug"><b>Select {kind} to edit:</b></label> <select name="slug" id="rp-ed-slug" onchange="this.form.submit()">{picker}</select></form>
<div class="rp-ed"><form method="post" id="rp-ed-form">{nonce}<input type="hidden" name="slug" value="{slug}"><input type="hidden" name="file" value="{file_attr}"><input type="hidden" name="do" value="save" id="rp-ed-do">
<p style="margin:0 0 8px"><b>{file_html}</b></p>
<textarea name="content" id="rp-ed-content" spellcheck="false">{content}</textarea>
{active_note}
<p style="display:flex;gap:8px;align-items:center;margin-top:10px"><button class="button button-primary">Save file</button>{undo}<span class="description">Ctrl/Cmd+S saves. Syntax is checked before anything is written.</span></p></form>
<ul class="rp-files" aria-label="Files">{tree}</ul></div></div>
<script>{cm_js}</script>
<script>(function(){{var ta=document.getElementById('rp-ed-content');if(!window.CodeMirror)return;var cm=CodeMirror.fromTextArea(ta,{{mode:{mode},theme:'material-darker',lineNumbers:true,indentUnit:{indent},indentWithTabs:{tabs},lineWrapping:false,matchBrackets:true,extraKeys:{{'Ctrl-S':function(){{cm.save();document.getElementById('rp-ed-form').submit();}},'Cmd-S':function(){{cm.save();document.getElementById('rp-ed-form').submit();}}}}}});
var dirty=false;cm.on('change',function(){{dirty=true;}});document.getElementById('rp-ed-form').addEventListener('submit',function(){{dirty=false;cm.save();}});window.addEventListener('beforeunload',function(e){{if(dirty){{e.preventDefault();e.returnValue='';}}}});}})();</script>"#,
        cm_css = CM_CSS,
        cm_js = CM_JS.replace("</script", "<\\/script"),
        action = esc_attr(&s.url(screen_file)),
        nonce = s.nonce_field(&format!("edit-{kind}_{}_{file}", t.slug)),
        slug = esc_attr(&t.slug),
        file_attr = esc_attr(&file),
        file_html = esc_html(&format!("{}/{}", t.slug, file)),
        content = esc_html(&content),
        undo = if backups > 0 { format!("<button class=\"button\" type=\"submit\" onclick=\"document.getElementById('rp-ed-do').value='undo';return confirm('Restore the version before your last save?')\">Undo last save</button>") } else { String::new() },
        mode = serde_json::to_string(mode).unwrap_or_default(),
        indent = if ext == "php" { 4 } else { 2 },
        tabs = if content.contains("\n\t") { "true" } else { "false" },
    );
    page(s, title, screen_file, &body)
}
