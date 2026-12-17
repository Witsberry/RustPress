//! Site identity: the site icon (Settings › General, WordPress's `site_icon` option) becomes every
//! icon browsers, phones and search engines ask for, and the site logo (`site_logo`) is offered
//! to themes.
//!
//! From one image (PNG, JPEG, WebP, GIF or SVG, ideally square and at least 512 px) RustPress
//! makes, in `uploads/site-icon/`: PNGs at 32, 180 (Apple touch, on white), 192 and 512 px and a
//! `favicon.ico` (16, 32, 48). File names carry a hash of the source, so browsers and CDNs may
//! keep them for a year and a new icon is picked up at once. They are made the first time a page
//! needs them after the icon changes, whichever way it changed (settings, REST API, import).

use crate::app::App;
use crate::http::Resp;
use crate::util::esc_attr;
use image::{imageops::FilterType, DynamicImage, RgbaImage};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const SIZES: &[u32] = &[32, 180, 192, 512];
const STATE: &str = "rp_site_icon_files";

fn dir(app: &App) -> std::path::PathBuf {
    app.cfg.uploads_dir().join("site-icon")
}

/// The attachment chosen as the site icon (0: none).
pub fn icon_id(app: &App) -> i64 {
    app.opt("site_icon").trim().parse::<i64>().unwrap_or(0).max(0)
}

/// The original file of an attachment: on disk, or (offloaded media) from its address.
fn source_bytes(app: &App, id: i64) -> Result<(Vec<u8>, String), String> {
    let p = app.get_post(id).filter(|p| p.post_type == "attachment").ok_or("The site icon isn't in the media library any more.")?;
    let rel = app.post_meta(id, "_wp_attached_file");
    if !rel.is_empty() && !rel.contains("..") {
        if let Ok(data) = std::fs::read(app.cfg.uploads_dir().join(&rel)) {
            return Ok((data, p.mime_type));
        }
    }
    let url = crate::media::attachment_url(app, &p);
    let resp = crate::util::public_http(15).get(&url).call().map_err(|e| format!("couldn't fetch the icon: {e}"))?;
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_body().into_reader(), 20 * 1024 * 1024), &mut data).map_err(|e| e.to_string())?;
    Ok((data, p.mime_type))
}

/// An SVG drawn at `size`×`size` (kept in proportion, centred).
pub fn render_svg(data: &[u8], size: u32) -> Result<RgbaImage, String> {
    let opt = crate::graphics::options();
    let _turn = crate::graphics::drawing_turn();
    let tree = resvg::usvg::Tree::from_data(data, &opt, &crate::graphics::resolvers()).map_err(|e| format!("not a valid SVG: {e}"))?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = size as f32 / w.max(h);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).ok_or("bad size")?;
    let tx = (size as f32 - w * scale) / 2.0;
    let ty = (size as f32 - h * scale) / 2.0;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, tx, ty), &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha; images want it straight.
    let mut img = RgbaImage::new(size, size);
    for (i, p) in pixmap.pixels().iter().enumerate() {
        let c = p.demultiply();
        img.put_pixel(i as u32 % size, i as u32 / size, image::Rgba([c.red(), c.green(), c.blue(), c.alpha()]));
    }
    Ok(img)
}

fn is_svg(data: &[u8], mime: &str) -> bool {
    mime.contains("svg") || {
        let head = String::from_utf8_lossy(&data[..data.len().min(300)]).to_ascii_lowercase();
        head.contains("<svg")
    }
}

/// The source as a square image of 512 px (cropped to the middle if it isn't square).
fn square(data: &[u8], mime: &str) -> Result<DynamicImage, String> {
    if is_svg(data, mime) {
        return render_svg(data, 512).map(DynamicImage::ImageRgba8);
    }
    let img = image::load_from_memory(data).map_err(|e| format!("not an image RustPress can read: {e}"))?;
    let (w, h) = (img.width(), img.height());
    if w.min(h) < 64 {
        return Err(format!("the image is {w}×{h} px; a site icon needs at least 64 px (512 px or more is best)"));
    }
    let side = w.min(h);
    let sq = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    Ok(if side > 512 { sq.resize_exact(512, 512, FilterType::Lanczos3) } else { sq })
}

