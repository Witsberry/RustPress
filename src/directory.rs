//! The plugin and theme directory: browse, install and update packages from a signed list.
//!
//! The list (`index.json`) names every package's version, download (the publisher's own GitHub
//! release), SHA-256 and publisher key; `index.json.sig` signs it with the directory key (Ed25519,
//! base64), kept outside the repository. A site trusts nothing else in it: the download must have
//! that hash, and the package must be signed by that publisher key (`rp-signature.json`,
//! plugins/signing.rs). The key is pinned on install, so an update needs the same publisher key
//! even if the directory itself were compromised.
//!
//! The directory repository's CI builds the list from one entry file per package
//! (`rp directory build`), picking up each listed publisher's newest release, and signs it
//! (`rp directory sign`). Another directory (a company's own) works the same way:
//! `RP_DIRECTORY_URL` and `RP_DIRECTORY_KEY`; `RP_DIRECTORY=off` hides it.

use crate::app::{App, VERSION};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where the signed list is published.
pub const DEFAULT_URL: &str = "https://raw.githubusercontent.com/Witsberry/rustpress-directory/index/index.json";
/// The key the directory list is signed with (its private half is kept outside the repository).
pub(crate) const DIRECTORY_KEY: &str = "p2t0/TJFCTfnF5euV5vz0yIXIUEwzcnGD7CZ6klxAa4=";
const FORMAT: &str = "rustpress-directory-v1";
/// Updates found by the last check and the ones administrators were told about.
const STATE_OPTION: &str = "rp_directory";
const MAX_INDEX: u64 = 16 << 20;
const MAX_PACKAGE: u64 = 200 << 20;
/// How long a fetched list is used before it is fetched again.
const FRESH: u64 = 3600;
/// After a failed fetch, pages don't try again for this long.
const RETRY_AFTER: Duration = Duration::from_secs(600);

/// One plugin or theme in the list.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Package {
    /// `plugin` or `theme`.
    #[serde(rename = "type")]
    pub kind: String,
    pub slug: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub homepage: String,
    /// `owner/name` on GitHub.
    pub repo: String,
    pub download: String,
    pub sha256: String,
    pub size: u64,
    /// The publisher's Ed25519 public key (base64), as in the package's rp-signature.json.
    pub key: String,
    /// Plugins: js, wasm, php, python, node, http, remote…
    pub runtime: String,
    /// Plugins: the permissions it asks for (None: full access).
    pub permissions: Option<Vec<String>>,
    pub requires: Vec<String>,
    pub requires_rustpress: String,
    pub license: String,
    pub tags: Vec<String>,
    /// `official`, `reviewed` or `community`.
    pub trust: String,
    /// When this version was released (RFC 3339).
    pub released: String,
    /// Its screenshot (WebP) and README, beside the list: `assets/<sha256>.webp|.md`, taken from
    /// the signed package by the build; sites check the checksum.
    pub screenshot: String,
    pub screenshot_sha256: String,
    pub readme: String,
    pub readme_sha256: String,
    /// Its square icon, `assets/<sha256>.webp`, made by the build from the package's `icon.svg`,
    /// `.png`, `.jpg` or `.webp` (any size: cropped square, 256x256); cards fall back to the name's
    /// first letter.
    pub icon: String,
    pub icon_sha256: String,
    /// All its screenshots in order (`screenshot` is the first): the Details page's gallery and the
    /// pictures its README may show.
    pub gallery: Vec<GalleryShot>,
    /// Downloads of `<slug>.zip` over all its releases, as GitHub counts them (installs and
    /// updates); read once a day by the build.
    pub downloads: u64,
    /// That total as the first build of each UTC day read it, oldest first, the last for
    /// `downloads_day` (at most `HISTORY_DAYS`): the trend. Days the build didn't run add
    /// nothing; their downloads count on the next day read.
    pub downloads_history: Vec<u64>,
    /// The UTC day (YYYY-MM-DD) of the last history entry.
    pub downloads_day: String,
    /// The RustPress version whose build checked this package: a newer build checks it again
    /// (its rules may be stricter) instead of reusing it.
    pub built_with: String,
    /// Taken back by the directory (a `WITHDRAW_REASONS` key): not offered, not updated; sites
    /// that have it warn their admins, and turn it off when it is malicious.
    pub withdrawn: String,
    pub withdrawn_note: String,
    /// Files the build took from the package, to be written beside the list (not listed).
    #[serde(skip)]
    pub extracted: Vec<(String, Vec<u8>)>,
}

/// Why the directory takes a package back: (key, what admins are told). Malicious ones are
/// turned off on sites; the rest are left to the admin.
pub const WITHDRAW_REASONS: &[(&str, &str)] = &[
    ("malicious", "it contains malicious code"),
    ("security", "it has a security problem its publisher hasn't fixed"),
    ("policy", "it breaks the directory's rules"),
    ("abandoned", "it is no longer maintained"),
];

/// The first RustPress that acts on a withdrawn package.
pub const WITHDRAW_SINCE: &str = "0.1.36";

/// The admin-facing reason for a withdrawn package.
pub fn withdraw_reason(key: &str) -> &'static str {
    WITHDRAW_REASONS.iter().find(|(k, _)| *k == key).map(|(_, t)| *t).unwrap_or(WITHDRAW_REASONS[2].1)
}

/// Days of download history a listing keeps.
pub const HISTORY_DAYS: usize = 31;

impl Package {
    /// Downloads in the last `days` days, when the history goes back that far.
    pub fn downloads_in(&self, days: usize) -> Option<u64> {
        let h = &self.downloads_history;
        (h.len() > days).then(|| h[h.len() - 1].saturating_sub(h[h.len() - 1 - days]))
    }

    /// Downloads on each of the last `days` days, oldest first (as far as the history goes).
    pub fn daily_downloads(&self, days: usize) -> Vec<u64> {
        let h = &self.downloads_history;
        let from = h.len().saturating_sub(days + 1);
        h[from..].windows(2).map(|w| w[1].saturating_sub(w[0])).collect()
    }
}

/// Add today's total to a history ending on `last_day`: a missed day repeats the last total (no
/// downloads counted for it), the same day is replaced, and only `HISTORY_DAYS` are kept.
pub fn record_downloads(history: &mut Vec<u64>, last_day: &str, today: chrono::NaiveDate, total: u64) {
    let last = chrono::NaiveDate::parse_from_str(last_day, "%Y-%m-%d").ok();
    match last.map(|d| (today - d).num_days()) {
        Some(0) if !history.is_empty() => {
            *history.last_mut().unwrap() = total;
        }
        Some(gap) if gap > 0 && !history.is_empty() => {
            let before = *history.last().unwrap();
            for _ in 1..gap.min(HISTORY_DAYS as i64) {
                history.push(before);
            }
            history.push(total);
        }
        // No history, an unreadable day or a clock gone back: start again.
        _ => *history = vec![total],
    }
    let extra = history.len().saturating_sub(HISTORY_DAYS);
    history.drain(..extra);
}

/// All downloads of `<slug>.zip` in a repository's releases (newest 100).
fn total_downloads(api: &str, repo: &str, slug: &str) -> Result<u64, String> {
    let rels = github_json(&format!("{}/repos/{repo}/releases?per_page=100", api.trim_end_matches('/')))?;
    let zip = format!("{slug}.zip");
    Ok(rels
        .as_array()
        .ok_or("no release list")?
        .iter()
        .flat_map(|r| r["assets"].as_array().into_iter().flatten())
        .filter(|a| a["name"].as_str() == Some(zip.as_str()))
        .filter_map(|a| a["download_count"].as_u64())
        .sum())
}

/// One screenshot in a listing: the package file it came from (README images name it) and the
/// listing file, `assets/<sha256>.webp`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GalleryShot {
    pub file: String,
    pub path: String,
}

impl GalleryShot {
    pub fn sha256(&self) -> &str {
        self.path.strip_prefix("assets/").and_then(|r| r.strip_suffix(".webp")).unwrap_or("")
    }
}

const MAX_SHOT: usize = 1 << 20;
/// Screenshots in one listing, at most.
const MAX_GALLERY: usize = 8;
/// Largest source image the build reads for an icon or screenshot (it is then made smaller).
const MAX_SOURCE: usize = 8 << 20;
const MAX_README: usize = 64 << 10;
const MAX_ICON: usize = 100 << 10;

fn is_webp(d: &[u8]) -> bool {
    d.len() > 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WEBP"
}

/// A picture from the package as the listing serves it: always WebP (never the package's SVG or
/// other bytes, which a browser might run). `square`: cropped to the middle square and made
/// `max`x`max`. Otherwise fitted inside `max`x(`max`*3/4), and a WebP that already fits is kept
/// as it is. None when it isn't a readable image.
fn listing_image(data: &[u8], ext: &str, max: u32, square: bool) -> Option<Vec<u8>> {
    if data.len() > MAX_SOURCE {
        return None;
    }
    // An SVG is drawing work, not pixels: a small one is plenty for an icon.
    if ext == "svg" && data.len() > MAX_ICON {
        return None;
    }
    let img = if ext == "svg" {
        image::DynamicImage::ImageRgba8(crate::graphics::rasterize(std::str::from_utf8(data).ok()?, max, None).ok()?)
    } else {
        let img = crate::webp::decode(data, ext).ok()?;
        let fits = if square { img.width() == max && img.height() == max } else { img.width() <= max && img.height() <= max * 3 / 4 };
        if ext == "webp" && fits && data.len() <= if square { MAX_ICON } else { MAX_SHOT } {
            return Some(data.to_vec());
        }
        img
    };
    let img = if square {
        let side = img.width().min(img.height());
        img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side).resize_exact(max, max, image::imageops::FilterType::Lanczos3)
    } else if img.width() > max || img.height() > max * 3 / 4 {
        img.resize(max, max * 3 / 4, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let out = crate::webp::encode(&img, if square { 90.0 } else { 80.0 });
    (!out.is_empty() && out.len() <= if square { MAX_ICON } else { MAX_SHOT }).then_some(out)
}

/// The first of `names` (without extension) in the package that is a readable picture, tried as
/// .webp, .png, .jpg, .jpeg and (icons) .svg: (file, listing bytes).
fn find_listing_image(root: &Path, names: &[String], max: u32, square: bool) -> Vec<(String, Vec<u8>)> {
    let exts: &[&str] = if square { &["webp", "png", "jpg", "jpeg", "svg"] } else { &["webp", "png", "jpg", "jpeg"] };
    let mut out = Vec::new();
    for n in names {
        for ext in exts {
            let file = format!("{n}.{ext}");
            let path = root.join(&file);
            if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_SOURCE as u64) {
                if let Some(d) = std::fs::read(&path).ok().and_then(|d| listing_image(&d, ext, max, square)) {
                    out.push((file, d));
                    break;
                }
            }
        }
    }
    out
}

impl Package {
    /// Runs inside the WebAssembly sandbox (or is a theme): no files, processes or other sites.
    pub fn sandboxed(&self) -> bool {
        self.kind == "theme" || matches!(self.runtime.as_str(), "js" | "wasm" | "none")
    }

    /// What it may do on the site, in words (themes: present content).
    pub fn access_label(&self) -> String {
        if self.kind == "theme" {
            return "Theme: presents the site's content".into();
        }
        if !self.sandboxed() {
            return format!("Full access to the server ({})", runtime_name(&self.runtime));
        }
        format!("Sandboxed · {}", crate::plugins::permissions::label(&self.permissions))
    }

    /// The publisher key's short fingerprint.
    pub fn fingerprint(&self) -> String {
        crate::plugins::signing::fingerprint(&self.key)
    }

    /// Whether it can run on this RustPress.
    pub fn fits_this_version(&self) -> bool {
        self.requires_rustpress.is_empty() || !crate::update::is_newer(&self.requires_rustpress, VERSION)
    }
}

