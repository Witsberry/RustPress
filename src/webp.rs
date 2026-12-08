//! WebP for uploaded images (Settings › Media): JPEG and PNG uploads saved as lossy WebP
//! (libwebp), existing ones converted in the background, and `image_convert` for plugins.
//!
//! Converting an existing image writes the WebP and its sizes, points the attachment at them,
//! rewrites links to the old files in posts and post meta (builder data included), tells storage
//! plugins (`rp_attachment_files_changed`), and only then deletes the old files (the original is
//! kept as `original_image` when the owner asks). An image whose WebP wouldn't be smaller is
//! left as it is.

use crate::app::App;
use crate::db::Val;
use serde_json::{json, Value};

/// Options (Settings › Media).
pub const ON: &str = "rp_webp_uploads";
pub const QUALITY: &str = "rp_webp_quality";
pub const KEEP: &str = "rp_webp_keep_originals";
/// The background conversion's progress: {"after", "converted", "skipped", "saved", "running"}.
pub const BULK: &str = "rp_webp_bulk";
pub const JOB_HOOK: &str = "webp_convert";
const BATCH: i64 = 20;

pub fn enabled(app: &App) -> bool {
    app.opt(ON) == "1"
}

pub fn quality(app: &App) -> f32 {
    app.opt(QUALITY).parse::<f32>().ok().filter(|q| (1.0..=100.0).contains(q)).unwrap_or(82.0)
}

pub fn keep_originals(app: &App) -> bool {
    app.opt(KEEP) == "1"
}

/// Types converted: photos and graphics. GIFs may be animated; SVGs are vectors.
pub fn convertible(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png")
}

