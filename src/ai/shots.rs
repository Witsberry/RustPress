//! Headless-browser screenshots, so an agent can *see* a page it rendered, not only its HTML.
//!
//! Optional: a Chrome/Chromium (or Edge) binary must be on the server — `RP_CHROME`, or found on
//! PATH / the usual app locations. When there is none, the caller falls back to a text-only
//! preview. The page is rendered in-process to HTML and loaded from a temp `file://`, so no login
//! or preview cookie is needed; its stylesheet and images are absolute URLs that load over HTTP.

use std::path::PathBuf;
use std::time::{Duration, Instant};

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

/// Shoot `html` at `width`×`height` and return a small JPEG. Renders from a temp `file://`.
pub fn capture(html: &str, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let chrome = browser()?;
    let width = width.clamp(320, 1920);
    let height = height.clamp(320, 4000);

    // A private temp directory per shot: the page, the output, and Chrome's own profile.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("rp-shot-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let guard = DirGuard(dir.clone());
    let page = dir.join("page.html");
    let out = dir.join("shot.png");
    std::fs::write(&page, html).map_err(|e| e.to_string())?;

    let mut cmd = std::process::Command::new(&chrome);
    cmd.arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--no-sandbox") // servers often run as root or in minimal containers where the sandbox can't start
        .arg("--disable-dev-shm-usage")
        .arg("--hide-scrollbars")
        .arg("--force-device-scale-factor=1")
        .arg("--disable-extensions")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg(format!("--user-data-dir={}", dir.join("profile").display()))
        .arg(format!("--window-size={width},{height}"))
        .arg("--virtual-time-budget=4000") // let the stylesheet and images load before the shot
        .arg("--run-all-compositor-stages-before-draw")
        .arg(format!("--screenshot={}", out.display()))
        .arg(format!("file://{}", page.display()))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("Could not run the browser: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > Duration::from_secs(25) => {
                let _ = child.kill();
                return Err("The browser took too long and was stopped.".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let png = std::fs::read(&out).map_err(|_| {
        let err = String::from_utf8_lossy(&output.stderr);
        format!("The browser produced no screenshot. {}", err.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("").chars().take(200).collect::<String>())
    })?;
    drop(guard);
    to_jpeg(&png)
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

struct DirGuard(PathBuf);
impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    /// With a browser on the machine, a page is shot and comes back as a real JPEG; without one,
    /// the error says how to get a browser. Skips silently when none is installed.
    #[test]
    fn captures_a_page_when_a_browser_is_present() {
        if !super::available() {
            eprintln!("skipping screenshot test: no browser on this machine");
            return;
        }
        let html = r#"<!doctype html><html><body style="margin:0"><div style="width:400px;height:300px;background:#e11d48"></div></body></html>"#;
        let jpeg = super::capture(html, 800, 600).expect("capture should succeed");
        // A JPEG starts with FF D8 FF, and the image crate can decode it to the window size.
        assert_eq!(&jpeg[..3], &[0xFF, 0xD8, 0xFF], "not a JPEG");
        let img = image::load_from_memory(&jpeg).expect("decodes");
        assert_eq!((img.width(), img.height()), (800, 600));
    }
}
