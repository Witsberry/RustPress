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
pub(crate) const SIGNING_KEY: &str = "8c05/Aw4CL+me/43nNtUT81r5vn4bZKnVhdZzab8nYc=";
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
        // Termux: Android's loader only runs position-independent programs linked to its libc.
        ("android", "aarch64") => "android-arm64",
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
    crate::util::http_config().timeout_global(Some(Duration::from_secs(secs))).user_agent(format!("rustpress/{VERSION}")).build().new_agent()
}

/// The newest published release.
pub fn latest() -> Result<Release, String> {
    let v: Value = agent(15)
        .get(&format!("{}/repos/{}/releases/latest", crate::config::env("RP_UPDATE_API", "RP_UPDATE_API").unwrap_or_else(|| "https://api.github.com".into()).trim_end_matches('/'), repo()))
        .call()
        .map_err(|e| format!("Could not reach GitHub to check for updates: {e}"))?
        .body_mut()
        .read_json()
        .map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().ok_or("The latest release has no version tag.")?;
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let find = |pred: &dyn Fn(&str) -> bool| {
        assets.iter().find(|a| pred(a["name"].as_str().unwrap_or(""))).map(|a| (a["name"].as_str().unwrap_or("").to_string(), a["browser_download_url"].as_str().unwrap_or("").to_string()))
    };
    let asset = platform().and_then(|p| find(&|n: &str| n.contains(&format!("-{p}.")) && (n.ends_with(".tar.gz") || n.ends_with(".zip"))));
    let sums = find(&|n: &str| n == "SHA256SUMS.txt").map(|(_, u)| u);
    let sig = find(&|n: &str| n == "SHA256SUMS.txt.sig").map(|(_, u)| u);
    Ok(Release { version: tag.trim_start_matches('v').to_string(), url: v["html_url"].as_str().unwrap_or("").to_string(), asset, sums, sig })
}

/// `1.2.3-beta.2+build` as ([1, 2, 3], release?, [pre-release parts]): a release is newer than
/// its pre-releases, and pre-release parts compare as numbers when they are numbers.
fn parse(v: &str) -> (Vec<u64>, bool, Vec<(u64, String)>) {
    let v = v.trim().trim_start_matches('v');
    let v = v.split('+').next().unwrap_or("");
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (v, None),
    };
    let mut nums: Vec<u64> = core.split('.').take(3).map(|p| p.parse().unwrap_or(0)).collect();
    nums.resize(3, 0);
    let pre_parts = pre.map(|p| p.split('.').map(|x| (x.parse().unwrap_or(0), x.to_string())).collect()).unwrap_or_default();
    (nums, pre.is_none(), pre_parts)
}

/// Whether `candidate` is a newer version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse(candidate) > parse(current)
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn releases_follow_their_pre_releases() {
        use super::is_newer;
        assert!(is_newer("1.0.0", "1.0.0-beta.1"));
        assert!(!is_newer("1.0.0-beta.1", "1.0.0"));
        assert!(is_newer("1.0.0-beta.10", "1.0.0-beta.9"));
        assert!(is_newer("v1.2", "1.1.9"));
        assert!(!is_newer("1.0", "1.0.0"));
        assert!(is_newer("0.1.33", "0.1.32"));
    }
}