/// Decode an uploaded image, upright (the camera's EXIF orientation applied: the WebP has none).
/// Limits as for image sizes, against decompression bombs.
pub fn decode(data: &[u8], ext: &str) -> Result<image::DynamicImage, String> {
    use image::ImageDecoder;
    let format = match ext {
        "jpg" | "jpeg" => image::ImageFormat::Jpeg,
        "png" => image::ImageFormat::Png,
        "webp" => image::ImageFormat::WebP,
        _ => return Err("Only JPEG, PNG and WebP images are read.".into()),
    };
    if imagesize::blob_size(data).is_ok_and(|s| s.width * s.height > 40_000_000) {
        return Err("The image is too large to convert.".into());
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8000);
    limits.max_image_height = Some(8000);
    limits.max_alloc = Some(160 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Lossy WebP (with alpha when the image has any).
pub fn encode(img: &image::DynamicImage, quality: f32) -> Vec<u8> {
    use image::DynamicImage::{ImageRgb8, ImageRgba8};
    // 8-bit images are encoded in place (no copy of a large photo's pixels).
    let out = match img {
        ImageRgb8(b) => webp::Encoder::from_rgb(b.as_raw(), b.width(), b.height()).encode(quality),
        ImageRgba8(b) => webp::Encoder::from_rgba(b.as_raw(), b.width(), b.height()).encode(quality),
        _ if img.color().has_alpha() => {
            let b = img.to_rgba8();
            webp::Encoder::from_rgba(b.as_raw(), b.width(), b.height()).encode(quality)
        }
        _ => {
            let b = img.to_rgb8();
            webp::Encoder::from_rgb(b.as_raw(), b.width(), b.height()).encode(quality)
        }
    };
    out.to_vec()
}

/// Big images take a lot of memory while decoded (up to ~300 MB for 40 megapixels): at most
/// two are worked on at once, whatever the number of uploads and jobs.
pub struct Permit;

static BUSY: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
static FREED: std::sync::Condvar = std::sync::Condvar::new();

pub fn permit() -> Permit {
    let mut n = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    while *n >= 2 {
        n = FREED.wait(n).unwrap_or_else(|e| e.into_inner());
    }
    *n += 1;
    Permit
}

impl Drop for Permit {
    fn drop(&mut self) {
        *BUSY.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        FREED.notify_one();
    }
}

/// A JPEG or PNG file as WebP (None when the WebP wouldn't be smaller), and the decoded upright
/// image either way, for making the sizes without decoding again.
pub fn to_webp(data: &[u8], ext: &str, quality: f32) -> Result<(Option<Vec<u8>>, image::DynamicImage), String> {
    let img = decode(data, ext)?;
    let out = encode(&img, quality);
    Ok(((!out.is_empty() && out.len() < data.len()).then_some(out), img))
}

/// A free name in `dir` for `stem.webp` (and `stem.<ext>` beside it when the original is kept).
pub fn free_names(dir: &std::path::Path, stem: &str, keep_ext: Option<&str>) -> (String, Option<String>) {
    let mut n = 0;
    loop {
        let base = if n == 0 { stem.to_string() } else { format!("{stem}-{n}") };
        let main = format!("{base}.webp");
        let orig = keep_ext.map(|e| format!("{base}.{e}"));
        if !dir.join(&main).exists() && orig.as_ref().is_none_or(|o| !dir.join(o).exists()) {
            return (main, orig);
        }
        n += 1;
    }
}

/// An image switched to its WebP, its old files not yet deleted.
struct Switched {
    id: i64,
    rel: String,
    new_rel: String,
    keep: bool,
    old_files: Value,
    old_total: u64,
    /// Old address → new (relative to the content folder: `uploads/2026/11/photo-300x200.jpg`).
    pairs: Vec<(String, String)>,
    /// What links to the old files start with (`uploads/2026/11/photo`, and the media address's).
    prefixes: Vec<String>,
}

/// Convert one existing attachment to WebP. `quality`/`keep`: the owner's settings when None.
pub fn convert(app: &App, id: i64, quality: Option<f32>, keep: Option<bool>) -> Result<Value, String> {
    match switch(app, id, quality, keep)? {
        Err(reason) => Ok(json!({"converted": false, "reason": reason})),
        Ok(done) => {
            let (updated, results) = finish(app, vec![done]);
            let mut r = results.into_iter().next().unwrap_or(Value::Null);
            r["posts_updated"] = json!(updated?);
            Ok(r)
        }
    }
}

/// Write the WebP and its sizes and point the attachment at them. Ok(Err(reason)): left as it is.
fn switch(app: &App, id: i64, quality: Option<f32>, keep: Option<bool>) -> Result<Result<Switched, &'static str>, String> {
    if app.read_only() {
        return Err(crate::db::READ_ONLY_ERROR.into());
    }
    let post = app.get_post(id).filter(|p| p.post_type == "attachment").ok_or("No such image.")?;
    if !matches!(post.mime_type.as_str(), "image/jpeg" | "image/png") {
        return Ok(Err("Only JPEG and PNG images are converted."));
    }
    let q = quality.filter(|q| (1.0..=100.0).contains(q)).unwrap_or_else(|| self::quality(app));
    let keep = keep.unwrap_or_else(|| keep_originals(app));
    let rel = app.post_meta(id, "_wp_attached_file");
    if !crate::media::safe_rel(&rel) {
        return Err("The image has no file in the uploads folder.".into());
    }
    let uploads = app.cfg.uploads_dir();
    let path = uploads.join(&rel);
    let data = std::fs::read(&path).map_err(|_| "The image's file isn't on this server (media kept on other storage is converted where it lives).".to_string())?;
    let (dir_rel, old_name) = match rel.rsplit_once('/') {
        Some((d, f)) => (format!("{d}/"), f.to_string()),
        None => (String::new(), rel.clone()),
    };
    let (stem, ext) = old_name.rsplit_once('.').map(|(s, e)| (s.to_string(), e.to_ascii_lowercase())).ok_or("The image's file has no extension.")?;
    let _permit = permit();
    let (Some(webp), img) = to_webp(&data, &ext, q)? else {
        return Ok(Err("As WebP it wouldn't be smaller."));
    };
    drop(data);
    let dir = path.parent().ok_or("bad path")?.to_path_buf();
    let old_files = crate::media::attachment_files(app, id);
    let old_meta = crate::media::metadata(app, id);
    let old_total: u64 = old_files["files"].as_array().into_iter().flatten().filter_map(|f| std::fs::metadata(f["path"].as_str()?).ok()).map(|m| m.len()).sum();
    let (name, _) = free_names(&dir, &stem, None);
    std::fs::write(dir.join(&name), &webp).map_err(|e| format!("The WebP could not be saved: {e}"))?;
    let sizes = crate::media::sizes_from(app, &dir, &name, &img);
    // Upright now (EXIF orientation applied): a rotated photo's width and height swap.
    let (width, height) = (img.width(), img.height());
    drop(img);
    let new_rel = format!("{dir_rel}{name}");
    let mut meta = old_meta.clone();
    meta["file"] = json!(new_rel);
    meta["width"] = json!(width);
    meta["height"] = json!(height);
    meta["filesize"] = json!(webp.len());
    meta["sizes"] = sizes.clone();
    // An image already scaled down from an original keeps pointing at that original.
    let keep = keep && meta["original_image"].as_str().is_none_or(|o| o.is_empty());
    if keep {
        meta["original_image"] = json!(old_name);
    }
    app.set_post_meta(id, "_wp_attached_file", &new_rel);
    app.set_post_meta(id, "_wp_attachment_metadata", &crate::util::php_serialize(&meta));
    let guid = app.content_url(&format!("uploads/{new_rel}"));
    app.db.execute("UPDATE {posts} SET post_mime_type=?1, guid=?2 WHERE ID=?3", &[Val::Text("image/webp".into()), Val::Text(guid), Val::Int(id)])?;
    // The sizes by name (a size the WebP lacks points at the full image).
    let mut pairs = vec![(format!("uploads/{rel}"), format!("uploads/{new_rel}"))];
    if let Some(old_sizes) = old_meta["sizes"].as_object() {
        for (size, s) in old_sizes {
            if let Some(f) = s["file"].as_str() {
                let to = sizes[size]["file"].as_str().unwrap_or(&name);
                pairs.push((format!("uploads/{dir_rel}{f}"), format!("uploads/{dir_rel}{to}")));
            }
        }
    }
    // What links to the old files start with: each base name (WordPress names a `-scaled` or
    // `-rotated` image's sizes after the original: big-scaled.jpg, big-1024x683.jpg).
    static SIZE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"-\d+x\d+$").unwrap());
    let mut stems: Vec<String> = std::iter::once(stem.clone())
        .chain(old_meta["sizes"].as_object().into_iter().flat_map(|m| m.values()).filter_map(|s| s["file"].as_str()).filter_map(|f| f.rsplit_once('.').map(|(s, _)| SIZE.replace(s, "").into_owned())))
        .collect();
    stems.sort_by_key(|s| s.len());
    let mut prefixes: Vec<String> = Vec::new();
    for s in stems {
        if !prefixes.iter().any(|p| s.starts_with(p.as_str())) {
            prefixes.push(s);
        }
    }
    let mut prefixes: Vec<String> = prefixes.into_iter().map(|s| format!("uploads/{dir_rel}{s}")).collect();
    // Media moved to other storage: links written with its address follow too.
    let base = app.opt("rp_media_url_base").trim().trim_end_matches('/').to_string();
    if !base.is_empty() {
        let cdn = |p: &str| p.strip_prefix("uploads/").map(|rest| format!("{base}/{rest}"));
        let more: Vec<(String, String)> = pairs.iter().filter_map(|(o, n)| Some((cdn(o)?, cdn(n)?))).collect();
        pairs.extend(more);
        let more: Vec<String> = prefixes.iter().filter_map(|p| cdn(p)).collect();
        prefixes.extend(more);
    }
    Ok(Ok(Switched { id, rel, new_rel, keep, old_files, old_total, pairs, prefixes }))
}

