//! The agents' workspace: `rp-content/ai-workspace/<project>/`.
//!
//! Agents can only create, read and change files here. Paths are checked (no `..`, no absolute
//! paths, no hidden files, no links), file types and sizes are limited, and nothing here runs
//! until a person approves installing it. Uploaded WordPress themes and plugins are unpacked
//! read-only into `rp-content/ai/imports/<slug>/` for agents to study.

use crate::app::App;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub const MAX_FILE: usize = 512 * 1024;
pub const MAX_PROJECT_FILES: usize = 400;
pub const MAX_PROJECT_BYTES: u64 = 20 << 20;
const TEXT_EXT: &[&str] = &["html", "htm", "css", "js", "mjs", "json", "php", "md", "txt", "svg", "xml", "py", "toml", "yml", "yaml", "wat", "rs", "scss"];

pub fn root(app: &App) -> PathBuf {
    app.cfg.content_path().join("ai-workspace")
}

pub fn imports_root(app: &App) -> PathBuf {
    crate::ai::ai_dir(app).join("imports")
}

pub fn slug(s: &str) -> String {
    let out: String = s.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    let out = out.trim_matches(|c| c == '-' || c == '_').to_string();
    out.chars().take(60).collect()
}

/// A safe relative path inside a project: plain components only, no hidden names.
pub fn clean_rel(p: &str) -> Result<PathBuf, String> {
    let p = p.trim().trim_start_matches("./");
    if p.is_empty() {
        return Err("Empty path.".into());
    }
    if p.contains('\0') || p.contains('\\') {
        return Err("Invalid characters in path.".into());
    }
    let mut out = PathBuf::new();
    for c in Path::new(p).components() {
        match c {
            Component::Normal(x) => {
                let name = x.to_string_lossy();
                if name.starts_with('.') {
                    return Err(format!("Hidden files are not allowed: {name}"));
                }
                out.push(x)
            }
            Component::CurDir => {}
            _ => return Err(format!("Path must stay inside the project: {p}")),
        }
    }
    if out.components().count() > 8 {
        return Err("Path is nested too deeply.".into());
    }
    Ok(out)
}

pub fn project_dir(app: &App, project: &str) -> Result<PathBuf, String> {
    let s = slug(project);
    if s.is_empty() || s != project {
        return Err(format!("Invalid project name “{project}” (use lowercase letters, digits and dashes)."));
    }
    Ok(root(app).join(s))
}

pub fn import_dir(app: &App, import: &str) -> Result<PathBuf, String> {
    let s = slug(import);
    if s.is_empty() || s != import {
        return Err(format!("Invalid import name “{import}”."));
    }
    let d = imports_root(app).join(s);
    if !d.is_dir() {
        return Err(format!("No uploaded import named “{import}”."));
    }
    Ok(d)
}

/// Resolve `rel` inside `base`, refusing anything that escapes it (including through links).
pub fn resolve(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let r = clean_rel(rel)?;
    let full = base.join(&r);
    // Refuse links anywhere along the way.
    let mut cur = base.to_path_buf();
    for c in r.components() {
        cur.push(c);
        if let Ok(m) = std::fs::symlink_metadata(&cur) {
            if m.file_type().is_symlink() {
                return Err("Links are not allowed in the workspace.".into());
            }
        }
    }
    Ok(full)
}

pub fn is_text_path(p: &Path) -> bool {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    TEXT_EXT.contains(&ext.as_str()) || p.file_name().map(|n| n == "LICENSE" || n == "README").unwrap_or(false)
}