fn runtime_name(r: &str) -> &str {
    match r {
        "php" => "PHP",
        "python" => "Python",
        "node" => "Node.js",
        "http" => "a service",
        "remote" => "the vendor's server",
        "" => "a program",
        other => other,
    }
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// The list's address and key, or None when the directory is turned off.
pub fn source() -> Option<(String, String)> {
    let off = crate::config::env("RP_DIRECTORY", "RP_DIRECTORY").is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"));
    if off {
        return None;
    }
    let url = crate::config::env("RP_DIRECTORY_URL", "RP_DIRECTORY_URL").filter(|u| !u.trim().is_empty()).unwrap_or_else(|| DEFAULT_URL.into());
    let key = crate::config::env("RP_DIRECTORY_KEY", "RP_DIRECTORY_KEY").filter(|k| !k.trim().is_empty()).unwrap_or_else(|| DIRECTORY_KEY.into());
    Some((url.trim().to_string(), key.trim().to_string()))
}

fn custom_source(url: &str) -> bool {
    url != DEFAULT_URL
}

fn agent(url: &str, secs: u64) -> ureq::Agent {
    // The default directory and GitHub downloads are public: never the server's own network. A
    // directory the server's operator configured may be on an internal network.
    if custom_source(url) {
        crate::util::http_config().timeout_global(Some(Duration::from_secs(secs))).user_agent(format!("rustpress/{VERSION}")).build().new_agent()
    } else {
        crate::util::public_http(secs)
    }
}

/// Check the list's signature and read it: only well-formed entries are kept.
/// `allow_http`: a directory the server's operator configured may serve its downloads over plain
/// HTTP on an internal network (the checksum still guards them); the public one never.
pub fn verify_index(text: &[u8], sig_b64: &str, key_b64: &str, allow_http: bool) -> Result<Vec<Package>, String> {
    let key = b64().decode(key_b64.trim()).map_err(|_| "The directory key isn't valid base64.".to_string())?;
    let sig = b64().decode(sig_b64.trim()).map_err(|_| "The directory list's signature isn't valid base64.".to_string())?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(text, &sig).map_err(|_| "The directory list isn't signed by the directory key; it was ignored.".to_string())?;
    let v: Value = serde_json::from_slice(text).map_err(|e| format!("The directory list isn't valid JSON: {e}"))?;
    if v["format"].as_str() != Some(FORMAT) {
        return Err("The directory list uses a format this RustPress doesn't know; update RustPress.".into());
    }
    let mut out: Vec<Package> = Vec::new();
    for p in v["packages"].as_array().into_iter().flatten() {
        let Ok(p) = serde_json::from_value::<Package>(p.clone()) else { continue };
        let mut p = p;
        // Names and descriptions are one line: a newline could fake another entry or label.
        for f in [&mut p.name, &mut p.author, &mut p.description, &mut p.version, &mut p.license, &mut p.withdrawn_note] {
            *f = one_line(f);
        }
        if well_formed(&p, allow_http) && !out.iter().any(|o| o.kind == p.kind && o.slug == p.slug) {
            out.push(p);
        }
    }
    Ok(out)
}

fn one_line(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn safe_slug(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_') && !s.starts_with(['-', '_']) && !s.ends_with(['-', '_'])
}

fn well_formed(p: &Package, allow_http: bool) -> bool {
    matches!(p.kind.as_str(), "plugin" | "theme")
        && safe_slug(&p.slug)
        && !p.name.trim().is_empty()
        && !p.version.trim().is_empty()
        && (p.download.starts_with("https://") || (allow_http && p.download.starts_with("http://")))
        && p.sha256.len() == 64
        && p.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        && b64().decode(&p.key).is_ok_and(|k| k.len() == 32)
        && fields_fit(p)
        && asset_ok(&p.screenshot, &p.screenshot_sha256, ".webp")
        && asset_ok(&p.readme, &p.readme_sha256, ".md")
        && asset_ok(&p.icon, &p.icon_sha256, ".webp")
        && p.gallery.len() <= MAX_GALLERY
        && p.gallery.iter().all(|g| g.file.len() <= 64 && asset_ok(&g.path, g.sha256(), ".webp"))
}

/// An asset is either absent or exactly `assets/<its sha256>.<ext>`.
fn asset_ok(path: &str, sha: &str, ext: &str) -> bool {
    (path.is_empty() && sha.is_empty()) || (sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) && path == format!("assets/{sha}{ext}"))
}

/// Size limits for what a publisher's own files put in the list: one oversized release must not
/// make the list too big for sites to read (they'd lose the whole directory).
fn fields_fit(p: &Package) -> bool {
    let short = |s: &str, n: usize| s.len() <= n;
    let items = |v: &[String]| v.len() <= 50 && v.iter().all(|x| x.len() <= 64);
    short(&p.name, 200)
        && short(&p.version, 64)
        && short(&p.author, 200)
        && short(&p.description, 2000)
        && short(&p.runtime, 32)
        && short(&p.requires_rustpress, 32)
        && short(&p.license, 64)
        && short(&p.homepage, 500)
        && short(&p.repo, 200)
        && short(&p.withdrawn, 32)
        && short(&p.withdrawn_note, 500)
        && items(&p.requires)
        && p.permissions.as_deref().is_none_or(items)
        && items(&p.tags)
}

/// Fetch the list and its signature.
fn fetch(url: &str, timeout: u64) -> Result<(Vec<u8>, String), String> {
    let ag = agent(url, timeout);
    let mut text = Vec::new();
    ag.get(url).call().map_err(|e| format!("Could not reach the plugin directory: {e}"))?.into_body().into_reader().take(MAX_INDEX).read_to_end(&mut text).map_err(|e| e.to_string())?;
    let mut sig = String::new();
    ag.get(&format!("{url}.sig"))
        .call()
        .map_err(|e| format!("Could not download the directory list's signature: {e}"))?
        .into_body()
        .into_reader()
        .take(4096)
        .read_to_string(&mut sig)
        .map_err(|e| e.to_string())?;
    Ok((text, sig))
}

type Memo = Option<(Instant, String, Arc<Vec<Package>>)>;
/// The verified list, for this process (admin screens read it several times a request).
static MEMO: std::sync::LazyLock<parking_lot::Mutex<Memo>> = std::sync::LazyLock::new(Default::default);
/// The last failed fetch (when, which address, why), so an unreachable directory costs one
/// wait per 10 minutes, not one per page load.
static FAILED: std::sync::LazyLock<parking_lot::Mutex<Option<(Instant, String, String)>>> = std::sync::LazyLock::new(Default::default);

/// When a list was made (its signed `generated` time), 0 if missing.
fn generated_of(text: &[u8]) -> i64 {
    serde_json::from_slice::<Value>(text).ok().and_then(|v| v["generated"].as_str().and_then(|g| chrono::DateTime::parse_from_rfc3339(g).ok())).map(|d| d.timestamp()).unwrap_or(0)
}

/// The newest list seen from this address: an older one, though validly signed, is a replay
/// (it would hide updates and offer versions since removed) and is refused.
static NEWEST: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, i64>>> = std::sync::LazyLock::new(Default::default);

fn newest_key(url: &str) -> String {
    format!("rp-directory|newest|{}", crate::util::sha256_hex(url.as_bytes()))
}

fn not_older(url: &str, text: &[u8]) -> Result<(), String> {
    let g = generated_of(text);
    let cache = crate::cache::get();
    let stored = cache.get(&newest_key(url)).and_then(|b| String::from_utf8(b).ok()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let mut seen = NEWEST.lock();
    let newest = stored.max(seen.get(url).copied().unwrap_or(0));
    if g < newest {
        return Err("The directory sent an older list than one already seen; it was ignored.".into());
    }
    seen.insert(url.to_string(), g);
    cache.set(&newest_key(url), g.to_string().as_bytes(), 365 * 86400);
    Ok(())
}

fn cache_key(fresh: bool, url: &str) -> String {
    format!("rp-directory|{}|{}", if fresh { "fresh" } else { "kept" }, crate::util::sha256_hex(url.as_bytes()))
}

/// The list: from memory, the cache (checked again: whoever can write to it isn't trusted), or
/// fetched. An unreachable directory falls back to the last list for a week.
pub fn packages(force: bool) -> Result<Arc<Vec<Package>>, String> {
    let (url, key) = source().ok_or("The plugin directory is turned off on this server (RP_DIRECTORY=off).")?;
    if !force {
        if let Some((at, u, list)) = MEMO.lock().as_ref() {
            if *u == url && at.elapsed() < Duration::from_secs(300) {
                return Ok(list.clone());
            }
        }
    }
    let cache = crate::cache::get();
    let from_cache = |fresh: bool| -> Option<Vec<Package>> {
        let raw = cache.get(&cache_key(fresh, &url))?;
        let (sig, text) = raw.split_at(raw.iter().position(|b| *b == b'\n')?);
        verify_index(&text[1..], std::str::from_utf8(sig).ok()?, &key, custom_source(&url)).ok()
    };
    let list = match (!force).then(|| from_cache(true)).flatten() {
        Some(l) => l,
        None => match (|| {
            if !force {
                if let Some((at, u, why)) = FAILED.lock().as_ref() {
                    if *u == url && at.elapsed() < RETRY_AFTER {
                        return Err(why.clone());
                    }
                }
            }
            // Pages wait at most 8 seconds; a forced check (button, background job) longer.
            fetch(&url, if force { 30 } else { 8 })
        })()
        .and_then(|(text, sig)| verify_index(&text, &sig, &key, custom_source(&url)).and_then(|l| not_older(&url, &text).map(|_| (l, text, sig))))
        {
            Ok((l, text, sig)) => {
                let mut stored = sig.trim().as_bytes().to_vec();
                stored.push(b'\n');
                stored.extend_from_slice(&text);
                cache.set(&cache_key(true, &url), &stored, FRESH);
                cache.set(&cache_key(false, &url), &stored, 7 * 86400);
                l
            }
            Err(e) => {
                *FAILED.lock() = Some((Instant::now(), url.clone(), e.clone()));
                from_cache(false).ok_or(e)?
            }
        },
    };
    let list = Arc::new(list);
    *MEMO.lock() = Some((Instant::now(), url, list.clone()));
    Ok(list)
}

/// The list as last kept, without fetching (pages that only want links must never wait).
fn kept_packages() -> Option<Arc<Vec<Package>>> {
    let (url, key) = source()?;
    if let Some((_, u, list)) = MEMO.lock().as_ref() {
        if *u == url {
            return Some(list.clone());
        }
    }
    let raw = crate::cache::get().get(&cache_key(false, &url))?;
    let (sig, text) = raw.split_at(raw.iter().position(|b| *b == b'\n')?);
    let list = Arc::new(verify_index(&text[1..], std::str::from_utf8(sig).ok()?, &key, custom_source(&url)).ok()?);
    // Kept for the rest of this process (one check, not one per row), marked old so the next
    // `packages()` still refreshes it.
    let old = Instant::now().checked_sub(std::time::Duration::from_secs(3600)).unwrap_or_else(Instant::now);
    *MEMO.lock() = Some((old, url, list.clone()));
    Some(list)
}

fn github_repo(s: &str) -> Option<String> {
    let rest = s.trim().strip_prefix("https://github.com/")?;
    let mut parts = rest.trim_end_matches('/').trim_end_matches(".git").split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let ok = |x: &str| !x.is_empty() && x.len() <= 100 && x.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && !x.starts_with('.');
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

/// The GitHub repository (`owner/name`) where issues about an installed plugin or theme go: its
/// directory listing (when installed from that publisher), the site's own publish, or a plugin's
/// `Plugin URI` on github.com.
pub fn repo_of(app: &App, kind: &str, slug: &str, plugin_uri: &str) -> Option<String> {
    if let Some(list) = kept_packages() {
        if let Some(p) = list.iter().find(|p| p.kind == kind && p.slug == slug) {
            let ours = crate::plugins::signing::pinned(app, &pin_name(kind, slug)).is_some_and(|k| k == p.key);
            if ours {
                if let Some(r) = github_repo(&format!("https://github.com/{}", p.repo)) {
                    return Some(r);
                }
            }
        }
    }
    if let Some(r) = crate::directory_publish::record(app, kind, slug)["repo"].as_str().and_then(|r| github_repo(&format!("https://github.com/{r}"))) {
        return Some(r);
    }
    github_repo(plugin_uri)
}

/// A pre-filled "new issue" link (the reporter reviews it on GitHub and submits; nothing is sent).
pub fn issue_url(repo: &str, title: &str, body: &str) -> String {
    let enc = crate::util::url_encode;
    let mut body = body.to_string();
    let mut link = format!("https://github.com/{repo}/issues/new?title={}&body={}", enc(title), enc(&body));
    // GitHub refuses very long addresses.
    while link.len() > 7000 && body.len() > 200 {
        let cut = body.char_indices().map(|(i, _)| i).take_while(|i| *i < body.len() * 4 / 5).last().unwrap_or(0);
        body.truncate(cut);
        body.push_str("\n\n_(shortened to fit a link)_");
        link = format!("https://github.com/{repo}/issues/new?title={}&body={}", enc(title), enc(&body));
    }
    link
}

/// The environment lines a package's maintainer needs (no site address, paths or secrets).
pub fn issue_environment(app: &App, name: &str, version: &str) -> String {
    let db = match app.db.dialect {
        crate::db::Dialect::Sqlite => "SQLite",
        crate::db::Dialect::Mysql => "MySQL/MariaDB",
        crate::db::Dialect::Postgres => "PostgreSQL",
    };
    format!("### Environment\n- {name} {version}\n- RustPress {}\n- Database: {db}\n- OS: {} {}\n", crate::app::VERSION, std::env::consts::OS, std::env::consts::ARCH)
}

/// A listed package's screenshot (`"screenshot"`), gallery picture (`"shot-<n>"`, from 0), icon
/// (`"icon"`) or README (`"readme"`), checked against the list's checksum and kept in the cache
/// (named by checksum, so never stale).
pub fn asset(p: &Package, which: &str) -> Result<Vec<u8>, String> {
    let shot = which.strip_prefix("shot-").and_then(|n| n.parse::<usize>().ok()).and_then(|n| p.gallery.get(n));
    let (rel, sha, max) = match which {
        "screenshot" => (p.screenshot.as_str(), p.screenshot_sha256.as_str(), MAX_SHOT),
        "icon" => (p.icon.as_str(), p.icon_sha256.as_str(), MAX_ICON),
        "readme" => (p.readme.as_str(), p.readme_sha256.as_str(), MAX_README),
        _ => match shot {
            Some(g) => (g.path.as_str(), g.sha256(), MAX_SHOT),
            None => return Err("none".into()),
        },
    };
    let picture = which != "readme";
    if rel.is_empty() {
        return Err("none".into());
    }
    let key = format!("rp-directory|asset|{sha}");
    let cache = crate::cache::get();
    if let Some(d) = cache.get(&key) {
        if crate::util::sha256_hex(&d) == sha {
            return Ok(d);
        }
    }
    let (url, _) = source().ok_or("off")?;
    let base = url.rsplit_once('/').map(|(b, _)| b).unwrap_or(&url);
    let mut data = Vec::new();
    agent(&url, 8).get(&format!("{base}/{rel}")).call().map_err(|e| e.to_string())?.into_body().into_reader().take(max as u64 + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() > max || !crate::util::ct_eq(crate::util::sha256_hex(&data).as_bytes(), sha.as_bytes()) || (picture && !is_webp(&data)) {
        return Err("The file doesn't match the directory list.".into());
    }
    cache.set(&key, &data, 30 * 86400);
    Ok(data)
}

/// Packages of `kind` matching `query` (name, description, tags, author), official first.
pub fn search(kind: &str, query: &str) -> Result<Vec<Package>, String> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<Package> = packages(false)?
        .iter()
        .filter(|p| p.kind == kind && p.withdrawn.is_empty())
        .filter(|p| q.is_empty() || [&p.name, &p.description, &p.author, &p.slug].iter().any(|f| f.to_lowercase().contains(&q)) || p.tags.iter().any(|t| t.to_lowercase().contains(&q)))
        .cloned()
        .collect();
    sort_packages(&mut out, "recommended");
    Ok(out)
}

/// The orders Browse offers: (key, label); the first is the default.
pub const SORTS: &[(&str, &str)] = &[("recommended", "Recommended"), ("popular", "Popular"), ("trending", "Trending"), ("latest", "Latest")];

/// Order a list: recommended (official, then reviewed, then the rest; most downloaded first
/// within each), popular (all-time downloads), trending (downloads in the last 7 days), latest
/// (newest release). Ties go by name.
pub fn sort_packages(list: &mut [Package], by: &str) {
    let rank = |p: &Package| match p.trust.as_str() {
        "official" => 0,
        "reviewed" => 1,
        _ => 2,
    };
    let name = |a: &Package, b: &Package| a.name.to_lowercase().cmp(&b.name.to_lowercase());
    match by {
        "popular" => list.sort_by(|a, b| b.downloads.cmp(&a.downloads).then_with(|| name(a, b))),
        "trending" => list.sort_by(|a, b| b.downloads_in(7).unwrap_or(0).cmp(&a.downloads_in(7).unwrap_or(0)).then_with(|| b.downloads.cmp(&a.downloads)).then_with(|| name(a, b))),
        // RFC 3339 times from GitHub, all UTC: text order is time order.
        "latest" => list.sort_by(|a, b| b.released.cmp(&a.released).then_with(|| name(a, b))),
        _ => list.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| b.downloads.cmp(&a.downloads)).then_with(|| name(a, b))),
    }
}

pub fn find(kind: &str, slug: &str) -> Option<Package> {
    packages(false).ok()?.iter().find(|p| p.kind == kind && p.slug == slug).cloned()
}

/// How a listed package relates to what is installed here.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    NotInstalled,
    /// Installed from this publisher, up to date (its version).
    Installed(String),
    /// Installed from this publisher, the list has a newer version (the installed one).
    Update(String),
    /// Something else with that folder name is installed (not signed by this publisher).
    Other,
}