/// Rewrite links to the switched images (one pass over posts and post meta for all of them),
/// tell storage plugins, delete the old files, and empty the page cache once. When the links
/// couldn't be rewritten the old files stay, so no page breaks. Returns the posts changed and
/// each image's result.
fn finish(app: &App, done: Vec<Switched>) -> (Result<usize, String>, Vec<Value>) {
    if done.is_empty() {
        return (Ok(0), Vec::new());
    }
    let prefixes: Vec<&str> = done.iter().flat_map(|d| d.prefixes.iter().map(String::as_str)).collect();
    let pairs: Vec<(String, String)> = done.iter().flat_map(|d| d.pairs.iter().cloned()).collect();
    let ids: Vec<i64> = done.iter().map(|d| d.id).collect();
    let updated = rewrite_links(app, &ids, &prefixes, &pairs);
    let uploads = app.cfg.uploads_dir();
    let mut results = Vec::new();
    for d in &done {
        let new_files = crate::media::attachment_files(app, d.id);
        crate::hooks::do_action(app, "rp_attachment_files_changed", &[json!(d.id), json!({"old": d.old_files["files"], "new": new_files["files"]})]);
        if updated.is_ok() {
            // Everything points at the WebP now: the old files go (the original stays when kept).
            for f in d.old_files["files"].as_array().into_iter().flatten() {
                let r = f["file"].as_str().unwrap_or("");
                if r.is_empty() || (d.keep && r == d.rel) || new_files["files"].as_array().is_some_and(|n| n.iter().any(|x| x["file"] == r)) || shared(app, d.id, r) {
                    continue;
                }
                let _ = std::fs::remove_file(uploads.join(r));
            }
        }
        let new_total: u64 = new_files["files"].as_array().into_iter().flatten().filter_map(|f| std::fs::metadata(f["path"].as_str()?).ok()).map(|m| m.len()).sum();
        results.push(json!({"converted": true, "file": d.new_rel, "url": app.content_url(&format!("uploads/{}", d.new_rel)), "saved": d.old_total.saturating_sub(new_total)}));
    }
    crate::pagecache::content_changed_by("images converted to WebP");
    (updated, results)
}

/// Another attachment uses this file (media translations share one: Polylang, WPML): kept.
fn shared(app: &App, id: i64, rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let like = format!("%\"{}\"%", crate::dbtools::like_escape(name));
    app.db
        .try_rows(
            "SELECT 1 FROM {postmeta} WHERE post_id<>?1 AND ((meta_key='_wp_attached_file' AND meta_value=?2) OR (meta_key='_wp_attachment_metadata' AND meta_value LIKE ?3 ESCAPE '!')) LIMIT 1",
            &[Val::Int(id), Val::Text(rel.to_string()), Val::Text(like)],
        )
        .map_or(true, |r| !r.is_empty())
}

