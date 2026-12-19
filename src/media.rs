//! Media uploads (file.php, media.php, wp_handle_upload, wp_insert_attachment).

use crate::app::{current_user_id, App};
use crate::hooks;
use crate::posts::{Post, PostInput};
use crate::util;
use serde_json::json;

/// File types users may upload (get_allowed_mime_types, without executables or scripts).
pub const ALLOWED: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "avif", "ico", "heic", "svg", "pdf", "doc", "docx", "ppt", "pptx", "xls", "xlsx", "odt", "ods", "txt", "csv", "rtf", "mp3", "m4a", "ogg", "wav", "flac",
    "mp4", "m4v", "mov", "webm", "ogv", "zip", "gz", "json", "vtt",
];

/// Types that run as code on a server or a page: never allowed through a plugin (its own
/// `upload_mimes` or an upload made with its token), whoever it acts for.
pub fn never_type(ext: &str) -> bool {
    const NEVER: &[&str] = &[
        "php", "phtml", "phar", "php3", "php4", "php5", "php7", "php8", "pht", "phps", "cgi", "pl", "py", "sh", "exe", "dll", "jsp", "asp", "aspx", "htaccess", "html", "htm", "xhtml", "shtml", "js",
        "mjs",
    ];
    NEVER.contains(&ext)
}

pub fn upload(app: &App, filename: &str, data: &[u8], title: Option<&str>, parent: i64) -> Result<i64, String> {
    let original = std::path::Path::new(filename).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let (stem, ext) = match original.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), e.to_lowercase()),
        None => (original.clone(), String::new()),
    };
    // A plugin's upload may be of any type except the ones that run as code (`never_type`), even
    // when the signed-in user it acts for could upload those.
    let by_plugin = crate::app::ctx().plugin.is_some();
    let unfiltered = app.user_can(current_user_id(), "unfiltered_upload", None) || by_plugin;
    // wp_handle_upload_prefilter: plugins may refuse an upload ({"error": "…"}) or rename it.
    let (_original, stem, ext) = if crate::hooks::checks(app, "wp_handle_upload_prefilter") {
        // A scanning or policy plugin that fails refuses the upload.
        let v =
            hooks::apply_filters_strict(app, "wp_handle_upload_prefilter", json!({"name": original, "size": data.len(), "type": mime_guess::from_ext(&ext).first_or_octet_stream().to_string()}), &[])
                .map_err(|_| hooks::SECURITY_CHECK_FAILED.to_string())?;
        if let Some(e) = v["error"].as_str().filter(|e| !e.is_empty()) {
            return Err(e.to_string());
        }
        let name = v["name"].as_str().map(|n| std::path::Path::new(n).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()).filter(|n| !n.is_empty()).unwrap_or(original);
        let (st, ex) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), e.to_lowercase()),
            None => (name.clone(), String::new()),
        };
        (name, st, ex)
    } else {
        (original, stem, ext)
    };
    // upload_mimes: plugins may allow more file types, never ones that run as code.
    let extra_types: Vec<String> = if app.hooks.has("upload_mimes") {
        hooks::apply_filters(app, "upload_mimes", json!([]), &[])
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.trim_start_matches('.').to_ascii_lowercase())).collect())
            .unwrap_or_default()
    } else {
        vec![]
    };
    let plugin_allowed = extra_types.iter().any(|t| *t == ext) && !never_type(&ext);
    if by_plugin && never_type(&ext) {
        return Err("Sorry, you are not allowed to upload this file type.".into());
    }
    if !ALLOWED.contains(&ext.as_str()) && !unfiltered && !plugin_allowed {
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
    // Settings › Media › Save uploaded images as WebP: the WebP is the attachment (when smaller);
    // the original is kept beside it only when the owner asks.
    // The decoded image is kept for the sizes either way (no second decode).
    let (_permit, decoded) = if crate::webp::enabled(app) && crate::webp::convertible(&ext) {
        let permit = crate::webp::permit();
        (Some(permit), crate::webp::to_webp(data, &ext, crate::webp::quality(app)).ok())
    } else {
        (None, None)
    };
    let mut original_image = None;
    let (name, data, ext) = if let Some((Some(w), _)) = &decoded {
        let keep = crate::webp::keep_originals(app);
        let (name, orig) = crate::webp::free_names(&dir, &safe_stem, keep.then_some(ext.as_str()));
        if let Some(o) = orig {
            std::fs::write(dir.join(&o), data).map_err(|e| format!("The uploaded file could not be moved: {e}"))?;
            original_image = Some(o);
        }
        (name, w.as_slice(), "webp".to_string())
    } else {
        // wp_unique_filename()
        let mut name = if ext.is_empty() { safe_stem.clone() } else { format!("{safe_stem}.{ext}") };
        let mut n = 1;
        while dir.join(&name).exists() {
            name = if ext.is_empty() { format!("{safe_stem}-{n}") } else { format!("{safe_stem}-{n}.{ext}") };
            n += 1;
        }
        (name, data, ext)
    };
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
        // Decoded already (WebP on): the sizes come from that image, upright.
        meta["sizes"] = match &decoded {
            Some((_, img)) => sizes_from(app, &dir, &name, img),
            None => make_sizes(app, &dir, &name, data),
        };
    }
    if let Some(o) = original_image {
        meta["original_image"] = json!(o);
    }
    // wp_generate_attachment_metadata: plugins may change the stored metadata (extra sizes, EXIF…).
    let meta = if app.hooks.has("wp_generate_attachment_metadata") {
        match hooks::apply_filters(app, "wp_generate_attachment_metadata", meta.clone(), &[json!(id)]) {
            v @ serde_json::Value::Object(_) => v,
            _ => meta,
        }
    } else {
        meta
    };
    app.set_post_meta(id, "_wp_attachment_metadata", &util::php_serialize(&meta));
    // The file and every generated size, with paths, so a storage plugin (S3, R2…) can copy them.
    let files = attachment_files(app, id);
    hooks::do_action(app, "add_attachment", &[json!(id), files]);
    Ok(id)
}