/// All files under `dir` (relative paths, sorted), skipping hidden ones and links.
pub fn walk(dir: &Path, limit: usize) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let p = e.path();
            if ft.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(dir) {
                out.push((rel.to_string_lossy().replace('\\', "/"), e.metadata().map(|m| m.len()).unwrap_or(0)));
                if out.len() >= limit {
                    out.sort();
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

/// Lines `from` (1-based) to `from + count - 1` of a text file, numbered, for reading a long file
/// in parts.
pub fn read_lines(base: &Path, rel: &str, from: usize, count: usize) -> Result<String, String> {
    let p = resolve(base, rel)?;
    if !p.is_file() || !is_text_path(&p) {
        return Err(format!("No such text file: {rel}"));
    }
    let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
    let total = text.lines().count();
    let from = from.max(1);
    let out: Vec<String> = text.lines().enumerate().skip(from - 1).take(count.clamp(1, 5000)).map(|(i, l)| format!("{:>5}  {l}", i + 1)).collect();
    if out.is_empty() {
        return Ok(format!("[{rel} has {total} lines]"));
    }
    let last = from + out.len() - 1;
    Ok(format!("{}\n[lines {from}–{last} of {total}]", out.join("\n")))
}

pub fn read_text(base: &Path, rel: &str, max: usize) -> Result<String, String> {
    let p = resolve(base, rel)?;
    if !p.is_file() {
        return Err(format!("No such file: {rel}"));
    }
    if !is_text_path(&p) {
        let len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        return Ok(format!("[binary file, {len} bytes]"));
    }
    let data = std::fs::read(&p).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&data[..data.len().min(max)]).to_string();
    if data.len() > max {
        Ok(format!("{text}\n…[truncated: file is {} bytes, showed the first {max}; read the rest with from_line and lines, or split the file]", data.len()))
    } else {
        Ok(text)
    }
}

pub fn project_kind(dir: &Path) -> &'static str {
    let css = std::fs::read_to_string(dir.join("style.css")).unwrap_or_default();
    if css.contains("Theme Name:") {
        return "theme";
    }
    "plugin"
}

pub fn list_projects(app: &App) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root(app)) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !e.path().is_dir() {
                continue;
            }
            let files = walk(&e.path(), MAX_PROJECT_FILES);
            out.push(json!({"project": name, "kind": project_kind(&e.path()), "files": files.len(), "bytes": files.iter().map(|f| f.1).sum::<u64>()}));
        }
    }
    out.sort_by(|a, b| a["project"].as_str().cmp(&b["project"].as_str()));
    out
}

pub fn write_file(app: &App, project: &str, rel: &str, content: &str) -> Result<String, String> {
    crate::themes::flush_templates();
    let dir = project_dir(app, project)?;
    if !dir.is_dir() {
        return Err(format!("Project “{project}” does not exist. Create it first with create_project."));
    }
    let p = resolve(&dir, rel)?;
    if !is_text_path(&p) {
        return Err("Only text files (html, css, js, json, php, md, svg, txt, py…) can be written.".into());
    }
    if content.len() > MAX_FILE {
        return Err(format!("File too large ({} bytes; the limit is {MAX_FILE}).", content.len()));
    }
    let files = walk(&dir, MAX_PROJECT_FILES + 1);
    let exists = p.is_file();
    if !exists && files.len() >= MAX_PROJECT_FILES {
        return Err("The project has too many files.".into());
    }
    let total: u64 = files.iter().map(|f| f.1).sum::<u64>() + content.len() as u64;
    if total > MAX_PROJECT_BYTES {
        return Err("The project is too large.".into());
    }
    if p.is_dir() {
        return Err("A folder exists at that path.".into());
    }
    crate::ai::write_atomic(&p, content.as_bytes())?;
    Ok(format!("{} {project}/{} ({} bytes)", if exists { "Updated" } else { "Created" }, clean_rel(rel)?.to_string_lossy(), content.len()))
}

pub fn delete_file(app: &App, project: &str, rel: &str) -> Result<String, String> {
    crate::themes::flush_templates();
    let dir = project_dir(app, project)?;
    let p = resolve(&dir, rel)?;
    if !p.is_file() {
        return Err(format!("No such file: {rel}"));
    }
    std::fs::remove_file(&p).map_err(|e| e.to_string())?;
    Ok(format!("Deleted {project}/{rel}"))
}