/// Point links to images' old files at the new ones: in post content and excerpts, and in post
/// meta (builder layouts; JSON with `\/`, PHP-serialized arrays rewritten as data). Returns how
/// many posts changed.
fn rewrite_links(app: &App, ids: &[i64], prefixes: &[&str], pairs: &[(String, String)]) -> Result<usize, String> {
    // Longest first, so `photo-300x200.jpg` is replaced before a shorter name inside it.
    let mut pairs: Vec<(String, String)> = pairs.to_vec();
    pairs.sort_by_key(|(o, _)| std::cmp::Reverse(o.len()));
    let replace = |text: &str| -> String {
        let mut out = text.to_string();
        for (old, new) in &pairs {
            if out.contains(old.as_str()) {
                out = out.replace(old.as_str(), new);
            }
            let old_esc = old.replace('/', "\\/");
            if out.contains(&old_esc) {
                out = out.replace(&old_esc, &new.replace('/', "\\/"));
            }
        }
        out
    };
    // `ESCAPE '!'`: the same on SQLite, MySQL and PostgreSQL (a backslash isn't).
    let mut patterns = Vec::new();
    for p in prefixes {
        patterns.push(Val::Text(format!("%{}%", crate::dbtools::like_escape(p))));
        patterns.push(Val::Text(format!("%{}%", crate::dbtools::like_escape(&p.replace('/', "\\/")))));
    }
    let any = |col: &str| (1..=patterns.len()).map(|n| format!("{col} LIKE ?{n} ESCAPE '!'")).collect::<Vec<_>>().join(" OR ");
    let mut changed = std::collections::BTreeSet::new();
    // Revisions too: restoring one mustn't bring back links to deleted files.
    let posts = app.db.try_rows(&format!("SELECT ID, post_content, post_excerpt FROM {{posts}} WHERE {} OR {}", any("post_content"), any("post_excerpt")), &patterns)?;
    for r in posts {
        let pid = r.i64(0);
        let (content, excerpt) = (r.str(1), r.str(2));
        let (c2, e2) = (replace(&content), replace(&excerpt));
        if c2 != content || e2 != excerpt {
            app.db.execute("UPDATE {posts} SET post_content=?1, post_excerpt=?2 WHERE ID=?3", &[Val::Text(c2), Val::Text(e2), Val::Int(pid)])?;
            changed.insert(pid);
        }
    }
    for r in app.db.try_rows(&format!("SELECT meta_id, post_id, meta_key, meta_value FROM {{postmeta}} WHERE {}", any("meta_value")), &patterns)? {
        let (pid, key, value) = (r.i64(1), r.str(2), r.str(3));
        if ids.contains(&pid) && (key == "_wp_attached_file" || key == "_wp_attachment_metadata") {
            continue;
        }
        if let Some(new) = rewrite_value(&value, &replace) {
            app.db.execute("UPDATE {postmeta} SET meta_value=?1 WHERE meta_id=?2", &[Val::Text(new), Val::Int(r.i64(0))])?;
            changed.insert(pid);
        }
    }
    // Images used elsewhere: term meta (category images), comments, and settings (widgets,
    // theme options, the customizer, plugins' own).
    for r in app.db.try_rows(&format!("SELECT meta_id, meta_value FROM {{termmeta}} WHERE {}", any("meta_value")), &patterns)? {
        if let Some(new) = rewrite_value(&r.str(1), &replace) {
            app.db.execute("UPDATE {termmeta} SET meta_value=?1 WHERE meta_id=?2", &[Val::Text(new), Val::Int(r.i64(0))])?;
        }
    }
    for r in app.db.try_rows(&format!("SELECT comment_ID, comment_content FROM {{comments}} WHERE {}", any("comment_content")), &patterns)? {
        let (content, new) = (r.str(1), replace(&r.str(1)));
        if new != content {
            app.db.execute("UPDATE {comments} SET comment_content=?1 WHERE comment_ID=?2", &[Val::Text(new), Val::Int(r.i64(0))])?;
        }
    }
    for r in app.db.try_rows(&format!("SELECT option_name, option_value FROM {{options}} WHERE {}", any("option_value")), &patterns)? {
        let name = r.str(0);
        if let Some(new) = rewrite_value(&r.str(1), &replace).filter(|_| name != BULK) {
            app.update_option(&name, &new);
        }
    }
    Ok(changed.len())
}

/// A stored value with the links replaced, or None when unchanged. PHP-serialized data is
/// rewritten as data (lengths stay right), and only a plain array: objects (their class),
/// serialized strings and arrays holding serialized text are left as they are rather than broken.
fn rewrite_value(value: &str, replace: &dyn Fn(&str) -> String) -> Option<String> {
    let new = if !serialized(value) {
        replace(value)
    } else {
        match crate::util::maybe_unserialize(value) {
            // Not with a PHP object anywhere inside (a theme's header image is a stdClass): written
            // back it would become an array.
            v @ (Value::Object(_) | Value::Array(_)) if value.trim_start().starts_with("a:") && !holds_object(value) && !holds_serialized(&v) => crate::util::php_serialize(&map_strings(v, replace)),
            _ => return None,
        }
    };
    (new != value).then_some(new)
}

/// PHP-serialized (`a:2:{…}`, `s:5:"…";`, `O:…`), not JSON or text.
fn serialized(v: &str) -> bool {
    let t = v.trim();
    let b = t.as_bytes();
    t == "N;" || (b.len() > 3 && b"aOsCidb".contains(&b[0]) && b[1] == b':' && (t.ends_with('}') || t.ends_with(';')))
}