/// The pin name: plugins by slug (as plugins/signing.rs), themes apart.
fn pin_name(kind: &str, slug: &str) -> String {
    if kind == "theme" {
        format!("theme:{slug}")
    } else {
        slug.to_string()
    }
}

thread_local! {
    /// Installed versions by "kind:slug" while a page of cards is drawn (see `with_installed`).
    static INSTALLED: std::cell::RefCell<Option<std::collections::HashMap<String, String>>> = const { std::cell::RefCell::new(None) };
}

/// Run `f` with the installed plugins and themes read once (a page of cards otherwise reads
/// every manifest once per card).
pub fn with_installed<T>(app: &App, f: impl FnOnce() -> T) -> T {
    let mut m = std::collections::HashMap::new();
    for t in crate::themes::list(app) {
        m.insert(format!("theme:{}", t.slug), t.version);
    }
    for p in app.plugins.discover(app) {
        m.insert(format!("plugin:{}", p.slug), p.manifest.version);
    }
    INSTALLED.with(|c| *c.borrow_mut() = Some(m));
    let out = f();
    INSTALLED.with(|c| *c.borrow_mut() = None);
    out
}

fn installed_version(app: &App, kind: &str, slug: &str) -> Option<String> {
    if let Some(v) = INSTALLED.with(|c| c.borrow().as_ref().map(|m| m.get(&format!("{kind}:{slug}")).cloned())) {
        return v;
    }
    if kind == "theme" {
        crate::themes::list(app).into_iter().find(|t| t.slug == slug).map(|t| t.version)
    } else {
        app.plugins.discover(app).into_iter().find(|p| p.slug == slug).map(|p| p.manifest.version)
    }
}

pub fn state(app: &App, p: &Package) -> State {
    let Some(version) = installed_version(app, &p.kind, &p.slug) else { return State::NotInstalled };
    let ours = crate::plugins::signing::pinned(app, &pin_name(&p.kind, &p.slug)).is_some_and(|k| crate::util::ct_eq(k.as_bytes(), p.key.as_bytes()));
    if !ours {
        State::Other
    } else if crate::update::is_newer(&p.version, &version) {
        State::Update(version)
    } else {
        State::Installed(version)
    }
}

/// Installed packages with a newer version in the list: (package, installed version).
pub fn updates(app: &App) -> Vec<(Package, String)> {
    let Ok(list) = packages(false) else { return Vec::new() };
    updates_in(app, &list)
}

/// A newer listed version of something installed here.
#[derive(Debug, Clone)]
pub struct Offer {
    pub package: Package,
    /// The installed version.
    pub installed: String,
    /// Installed without this publisher's key (uploaded or built here, same name and author):
    /// replaced on the owner's choice (`switch_to`), never presented as its update.
    pub switch: bool,
    /// Files this site changed: an update would replace them (merge instead).
    pub changed: usize,
}

/// Offers in the list as last fetched, never waiting on the network: for the Plugins and Themes
/// screens (`background_check` fetches the list twice a day).
pub fn known_updates(app: &App) -> Vec<Offer> {
    let Some(list) = kept_packages() else { return Vec::new() };
    offers_in(app, &list)
}

/// Offers in the list (fetched when old): Dashboard › Updates.
pub fn offers(app: &App) -> Vec<Offer> {
    let Ok(list) = packages(false) else { return Vec::new() };
    offers_in(app, &list)
}

fn offers_in(app: &App, list: &[Package]) -> Vec<Offer> {
    with_installed(app, || {
        let mut out: Vec<Offer> = updates_in(app, list)
            .into_iter()
            .map(|(p, v)| {
                let changed = crate::directory_custom::changed_count(app, &p.kind, &p.slug);
                Offer { package: p, installed: v, switch: false, changed }
            })
            .collect();
        out.extend(
            list.iter()
                .filter(|p| p.withdrawn.is_empty() && state(app, p) == State::Other)
                .filter_map(|p| switchable(app, p).ok().filter(|v| crate::update::is_newer(&p.version, v)).map(|v| Offer { package: p.clone(), installed: v, switch: true, changed: 0 })),
        );
        out
    })
}

fn updates_in(app: &App, list: &[Package]) -> Vec<(Package, String)> {
    let pins = app.opt_json(crate::plugins::signing::PINS_OPTION);
    list.iter()
        .filter(|p| pins.get(pin_name(&p.kind, &p.slug)).is_some()) // only what was installed signed
        .filter(|p| p.withdrawn.is_empty())
        .filter_map(|p| match state(app, p) {
            State::Update(v) => Some((p.clone(), v)),
            _ => None,
        })
        .collect()
}

/// Download a package and check it is exactly the listed one.
pub(crate) fn download(p: &Package) -> Result<Vec<u8>, String> {
    let url = source().map(|(u, _)| u).unwrap_or_default();
    let mut data = Vec::new();
    agent(&url, 300)
        .get(&p.download)
        .call()
        .map_err(|e| format!("Could not download {}: {e}", p.name))?
        .into_body()
        .into_reader()
        .take(MAX_PACKAGE)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if !crate::util::ct_eq(crate::util::sha256_hex(&data).as_bytes(), p.sha256.to_ascii_lowercase().as_bytes()) {
        return Err(format!("The download of {} doesn't match the directory's checksum; it was discarded and nothing was installed.", p.name));
    }
    Ok(data)
}

