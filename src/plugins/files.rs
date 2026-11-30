//! Private files for plugins: invoices, digital downloads, exports, generated images, caches of
//! fetched data. Each plugin gets its own folder, `rp-content/plugin-files/<slug>/`, which is
//! never served directly; a plugin hands a file to a visitor from one of its pages or routes
//! (`{"file": "invoices/42.pdf"}`) after its own checks (bought it? signed in?).
//!
//! Host operations (no permission needed: a plugin only reaches its own folder):
//! `file_put {path, data | data_base64}`, `file_get {path, base64}`, `file_delete {path}`,
//! `file_list {prefix}`, `file_exists {path}`. Paths are relative, made of letters, digits,
//! `.`, `-` and `_` (folders with `/`), at most 8 levels deep. Limits: 50 MB a file, 2 GB a plugin
//! (`plugin_files_quota_mb` option), 10 MB read through the API at once.

use crate::app::App;
use base64::Engine;
use serde_json::{json, Value};
use std::path::PathBuf;

const MAX_FILE: usize = 50 << 20;
const MAX_READ: u64 = 10 << 20;
/// A file handed to a visitor is read into memory: keep it to what the server can hold.
const MAX_SEND: u64 = 512 << 20;

pub fn root(app: &App) -> PathBuf {
    app.cfg.content_path().join("plugin-files")
}

fn slug_ok(slug: &str) -> bool {
    !slug.is_empty() && slug.len() <= 100 && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !slug.starts_with('-')
}

pub fn dir(app: &App, slug: &str) -> Option<PathBuf> {
    slug_ok(slug).then(|| root(app).join(slug))
}

/// A safe relative path inside the plugin's folder.
pub fn clean(path: &str) -> Result<String, String> {
    let p = path.trim().trim_matches('/');
    if p.is_empty() || p.len() > 300 {
        return Err("Give a file path (up to 300 characters).".into());
    }
    let segs: Vec<&str> = p.split('/').collect();
    if segs.len() > 8 {
        return Err("At most 8 folders deep.".into());
    }
    for s in &segs {
        if s.is_empty() || s.starts_with('.') || s.len() > 120 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
            return Err(format!("“{path}” isn't a valid file path: use letters, digits, . - and _, with / between folders."));
        }
    }
    Ok(segs.join("/"))
}

fn quota(app: &App) -> u64 {
    (app.opt_i64("plugin_files_quota_mb", 2048).max(1) as u64) << 20
}

/// Total size of a folder (files only, no symlinks followed).
pub fn size_of(dir: &std::path::Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                total += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    total
}

/// The file's path on disk, refusing anything that resolves outside the folder (symlinks).
fn resolve(app: &App, slug: &str, path: &str) -> Result<PathBuf, String> {
    let base = dir(app, slug).ok_or("Bad plugin.")?;
    let rel = clean(path)?;
    let full = base.join(&rel);
    // Every existing part must be a real folder or file, never a link.
    let mut cur = base.clone();
    for seg in rel.split('/') {
        cur = cur.join(seg);
        if let Ok(m) = std::fs::symlink_metadata(&cur) {
            if m.file_type().is_symlink() {
                return Err("That path isn't allowed.".into());
            }
        }
    }
    Ok(full)
}

pub fn plugin_op(app: &App, slug: &str, op: &Value) -> Value {
    match run(app, slug, op) {
        Ok(v) => v,
        Err(e) => json!({"error": e}),
    }
}

