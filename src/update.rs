//! Self-update: `rp update` and Dashboard › Updates.
//!
//! The latest GitHub release is checked, the download for this platform is verified against the
//! release's SHA256SUMS.txt, a test run makes sure it starts on this system, and the program file
//! is swapped in place. Running servers then hand their listening socket over to the new version
//! (`server::handover`): no request is refused or dropped.

use crate::app::{App, VERSION};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const REPO: &str = "Witsberry/RustPress";
/// The Ed25519 key releases are signed with (`SHA256SUMS.txt.sig` signs `SHA256SUMS.txt`). Only
/// a release signed by its private key, kept outside the repository, can be installed.
const SIGNING_KEY: &str = "8c05/Aw4CL+me/43nNtUT81r5vn4bZKnVhdZzab8nYc=";
/// Where the last check is cached (for the admin badge).
const OPTION: &str = "rp_update";

pub fn repo() -> String {
    crate::config::env("RP_UPDATE_REPO", "RP_UPDATE_REPO").unwrap_or_else(|| REPO.to_string())
}

/// The release file name part for this system, e.g. `linux-x64`.
pub fn platform() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "aarch64") => "macos-arm64",
        ("macos", "x86_64") => "macos-x64",
        ("windows", "x86_64") => "windows-x64",
        _ => return None,
    })
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub url: String,
    asset: Option<(String, String)>,
    sums: Option<String>,
    sig: Option<String>,
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(secs)).user_agent(&format!("rustpress/{VERSION}")).build()
}

/// The newest published release.
pub fn latest() -> Result<Release, String> {
    let v: Value = agent(15)
        .get(&format!("{}/repos/{}/releases/latest", crate::config::env("RP_UPDATE_API", "RP_UPDATE_API").unwrap_or_else(|| "https://api.github.com".into()).trim_end_matches('/'), repo()))
        .call()
        .map_err(|e| format!("Could not reach GitHub to check for updates: {e}"))?
        .into_json()
        .map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().ok_or("The latest release has no version tag.")?;
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let find = |pred: &dyn Fn(&str) -> bool| assets.iter().find(|a| pred(a["name"].as_str().unwrap_or(""))).map(|a| (a["name"].as_str().unwrap_or("").to_string(), a["browser_download_url"].as_str().unwrap_or("").to_string()));
    let asset = platform().and_then(|p| find(&|n: &str| n.contains(&format!("-{p}.")) && (n.ends_with(".tar.gz") || n.ends_with(".zip"))));
    let sums = find(&|n: &str| n == "SHA256SUMS.txt").map(|(_, u)| u);
    let sig = find(&|n: &str| n == "SHA256SUMS.txt.sig").map(|(_, u)| u);
    Ok(Release { version: tag.trim_start_matches('v').to_string(), url: v["html_url"].as_str().unwrap_or("").to_string(), asset, sums, sig })
}

fn parse(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect()
}

/// Whether `candidate` is a newer version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse(candidate) > parse(current)
}

/// Check, cache the result for the admin, and return it.
pub fn check(app: &App) -> Result<Release, String> {
    let r = latest()?;
    if app.is_installed() {
        let known = app.opt_json(OPTION)["version"].as_str().map(String::from);
        app.update_option_json(OPTION, &json!({"checked": chrono::Utc::now().timestamp(), "version": r.version, "url": r.url}));
        // Tell administrators once per new version.
        if is_newer(&r.version, VERSION) && known.as_deref() != Some(r.version.as_str()) {
            crate::notify::push_admins(app, "update", &format!("RustPress {} is available", r.version), &format!("You have {VERSION}. Update from Dashboard › Updates; running sites switch over without downtime."), &app.admin_url("update-core.php"), "core-update");
        }
    }
    Ok(r)
}

/// The cached newer version, if the last check found one.
pub fn available(app: &App) -> Option<(String, String)> {
    let v = app.opt_json(OPTION);
    let ver = v["version"].as_str()?;
    is_newer(ver, VERSION).then(|| (ver.to_string(), v["url"].as_str().unwrap_or("").to_string()))
}

/// Check twice a day in the background (from the cron thread).
pub fn background_check(app: &App) {
    if !app.cfg.check_updates {
        return;
    }
    let last = app.opt_json(OPTION)["checked"].as_i64().unwrap_or(0);
    if chrono::Utc::now().timestamp() - last > 12 * 3600 {
        if let Err(e) = check(app) {
            // Remember the attempt so an offline server doesn't retry every 30 seconds.
            let mut v = app.opt_json(OPTION);
            if !v.is_object() {
                v = json!({});
            }
            v["checked"] = json!(chrono::Utc::now().timestamp());
            app.update_option_json(OPTION, &v);
            if app.cfg.debug {
                app.log(&format!("update check: {e}"));
            }
        }
    }
}

