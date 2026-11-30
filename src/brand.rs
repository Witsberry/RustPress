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

/// Icons for the head of the admin, login and setup screens: the site's own icon if it has one
/// (Settings › General), else the RustPress mark.
pub fn icons_for(app: &App) -> String {
    crate::siteicon::head_links(app).unwrap_or_else(favicon_link)
}
