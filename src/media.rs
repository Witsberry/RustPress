//! Media uploads (file.php, media.php, wp_handle_upload, wp_insert_attachment).

use crate::app::{current_user_id, App};
use crate::hooks;
use crate::posts::{Post, PostInput};
use crate::util;
use serde_json::json;

/// File types users may upload (get_allowed_mime_types, without executables or scripts).
const ALLOWED: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "avif", "ico", "heic", "svg", "pdf", "doc", "docx", "ppt", "pptx", "xls", "xlsx", "odt", "ods", "txt", "csv", "rtf",
    "mp3", "m4a", "ogg", "wav", "flac", "mp4", "m4v", "mov", "webm", "ogv", "zip", "gz", "json", "vtt",
];

pub fn upload(app: &App, filename: &str, data: &[u8], title: Option<&str>, parent: i64) -> Result<i64, String> {
    let original = std::path::Path::new(filename).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let (stem, ext) = match original.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), e.to_lowercase()),
        None => (original.clone(), String::new()),
    };
    let unfiltered = app.user_can(current_user_id(), "unfiltered_upload", None) || crate::app::ctx().plugin.is_some();
    if !ALLOWED.contains(&ext.as_str()) && !unfiltered {
        return Err("Sorry, you are not allowed to upload this file type.".into());
    }
    if ext == "svg" && !unfiltered {
        return Err("Sorry, you are not allowed to upload this file type.".into());
    }
    let max = app.opt_i64("upload_max_bytes", 64 << 20);
    if data.len() as i64 > max {
        return Err(format!("The uploaded file exceeds the maximum upload size of {}.", util::size_format(max as u64)));
    }
    let safe_stem = util::sanitize_title(&stem);
    let safe_stem = if safe_stem.is_empty() { "file".to_string() } else { safe_stem };
    let now = util::now_local(app.gmt_offset());
    let sub = if app.opt("uploads_use_yearmonth_folders") == "0" { String::new() } else { now.format("%Y/%m").to_string() };
    let dir = app.cfg.uploads_dir().join(&sub);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // wp_unique_filename()
    let mut name = if ext.is_empty() { safe_stem.clone() } else { format!("{safe_stem}.{ext}") };
    let mut n = 1;
    while dir.join(&name).exists() {
        name = if ext.is_empty() { format!("{safe_stem}-{n}") } else { format!("{safe_stem}-{n}.{ext}") };
        n += 1;
    }
    std::fs::write(dir.join(&name), data).map_err(|e| format!("The uploaded file could not be moved: {e}"))?;
    let rel = if sub.is_empty() { name.clone() } else { format!("{sub}/{name}") };
    let mime = mime_guess::from_ext(&ext).first_or_octet_stream().to_string();
    let title = title.map(String::from).unwrap_or_else(|| stem.replace(['-', '_'], " "));
    let url = app.content_url(&format!("uploads/{rel}"));
    let id = app.save_post(PostInput {
        post_type: Some("attachment".into()),
        title: Some(title),
        status: Some("inherit".into()),
        mime_type: Some(mime.clone()),
        parent: Some(parent),
        guid: Some(url),
        name: Some(safe_stem.clone()),
        ..Default::default()
    })?;
    app.set_post_meta(id, "_wp_attached_file", &rel);
    let mut meta = json!({"file": rel, "filesize": data.len()});
    if mime.starts_with("image/") {
        if let Ok(size) = imagesize::blob_size(data) {
            meta["width"] = json!(size.width);
            meta["height"] = json!(size.height);
        }
    }
    app.set_post_meta(id, "_wp_attachment_metadata", &util::php_serialize(&meta));
    hooks::do_action(app, "add_attachment", &[json!(id)]);
    Ok(id)
}

/// wp_get_attachment_url()
pub fn attachment_url(app: &App, p: &Post) -> String {
    let rel = app.post_meta(p.id, "_wp_attached_file");
    if rel.is_empty() {
        return p.guid.clone();
    }
    app.content_url(&format!("uploads/{rel}"))
}

pub fn metadata(app: &App, id: i64) -> serde_json::Value {
    match util::maybe_unserialize(&app.post_meta(id, "_wp_attachment_metadata")) { v @ serde_json::Value::Object(_) => v, _ => json!({}) }
}

pub fn delete_files(app: &App, p: &Post) {
    let rel = app.post_meta(p.id, "_wp_attached_file");
    if !rel.is_empty() && !rel.contains("..") {
        let _ = std::fs::remove_file(app.cfg.uploads_dir().join(rel));
    }
}

/// Serve a file from rp-content/uploads or a theme folder (what the web server does ).
pub fn serve_static(app: &App, path: &str) -> Option<crate::http::Resp> {
    let rel = path.strip_prefix("/rp-content/").or_else(|| path.strip_prefix("/wp-content/"))?;
    if rel.contains("..") || rel.contains('\0') {
        return None;
    }
    // Workspace files (AI drafts) are only served to administrators previewing a theme.
    let workspace = rel.starts_with("ai-workspace/") && crate::app::current_user_id() > 0 && app.current_user_can("manage_options");
    let allowed = rel.starts_with("uploads/") || rel.starts_with("themes/") || workspace || (rel.starts_with("plugins/") && rel.contains("/assets/"));
    if !allowed {
        return None;
    }
    let file = app.cfg.content_path().join(rel);
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if ["php", "toml", "sqlite", "db", "json", "wat", "wasm", "py", "rb", "sh", "js"].contains(&ext.as_str()) && !rel.starts_with("uploads/") && !(ext == "js" && (rel.starts_with("themes/") || workspace || rel.contains("/assets/"))) {
        return None;
    }
    if !file.is_file() {
        return None;
    }
    let data = std::fs::read(&file).ok()?;
    let mime = mime_guess::from_path(&file).first_or_octet_stream().to_string();
    let mut r = crate::http::Resp::new(200, &mime, data).header("Cache-Control", if workspace { "no-store" } else { "public, max-age=3600" });
    if rel.starts_with("uploads/") {
        // Uploaded files are content, never scripts that run in the site's origin.
        r = r.header("X-Content-Type-Options", "nosniff");
        if ext == "svg" || ext == "html" {
            r = r.header("Content-Security-Policy", "script-src 'none'");
        }
    }
    Some(r)
}