/// Download the release for this platform, verify it and return the program's bytes.
fn download(r: &Release) -> Result<Vec<u8>, String> {
    let (name, url) = r.asset.clone().ok_or_else(|| format!("Release {} has no download for this system ({}-{}).", r.version, std::env::consts::OS, std::env::consts::ARCH))?;
    // The signed checksums name each file with its version; it must be the advertised one, so an
    // older signed build can't be passed off as a newer release.
    if !name.starts_with(&format!("rustpress-{}-", r.version)) {
        return Err(format!("The download “{name}” doesn't belong to release {}; refusing it.", r.version));
    }
    let sums_url = r.sums.clone().ok_or("The release has no SHA256SUMS.txt; refusing to install an unverified download.")?;
    let ag = agent(300);
    let sums = ag.get(&sums_url).call().map_err(|e| format!("Could not download the checksums: {e}"))?.into_string().map_err(|e| e.to_string())?;
    // The checksums must be signed by the release key; otherwise nothing is installed.
    let sig_url = r.sig.clone().ok_or("The release isn't signed (no SHA256SUMS.txt.sig); refusing to install it.")?;
    let mut sig = Vec::new();
    ag.get(&sig_url).call().map_err(|e| format!("Could not download the signature: {e}"))?.into_reader().take(4096).read_to_end(&mut sig).map_err(|e| e.to_string())?;
    verify_signature(sums.as_bytes(), &sig)?;
    let expected = sums
        .lines()
        .find_map(|l| {
            let mut p = l.split_whitespace();
            let (h, n) = (p.next()?, p.next()?);
            (n.trim_start_matches('*') == name).then(|| h.to_ascii_lowercase())
        })
        .ok_or("The checksums file doesn't list this download.")?;
    let mut data = Vec::new();
    ag.get(&url).call().map_err(|e| format!("Could not download {name}: {e}"))?.into_reader().take(300 << 20).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if crate::util::sha256_hex(&data) != expected {
        return Err("The download failed its checksum and was discarded.".into());
    }
    let bin = if cfg!(windows) { "rp.exe" } else { "rp" };
    if name.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(&data)).map_err(|e| e.to_string())?;
        let entry = z.file_names().find(|n| n.rsplit('/').next() == Some(bin)).map(String::from).ok_or("The download has no program in it.")?;
        let mut out = Vec::new();
        z.by_name(&entry).map_err(|e| e.to_string())?.read_to_end(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    } else {
        let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::Cursor::new(&data)));
        for e in ar.entries().map_err(|e| e.to_string())? {
            let mut e = e.map_err(|e| e.to_string())?;
            let is_bin = e.path().ok().and_then(|p| p.file_name().map(|f| f == bin)).unwrap_or(false);
            if is_bin {
                let mut out = Vec::new();
                e.read_to_end(&mut out).map_err(|e| e.to_string())?;
                return Ok(out);
            }
        }
        Err("The download has no program in it.".into())
    }
}

/// Check an Ed25519 signature made by the release key.
fn verify_signature(message: &[u8], sig: &[u8]) -> Result<(), String> {
    use base64::Engine;
    let key = base64::engine::general_purpose::STANDARD.decode(SIGNING_KEY).map_err(|e| e.to_string())?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(message, sig).map_err(|_| "The release's signature doesn't match the RustPress release key; refusing to install it.".to_string())
}

/// This program's path (Linux adds " (deleted)" once the file has been replaced).
pub fn current_exe() -> PathBuf {
    let p = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("rp"));
    match p.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(s) => PathBuf::from(s),
        None => p,
    }
}

/// Put the new program in place of the current one. Returns the path.
fn replace(bytes: &[u8], version: &str) -> Result<PathBuf, String> {
    let exe = current_exe();
    let dir = exe.parent().ok_or("Can't tell where this program is installed.")?;
    let tmp = dir.join(format!(".rp-update-{}{}", std::process::id(), if cfg!(windows) { ".exe" } else { "" }));
    let denied = |e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            format!("No permission to replace {}. Run the update as the owner of that file (for example `sudo rp update`).", exe.display())
        } else {
            format!("Could not write the update next to {}: {e}", exe.display())
        }
    };
    std::fs::write(&tmp, bytes).map_err(denied)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    // Make sure it runs here (right architecture, not corrupted) before switching.
    let ok = std::process::Command::new(&tmp).arg("version").output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim() == format!("{} {version}", crate::app::PRODUCT)).unwrap_or(false);
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("The downloaded RustPress {version} didn't start on this system; nothing was changed."));
    }
    // Keep the current version next to it, to go back if needed.
    let _ = std::fs::copy(&exe, dir.join(if cfg!(windows) { "rp.previous.exe" } else { "rp.previous" }));
    if cfg!(windows) {
        // Windows can't overwrite a running program, but it can rename it.
        let old = exe.with_extension("old.exe");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&exe, &old).map_err(denied)?;
    }
    std::fs::rename(&tmp, &exe).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        denied(e)
    })?;
    Ok(exe)
}