/// The package's folder must be named for its slug and signed by the listed publisher key.
pub(crate) fn check_package(p: &Package, data: &[u8]) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("rp-directory-{}", crate::util::random_token(12)));
    let r = (|| {
        let (root, top) = crate::archive::unpack(data, &tmp)?;
        if top.as_deref() != Some(p.slug.as_str()) {
            return Err(format!("The package for {} must hold one folder named “{}”; nothing was installed.", p.name, p.slug));
        }
        match crate::plugins::signing::verify_dir(&root)? {
            Some(k) if crate::util::ct_eq(k.as_bytes(), p.key.as_bytes()) => Ok(()),
            Some(k) => Err(format!("{} is signed by key {}, not by its listed publisher key {}; nothing was installed.", p.name, crate::plugins::signing::fingerprint(&k), p.fingerprint())),
            None => Err(format!("{} isn't signed by its publisher; nothing was installed.", p.name)),
        }
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

/// Install (or update) a listed package; plugins optionally turned on. Returns what happened.
pub fn install(app: &App, kind: &str, slug: &str, activate: bool) -> Result<String, String> {
    if app.cfg.disallow_file_mods {
        return Err("Installing is turned off on this site (disallow_file_mods in rp-config.toml).".into());
    }
    let p = find(kind, slug).ok_or_else(|| format!("“{slug}” isn't in the directory."))?;
    install_exact(app, &p, activate)
}

/// Install exactly this listing (an approval names one: its checksum must still match).
pub fn install_exact(app: &App, p: &Package, activate: bool) -> Result<String, String> {
    install_with(app, p, activate, false)
}

/// `overwrite`: update a copy the site changed, losing those changes (otherwise refused, with
/// the merge offered instead).
pub fn install_with(app: &App, p: &Package, activate: bool, overwrite: bool) -> Result<String, String> {
    install_inner(app, p, activate, overwrite, false)
}

/// Whether the owner may replace an installed copy that isn't from this publisher (uploaded or
/// built here, so it carries no key) with the listed one: Ok(the installed version). A copy
/// signed by another publisher stays theirs to update, and a newer copy isn't replaced by an
/// older listing.
pub fn switchable(app: &App, p: &Package) -> Result<String, String> {
    let version = installed_version(app, &p.kind, &p.slug).ok_or("It isn't installed.")?;
    if let Some(k) = crate::plugins::signing::pinned(app, &pin_name(&p.kind, &p.slug)) {
        if !crate::util::ct_eq(k.as_bytes(), p.key.as_bytes()) {
            return Err(format!("The installed copy is signed by another publisher (key {}); only they can update it. Remove it first to install this one.", crate::plugins::signing::fingerprint(&k)));
        }
    }
    // The same package, not only the same folder name: its name and author as listed.
    let (name, author) = if p.kind == "theme" {
        crate::themes::list(app).into_iter().find(|t| t.slug == p.slug).map(|t| (t.name, t.author)).unwrap_or_default()
    } else {
        app.plugins.discover(app).into_iter().find(|x| x.slug == p.slug).map(|x| (x.manifest.name, x.manifest.author)).unwrap_or_default()
    };
    let same = |a: &str, b: &str| !a.trim().is_empty() && a.trim().eq_ignore_ascii_case(b.trim());
    if !same(&name, &p.name) || !p.author.trim().is_empty() && !same(&author, &p.author) {
        return Err(format!(
            "The installed one (“{}” by {}) isn't the listed “{}” by {}: a different {} with the same folder name.",
            name.trim(),
            if author.trim().is_empty() { "no author" } else { author.trim() },
            p.name,
            p.author,
            p.kind
        ));
    }
    if crate::update::is_newer(&version, &p.version) {
        return Err(format!("The installed copy ({version}) is newer than the directory's ({}).", p.version));
    }
    Ok(version)
}

/// Replace an installed copy that isn't from this publisher with the listed one (the owner's
/// explicit choice, `switchable`): its files are replaced, its settings and data stay, and
/// later updates come from the directory.
/// `key` and `version`: what the owner was shown; a list changed since is refused.
pub fn switch_to(app: &App, p: &Package, key: &str, version: &str) -> Result<String, String> {
    if !crate::util::ct_eq(p.key.as_bytes(), key.as_bytes()) || p.version != version {
        return Err("The directory's listing changed since the page was shown. Look at it again before replacing.".into());
    }
    install_inner(app, p, false, true, true)
}

fn install_inner(app: &App, p: &Package, activate: bool, overwrite: bool, switch: bool) -> Result<String, String> {
    let (kind, slug) = (p.kind.as_str(), p.slug.as_str());
    if app.cfg.disallow_file_mods {
        return Err("Installing is turned off on this site (disallow_file_mods in rp-config.toml).".into());
    }
    if !p.withdrawn.is_empty() {
        return Err(format!("The directory withdrew {}: {}. It can't be installed or updated from the directory.", p.name, withdraw_reason(&p.withdrawn)));
    }
    if !p.fits_this_version() {
        return Err(format!("{} needs RustPress {} or newer; this site runs {VERSION}. Update RustPress first.", p.name, p.requires_rustpress));
    }
    let replace = match state(app, p) {
        State::NotInstalled => false,
        State::Update(_) => true,
        State::Installed(v) => return Err(format!("{} {v} is already installed and up to date.", p.name)),
        State::Other if switch => {
            switchable(app, p)?;
            true
        }
        State::Other => return Err(format!("A different {kind} named “{slug}” is installed here (not from this publisher). Remove it first to install {} from the directory.", p.name)),
    };
    if replace && !overwrite {
        let n = crate::directory_custom::changed_count(app, kind, slug);
        if n > 0 {
            return Err(format!(
                "This site changed {n} file(s) of {}. Updating would replace them: merge the update instead (an AI agent applies {} {} and keeps your changes), or update with Overwrite.",
                p.name, p.name, p.version
            ));
        }
    }
    let data = download(p)?;
    check_package(p, &data)?;
    let file = format!("{slug}.zip");
    let pin = pin_name(kind, slug);
    let msg = if kind == "theme" {
        crate::plugins::signing::check_update(app, &pin, replace, Some(&p.key))?;
        let done = crate::themes::install_upload_opts(app, &file, &data, replace, false)?;
        crate::plugins::signing::record(app, &pin, Some(&p.key), replace);
        let mut m = format!("{} {} {}.", done.name, p.version, if replace { "updated" } else { "installed" });
        if let Some(w) = &done.warning {
            m.push(' ');
            m.push_str(w);
        }
        // Installed is installed: a failed activation is said, not turned into "not installed".
        if activate && !replace {
            match crate::themes::switch(app, &done.slug) {
                Ok(()) => m.push_str(" Activated."),
                Err(e) => m.push_str(&format!(" It could not be activated: {e}")),
            }
        }
        m
    } else {
        // The package path keeps an active plugin running: suspended while its files change,
        // then reloaded (with the plugins that build on it).
        let _ = file;
        let (list, was_active) = app.plugins.install_package(app, &data, replace)?;
        let done = list.first().ok_or("The package had no plugin in it.")?;
        let mut m = format!("{} {} {}.", done.name, p.version, if done.replaced { "updated" } else { "installed" });
        for w in list.iter().filter_map(|i| i.warning.as_ref()) {
            m.push(' ');
            m.push_str(w);
        }
        let (_, errors) = crate::plugins::installer::activate_package(app, &list, &was_active, activate && !replace);
        if activate && !replace && errors.is_empty() {
            m.push_str(" Activated.");
        }
        for e in errors {
            m.push_str(&format!(" It could not be activated: {e}"));
        }
        m
    };
    crate::directory_custom::keep_base(app, kind, slug, &p.version, &data);
    crate::logs::info("directory", &msg);
    forget_notified(app, p);
    Ok(msg)
}

fn forget_notified(app: &App, p: &Package) {
    let mut st = app.opt_json(STATE_OPTION);
    if let Some(list) = st["notified"].as_array_mut() {
        let before = list.len();
        list.retain(|v| !v.as_str().is_some_and(|s| s.starts_with(&format!("{}:{}@", p.kind, p.slug))));
        if list.len() != before {
            app.update_option_json(STATE_OPTION, &st);
        }
    }
}

/// Twice a day (cron thread): fetch the list again and tell administrators about new updates.
pub fn background_check(app: &App) {
    if app.read_only() || !app.cfg.check_updates || !app.is_installed() || source().is_none() {
        return;
    }
    let mut st = app.opt_json(STATE_OPTION);
    if !st.is_object() {
        st = json!({});
    }
    let now = chrono::Utc::now().timestamp();
    if now - st["checked"].as_i64().unwrap_or(0) < 12 * 3600 {
        return;
    }
    st["checked"] = json!(now);
    if packages(true).is_ok() {
        act_on_withdrawn(app, &mut st);
        let told: Vec<String> = st["notified"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        let fresh: Vec<(Package, String)> = updates(app).into_iter().filter(|(p, _)| !told.contains(&format!("{}:{}@{}", p.kind, p.slug, p.version))).collect();
        if !fresh.is_empty() {
            let names: Vec<String> = fresh.iter().map(|(p, v)| format!("{} {v} → {}", p.name, p.version)).collect();
            crate::notify::push_admins(app, "update", "Plugin and theme updates", &names.join(", "), &app.admin_url("update-core.php"), "directory-update");
            let mut all = told;
            all.extend(fresh.iter().map(|(p, _)| format!("{}:{}@{}", p.kind, p.slug, p.version)));
            let keep = all.len().saturating_sub(200);
            st["notified"] = json!(all[keep..].to_vec());
        }
    }
    app.update_option_json(STATE_OPTION, &st);
}

/// Installed packages from a publisher the directory has since withdrawn.
pub fn withdrawn_installed(app: &App) -> Vec<Package> {
    let Some(list) = kept_packages() else { return Vec::new() };
    with_installed(app, || list.iter().filter(|p| !p.withdrawn.is_empty()).filter(|p| matches!(state(app, p), State::Installed(_) | State::Update(_))).cloned().collect())
}

/// `kind:slug:reason` of every withdrawn listing.
fn withdrawn_ids(list: &[Package]) -> Vec<String> {
    list.iter().filter(|p| !p.withdrawn.is_empty()).map(|p| format!("{}:{}:{}", p.kind, p.slug, p.withdrawn)).collect()
}

/// After a fresh list: each withdrawn package installed here is told to the admins once, and a
/// malicious one is turned off then (a plugin deactivated; the default theme for a theme in use).
/// Turning it back on afterwards is the admin's choice. What is installed is kept in the state
/// for the admin notice (`withdrawn_notice`).
fn act_on_withdrawn(app: &App, st: &mut Value) {
    let listed = kept_packages().map(|l| withdrawn_ids(&l)).unwrap_or_default();
    act_on(app, &withdrawn_installed(app), &listed, st);
}

/// `listed`: the withdrawals in the list now. One lifted is forgotten, so a later withdrawal
/// of the same package is acted on again.
fn act_on(app: &App, found: &[Package], listed: &[String], st: &mut Value) {
    let told: Vec<String> = st["withdrawn_told"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).filter(|id| listed.contains(id)).collect()).unwrap_or_default();
    let mut all = told.clone();
    for p in found {
        let id = format!("{}:{}:{}", p.kind, p.slug, p.withdrawn);
        if told.contains(&id) {
            continue;
        }
        let mut done = String::new();
        if p.withdrawn == "malicious" {
            // On in the settings counts too (a plugin that failed to load starts again later);
            // its own deactivate hook isn't run (that would run its code once more).
            if p.kind == "plugin" && (app.plugins.is_active(&p.slug) || crate::plugins::active_slugs(app).contains(&p.slug)) {
                app.plugins.deactivate_untrusted(app, &p.slug);
                done = " It was turned off.".into();
            } else if p.kind == "theme" && (app.opt("stylesheet") == p.slug || app.opt("template") == p.slug) {
                done = match crate::themes::switch(app, crate::themes::DEFAULT_THEME) {
                    Ok(()) => " The default theme was switched on in its place.".into(),
                    Err(e) => format!(" Switching to the default theme failed ({e}): switch themes now."),
                };
            }
            crate::logs::warning("directory", &format!("{} {} was withdrawn as malicious.{done}", p.kind, p.slug));
        }
        let page = if p.kind == "theme" { "themes.php" } else { "plugins.php" };
        let note = if p.withdrawn_note.is_empty() { String::new() } else { format!(" {}", p.withdrawn_note) };
        crate::notify::push_admins(
            app,
            "error",
            &format!("{} was withdrawn from the directory", p.name),
            &format!("The RustPress directory withdrew the {} {} because {}.{note}{done} Remove it, or keep it only if you trust it.", p.kind, p.name, withdraw_reason(&p.withdrawn)),
            &app.admin_url(page),
            "directory-withdrawn",
        );
        all.push(id);
    }
    // Only withdrawals still listed are kept, so no cap: an old one can't fall out and be acted
    // on again.
    st["withdrawn_told"] = json!(all);
    st["withdrawn_installed"] = json!(found.iter().map(|p| json!({"kind": p.kind, "slug": p.slug, "name": p.name, "reason": p.withdrawn, "note": p.withdrawn_note})).collect::<Vec<_>>());
}

/// The warning admin pages show while a withdrawn package is installed (from the last check;
/// one the admin has removed since is left out). Empty when there is none.
pub fn withdrawn_notice(app: &App) -> Vec<(String, String, String, String)> {
    let st = app.opt_json(STATE_OPTION);
    st["withdrawn_installed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let (kind, slug) = (v["kind"].as_str()?, v["slug"].as_str()?);
            let here = if kind == "theme" { app.cfg.themes_dir().join(slug).is_dir() } else { app.cfg.plugins_dir().join(slug).is_dir() };
            here.then(|| (kind.to_string(), v["name"].as_str().unwrap_or(slug).to_string(), v["reason"].as_str().unwrap_or("").to_string(), v["note"].as_str().unwrap_or("").to_string()))
        })
        .collect()
}

// ------------------------------------------------------------------ building the list (CI)

/// An entry file in the directory repository (`entries/<type>/<slug>.json`), added by the
/// publisher's pull request; `key` and `trust` are set when it is reviewed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Entry {
    #[serde(rename = "type")]
    pub kind: String,
    pub slug: String,
    /// `owner/name` on GitHub; its releases carry `<slug>.zip`.
    pub repo: String,
    pub key: String,
    pub trust: String,
    pub tags: Vec<String>,
    pub homepage: String,
    pub license: String,
    /// Set by the directory's maintainers to take a package back (a `WITHDRAW_REASONS` key).
    pub withdrawn: String,
    /// What was found, for the sites that have it (one line).
    pub withdrawn_note: String,
}