/// An attachment's files: the original and its generated sizes, as paths relative to the uploads
/// folder (`2026/11/photo.jpg`) and on disk, plus the uploads folder and its public address.
/// Remote storage keeps the same relative paths, so switching `rp_media_url_base` just works.
pub fn attachment_files(app: &App, id: i64) -> serde_json::Value {
    let rel = app.post_meta(id, "_wp_attached_file");
    if !safe_rel(&rel) {
        return json!({"files": []});
    }
    let uploads = app.cfg.uploads_dir();
    let dir_rel = rel.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
    let mut files = vec![rel.clone()];
    if let Some(sizes) = metadata(app, id)["sizes"].as_object() {
        for s in sizes.values() {
            if let Some(f) = s["file"].as_str().filter(|f| !f.contains('/') && !f.contains('\\') && !f.contains("..")) {
                let r = format!("{dir_rel}{f}");
                if !files.contains(&r) {
                    files.push(r);
                }
            }
        }
    }
    // The original kept beside a WebP (or a scaled-down image), as in WordPress.
    if let Some(f) = original_file(app, id) {
        let r = format!("{dir_rel}{f}");
        if !files.contains(&r) {
            files.push(r);
        }
    }
    json!({
        "id": id,
        "uploads_dir": uploads.to_string_lossy(),
        "uploads_url": local_uploads_url(app),
        "mime_type": app.get_post(id).map(|p| p.mime_type).unwrap_or_default(),
        "files": files.iter().map(|r| json!({"file": r, "path": uploads.join(r).to_string_lossy()})).collect::<Vec<_>>(),
    })
}

/// The uploads folder's address on this server (whatever `rp_media_url_base` says).
pub fn local_uploads_url(app: &App) -> String {
    app.site_url(&format!("{}/uploads/", app.cfg.content_url_path()))
}

/// Links to this server's uploads in content, rewritten to `rp_media_url_base` once media lives
/// elsewhere (S3, R2, a CDN). One string replacement per page, no plugin calls.
pub fn rewrite_media_urls(app: &App, html: &str) -> String {
    let base = app.opt("rp_media_url_base");
    if base.trim().is_empty() {
        return html.to_string();
    }
    let base = format!("{}/", base.trim().trim_end_matches('/'));
    // Both served prefixes: a migrated site's content keeps its `/wp-content/uploads/` links.
    let mut out = html.to_string();
    for prefix in [crate::routes::CONTENT, "/wp-content"] {
        let relative = format!("{prefix}/uploads/");
        if out.contains(&relative) {
            out = out.replace(&app.site_url(&relative), &base).replace(&format!("\"{relative}"), &format!("\"{base}")).replace(&format!("'{relative}"), &format!("'{base}"));
        }
    }
    out
}

/// wp_get_attachment_url()
pub fn attachment_url(app: &App, p: &Post) -> String {
    let rel = app.post_meta(p.id, "_wp_attached_file");
    let url = if rel.is_empty() { p.guid.clone() } else { app.content_url(&format!("uploads/{rel}")) };
    if !app.hooks.has("wp_get_attachment_url") {
        return url;
    }
    hooks::filter_str(app, "wp_get_attachment_url", &url, &[json!(p.id)])
}

/// `_wp_attached_file` usable as a path inside the uploads folder: relative, no `..`. WordPress
/// before 2.7 stored absolute paths; joined to the uploads folder those would point anywhere.
pub fn safe_rel(rel: &str) -> bool {
    !rel.is_empty() && !rel.contains("..") && !rel.contains('\\') && !rel.contains(':') && !rel.contains('\0') && !rel.starts_with('/')
}

/// `original_image` from an attachment's metadata: a file name beside the attached file.
fn original_file(app: &App, id: i64) -> Option<String> {
    metadata(app, id)["original_image"].as_str().filter(|f| !f.is_empty() && !f.contains('/') && !f.contains('\\') && !f.contains("..")).map(String::from)
}

pub fn metadata(app: &App, id: i64) -> serde_json::Value {
    match util::maybe_unserialize(&app.post_meta(id, "_wp_attachment_metadata")) {
        v @ serde_json::Value::Object(_) => v,
        _ => json!({}),
    }
}

pub fn delete_files(app: &App, p: &Post) {
    // Storage plugins remove their copies (same files list as add_attachment).
    hooks::do_action(app, "delete_attachment", &[json!(p.id), attachment_files(app, p.id)]);
    let rel = app.post_meta(p.id, "_wp_attached_file");
    if safe_rel(&rel) {
        let path = app.cfg.uploads_dir().join(&rel);
        // The generated sizes live next to the original.
        if let (Some(dir), Some(sizes)) = (path.parent(), metadata(app, p.id)["sizes"].as_object()) {
            for s in sizes.values() {
                if let Some(f) = s["file"].as_str().filter(|f| !f.contains('/') && !f.contains('\\') && !f.contains("..")) {
                    let _ = std::fs::remove_file(dir.join(f));
                }
            }
        }
        if let (Some(dir), Some(f)) = (path.parent(), original_file(app, p.id)) {
            let _ = std::fs::remove_file(dir.join(f));
        }
        let _ = std::fs::remove_file(path);
    }
}

// ------------------------------------------------------------------ image sizes

/// The registered sizes (name, width, height, crop), from Settings › Media like WordPress, plus
/// WordPress's 1536 and 2048 sizes and a 2560 one, so a wide or sharp screen gets a version near
/// what it shows instead of the original (often 4000–6000 px, several MB).
pub fn image_sizes(app: &App) -> Vec<(String, u32, u32, bool)> {
    let n = |k: &str, d: u32| app.opt(k).parse::<u32>().unwrap_or(d);
    let sizes = vec![
        ("thumbnail".to_string(), n("thumbnail_size_w", 150), n("thumbnail_size_h", 150), app.opt("thumbnail_crop") != "0"),
        ("medium".to_string(), n("medium_size_w", 300), n("medium_size_h", 300), false),
        ("medium_large".to_string(), n("medium_large_size_w", 768), n("medium_large_size_h", 0), false),
        ("large".to_string(), n("large_size_w", 1024), n("large_size_h", 1024), false),
        ("1536x1536".to_string(), 1536, 1536, false),
        ("2048x2048".to_string(), 2048, 2048, false),
        ("2560x2560".to_string(), 2560, 2560, false),
    ];
    sizes.into_iter().filter(|(_, w, h, _)| *w > 0 || *h > 0).collect()
}

/// Resize an uploaded image into the registered sizes (only sizes smaller than the original),
/// saved next to it as `name-WxH.ext`. Returns WordPress's `sizes` metadata.
pub fn make_sizes(app: &App, dir: &std::path::Path, name: &str, data: &[u8]) -> serde_json::Value {
    let Some((_, ext)) = name.rsplit_once('.') else { return json!({}) };
    let ext = ext.to_ascii_lowercase();
    let format = match ext.as_str() {
        "jpg" | "jpeg" => image::ImageFormat::Jpeg,
        "png" => image::ImageFormat::Png,
        "webp" => image::ImageFormat::WebP,
        _ => return json!({}), // GIFs may be animated; SVGs are vectors
    };
    // Very large images would need a lot of memory; leave them as they are.
    if let Ok(sz) = imagesize::blob_size(data) {
        if sz.width * sz.height > 40_000_000 {
            return json!({});
        }
    }
    // Decoding limits too, in case the header lied about the size (decompression bombs).
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8000);
    limits.max_image_height = Some(8000);
    limits.max_alloc = Some(160 << 20);
    reader.limits(limits);
    let Ok(img) = reader.decode() else { return json!({}) };
    sizes_from(app, dir, name, &img)
}