/// Start a project: a theme (a working copy of the starter theme, or of an installed theme) or
/// a plugin (a PHP plugin skeleton).
const TAILWIND_STARTER: &[(&str, &str)] = &[
    ("tailwind.css", include_str!("../../bundled/starters/tailwind/tailwind.css")),
    ("theme-options.json", include_str!("../../bundled/starters/tailwind/theme-options.json")),
    ("parts/base.html", include_str!("../../bundled/starters/tailwind/parts/base.html")),
    ("parts/header.html", include_str!("../../bundled/starters/tailwind/parts/header.html")),
    ("parts/footer.html", include_str!("../../bundled/starters/tailwind/parts/footer.html")),
    ("parts/card.html", include_str!("../../bundled/starters/tailwind/parts/card.html")),
    ("parts/pagination.html", include_str!("../../bundled/starters/tailwind/parts/pagination.html")),
    ("parts/comments.html", include_str!("../../bundled/starters/tailwind/parts/comments.html")),
    ("templates/index.html", include_str!("../../bundled/starters/tailwind/templates/index.html")),
    ("templates/singular.html", include_str!("../../bundled/starters/tailwind/templates/singular.html")),
    ("templates/404.html", include_str!("../../bundled/starters/tailwind/templates/404.html")),
];

/// Who a new project is for and who made it: the owner's answers to the identity gate.
#[derive(Default)]
pub struct Identity {
    /// "site" (made for this site only) or "reusable" (a product for any site).
    pub scope: String,
    pub name: String,
    pub author: String,
    pub author_uri: String,
    pub description: String,
    pub license: String,
}

fn header_value(s: &str, max: usize) -> String {
    // One line, no comment terminators: these go into a CSS or PHP comment header.
    s.replace(['\n', '\r'], " ").replace("*/", "").replace('*', "").trim().chars().take(max).collect()
}

impl Identity {
    /// The identity, checked: the owner decided scope and author; reusable projects don't carry
    /// this site's name.
    pub fn checked(mut self, app: &App, project: &str) -> Result<Identity, String> {
        self.scope = self.scope.trim().to_ascii_lowercase();
        if self.scope != "site" && self.scope != "reusable" {
            return Err("Ask the owner first (ask_owner): is this only for this site (scope \"site\") or reusable on other sites (scope \"reusable\")? Then pass scope, name and author.".into());
        }
        self.author = header_value(&self.author, 100);
        if self.author.is_empty() || self.author.eq_ignore_ascii_case("RustPress AI") {
            return Err("Ask the owner who the author is (a person or company; suggest one from what you remember) and pass author. Don't invent one.".into());
        }
        self.name = header_value(&self.name, 80);
        self.author_uri = crate::util::esc_url_raw(self.author_uri.trim());
        self.description = header_value(&self.description, 300);
        self.license = header_value(&self.license, 60);
        if self.scope == "reusable" {
            let site: Vec<String> = [app.blogname(), app.home_url("/")]
                .iter()
                .flat_map(|t| {
                    let host = t.split("://").nth(1).unwrap_or(t).split(['/', ':']).next().unwrap_or("").split('.').next().unwrap_or("").to_string();
                    [crate::util::sanitize_title(t), host]
                })
                .filter(|w| w.len() >= 4 && !["localhost", "127-0-0-1", "my-wordpress-blog", "rustpress"].contains(&w.as_str()))
                .collect();
            let hay = format!("{} {}", project, crate::util::sanitize_title(&self.name));
            if let Some(w) = site.iter().find(|w| hay.contains(w.as_str())) {
                return Err(format!("A reusable project shouldn't carry this site's name (“{w}”). Agree a neutral name with the owner (offer 3 to 5 ideas) and use that."));
            }
        }
        Ok(self)
    }
}

