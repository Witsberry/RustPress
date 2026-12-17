//! The agents' workspace: `rp-content/ai-workspace/<project>/`.
//!
//! Agents can only create, read and change files here. Paths are checked (no `..`, no absolute
//! paths, no hidden files, no links), file types and sizes are limited, and nothing here runs
//! until a person approves installing it. Uploaded WordPress themes and plugins are unpacked
//! read-only into `rp-content/ai/imports/<slug>/` for agents to study.

use crate::app::App;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub const MAX_FILE: usize = 512 * 1024;
pub const MAX_PROJECT_FILES: usize = 400;
pub const MAX_PROJECT_BYTES: u64 = 20 << 20;
const TEXT_EXT: &[&str] = &[
    "html", "htm", "css", "js", "mjs", "cjs", "json", "php", "md", "mdx", "txt", "svg", "xml", "py", "toml", "yml", "yaml", "wat", "rs", "scss", "sass", "less", "ts", "tsx", "jsx", "vue", "svelte",
    "astro", "twig", "rb", "go", "csv",
];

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
    clean_rel_depth(p, 8)
}

/// The same, allowing `max` folders deep (WordPress plugins nest deeper than projects).
pub fn clean_rel_depth(p: &str, max: usize) -> Result<PathBuf, String> {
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
    if out.components().count() > max {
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

/// Where agents' changes to a project are noted (see `mark_edited`).
const EDITED: &str = ".rp-edited";

/// Notes that an agent changed the project now. File times alone miss a delete, a move or a
/// restore (a rename keeps a file's old time), so every changing tool calls this.
pub fn mark_edited(dir: &Path) {
    let _ = std::fs::write(dir.join(EDITED), chrono::Utc::now().timestamp().to_string());
}

/// When the project last changed (Unix seconds): the newest file, or the last change an agent
/// noted, whichever is later. Hidden files and a Tailwind theme's compiled CSS don't count: a
/// preview rebuilds that without anyone editing (#29).
pub fn last_edit(dir: &Path) -> i64 {
    let noted = std::fs::read_to_string(dir.join(EDITED)).ok().and_then(|t| t.trim().parse::<i64>().ok()).unwrap_or(0);
    // Files core builds from the sources (a reviewer's preview or check_project rebuilds them),
    // so one reviewer's check doesn't make another's review out of date. A write by an agent
    // still counts: its tools leave the note.
    let mut built: Vec<&str> = Vec::new();
    if crate::tailwind::input(dir).is_some() {
        built.push(crate::tailwind::OUTPUT);
    }
    if crate::ai::wasm_build::is_rust_wasm(dir) {
        built.extend(["plugin.wasm", "Cargo.lock"]);
    }
    let mut newest = noted;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() && !p.strip_prefix(dir).is_ok_and(|r| built.contains(&r.to_string_lossy().replace('\\', "/").as_str())) {
                let t = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
                newest = newest.max(t);
            }
        }
    }
    newest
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

/// Copy a file or folder of an uploaded import (`from`, cleaned) into a project folder, keeping the
/// folder's layout: what agents may read there (code, templates, assets), within project limits.
pub fn copy_from_import(app: &App, import: &Path, from: &str, project: &str, folder: &str) -> Result<String, String> {
    crate::themes::flush_templates();
    let dir = project_dir(app, project)?;
    if !dir.is_dir() {
        return Err(format!("Project “{project}” does not exist. Create it first with create_project."));
    }
    let base = import.join(from);
    let meta = std::fs::symlink_metadata(&base).map_err(|_| format!("No “{from}” in the import."))?;
    let files: Vec<(String, String)> = if meta.is_dir() {
        walk(&base, 2000).into_iter().map(|(rel, _)| (format!("{from}/{rel}").trim_start_matches('/').to_string(), rel)).collect()
    } else if meta.is_file() {
        vec![(from.to_string(), from.rsplit('/').next().unwrap_or(from).to_string())]
    } else {
        return Err(format!("No “{from}” in the import."));
    };
    let (mut count, mut skipped) = (0usize, Vec::new());
    let mut existing = walk(&dir, MAX_PROJECT_FILES + 1);
    let mut total: u64 = existing.iter().map(|f| f.1).sum();
    for (src_rel, rel) in files {
        if !crate::ai::tools::import_visible(&src_rel) {
            skipped.push(src_rel);
            continue;
        }
        let Ok(data) = std::fs::read(import.join(&src_rel)) else { continue };
        let dest_rel = if folder.is_empty() { rel.clone() } else { format!("{}/{rel}", folder.trim_end_matches('/')) };
        let p = resolve(&dir, &dest_rel)?;
        if data.len() > MAX_FILE.max(8 << 20) || total + data.len() as u64 > MAX_PROJECT_BYTES || (!p.is_file() && existing.len() >= MAX_PROJECT_FILES) {
            return Err(format!("Copied {count} files; “{src_rel}” would make the project too large (at most {MAX_PROJECT_FILES} files, {}).", crate::util::size_format(MAX_PROJECT_BYTES)));
        }
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        crate::ai::write_atomic(&p, &data)?;
        total += data.len() as u64;
        existing.push((dest_rel, data.len() as u64));
        count += 1;
    }
    let mut msg = format!("Copied {count} file{} into “{project}”.", if count == 1 { "" } else { "s" });
    if !skipped.is_empty() {
        msg.push_str(&format!(" Left out (settings, credentials or data): {}.", skipped.iter().take(8).cloned().collect::<Vec<_>>().join(", ")));
    }
    Ok(msg)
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

/// Deleted files go to a per-project trash (outside the project, so never installed) and can be
/// brought back with `restore_file`. Agents sometimes "move" code by deleting it; nothing is lost.
fn trash_dir(app: &App, project: &str) -> PathBuf {
    crate::ai::ai_dir(app).join("trash").join(project)
}

fn trash_name(rel: &str) -> String {
    rel.replace('/', "%2F")
}

pub fn delete_file(app: &App, project: &str, rel: &str) -> Result<String, String> {
    crate::themes::flush_templates();
    delete_in(&project_dir(app, project)?, &trash_dir(app, project), rel).map(|r| format!("Deleted {project}/{r} (a copy is kept: restore_file brings it back)"))
}

fn delete_in(dir: &Path, trash_dir: &Path, rel: &str) -> Result<String, String> {
    let p = resolve(dir, rel)?;
    if !p.is_file() {
        return Err(format!("No such file: {rel}"));
    }
    let rel = clean_rel(rel)?.to_string_lossy().replace('\\', "/");
    let trash = trash_dir.join(format!("{}-{}", chrono::Utc::now().format("%Y%m%d%H%M%S%3f"), trash_name(&rel)));
    let _ = std::fs::create_dir_all(trash_dir);
    if std::fs::copy(&p, &trash).is_err() {
        return Err("Couldn't keep a copy of the file, so it wasn't deleted.".into());
    }
    std::fs::remove_file(&p).map_err(|e| e.to_string())?;
    remove_empty_parents(dir, &p);
    Ok(rel)
}

/// Brings back the most recently deleted copy of `rel`.
pub fn restore_file(app: &App, project: &str, rel: &str) -> Result<String, String> {
    crate::themes::flush_templates();
    restore_in(&project_dir(app, project)?, &trash_dir(app, project), rel).map(|r| format!("Restored {project}/{r}"))
}

fn restore_in(dir: &Path, trash_dir: &Path, rel: &str) -> Result<String, String> {
    let p = resolve(dir, rel)?;
    if p.exists() {
        return Err(format!("{rel} exists; delete or move it first."));
    }
    let rel = clean_rel(rel)?.to_string_lossy().replace('\\', "/");
    let suffix = format!("-{}", trash_name(&rel));
    let latest = std::fs::read_dir(trash_dir)
        .map_err(|_| format!("No deleted copy of {rel}."))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(&suffix) && n.len() == 17 + suffix.len())
        .max()
        .ok_or_else(|| format!("No deleted copy of {rel}."))?;
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::rename(trash_dir.join(&latest), &p).map_err(|e| e.to_string())?;
    Ok(rel)
}

/// Moves or renames a file, byte for byte (no retyping, so nothing is lost on the way).
pub fn move_file(app: &App, project: &str, from: &str, to: &str) -> Result<String, String> {
    crate::themes::flush_templates();
    let dir = project_dir(app, project)?;
    move_in(&dir, from, to)?;
    let stale = stale_paths(&dir, &norm_rel(from).unwrap_or_default(), &norm_rel(to).unwrap_or_default());
    Ok(if stale.is_empty() {
        format!("Moved {project}/{from} to {to}. No file in the project names the old path.")
    } else {
        format!("Moved {project}/{from} to {to}. These paths still point at the old place; fix them now (edit_file):\n{}", stale.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"))
    })
}

/// A project-relative path with `.` and `..` worked out; None if it leaves the project.
fn norm_rel(p: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            x => out.push(x),
        }
    }
    Some(out.join("/"))
}