/// An object (`O:8:"stdClass"…`, `C:…`) in serialized data, outside its strings.
fn holds_object(v: &str) -> bool {
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        // A string `s:N:"…";`: skip its N bytes (they may hold anything).
        if b[i] == b's' && b.get(i + 1) == Some(&b':') && (i == 0 || matches!(b[i - 1], b'{' | b';' | b'}')) {
            let rest = &v[i + 2..];
            if let Some((n, _)) = rest.split_once(':') {
                if let Ok(n) = n.parse::<usize>() {
                    i += 2 + n.to_string().len() + 2 + n + 2;
                    continue;
                }
            }
        }
        if matches!(b[i], b'O' | b'C') && b.get(i + 1) == Some(&b':') && (i == 0 || matches!(b[i - 1], b'{' | b';' | b'}')) {
            return true;
        }
        i += 1;
    }
    false
}

fn holds_serialized(v: &Value) -> bool {
    match v {
        Value::String(s) => serialized(s),
        Value::Array(a) => a.iter().any(holds_serialized),
        Value::Object(o) => o.values().any(holds_serialized),
        _ => false,
    }
}

fn map_strings(v: Value, f: &dyn Fn(&str) -> String) -> Value {
    match v {
        Value::String(s) => Value::String(f(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(|x| map_strings(x, f)).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (k, map_strings(x, f))).collect()),
        other => other,
    }
}

// ------------------------------------------------------------------ existing images, in the background

/// How many images are left to convert (JPEG and PNG attachments after the cursor).
pub fn remaining(app: &App) -> i64 {
    let after = app.opt_json(BULK)["after"].as_i64().unwrap_or(0);
    app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='attachment' AND post_mime_type IN ('image/jpeg','image/png') AND ID > ?1", &[Val::Int(after)])
}

/// Start (or restart from the first image) converting existing images.
pub fn start_bulk(app: &App) -> Result<(), String> {
    app.update_option_json(BULK, &json!({"after": 0, "converted": 0, "skipped": 0, "saved": 0, "running": true}));
    queue_next(app, 0)
}

fn queue_next(app: &App, delay: i64) -> Result<(), String> {
    crate::queue::push(
        app,
        crate::queue::NewJob { source: crate::wpmigrate::finish::JOB_SOURCE.into(), hook: JOB_HOOK.into(), delay, attempts: 3, timeout: 900, unique: JOB_HOOK.into(), ..Default::default() },
    )
    .map(|_| ())
}

/// One batch of the background conversion (a queued core job); queues the next while any are left.
pub fn run_job(app: &App) -> Result<(), String> {
    let mut state = app.opt_json(BULK);
    if state["running"] != true {
        return Ok(());
    }
    let after = state["after"].as_i64().unwrap_or(0);
    let ids: Vec<i64> = app
        .db
        .rows("SELECT ID FROM {posts} WHERE post_type='attachment' AND post_mime_type IN ('image/jpeg','image/png') AND ID > ?1 ORDER BY ID LIMIT ?2", &[Val::Int(after), Val::Int(BATCH)])
        .iter()
        .map(|r| r.i64(0))
        .collect();
    let mut done = Vec::new();
    for id in &ids {
        match switch(app, *id, None, None) {
            Ok(Ok(d)) => done.push(d),
            Ok(Err(_)) => state["skipped"] = json!(state["skipped"].as_i64().unwrap_or(0) + 1),
            Err(e) => {
                app.log(&format!("WebP: image {id} not converted: {e}"));
                state["skipped"] = json!(state["skipped"].as_i64().unwrap_or(0) + 1);
            }
        }
    }
    // One pass over the posts for the whole batch.
    let (updated, results) = finish(app, done);
    if let Err(e) = &updated {
        app.log(&format!("WebP: links to converted images not updated, old files kept: {e}"));
    }
    for r in &results {
        state["converted"] = json!(state["converted"].as_i64().unwrap_or(0) + 1);
        state["saved"] = json!(state["saved"].as_u64().unwrap_or(0) + r["saved"].as_u64().unwrap_or(0));
    }
    if let Some(last) = ids.last() {
        state["after"] = json!(last);
    }
    app.update_option_json(BULK, &state);
    if (ids.len() as i64) < BATCH {
        state["running"] = json!(false);
        app.update_option_json(BULK, &state);
        return Ok(());
    }
    queue_next(app, 0)
}

#[cfg(test)]
mod tests {
    use crate::posts::PostInput;
    use serde_json::json;