/// [`make_sizes`] from an image already decoded (`name`: the saved file's name).
pub fn sizes_from(app: &App, dir: &std::path::Path, name: &str, img: &image::DynamicImage) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    let Some((stem, ext)) = name.rsplit_once('.') else { return json!({}) };
    let ext = ext.to_ascii_lowercase();
    let format = match ext.as_str() {
        "jpg" | "jpeg" => image::ImageFormat::Jpeg,
        "png" => image::ImageFormat::Png,
        "webp" => image::ImageFormat::WebP,
        _ => return json!({}),
    };
    let (ow, oh) = (img.width(), img.height());
    let mime = mime_guess::from_ext(&ext).first_or_octet_stream().to_string();
    // Largest first, each made from the last one big enough (resizing a 6000 px original for
    // every size made big uploads slow).
    let mut list = image_sizes(app);
    list.sort_by_key(|(_, w, h, _)| std::cmp::Reverse(u64::from(*w).max(u64::from(*h))));
    let mut base: Option<image::DynamicImage> = None;
    for (size, w, h, crop) in list {
        let (tw, th) = if crop && w > 0 && h > 0 {
            if ow <= w && oh <= h {
                continue;
            }
            (w.min(ow), h.min(oh))
        } else {
            // Fit inside w×h (0 = no limit), keeping the aspect ratio.
            let sw = if w > 0 { w as f64 / ow as f64 } else { f64::INFINITY };
            let sh = if h > 0 { h as f64 / oh as f64 } else { f64::INFINITY };
            let s = sw.min(sh);
            if s >= 1.0 {
                continue;
            }
            (((ow as f64) * s).round().max(1.0) as u32, ((oh as f64) * s).round().max(1.0) as u32)
        };
        let from = base.as_ref().filter(|b| b.width() >= tw && b.height() >= th).unwrap_or(img);
        let resized = if crop && w > 0 && h > 0 { from.resize_to_fill(tw, th, image::imageops::FilterType::CatmullRom) } else { from.resize_exact(tw, th, image::imageops::FilterType::CatmullRom) };
        let file = format!("{stem}-{tw}x{th}.{ext}");
        let mut buf = std::io::Cursor::new(Vec::new());
        let ok = match format {
            image::ImageFormat::Jpeg => resized.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82)).is_ok(),
            // Lossy, like the JPEGs (the image crate only writes lossless WebP: several times larger).
            image::ImageFormat::WebP => {
                *buf.get_mut() = crate::webp::encode(&resized, crate::webp::quality(app));
                !buf.get_ref().is_empty()
            }
            _ => resized.write_to(&mut buf, format).is_ok(),
        };
        if ok && std::fs::write(dir.join(&file), buf.get_ref()).is_ok() {
            out.insert(size, json!({"file": file, "width": tw, "height": th, "mime-type": mime, "filesize": buf.get_ref().len()}));
        }
        // A cropped size has another shape: not a source for the others.
        if !(crop && w > 0 && h > 0) {
            base = Some(resized);
        }
    }
    serde_json::Value::Object(out)
}

/// Regenerate the sizes of one attachment (after changing Settings › Media, or for old uploads).
pub fn regenerate(app: &App, id: i64) -> Result<usize, String> {
    let rel = app.post_meta(id, "_wp_attached_file");
    if !safe_rel(&rel) {
        return Err("No file.".into());
    }
    let path = app.cfg.uploads_dir().join(&rel);
    let data = std::fs::read(&path).map_err(|e| e.to_string())?;
    let dir = path.parent().ok_or("bad path")?.to_path_buf();
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut meta = metadata(app, id);
    if let Some(old) = meta["sizes"].as_object() {
        for s in old.values() {
            if let Some(f) = s["file"].as_str().filter(|f| !f.contains('/') && !f.contains('\\') && !f.contains("..") && *f != name) {
                let _ = std::fs::remove_file(dir.join(f));
            }
        }
    }
    if let Ok(size) = imagesize::blob_size(&data) {
        meta["width"] = json!(size.width);
        meta["height"] = json!(size.height);
    }
    meta["file"] = json!(rel);
    let sizes = make_sizes(app, &dir, &name, &data);
    let n = sizes.as_object().map(|o| o.len()).unwrap_or(0);
    meta["sizes"] = sizes;
    app.set_post_meta(id, "_wp_attachment_metadata", &util::php_serialize(&meta));
    Ok(n)
}

/// URL of one size of an attachment (falls back to the original).
pub fn size_url(app: &App, id: i64, size: &str) -> String {
    let rel = app.post_meta(id, "_wp_attached_file");
    let meta = metadata(app, id);
    match (meta["sizes"][size]["file"].as_str(), rel.rsplit_once('/')) {
        (Some(f), Some((dir, _))) => app.content_url(&format!("uploads/{dir}/{f}")),
        (Some(f), None) => app.content_url(&format!("uploads/{f}")),
        _ => app.content_url(&format!("uploads/{rel}")),
    }
}

/// wp_calculate_image_srcset(): every stored width of the image, plus a `sizes` hint.
pub fn srcset(app: &App, id: i64) -> Option<(String, String, u64, u64)> {
    srcset_from(app, id, &metadata(app, id))
}

fn srcset_from(app: &App, id: i64, meta: &serde_json::Value) -> Option<(String, String, u64, u64)> {
    let (w, h) = (meta["width"].as_u64()?, meta["height"].as_u64()?);
    let rel = app.post_meta(id, "_wp_attached_file");
    let dir = rel.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
    let mut list = vec![(w, app.content_url(&format!("uploads/{rel}")))];
    for (name, s) in meta["sizes"].as_object()? {
        if name == "thumbnail" && app.opt("thumbnail_crop") != "0" {
            continue; // cropped thumbnails have a different shape
        }
        if let (Some(f), Some(sw)) = (s["file"].as_str(), s["width"].as_u64()) {
            list.push((sw, app.content_url(&format!("uploads/{dir}{f}"))));
        }
    }
    if list.len() < 2 {
        return None;
    }
    list.sort_by_key(|(w, _)| *w);
    list.dedup_by_key(|(w, _)| *w);
    let set = list.iter().map(|(w, u)| format!("{u} {w}w")).collect::<Vec<_>>().join(", ");
    Some((set, format!("(max-width: {w}px) 100vw, {w}px"), w, h))
}