/// Check, cache the result for the admin, and return it.
pub fn check(app: &App) -> Result<Release, String> {
    let r = latest()?;
    if app.is_installed() {
        let known = app.opt_json(OPTION)["version"].as_str().map(String::from);
        app.update_option_json(OPTION, &json!({"checked": chrono::Utc::now().timestamp(), "version": r.version, "url": r.url}));
        // Tell administrators once per new version.
        if is_newer(&r.version, VERSION) && known.as_deref() != Some(r.version.as_str()) {
            crate::notify::push_admins(
                app,
                "update",
                &format!("RustPress {} is available", r.version),
                &format!("You have {VERSION}. Update from Dashboard › Updates; running sites switch over without downtime."),
                &app.admin_url("update-core.php"),
                "core-update",
            );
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
    if app.read_only() {
        return; // read-only mode: no background work (it all writes)
    }
    if !app.cfg.check_updates {
        return;
    }
    let last = app.opt_json(OPTION)["checked"].as_i64().unwrap_or(0);
    if chrono::Utc::now().timestamp() - last > 12 * 3600 {
        // Plugins and themes from the directory too, so their screens show new versions
        // without anyone opening the directory first.
        if crate::directory::source().is_some() {
            if let Err(e) = crate::directory::packages(true) {
                if app.cfg.debug {
                    app.log(&format!("directory update check: {e}"));
                }
            }
        }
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
    let sums = ag.get(&sums_url).call().map_err(|e| format!("Could not download the checksums: {e}"))?.body_mut().read_to_string().map_err(|e| e.to_string())?;
    // The checksums must be signed by the release key; otherwise nothing is installed.
    let sig_url = r.sig.clone().ok_or("The release isn't signed (no SHA256SUMS.txt.sig); refusing to install it.")?;
    let mut sig = Vec::new();
    ag.get(&sig_url).call().map_err(|e| format!("Could not download the signature: {e}"))?.into_body().into_reader().take(4096).read_to_end(&mut sig).map_err(|e| e.to_string())?;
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
    ag.get(&url).call().map_err(|e| format!("Could not download {name}: {e}"))?.into_body().into_reader().take(300 << 20).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if crate::util::sha256_hex(&data) != expected {
        return Err("The download failed its checksum and was discarded.".into());
    }
    let bin = if cfg!(windows) { "rp.exe" } else { "rp" };
    if name.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(&data)).map_err(|e| e.to_string())?;
        let entry = z.file_names().filter_map(|n| n.ok().map(|n| n.to_string())).find(|n| n.rsplit('/').next() == Some(bin)).map(String::from).ok_or("The download has no program in it.")?;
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
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(message, sig)
        .map_err(|_| "The release's signature doesn't match the RustPress release key; refusing to install it.".to_string())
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
    let ok = std::process::Command::new(&tmp)
        .arg("version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == format!("{} {version}", crate::app::PRODUCT))
        .unwrap_or(false);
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

/// A running `rp serve` of this program, and what keeps it running.
#[derive(Debug, Clone)]
pub struct ServerProc {
    pub pid: i32,
    pub root: Option<PathBuf>,
    /// "supervisor:<program>", "systemd:<unit>" or "".
    pub manager: String,
}

impl ServerProc {
    /// Still running a program file that has since been replaced (an older version).
    pub fn stale(&self) -> bool {
        std::fs::read_link(format!("/proc/{}/exe", self.pid)).map(|l| l.to_string_lossy().ends_with(" (deleted)")).unwrap_or(false)
    }

    pub fn label(&self) -> String {
        // Another user's server may have any folder name: no control characters on the terminal.
        let site = self.root.as_ref().map(|r| printable(&r.display().to_string())).unwrap_or_else(|| "unknown folder".into());
        match self.manager.split_once(':') {
            Some(("supervisor", n)) => format!("{site} (supervisor program {n}, pid {})", self.pid),
            Some(("systemd", u)) => format!("{site} (systemd {u}, pid {})", self.pid),
            _ => format!("{site} (pid {})", self.pid),
        }
    }

    /// The command that restarts it through whatever keeps it running.
    pub fn restart_command(&self) -> String {
        match self.manager.split_once(':') {
            Some(("supervisor", n)) => format!("sudo supervisorctl restart {n}"),
            Some(("systemd", u)) => format!("sudo systemctl restart {u}"),
            _ => format!("sudo kill -USR2 {}   (or stop it and start rp serve again)", self.pid),
        }
    }

    /// Why a switch hasn't happened yet, as the server wrote it (`rp.switch` in its folder).
    pub fn waiting_for(&self) -> Option<String> {
        // "switching now" is the last 30 seconds of a switch, not something to wait on.
        // Written by that server's user: not followed if it's a link, shown without control characters.
        let f = self.root.as_ref().map(|r| switch_file(r))?;
        if std::fs::symlink_metadata(&f).ok()?.file_type().is_symlink() {
            return None;
        }
        std::fs::read_to_string(&f).ok().map(|t| printable(t.trim()).chars().take(300).collect::<String>()).filter(|t| !t.is_empty() && t != "switching now")
    }
}

/// Text without control characters (terminal escape sequences), for printing what other
/// processes wrote.
fn printable(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

static SWITCH_WAIT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Record (or clear, with "") why this server hasn't switched to the new version yet.
pub fn set_switch_wait(root: &Path, why: &str) {
    let mut w = SWITCH_WAIT.lock().unwrap();
    if *w == why {
        return;
    }
    *w = why.to_string();
    if why.is_empty() {
        let _ = std::fs::remove_file(switch_file(root));
    } else {
        let _ = std::fs::write(switch_file(root), why);
    }
}

/// Why this server is still on the old version, if it is waiting to switch.
pub fn switch_wait() -> Option<String> {
    let w = SWITCH_WAIT.lock().unwrap().clone();
    (!w.is_empty()).then_some(w)
}

/// While a server waits to switch to a new version (agent runs, an import), it says why here.
pub fn switch_file(root: &Path) -> PathBuf {
    root.join("rp.switch")
}

#[cfg(target_os = "linux")]
fn proc_info(pid: i32) -> (Option<PathBuf>, String) {
    let cmd: Vec<String> = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default().split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).to_string()).collect();
    let env: Vec<String> = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default().split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).to_string()).collect();
    let envv = |k: &str| env.iter().find_map(|e| e.strip_prefix(&format!("{k}=")).map(String::from)).filter(|v| !v.is_empty());
    let cwd = std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
    let root = cmd
        .iter()
        .position(|a| a == "--root")
        .and_then(|i| cmd.get(i + 1))
        .map(PathBuf::from)
        .or_else(|| cmd.iter().find_map(|a| a.strip_prefix("--root=").map(PathBuf::from)))
        .or_else(|| envv("RP_ROOT").map(PathBuf::from))
        .map(|r| if r.is_relative() { cwd.clone().map(|c| c.join(&r)).unwrap_or(r) } else { r })
        .or(cwd);
    // supervisord puts the program's name in its children's environment.
    let manager = if let Some(n) = envv("SUPERVISOR_PROCESS_NAME") {
        match envv("SUPERVISOR_GROUP_NAME").filter(|g| *g != n) {
            Some(g) => format!("supervisor:{g}:{n}"),
            None => format!("supervisor:{n}"),
        }
    } else {
        // systemd: the service's cgroup (…/system.slice/name.service).
        // Only system services: a login session (user@1000.service) doesn't restart anything.
        std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
            .ok()
            .and_then(|c| c.lines().find_map(|l| l.split_once("/system.slice/").and_then(|(_, rest)| rest.split('/').next()).filter(|u| u.ends_with(".service")).map(|u| format!("systemd:{u}"))))
            .unwrap_or_default()
    };
    // Names come from another process's environment: only plain unit/program names, never
    // anything that could become an extra argument or an option.
    let ok = |n: &str| !n.is_empty() && n.len() <= 120 && !n.starts_with('-') && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:@-".contains(&b));
    let manager = match manager.split_once(':') {
        Some((kind, name)) if ok(name) => format!("{kind}:{name}"),
        _ => String::new(),
    };
    (root, manager)
}

#[cfg(not(target_os = "linux"))]
fn proc_info(_pid: i32) -> (Option<PathBuf>, String) {
    (None, String::new())
}

/// Every running `rp serve` of this program file (on Linux), plus the site's own pid file.
#[cfg(unix)]
pub fn find_servers(root: &Path, exe: &Path) -> Vec<ServerProc> {
    let mut pids: Vec<i32> = Vec::new();
    let exe = exe.to_string_lossy().to_string();
    let runs_exe = |pid: i32| {
        std::fs::read_link(format!("/proc/{pid}/exe")).map(|l| {
            let l = l.to_string_lossy().to_string();
            l == exe || l == format!("{exe} (deleted)")
        })
    };
    if let Some(pid) = std::fs::read_to_string(pid_file(root)).ok().and_then(|s| s.trim().parse::<i32>().ok()) {
        // A pid file can outlive its server and the number be reused: only if it is still us.
        match runs_exe(pid) {
            Ok(true) => pids.push(pid),
            Err(_) if !cfg!(target_os = "linux") => pids.push(pid),
            _ => {}
        }
    }
    if let Ok(rd) = std::fs::read_dir("/proc") {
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
    pids.into_iter()
        .filter(|p| *p != me)
        .map(|pid| {
            let (root, mut manager) = proc_info(pid);
            // Restart names come from the process's own environment: trust them only from root or
            // the owner of the site folder, never from another local user's process.
            if !manager.is_empty() && !trusted_owner(pid, root.as_deref()) {
                manager.clear();
            }
            ServerProc { pid, root, manager }
        })
        .collect()
}

#[cfg(unix)]
fn trusted_owner(pid: i32, root: Option<&Path>) -> bool {
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("Uid:").and_then(|v| v.split_whitespace().next()).and_then(|v| v.parse::<u32>().ok())));
    match uid {
        Some(0) => true,
        Some(u) => root.and_then(|r| std::fs::metadata(r).ok()).is_some_and(|m| m.uid() == u),
        None => false,
    }
}