/// Download, verify and install a newer release. Returns the installed version, or None when
/// already up to date.
pub fn install_latest(app: Option<&App>) -> Result<Option<String>, String> {
    let r = match app {
        Some(a) => check(a)?,
        None => latest()?,
    };
    if !is_newer(&r.version, VERSION) {
        return Ok(None);
    }
    let bytes = download(&r)?;
    replace(&bytes, &r.version)?;
    // FastCGI processes of this site finish their requests and start again on the new program.
    if let Some(a) = app {
        crate::cgi::bump_state(a);
    }
    Ok(Some(r.version))
}

// ------------------------------------------------------------------ running servers

/// `rp serve` writes its process ID here, so `rp update` can tell it to switch.
pub fn pid_file(root: &Path) -> PathBuf {
    root.join("rp.pid")
}

/// Ask the running servers of this program (the site's pid file, and on Linux every `rp serve`
/// started from the same file) to hand over to the new version. Returns how many were told.
#[cfg(unix)]
pub fn signal_servers(root: &Path, exe: &Path) -> usize {
    let mut pids: Vec<i32> = Vec::new();
    if let Some(pid) = std::fs::read_to_string(pid_file(root)).ok().and_then(|s| s.trim().parse().ok()) {
        pids.push(pid);
    }
    if let Ok(rd) = std::fs::read_dir("/proc") {
        let exe = exe.to_string_lossy().to_string();
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
            let Ok(link) = std::fs::read_link(e.path().join("exe")) else { continue };
            let link = link.to_string_lossy().to_string();
            if link != exe && link != format!("{exe} (deleted)") {
                continue;
            }
            let cmd = std::fs::read(e.path().join("cmdline")).unwrap_or_default();
            if cmd.split(|b| *b == 0).any(|a| a == b"serve") || cmd.split(|b| *b == 0).filter(|a| !a.is_empty()).count() == 1 {
                pids.push(pid);
            }
        }
    }
    let me = std::process::id() as i32;
    pids.sort();
    pids.dedup();
    pids.into_iter().filter(|p| *p != me && unsafe { libc::kill(*p, libc::SIGUSR2) } == 0).count()
}

#[cfg(not(unix))]
pub fn signal_servers(_root: &Path, _exe: &Path) -> usize {
    0
}

/// `rp update [--check]`.
pub fn cli(root: &Path, check_only: bool) {
    let r = match latest() {
        Ok(r) => r,
        Err(e) => crate::fail(&e),
    };
    if !is_newer(&r.version, VERSION) {
        println!("RustPress {VERSION} is up to date.");
        return;
    }
    println!("RustPress {} is available (you have {VERSION}). {}", r.version, r.url);
    if check_only {
        println!("Run `rp update` to install it.");
        return;
    }
    println!("Downloading and verifying…");
    let bytes = download(&r).unwrap_or_else(|e| crate::fail(&e));
    let exe = replace(&bytes, &r.version).unwrap_or_else(|e| crate::fail(&e));
    println!("Installed RustPress {} at {}.", r.version, exe.display());
    // A site served through CGI/FastCGI: its processes start again on the new program.
    if let Ok(cfg) = crate::config::Config::load_or_create(root) {
        let state = cfg.content_path().join("cache").join("state");
        if state.parent().is_some_and(|d| d.is_dir()) {
            let _ = std::fs::write(&state, b"");
        }
    }
    if cfg!(windows) {
        println!("Restart the RustPress service to start using it.");
        return;
    }
    match signal_servers(root, &exe) {
        0 => println!("No running server found; the next `rp serve` uses the new version."),
        n => println!("Told {n} running server{} to switch over. Requests keep being answered during the switch.", if n == 1 { "" } else { "s" }),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_bad_signatures() {
        assert!(super::verify_signature(b"abc", &[0u8; 64]).is_err());
        assert!(super::verify_signature(b"abc", b"short").is_err());
    }

    #[test]
    fn accepts_a_signature_from_the_release_key() {
        // Made with: openssl pkeyutl -sign -inkey update-signing-key.pem -rawin -in sums.txt
        use base64::Engine;
        let sums = b"abc123  rustpress-0.1.1-linux-x64.tar.gz\n";
        let sig = base64::engine::general_purpose::STANDARD.decode("tqDzyyiBY37KRxMfBvTDZxhjG6lhWKC8gZEJmbzu0BtbaA//ePPSfv+rEaKC1YNmpoGqe5WslSvA+0kBxjivAA==").unwrap();
        assert!(super::verify_signature(sums, &sig).is_ok());
        let mut tampered = sums.to_vec();
        tampered[0] = b'b';
        assert!(super::verify_signature(&tampered, &sig).is_err());
    }
}