/// wp_filter_content_tags(): give content images srcset/sizes, width/height and lazy loading.
pub fn filter_content_images(app: &App, html: &str) -> String {
    static IMG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"<img\b[^>]*>"#).unwrap());
    static ID: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"wp-image-(\d+)"#).unwrap());
    if !html.contains("<img") {
        return html.to_string();
    }
    let widths = crate::themes::active(app).map(|t| (t.content_width, t.wide_width)).unwrap_or((0, 0));
    // Every image of the page in one go, then the posts they belong to: a few queries for the
    // page, not three per image (#50).
    let ids: Vec<i64> = IMG.find_iter(html).filter(|m| !m.as_str().contains("srcset=")).filter_map(|m| ID.captures(m.as_str()).and_then(|c| c[1].parse().ok())).collect();
    // Without a request cache nothing is kept, and the lookups would only add queries.
    if !ids.is_empty() && crate::reqcache::active() {
        app.prime_posts(&ids);
        let parents: Vec<i64> = ids.iter().filter_map(|id| app.get_post(*id)).map(|p| p.parent).filter(|p| *p > 0).collect();
        app.prime_posts(&parents);
    }
    let mut first = true;
    IMG.replace_all(html, |c: &regex::Captures| {
        let tag = c[0].to_string();
        let mut extra = String::new();
        if !tag.contains("srcset=") {
            // Only an image the viewer may see (as the gallery shortcode): one attached to a private
            // post or kept for an agent would give away its files' addresses otherwise.
            let seen = |id: i64| app.get_post(id).is_some_and(|p| p.post_type == "attachment" && (crate::frontend::visible(app, &p) || app.current_user_can_for("edit_post", p.id)));
            if let Some(id) = ID.captures(&tag).and_then(|m| m[1].parse::<i64>().ok()).filter(|id| seen(*id)) {
                let meta = metadata(app, id);
                if let Some((set, _, w, h)) = srcset_from(app, id, &meta) {
                    extra.push_str(&format!(" srcset=\"{}\"", util::esc_attr(&set)));
                    // A `sizes` the author or theme wrote stays.
                    if !tag.contains(" sizes=") {
                        let at = c.get(0).map_or(0, |m| m.start());
                        extra.push_str(&format!(" sizes=\"{}\"", content_sizes(&tag, &meta, figure_class(&html[..at]), widths)));
                    }
                    if !tag.contains("width=") {
                        extra.push_str(&format!(" width=\"{w}\" height=\"{h}\""));
                    }
                }
            }
        }
        // The first image is usually above the fold: load it right away.
        if !tag.contains("loading=") && !first {
            extra.push_str(" loading=\"lazy\"");
        }
        if !tag.contains("decoding=") {
            extra.push_str(" decoding=\"async\"");
        }
        first = false;
        if extra.is_empty() {
            return tag;
        }
        let end = if tag.ends_with("/>") { tag.len() - 2 } else { tag.len() - 1 };
        format!("{}{extra}{}", tag[..end].trim_end(), &tag[end..])
    })
    .to_string()
}

/// The class of the `<figure>` an image is in (the HTML before the image), if it is in one.
fn figure_class(before: &str) -> &str {
    let mut start = before.len().saturating_sub(600);
    while !before.is_char_boundary(start) {
        start += 1;
    }
    let tail = &before[start..];
    match tail.rfind("<figure") {
        Some(i) if !tail[i..].contains("</figure") => {
            let open = &tail[i..];
            let open = &open[..open.find('>').unwrap_or(open.len())];
            open.split_once("class=\"").map(|(_, r)| r.split('"').next().unwrap_or("")).unwrap_or("")
        }
        _ => "",
    }
}

/// `sizes` for an image in content: the width it is shown at (its `width` attribute, else the
/// size file in `src`, else the original), at most the theme's content width (wide-aligned: its
/// wide width; full-width: the screen). The browser then takes the smallest file that is sharp.
fn content_sizes(tag: &str, meta: &serde_json::Value, figure: &str, (content, wide): (u32, u32)) -> String {
    static WIDTH: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\swidth="(\d+)""#).unwrap());
    static SRC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\ssrc="([^"]*)""#).unwrap());
    let classes: Vec<&str> = figure.split_whitespace().collect();
    if classes.contains(&"alignfull") {
        return "100vw".into();
    }
    let original = meta["width"].as_u64().unwrap_or(0);
    let shown = WIDTH.captures(tag).and_then(|m| m[1].parse::<u64>().ok()).filter(|w| *w > 0).or_else(|| {
        let src = SRC.captures(tag)?.get(1)?.as_str().rsplit('/').next()?.to_string();
        meta["sizes"].as_object()?.values().find(|s| s["file"].as_str() == Some(src.as_str()))?["width"].as_u64()
    });
    let mut w = shown.unwrap_or(original);
    let cap = if classes.contains(&"alignwide") { wide } else { content };
    if cap > 0 && !classes.contains(&"alignleft") && !classes.contains(&"alignright") {
        w = w.min(u64::from(cap));
    }
    if w == 0 {
        return "100vw".into();
    }
    format!("(max-width: {w}px) 100vw, {w}px")
}

/// Serve a file from rp-content/uploads or a theme folder (what the web server does ).
/// A regular file under `root` with its metadata, opened without following a link anywhere on
/// the way (and without blocking on a FIFO).
/// With `part`, a big file gives only the bytes asked for (first and last, inclusive) and the
/// span read; small files are read whole (the range is cut from them later).
fn open_static(root: &std::path::Path, rel: &str, part: Option<(u64, Option<u64>)>) -> Option<(std::fs::Metadata, Vec<u8>, Option<(u64, u64)>)> {
    #[cfg(unix)]
    {
        use std::io::{Read, Seek};
        let mut f = crate::plugins::files::at::open_file_under(root, rel).ok()?;
        let meta = f.metadata().ok()?;
        let len = meta.len();
        if let Some((start, end)) = part.filter(|_| len > PART_FROM) {
            let end = end.unwrap_or(len.saturating_sub(1)).min(len.saturating_sub(1));
            if start < len && start <= end {
                f.seek(std::io::SeekFrom::Start(start)).ok()?;
                let mut data = Vec::with_capacity((end - start + 1) as usize);
                f.take(end - start + 1).read_to_end(&mut data).ok()?;
                return Some((meta, data, Some((start, end))));
            }
        }
        let mut data = Vec::with_capacity(len as usize);
        f.read_to_end(&mut data).ok()?;
        Some((meta, data, None))
    }
    #[cfg(not(unix))]
    {
        let _ = part;
        let data = crate::archive::read_listed(root, rel).ok()?;
        Some((std::fs::metadata(root.join(rel)).ok()?, data, None))
    }
}