pub fn create_project(app: &App, kind: &str, project: &str, id: Identity, from_theme: &str) -> Result<String, String> {
    let dir = project_dir(app, project)?;
    if dir.exists() {
        return Err(format!("Project “{project}” already exists."));
    }
    let id = id.checked(app, project)?;
    let name = if id.name.is_empty() { project.to_string() } else { id.name.clone() };
    let desc = if id.description.is_empty() { format!("{name}.") } else { id.description.clone() };
    let author = id.author.clone();
    let mut extra = String::new();
    if !id.author_uri.is_empty() {
        extra.push_str(&format!("Author URI: {}\n", id.author_uri));
    }
    if !id.license.is_empty() {
        extra.push_str(&format!("License: {}\n", id.license));
    }
    let scope_note = if id.scope == "reusable" { "Reusable on any site: no site-specific names, copy or IDs; everything site-specific is an option." } else { "Made for this site only." };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    match kind {
        "theme" if from_theme.is_empty() || from_theme == "tailwind" => {
            for (rel, text) in TAILWIND_STARTER {
                let p = dir.join(rel);
                if let Some(d) = p.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                std::fs::write(p, text).map_err(|e| e.to_string())?;
            }
            std::fs::write(dir.join("style.css"), format!("/*\nTheme Name: {name}\nDescription: {desc}\nVersion: 1.0.0\nAuthor: {author}\n{extra}Tailwind: tailwind.css\n*/\n/* Styles live in tailwind.css (design tokens in @theme) and in the templates' Tailwind classes; assets/build.css is compiled from them. */\n")).map_err(|e| e.to_string())?;
            std::fs::write(dir.join("AGENTS.md"), format!("# {name}: <purpose>\n\n## Files\n- `style.css`: header (`Tailwind: tailwind.css`)\n- `tailwind.css`: Tailwind input: design tokens (@theme), base, `.prose-rp` for post content\n- `theme-options.json`: owner-editable settings (Appearance › Theme Options): logo, accent, home hero, footer\n- `assets/build.css`: compiled output (generated, don't edit)\n- `parts/`: base layout, header, footer, card, pagination, comments\n- `templates/`: index (lists, archives, search), singular, 404\n\n## Decisions\n{scope_note}\nTailwind v4, compiled ahead of time. Started from the RustPress Tailwind starter.\n\n## Changelog\n- 1.0.0: created\n")).map_err(|e| e.to_string())?;
            let built = crate::tailwind::build(app, &dir).unwrap_or_else(|e| format!("CSS not built yet: {e}"));
            Ok(format!("Created Tailwind theme project “{project}”. {built} Files: {}", walk(&dir, 200).iter().map(|f| f.0.clone()).collect::<Vec<_>>().join(", ")))
        }
        "theme" => {
            let base = if from_theme.is_empty() { crate::themes::DEFAULT_THEME.to_string() } else { slug(from_theme) };
            let src = app.cfg.themes_dir().join(&base);
            if !src.join("style.css").is_file() {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(format!("No installed theme “{base}” to start from."));
            }
            for (rel, _) in walk(&src, MAX_PROJECT_FILES) {
                if rel.ends_with(".php") {
                    continue;
                }
                let to = dir.join(&rel);
                if let Some(d) = to.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::copy(src.join(&rel), to);
            }
            // Fresh header so the copy installs as its own theme.
            let css = std::fs::read_to_string(dir.join("style.css")).unwrap_or_default();
            let body = match (css.find("/*"), css.find("*/")) {
                (Some(0), Some(end)) => css[end + 2..].to_string(),
                _ => css,
            };
            let header = format!("/*\nTheme Name: {name}\nDescription: {desc}\nVersion: 1.0.0\nAuthor: {author}\n{extra}*/");
            std::fs::write(dir.join("style.css"), format!("{header}{body}")).map_err(|e| e.to_string())?;
            std::fs::write(dir.join("AGENTS.md"), format!("# {name}: <purpose>\n\n## Files\n- `style.css`: header + styles\n- `templates/`: page templates (hierarchy)\n- `parts/`: shared pieces (base layout, cards, comments)\n\n## Templates\n<which exist, context vars used>\n\n## Decisions\n{scope_note}\nStarted from {base}.\n\n## Changelog\n- 1.0.0: created\n")).map_err(|e| e.to_string())?;
            Ok(format!("Created theme project “{project}” from {base}. Files: {}", walk(&dir, 200).iter().map(|f| f.0.clone()).collect::<Vec<_>>().join(", ")))
        }
        "plugin" => {
            let php_extra: String = extra.lines().map(|l| format!(" * {l}\n")).collect();
            let php = format!(
                "<?php\n/**\n * Plugin Name: {name}\n * Description: {desc}\n * Version: 1.0.0\n * Author: {author}\n{php_extra} * Permissions:\n */\n\n// add_filter( 'the_content', function ( $content ) {{ return $content; }} );\n"
            );
            std::fs::write(dir.join(format!("{project}.php")), php).map_err(|e| e.to_string())?;
            std::fs::write(dir.join("AGENTS.md"), format!("# {name}: <purpose>\n\n## Files\n- `{project}.php`: main file: header, wiring\n\n## Hooks & routes\n<none yet>\n\n## Data\n<options/meta>\n\n## Permissions\n<declared + why>\n\n## Decisions\n{scope_note}\n\n## Changelog\n- 1.0.0: created\n")).map_err(|e| e.to_string())?;
            Ok(format!("Created plugin project “{project}” with {project}.php"))
        }
        _ => {
            let _ = std::fs::remove_dir_all(&dir);
            Err("kind must be “theme” or “plugin”.".into())
        }
    }
}