fn png(img: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Make every icon file from the chosen image.
pub fn generate(app: &App) -> Result<String, String> {
    let id = icon_id(app);
    let d = dir(app);
    if id == 0 {
        let _ = std::fs::remove_dir_all(&d);
        app.delete_option(STATE);
        return Ok(String::new());
    }
    let (data, mime) = source_bytes(app, id)?;
    let hash = hex::encode(&Sha256::digest(&data)[..5]);
    let src = square(&data, &mime)?;
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    for &size in SIZES {
        let mut img = src.resize_exact(size, size, FilterType::Lanczos3);
        if size == 180 {
            // iOS fills transparent parts with black; Apple touch icons go on white.
            let mut bg = RgbaImage::from_pixel(size, size, image::Rgba([255, 255, 255, 255]));
            image::imageops::overlay(&mut bg, &img.to_rgba8(), 0, 0);
            img = DynamicImage::ImageRgba8(bg);
        }
        std::fs::write(d.join(format!("icon-{size}.{hash}.png")), png(&img)?).map_err(|e| e.to_string())?;
    }
    let frames: Vec<image::codecs::ico::IcoFrame> = [16u32, 32, 48]
        .iter()
        .filter_map(|&s| {
            let rgba = src.resize_exact(s, s, FilterType::Lanczos3).to_rgba8();
            image::codecs::ico::IcoFrame::as_png(rgba.as_raw(), s, s, image::ExtendedColorType::Rgba8).ok()
        })
        .collect();
    let mut ico = Vec::new();
    image::codecs::ico::IcoEncoder::new(&mut ico).encode_images(&frames).map_err(|e| e.to_string())?;
    std::fs::write(d.join(format!("favicon.{hash}.ico")), ico).map_err(|e| e.to_string())?;
    app.update_option_json(STATE, &json!({"source": id, "hash": hash}));
    Ok(hash)
}

static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// The hash of the current icon files, making them first if the icon changed (None: no icon, or
/// it can't be used — the reason is logged once).
pub fn ready(app: &App) -> Option<String> {
    let id = icon_id(app);
    if id == 0 {
        return None;
    }
    let state = app.opt_json(STATE);
    let current = |s: &Value| (s["source"].as_i64() == Some(id)).then(|| s["hash"].as_str().unwrap_or("").to_string()).filter(|h| !h.is_empty());
    if let Some(h) = current(&state) {
        return Some(h);
    }
    if state["failed"].as_i64() == Some(id) || app.read_only() {
        return None; // read-only mode: icon files aren't made (they'd be written to uploads)
    }
    // One request makes the files; the others don't wait for it (they go without the icon once).
    let Some(_g) = LOCK.try_lock() else { return None };
    if let Some(h) = current(&app.opt_json(STATE)) {
        return Some(h);
    }
    match generate(app) {
        Ok(h) => Some(h).filter(|h| !h.is_empty()),
        Err(e) => {
            crate::logs::warning("site-icon", &format!("The site icon can't be used: {e}"));
            app.update_option_json(STATE, &json!({"failed": id, "error": e}));
            None
        }
    }
}

/// The address of the icon at one of SIZES.
pub fn url(app: &App, size: u32) -> Option<String> {
    let h = ready(app)?;
    let size = SIZES.iter().copied().find(|s| *s >= size).unwrap_or(512);
    Some(app.local_content_url(&format!("uploads/site-icon/icon-{size}.{h}.png")))
}

/// Why the chosen icon can't be used, if it can't.
pub fn error(app: &App) -> Option<String> {
    let s = app.opt_json(STATE);
    (s["failed"].as_i64() == Some(icon_id(app)) && icon_id(app) > 0).then(|| s["error"].as_str().unwrap_or("").to_string())
}

/// `<link>`s for the head of every page (site, admin, login).
pub fn head_links(app: &App) -> Option<String> {
    let h = ready(app)?;
    let u = |s: u32| esc_attr(&app.local_content_url(&format!("uploads/site-icon/icon-{s}.{h}.png")));
    Some(format!(
        "<link rel=\"icon\" href=\"{}\" sizes=\"32x32\" />\n<link rel=\"icon\" href=\"{}\" sizes=\"192x192\" />\n<link rel=\"apple-touch-icon\" href=\"{}\" />\n<link rel=\"manifest\" href=\"{}\" />\n",
        u(32),
        u(192),
        u(180),
        esc_attr(&app.home_url("/site.webmanifest"))
    ))
}

/// `/favicon.ico`: the site's icon, or the RustPress mark.
pub fn favicon(app: &App) -> Resp {
    if let Some(h) = ready(app) {
        if let Ok(data) = std::fs::read(dir(app).join(format!("favicon.{h}.ico"))) {
            return Resp::new(200, "image/x-icon", data).header("Cache-Control", "public, max-age=86400");
        }
    }
    Resp::new(200, "image/svg+xml", crate::brand::LOGO_SVG.as_bytes().to_vec()).header("Cache-Control", "public, max-age=86400")
}

/// `/site.webmanifest`: name and icons for "Add to home screen".
pub fn manifest(app: &App) -> Resp {
    let name = app.blogname();
    let short: String = if name.chars().count() > 12 { name.split_whitespace().next().unwrap_or(&name).chars().take(12).collect() } else { name.clone() };
    let mut icons = Vec::new();
    if let Some(h) = ready(app) {
        for s in [192, 512] {
            icons.push(json!({"src": app.local_content_url(&format!("uploads/site-icon/icon-{s}.{h}.png")), "sizes": format!("{s}x{s}"), "type": "image/png", "purpose": "any"}));
        }
    }
    let m = json!({"name": name, "short_name": short, "description": app.opt("blogdescription"), "start_url": app.home_url("/"), "scope": app.home_url("/"), "display": if crate::pwa::enabled(app) { "standalone" } else { "browser" }, "background_color": crate::pwa::color(app), "theme_color": crate::pwa::color(app), "icons": icons});
    Resp::new(200, "application/manifest+json", serde_json::to_vec_pretty(&m).unwrap_or_default()).header("Cache-Control", "public, max-age=3600")
}

/// The site logo (Settings › General, `site_logo`) for themes: {id, url, alt, width, height}.
pub fn logo(app: &App) -> Value {
    let id = app.opt_i64("site_logo", 0);
    let Some(p) = (id > 0).then(|| app.get_post(id)).flatten().filter(|p| p.post_type == "attachment" && p.mime_type.starts_with("image/")) else { return Value::Null };
    let meta = crate::media::metadata(app, id);
    json!({"id": id, "url": crate::media::attachment_url(app, &p), "alt": app.post_meta(id, "_wp_attachment_image_alt"), "width": meta["width"], "height": meta["height"]})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Media on other storage (an offload plugin): the icon sizes the core makes stay on this
    /// site, since no plugin is told about them; the uploaded icon itself follows the media address.
    #[test]
    fn icon_sizes_stay_local_with_media_elsewhere() {
        let app = crate::testsite::site("icon-local");
        let mut png = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(64, 64, image::Rgba([200, 30, 30, 255]))).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let id = crate::media::upload(&app, "icon.png", png.get_ref(), None, 0).unwrap();
        app.update_option("site_icon", &id.to_string());
        app.update_option("rp_media_url_base", "https://media.example.com/uploads");
        let head = head_links(&app).expect("icon links");
        assert!(head.contains("/uploads/site-icon/icon-32."), "{head}");
        assert!(!head.contains("media.example.com"), "{head}");
        assert!(url(&app, 192).unwrap().starts_with(&app.local_content_url("uploads/site-icon/")));
        assert!(app.content_url("uploads/x.png").starts_with("https://media.example.com/"));
    }
    #[test]
    fn svg_renders_square() {
        let img = render_svg(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><rect width="20" height="10" fill="#ff0000"/><image href="file:///etc/passwd" width="5" height="5"/></svg>"##,
            64,
        )
        .unwrap();
        assert_eq!(img.dimensions(), (64, 64));
        // Wider than tall: centred, transparent above and below.
        assert_eq!(img.get_pixel(32, 32).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(32, 2).0[3], 0);
    }
}
