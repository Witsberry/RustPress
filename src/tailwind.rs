//! Tailwind CSS for themes, compiled ahead of time — never a CDN script, never per request.
//!
//! A theme opts in with a `Tailwind: tailwind.css` header in style.css (the input file, usually
//! `@import "tailwindcss";` plus `@theme` tokens). RustPress compiles it with the official
//! standalone Tailwind CLI into `assets/build.css` (minified) whenever templates, parts or the
//! input change; pages link it as `{{ theme_css }}`.
//!
//! The CLI is `tailwindcss` on PATH, `tailwind_binary` in rp-config.toml, or downloaded once
//! from the Tailwind GitHub releases into `rp-content/tools/`, checked against the release's
//! SHA-256 sums before it is ever run.

use crate::app::App;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

pub const OUTPUT: &str = "assets/build.css";
const FALLBACK_VERSION: &str = "v4.3.5";

static BUILD_LOCK: Mutex<()> = Mutex::new(());
static LAST_CHECK: LazyLock<Mutex<HashMap<PathBuf, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The theme's Tailwind input file, if it uses Tailwind.
pub fn input(dir: &Path) -> Option<PathBuf> {
    let css = std::fs::read_to_string(dir.join("style.css")).ok()?;
    let head = &css[..css.len().min(4096)];
    let re = regex::Regex::new(r"(?mi)^[ \t/*#@]*Tailwind:(.*)$").ok()?;
    let v = re.captures(head)?[1].trim().to_string();
    let rel = if v.is_empty() || v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true") { "tailwind.css".to_string() } else { v };
    let rel = crate::ai::workspace::clean_rel(&rel).ok()?;
    let p = dir.join(rel);
    p.is_file().then_some(p)
}

fn asset_name() -> Option<String> {
    let name = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "tailwindcss-linux-x64",
        ("linux", "aarch64") => "tailwindcss-linux-arm64",
        ("macos", "aarch64") => "tailwindcss-macos-arm64",
        ("macos", "x86_64") => "tailwindcss-macos-x64",
        ("windows", "x86_64") => "tailwindcss-windows-x64.exe",
        _ => return None,
    };
    // Alpine and other musl systems can't run the glibc build.
    let musl = std::env::consts::OS == "linux" && ["/lib/ld-musl-x86_64.so.1", "/lib/ld-musl-aarch64.so.1"].iter().any(|p| std::path::Path::new(p).exists());
    Some(if musl { format!("{name}-musl") } else { name.to_string() })
}

fn tools_dir(app: &App) -> PathBuf {
    app.cfg.content_path().join("tools")
}

/// Find or fetch the Tailwind CLI.
pub fn cli(app: &App) -> Result<PathBuf, String> {
    if let Some(p) = crate::config::env("RP_TAILWIND", "RP_TAILWIND") {
        return Ok(PathBuf::from(p));
    }
    if let Some(p) = crate::ai::which("tailwindcss") {
        return Ok(PathBuf::from(p));
    }
    let dir = tools_dir(app);
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut found: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("tailwindcss-v"))).collect();
        found.sort();
        if let Some(p) = found.pop() {
            return Ok(p);
        }
    }
    download(app)
}

fn download(app: &App) -> Result<PathBuf, String> {
    let asset = asset_name().ok_or("Tailwind has no standalone build for this system; install `tailwindcss` and put it on PATH.")?;
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(120)).user_agent("rustpress").build();
    // The latest release, or the version this build was tested with.
    let tag = agent
        .get("https://api.github.com/repos/tailwindlabs/tailwindcss/releases/latest")
        .call()
        .ok()
        .and_then(|r| r.into_json::<serde_json::Value>().ok())
        .and_then(|v| v["tag_name"].as_str().map(String::from))
        .filter(|t| t.starts_with("v4"))
        .unwrap_or_else(|| FALLBACK_VERSION.to_string());
    let base = format!("https://github.com/tailwindlabs/tailwindcss/releases/download/{tag}");
    let sums = agent.get(&format!("{base}/sha256sums.txt")).call().map_err(|e| format!("Could not download the Tailwind checksums: {e}"))?.into_string().map_err(|e| e.to_string())?;
    let expected = sums.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let (h, n) = (parts.next()?, parts.next()?);
        (n.trim_start_matches(['*', '.', '/']) == asset.as_str()).then(|| h.to_lowercase())
    });
    let expected = expected.ok_or("The Tailwind release has no checksum for this system.")?;
    let mut data = Vec::new();
    use std::io::Read;
    agent.get(&format!("{base}/{asset}")).call().map_err(|e| format!("Could not download Tailwind: {e}"))?.into_reader().take(300 << 20).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if crate::util::sha256_hex(&data) != expected {
        return Err("The downloaded Tailwind CLI failed its checksum and was discarded.".into());
    }
    std::fs::create_dir_all(tools_dir(app)).map_err(|e| e.to_string())?;
    let path = tools_dir(app).join(format!("tailwindcss-{tag}{}", if asset.ends_with(".exe") { ".exe" } else { "" }));
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    app.log(&format!("Tailwind CLI {tag} downloaded and verified"));
    Ok(path)
}