fn github_json(url: &str) -> Result<Value, String> {
    let mut req = crate::util::public_http(30).get(url).header("Accept", "application/vnd.github+json").header("User-Agent", "rustpress-directory");
    if let Some(t) = std::env::var("GITHUB_TOKEN").ok().filter(|t| !t.is_empty()) {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    req.call().map_err(|e| format!("{url}: {e}"))?.body_mut().read_json().map_err(|e| e.to_string())
}

/// Read one entry's newest release into a list package, checking everything a site will.
/// The release file is the one already listed: same version, address and SHA-256 (GitHub's
/// `digest`). Sites check the checksum and signature on install either way.
fn same_file(o: &Package, tag: &str, download: &str, digest: Option<&str>) -> bool {
    !o.sha256.is_empty()
        && o.download == download
        && digest.is_some_and(|d| d.eq_ignore_ascii_case(&format!("sha256:{}", o.sha256)))
        && tag.trim_start_matches('v').eq_ignore_ascii_case(o.version.trim_start_matches('v'))
}

/// A listed package taken back: kept in the list (sites that have it must hear), marked, with
/// its release no longer read.
fn withdraw(prev: Option<Package>, e: &Entry) -> Option<Package> {
    let mut p = prev?;
    // Sites from before withdrawal ignore the mark; needing a newer RustPress stops them
    // installing it (every version refuses a package that needs a newer one).
    if crate::update::is_newer(WITHDRAW_SINCE, &p.requires_rustpress) || p.requires_rustpress.is_empty() {
        p.requires_rustpress = WITHDRAW_SINCE.into();
    }
    p.withdrawn = WITHDRAW_REASONS.iter().map(|(k, _)| *k).find(|k| *k == e.withdrawn).unwrap_or("policy").to_string();
    p.withdrawn_note = one_line(&e.withdrawn_note).chars().take(300).collect();
    Some(p)
}

/// The fields a listing takes from its entry rather than its package.
fn apply_entry(p: &mut Package, e: &Entry) {
    p.trust = if matches!(e.trust.as_str(), "official" | "reviewed") { e.trust.clone() } else { "community".into() };
    p.tags = e.tags.iter().take(10).map(|t| t.chars().take(30).collect()).collect();
    p.homepage = if e.homepage.starts_with("https://") { e.homepage.clone() } else { format!("https://github.com/{}", e.repo) };
}

/// The last listing can stand for this release without a download: not withdrawn (lifting a
/// withdrawal checks the release again), checked by this version, the same file, its files present.
fn reusable(o: &Package, tag: &str, download: &str, digest: Option<&str>, assets: Option<&Path>) -> bool {
    o.withdrawn.is_empty() && o.built_with == VERSION && same_file(o, tag, download, digest) && files_present(o, assets)
}

/// The listing files a package names are in `assets` (a build without the last build's files
/// copied in extracts them again).
fn files_present(p: &Package, assets: Option<&Path>) -> bool {
    let Some(dir) = assets else { return true };
    [&p.screenshot, &p.readme, &p.icon].into_iter().chain(p.gallery.iter().map(|g| &g.path)).filter(|f| !f.is_empty()).all(|f| dir.join(f).is_file())
}

/// `prev`: the package as last listed. When GitHub says the release file is the same one (same
/// address and SHA-256), it isn't downloaded again: every download counts on GitHub as one, and
/// the build runs every two hours.
/// `assets`: where the listing files are; a package is reused only when its files are there.
pub fn package_from_release(e: &Entry, prev: Option<&Package>, assets: Option<&Path>) -> Result<Package, String> {
    if !matches!(e.kind.as_str(), "plugin" | "theme") || !safe_slug(&e.slug) {
        return Err("type must be plugin or theme, and slug lowercase letters, digits, - and _".into());
    }
    let parts: Vec<&str> = e.repo.split('/').collect();
    if parts.len() != 2 || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))) {
        return Err(format!("repo “{}” must be owner/name on GitHub", e.repo));
    }
    if b64().decode(&e.key).map(|k| k.len()).unwrap_or(0) != 32 {
        return Err("key must be the publisher's Ed25519 public key (rp plugin keygen prints it)".into());
    }
    let api = std::env::var("RP_GITHUB_API").unwrap_or_else(|_| "https://api.github.com".into());
    let rel = github_json(&format!("{}/repos/{}/releases/latest", api.trim_end_matches('/'), e.repo))?;
    let tag = rel["tag_name"].as_str().ok_or("the latest release has no tag")?;
    let asset = rel["assets"].as_array().into_iter().flatten().find(|a| a["name"].as_str() == Some(&format!("{}.zip", e.slug))).ok_or(format!("release {tag} has no {}.zip", e.slug))?;
    let download = asset["browser_download_url"].as_str().ok_or("the asset has no download address")?.to_string();
    if let Some(o) = prev.filter(|o| reusable(o, tag, &download, asset["digest"].as_str(), assets)) {
        // The entry's own fields may have changed since (reviewed, tags, homepage, licence);
        // they get the same limits as a full check, or the package is checked in full.
        let mut p = o.clone();
        apply_entry(&mut p, e);
        if !e.license.is_empty() {
            p.license = one_line(&e.license);
        }
        if fields_fit(&p) {
            return Ok(p);
        }
    }
    let mut data = Vec::new();
    crate::util::public_http(300).get(&download).call().map_err(|e| e.to_string())?.into_body().into_reader().take(MAX_PACKAGE).read_to_end(&mut data).map_err(|e| e.to_string())?;
    let mut p = Package {
        kind: e.kind.clone(),
        slug: e.slug.clone(),
        repo: e.repo.clone(),
        download,
        sha256: crate::util::sha256_hex(&data),
        size: data.len() as u64,
        key: e.key.clone(),
        license: e.license.clone(),
        released: rel["published_at"].as_str().unwrap_or("").to_string(),
        built_with: VERSION.to_string(),
        ..Default::default()
    };
    apply_entry(&mut p, e);
    describe(&mut p, &data)?;
    if !tag.trim_start_matches('v').eq_ignore_ascii_case(p.version.trim_start_matches('v')) {
        return Err(format!("release tag {tag} doesn't match the package's version {}", p.version));
    }
    Ok(p)
}

