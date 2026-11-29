//! The RustPress mark (`assets/logo.svg`): a page with a folded corner and an R. Used as the
//! default favicon, on the login and setup screens, and in the toolbars.

use crate::app::App;

pub const LOGO_SVG: &str = include_str!("../assets/logo.svg");

/// The mark as a `data:` URI (for `<img src>` and `<link rel="icon">`; no extra request).
pub fn logo_data_uri() -> &'static str {
    static URI: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    URI.get_or_init(|| {
        use base64::Engine;
        format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(LOGO_SVG.trim()))
    })
}

/// `<img>` of the mark at `size` pixels.
pub fn logo_img(size: u32) -> String {
    format!("<img src=\"{}\" width=\"{size}\" height=\"{size}\" alt=\"RustPress\" class=\"rp-logo\" style=\"display:block\">", logo_data_uri())
}

/// `<link rel="icon">` for screens that are RustPress's own (admin, login, setup).
pub fn favicon_link() -> String {
    format!("<link rel=\"icon\" type=\"image/svg+xml\" href=\"{}\">", logo_data_uri())
}

/// The site's icon (Settings › site_icon, an image in the media library) if it has one.
pub fn site_icon_url(app: &App) -> Option<String> {
    let id = app.opt("site_icon").parse::<i64>().ok().filter(|id| *id > 0)?;
    let p = app.get_post(id).filter(|p| p.post_type == "attachment")?;
    Some(crate::media::attachment_url(app, &p)).filter(|u| !u.is_empty())
}