    /// A photo-like image (texture, no flat areas) as JPEG or PNG.
    fn photo(format: image::ImageFormat) -> Vec<u8> {
        let img = image::RgbImage::from_fn(1200, 800, |x, y| image::Rgb([((x * y) % 251) as u8, (x % 256) as u8, ((x + 3 * y) % 256) as u8]));
        let mut buf = std::io::Cursor::new(Vec::new());
        if format == image::ImageFormat::Jpeg {
            image::DynamicImage::ImageRgb8(img).write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 95)).unwrap();
        } else {
            image::DynamicImage::ImageRgb8(img).write_to(&mut buf, format).unwrap();
        }
        buf.into_inner()
    }

    fn files(app: &crate::app::App, id: i64) -> Vec<String> {
        crate::media::attachment_files(app, id)["files"].as_array().unwrap().iter().map(|f| f["file"].as_str().unwrap().to_string()).collect()
    }

    /// Settings › Media › WebP: a PNG upload is saved as WebP (sizes too); the original is gone
    /// unless kept, and a kept original is listed for storage plugins and deleted with the image.
    #[test]
    fn uploads_are_saved_as_webp() {
        let app = crate::testsite::site("webp-upload");
        app.update_option("uploads_use_yearmonth_folders", "0");
        app.update_option(super::ON, "1");
        let png = photo(image::ImageFormat::Png);
        let id = crate::media::upload(&app, "Holiday.png", &png, None, 0).unwrap();
        let p = app.get_post(id).unwrap();
        assert_eq!(p.mime_type, "image/webp");
        assert_eq!(app.post_meta(id, "_wp_attached_file"), "holiday.webp");
        let up = app.cfg.uploads_dir();
        assert!(!up.join("holiday.png").exists(), "the original isn't kept by default");
        let fs = files(&app, id);
        assert!(fs.len() > 1 && fs.iter().all(|f| f.ends_with(".webp")), "{fs:?}");
        let full = std::fs::read(up.join("holiday.webp")).unwrap();
        assert!(full.len() < png.len() && &full[8..12] == b"WEBP");
        let meta = crate::media::metadata(&app, id);
        assert_eq!((meta["width"].as_u64(), meta["height"].as_u64()), (Some(1200), Some(800)));
        // Sizes are lossy too (the image crate's own WebP is lossless and far bigger).
        let medium = std::fs::read(up.join(meta["sizes"]["medium"]["file"].as_str().unwrap())).unwrap();
        assert_eq!(&medium[12..16], b"VP8 ", "lossy");

        app.update_option(super::KEEP, "1");
        let id2 = crate::media::upload(&app, "holiday.png", &png, None, 0).unwrap();
        assert_eq!(app.post_meta(id2, "_wp_attached_file"), "holiday-1.webp", "a free name for both files");
        assert!(up.join("holiday-1.png").exists());
        assert_eq!(crate::media::metadata(&app, id2)["original_image"], "holiday-1.png");
        assert!(files(&app, id2).contains(&"holiday-1.png".to_string()), "storage plugins copy the original too");
        crate::media::delete_files(&app, &app.get_post(id2).unwrap());
        assert!(!up.join("holiday-1.png").exists() && !up.join("holiday-1.webp").exists());

        // Off: uploads stay as they are.
        app.update_option(super::ON, "0");
        let id3 = crate::media::upload(&app, "plain.jpg", &photo(image::ImageFormat::Jpeg), None, 0).unwrap();
        assert_eq!(app.get_post(id3).unwrap().mime_type, "image/jpeg");
    }

    /// Converting an existing image: links in content and in post meta (JSON with `\/`, PHP
    /// serialized with corrected lengths) move to the WebP files, the old files go, and plugins
    /// need content:write for it.
    #[test]
    fn existing_images_convert_and_links_follow() {
        let app = crate::testsite::site("webp-existing");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let id = crate::media::upload(&app, "shot.jpg", &photo(image::ImageFormat::Jpeg), None, 0).unwrap();
        let old_files = files(&app, id);
        let medium = crate::media::metadata(&app, id)["sizes"]["medium"]["file"].as_str().unwrap().to_string();
        let base = app.content_url("uploads/");
        let content = format!("<img src=\"{base}{medium}\"><a href=\"{base}shot.jpg\">full</a> <p>shot.jpg stays as text</p>");
        let post = app.save_post(PostInput { post_type: Some("page".into()), title: Some("P".into()), status: Some("publish".into()), content: Some(content), ..Default::default() }).unwrap();
        let json_meta = json!({"image": {"url": format!("{base}shot.jpg")}}).to_string().replace('/', "\\/");
        app.set_post_meta(post, "_builder_data", &json_meta);
        app.set_post_meta(post, "_gallery", &crate::util::php_serialize(&json!({"src": format!("{base}shot.jpg")})));
        app.update_option("widget_text", &crate::util::php_serialize(&json!({"2": {"text": format!("<img src=\"{base}shot.jpg\">")}})));
        app.update_option_json("theme_mods_zz", &json!({"header_image": format!("{base}shot.jpg")}));
        // Serialized twice (a string holding serialized data): left alone rather than broken.
        let twice = crate::util::php_serialize(&json!(crate::util::php_serialize(&json!({"src": format!("{base}shot.jpg")}))));
        app.set_post_meta(post, "_twice", &twice);

        let denied = crate::plugins::host_op(&app, "zz-none", &json!({"op": "image_convert", "id": id}));
        assert!(denied["error"].as_str().unwrap().contains("content:write"), "{denied}");

        let r = super::convert(&app, id, Some(80.0), Some(false)).unwrap();
        assert_eq!(r["converted"], true, "{r}");
        assert_eq!(r["file"], "shot.webp");
        assert_eq!(r["posts_updated"], 1);
        let up = app.cfg.uploads_dir();
        for f in &old_files {
            assert!(!up.join(f).exists(), "{f} deleted");
        }
        for f in files(&app, id) {
            assert!(f.ends_with(".webp") && up.join(&f).exists(), "{f}");
        }
        let p = app.get_post(post).unwrap();
        let new_medium = crate::media::metadata(&app, id)["sizes"]["medium"]["file"].as_str().unwrap().to_string();
        assert!(p.content.contains(&format!("{base}{new_medium}")) && p.content.contains(&format!("{base}shot.webp")), "{}", p.content);
        assert!(p.content.contains("shot.jpg stays as text"));
        assert!(app.post_meta(post, "_builder_data").contains("shot.webp"));
        assert_eq!(crate::util::maybe_unserialize(&app.post_meta(post, "_gallery"))["src"], json!(format!("{base}shot.webp")), "valid serialized data");
        assert_eq!(app.post_meta(post, "_twice"), twice, "serialized text isn't edited as text");
        assert_eq!(crate::util::maybe_unserialize(&app.opt("widget_text"))["2"]["text"], json!(format!("<img src=\"{base}shot.webp\">")), "widgets");
        assert_eq!(app.opt_json("theme_mods_zz")["header_image"], json!(format!("{base}shot.webp")), "theme settings");
        assert_eq!(app.get_post(id).unwrap().mime_type, "image/webp");
        // Already WebP: nothing to do.
        assert_eq!(super::convert(&app, id, None, None).unwrap()["converted"], false);
    }

    /// Settings › Media › Convert existing images: the background job converts every JPEG and
    /// PNG and records its progress.
    #[test]
    fn existing_images_convert_in_the_background() {
        let app = crate::testsite::site("webp-bulk");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let a = crate::media::upload(&app, "a.jpg", &photo(image::ImageFormat::Jpeg), None, 0).unwrap();
        let b = crate::media::upload(&app, "b.png", &photo(image::ImageFormat::Png), None, 0).unwrap();
        assert_eq!(super::remaining(&app), 2);
        super::start_bulk(&app).unwrap();
        super::run_job(&app).unwrap();
        let state = app.opt_json(super::BULK);
        assert_eq!((state["converted"].as_i64(), state["running"].as_bool()), (Some(2), Some(false)), "{state}");
        assert!(state["saved"].as_u64().unwrap() > 0);
        for id in [a, b] {
            assert_eq!(app.get_post(id).unwrap().mime_type, "image/webp");
        }
        assert_eq!(super::remaining(&app), 0);
    }

    /// WordPress before 2.7 stored absolute paths in `_wp_attached_file`: such a file outside the
    /// uploads folder is never read, converted or deleted.
    #[test]
    fn files_outside_uploads_are_left_alone() {
        let app = crate::testsite::site("webp-outside");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let id = crate::media::upload(&app, "in.jpg", &photo(image::ImageFormat::Jpeg), None, 0).unwrap();
        let outside = app.cfg.content_path().join("outside.jpg");
        std::fs::write(&outside, photo(image::ImageFormat::Jpeg)).unwrap();
        app.set_post_meta(id, "_wp_attached_file", &outside.to_string_lossy());
        assert!(super::convert(&app, id, None, Some(false)).is_err());
        crate::media::delete_files(&app, &app.get_post(id).unwrap());
        assert!(outside.exists(), "not deleted");
        assert!(crate::media::attachment_files(&app, id)["files"].as_array().unwrap().is_empty());
    }
}

