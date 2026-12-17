//! Icons and graphics for agents and themes.
//!
//! * Icons: the Lucide set (1,500+ icons, ISC licence, bundled compressed): searched by name and
//!   tags, returned as inline SVG on the 24 grid with `currentColor`, so every icon in a theme
//!   matches. Icons Lucide lacks are drawn on the same grid and stroke.
//! * Graphics: an SVG an agent drew (illustration, social image, logo, pattern) is cleaned by
//!   re-writing it through usvg (no scripts, event handlers, external files or addresses
//!   survive), drawn with resvg and saved to the media library as SVG, PNG or WebP.

use crate::app::App;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub const ICON_LICENSE: &str = "Lucide (ISC licence, https://lucide.dev)";

struct Icon {
    shapes: String,
    tags: Vec<String>,
}

static ICONS: LazyLock<BTreeMap<String, Icon>> = LazyLock::new(|| {
    let gz: &[u8] = include_bytes!("../bundled/icons/lucide.json.gz");
    let mut raw = String::new();
    let _ = std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(gz), &mut raw);
    let v: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    v.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, x)| {
                    (k.clone(), Icon { shapes: x["s"].as_str().unwrap_or("").to_string(), tags: x["t"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect() })
                })
                .collect()
        })
        .unwrap_or_default()
});

/// Icons matching the words of a query (best first): name matches beat tag matches.
pub fn find_icons(query: &str, limit: usize) -> Vec<(String, Vec<String>)> {
    let words: Vec<String> = query.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(i32, &String, &Icon)> = ICONS
        .iter()
        .filter_map(|(name, icon)| {
            let mut score = 0;
            for w in &words {
                if name == w {
                    score += 10;
                } else if name.split('-').any(|p| p == w) {
                    score += 6;
                } else if name.contains(w.as_str()) {
                    score += 3;
                }
                if icon.tags.iter().any(|t| t == w) {
                    score += 4;
                } else if icon.tags.iter().any(|t| t.contains(w.as_str())) {
                    score += 1;
                }
            }
            (score > 0).then_some((score, name, icon))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
    scored.into_iter().take(limit).map(|(_, n, i)| (n.clone(), i.tags.iter().take(6).cloned().collect())).collect()
}

/// An icon as inline SVG: decorative (`aria-hidden`) unless it has a label.
pub fn icon_svg(name: &str, size: u32, stroke: f32, label: &str) -> Option<String> {
    let icon = ICONS.get(name)?;
    let size = size.clamp(8, 512);
    let stroke = if stroke.is_finite() { stroke.clamp(0.5, 4.0) } else { 2.0 };
    let a11y = if label.trim().is_empty() { " aria-hidden=\"true\" focusable=\"false\"".to_string() } else { format!(" role=\"img\" aria-label=\"{}\"", crate::util::esc_attr(label.trim())) };
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"{stroke}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" class=\"icon icon-{name}\"{a11y}>{}</svg>",
        icon.shapes
    ))
}

fn parse(svg: &str) -> Result<resvg::usvg::Tree, String> {
    if svg.len() > 2_000_000 {
        return Err("The SVG is larger than 2 MB.".into());
    }
    // No files or addresses: an SVG draws only what it contains (embedded data: images are fine).
    resvg::usvg::Tree::from_data(svg.as_bytes(), &options(), &resolvers()).map_err(|e| format!("Not a valid SVG: {e}"))
}

/// The system fonts, found once (scanning them takes a while, so only when text first needs a
/// font) and shared by every drawing.
static FONTS: LazyLock<resvg::usvg::FontdbResolver> = LazyLock::new(|| {
    resvg::usvg::FontdbResolver::new(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        db
    })
});

/// One drawing at a time: each can take a few hundred megabytes and a core.
static DRAWING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn drawing_turn() -> std::sync::MutexGuard<'static, ()> {
    DRAWING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Options for reading an untrusted SVG: no files or addresses (no resources folder).
pub fn options() -> resvg::usvg::Options {
    resvg::usvg::Options { resources_dir: None, ..Default::default() }
}

/// What an untrusted SVG may load: the shared system fonts and safe images only.
pub fn resolvers() -> resvg::usvg::Resolvers<'static> {
    resvg::usvg::Resolvers { image_href: safe_images(), font: &*FONTS }
}

/// What an SVG may embed: raster data: images only (no nested SVG, no files or addresses), each
/// at most 4096 px a side and 40 megapixels in all, checked from the header before anything is
/// decoded, so a tiny file that unpacks to gigabytes is refused.
pub fn safe_images() -> resvg::usvg::ImageHrefResolver<'static> {
    use std::sync::atomic::{AtomicU64, Ordering};
    let budget = std::sync::Arc::new(AtomicU64::new(40_000_000));
    let default = resvg::usvg::ImageHrefResolver::default_data_resolver();
    resvg::usvg::ImageHrefResolver {
        resolve_data: Box::new(move |mime, data, opts, resolvers| {
            let Ok(size) = imagesize::blob_size(&data) else { return None };
            if size.width == 0 || size.height == 0 || size.width > 4096 || size.height > 4096 {
                return None;
            }
            let px = (size.width * size.height) as u64;
            if budget.try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(px)).is_err() {
                return None;
            }
            match default(mime, data, opts, resolvers)? {
                resvg::usvg::ImageKind::SVG(_) => None,
                kind => Some(kind),
            }
        }),
        resolve_string: Box::new(|_, _, _| None),
    }
}