/// Ask the running servers of this program (the site's pid file, and on Linux every `rp serve`
/// started from the same file) to hand over to the new version. Returns how many were told.
#[cfg(unix)]
pub fn signal_servers(root: &Path, exe: &Path) -> usize {
    find_servers(root, exe).into_iter().filter(|p| unsafe { libc::kill(p.pid, libc::SIGUSR2) } == 0).count()
}

#[cfg(not(unix))]
pub fn signal_servers(_root: &Path, _exe: &Path) -> usize {
    0
}

/// After an update: switch every server still on the old program, wait briefly, and say for
/// each one whether it switched, and if not, why and the exact command that restarts it.
/// `now`: restart through its supervisor/systemd at once instead of waiting for agent runs.
#[cfg(unix)]
fn switch_and_report(root: &Path, exe: &Path, now: bool) {
    let servers: Vec<ServerProc> = find_servers(root, exe).into_iter().filter(|p| p.stale()).collect();
    if servers.is_empty() {
        println!("Every running server is on this version.");
        return;
    }
    for p in &servers {
        let managed = !p.manager.is_empty();
        if now && managed {
            let cmd = p.restart_command();
            let args: Vec<&str> = cmd.trim_start_matches("sudo ").split_whitespace().collect();
            match std::process::Command::new(args[0]).args(&args[1..]).status() {
                Ok(s) if s.success() => println!("Restarted {}.", p.label()),
                _ => println!("Could not restart {}. Run: {cmd}", p.label()),
            }
        } else {
            unsafe { libc::kill(p.pid, libc::SIGUSR2) };
        }
    }
    println!("Switching {} server{} over…", servers.len(), if servers.len() == 1 { "" } else { "s" });
    // Each hands over about 30 s after it's told, once its open requests have had time to finish.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(50);
    while std::time::Instant::now() < deadline && servers.iter().any(|p| p.stale() && p.waiting_for().is_none()) {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    for p in &servers {
        if !p.stale() || !std::path::Path::new(&format!("/proc/{}", p.pid)).exists() {
            println!("  ✓ {} is on the new version.", p.label());
        } else if let Some(why) = p.waiting_for() {
            println!("  … {}: {why}. It switches by itself when that's done, or restart it now (interrupts the runs): {}", p.label(), p.restart_command());
        } else {
            println!("  ✗ {} is still on the old version. Restart it: {}", p.label(), p.restart_command());
        }
    }
}

#[cfg(not(unix))]
fn switch_and_report(_root: &Path, _exe: &Path, _now: bool) {}

/// `rp update [--check]`.
pub fn cli(root: &Path, check_only: bool, now: bool) {
    let r = match latest() {
        Ok(r) => r,
        Err(e) => crate::fail(&e),
    };
    if !is_newer(&r.version, VERSION) {
        println!("RustPress {VERSION} is up to date.");
        // The file is new, but a site may still run the old program (it waited, or missed the
        // switch): bring those over too.
        if !check_only && !cfg!(windows) {
            switch_and_report(root, &current_exe(), now);
        }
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
    switch_and_report(root, &exe, now);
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

#[cfg(test)]
mod printable_tests {
    #[test]
    fn strips_terminal_escapes() {
        assert_eq!(super::printable("waiting\x1b[2J for \x07chat"), "waiting[2J for chat");
    }
}