/// `target` as a path relative to the folder `from_dir` ("./x" or "../x").
fn rel_from(from_dir: &str, target: &str) -> String {
    let a: Vec<&str> = from_dir.split('/').filter(|x| !x.is_empty()).collect();
    let b: Vec<&str> = target.split('/').filter(|x| !x.is_empty()).collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let ups = a.len() - common;
    let rest = b[common..].join("/");
    if ups == 0 {
        format!("./{rest}")
    } else {
        format!("{}{rest}", "../".repeat(ups))
    }
}

fn parent_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn strip_ext(p: &str) -> &str {
    match p.rsplit_once('.') {
        Some((stem, ext)) if !ext.contains('/') && !stem.is_empty() && !stem.ends_with('/') => stem,
        _ => p,
    }
}

static QUOTED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"['"`]([^'"`\s]{1,200})['"`]"#).unwrap());

/// After a move from `old` to `new` (project-relative): every quoted path in the project's text
/// files that named the old place, and every relative path in the moved file that no longer
/// reaches its target, as "file:line: "path" → "fix"".
fn stale_paths(dir: &Path, old: &str, new: &str) -> Vec<String> {
    let mut out = Vec::new();
    let has_ext = |s: &str| strip_ext(s.rsplit('/').next().unwrap_or(s)) != s.rsplit('/').next().unwrap_or(s);
    let relative = |s: &str| s.starts_with("./") || s.starts_with("../");
    let exists = |rel: &str| ["", ".js", ".mjs", ".cjs", ".ts", ".json", ".php", ".py"].iter().any(|e| dir.join(format!("{rel}{e}")).is_file());
    for (f, size) in walk(dir, 2000) {
        if size > 1_000_000 || !is_text_path(Path::new(&f)) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join(&f)) else { continue };
        let fdir = parent_of(&f);
        let moved = f == new;
        for (n, line) in text.lines().enumerate() {
            for c in QUOTED.captures_iter(line) {
                let s = &c[1];
                if s.contains("://") || s.starts_with('/') || !s.contains(['/', '.']) {
                    continue;
                }
                if moved {
                    // The moved file's own relative paths start from its new folder now.
                    if !relative(s) {
                        continue;
                    }
                    let (Some(was), Some(now)) = (norm_rel(&format!("{}/{s}", parent_of(old))), norm_rel(&format!("{fdir}/{s}"))) else { continue };
                    if was != now && exists(&was) && !exists(&now) && was != old {
                        out.push(format!("{f}:{}: \"{s}\" → \"{}\"", n + 1, rel_from(fdir, &was)));
                    }
                    continue;
                }
                let tries = if relative(s) { vec![norm_rel(&format!("{fdir}/{s}"))] } else { vec![norm_rel(s), norm_rel(&format!("{fdir}/{s}"))] };
                let hit = tries.into_iter().flatten().any(|r| r == old || (!has_ext(s) && r == strip_ext(old)));
                if hit {
                    let target = if has_ext(s) { new.to_string() } else { strip_ext(new).to_string() };
                    let fix = if relative(s) { rel_from(fdir, &target) } else { target };
                    out.push(format!("{f}:{}: \"{s}\" → \"{fix}\"", n + 1));
                }
            }
            if out.len() >= 40 {
                return out;
            }
        }
    }
    out
}

