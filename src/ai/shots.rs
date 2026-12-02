//! Finding the server's headless browser, and JPEG encoding for screenshots. Pages are opened only
//! through the locked-down agents' browser (browser.rs); optional: without Chrome/Chromium (or
//! Edge, Brave) on the server, callers fall back to text.

use std::path::PathBuf;

/// Find a headless-capable browser, or say how to get one.
pub fn browser() -> Result<PathBuf, String> {
    if let Some(p) = crate::config::env("RP_CHROME", "RP_CHROME") {
        return Ok(PathBuf::from(p));
    }
    // On PATH (Linux, and Windows via which's .exe handling).
    for name in ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "chrome", "microsoft-edge", "msedge", "brave-browser"] {
        if let Some(p) = crate::ai::which(name) {
            return Ok(PathBuf::from(p));
        }
    }
    // The usual fixed install locations the PATH search won't cover.
    let fixed: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ]
    } else if cfg!(windows) {
        &[
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        ]
    } else {
        &["/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome", "/snap/bin/chromium", "/usr/bin/microsoft-edge"]
    };
    for p in fixed {
        if std::path::Path::new(p).is_file() {
            return Ok(PathBuf::from(p));
        }
    }
    Err("No headless browser on the server. Install Chromium or Google Chrome (or set RP_CHROME to its path) to let agents see rendered pages.".into())
}

/// Whether a screenshot is possible at all (so callers can choose text-only without erroring).
pub fn available() -> bool {
    browser().is_ok()
}

/// Re-encode the PNG as a JPEG (smaller to send to the model), capping the height.
pub(crate) fn to_jpeg(png: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(png).map_err(|e| format!("The screenshot could not be read: {e}"))?;
    // Keep the width, cap the height so a very long page doesn't make a huge image.
    let img = if img.height() > 3000 { img.crop_imm(0, 0, img.width(), 3000) } else { img };
    let rgb = image::DynamicImage::ImageRgb8(img.to_rgb8());
    let mut buf = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 72).encode_image(&rgb).map_err(|e| e.to_string())?;
    Ok(buf.into_inner())
}