/// Fill a package's details from the zip (its manifest or style.css), checking its signature.
pub fn describe(p: &mut Package, data: &[u8]) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("rp-directory-{}", crate::util::random_token(12)));
    let r = (|| {
        check_package(p, data)?;
        let (root, _) = crate::archive::unpack(data, &tmp)?;
        if p.kind == "theme" {
            let t = crate::themes::read_theme_at(&root, &p.slug).ok_or("no theme in the package (style.css with Theme Name:)")?;
            (p.name, p.version, p.description, p.author, p.requires, p.requires_rustpress) = (t.name, t.version, t.description, t.author, t.requires, t.requires_rustpress);
            // A child theme needs its parent installed.
            if !t.template.is_empty() && !p.requires.contains(&t.template) {
                p.requires.push(t.template.clone());
            }
            p.runtime = String::new();
        } else {
            let m = crate::plugins::read_manifest(&root).ok_or("no plugin in the package (plugin.json, PHP plugin header or plugin.wasm)")?;
            (p.name, p.version, p.description, p.author, p.requires, p.requires_rustpress) = (m.name, m.version, m.description, m.author, m.requires, m.requires_rustpress);
            p.runtime = m.runtime;
            p.permissions = m.permissions;
        }
        if p.version.trim().is_empty() {
            return Err("the package has no version".into());
        }
        if p.license.is_empty() {
            p.license = license_of(&root);
        }
        // The listing's picture and page, from the signed package itself.
        // The listing's pictures, from the signed package itself, made WebP and listing-sized.
        let names: Vec<String> = std::iter::once("screenshot".to_string()).chain((1..=MAX_GALLERY).map(|n| format!("screenshots/{n}"))).collect();
        p.gallery.clear();
        for (file, shot) in find_listing_image(&root, &names, 1200, false) {
            let sha = crate::util::sha256_hex(&shot);
            let path = format!("assets/{sha}.webp");
            if p.gallery.len() < MAX_GALLERY && !p.gallery.iter().any(|g| g.path == path) {
                p.gallery.push(GalleryShot { file, path: path.clone() });
                p.extracted.push((path, shot));
            }
        }
        if let Some(first) = p.gallery.first() {
            (p.screenshot, p.screenshot_sha256) = (first.path.clone(), first.sha256().to_string());
        }
        if let Some((_, icon)) = find_listing_image(&root, &["icon".to_string()], 256, true).into_iter().next() {
            let sha = crate::util::sha256_hex(&icon);
            p.icon = format!("assets/{sha}.webp");
            p.icon_sha256 = sha;
            p.extracted.push((p.icon.clone(), icon));
        }
        if let Some(md) = ["README.md", "readme.md", "Readme.md"].iter().filter_map(|f| std::fs::read(root.join(f)).ok()).find(|d| d.len() <= MAX_README && std::str::from_utf8(d).is_ok()) {
            let sha = crate::util::sha256_hex(&md);
            p.readme = format!("assets/{sha}.md");
            p.readme_sha256 = sha;
            p.extracted.push((p.readme.clone(), md));
        }
        p.description = one_line(&crate::util::strip_tags(&p.description)).chars().take(500).collect();
        for f in [&mut p.name, &mut p.author, &mut p.version] {
            *f = one_line(f);
        }
        if !fields_fit(p) {
            return Err("a field of the package is too long (name or author over 200 characters, version over 64, or over 50 required plugins or permissions)".into());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

fn license_of(root: &Path) -> String {
    for f in ["LICENSE", "LICENSE.md", "LICENSE.txt", "COPYING"] {
        if let Ok(t) = std::fs::read_to_string(root.join(f)) {
            let first = t.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            return first.chars().take(60).collect();
        }
    }
    String::new()
}

/// Build the list from entry files: each listed package's newest release, checked as a site
/// would. A package whose new release fails keeps its last good version; an older version than
/// the last one, or the same version with other bytes, is refused. Returns (list, problems).
/// With `assets`, writes each listed package's screenshot, icon and README into `assets` (beside the
/// list; files no package names any more are removed). A package kept from the previous list
/// keeps the files it had there (copy the previous `assets/` in first).
pub fn build_with_assets(entries_dir: &Path, previous: Option<&[u8]>, assets: Option<&Path>) -> Result<(Value, Vec<String>), String> {
    let old: Vec<Package> = previous.and_then(|t| serde_json::from_slice::<Value>(t).ok()).and_then(|v| serde_json::from_value(v["packages"].clone()).ok()).unwrap_or_default();
    let mut files = Vec::new();
    for sub in ["plugins", "themes"] {
        if let Ok(rd) = std::fs::read_dir(entries_dir.join(sub)) {
            files.extend(rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")));
        }
    }
    files.sort();
    let (mut out, mut problems): (Vec<Package>, Vec<String>) = (Vec::new(), Vec::new());
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let e: Entry =
            match std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())).and_then(|e: Entry| entry_fits_file(&e, &f).map(|_| e)) {
                Ok(e) => e,
                Err(err) => {
                    problems.push(format!("{name}: {err}"));
                    continue;
                }
            };
        let prev = old.iter().find(|p| p.kind == e.kind && p.slug == e.slug && p.key == e.key).cloned();
        if !e.withdrawn.is_empty() {
            match withdraw(prev, &e) {
                Some(p) => out.push(p),
                None => problems.push(format!("{name}: withdrawn, but it isn't in the previous list (nothing for sites to act on); left out")),
            }
            continue;
        }
        let from = out.len();
        match package_from_release(&e, prev.as_ref(), assets) {
            Ok(mut p) => match &prev {
                Some(o) if crate::update::is_newer(&o.version, &p.version) => {
                    problems.push(format!("{name}: release {} is older than the listed {}; kept {}", p.version, o.version, o.version));
                    out.push(o.clone());
                }
                // Still signed by the publisher (checked above); the old checksum would fail every
                // install now that GitHub serves the new file.
                Some(o) if o.version == p.version && o.sha256 != p.sha256 => {
                    problems.push(format!("{name}: {} was re-uploaded with other contents; listed the new upload (publish a new version next time)", p.version));
                    p.released = o.released.clone();
                    out.push(p);
                }
                _ => {
                    if let Some(o) = &prev {
                        if o.version == p.version {
                            p.released = o.released.clone();
                        }
                    }
                    out.push(p);
                }
            },
            Err(err) => {
                problems.push(format!("{name}: {err}"));
                if let Some(o) = prev {
                    out.push(o);
                }
            }
        }
        // Not withdrawn (any more): whatever is listed for it carries no mark.
        for p in out[from..].iter_mut() {
            (p.withdrawn, p.withdrawn_note) = (String::new(), String::new());
        }
    }
    // Download totals, read once a day (one request per package); a failed read keeps the last.
    let today = chrono::Utc::now().date_naive();
    let day = today.format("%Y-%m-%d").to_string();
    let api = std::env::var("RP_GITHUB_API").unwrap_or_else(|_| "https://api.github.com".into());
    for p in out.iter_mut() {
        let prev = old.iter().find(|o| o.kind == p.kind && o.slug == p.slug && o.key == p.key);
        (p.downloads, p.downloads_history, p.downloads_day) = prev.map(|o| (o.downloads, o.downloads_history.clone(), o.downloads_day.clone())).unwrap_or_default();
        if p.downloads_day == day {
            continue;
        }
        match total_downloads(&api, &p.repo, &p.slug) {
            Ok(total) => {
                record_downloads(&mut p.downloads_history, &p.downloads_day, today, total);
                (p.downloads, p.downloads_day) = (total, day.clone());
            }
            Err(err) => problems.push(format!("{}s/{}.json: download count: {err}", p.kind, p.slug)),
        }
    }
    if let Some(dir) = assets {
        std::fs::create_dir_all(dir.join("assets")).map_err(|e| e.to_string())?;
        for p in &out {
            for (rel, data) in &p.extracted {
                std::fs::write(dir.join(rel), data).map_err(|e| format!("{rel}: {e}"))?;
            }
        }
        let named: std::collections::HashSet<String> =
            out.iter().flat_map(|p| [p.screenshot.clone(), p.readme.clone(), p.icon.clone()].into_iter().chain(p.gallery.iter().map(|g| g.path.clone()))).filter(|s| !s.is_empty()).collect();
        for e in std::fs::read_dir(dir.join("assets")).map_err(|e| e.to_string())?.flatten() {
            let rel = format!("assets/{}", e.file_name().to_string_lossy());
            if !named.contains(&rel) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        // A kept entry whose files didn't come along loses them rather than pointing nowhere.
        for p in out.iter_mut() {
            if !p.screenshot.is_empty() && !dir.join(&p.screenshot).is_file() {
                (p.screenshot, p.screenshot_sha256) = (String::new(), String::new());
            }
            if !p.readme.is_empty() && !dir.join(&p.readme).is_file() {
                (p.readme, p.readme_sha256) = (String::new(), String::new());
            }
            if !p.icon.is_empty() && !dir.join(&p.icon).is_file() {
                (p.icon, p.icon_sha256) = (String::new(), String::new());
            }
            p.gallery.retain(|g| dir.join(&g.path).is_file());
        }
    }
    let list = json!({"format": FORMAT, "generated": chrono::Utc::now().to_rfc3339(), "packages": out});
    if serde_json::to_vec(&list).map(|v| v.len() as u64).unwrap_or(u64::MAX) > MAX_INDEX / 2 {
        return Err("the list is too big for sites to read; find the entry that grew".into());
    }
    Ok((list, problems))
}

/// An entry sits at `entries/<type>s/<slug>.json`: one file per name, so two entries can't claim
/// the same plugin.
pub fn entry_fits_file(e: &Entry, file: &Path) -> Result<(), String> {
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let folder = file.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if stem != e.slug {
        return Err(format!("the file must be named {}.json", e.slug));
    }
    if folder != format!("{}s", e.kind) {
        return Err(format!("a {} entry goes in entries/{}s/", e.kind, e.kind));
    }
    Ok(())
}

/// Sign a list file with a key made by `rp plugin keygen`: writes `<file>.sig` (base64).
pub fn sign_index(key_file: &Path, index: &Path) -> Result<String, String> {
    let key = crate::plugins::signing::load_key(key_file)?;
    let text = std::fs::read(index).map_err(|e| format!("{}: {e}", index.display()))?;
    verify_shape(&text)?;
    let sig = b64().encode(key.sign(&text).as_ref());
    let out = format!("{}.sig", index.display());
    std::fs::write(&out, &sig).map_err(|e| format!("{out}: {e}"))?;
    Ok(out)
}

fn verify_shape(text: &[u8]) -> Result<(), String> {
    let v: Value = serde_json::from_slice(text).map_err(|e| format!("not JSON: {e}"))?;
    (v["format"].as_str() == Some(FORMAT) && v["packages"].is_array()).then_some(()).ok_or_else(|| format!("not a {FORMAT} list"))
}

/// Tests that set the directory's environment variables take turns.
#[cfg(test)]
pub(crate) fn tests_env_lock() -> parking_lot::MutexGuard<'static, ()> {
    static ENV: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    ENV.lock()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::signature::KeyPair;

    pub(crate) fn keypair() -> ring::signature::Ed25519KeyPair {
        let rng = ring::rand::SystemRandom::new();
        let doc = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        ring::signature::Ed25519KeyPair::from_pkcs8(doc.as_ref()).unwrap()
    }

    /// A signed plugin zip `<slug>/plugin.json` (+ plugin.js), signed with `key`.
    pub(crate) fn signed_zip(slug: &str, version: &str, key: &ring::signature::Ed25519KeyPair) -> Vec<u8> {
        let dir = std::env::temp_dir().join(format!("rp-dir-test-{}", crate::util::random_token(8)));
        let p = dir.join(slug);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("plugin.json"), format!(r#"{{"name":"Test {slug}","version":"{version}","runtime":"js","entry":"plugin.js","permissions":[]}}"#)).unwrap();
        std::fs::write(p.join("plugin.js"), "const wp = require('rustpress')();\nwp.run();").unwrap();
        crate::plugins::signing::sign_dir(key, &p).unwrap();
        let z = crate::archive::pack(&[(slug.to_string(), p)]).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        z
    }

    pub(crate) fn package(slug: &str, data: &[u8], key: &ring::signature::Ed25519KeyPair) -> Package {
        let mut p = Package {
            kind: "plugin".into(),
            slug: slug.into(),
            download: "https://example.com/x.zip".into(),
            sha256: crate::util::sha256_hex(data),
            key: b64().encode(key.public_key().as_ref()),
            ..Default::default()
        };
        describe(&mut p, data).unwrap();
        p
    }

    /// Only a list signed by the directory key is read, and only its well-formed entries.
    #[test]
    fn list_must_be_signed_by_the_directory_key() {
        let dk = keypair();
        let pk = keypair();
        let good = package("zz-good", &signed_zip("zz-good", "1.0.0", &pk), &pk);
        let mut bad = good.clone();
        bad.slug = "../etc".into();
        let text = serde_json::to_vec(&json!({"format": FORMAT, "packages": [good, bad]})).unwrap();
        let sig = b64().encode(dk.sign(&text).as_ref());
        let key = b64().encode(dk.public_key().as_ref());
        let list = verify_index(&text, &sig, &key, false).unwrap();
        assert_eq!(list.len(), 1, "the malformed entry is dropped");
        assert_eq!(list[0].version, "1.0.0");
        assert_eq!(list[0].name, "Test zz-good");
        assert!(list[0].sandboxed());
        let mut changed = text.clone();
        *changed.last_mut().unwrap() = b' ';
        assert!(verify_index(&changed, &sig, &key, false).is_err(), "changed after signing");
        let other = b64().encode(keypair().public_key().as_ref());
        assert!(verify_index(&text, &sig, &other, false).is_err(), "another key");
    }

    /// Oversized fields drop the entry; an older list than one seen from the same address is a
    /// replay and refused.
    #[test]
    fn oversized_entries_and_replayed_lists_are_refused() {
        let pk = keypair();
        let mut big = package("zz-big", &signed_zip("zz-big", "1.0.0", &pk), &pk);
        assert!(fields_fit(&big));
        big.author = "x".repeat(201);
        assert!(!well_formed(&big, false));
        big.author.clear();
        big.requires = (0..51).map(|i| format!("p{i}")).collect();
        assert!(!well_formed(&big, false));
        // A newline in a name can't fake another line in lists or approvals.
        assert_eq!(one_line("Foo\nBy RustPress · official\r\n\tx"), "Foo By RustPress · official x");
        let url = format!("https://replay.test/{}/index.json", crate::util::random_token(8));
        let list = |at: &str| serde_json::to_vec(&json!({"format": FORMAT, "generated": at, "packages": []})).unwrap();
        not_older(&url, &list("2026-12-02T00:00:00+00:00")).unwrap();
        not_older(&url, &list("2026-12-02T00:00:00+00:00")).unwrap();
        assert!(not_older(&url, &list("2026-12-01T00:00:00+00:00")).is_err());
        not_older(&url, &list("2026-12-03T00:00:00+00:00")).unwrap();
    }

    /// A package must be signed by its listed publisher and named for its slug.
    #[test]
    fn package_must_match_its_publisher_and_slug() {
        let pk = keypair();
        let data = signed_zip("zz-pkg", "1.2.0", &pk);
        let p = package("zz-pkg", &data, &pk);
        assert!(check_package(&p, &data).is_ok());
        let mut wrong_key = p.clone();
        wrong_key.key = b64().encode(keypair().public_key().as_ref());
        assert!(check_package(&wrong_key, &data).unwrap_err().contains("not by its listed publisher key"));
        let mut wrong_slug = p.clone();
        wrong_slug.slug = "zz-other".into();
        assert!(check_package(&wrong_slug, &data).unwrap_err().contains("one folder named"));
        // Unsigned: refused.
        let dir = std::env::temp_dir().join(format!("rp-dir-test-{}", crate::util::random_token(8)));
        let d = dir.join("zz-pkg");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugin.json"), r#"{"name":"x","version":"1","runtime":"js","entry":"plugin.js"}"#).unwrap();
        std::fs::write(d.join("plugin.js"), "").unwrap();
        let unsigned = crate::archive::pack(&[("zz-pkg".into(), d)]).unwrap();
        assert!(check_package(&p, &unsigned).unwrap_err().contains("isn't signed"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The installed state: only a package pinned to the listed key counts as ours (an update
    /// is offered only then); another plugin with the same folder name is left alone.
    #[test]
    fn state_follows_the_pinned_publisher_key() {
        let app = crate::testsite::site("directory-state");
        let pk = keypair();
        let data = signed_zip("zz-dirstate", "1.0.0", &pk);
        let mut p = package("zz-dirstate", &data, &pk);
        assert_eq!(state(&app, &p), State::NotInstalled);
        app.plugins.install_upload(&app, "zz-dirstate.zip", &data, false).unwrap();
        assert_eq!(state(&app, &p), State::Installed("1.0.0".into()));
        p.version = "1.1.0".into();
        assert_eq!(state(&app, &p), State::Update("1.0.0".into()));
        p.key = b64().encode(keypair().public_key().as_ref());
        assert_eq!(state(&app, &p), State::Other, "another publisher's package of that name");
    }

    /// An installed package with a newer listed version gets a note on its own screen: Update
    /// now when the owner may and changed nothing; for other accounts only the note.
    #[test]
    fn installed_updates_show_where_the_package_is() {
        let app = crate::testsite::site("directory-update-note");
        let pk = keypair();
        let data = signed_zip("zz-upnote", "1.0.0", &pk);
        let mut p = package("zz-upnote", &data, &pk);
        app.plugins.install_upload(&app, "zz-upnote.zip", &data, false).unwrap();
        p.version = "1.1.0".into();
        let found = with_installed(&app, || updates_in(&app, std::slice::from_ref(&p)));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, "1.0.0");
        let note = |uid: i64| {
            let mut h = std::collections::HashMap::new();
            h.insert("host".to_string(), "localhost".to_string());
            let req = crate::http::Req::new("GET", "/rp-admin/plugins.php", h, vec![], "127.0.0.1");
            crate::app::set_ctx(crate::app::RequestCtx { user_id: uid, ..Default::default() });
            let s = crate::admin::Screen { app: &app, req: &req, uid };
            let offer = Offer { package: found[0].0.clone(), installed: found[0].1.clone(), switch: false, changed: 0 };
            let out = crate::admin::directory_screen::update_note(&s, &offer);
            crate::app::set_ctx(crate::app::RequestCtx::default());
            out
        };
        let admin = note(1);
        assert!(admin.contains("Version 1.1.0 is available") && admin.contains("Update now") && admin.contains("value=\"zz-upnote\""), "{admin}");
        let editor = app.insert_user("zz-upnote-ed", "zz-upnote-ed@example.com", "x", "editor", "Ed").unwrap();
        let other = note(editor);
        assert!(other.contains("Version 1.1.0 is available") && !other.contains("<form"), "{other}");
    }

    /// A copy uploaded or built here (no key) with the listing's name and author may be replaced by
    /// the publisher's, on the owner's choice: never shown as its update, refused for another
    /// package with the same folder name, another publisher's signed copy, an older listing or a
    /// listing that changed since the owner saw it. After the switch it is the publisher's: active,
    /// pinned, its files the base for later merges.
    #[test]
    fn unsigned_copies_may_switch_to_the_publisher() {
        let app = crate::testsite::site("directory-switch");
        let pk = keypair();
        let built = |name: &str, author: &str| {
            let dir = std::env::temp_dir().join(format!("rp-dir-test-{}", crate::util::random_token(8)));
            let d = dir.join("zz-switch");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("plugin.json"), format!(r#"{{"name":"{name}","author":"{author}","version":"1.0.0","runtime":"js","entry":"plugin.js","permissions":[]}}"#)).unwrap();
            std::fs::write(d.join("plugin.js"), "const wp = require('rustpress')();\nwp.run();").unwrap();
            let z = crate::archive::pack(&[("zz-switch".into(), d)]).unwrap();
            let _ = std::fs::remove_dir_all(dir);
            z
        };
        let data = signed_zip("zz-switch", "1.1.0", &pk);
        let mut p = package("zz-switch", &data, &pk);
        p.author = "Ann".into();
        // Another plugin that only shares the folder name: no offer, no switch.
        app.plugins.install_upload(&app, "zz-switch.zip", &built("Mine", "Bob"), false).unwrap();
        assert_eq!(state(&app, &p), State::Other);
        assert!(switchable(&app, &p).unwrap_err().contains("different plugin"));
        assert!(offers_in(&app, std::slice::from_ref(&p)).is_empty());
        // The same package, uploaded: offered as a replacement, not as its update.
        app.plugins.install_upload(&app, "zz-switch.zip", &built(&p.name, "Ann"), true).unwrap();
        app.plugins.activate(&app, "zz-switch").unwrap();
        assert_eq!(switchable(&app, &p).unwrap(), "1.0.0");
        let o = offers_in(&app, std::slice::from_ref(&p));
        assert!(o.len() == 1 && o[0].switch, "{o:?}");
        let mut older = p.clone();
        older.version = "0.9.0".into();
        assert!(switchable(&app, &older).unwrap_err().contains("newer than the directory's"));
        let mut theirs = p.clone();
        theirs.key = b64().encode(keypair().public_key().as_ref());
        // Through switch_to, from a directory (a custom one: local addresses allowed).
        let mut files = std::collections::HashMap::new();
        files.insert("/sw.zip".to_string(), data.clone());
        let base = serve(files);
        p.download = format!("{base}/sw.zip");
        let _guard = super::tests_env_lock();
        std::env::set_var("RP_DIRECTORY_URL", format!("{base}/index.json"));
        let seen = p.key.clone();
        assert!(switch_to(&app, &p, &seen, "1.0.9").unwrap_err().contains("changed since"));
        assert!(switch_to(&app, &p, &theirs.key, "1.1.0").unwrap_err().contains("changed since"));
        let done = switch_to(&app, &p, &seen, "1.1.0");
        std::env::remove_var("RP_DIRECTORY_URL");
        assert!(done.as_ref().is_ok_and(|m| m.contains("updated")), "{done:?}");
        assert_eq!(state(&app, &p), State::Installed("1.1.0".into()));
        assert!(app.plugins.is_active("zz-switch"), "still active");
        assert_eq!(crate::plugins::signing::pinned(&app, &pin_name("plugin", "zz-switch")).as_deref(), Some(p.key.as_str()));
        assert_eq!(crate::directory_custom::changed_count(&app, "plugin", "zz-switch"), 0, "its files are the base for merges");
        // Pinned now: another publisher's copy is never switched in.
        assert!(switchable(&app, &theirs).unwrap_err().contains("another publisher"));
    }

    /// Icons and screenshots of any size or type become listing-sized WebP; an SVG is drawn, never
    /// passed on.
    #[test]
    fn listing_pictures_are_normalised() {
        let png = |w: u32, h: u32| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 90, 255]))).write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        let icon = listing_image(&png(900, 600), "png", 256, true).unwrap();
        let img = image::load_from_memory(&icon).unwrap();
        assert!(is_webp(&icon) && img.width() == 256 && img.height() == 256);
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><script>alert(1)</script><circle cx="12" cy="12" r="10" fill="red"/></svg>"#;
        let icon = listing_image(svg, "svg", 256, true).unwrap();
        assert!(is_webp(&icon) && !icon.windows(6).any(|w| w == b"script"));
        let shot = listing_image(&png(2400, 1800), "png", 1200, false).unwrap();
        let img = image::load_from_memory(&shot).unwrap();
        assert!(is_webp(&shot) && img.width() == 1200 && img.height() == 900);
        assert!(listing_image(b"<svg onload=alert(1)>", "png", 256, true).is_none());
        let g = GalleryShot { file: "screenshots/2.png".into(), path: format!("assets/{}.webp", "a".repeat(64)) };
        assert!(asset_ok(&g.path, g.sha256(), ".webp"));
        assert!(!asset_ok(&format!("assets/{}.svg", "a".repeat(64)), &"a".repeat(64), ".webp"));
    }

    /// Serve `files` (path -> bytes) over HTTP on 127.0.0.1 until the test ends.
    pub(crate) fn serve(files: std::collections::HashMap<String, Vec<u8>>) -> String {
        use std::io::{BufRead, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let mut r = std::io::BufReader::new(c.try_clone().unwrap());
                let mut line = String::new();
                let _ = r.read_line(&mut line);
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                        break;
                    }
                }
                let mut c = c;
                match files.get(&path) {
                    Some(b) => {
                        let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
                        let _ = c.write_all(b);
                    }
                    None => {
                        let _ = c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                }
            }
        });
        base
    }

    /// Browse, install, update and a refused tampered package, against a local directory.
    #[test]
    fn install_and_update_from_a_directory() {
        let app = crate::testsite::site("directory-e2e");
        let dk = keypair();
        let pk = keypair();
        let v1 = signed_zip("zz-dirdemo", "1.0.0", &pk);
        let v2 = signed_zip("zz-dirdemo", "1.1.0", &pk);
        let evil = signed_zip("zz-dirdemo", "1.2.0", &keypair());
        let list = |base: &str, entries: &[(&str, &Vec<u8>, &str)]| {
            let pkgs: Vec<Package> = entries
                .iter()
                .map(|(v, data, file)| {
                    let mut p = package("zz-dirdemo", data, &pk);
                    p.version = v.to_string();
                    p.download = format!("{base}/{file}");
                    p
                })
                .collect();
            let text = serde_json::to_vec(&json!({"format": FORMAT, "packages": pkgs})).unwrap();
            let sig = b64().encode(dk.sign(&text).as_ref());
            (text, sig)
        };
        // The server's address is needed in the list, so serve twice: v1, then v2 and evil.
        let mut files = std::collections::HashMap::new();
        files.insert("/v1.zip".to_string(), v1.clone());
        files.insert("/v2.zip".to_string(), v2.clone());
        files.insert("/evil.zip".to_string(), evil.clone());
        let probe = serve(files.clone());
        let (text, sig) = list(&probe, &[("1.0.0", &v1, "v1.zip")]);
        let mut first = files.clone();
        first.insert("/index.json".into(), text);
        first.insert("/index.json.sig".into(), sig.into_bytes());
        let base = serve(first);
        let (text, sig) = list(&base, &[("1.0.0", &v1, "v1.zip")]);
        let mut f1 = files.clone();
        f1.insert("/index.json".into(), text);
        f1.insert("/index.json.sig".into(), sig.into_bytes());
        let base1 = serve(f1);
        let _guard = env_lock();
        std::env::set_var("RP_DIRECTORY_URL", format!("{base1}/index.json"));
        std::env::set_var("RP_DIRECTORY_KEY", b64().encode(dk.public_key().as_ref()));
        // The list's own download addresses point at base (same files).
        let found = search("plugin", "dirdemo").unwrap();
        assert_eq!(found.len(), 1);
        let msg = install(&app, "plugin", "zz-dirdemo", false).unwrap();
        assert!(msg.contains("installed"), "{msg}");
        assert_eq!(state(&app, &found[0]), State::Installed("1.0.0".into()));
        assert!(updates(&app).is_empty());
        assert!(install(&app, "plugin", "zz-dirdemo", false).unwrap_err().contains("up to date"));
        // Updates keep an active plugin active (suspended while its files change, then reloaded).
        app.plugins.activate(&app, "zz-dirdemo").unwrap();
        // A new version in the list: offered as an update, installed over the old one.
        let (text, sig) = list(&base, &[("1.1.0", &v2, "v2.zip")]);
        let mut f2 = files.clone();
        f2.insert("/index.json".into(), text);
        f2.insert("/index.json.sig".into(), sig.into_bytes());
        let base2 = serve(f2);
        std::env::set_var("RP_DIRECTORY_URL", format!("{base2}/index.json"));
        packages(true).unwrap();
        let up = updates(&app);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].1, "1.0.0");
        assert!(install(&app, "plugin", "zz-dirdemo", false).unwrap().contains("updated"));
        assert_eq!(app.plugins.discover(&app).into_iter().find(|p| p.slug == "zz-dirdemo").unwrap().manifest.version, "1.1.0");
        assert!(app.plugins.is_active("zz-dirdemo"), "still active after the update");
        // A list naming a package signed by someone else: refused, the installed one stays.
        let mut bad = package("zz-dirdemo", &v2, &pk);
        bad.version = "1.2.0".into();
        bad.sha256 = crate::util::sha256_hex(&evil);
        bad.download = format!("{base}/evil.zip");
        let text = serde_json::to_vec(&json!({"format": FORMAT, "packages": [bad]})).unwrap();
        let sig = b64().encode(dk.sign(&text).as_ref());
        let mut f3 = files.clone();
        f3.insert("/index.json".into(), text);
        f3.insert("/index.json.sig".into(), sig.into_bytes());
        let base3 = serve(f3);
        std::env::set_var("RP_DIRECTORY_URL", format!("{base3}/index.json"));
        packages(true).unwrap();
        let err = install(&app, "plugin", "zz-dirdemo", false).unwrap_err();
        assert!(err.contains("not by its listed publisher key"), "{err}");
        assert_eq!(app.plugins.discover(&app).into_iter().find(|p| p.slug == "zz-dirdemo").unwrap().manifest.version, "1.1.0");
        std::env::remove_var("RP_DIRECTORY_URL");
        std::env::remove_var("RP_DIRECTORY_KEY");
    }

    use super::tests_env_lock as env_lock;

    /// A list signed with a keygen key verifies with its public key; only lists are signed.
    #[test]
    fn sign_index_round_trips() {
        let dir = std::env::temp_dir().join(format!("rp-dir-test-{}", crate::util::random_token(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let key_file = dir.join("k.pk8");
        crate::plugins::signing::keygen(&key_file).unwrap();
        let index = dir.join("index.json");
        std::fs::write(&index, serde_json::to_vec(&json!({"format": FORMAT, "packages": []})).unwrap()).unwrap();
        let sig_file = sign_index(&key_file, &index).unwrap();
        let pubkey = b64().encode(crate::plugins::signing::load_key(&key_file).unwrap().public_key().as_ref());
        assert!(verify_index(&std::fs::read(&index).unwrap(), &std::fs::read_to_string(sig_file).unwrap(), &pubkey, false).unwrap().is_empty());
        std::fs::write(&index, "{}").unwrap();
        assert!(sign_index(&key_file, &index).is_err(), "only a list is signed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The history keeps one total per day: a missed day counts nothing, the same day is
    /// replaced, a month is kept; trends read from it.
    #[test]
    fn download_history() {
        let day = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
        let mut h = Vec::new();
        record_downloads(&mut h, "", day("2026-12-01"), 100);
        assert_eq!(h, vec![100]);
        record_downloads(&mut h, "2026-12-01", day("2026-12-01"), 104);
        assert_eq!(h, vec![104], "same day: replaced");
        record_downloads(&mut h, "2026-12-01", day("2026-12-04"), 130);
        assert_eq!(h, vec![104, 104, 104, 130], "two missed days");
        record_downloads(&mut h, "2026-12-04", day("2026-12-03"), 140);
        assert_eq!(h, vec![140], "a clock gone back starts again");
        for i in 1..=40 {
            record_downloads(&mut h, &(day("2026-12-01") + chrono::Days::new(i - 1)).format("%Y-%m-%d").to_string(), day("2026-12-01") + chrono::Days::new(i), 140 + i * 10);
        }
        assert_eq!(h.len(), HISTORY_DAYS);
        let p = Package { downloads_history: h, ..Default::default() };
        assert_eq!(p.downloads_in(7), Some(70));
        assert_eq!(p.downloads_in(30), Some(300));
        assert_eq!(p.downloads_in(31), None, "not that far back");
        assert_eq!(p.daily_downloads(7), vec![10; 7]);
        assert!(Package::default().daily_downloads(7).is_empty() && Package::default().downloads_in(7).is_none());
    }

    /// An unchanged release isn't downloaded again (each download counts on GitHub).
    #[test]
    fn unchanged_release_is_not_downloaded() {
        let sha = "ab".repeat(32);
        let o = Package { version: "1.2.0".into(), download: "https://github.com/a/s/releases/download/v1.2.0/s.zip".into(), sha256: sha.clone(), ..Default::default() };
        let digest = format!("sha256:{sha}");
        assert!(same_file(&o, "v1.2.0", &o.download, Some(&digest)));
        assert!(!same_file(&o, "v1.2.0", &o.download, None), "no digest: download");
        assert!(!same_file(&o, "v1.2.0", &o.download, Some(&format!("sha256:{}", "cd".repeat(32)))), "re-uploaded");
        assert!(!same_file(&o, "v1.3.0", &o.download, Some(&digest)), "new version");
        assert!(!same_file(&o, "v1.2.0", "https://github.com/a/s/releases/download/v1.2.0/other.zip", Some(&digest)));
        assert!(!same_file(&Package::default(), "", "", Some("sha256:")), "nothing listed yet");
        // Reused only when its listing files are where the build writes them.
        let d = std::env::temp_dir().join(format!("rp-files-present-{}", std::process::id()));
        std::fs::create_dir_all(d.join("assets")).unwrap();
        let o = Package { readme: "assets/r.md".into(), gallery: vec![GalleryShot { file: "screenshot.png".into(), path: "assets/s.webp".into() }], ..o };
        assert!(files_present(&o, None), "no assets folder: nothing to lose");
        assert!(!files_present(&o, Some(&d)));
        std::fs::write(d.join("assets/r.md"), "x").unwrap();
        std::fs::write(d.join("assets/s.webp"), "x").unwrap();
        assert!(files_present(&o, Some(&d)));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Browse orders: trust first by default, then downloads all-time, this week, newest.
    #[test]
    fn sorts() {
        let p = |name: &str, trust: &str, total: u64, week_ago: u64, released: &str| Package {
            name: name.into(),
            trust: trust.into(),
            downloads: total,
            downloads_history: [vec![week_ago; 7], vec![total]].concat(),
            released: released.into(),
            ..Default::default()
        };
        let mut l = vec![
            p("Alpha", "community", 900, 100, "2026-01-01T00:00:00Z"),
            p("Beta", "reviewed", 50, 40, "2026-12-01T00:00:00Z"),
            p("Gamma", "community", 300, 0, "2026-06-01T00:00:00Z"),
            p("Delta", "official", 10, 10, "2025-01-01T00:00:00Z"),
        ];
        let names = |l: &[Package]| l.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(" ");
        sort_packages(&mut l, "recommended");
        assert_eq!(names(&l), "Delta Beta Alpha Gamma");
        sort_packages(&mut l, "popular");
        assert_eq!(names(&l), "Alpha Gamma Beta Delta");
        sort_packages(&mut l, "trending");
        assert_eq!(names(&l), "Alpha Gamma Beta Delta", "800, 300, 10, 0 this week");
        sort_packages(&mut l, "latest");
        assert_eq!(names(&l), "Beta Gamma Alpha Delta");
        sort_packages(&mut l, "nonsense");
        assert_eq!(names(&l), "Delta Beta Alpha Gamma", "unknown: recommended");
    }

    /// A withdrawn entry stays in the list marked (sites must hear), with a known reason and a
    /// one-line note; one never listed is left out. Withdrawn packages aren't offered or installed.
    #[test]
    fn withdrawn_entries() {
        let listed = Package { kind: "plugin".into(), slug: "evil".into(), name: "Evil".into(), version: "1.0.0".into(), ..Default::default() };
        let e = |reason: &str| Entry { kind: "plugin".into(), slug: "evil".into(), withdrawn: reason.into(), withdrawn_note: "Sends\nadmin passwords out.".into(), ..Default::default() };
        let p = withdraw(Some(listed.clone()), &e("malicious")).unwrap();
        assert_eq!((p.withdrawn.as_str(), p.withdrawn_note.as_str(), p.version.as_str()), ("malicious", "Sends admin passwords out.", "1.0.0"));
        assert_eq!(withdraw(Some(listed.clone()), &e("whatever")).unwrap().withdrawn, "policy", "unknown reason");
        assert!(withdraw(None, &e("malicious")).is_none(), "never listed");
        assert_eq!(p.requires_rustpress, WITHDRAW_SINCE, "older sites won't install it");
        assert_eq!(withdraw(Some(Package { requires_rustpress: "9.0.0".into(), ..listed.clone() }), &e("policy")).unwrap().requires_rustpress, "9.0.0", "a higher need stays");
        // A withdrawn listing is never reused as it is (lifting it checks the release again).
        let sha = "ab".repeat(32);
        let w = Package { download: "https://x/evil.zip".into(), sha256: sha.clone(), built_with: VERSION.into(), ..p.clone() };
        assert!(!reusable(&w, "1.0.0", &w.download, Some(&format!("sha256:{sha}")), None), "withdrawn");
        let lifted = Package { withdrawn: String::new(), ..w.clone() };
        assert!(reusable(&lifted, "1.0.0", &w.download, Some(&format!("sha256:{sha}")), None));
        assert!(!reusable(&Package { built_with: "0.0.1".into(), ..lifted }, "1.0.0", &w.download, Some(&format!("sha256:{sha}")), None), "an older build");
        assert!(fields_fit(&p));
        assert!(!fields_fit(&Package { withdrawn_note: "x".repeat(600), ..p.clone() }));
        let app = crate::testsite::site("dir-withdrawn-install");
        assert!(install_with(&app, &p, false, false).unwrap_err().contains("withdrew"));
    }

    /// A malicious package installed here is turned off once and the admins told once; turning
    /// it back on is then the admin's choice. Admin pages warn while it is installed.
    #[test]
    fn malicious_package_is_turned_off_once() {
        let app = crate::testsite::site("dir-withdrawn-act");
        let d = app.cfg.plugins_dir().join("zz-evil");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugin.json"), r#"{"name":"Evil","version":"1.0.0","runtime":"js","entry":"plugin.js","permissions":[]}"#).unwrap();
        std::fs::write(d.join("plugin.js"), "const wp = require('rustpress')();\nwp.run();").unwrap();
        app.plugins.rediscover();
        app.plugins.activate(&app, "zz-evil").unwrap();
        assert!(app.plugins.is_active("zz-evil"));
        let p = Package {
            kind: "plugin".into(),
            slug: "zz-evil".into(),
            name: "Evil".into(),
            version: "1.0.0".into(),
            withdrawn: "malicious".into(),
            withdrawn_note: "Steals logins.".into(),
            ..Default::default()
        };
        let listed = vec!["plugin:zz-evil:malicious".to_string()];
        let mut st = json!({});
        act_on(&app, std::slice::from_ref(&p), &listed, &mut st);
        assert!(!app.plugins.is_active("zz-evil"), "turned off");
        assert_eq!(st["withdrawn_told"], json!(["plugin:zz-evil:malicious"]));
        app.update_option_json(STATE_OPTION, &st);
        let n = withdrawn_notice(&app);
        assert_eq!(n.len(), 1);
        assert_eq!((n[0].1.as_str(), n[0].2.as_str(), n[0].3.as_str()), ("Evil", "malicious", "Steals logins."));
        // The admin turns it back on: the next check leaves it alone.
        app.plugins.activate(&app, "zz-evil").unwrap();
        act_on(&app, std::slice::from_ref(&p), &listed, &mut st);
        assert!(app.plugins.is_active("zz-evil"), "the admin's choice stands");
        // Other reasons only warn.
        let q = Package { withdrawn: "abandoned".into(), ..p.clone() };
        act_on(&app, &[q.clone()], &["plugin:zz-evil:abandoned".to_string()], &mut st);
        assert!(app.plugins.is_active("zz-evil"));
        // Lifted, then withdrawn again: acted on again.
        act_on(&app, &[], &[], &mut st);
        assert_eq!(st["withdrawn_told"], json!([]), "lifted: forgotten");
        act_on(&app, std::slice::from_ref(&p), &listed, &mut st);
        assert!(!app.plugins.is_active("zz-evil"), "a new withdrawal turns it off again");
        // On in the settings but not running (it failed to load): still turned off.
        app.update_option_json("active_plugins", &json!(["zz-evil"]));
        act_on(&app, &[], &[], &mut st);
        act_on(&app, std::slice::from_ref(&p), &listed, &mut st);
        assert!(!crate::plugins::active_slugs(&app).contains(&"zz-evil".to_string()));
        app.plugins.activate(&app, "zz-evil").unwrap();
        // Removed: no more warning.
        app.plugins.deactivate(&app, "zz-evil");
        std::fs::remove_dir_all(&d).unwrap();
        app.update_option_json(STATE_OPTION, &st);
        assert!(withdrawn_notice(&app).is_empty());
    }
}