/// The SVG re-written by usvg: only drawing remains (no script, events, foreignObject, links).
pub fn clean_svg(svg: &str) -> Result<String, String> {
    let tree = parse(svg)?;
    Ok(tree.to_string(&resvg::usvg::WriteOptions::default()))
}

/// Draw an SVG at a width (height follows its proportions unless given).
pub fn rasterize(svg: &str, width: u32, height: Option<u32>) -> Result<image::RgbaImage, String> {
    let _turn = drawing_turn();
    let tree = parse(svg)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let width = width.clamp(16, 4096);
    let height = height.map(|h| h.clamp(16, 4096)).unwrap_or(((h / w) * width as f32).round().clamp(16.0, 4096.0) as u32);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).ok_or("bad size")?;
    let sx = width as f32 / w;
    let sy = height as f32 / h;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(sx, sy), &mut pixmap.as_mut());
    let mut img = image::RgbaImage::new(width, height);
    for (i, p) in pixmap.pixels().iter().enumerate() {
        let c = p.demultiply();
        img.put_pixel(i as u32 % width, i as u32 / width, image::Rgba([c.red(), c.green(), c.blue(), c.alpha()]));
    }
    Ok(img)
}

/// Save an SVG to the media library as svg, png or webp: (attachment id, address).
pub fn save(app: &App, svg: &str, format: &str, width: u32, height: Option<u32>, title: &str, alt: &str) -> Result<(i64, String), String> {
    let slug = crate::util::sanitize_title(title);
    let slug = if slug.is_empty() { "graphic".to_string() } else { slug.chars().take(60).collect() };
    let (bytes, ext) = match format {
        "svg" => (clean_svg(svg)?.into_bytes(), "svg"),
        "webp" => {
            let img = rasterize(svg, width, height)?;
            let mut out = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut out).encode(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
            (out, "webp")
        }
        _ => {
            let img = rasterize(svg, width, height)?;
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
            (out.into_inner(), "png")
        }
    };
    let id = crate::media::upload(app, &format!("{slug}.{ext}"), &bytes, Some(title), 0)?;
    if !alt.trim().is_empty() {
        app.set_post_meta(id, "_wp_attachment_image_alt", &crate::util::strip_tags(alt).chars().take(300).collect::<String>());
    }
    let url = app.get_post(id).map(|p| crate::media::attachment_url(app, &p)).unwrap_or_default();
    Ok((id, url))
}

pub fn icon_count() -> usize {
    ICONS.len()
}

/// For the agents' tools.
pub fn find_icons_json(query: &str) -> Value {
    json!(find_icons(query, 24).into_iter().map(|(n, t)| json!({"name": n, "tags": t})).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icons_and_cleaning() {
        assert!(icon_count() > 1000);
        assert_eq!(find_icons("shopping cart", 3)[0].0, "shopping-cart");
        let s = icon_svg("shopping-cart", 24, 1.5, "").unwrap();
        assert!(s.contains("aria-hidden") && s.contains("stroke-width=\"1.5\""));
        assert!(icon_svg("no-such-icon", 24, 2.0, "").is_none());
        let dirty = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" onload="alert(1)"><script>alert(2)</script><rect width="10" height="10" fill="red" onclick="x()"/><image href="https://evil.example/a.png" width="5" height="5"/><foreignObject><div>hi</div></foreignObject></svg>"#;
        let clean = clean_svg(dirty).unwrap();
        for bad in ["script", "onload", "onclick", "evil.example", "foreignObject", "alert"] {
            assert!(!clean.contains(bad), "{bad} survived: {clean}");
        }
        assert!(clean.contains("<path") || clean.contains("<rect"));
        let img = rasterize(dirty, 40, None).unwrap();
        assert_eq!(img.dimensions(), (40, 40));
        assert_eq!(img.get_pixel(20, 20).0, [255, 0, 0, 255]);
        // A PNG header claiming 100000×100000 pixels is refused before decoding.
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&100_000u32.to_be_bytes());
        png.extend_from_slice(&100_000u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        use base64::Engine;
        let bomb = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image width="10" height="10" href="data:image/png;base64,{}"/></svg>"#,
            base64::engine::general_purpose::STANDARD.encode(&png)
        );
        assert!(!clean_svg(&bomb).unwrap().contains("<image"));
    }
}