/// Files bigger than this answer a byte range by reading only that range (video seeking read the
/// whole file for every request).
const PART_FROM: u64 = 1 << 20;

pub fn serve_static(app: &App, path: &str) -> Option<crate::http::Resp> {
    serve_static_part(app, path, None)
}

/// serve_static for one byte range (first, last inclusive; None = to the end): a big file answers
/// 206 with just those bytes. Only for a plain Range request (no validators): server::conditional
/// handles the rest.
pub fn serve_static_part(app: &App, path: &str, part: Option<(u64, Option<u64>)>) -> Option<crate::http::Resp> {
    let rel = path.strip_prefix("/rp-content/").or_else(|| path.strip_prefix("/wp-content/"))?;
    if rel.contains("..") || rel.contains('\0') {
        return None;
    }
    // A plugin's public files (plugin-public/<slug>/…) live in its private folder's `_public/`.
    let public_owned: String;
    let public_file = rel.starts_with("plugin-public/");
    let rel = match rel.strip_prefix("plugin-public/") {
        Some(rest) => {
            let (slug, inner) = rest.split_once('/')?;
            let ext = inner.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if slug.is_empty() || slug.starts_with('.') || inner.is_empty() || !crate::plugins::files::PUBLIC_TYPES.contains(&ext.as_str()) {
                return None;
            }
            public_owned = format!("plugin-files/{slug}/_public/{inner}");
            public_owned.as_str()
        }
        None => rel,
    };
    // A content-hashed name (style.3fa9c1d2e0.css, see fingerprint.rs) is the file without the hash.
    let hashed: Option<String>;
    let owned: String;
    let rel = match crate::fingerprint::split(rel) {
        Some((orig, h)) if (rel.starts_with("themes/") || rel.starts_with("plugins/") || public_file) && !app.cfg.content_path().join(rel).is_file() => {
            hashed = Some(h);
            owned = orig;
            owned.as_str()
        }
        _ => {
            hashed = None;
            rel
        }
    };
    // Workspace files (AI drafts) are only served to administrators, or through a preview's signed
    // folder (the preview page's sandbox keeps the login cookie off its file requests).
    let signed: String;
    let via_signature = rel.starts_with("ai-preview/");
    let (rel, workspace) = match rel.strip_prefix("ai-preview/").and_then(|r| crate::themes::preview_path(app, r)) {
        Some(p) => {
            let (key, file) = p.split_once('/').unwrap_or((p.as_str(), ""));
            signed = format!("{}/{file}", crate::themes::preview_rel(key)?);
            (signed.as_str(), true)
        }
        // A previewed child theme's relative links (`@import "../parent/style.css"`, its fonts)
        // land beside it in the signed folder: an installed theme there is served as the public
        // file it already is.
        None if via_signature => {
            let mut seg = rel.splitn(4, '/').skip(2);
            let (theme, rest) = (seg.next().unwrap_or(""), seg.next().unwrap_or(""));
            if theme.is_empty() || theme.starts_with('.') || rest.is_empty() || !app.cfg.content_path().join("themes").join(theme).is_dir() {
                return None;
            }
            signed = format!("themes/{theme}/{rest}");
            (signed.as_str(), false)
        }
        None => (rel, rel.starts_with("ai-workspace/") && crate::app::current_user_id() > 0 && app.current_user_can("manage_options")),
    };
    // Plugins: browser files (scripts, styles, images, fonts, media) in a sub-folder of the plugin,
    // like WordPress plugins' js/, css/, build/ or assets/; never the plugin's main files or code
    // the server runs (checked by extension below).
    const BROWSER: &[&str] = &["js", "mjs", "css", "map", "png", "jpg", "jpeg", "gif", "webp", "avif", "svg", "ico", "woff", "woff2", "ttf", "otf", "eot", "mp4", "webm", "mp3", "ogg", "wav"];
    let plugin_file = rel.starts_with("plugins/") && rel.matches('/').count() >= 3 && !rel.contains("/node_modules/") && !rel.contains("/.") && {
        let ext = rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        BROWSER.contains(&ext.as_str())
    };
    let allowed = rel.starts_with("uploads/") || rel.starts_with("themes/") || workspace || plugin_file || public_file;
    if !allowed {
        return None;
    }
    // Never hidden files or folders (.env, .git, .htaccess) anywhere.
    if rel.split('/').any(|seg| seg.starts_with('.')) {
        return None;
    }
    // A plugin's entry file is the code its runtime runs (server-side JavaScript too): not a download.
    if plugin_file {
        let mut parts = rel.splitn(3, '/');
        let (_, slug, inner) = (parts.next(), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if app.plugins.find(app, slug).is_some_and(|p| p.manifest.entry.as_deref().is_some_and(|e| !e.is_empty() && e.trim_start_matches("./") == inner)) {
            return None;
        }
    }
    let file = app.cfg.content_path().join(rel);
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if ["php", "toml", "sqlite", "db", "json", "wat", "wasm", "py", "rb", "sh", "js"].contains(&ext.as_str())
        && !rel.starts_with("uploads/")
        && !(ext == "js" && (rel.starts_with("themes/") || workspace || plugin_file))
    {
        return None;
    }
    // Never through a link: a link planted in uploads or a theme could point at any file the
    // server can read. Each folder is opened from the content folder down.
    // Theme and plugin stylesheets go out minified (uploads are served as they are): read whole.
    let minified = ext == "css" && !rel.starts_with("uploads/") && app.opt("rp_minify") != "0";
    let (meta, data, span) = open_static(&crate::config::real_path(app.cfg.content_path()).ok()?, rel, part.filter(|_| !minified && !workspace))?;
    let data = if minified { crate::minify::css_file(&file, data) } else { data };
    let full_len = if span.is_some() { meta.len() } else { data.len() as u64 };
    let mime = mime_guess::from_path(&file).first_or_octet_stream().to_string();
    // Hashed names never change: a year, immutable. An outdated hash gets today's file briefly.
    let cache = if workspace {
        "no-store"
    } else if let Some(h) = &hashed {
        if crate::fingerprint::hash(&file).as_deref() == Some(h.as_str()) {
            "public, max-age=31536000, immutable"
        } else {
            "public, max-age=60"
        }
    } else if rel.starts_with("uploads/site-icon/") {
        "public, max-age=31536000, immutable"
    } else if rel.starts_with("uploads/") {
        // Uploads keep their name for life (a new upload gets a new name): a week, then a
        // cheap check (304) while the copy is used for one more day.
        "public, max-age=604800, stale-while-revalidate=86400"
    } else {
        "public, max-age=3600, stale-while-revalidate=86400"
    };
    // Validators, so an expired copy is checked (304) instead of downloaded again; the server
    // answers If-None-Match / If-Modified-Since and byte ranges (server::conditional).
    let modified = meta.modified().ok().map(chrono::DateTime::<chrono::Utc>::from);
    let etag = format!("\"{:x}-{:x}\"", full_len, modified.map(|m| m.timestamp_nanos_opt().unwrap_or(0)).unwrap_or(0));
    let mut r = crate::http::Resp::new(200, &mime, data).header("Cache-Control", cache);
    if let Some((start, end)) = span {
        r.status = 206;
        r = r.header("Content-Range", &format!("bytes {start}-{end}/{full_len}"));
    }
    if !workspace {
        r = r.header("ETag", &etag).header("Accept-Ranges", "bytes");
        if let Some(m) = modified {
            r = r.header("Last-Modified", &m.format("%a, %d %b %Y %H:%M:%S GMT").to_string());
        }
    }
    if workspace {
        // Unapproved agent files: never active content in the site's origin.
        r = r.header("X-Content-Type-Options", "nosniff").header("Content-Security-Policy", "sandbox allow-scripts");
    }
    // Public files may be read from any origin (never with cookies: `*` rules that out). Fonts and
    // module scripts need it from sandboxed pages, such as theme previews (origin "null"), and
    // from screenshots of a page (file://). Not the cookie-only workspace path.
    if !workspace || via_signature {
        r = r.header("Access-Control-Allow-Origin", "*");
    }
    if !workspace && !rel.starts_with("uploads/") && (ext == "svg" || plugin_file || public_file) {
        // Opened directly, an SVG is a document in the site's origin: no scripts in it. Plugin
        // files are served only as the type their extension says.
        r = r.header("X-Content-Type-Options", "nosniff");
        if ext == "svg" {
            r = r.header("Content-Security-Policy", "script-src 'none'; object-src 'none'; base-uri 'none'");
        }
    }
    if rel.starts_with("uploads/") {
        // Uploaded files are content, never scripts that run in the site's origin (whatever
        // their type: html, xhtml, svg, xml…).
        // Documents (html, xhtml, svg, xml) also open sandboxed: no forms, no top-level
        // navigation, an opaque origin, so an uploaded page can't pose as the site.
        let document = matches!(ext.as_str(), "html" | "htm" | "xhtml" | "xht" | "svg" | "xml" | "xsl");
        let csp = if document { "sandbox; script-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'" } else { "script-src 'none'; object-src 'none'; base-uri 'none'" };
        r = r.header("X-Content-Type-Options", "nosniff").header("Content-Security-Policy", csp);
    }
    Some(r)
}

/// A form field holding a media item's id, with the media library dialog (rpMedia) to choose or
/// upload one: preview, Choose / Replace, Remove. `kind`: "image" (images only) or "file" (any).
/// `id_attr` is the input's id (for a `<label for>`); the label text is for screen readers.
pub fn field_html(app: &App, name: &str, id_attr: &str, value: i64, kind: &str, label: &str) -> String {
    let kind = if kind == "image" { "image" } else { "file" };
    let item = app.get_post(value).filter(|p| p.post_type == "attachment").map(|p| {
        let url = attachment_url(app, &p);
        let is_image = p.mime_type.starts_with("image/");
        let file = url.rsplit('/').next().unwrap_or("").to_string();
        serde_json::json!({"id": p.id, "url": url, "thumb": if is_image { url.clone() } else { String::new() }, "title": crate::util::strip_tags(&p.title), "mime": p.mime_type, "isImage": is_image, "filename": file, "ext": file.rsplit('.').next().unwrap_or("").to_uppercase()})
    });
    let value = if item.is_some() { value } else { 0 };
    let esc = crate::util::esc_attr;
    format!(
        r#"<div class="rp-media-field" x-data="mediaField({value}, {item}, '{kind}')"><input type="hidden" name="{name}"{id_attr} value="{v}"><div class="mf-preview" x-show="item" x-cloak><template x-if="item"><div><img x-show="item.thumb" :src="item.thumb" alt=""><span class="mf-file" x-show="!item.thumb"><span class="mf-ext" x-text="item.ext"></span> <span x-text="item.title"></span></span></div></template></div><div class="mf-actions"><button type="button" class="button" @click="choose()" :aria-label="(id ? 'Replace ' : 'Choose ') + '{label_js}'"><span x-text="id ? 'Replace' : '{choose}'">{choose}</span></button> <button type="button" class="button-link-delete" x-show="id" x-cloak @click="clear()" aria-label="Remove {label_attr}">Remove</button><span class="ajax-error" x-show="error" x-text="error"></span></div></div>"#,
        item = esc(&item.map(|i| i.to_string()).unwrap_or_else(|| "null".into())),
        name = esc(name),
        id_attr = if id_attr.is_empty() { String::new() } else { format!(" id=\"{}\"", esc(id_attr)) },
        v = if value > 0 { value.to_string() } else { String::new() },
        choose = if kind == "image" { "Choose image" } else { "Choose file" },
        label_js = esc(&label.replace(['\\', '\''], "")),
        label_attr = esc(label),
    )
}

/// Media an agent made or saved (title and alt chosen by the model): its record (title, alt,
/// address) is hidden from visitors' media lists until a published post uses it as its image or
/// it is attached to one, so text an agent was steered into writing can't leave the site through
/// the public media list. The file itself still works wherever a page uses it.
pub const AGENT_MADE: &str = "_rp_agent_made";

/// Whether visitors may see this unattached attachment's record.
pub fn unattached_public(app: &App, p: &crate::posts::Post) -> bool {
    if p.post_type != "attachment" {
        return false;
    }
    if app.post_meta(p.id, AGENT_MADE).is_empty() || app.current_user_can_for("edit_post", p.id) {
        return true;
    }
    !app.db
        .col_i64(
            "SELECT p.ID FROM {postmeta} m JOIN {posts} p ON p.ID = m.post_id WHERE m.meta_key = '_thumbnail_id' AND m.meta_value = ? AND p.post_status = 'publish' LIMIT 1",
            &[p.id.to_string().into()],
        )
        .is_empty()
}

#[cfg(all(test, unix))]
mod link_tests {
    /// A link planted in uploads or a theme never serves what it points at.
    #[test]
    fn static_files_never_follow_links() {
        let app = crate::testsite::site("static-links");
        let content = app.cfg.content_path();
        let outside = std::env::temp_dir().join(format!("rp-static-outside-{}", std::process::id()));
        std::fs::create_dir_all(outside.join("dir")).unwrap();
        std::fs::write(outside.join("secret.png"), "private").unwrap();
        std::fs::write(outside.join("dir/secret.png"), "private").unwrap();
        std::fs::create_dir_all(content.join("uploads/2024")).unwrap();
        std::fs::write(content.join("uploads/2024/real.png"), "real").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.png"), content.join("uploads/2024/link.png")).unwrap();
        std::os::unix::fs::symlink(outside.join("dir"), content.join("uploads/linked")).unwrap();
        let theme = content.join("themes").join(crate::themes::DEFAULT_THEME);
        std::fs::create_dir_all(&theme).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.png"), theme.join("logo-link.png")).unwrap();
        assert_eq!(super::serve_static(&app, "/rp-content/uploads/2024/real.png").expect("a real file").body, b"real".to_vec());
        assert!(super::serve_static(&app, "/rp-content/uploads/2024/link.png").is_none());
        assert!(super::serve_static(&app, "/wp-content/uploads/linked/secret.png").is_none());
        assert!(super::serve_static(&app, &format!("/rp-content/themes/{}/logo-link.png", crate::themes::DEFAULT_THEME)).is_none());
        let _ = std::fs::remove_dir_all(&outside);
        // A range of a big file reads just that range, with the whole file's validators.
        let big: Vec<u8> = (0..(3u32 << 20)).map(|i| (i % 251) as u8).collect();
        std::fs::write(content.join("uploads/2024/big.mp4"), &big).unwrap();
        let whole = super::serve_static(&app, "/rp-content/uploads/2024/big.mp4").unwrap();
        let part = super::serve_static_part(&app, "/rp-content/uploads/2024/big.mp4", Some((1_000_000, Some(1_000_009)))).unwrap();
        let h = |r: &crate::http::Resp, k: &str| r.headers.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
        assert_eq!((part.status, part.body.as_slice()), (206, &big[1_000_000..=1_000_009]));
        assert_eq!(h(&part, "Content-Range").as_deref(), Some(format!("bytes 1000000-1000009/{}", big.len()).as_str()));
        assert_eq!(h(&part, "ETag"), h(&whole, "ETag"));
        let tail = super::serve_static_part(&app, "/rp-content/uploads/2024/big.mp4", Some((big.len() as u64 - 4, None))).unwrap();
        assert_eq!(tail.body, big[big.len() - 4..].to_vec());
        // Past the end: the whole file, and server::conditional answers 416.
        assert_eq!(super::serve_static_part(&app, "/rp-content/uploads/2024/big.mp4", Some((big.len() as u64, None))).unwrap().status, 200);
    }
}

#[cfg(test)]
mod content_url_tests {
    /// Content URLs follow the folder in use (#21), but only ever as one of the two served
    /// prefixes: a full or nested `content_dir` never leaks into a link.
    #[test]
    fn content_urls_use_a_served_prefix() {
        for (dir, want) in [
            ("rp-content", "/rp-content"),
            ("wp-content", "/wp-content"),
            ("wp-content/", "/wp-content"),
            ("old-site/wp-content", "/wp-content"),
            ("/srv/secret/site/wp-content", "/wp-content"),
            ("/srv/secret/site/rp-content", "/rp-content"),
            ("/srv/secret/data", "/rp-content"),
            ("content", "/rp-content"),
        ] {
            let cfg: crate::config::Config = toml::from_str(&format!("content_dir = {dir:?}\nsecret_key = \"x\"")).unwrap();
            assert_eq!(cfg.content_url_path(), want, "{dir}");
        }
    }

    /// Offloaded media: links under either prefix go to the remote base, so a migrated site's
    /// `/wp-content/uploads/` links move too.
    #[test]
    fn offload_rewrites_both_prefixes() {
        let app = crate::testsite::site("offload-prefixes");
        app.update_option("rp_media_url_base", "https://cdn.example/media");
        let site = app.site_url("");
        let site = site.trim_end_matches('/');
        let html = format!("<img src=\"{site}/wp-content/uploads/a.png\"><img src=\"/rp-content/uploads/b.png\"><img src='/wp-content/uploads/c.png'><a href=\"/wp-content/plugins/x.js\">");
        let out = super::rewrite_media_urls(&app, &html);
        assert_eq!(out, "<img src=\"https://cdn.example/media/a.png\"><img src=\"https://cdn.example/media/b.png\"><img src='https://cdn.example/media/c.png'><a href=\"/wp-content/plugins/x.js\">");
    }
}

#[cfg(test)]
mod responsive_tests {
    use serde_json::json;

    /// A wide upload gets sizes up to 2560 (a sharp or wide screen takes one of them, not the
    /// original), each the right shape, and srcset lists them all.
    #[test]
    fn big_uploads_get_big_sizes() {
        let app = crate::testsite::site("big-sizes");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let img = image::RgbImage::from_fn(3000, 2000, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8]));
        let mut jpg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
        let id = super::upload(&app, "wide.jpg", jpg.get_ref(), None, 0).unwrap();
        let meta = super::metadata(&app, id);
        let dims = |s: &str| (meta["sizes"][s]["width"].as_u64().unwrap(), meta["sizes"][s]["height"].as_u64().unwrap());
        assert_eq!(dims("2560x2560"), (2560, 1707));
        assert_eq!(dims("2048x2048"), (2048, 1365));
        assert_eq!(dims("1536x1536"), (1536, 1024));
        assert_eq!(dims("large"), (1024, 683));
        assert_eq!(dims("medium"), (300, 200));
        assert_eq!(dims("thumbnail"), (150, 150), "cropped");
        let up = app.cfg.uploads_dir();
        for s in meta["sizes"].as_object().unwrap().values() {
            let f = s["file"].as_str().unwrap();
            assert_eq!(imagesize::size(up.join(f)).map(|d| (d.width as u64, d.height as u64)).unwrap(), (s["width"].as_u64().unwrap(), s["height"].as_u64().unwrap()), "{f}");
        }
        let (set, ..) = super::srcset(&app, id).unwrap();
        for w in ["1536w", "2048w", "2560w", "3000w"] {
            assert!(set.contains(w), "{set}");
        }
        // Smaller than a size: no copy for it.
        let small = image::RgbImage::from_pixel(1200, 800, image::Rgb([9, 9, 9]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(small).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let id = super::upload(&app, "small.png", png.get_ref(), None, 0).unwrap();
        assert!(super::metadata(&app, id)["sizes"].get("1536x1536").is_none());
    }

    /// Content images: `sizes` is the width they're shown at, capped by the theme's content width.
    #[test]
    fn content_images_ask_for_their_shown_width() {
        let meta = json!({"width": 3000, "sizes": {"large": {"file": "a-1024x683.jpg", "width": 1024}}});
        let s = |tag: &str, fig: &str, w: (u32, u32)| super::content_sizes(tag, &meta, fig, w);
        assert_eq!(s(r#"<img src="/u/a.jpg">"#, "", (0, 0)), "(max-width: 3000px) 100vw, 3000px", "no theme width: as before");
        assert_eq!(s(r#"<img src="/u/a-1024x683.jpg">"#, "wp-block-image size-large", (0, 0)), "(max-width: 1024px) 100vw, 1024px", "the size in src");
        assert_eq!(s(r#"<img src="/u/a.jpg" width="400">"#, "", (720, 0)), "(max-width: 400px) 100vw, 400px", "its width attribute");
        assert_eq!(s(r#"<img src="/u/a.jpg">"#, "wp-block-image size-full", (720, 1200)), "(max-width: 720px) 100vw, 720px", "the content column");
        assert_eq!(s(r#"<img src="/u/a.jpg">"#, "wp-block-image alignwide", (720, 1200)), "(max-width: 1200px) 100vw, 1200px");
        assert_eq!(s(r#"<img src="/u/a.jpg">"#, "wp-block-image alignfull size-full", (720, 1200)), "100vw");
        assert_eq!(super::figure_class(r#"<p>é</p><figure class="wp-block-image alignwide"><a href="x">"#), "wp-block-image alignwide");
        assert_eq!(super::figure_class(r#"<figure class="x"><img></figure><p>"#), "", "a closed figure isn't this image's");
    }

    /// An image attached to a private post gives its files away to nobody who can't see it
    /// (same rule as the gallery shortcode).
    #[test]
    fn private_images_get_no_srcset() {
        let app = crate::testsite::site("private-srcset");
        app.update_option("uploads_use_yearmonth_folders", "0");
        crate::app::set_current_user(1);
        let private = app.save_post(crate::posts::PostInput { title: Some("Plans".into()), status: Some("private".into()), ..Default::default() }).unwrap();
        let img = image::RgbImage::from_pixel(1600, 900, image::Rgb([20, 30, 40]));
        let mut jpg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
        let id = super::upload(&app, "secret-plan.jpg", jpg.get_ref(), None, private).unwrap();
        let html = format!(r#"<img class="wp-image-{id}" src="/x.jpg">"#);
        assert!(super::filter_content_images(&app, &html).contains("secret-plan-"), "its editor sees the sizes");
        crate::app::set_current_user(0);
        let out = super::filter_content_images(&app, &html);
        assert!(!out.contains("secret-plan") && !out.contains("srcset"), "{out}");
    }

    /// Images in content are looked up together: the queries for a page don't grow with its
    /// images (#50).
    #[test]
    fn content_images_cost_the_same_few_queries() {
        let app = crate::testsite::site("srcset-queries");
        app.update_option("uploads_use_yearmonth_folders", "0");
        crate::app::set_current_user(1);
        let post = app.save_post(crate::posts::PostInput { title: Some("Gallery".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        crate::app::set_current_user(0);
        let mut ids = Vec::new();
        for i in 0..10 {
            let img = image::RgbImage::from_pixel(1600, 900, image::Rgb([i * 20, 30, 40]));
            let mut jpg = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(img).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
            ids.push(super::upload(&app, &format!("g{i}.jpg"), jpg.get_ref(), None, post).unwrap());
        }
        let html = |n: usize| ids[..n].iter().map(|id| format!(r#"<figure class="wp-block-image"><img class="wp-image-{id}" src="/x.jpg"></figure>"#)).collect::<String>();
        // As in a page view: a request, its cache empty at the start. Tests running at the same
        // time empty it too (any write, process-wide): measure again until no write came between.
        let cost = |n: usize| {
            for attempt in 0.. {
                crate::reqcache::invalidate();
                crate::reqcache::begin();
                let before = crate::reqcache::generation();
                crate::db::take_stats();
                let out = super::filter_content_images(&app, &html(n));
                let q = crate::db::take_stats().0;
                crate::reqcache::end();
                assert_eq!(out.matches(" srcset=").count(), n, "{out}");
                if crate::reqcache::generation() == before || attempt == 200 {
                    return q;
                }
            }
            unreachable!()
        };
        let (one, ten) = (cost(1), cost(10));
        assert!(ten <= one && ten <= 6, "one image: {one} queries, ten: {ten}");
        // Outside a request (agent tools, background rendering) nothing can be kept: looking
        // images up ahead would only add queries, so each costs what it did before (#50).
        let plain = |n: usize| {
            crate::db::take_stats();
            super::filter_content_images(&app, &html(n));
            crate::db::take_stats().0
        };
        let (one, ten) = (plain(1), plain(10));
        assert!(one <= 4 && ten <= 40, "uncached, one image: {one} queries, ten: {ten}");
    }

    /// What a theme or author already wrote stays: a srcset leaves the tag alone, a sizes is kept.
    #[test]
    fn written_srcset_and_sizes_stay() {
        let app = crate::testsite::site("own-sizes");
        app.update_option("uploads_use_yearmonth_folders", "0");
        let img = image::RgbImage::from_pixel(1600, 900, image::Rgb([20, 30, 40]));
        let mut jpg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
        let id = super::upload(&app, "own.jpg", jpg.get_ref(), None, 0).unwrap();
        let own = format!(r#"<img class="wp-image-{id}" src="/a.jpg" srcset="/a.jpg 1600w" sizes="50vw" loading="eager" decoding="sync">"#);
        assert_eq!(super::filter_content_images(&app, &own), own);
        let out = super::filter_content_images(&app, &format!(r#"<img class="wp-image-{id}" src="/a.jpg" sizes="50vw">"#));
        assert_eq!(out.matches(" sizes=").count(), 1, "{out}");
        assert!(out.contains(r#"sizes="50vw""#) && out.contains(" srcset=\""), "{out}");
    }
}