fn run(app: &App, slug: &str, op: &Value) -> Result<Value, String> {
    let path = op["path"].as_str().unwrap_or("");
    match op["op"].as_str().unwrap_or("") {
        "file_put" => {
            let data: Vec<u8> = match (op["data_base64"].as_str(), &op["data"]) {
                (Some(b), _) => base64::engine::general_purpose::STANDARD.decode(b.trim()).map_err(|_| "data_base64 isn't valid base64.".to_string())?,
                (None, Value::String(s)) => s.as_bytes().to_vec(),
                (None, Value::Null) => return Err("Give data or data_base64.".into()),
                (None, other) => other.to_string().into_bytes(),
            };
            if data.len() > MAX_FILE {
                return Err("A file can be at most 50 MB.".into());
            }
            let full = resolve(app, slug, path)?;
            let base = dir(app, slug).ok_or("Bad plugin.")?;
            let old = std::fs::metadata(&full).map(|m| m.len()).unwrap_or(0);
            if size_of(&base).saturating_sub(old) + data.len() as u64 > quota(app) {
                return Err(format!("The plugin's files would pass its quota of {}.", crate::util::size_format(quota(app))));
            }
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            // Write beside it and rename, so a reader never sees half a file.
            let tmp = full.with_extension(format!("tmp-{}", crate::util::random_token(8)));
            std::fs::write(&tmp, &data).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &full).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                e.to_string()
            })?;
            Ok(json!({"ok": true, "size": data.len()}))
        }
        "file_get" => {
            let full = resolve(app, slug, path)?;
            let m = std::fs::metadata(&full).map_err(|_| "No such file.".to_string())?;
            if !m.is_file() {
                return Err("No such file.".into());
            }
            if m.len() > MAX_READ {
                return Err("The file is larger than 10 MB; send it to the visitor with {\"file\": …} instead of reading it.".into());
            }
            let bytes = std::fs::read(&full).map_err(|e| e.to_string())?;
            if op["base64"] == true {
                Ok(json!({"data_base64": base64::engine::general_purpose::STANDARD.encode(&bytes), "size": bytes.len()}))
            } else {
                match String::from_utf8(bytes) {
                    Ok(s) => Ok(json!({"data": s, "size": m.len()})),
                    Err(_) => Err("The file isn't text; read it with base64: true.".into()),
                }
            }
        }
        "file_exists" => Ok(json!({"value": resolve(app, slug, path).map(|f| f.is_file()).unwrap_or(false)})),
        "file_delete" => {
            let full = resolve(app, slug, path)?;
            let existed = full.is_file() && std::fs::remove_file(&full).is_ok();
            // Empty folders left behind go too.
            let base = dir(app, slug).ok_or("Bad plugin.")?;
            let mut d = full.parent().map(|p| p.to_path_buf());
            while let Some(p) = d {
                if p == base || std::fs::remove_dir(&p).is_err() {
                    break;
                }
                d = p.parent().map(|x| x.to_path_buf());
            }
            Ok(json!({"deleted": existed}))
        }
        "file_list" => {
            let base = dir(app, slug).ok_or("Bad plugin.")?;
            let prefix = op["prefix"].as_str().unwrap_or("").trim_matches('/').to_string();
            let mut out = Vec::new();
            let mut stack = vec![base.clone()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let Ok(ft) = e.file_type() else { continue };
                    let p = e.path();
                    if ft.is_dir() {
                        stack.push(p);
                    } else if ft.is_file() {
                        let rel = p.strip_prefix(&base).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                        if rel.contains(".tmp-") || !rel.starts_with(&prefix) {
                            continue;
                        }
                        let m = e.metadata().ok();
                        out.push(json!({"path": rel, "size": m.as_ref().map(|m| m.len()).unwrap_or(0), "modified": m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)}));
                        if out.len() >= 5000 {
                            return Ok(json!({"files": out, "truncated": true}));
                        }
                    }
                }
            }
            out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
            Ok(json!({"files": out}))
        }
        other => Err(format!("Unknown operation {other}.")),
    }
}

/// A plugin page or route answered `{"file": "…"}`: the file from the plugin's folder, with a
/// content type from its name (or the plugin's), downloaded under `download_name` unless `inline`.
pub fn response(app: &App, slug: &str, res: &serde_json::Map<String, Value>, status: u16) -> Result<crate::http::Resp, String> {
    let path = res.get("file").and_then(|f| f.as_str()).unwrap_or("");
    let full = resolve(app, slug, path)?;
    let m = std::fs::metadata(&full).map_err(|_| format!("The plugin's file {path} doesn't exist."))?;
    if !m.is_file() || m.len() > MAX_SEND {
        return Err(format!("The plugin's file {path} can't be sent."));
    }
    let bytes = std::fs::read(&full).map_err(|e| e.to_string())?;
    let ctype = mime_guess::from_path(&full).first_or_octet_stream().to_string();
    // Never let a stored file run as a page on the site's address.
    let ctype = if ctype.contains("html") || ctype.contains("xml") || ctype.contains("javascript") || ctype.contains("svg") { "application/octet-stream".to_string() } else { ctype };
    let name = res.get("download_name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| full.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "download".into()));
    let ascii: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).take(150).collect();
    let inline = res.get("inline") == Some(&json!(true)) && (ctype.starts_with("image/") || ctype == "application/pdf" || ctype.starts_with("video/") || ctype.starts_with("audio/"));
    let disposition = format!("{}; filename=\"{ascii}\"; filename*=UTF-8''{}", if inline { "inline" } else { "attachment" }, crate::util::url_encode(&name.chars().take(150).collect::<String>()));
    Ok(crate::http::Resp::new(status, &ctype, bytes).header("Content-Disposition", &disposition).header("X-Content-Type-Options", "nosniff").header("Cache-Control", "private, no-store"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn paths() {
        assert_eq!(super::clean("invoices/2026/42.pdf").unwrap(), "invoices/2026/42.pdf");
        assert_eq!(super::clean("/a.txt/").unwrap(), "a.txt");
        for bad in ["", "../x", "a/../b", ".env", "a/.git/x", "a b", "a//b", "a\\b", "x\0y"] {
            assert!(super::clean(bad).is_err(), "{bad:?}");
        }
    }
}