#[cfg(test)]
mod review_tests {
    use crate::posts::PostInput;
    use serde_json::json;

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([((x * y) % 251) as u8, (x % 256) as u8, ((x + 3 * y) % 256) as u8]));
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img).write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 95)).unwrap();
        buf.into_inner()
    }

    fn page(app: &crate::app::App, content: String) -> i64 {
        app.save_post(PostInput { post_type: Some("page".into()), title: Some("P".into()), status: Some("publish".into()), content: Some(content), ..Default::default() }).unwrap()
    }

    /// WordPress >= 5.3 big image: attached file `big-scaled.jpg`, sizes `big-300x200.jpg` (named
    /// after the original), original_image `big.jpg`.
    #[test]
    fn scaled_image_size_links_follow() {
        let app = crate::testsite::site("webp-scaled");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let id = crate::media::upload(&app, "big.jpg", &jpeg(1200, 800), None, 0).unwrap();
        let up = app.cfg.uploads_dir();
        std::fs::copy(up.join("big.jpg"), up.join("big-scaled.jpg")).unwrap();
        app.set_post_meta(id, "_wp_attached_file", "big-scaled.jpg");
        let mut meta = crate::media::metadata(&app, id);
        meta["file"] = json!("big-scaled.jpg");
        meta["original_image"] = json!("big.jpg");
        app.set_post_meta(id, "_wp_attachment_metadata", &crate::util::php_serialize(&meta));
        let large = meta["sizes"]["large"]["file"].as_str().unwrap().to_string();
        assert!(large.starts_with("big-1024"), "{large}");
        let base = app.content_url("uploads/");
        let p = page(&app, format!("<img src=\"{base}{large}\">"));
        let r = super::convert(&app, id, Some(80.0), Some(false)).unwrap();
        assert_eq!(r["converted"], true, "{r}");
        let content = app.get_post(p).unwrap().content;
        let src = content.split("uploads/").nth(1).unwrap().split('"').next().unwrap().to_string();
        assert!(up.join(&src).exists(), "content points at {src}, which is gone (content: {content})");
    }

    /// Two attachments sharing one file (Polylang/WPML media translations).
    #[test]
    fn shared_file_not_deleted() {
        let app = crate::testsite::site("webp-shared");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let a = crate::media::upload(&app, "shared.jpg", &jpeg(1200, 800), None, 0).unwrap();
        let b = app
            .save_post(PostInput { post_type: Some("attachment".into()), title: Some("B".into()), status: Some("inherit".into()), mime_type: Some("image/jpeg".into()), ..Default::default() })
            .unwrap();
        app.set_post_meta(b, "_wp_attached_file", &app.post_meta(a, "_wp_attached_file"));
        app.set_post_meta(b, "_wp_attachment_metadata", &app.post_meta(a, "_wp_attachment_metadata"));
        assert_eq!(super::convert(&app, a, Some(80.0), Some(false)).unwrap()["converted"], true);
        let up = app.cfg.uploads_dir();
        assert!(up.join(app.post_meta(b, "_wp_attached_file")).exists(), "attachment {b} lost its file");
    }

    /// Media on a CDN (rp_media_url_base): links stored with the CDN address.
    #[test]
    fn cdn_links_follow() {
        let app = crate::testsite::site("webp-cdn");
        app.update_option("uploads_use_yearmonth_folders", "0");
        app.update_option("rp_media_url_base", "https://media.example.com/m");
        let id = crate::media::upload(&app, "cdn.jpg", &jpeg(1200, 800), None, 0).unwrap();
        let url = crate::media::attachment_url(&app, &app.get_post(id).unwrap());
        let p = page(&app, format!("<img src=\"{url}\">"));
        assert_eq!(super::convert(&app, id, Some(80.0), Some(false)).unwrap()["converted"], true);
        let content = app.get_post(p).unwrap().content;
        assert!(content.contains("cdn.webp"), "{content}");
    }

    /// theme_mods with header_image_data stored as stdClass (WordPress Custom Header).
    #[test]
    fn nested_object_class_kept() {
        let app = crate::testsite::site("webp-obj");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let id = crate::media::upload(&app, "hdr.jpg", &jpeg(1200, 800), None, 0).unwrap();
        let u = app.content_url("uploads/hdr.jpg");
        let obj = format!("O:8:\"stdClass\":1:{{s:3:\"url\";s:{}:\"{}\";}}", u.len(), u);
        let v = format!("a:2:{{s:12:\"header_image\";s:{}:\"{}\";s:17:\"header_image_data\";{}}}", u.len(), u, obj);
        app.update_option("theme_mods_qa", &v);
        assert_eq!(super::convert(&app, id, Some(80.0), Some(false)).unwrap()["converted"], true);
        let after = app.opt("theme_mods_qa");
        assert!(after.contains("O:8:\"stdClass\""), "class lost: {after}");
    }

    /// A JPEG with EXIF orientation 6 (rotated 90°): after conversion metadata matches the file.
    #[test]
    fn rotated_dimensions() {
        let app = crate::testsite::site("webp-rot");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let raw = jpeg(1200, 800);
        let exif: Vec<u8> = {
            let mut t = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01".to_vec();
            t.extend_from_slice(&[0x01, 0x12, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x06, 0x00, 0x00]);
            t.extend_from_slice(&[0, 0, 0, 0]);
            t
        };
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let len = (exif.len() + 2) as u16;
        data.extend_from_slice(&len.to_be_bytes());
        data.extend_from_slice(&exif);
        data.extend_from_slice(&raw[2..]);
        let id = crate::media::upload(&app, "rot.jpg", &data, None, 0).unwrap();
        assert_eq!(super::convert(&app, id, Some(80.0), Some(false)).unwrap()["converted"], true);
        let meta = crate::media::metadata(&app, id);
        let d = imagesize::size(app.cfg.uploads_dir().join(app.post_meta(id, "_wp_attached_file"))).unwrap();
        assert_eq!((meta["width"].as_u64().unwrap(), meta["height"].as_u64().unwrap()), (d.width as u64, d.height as u64), "meta vs file");
    }
}