fn newest_source(dir: &Path, input: &Path) -> SystemTime {
    let mut newest = std::fs::metadata(input).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    for rel in crate::archive::files(dir) {
        let r = rel.to_string_lossy();
        let relevant = r.ends_with(".html") || r.ends_with(".js") || r.ends_with(".json") || r == "style.css";
        if relevant {
            if let Ok(t) = std::fs::metadata(dir.join(&rel)).and_then(|m| m.modified()) {
                newest = newest.max(t);
            }
        }
    }
    newest
}

/// Tailwind can load JavaScript (`@plugin`, `@config`) and read files named in the CSS
/// (`@import`, `@source`, `@reference`). Theme CSS is written by agents and uploaders, so only
/// plain CSS and paths inside the theme are allowed; nothing may run code on the server.
pub fn check_css(dir: &Path) -> Result<(), String> {
    let comments = regex::Regex::new(r"(?s)/\*.*?\*/").unwrap();
    let rule = regex::Regex::new(r#"@(plugin|config|reference|import|source)\b\s*(?:not\s+)?(?:url\(\s*)?(?:["']([^"']*)["']|(inline)\s*\()?"#).unwrap();
    for rel in crate::archive::files(dir) {
        let r = rel.to_string_lossy().replace('\\', "/");
        if !r.ends_with(".css") || r == OUTPUT {
            continue;
        }
        let text = comments.replace_all(&std::fs::read_to_string(dir.join(&rel)).unwrap_or_default(), "").to_string();
        for c in rule.captures_iter(&text) {
            let (what, target) = (&c[1], c.get(2).map(|m| m.as_str()));
            let inside = |t: &str| crate::ai::workspace::clean_rel(t).is_ok() && !t.contains(':');
            let ok = match what {
                "import" => target.is_some_and(|t| t == "tailwindcss" || t.starts_with("tailwindcss/") || (inside(t) && t.ends_with(".css"))),
                "source" => c.get(3).is_some() || target.is_some_and(inside),
                _ => false,
            };
            if !ok {
                return Err(format!("{r}: `@{what}{}` isn't allowed. Theme CSS may import Tailwind and the theme's own .css files and point @source at the theme's own files; @plugin, @config and @reference would run code or read files on the server.", target.map(|t| format!(" \"{t}\"")).unwrap_or_default()));
            }
        }
    }
    Ok(())
}

/// Compile the theme's CSS now.
pub fn build(app: &App, dir: &Path) -> Result<String, String> {
    let input = input(dir).ok_or("This theme doesn't use Tailwind (no “Tailwind:” header in style.css).")?;
    check_css(dir)?;
    let cli = cli(app)?;
    let _g = BUILD_LOCK.lock();
    let out = dir.join(OUTPUT);
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let mut cmd = std::process::Command::new(&cli);
    // No settings or secrets from the server's environment.
    cmd.env_clear();
    for k in ["PATH", "HOME", "USERPROFILE", "SYSTEMROOT", "TEMP", "TMP", "TMPDIR"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let mut child = cmd
        .current_dir(dir)
        .arg("-i")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .arg("--minify")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run Tailwind: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > Duration::from_secs(90) => {
                let _ = child.kill();
                return Err("Tailwind took too long and was stopped.".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Tailwind failed: {}", err.lines().filter(|l| !l.trim().is_empty()).take(6).collect::<Vec<_>>().join(" ")));
    }
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    Ok(format!("Built {OUTPUT} ({}).", crate::util::size_format(size)))
}

/// Rebuild when a source is newer than the output. Cheap to call per request: it looks at
/// the files at most every few seconds per theme.
pub fn ensure_built(app: &App, dir: &Path) {
    let Some(input) = input(dir) else { return };
    {
        let mut last = LAST_CHECK.lock();
        if last.get(dir).is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        last.insert(dir.to_path_buf(), Instant::now());
    }
    let out = dir.join(OUTPUT);
    let built = std::fs::metadata(&out).and_then(|m| m.modified()).ok();
    if built.is_some_and(|b| b >= newest_source(dir, &input)) {
        return;
    }
    if let Err(e) = build(app, dir) {
        app.log(&format!("tailwind: {} — {e}", dir.display()));
    }
}