/// Unpack an uploaded WordPress theme or plugin (.zip) for agents to read. Nothing in it runs.
pub fn import_zip(app: &App, filename: &str, data: &[u8]) -> Result<(String, usize), String> {
    let stem = Path::new(filename).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').trim_end_matches(['-', '.']).to_string();
    let mut name = slug(&stem);
    if name.is_empty() {
        name = "import".into();
    }
    let base = imports_root(app);
    let mut target = base.join(&name);
    let mut n = 2;
    while target.exists() {
        target = base.join(format!("{name}-{n}"));
        n += 1;
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| format!("Not a valid zip file: {e}"))?;
    if zip.len() > 20_000 {
        return Err("The archive has too many files.".into());
    }
    let mut total = 0u64;
    let mut count = 0usize;
    let mut tops = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        let Some(rel) = f.enclosed_name() else { continue };
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        if rel_s.starts_with("__MACOSX") || rel_s.split('/').any(|c| c.starts_with('.')) {
            continue;
        }
        let Ok(rel) = clean_rel(&rel_s) else { continue };
        tops.insert(rel.components().next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default());
        total += f.size();
        if total > 256 << 20 {
            return Err("The archive unpacks to more than 256 MB.".into());
        }
        let mut buf = Vec::new();
        f.by_ref().take(64 << 20).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        entries.push((rel, buf));
    }
    // One top folder (the usual WordPress zip) is unwrapped.
    let strip = tops.len() == 1 && entries.iter().all(|(r, _)| r.components().count() > 1);
    for (rel, buf) in entries {
        let rel = if strip { rel.components().skip(1).collect::<PathBuf>() } else { rel };
        let dest = target.join(rel);
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(dest, buf).map_err(|e| e.to_string())?;
        count += 1;
    }
    let slug = target.file_name().unwrap().to_string_lossy().to_string();
    Ok((slug, count))
}

