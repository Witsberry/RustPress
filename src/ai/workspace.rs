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
        Ok(format!("{text}\n…[truncated: file is {} bytes, showed the first {max}]", data.len()))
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

pub fn create_project(app: &App, kind: &str, project: &str, name: &str, from_theme: &str) -> Result<String, String> {
    let dir = project_dir(app, project)?;
    if dir.exists() {
        return Err(format!("Project “{project}” already exists."));
    }
    let name = if name.trim().is_empty() { project.to_string() } else { name.trim().replace(['\n', '\r', '*'], " ") };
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
            std::fs::write(dir.join("style.css"), format!("/*\nTheme Name: {name}\nDescription: Built with RustPress AI.\nVersion: 1.0.0\nAuthor: RustPress AI\nTailwind: tailwind.css\n*/\n/* Styles live in tailwind.css (design tokens in @theme) and in the templates' Tailwind classes; assets/build.css is compiled from them. */\n")).map_err(|e| e.to_string())?;
            std::fs::write(dir.join("AGENTS.md"), format!("# {name}: <purpose>\n\n## Files\n- `style.css`: header (`Tailwind: tailwind.css`)\n- `tailwind.css`: Tailwind input: design tokens (@theme), base, `.prose-rp` for post content\n- `theme-options.json`: owner-editable settings (Appearance › Theme Options): logo, accent, home hero, footer\n- `assets/build.css`: compiled output (generated, don't edit)\n- `parts/`: base layout, header, footer, card, pagination, comments\n- `templates/`: index (lists, archives, search), singular, 404\n\n## Decisions\nTailwind v4, compiled ahead of time. Started from the RustPress Tailwind starter.\n\n## Changelog\n- 1.0.0: created\n")).map_err(|e| e.to_string())?;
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
            let header = format!("/*\nTheme Name: {name}\nDescription: Built with RustPress AI (started from {base}).\nVersion: 1.0.0\nAuthor: RustPress AI\n*/");
            std::fs::write(dir.join("style.css"), format!("{header}{body}")).map_err(|e| e.to_string())?;
            std::fs::write(dir.join("AGENTS.md"), format!("# {name}: <purpose>\n\n## Files\n- `style.css`: header + styles\n- `templates/`: page templates (hierarchy)\n- `parts/`: shared pieces (base layout, cards, comments)\n\n## Templates\n<which exist, context vars used>\n\n## Decisions\nStarted from {base}.\n\n## Changelog\n- 1.0.0: created\n")).map_err(|e| e.to_string())?;
            Ok(format!("Created theme project “{project}” from {base}. Files: {}", walk(&dir, 200).iter().map(|f| f.0.clone()).collect::<Vec<_>>().join(", ")))
        }
        "plugin" => {
            let php = format!(
                "<?php\n/**\n * Plugin Name: {name}\n * Description: Built with RustPress AI.\n * Version: 1.0.0\n * Author: RustPress AI\n * Permissions:\n */\n\n// add_filter( 'the_content', function ( $content ) {{ return $content; }} );\n"
            );
            std::fs::write(dir.join(format!("{project}.php")), php).map_err(|e| e.to_string())?;
            std::fs::write(dir.join("AGENTS.md"), format!("# {name}: <purpose>\n\n## Files\n- `{project}.php`: main file: header, wiring\n\n## Hooks & routes\n<none yet>\n\n## Data\n<options/meta>\n\n## Permissions\n<declared + why>\n\n## Changelog\n- 1.0.0: created\n")).map_err(|e| e.to_string())?;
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