fn move_in(dir: &Path, from: &str, to: &str) -> Result<(), String> {
    let (a, b) = (resolve(dir, from)?, resolve(dir, to)?);
    if !a.is_file() {
        return Err(format!("No such file: {from}"));
    }
    if b.exists() {
        return Err(format!("{to} already exists."));
    }
    if !is_text_path(&b) && is_text_path(&a) {
        return Err("The new name must keep a text file extension.".into());
    }
    if let Some(parent) = b.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&a, &b).map_err(|e| e.to_string())?;
    remove_empty_parents(dir, &a);
    Ok(())
}

fn remove_empty_parents(base: &Path, file: &Path) {
    let mut d = file.parent();
    while let Some(x) = d {
        if x == base || !x.starts_with(base) || std::fs::remove_dir(x).is_err() {
            break;
        }
        d = x.parent();
    }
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

pub fn create_project(app: &App, kind: &str, project: &str, id: Identity, from_theme: &str, runtime: &str) -> Result<String, String> {
    if kind == "plugin" && !matches!(runtime, "" | "js" | "php" | "none") {
        return Err(format!("runtime “{runtime}”: create_project starts js (sandboxed JavaScript, the default), php or none (a language pack). For node, python, http or wasm, start with js and replace plugin.json and the entry following rustpress_docs plugins."));
    }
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
    // Marks a project an agent started here (not a copy of something installed): call_route may
    // write to its API. Hidden, so agents can't make or copy it, and it never ships.
    let built_here = installed(app, project).is_none();
    let scope_note = if id.scope == "reusable" { "Reusable on any site: no site-specific names, copy or IDs; everything site-specific is an option." } else { "Made for this site only." };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if built_here {
        let _ = std::fs::write(dir.join(BUILT_HERE), "");
    }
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
        "plugin" if runtime != "php" => {
            let mut m = serde_json::json!({"name": name, "version": "1.0.0", "description": desc, "author": author});
            if !id.author_uri.is_empty() {
                m["plugin_uri"] = serde_json::json!(id.author_uri);
            }
            if runtime == "none" {
                m["runtime"] = serde_json::json!("none");
            } else {
                m["runtime"] = serde_json::json!("js");
                m["entry"] = serde_json::json!("plugin.js");
                m["permissions"] = serde_json::json!([]);
                std::fs::write(dir.join("plugin.js"), "const rp = require('rustpress')();\n\n// rp.addFilter('the_content', (content) => content);\n\nrp.run();\n").map_err(|e| e.to_string())?;
            }
            std::fs::write(dir.join("plugin.json"), serde_json::to_string_pretty(&m).unwrap_or_default() + "\n").map_err(|e| e.to_string())?;
            let (files, made) = if runtime == "none" {
                ("- `plugin.json`: header (`runtime: none`: no code)\n- `languages/`: <domain>-<locale>.json packs", "plugin.json")
            } else {
                ("- `plugin.json`: header, runtime js, permissions\n- `plugin.js`: entry: wiring only; logic in small files under lib/", "plugin.json and plugin.js")
            };
            std::fs::write(dir.join("AGENTS.md"), format!("# {name}: <purpose>\n\n## Files\n{files}\n\n## Hooks & routes\n<none yet>\n\n## Data\n<options/meta/tables>\n\n## Permissions\n<declared + why>\n\n## Decisions\n{scope_note}\n\n## Changelog\n- 1.0.0: created\n")).map_err(|e| e.to_string())?;
            Ok(format!("Created plugin project “{project}” with {made}"))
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
        // Hidden files (.env, .git, .next) and installed packages (node_modules) stay out.
        if rel_s.starts_with("__MACOSX") || rel_s.split('/').any(|c| c.starts_with('.') || c == "node_modules") {
            continue;
        }
        let Ok(rel) = clean_rel(&rel_s) else { continue };
        tops.insert(rel.components().next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default());
        // What is actually read counts, not the size the archive claims.
        const MAX: u64 = 256 << 20;
        let mut buf = Vec::new();
        f.by_ref().take((64 << 20).min(MAX - total + 1)).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        total += buf.len() as u64;
        if total > MAX {
            return Err("The archive unpacks to more than 256 MB.".into());
        }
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

/// What an uploaded zip is, from its top-level files: a WordPress theme or plugin, or another
/// site to recreate (its code never runs here).
pub fn import_kind(dir: &Path) -> &'static str {
    let head = |name: &str| -> String {
        let mut s = String::new();
        if let Ok(f) = std::fs::File::open(dir.join(name)) {
            let _ = f.take(64 << 10).read_to_string(&mut s);
        }
        s
    };
    let top: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    let has = |name: &str| top.iter().any(|t| t == name);
    let package = head("package.json");
    let composer = head("composer.json");
    if has("style.css") && head("style.css").contains("Theme Name:") {
        "wordpress theme"
    } else if top.iter().any(|t| t.ends_with(".php") && head(t).contains("Plugin Name:")) {
        "wordpress plugin"
    } else if has("artisan") || composer.contains("laravel/framework") {
        "laravel app"
    } else if package.contains("\"next\"") || top.iter().any(|t| t.starts_with("next.config.")) {
        "next.js app"
    } else if ["\"nuxt\"", "\"astro\"", "\"@sveltejs/kit\"", "\"gatsby\"", "\"react\"", "\"vue\"", "\"svelte\""].iter().any(|d| package.contains(d)) {
        "javascript app"
    } else if !composer.is_empty() || top.iter().any(|t| t.ends_with(".php")) {
        "php app"
    } else if walk(dir, 5000).iter().any(|(f, _)| f.ends_with(".html") || f.ends_with(".htm")) {
        "static html site"
    } else {
        "files"
    }
}

pub fn list_imports(app: &App) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(imports_root(app)) {
        for e in rd.flatten() {
            if !e.path().is_dir() {
                continue;
            }
            let dir = e.path();
            out.push(json!({"import": e.file_name().to_string_lossy(), "kind": import_kind(&dir), "files": walk(&dir, 5000).len()}));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// A reviewer's preview rebuilds assets/build.css; that mustn't count as an edit, or the
    /// propose_install review gate asks for a new review after every review (#29).
    #[test]
    fn rebuilt_css_is_not_an_edit() {
        let d = std::env::temp_dir().join(format!("rp-last-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("assets")).unwrap();
        std::fs::create_dir_all(d.join(".rp-ai")).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let write_old = |rel: &str, text: &str| {
            std::fs::write(d.join(rel), text).unwrap();
            std::fs::File::options().write(true).open(d.join(rel)).unwrap().set_modified(old).unwrap();
        };
        write_old("style.css", "/*\nTheme Name: T\nTailwind: tailwind.css\n*/");
        write_old("tailwind.css", "@import \"tailwindcss\";");
        write_old("index.html", "x");
        assert!(crate::tailwind::input(&d).is_some());
        let edited = super::last_edit(&d);
        assert!(edited > 0 && edited <= old.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64);
        std::fs::write(d.join(crate::tailwind::OUTPUT), "p{}").unwrap();
        // A Rust plugin's module and lock file, rebuilt by check_project.
        write_old("plugin.json", r#"{"runtime":"wasm"}"#);
        write_old("Cargo.toml", "[package]");
        std::fs::create_dir_all(d.join("src")).unwrap();
        write_old("src/lib.rs", "");
        assert_eq!(super::last_edit(&d), edited);
        std::fs::write(d.join("plugin.wasm"), "m").unwrap();
        std::fs::write(d.join("Cargo.lock"), "l").unwrap();
        std::fs::write(d.join(".rp-ai/state"), "x").unwrap();
        assert_eq!(super::last_edit(&d), edited, "a Tailwind build, hidden files and folders aren't edits");
        // A rename keeps the old time: the agent's note catches it.
        std::fs::rename(d.join("index.html"), d.join("about.html")).unwrap();
        assert_eq!(super::last_edit(&d), edited);
        super::mark_edited(&d);
        assert!(super::last_edit(&d) > edited, "a noted change counts");
        std::fs::remove_file(d.join(super::EDITED)).unwrap();
        // Without Tailwind, build.css is an ordinary file the agent writes.
        write_old("style.css", "/*\nTheme Name: T\n*/");
        assert!(super::last_edit(&d) > edited, "build.css of a theme without Tailwind counts");
        std::fs::write(d.join("assets/site.css"), "a{}").unwrap();
        assert!(super::last_edit(&d) > edited, "a real file is");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn uploads_say_what_they_are() {
        let root = std::env::temp_dir().join(format!("rp-kinds-{}", crate::util::random_token(6)));
        let cases: &[(&str, &[(&str, &str)])] = &[
            ("wordpress theme", &[("style.css", "/*\nTheme Name: X\n*/")]),
            ("wordpress plugin", &[("x.php", "<?php\n/*\nPlugin Name: X\n*/")]),
            ("laravel app", &[("artisan", "#!/usr/bin/env php"), ("composer.json", "{}")]),
            ("next.js app", &[("package.json", r#"{"dependencies": {"next": "15", "react": "19"}}"#)]),
            ("javascript app", &[("package.json", r#"{"dependencies": {"vue": "3"}}"#)]),
            ("php app", &[("index.php", "<?php echo 1;")]),
            ("static html site", &[("about/index.html", "<p>Hi</p>"), ("style.css", "body{}")]),
            ("files", &[("notes.txt", "x")]),
        ];
        for (kind, files) in cases {
            let dir = root.join(kind.replace(' ', "-"));
            for (f, text) in *files {
                std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
                std::fs::write(dir.join(f), text).unwrap();
            }
            assert_eq!(super::import_kind(&dir), *kind);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn code_named_like_credentials_is_flagged_frozen() {
        let kept: Vec<String> = ["config.js", "keys/", "secrets.json", ".env", "lib/tokens.PHP", ".eslintrc.js", "node_modules/x/config.js", "data.php"].iter().map(|s| s.to_string()).collect();
        assert_eq!(super::frozen_code(&kept), vec!["config.js".to_string(), "lib/tokens.PHP".to_string()]);
        for (name, visible) in [
            ("lost-password.php", true),
            ("api-key-field.js", true),
            ("password-strength.js", true),
            ("db-password.php", false),
            ("passwords.php", false),
            ("config.js", false),
            ("secrets-form.json", false),
            ("stripe-secret.php", false),
            ("secret-page.php", false),
            ("credentials-template.php", false),
            ("aws-credentials.template.php", false),
            ("db-password.page.php", false),
            ("smtp-password.form.js", false),
            ("api-keys-view.php", false),
            ("stripe-secret-field.php", false),
        ] {
            assert_eq!(super::agent_visible(name), visible, "{name}");
        }
        let note = super::frozen_note(&["config.js".to_string()]);
        assert!(note.contains("config.js") && note.contains("another name"));
    }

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

    #[test]
    fn deleted_files_come_back_and_moves_keep_bytes() {
        let base = std::env::temp_dir().join(format!("rp-ws-{}", crate::util::random_token(8)));
        let (dir, trash) = (base.join("p"), base.join("trash"));
        std::fs::create_dir_all(dir.join("lib/client")).unwrap();
        std::fs::write(dir.join("lib/client/core.js"), "one").unwrap();
        // Move: exact bytes, empty folders tidied, no overwrite.
        move_in(&dir, "lib/client/core.js", "assets/client/core.js").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("assets/client/core.js")).unwrap(), "one");
        assert!(!dir.join("lib").exists());
        std::fs::write(dir.join("x.js"), "x").unwrap();
        assert!(move_in(&dir, "x.js", "assets/client/core.js").is_err());
        assert!(move_in(&dir, "x.js", "../out.js").is_err());
        // Delete keeps a copy; restore brings back the latest one.
        delete_in(&dir, &trash, "assets/client/core.js").unwrap();
        assert!(!dir.join("assets/client/core.js").exists());
        std::fs::create_dir_all(dir.join("assets/client")).unwrap();
        std::fs::write(dir.join("assets/client/core.js"), "two").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        delete_in(&dir, &trash, "assets/client/core.js").unwrap();
        restore_in(&dir, &trash, "assets/client/core.js").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("assets/client/core.js")).unwrap(), "two");
        assert!(restore_in(&dir, &trash, "assets/client/core.js").is_err(), "exists");
        std::fs::remove_file(dir.join("assets/client/core.js")).unwrap();
        restore_in(&dir, &trash, "assets/client/core.js").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("assets/client/core.js")).unwrap(), "one");
        assert!(restore_in(&dir, &trash, "nothing.js").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_move_lists_paths_left_pointing_at_the_old_place() {
        let dir = std::env::temp_dir().join(format!("rp-mv-{}", crate::util::random_token(8)));
        std::fs::create_dir_all(dir.join("lib/client")).unwrap();
        std::fs::write(dir.join("lib/client/index.js"), "const core = require('./core');\n").unwrap();
        std::fs::write(dir.join("lib/client/core.js"), "module.exports = 1;\n").unwrap();
        std::fs::write(dir.join("lib/view.js"), "const a = require('./client/index.js');\nconst b = require('lodash');\n").unwrap();
        std::fs::write(dir.join("plugin.json"), r#"{"entry": "lib/client/index.js"}"#).unwrap();
        move_in(&dir, "lib/client/index.js", "assets/client/index.js").unwrap();
        let mut got = stale_paths(&dir, "lib/client/index.js", "assets/client/index.js");
        got.sort();
        assert_eq!(
            got,
            vec![
                "assets/client/index.js:1: \"./core\" → \"../../lib/client/core\"".to_string(),
                "lib/view.js:1: \"./client/index.js\" → \"../assets/client/index.js\"".to_string(),
                "plugin.json:1: \"lib/client/index.js\" → \"assets/client/index.js\"".to_string(),
            ]
        );
        assert_eq!(rel_from("", "a/b.js"), "./a/b.js");
        assert_eq!(norm_rel("a/../../x"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ------------------------------------------------------------ copies of installed themes and plugins

// A file named like credentials, whatever its kind: config.php, secrets.js, api-keys.json,
// service-account.json, private.pem, keys.php. (Not settings.php or auth.php: those are code.)
static CREDENTIALS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^(wp-)?(config|secrets?|credentials?|keys?|api[-_]?keys?|service[-_]?account|private[-_]?key|passwords?|tokens?)(\.[a-z0-9]+)+$|(^|[-_.])(secrets?|credentials?|api[-_]?keys?|service[-_]?account|private[-_]?key|passwords?)([-_.])|(secrets?|credentials?)[-_.]").unwrap()
});

/// Whether a (lowercase) file name looks like it holds credentials. Code for a screen or form
/// about them (lost-password.php, api-key-field.js, password-strength.js) doesn't: it names what
/// the page is for. A bare credentials name (config.js, passwords.php, db-password.php) does.
fn credentials_name(file: &str, code: bool) -> bool {
    static UI: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(^|[-_])(lost|reset|forgot|forgotten|change|form|field|fields|strength|meter|toggle|input|validate|validation|validator|policy|protected|protection|modal|hint|notice|prompt|confirm)([-_.])").unwrap()
    });
    static BARE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^(wp-)?(config|secrets?|credentials?|keys?|api[-_]?keys?|service[-_]?account|private[-_]?key|passwords?|tokens?)(\.[a-z0-9]+)+$").unwrap());
    // `secret`, `credential` and service accounts stay private whatever else the name says (as
    // in imports: wpmigrate::private_name).
    let always = file.contains("secret") || file.contains("credential") || file.contains("service-account") || file.contains("service_account");
    CREDENTIALS.is_match(file) && !(code && !always && !BARE.is_match(file) && UI.is_match(file))
}

/// Whether an agent may see a file of an installed theme or plugin (read it, or get it in a
/// workspace copy): code, templates, manifests, translations and images/fonts, and only when its
/// name doesn't look like settings or credentials. Everything else (config.*, keys, .env, data
/// files, databases, logs, hidden files, node_modules, vendor) stays with the installed copy and
/// is kept when a workspace copy is installed over it.
pub fn agent_visible(rel: &str) -> bool {
    // Judge the path the file is actually read from (` config.php` reads `config.php`).
    let Ok(cleaned) = clean_rel_depth(rel, 32) else { return false };
    let cleaned = cleaned.to_string_lossy().replace('\\', "/");
    let rel = cleaned.as_str();
    let segs: Vec<&str> = rel.split('/').collect();
    if rel.is_empty() || rel.starts_with('/') || segs.iter().any(|seg| seg.is_empty() || *seg == ".." || seg.starts_with('.') || *seg == "node_modules") || segs.first() == Some(&"vendor") {
        return false;
    }
    let file = segs.last().copied().unwrap_or(rel).to_ascii_lowercase();
    let ext = file.rsplit('.').next().unwrap_or("");
    let manifests = [
        "plugin.json",
        "theme.json",
        "package.json",
        "package-lock.json",
        "composer.json",
        "composer.lock",
        "block.json",
        "theme-options.json",
        "cargo.toml",
        "cargo.lock",
        "requirements.txt",
        "readme.txt",
        "license.txt",
        "license",
        "tsconfig.json",
    ];
    if manifests.contains(&file.as_str()) {
        return true;
    }
    let code = ["php", "js", "mjs", "cjs", "ts", "tsx", "jsx", "css", "scss", "sass", "less", "html", "htm", "twig", "py", "rs", "rb", "go", "wat", "svg", "md", "mdx", "vue", "svelte", "astro"];
    if credentials_name(&file, code.contains(&ext)) {
        return false;
    }
    let assets = ["png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "woff", "woff2", "ttf", "otf", "eot", "wasm"];
    // Translations: languages/<domain>-<locale>.json, .po, .pot. Other data (json, yml, ini, txt,
    // csv, xml, env, databases, logs) is the plugin's settings or records: private.
    let translation = segs.first() == Some(&"languages") && ["json", "po", "pot"].contains(&ext);
    code.contains(&ext) || assets.contains(&ext) || translation
}

/// Folders kept whole with the installed copy (never walked into).
fn private_dir(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules"
}

/// The files of `dir` an agent may see, sorted; an error rather than a partial list.
pub fn walk_visible(dir: &Path, limit: usize) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_string();
            if ft.is_symlink() || (ft.is_dir() && (private_dir(&name) || (d == dir && name == "vendor"))) {
                continue;
            }
            let p = e.path();
            if ft.is_dir() {
                stack.push(p);
            } else if !ft.is_file() {
                // FIFOs, sockets and devices are never listed (reading one could hang).
                continue;
            } else if let Ok(rel) = p.strip_prefix(dir) {
                let rel = rel.to_string_lossy().replace('\\', "/");
                if agent_visible(&rel) {
                    out.push(rel);
                    if out.len() > limit {
                        return Err(format!("more than {limit} files"));
                    }
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

/// What stays with the installed copy: private files, and private folders as a whole
/// (`node_modules/`, `.git/`, ending in `/`).
fn private_entries(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_string();
            let p = e.path();
            let Ok(rel) = p.strip_prefix(dir) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if ft.is_dir() && !ft.is_symlink() {
                if private_dir(&name) || (d == dir && name == "vendor") {
                    out.push(format!("{rel}/"));
                } else {
                    stack.push(p);
                }
            } else if rel != ".rp-ai" && !agent_visible(&rel) {
                out.push(rel);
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
    let plugin = (p.join("plugin.json").is_file() || (p.is_dir() && crate::plugins::read_manifest(&p).is_some())).then(|| ("plugin", p));
    let theme = t.join("style.css").is_file().then(|| ("theme", t));
    // A workspace project is compared with the installed one of its own kind (a theme and a
    // plugin may share a name).
    match project_dir(app, project).ok().filter(|d| d.is_dir()).map(|d| project_kind(&d)) {
        Some("theme") => theme,
        Some(_) => plugin,
        None => plugin.or(theme),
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

/// Copy an installed theme or plugin into the workspace as a project of the same name (the files
/// an agent may see; the rest stay where they are and are kept on install). `replace` starts the
/// project over from the installed version.
pub fn copy_installed(app: &App, project: &str, replace: bool) -> Result<String, String> {
    let dest = project_dir(app, project)?;
    let (kind, src) = installed(app, project).ok_or_else(|| format!("No installed theme or plugin “{project}”."))?;
    let files = walk_visible(&src, MAX_PROJECT_FILES).map_err(|e| format!("“{project}” has {e} an agent works on, too many for the workspace."))?;
    let bytes: u64 = files.iter().filter_map(|f| std::fs::metadata(src.join(f)).ok()).map(|m| m.len()).sum();
    if bytes > MAX_PROJECT_BYTES {
        return Err(format!("“{project}” is too big for the workspace ({} MB).", bytes >> 20));
    }
    if dest.exists() {
        if !replace {
            return Err(format!("The workspace already has “{project}”. Pass replace: true to start it over from the installed version (its workspace changes are lost)."));
        }
        std::fs::remove_dir_all(&dest).map_err(|e| e.to_string())?;
    }
    for rel in &files {
        let to = dest.join(rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(src.join(rel), &to).map_err(|e| format!("{rel}: {e}"))?;
    }
    let kept = private_entries(&src);
    let version = installed_version(kind, &src);
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    write_origin(&dest, kind, &version, &file_hashes(&src).unwrap_or_default(), &[])?;
    let mut msg = format!("Copied the installed {kind} “{project}”{} into the workspace ({} files).", if version.is_empty() { String::new() } else { format!(" {version}") }, files.len());
    if !kept.is_empty() {
        msg.push_str(&format!(
            " {} settings, data or dependency entries stay with the installed copy and are kept when you install: {}.",
            kept.len(),
            kept.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        ));
        let frozen = frozen_code(&kept);
        if !frozen.is_empty() {
            msg.push_str(&format!(" {}", frozen_note(&frozen)));
        }
    }
    Ok(msg)
}

/// Fingerprints of the files an agent may see (None when there are too many to compare). A file
/// whose size and time haven't changed isn't read again.
pub fn file_hashes(dir: &Path) -> Option<std::collections::BTreeMap<String, String>> {
    static SEEN: std::sync::LazyLock<parking_lot::Mutex<HashMap<PathBuf, (std::time::SystemTime, u64, String)>>> = std::sync::LazyLock::new(Default::default);
    let files = walk_visible(dir, 5000).ok()?;
    let mut out = std::collections::BTreeMap::new();
    for rel in files {
        let p = dir.join(&rel);
        let Ok(m) = std::fs::metadata(&p) else { continue };
        let (t, len) = (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len());
        if let Some((st, sl, h)) = SEEN.lock().get(&p) {
            if *st == t && *sl == len {
                out.insert(rel, h.clone());
                continue;
            }
        }
        let Ok(data) = std::fs::read(&p) else { continue };
        let h = crate::util::sha256_hex(&data);
        let mut seen = SEEN.lock();
        if seen.len() > 50_000 {
            seen.clear();
        }
        seen.insert(p, (t, len, h.clone()));
        out.insert(rel, h);
    }
    Some(out)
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
const BUILT_HERE: &str = ".rp-built-here";

/// A plugin project an agent created in this workspace (not a copy of an installed one).
pub fn built_here(app: &App, project: &str) -> bool {
    project_dir(app, project).is_ok_and(|d| d.join(BUILT_HERE).is_file())
}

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
        // Made before copies were recorded: from now on the installed version is the base, and
        // where the two differ is said once (no guessing which side changed).
        let (live, ws) = (file_hashes(&src)?, file_hashes(&dest)?);
        let _ = write_origin(&dest, kind, &installed_version(kind, &src), &live, &[]);
        let differ: Vec<&String> = live.keys().chain(ws.keys()).collect::<std::collections::BTreeSet<_>>().into_iter().filter(|f| live.get(*f) != ws.get(*f)).collect();
        return (!differ.is_empty()).then(|| format!("Note: the workspace copy of “{project}” differs from the installed one in {} (there's no record of which side changed). If those differences are the owner's edits to the installed version, bring them in (read_installed_file, then write_file) before proposing an install.", differ.iter().take(10).map(|f| f.as_str()).collect::<Vec<_>>().join(", ")));
    };
    // Names from the record are checked like any path an agent gives.
    let mut base: std::collections::BTreeMap<String, String> = serde_json::from_value::<std::collections::BTreeMap<String, String>>(origin["files"].clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, _)| clean_rel(k).is_ok() && agent_visible(k))
        .collect();
    let mut conflicts: Vec<String> = serde_json::from_value::<Vec<String>>(origin["conflicts"].clone()).unwrap_or_default().into_iter().filter(|k| clean_rel(k).is_ok()).collect();
    let (Some(live), Some(ws)) = (file_hashes(&src), file_hashes(&dest)) else {
        return Some(format!("Note: “{project}” has too many files to compare the workspace copy with the installed one."));
    };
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
        out.push(format!(
            "Note: the installed “{project}” was changed outside the workspace{versions}; brought those changes into your copy: {}.",
            pulled.iter().take(15).cloned().collect::<Vec<_>>().join(", ")
        ));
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
    let rel = rel.trim().trim_start_matches("./");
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
    (file_hashes(&src).is_some_and(|h| h != base)).then(|| format!("The installed “{project}” changed since the workspace copy was last brought up to date."))
}

/// Code files among the private entries (`config.js`, `keys.php`): named like credentials, so
/// agents never see them and installs keep the installed copy. Their code never changes.
pub fn frozen_code(kept: &[String]) -> Vec<String> {
    let code = ["php", "js", "mjs", "cjs", "ts", "tsx", "jsx", "css", "scss", "py", "rb", "go", "rs", "html", "htm", "twig", "vue", "svelte", "svg", "md", "wat"];
    kept.iter()
        .filter(|r| {
            let file = r.rsplit('/').next().unwrap_or(r).to_ascii_lowercase();
            !r.ends_with('/')
                && !r.split('/').any(|s| s.starts_with('.') || s == "node_modules" || s == "vendor")
                && code.contains(&file.rsplit('.').next().unwrap_or(""))
                && credentials_name(&file, true)
        })
        .cloned()
        .collect()
}

/// What an agent must know about `frozen_code`.
pub fn frozen_note(frozen: &[String]) -> String {
    format!(
        "Warning: {} named like credentials: you can't see or change {}, and installing keeps the installed version, so the plugin goes on running that code. To change it, move the code into a file with another name (not config, secrets, keys, tokens…) and update the imports; secrets belong in the plugin's settings.",
        frozen.iter().take(8).cloned().collect::<Vec<_>>().join(", "),
        if frozen.len() == 1 { "it" } else { "them" }
    )
}

/// The private entries of an installed theme or plugin (for check_project).
pub fn installed_private(app: &App, project: &str) -> Vec<String> {
    installed(app, project).map(|(_, dir)| private_entries(&dir)).unwrap_or_default()
}

/// Move an installed folder's private files and folders aside (into `aside`) before it is
/// replaced. All or nothing: if one can't be moved, the ones moved go back and it's an error, so
/// the installed folder is never removed with its settings still in it.
pub fn keep_private(installed_dir: &Path, aside: &Path) -> Result<usize, String> {
    let entries = private_entries(installed_dir);
    let mut moved = Vec::new();
    for rel in &entries {
        let rel = rel.trim_end_matches('/');
        let to = aside.join(rel);
        let res = to.parent().map(std::fs::create_dir_all).transpose().and_then(|_| std::fs::rename(installed_dir.join(rel), &to));
        match res {
            Ok(_) => moved.push(rel.to_string()),
            Err(e) => {
                for m in &moved {
                    let _ = std::fs::rename(aside.join(m), installed_dir.join(m));
                }
                return Err(format!("Couldn't set aside {rel} to keep it ({e}); nothing was changed."));
            }
        }
    }
    Ok(moved.len())
}

/// Put what was set aside back into the new folder (the installed settings win over a file of the
/// same name in the new copy). The aside folder is removed only once it is empty.
pub fn restore_private(dir: &Path, aside: &Path) -> Result<(), String> {
    if !aside.is_dir() {
        return Ok(());
    }
    let mut failed = Vec::new();
    // Top-level entries of the aside folder mirror the installed paths: walk it like the original.
    for rel in private_entries(aside).into_iter().chain(walk_visible(aside, 100_000).unwrap_or_default()) {
        let rel = rel.trim_end_matches('/').to_string();
        let to = dir.join(&rel);
        if to.is_dir() {
            let _ = std::fs::remove_dir_all(&to);
        } else if to.exists() {
            let _ = std::fs::remove_file(&to);
        }
        let ok = to.parent().map(std::fs::create_dir_all).transpose().is_ok() && std::fs::rename(aside.join(&rel), &to).is_ok();
        if !ok {
            failed.push(rel);
        }
    }
    if failed.is_empty() {
        let _ = std::fs::remove_dir_all(aside);
        Ok(())
    } else {
        Err(format!("Couldn't put back {} (still kept in {}).", failed.join(", "), aside.display()))
    }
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

// ------------------------------------------------------------ translations and merging for agents

/// Text a theme or plugin marks for translation: `__('…')`, `_e`, `_x`, `_n`, `esc_html__` and
/// friends in PHP, `wp.__('…')` in JavaScript, `{{ __("…") }}` in templates, `__("…")` in Python.
pub fn translatable_strings(dir: &Path) -> std::collections::BTreeSet<String> {
    static SQ: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"\b(?:__|_e|_x|_n|esc_html__|esc_html_e|esc_attr__|esc_attr_e|esc_html_x|esc_attr_x)\(\s*'((?:\\.|[^'\\])*)'"#).unwrap());
    static DQ: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"\b(?:__|_e|_x|_n|esc_html__|esc_html_e|esc_attr__|esc_attr_e|esc_html_x|esc_attr_x)\(\s*"((?:\\.|[^"\\])*)""#).unwrap());
    let mut out = std::collections::BTreeSet::new();
    for rel in walk_visible(dir, 5000).unwrap_or_default() {
        if !["php", "js", "mjs", "cjs", "ts", "html", "htm", "twig", "py"].iter().any(|e| rel.ends_with(&format!(".{e}"))) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join(&rel)) else { continue };
        for re in [&*SQ, &*DQ] {
            for c in re.captures_iter(&text) {
                let s = c[1].replace("\\'", "'").replace("\\\"", "\"");
                if !s.is_empty() && s.len() <= 500 {
                    out.insert(s);
                }
                if out.len() >= 5000 {
                    return out;
                }
            }
        }
    }
    out
}

/// How a workspace copy differs from the installed theme or plugin: the files that differ, or
/// one file's line diff (installed → workspace), plus the conflicts still to merge.
pub fn compare_installed(app: &App, project: &str, path: &str) -> Result<String, String> {
    let dest = project_dir(app, project)?;
    if !dest.is_dir() {
        return Err(format!("No project “{project}” in the workspace."));
    }
    let (kind, src) = installed(app, project).ok_or_else(|| format!("“{project}” isn't installed, so there's nothing to compare with."))?;
    let conflicts: Vec<String> = read_origin(&dest).and_then(|o| serde_json::from_value(o["conflicts"].clone()).ok()).unwrap_or_default();
    let mut out = String::new();
    if !conflicts.is_empty() {
        out.push_str(&format!("Changed on both sides, to merge: {}\n\n", conflicts.join(", ")));
    }
    if !path.trim().is_empty() {
        let rel = clean_rel(path)?.to_string_lossy().replace('\\', "/");
        if !agent_visible(&rel) {
            return Err(format!(
                "“{rel}” is named like a settings, credentials or data file: it stays private with the installed copy and installs never replace it. Code belongs in a file with another name."
            ));
        }
        // Through resolve(): no links anywhere along either path.
        let live = resolve(&src, &rel).ok().and_then(|p| std::fs::read_to_string(p).ok());
        let mine = resolve(&dest, &rel).ok().and_then(|p| std::fs::read_to_string(p).ok());
        out.push_str(&match (live, mine) {
            (None, None) => format!("Neither copy has {rel}."),
            (Some(_), None) => format!("{rel} is only in the installed {kind}; take it with take_installed_file or read it with read_installed_file."),
            (None, Some(_)) => format!("{rel} is only in the workspace copy (new)."),
            (Some(a), Some(b)) if a == b => format!("{rel} is the same in both."),
            (Some(a), Some(b)) => format!("--- installed {rel}\n+++ workspace {rel}\n{}", crate::ai::changes::line_diff(&a, &b)),
        });
        return Ok(out);
    }
    let (live, mine) = (file_hashes(&src).ok_or("too many files to compare")?, file_hashes(&dest).ok_or("too many files to compare")?);
    let names: std::collections::BTreeSet<&String> = live.keys().chain(mine.keys()).collect();
    let mut rows = Vec::new();
    for n in names {
        match (live.get(n), mine.get(n)) {
            (Some(a), Some(b)) if a != b => rows.push(format!("changed  {n}")),
            (Some(_), None) => rows.push(format!("only installed  {n}")),
            (None, Some(_)) => rows.push(format!("only workspace  {n}")),
            _ => {}
        }
    }
    if rows.is_empty() {
        out.push_str(&format!("The workspace copy matches the installed {kind}."));
    } else {
        out.push_str(&format!("{} files differ (pass path for a line diff):\n{}", rows.len(), rows.join("\n")));
    }
    Ok(out)
}

/// Replace a workspace file with the installed one (resolving a conflict in favour of the
/// installed version, or bringing a file back).
pub fn take_installed_file(app: &App, project: &str, path: &str) -> Result<String, String> {
    let dest = project_dir(app, project)?;
    let (_, src) = installed(app, project).ok_or_else(|| format!("“{project}” isn't installed."))?;
    let rel = clean_rel(path)?.to_string_lossy().replace('\\', "/");
    if !agent_visible(&rel) {
        return Err(format!(
            "“{rel}” is named like a settings, credentials or data file: it stays private with the installed copy and installs never replace it. Code belongs in a file with another name."
        ));
    }
    let from = resolve(&src, &rel)?;
    if !from.is_file() {
        return Err(format!("The installed copy has no file {rel}."));
    }
    let to = resolve(&dest, &rel)?;
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    std::fs::copy(&from, &to).map_err(|e| e.to_string())?;
    resolved(app, project, &rel);
    Ok(format!("{rel} in the workspace now matches the installed version."))
}