pub fn list_imports(app: &App) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(imports_root(app)) {
        for e in rd.flatten() {
            if !e.path().is_dir() {
                continue;
            }
            let dir = e.path();
            let kind = if dir.join("style.css").is_file() { "wordpress theme" } else { "wordpress plugin" };
            out.push(json!({"import": e.file_name().to_string_lossy(), "kind": kind, "files": walk(&dir, 5000).len()}));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_stay_inside() {
        assert!(clean_rel("../x").is_err());
        assert!(clean_rel("/etc/passwd").is_err());
        assert!(clean_rel("a/../../b").is_err());
        assert!(clean_rel(".env").is_err());
        assert!(clean_rel("a/.git/config").is_err());
        assert_eq!(clean_rel("./templates/index.html").unwrap(), PathBuf::from("templates/index.html"));
        assert_eq!(slug("My Theme!"), "my-theme");
    }
}

// ------------------------------------------------------------ copies of installed themes and plugins

/// Files the core keeps out of an agent's copy of an installed theme or plugin and carries over
/// when the copy is installed back: settings, credentials, databases, logs, keys, hidden files and
/// installed dependencies (node_modules, vendor).
pub fn is_private_file(rel: &str) -> bool {
    static SECRETISH: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(^|[-_.])(keys?|api[-_]?keys?|secrets?|credentials?|passwords?|passwd|tokens?|private|env)([-_.]|$)").unwrap());
    let file = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    let ext = file.rsplit('.').next().unwrap_or("");
    static SETTINGS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(^|[-_.])(config|settings|auth)([-_.]|$)").unwrap());
    rel.split('/').any(|seg| seg.starts_with('.') || seg == "node_modules" || seg == "vendor")
        || SECRETISH.is_match(&file)
        || ["sqlite", "sqlite3", "db", "log", "pem", "key", "p12", "pfx", "env"].contains(&ext)
        // config.php, settings.json, auth.ini: not tailwind.config.js or a theme's settings.css.
        || (SETTINGS.is_match(&file) && ["php", "json", "ini", "yml", "yaml", "toml", "txt", "conf"].contains(&ext) && file != "theme-options.json" && file != "package.json" && file != "composer.json")
}

/// Every file under `dir`, hidden ones included (not `.git`), no symlinks.
pub fn walk_all(dir: &Path, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() || e.file_name() == ".git" {
                continue;
            }
            let p = e.path();
            if ft.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(dir) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

/// The installed folder of a theme or plugin with this slug, if any: (kind, folder).
pub fn installed(app: &App, project: &str) -> Option<(&'static str, PathBuf)> {
    let t = app.cfg.themes_dir().join(project);
    let p = app.cfg.plugins_dir().join(project);
    if p.join("plugin.json").is_file() || (p.is_dir() && crate::plugins::read_manifest(&p).is_some()) {
        Some(("plugin", p))
    } else if t.join("style.css").is_file() {
        Some(("theme", t))
    } else {
        None
    }
}

pub fn installed_version(kind: &str, dir: &Path) -> String {
    if kind == "plugin" {
        crate::plugins::read_manifest(dir).map(|m| m.version).unwrap_or_default()
    } else {
        std::fs::read_to_string(dir.join("style.css")).ok().and_then(|css| css.lines().find_map(|l| l.trim().strip_prefix("Version:").map(|v| v.trim().to_string()))).unwrap_or_default()
    }
}

const ORIGIN: &str = ".rp-origin.json";

/// Copy an installed theme or plugin into the workspace as a project of the same name (all its
/// files except private ones, which stay where they are and are kept on install). `replace`
/// starts the project over from the installed version.
pub fn copy_installed(app: &App, project: &str, replace: bool) -> Result<String, String> {
    let dest = project_dir(app, project)?;
    let (kind, src) = installed(app, project).ok_or_else(|| format!("No installed theme or plugin “{project}”."))?;
    if dest.exists() {
        if !replace {
            return Err(format!("The workspace already has “{project}”. Pass replace: true to start it over from the installed version (its workspace changes are lost)."));
        }
        std::fs::remove_dir_all(&dest).map_err(|e| e.to_string())?;
    }
    let files = walk_all(&src, MAX_PROJECT_FILES + 1);
    if files.len() > MAX_PROJECT_FILES {
        return Err(format!("“{project}” has more than {MAX_PROJECT_FILES} files, too many for the workspace."));
    }
    let mut kept = Vec::new();
    for rel in &files {
        if is_private_file(rel) {
            kept.push(rel.clone());
            continue;
        }
        let to = dest.join(rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(src.join(rel), &to).map_err(|e| format!("{rel}: {e}"))?;
    }
    let version = installed_version(kind, &src);
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    write_origin(&dest, kind, &version, &file_hashes(&src), &[])?;
    let mut msg = format!("Copied the installed {kind} “{project}”{} into the workspace ({} files).", if version.is_empty() { String::new() } else { format!(" {version}") }, files.len() - kept.len());
    if !kept.is_empty() {
        msg.push_str(&format!(" {} settings or private files stay with the installed copy and are kept when you install: {}.", kept.len(), kept.iter().take(8).cloned().collect::<Vec<_>>().join(", ")));
    }
    Ok(msg)
}

/// Fingerprints of a folder's files the agent works on (private files left out).
pub fn file_hashes(dir: &Path) -> std::collections::BTreeMap<String, String> {
    walk_all(dir, 20_000).into_iter().filter(|rel| !is_private_file(rel)).filter_map(|rel| std::fs::read(dir.join(&rel)).ok().map(|d| (rel, crate::util::sha256_hex(&d)))).collect()
}

/// What a workspace project was copied from (or last installed as): the installed version and
/// each file's fingerprint then, and files changed both live and in the copy that the agent
/// still has to merge.
pub fn write_origin(project_dir: &Path, kind: &str, version: &str, files: &std::collections::BTreeMap<String, String>, conflicts: &[String]) -> Result<(), String> {
    let origin = json!({"kind": kind, "version": version, "files": files, "conflicts": conflicts, "at": chrono::Utc::now().to_rfc3339()});
    std::fs::write(project_dir.join(ORIGIN), serde_json::to_string_pretty(&origin).unwrap_or_default()).map_err(|e| e.to_string())
}

fn read_origin(project_dir: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(project_dir.join(ORIGIN)).ok()?).ok()
}

/// Before an agent works on `project`: copy it from the installed version when the workspace
/// doesn't have it, or bring in what changed on the installed one since (the owner editing the
/// code, an update), and say so.
pub fn ensure_project(app: &App, project: &str) -> Option<String> {
    let dest = project_dir(app, project).ok()?;
    if !dest.exists() {
        installed(app, project)?;
        return Some(match copy_installed(app, project, false) {
            Ok(m) => format!("Note: “{project}” wasn't in the workspace. {m} Work on this copy."),
            Err(e) => format!("Note: couldn't copy the installed “{project}”: {e}"),
        });
    }
    sync(app, project)
}

/// Bring changes made to the installed copy into the workspace copy: a file the agent hasn't
/// changed since is updated (or added, or removed); a file changed on both sides is a conflict
/// the agent merges by hand (it stays listed until the agent writes that file).
pub fn sync(app: &App, project: &str) -> Option<String> {
    let dest = project_dir(app, project).ok()?;
    let (kind, src) = installed(app, project)?;
    let Some(origin) = read_origin(&dest) else {
        // Made before copies were recorded: say where it differs, without guessing who changed what.
        let (live, ws) = (file_hashes(&src), file_hashes(&dest));
        let differ: Vec<&String> = live.keys().chain(ws.keys()).collect::<std::collections::BTreeSet<_>>().into_iter().filter(|f| live.get(*f) != ws.get(*f)).collect();
        return (!differ.is_empty()).then(|| format!("Note: the workspace copy of “{project}” differs from the installed one in {} (no record of which side changed). If the owner edited the installed version, start over with create_project from_installed and replace: true.", differ.iter().take(10).map(|f| f.as_str()).collect::<Vec<_>>().join(", ")));
    };
    let mut base: std::collections::BTreeMap<String, String> = serde_json::from_value(origin["files"].clone()).unwrap_or_default();
    let mut conflicts: Vec<String> = serde_json::from_value(origin["conflicts"].clone()).unwrap_or_default();
    let live = file_hashes(&src);
    let ws = file_hashes(&dest);
    let (mut pulled, mut new_conflicts) = (Vec::new(), Vec::new());
    let names: std::collections::BTreeSet<String> = base.keys().chain(live.keys()).cloned().collect();
    for rel in names {
        let (b, l, w) = (base.get(&rel).cloned(), live.get(&rel).cloned(), ws.get(&rel).cloned());
        if l == b {
            continue; // not changed on the installed copy
        }
        if w == l {
            // Both sides made the same change.
        } else if w == b {
            let to = dest.join(&rel);
            let ok = match &l {
                Some(_) => to.parent().map(std::fs::create_dir_all).transpose().is_ok() && std::fs::copy(src.join(&rel), &to).is_ok(),
                None => std::fs::remove_file(&to).is_ok(),
            };
            if !ok {
                continue;
            }
            pulled.push(rel.clone());
        } else {
            new_conflicts.push(rel.clone());
        }
        // Told once: from now on the installed version is the base for this file.
        match l {
            Some(h) => base.insert(rel, h),
            None => base.remove(&rel),
        };
    }
    for c in &new_conflicts {
        if !conflicts.contains(c) {
            conflicts.push(c.clone());
        }
    }
    let changed = !pulled.is_empty() || !new_conflicts.is_empty();
    if changed {
        let _ = write_origin(&dest, kind, &installed_version(kind, &src), &base, &conflicts);
    }
    let mut out = Vec::new();
    if !pulled.is_empty() {
        let was = origin["version"].as_str().unwrap_or("");
        let now = installed_version(kind, &src);
        let versions = if !was.is_empty() && !now.is_empty() && was != now { format!(" ({was} → {now})") } else { String::new() };
        out.push(format!("Note: the installed “{project}” was changed outside the workspace{versions}; brought those changes into your copy: {}.", pulled.iter().take(15).cloned().collect::<Vec<_>>().join(", ")));
    }
    if !conflicts.is_empty() {
        out.push(format!("Warning: changed both on the installed “{project}” and in your copy: {}. Read the installed version (read_installed_file) and merge your changes into it with write_file before proposing an install; installing as it is would undo the installed changes.", conflicts.join(", ")));
    }
    (!out.is_empty()).then(|| out.join("\n"))
}

/// The agent wrote a file it had to merge: no longer a conflict.
pub fn resolved(app: &App, project: &str, rel: &str) {
    let Ok(dest) = project_dir(app, project) else { return };
    let Some(mut origin) = read_origin(&dest) else { return };
    let Some(list) = origin["conflicts"].as_array_mut() else { return };
    let before = list.len();
    list.retain(|c| c.as_str() != Some(rel));
    if list.len() != before {
        let _ = std::fs::write(dest.join(ORIGIN), serde_json::to_string_pretty(&origin).unwrap_or_default());
    }
}

/// Files changed on both sides that the agent hasn't merged yet, or that the installed copy
/// changed since the last look: a warning, or None.
pub fn stale(app: &App, project: &str) -> Option<String> {
    let dest = project_dir(app, project).ok()?;
    let origin = read_origin(&dest)?;
    let (_, src) = installed(app, project)?;
    let conflicts: Vec<String> = serde_json::from_value(origin["conflicts"].clone()).unwrap_or_default();
    if !conflicts.is_empty() {
        return Some(format!("Not merged yet: {} changed both on the installed “{project}” and in the workspace copy.", conflicts.join(", ")));
    }
    let base: std::collections::BTreeMap<String, String> = serde_json::from_value(origin["files"].clone()).unwrap_or_default();
    (file_hashes(&src) != base).then(|| format!("The installed “{project}” changed since the workspace copy was last brought up to date."))
}

/// Move an installed folder's private files aside (into `aside`) before it is replaced.
pub fn keep_private(installed_dir: &Path, aside: &Path) -> usize {
    let mut n = 0;
    for rel in walk_all(installed_dir, 200_000) {
        if !is_private_file(&rel) || rel == ".rp-ai" {
            continue;
        }
        let to = aside.join(&rel);
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::rename(installed_dir.join(&rel), &to).is_ok() {
            n += 1;
        }
    }
    n
}

/// Put private files moved aside back into the new folder (only ones the new copy doesn't have),
/// then remove the folder they waited in.
pub fn restore_private(dir: &Path, aside: &Path) {
    for rel in walk_all(aside, 200_000) {
        let to = dir.join(&rel);
        if to.exists() {
            continue;
        }
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::rename(aside.join(&rel), &to);
    }
    let _ = std::fs::remove_dir_all(aside);
}

/// Remove a workspace project (the owner's choice; never while a change for it waits).
pub fn delete_project(app: &App, project: &str) -> Result<(), String> {
    let d = project_dir(app, project)?;
    if !d.is_dir() {
        return Err("No such project.".into());
    }
    if crate::ai::changes::pending_for_project(app, project) {
        return Err(format!("“{project}” has a change waiting for approval; approve or reject it first."));
    }
    std::fs::remove_dir_all(&d).map_err(|e| e.to_string())
}
