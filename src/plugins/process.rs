//! Plugins in any language: a program per call (stdio) or a long-running HTTP service.

use super::PluginInfo;
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Memory caps for plugin programs, so a leak fails the plugin instead of the server.
const PHP_MEMORY: &str = "memory_limit=128M";
const NODE_HEAP: &str = "--max-old-space-size=256";
/// Most a per-call program may print (stdout or stderr) before it's cut off.
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

/// What PHP plugins can't do, whatever their code says: run programs, change the environment,
/// load native code; and files only in their own folders (plugin, its data, uploads, the SDK,
/// temp). `ini_set` can only narrow these. Not a full sandbox (see runtime docs): use the "js"
/// or "wasm" runtime for code you don't trust.
fn php_guard(dir: &Path, sdk: &Path, slug: &str) -> Vec<String> {
    let tmp = super::sandbox::private_tmp(slug).display().to_string();
    let mut allowed = vec![dir.display().to_string(), sdk.display().to_string(), tmp.clone()];
    if let Some(app) = crate::ai::app_ref() {
        if let Some(d) = super::files::dir(&app, slug) {
            allowed.push(d.display().to_string());
        }
        allowed.push(app.cfg.uploads_dir().display().to_string());
    }
    vec![
        "-d".into(),
        "disable_functions=exec,passthru,shell_exec,system,proc_open,popen,proc_nice,pcntl_exec,pcntl_fork,pcntl_signal,pcntl_alarm,putenv,dl,mail,posix_kill,posix_setuid,posix_setgid,posix_setsid,apache_setenv,ini_alter".into(),
        "-d".into(),
        "ffi.enable=0".into(),
        "-d".into(),
        basedir(&allowed, cfg!(windows)),
        "-d".into(),
        "allow_url_include=0".into(),
        "-d".into(),
        format!("sys_temp_dir={tmp}"),
        "-d".into(),
        format!("upload_tmp_dir={tmp}"),
    ]
}

/// `open_basedir` for `-d`. Windows separates folders with `;`, which starts a comment in PHP's
/// ini syntax, so PHP kept only the first folder (#26): the list goes in quotes there.
fn basedir(allowed: &[String], windows: bool) -> String {
    if windows {
        format!("open_basedir=\"{}\"", allowed.join(";"))
    } else {
        format!("open_basedir={}", allowed.join(":"))
    }
}

/// Environment variables a plugin program keeps from the server's own (the rest, such as
/// database addresses or keys set for RustPress, isn't passed on).
const ENV_KEEP: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
    "TMPDIR",
    "TEMP",
    "TMP",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "PROCESSOR_ARCHITECTURE",
    "NUMBER_OF_PROCESSORS",
    "OS",
    "NODE_PATH",
    "PYTHONPATH",
    "PHPRC",
    "PHP_INI_SCAN_DIR",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

/// Version managers' settings (their `node`/`python`/`php` shims need them).
const ENV_KEEP_PREFIX: &[&str] = &["LC_", "XDG_", "FNM_", "NVM_", "ASDF_", "VOLTA_", "PYENV_", "RBENV_", "PHPENV_", "MISE_", "LERD_"];

/// Start from an empty environment with only ENV_KEEP and ENV_KEEP_PREFIX.
fn clean_env(cmd: &mut Command, _slug: &str) {
    cmd.env_clear();
    for (k, v) in std::env::vars_os() {
        let Some(name) = k.to_str() else { continue };
        if kept(name, cfg!(windows)) {
            cmd.env(&k, v);
        }
    }
}

/// Windows names keep their own capitals (`SystemRoot`, `windir`, `Path`) but match in any case:
/// without SystemRoot, Windows networking (PHP's curl, sockets) can't start.
fn kept(name: &str, any_case: bool) -> bool {
    let upper;
    let name = if any_case {
        upper = name.to_ascii_uppercase();
        upper.as_str()
    } else {
        name
    };
    ENV_KEEP.contains(&name) || ENV_KEEP_PREFIX.iter().any(|p| name.starts_with(p))
}

/// Resource limits for plugin programs (Unix): bounded file sizes and open files, no core dumps.
/// (Process counts are per user, so a limit here would also count the server's own threads.)
#[cfg(unix)]
fn limit_resources() {
    unsafe {
        let set = |res, n: libc::rlim_t| {
            let l = libc::rlimit { rlim_cur: n, rlim_max: n };
            libc::setrlimit(res, &l);
        };
        set(libc::RLIMIT_FSIZE, 1 << 30);
        set(libc::RLIMIT_NOFILE, 1024);
        set(libc::RLIMIT_CORE, 0);
    }
}

/// The command that runs a plugin's entry file, picked by its extension.
fn command_for(info: &PluginInfo, sdk: &Path) -> Result<Vec<String>, String> {
    if let Some(c) = info.manifest.command.clone().filter(|c| !c.is_empty()) {
        return Ok(c);
    }
    let entry = info.manifest.entry.clone().ok_or("plugin.json needs an `entry` or a `command`")?;
    let php_sdk = sdk.join("php").join("wp-plugin.php");
    Ok(match Path::new(&entry).extension().and_then(|e| e.to_str()).unwrap_or("") {
        // The SDK is prepended so classic add_filter()/add_action() code runs as is.
        "php" => {
            let mut v = vec![php(), "-d".into(), format!("auto_prepend_file={}", php_sdk.display()), "-d".into(), "display_errors=stderr".into(), "-d".into(), PHP_MEMORY.into()];
            v.extend(php_guard(&info.dir, sdk, &info.slug));
            v.extend(php_ini(Some(&info.slug)));
            v.push(entry);
            v
        }
        "js" | "mjs" | "cjs" => vec!["node".into(), NODE_HEAP.into(), entry],
        "py" => vec!["python3".into(), entry],
        "rb" => vec!["ruby".into(), entry],
        "sh" => vec!["sh".into(), entry],
        _ => vec![format!("./{entry}")],
    })
}

/// WordPress's pluggable functions the PHP SDK lets a plugin replace (same list as
/// `__WPRS_PLUGGABLE` in sdk/php/wp-plugin.php).
pub const PHP_PLUGGABLES: &[&str] = &[
    "wp_mail",
    "wp_set_auth_cookie",
    "wp_logout",
    "wp_clear_auth_cookie",
    "wp_create_nonce",
    "wp_verify_nonce",
    "check_admin_referer",
    "check_ajax_referer",
    "wp_redirect",
    "wp_safe_redirect",
    "wp_validate_redirect",
    "wp_generate_password",
    "wp_rand",
    "get_userdata",
    "get_user_by",
    "wp_get_current_user",
    "is_user_logged_in",
];

/// The pluggables a PHP plugin's files declare as functions (`function wp_mail(`; not class
/// methods, comments or strings), comma-separated: the SDK defines those only after the plugin's
/// code has run. Read once per plugin folder (kept until the plugin loads again, `forget_pluggables`),
/// files in name order; files over 2 MB are skipped, at most 5000 files and 16 MB in all.
pub fn php_own_pluggables(dir: &Path) -> String {
    if let Some(found) = PLUGGABLES_FOUND.lock().get(dir) {
        return found.clone();
    }
    let found = scan_pluggables(dir);
    PLUGGABLES_FOUND.lock().insert(dir.to_path_buf(), found.clone());
    found
}

static PLUGGABLES_FOUND: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<PathBuf, String>>> = std::sync::LazyLock::new(Default::default);

/// What an earlier scan found (plain CGI keeps it on disk until the plugin's files change).
pub fn remember_pluggables(dir: &Path, found: String) {
    PLUGGABLES_FOUND.lock().insert(dir.to_path_buf(), found);
}

/// The plugin's files may have changed (an update, an edit): read them again next time.
pub fn forget_pluggables(dir: &Path) {
    PLUGGABLES_FOUND.lock().remove(dir);
}

/// The pluggables one PHP file declares as functions.
fn scan_pluggables_in(code: &[u8]) -> Vec<String> {
    static RE: std::sync::LazyLock<regex::bytes::Regex> = std::sync::LazyLock::new(|| regex::bytes::Regex::new(&format!(r"(?i)\bfunction\s+&?\s*({})\s*\(", PHP_PLUGGABLES.join("|"))).unwrap());
    RE.captures_iter(&php_top_level_code(code)).map(|c| String::from_utf8_lossy(&c[1]).to_ascii_lowercase()).collect()
}

fn scan_pluggables(dir: &Path) -> String {
    let (mut found, mut files, mut budget) = (std::collections::BTreeSet::new(), 0usize, 16u64 << 20);
    let mut stack = vec![dir.to_path_buf()];
    'walk: while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_string();
            if ft.is_dir() {
                // Same folders as the change stamp (plugins::describe_stamp) looks at.
                if !name.starts_with('.') && name != "node_modules" {
                    stack.push(e.path());
                }
            } else if ft.is_file() && name.to_ascii_lowercase().ends_with(".php") {
                files += 1;
                let size = e.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
                if files > 5000 || budget < 2 << 20 {
                    break 'walk;
                }
                if size > 2 << 20 {
                    continue; // not hand-written code (generated data, a bundle)
                }
                if let Ok(code) = std::fs::read(e.path()) {
                    budget = budget.saturating_sub(code.len() as u64);
                    found.extend(scan_pluggables_in(&code[..code.len().min(2 << 20)]));
                }
            }
        }
    }
    found.into_iter().collect::<Vec<_>>().join(",")
}

/// PHP source without HTML outside `<?php … ?>`, comments, attributes, string, heredoc and
/// nowdoc contents, and class/trait/interface/enum bodies: what's left declares global functions
/// (also inside `if` blocks). A heuristic for `php_own_pluggables`, not a parser.
fn php_top_level_code(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let (mut i, mut depth, mut skip_from, mut pending_class, mut php) = (0usize, 0usize, None::<usize>, false, false);
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    let at = |i: usize, w: &[u8]| b.len() >= i + w.len() && b[i..i + w.len()].eq_ignore_ascii_case(w);
    let word = |i: usize, w: &[u8]| at(i, w) && (i == 0 || !(ident(b[i - 1]) || matches!(b[i - 1], b'$' | b'>' | b':'))) && b.get(i + w.len()).is_none_or(|c| !ident(*c) && *c != b':');
    while i < b.len() {
        if !php {
            // HTML until an opening tag.
            if at(i, b"<?php") || at(i, b"<?=") || at(i, b"<?") {
                php = true;
                i += if at(i, b"<?php") {
                    5
                } else if at(i, b"<?=") {
                    3
                } else {
                    2
                };
            } else {
                i += 1;
            }
            continue;
        }
        let c = b[i];
        if at(i, b"?>") {
            php = false;
            i += 2;
            out.push(b';');
            continue;
        }
        if at(i, b"#[") {
            // An attribute: up to its closing bracket.
            let mut n = 0usize;
            while i < b.len() {
                match b[i] {
                    b'[' => n += 1,
                    b']' => {
                        n -= 1;
                        if n == 0 {
                            i += 1;
                            break;
                        }
                    }
                    q @ (b'\'' | b'"') => {
                        i += 1;
                        while i < b.len() && b[i] != q {
                            i += if b[i] == b'\\' { 2 } else { 1 };
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            continue;
        }
        if c == b'#' || at(i, b"//") {
            // A line comment ends at the line's end or a closing tag.
            while i < b.len() && b[i] != b'\n' && !at(i, b"?>") {
                i += 1;
            }
            continue;
        }
        if at(i, b"/*") {
            i += 2;
            while i < b.len() && !at(i, b"*/") {
                i += 1;
            }
            i += 2;
            continue;
        }
        if at(i, b"<<<") {
            // Heredoc / nowdoc: up to the line starting (after indentation) with its label.
            let mut j = i + 3;
            while j < b.len() && matches!(b[j], b' ' | b'\t' | b'"' | b'\'') {
                j += 1;
            }
            let start = j;
            while j < b.len() && ident(b[j]) {
                j += 1;
            }
            let label = &b[start..j];
            if !label.is_empty() {
                i = j;
                loop {
                    while i < b.len() && b[i] != b'\n' {
                        i += 1;
                    }
                    if i >= b.len() {
                        break;
                    }
                    i += 1;
                    let mut k = i;
                    while k < b.len() && matches!(b[k], b' ' | b'\t') {
                        k += 1;
                    }
                    if at(k, label) && b.get(k + label.len()).is_none_or(|c| !ident(*c)) {
                        i = k + label.len();
                        break;
                    }
                }
                out.extend_from_slice(b"''");
                continue;
            }
        }
        if matches!(c, b'\'' | b'"' | b'`') {
            i += 1;
            while i < b.len() && b[i] != c {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
            out.extend_from_slice(b"''");
            continue;
        }
        if skip_from.is_none() && [&b"class"[..], b"trait", b"interface", b"enum"].iter().any(|w| word(i, w)) {
            pending_class = true;
        }
        match c {
            b';' if pending_class => pending_class = false,
            b'{' => {
                if pending_class && skip_from.is_none() {
                    skip_from = Some(depth);
                    pending_class = false;
                }
                depth += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                if skip_from == Some(depth) {
                    skip_from = None;
                    i += 1;
                    continue;
                }
            }
            _ => {}
        }
        if skip_from.is_none() {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// A PHP plugin: a `.php` entry, or its own `command` that runs PHP (and may load the SDK).
pub fn runs_php(info: &PluginInfo) -> bool {
    match &info.manifest.command {
        Some(c) => c.first().is_some_and(|p| Path::new(p).file_name().is_some_and(|n| n.to_string_lossy().starts_with("php"))),
        None => info.manifest.entry.as_deref().is_some_and(|e| e.ends_with(".php")),
    }
}

/// What the cached scan depends on besides the plugin's files: the names and the rules.
pub fn pluggables_scan_version() -> String {
    format!("1:{}", PHP_PLUGGABLES.join(","))
}

/// Where the site lives, for every plugin program however it is started (the PHP SDK turns these
/// into WordPress's path and URL constants: WP_CONTENT_DIR, WP_PLUGIN_URL, TEMPLATEPATH…).
/// Uploads too, for storage plugins (S3, R2…) that copy them.
pub(crate) fn site_env(app: &crate::app::App) -> Vec<(String, String)> {
    let path = |p: &Path| p.display().to_string();
    let content_url = app.site_url(app.cfg.content_url_path());
    let themes = crate::themes::dirs(app);
    let mut v = vec![
        ("RP_HOME_URL".to_string(), app.home_url("")),
        ("RP_SITE_URL".to_string(), app.site_url("")),
        ("RP_CONTENT_DIR".to_string(), path(&app.cfg.content_path())),
        ("RP_CONTENT_URL".to_string(), content_url),
        ("RP_UPLOADS_DIR".to_string(), path(&app.cfg.uploads_dir())),
        ("RP_UPLOADS_URL".to_string(), crate::media::local_uploads_url(app)),
    ];
    if let Some(style) = themes.first() {
        v.push(("RP_STYLESHEET_DIR".into(), path(style)));
        v.push(("RP_TEMPLATE_DIR".into(), path(themes.last().unwrap_or(style))));
    }
    v
}

fn env_for(cmd: &mut Command, info: &PluginInfo, sdk: &Path) {
    clean_env(cmd, &info.slug);
    if runs_php(info) {
        cmd.env("WP_RS_OWN_PLUGGABLES", php_own_pluggables(&info.dir));
    }
    if let Some(app) = crate::ai::app_ref() {
        cmd.envs(site_env(&app));
    }
    cmd.current_dir(&info.dir).env("WP_RS_PLUGIN", &info.slug).env("WP_RS_SDK", sdk).env("WP_RS_PLUGIN_DIR", &info.dir).env("RP_PLUGIN", &info.slug).env("RP_SDK", sdk).env("RP_PLUGIN_DIR", &info.dir);
}

/// php.ini settings for plugins: OPcache keeps compiled code in memory (the persistent server)
/// or on disk (per-call mode). The JIT stays off (plugins are string and I/O work, and it conflicts
/// with debug extensions); `php_options = ["opcache.jit=tracing", "opcache.jit_buffer_size=32M"]`
/// turns it on. The owner's `php_options` come last and win.
fn php_ini(per_call: Option<&str>) -> Vec<String> {
    let mut s: Vec<String> = [
        "opcache.enable=1",
        "opcache.enable_cli=1",
        "opcache.memory_consumption=64",
        "opcache.interned_strings_buffer=8",
        "opcache.max_accelerated_files=10000",
        // Edited plugin files are picked up within 2 seconds.
        "opcache.validate_timestamps=1",
        "opcache.revalidate_freq=2",
        "realpath_cache_size=4096K",
        "realpath_cache_ttl=600",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    let app = crate::ai::app_ref();
    if let Some(slug) = per_call {
        // A new PHP process per call: keep compiled scripts on disk between them, in the plugin's
        // own temp folder (a shared one would let one plugin plant compiled code for another).
        {
            let dir = super::sandbox::private_tmp(slug).join("opcache");
            let dir = std::path::absolute(&dir).unwrap_or(dir);
            if file_cache_usable(&dir) && private_dir(&dir) {
                s.push(format!("opcache.file_cache={}", dir.display()));
            }
        }
    }
    if let Some(app) = app {
        s.extend(app.cfg.php_options.iter().filter(|o| o.contains('=') && !o.contains(['\n', '\r'])).cloned());
    }
    s.into_iter().flat_map(|x| ["-d".to_string(), x]).collect()
}

/// PHP stops with a fatal error when `opcache.file_cache` is not a full path it can open. On
/// Windows it checks the folder with the ANSI file API, which can't open a path with characters
/// outside the system code page, so such a path gets no disk cache (slower, but it runs).
fn file_cache_usable(dir: &Path) -> bool {
    dir.is_absolute() && (!cfg!(windows) || dir.to_str().is_some_and(|s| s.is_ascii()))
}

static PHP: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The PHP program plugins run with: `RP_PHP`, then `php_binary` in rp-config.toml, then the
/// first real `php` program on PATH. Wrapper scripts (e.g. dev tools that run PHP inside a
/// container) are skipped, because a PHP server started there can't be reached from here.
pub fn init_php(configured: Option<&str>) {
    let chosen = crate::config::env("RP_PHP", "WP_RS_PHP").or_else(|| configured.filter(|s| !s.is_empty()).map(String::from)).unwrap_or_else(|| {
        let mut skipped = Vec::new();
        let mut candidates: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).map(|d| d.join(if cfg!(windows) { "php.exe" } else { "php" })).collect()).unwrap_or_default();
        candidates.extend(["/usr/bin/php", "/usr/local/bin/php", "/opt/homebrew/bin/php", "/bin/php"].iter().map(PathBuf::from));
        for c in candidates {
            let Ok(mut f) = std::fs::File::open(&c) else { continue };
            let mut head = [0u8; 2];
            if f.read_exact(&mut head).is_err() {
                continue;
            }
            if &head == b"#!" {
                skipped.push(c.display().to_string());
                continue;
            }
            if !skipped.is_empty() {
                crate::logs::write(crate::logs::Level::Info, "plugins", &format!("PHP: using {} (skipped wrapper script {})", c.display(), skipped.join(", ")));
            }
            return c.display().to_string();
        }
        if !skipped.is_empty() {
            crate::logs::warning(
                "plugins",
                &format!("PHP: only wrapper scripts found ({}); PHP plugins run one call at a time. Set php_binary in rp-config.toml to a real PHP program for speed.", skipped.join(", ")),
            );
        }
        "php".to_string()
    });
    let _ = PHP.set(chosen);
}

pub fn php() -> String {
    PHP.get().cloned().unwrap_or_else(|| "php".into())
}

/// The command that serves a classic PHP plugin persistently with PHP's built-in server,
/// so each call costs a request (a few ms) instead of starting PHP (tens to hundreds of ms).
/// The command that keeps a Python plugin running as a small HTTP service (the SDK's run()
/// serves when WP_RS_MODE is "http"), so a call doesn't start Python each time.
/// A plugin that starts a new program for every call (10–50 ms each): not PHP or Python kept
/// running, not an HTTP service, not the sandbox.
pub fn runs_per_call(info: &PluginInfo) -> bool {
    matches!(info.manifest.runtime.as_str(), "stdio" | "") && php_serve_command(info).is_none() && python_serve_command(info).is_none()
}

pub fn python_serve_command(info: &PluginInfo) -> Option<Vec<String>> {
    if info.manifest.command.is_some() || crate::config::env("RP_PHP_PER_CALL", "WP_RS_PHP_PER_CALL").is_some() {
        return None;
    }
    let entry = info.manifest.entry.clone()?;
    entry.ends_with(".py").then(|| vec!["python3".to_string(), "-u".to_string(), entry])
}

/// A PHP plugin run with the SDK (no custom command): what a kept-running worker runs.
fn php_worker_command(info: &PluginInfo, sdk: &Path) -> Option<Vec<String>> {
    if info.manifest.command.is_some() {
        return None;
    }
    let entry = info.manifest.entry.clone()?;
    if !entry.ends_with(".php") {
        return None;
    }
    let php_sdk = sdk.join("php").join("wp-plugin.php");
    let mut v = vec![php(), "-d".into(), format!("auto_prepend_file={}", php_sdk.display()), "-d".into(), "display_errors=stderr".into(), "-d".into(), PHP_MEMORY.into()];
    // The worker itself forks a copy per call; everything else stays as for any PHP plugin, and
    // the copies run in the same OS sandbox (forking gives them nothing new).
    v.extend(php_guard(&info.dir, sdk, &info.slug).into_iter().map(|a| a.replace(",pcntl_fork,", ",")));
    // In memory: the worker's copies share what it compiled.
    v.extend(php_ini(None));
    v.push(entry);
    Some(v)
}

pub fn php_serve_command(info: &PluginInfo) -> Option<Vec<String>> {
    php_serve_command_in(info, Path::new("{sdk}"))
}

fn php_serve_command_in(info: &PluginInfo, sdk: &Path) -> Option<Vec<String>> {
    if info.manifest.command.is_some() || crate::config::env("RP_PHP_PER_CALL", "WP_RS_PHP_PER_CALL").is_some() {
        return None;
    }
    let entry = info.manifest.entry.clone()?;
    if !entry.ends_with(".php") {
        return None;
    }
    Some(
        vec![php(), "-d".into(), "auto_prepend_file={sdk}/php/wp-plugin.php".into(), "-d".into(), "display_errors=stderr".into(), "-d".into(), PHP_MEMORY.into()]
            .into_iter()
            .chain(php_guard(&info.dir, sdk, &info.slug))
            .chain(php_ini(None))
            .chain(["-S".into(), "127.0.0.1:{port}".into(), entry])
            .collect(),
    )
}

pub struct StdioPlugin {
    info: PluginInfo,
    command: Vec<String>,
    sdk: PathBuf,
    timeout: Duration,
    sandbox: Option<std::sync::Arc<super::sandbox::Prepared>>,
    /// PHP with the SDK: talks over its pipes (host calls included), and runs as kept-running
    /// workers that fork a fresh copy per call when PHP can fork.
    php: Option<PhpWorkers>,
}

/// Lines a PHP plugin writes besides its output: a host call, the end of a worker's answer, and
/// whether a worker can fork.
const HOST_FRAME: &str = "\u{1e}RPHOST ";
const END_FRAME: &str = "\u{1e}RPEND";
const READY_FRAME: &str = "\u{1e}RPREADY";
/// Idle PHP workers kept per plugin, and the calls one serves before it is replaced.
const PHP_WORKERS_KEPT: usize = 4;
const PHP_WORKER_CALLS: u32 = 1000;

struct PhpWorkers {
    command: Vec<String>,
    idle: Mutex<Vec<PhpWorker>>,
    /// 0 not tried yet, 1 forking works, 2 it doesn't (PHP without pcntl): per call over pipes.
    fork: std::sync::atomic::AtomicU8,
}

struct PhpWorker {
    child: Child,
    stdin: std::process::ChildStdin,
    lines: std::sync::mpsc::Receiver<Vec<u8>>,
    calls: u32,
}

impl Drop for PhpWorker {
    fn drop(&mut self) {
        end_group(&mut self.child);
    }
}

/// Read a program's output line by line on a thread (so reads can time out).
fn line_reader(out: impl Read + Send + 'static) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut r = std::io::BufReader::new(out);
        loop {
            let mut line = Vec::new();
            match std::io::BufRead::read_until(&mut r, b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            }
        }
    });
    rx
}

/// Answer a PHP call over its pipes: run its host calls here, collect its output, until the end
/// marker (`until_end`) or the end of its output. Returns the output, or an error on timeout.
fn converse(app: &crate::app::App, slug: &str, stdin: &mut impl Write, lines: &std::sync::mpsc::Receiver<Vec<u8>>, deadline: Instant, until_end: bool) -> Result<String, String> {
    let mut out: Vec<u8> = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timed out".into());
        }
        match lines.recv_timeout(left) {
            Ok(line) => {
                let text = String::from_utf8_lossy(&line);
                if let Some(op) = text.strip_prefix(HOST_FRAME) {
                    let op: serde_json::Value = serde_json::from_str(op.trim_end()).unwrap_or(serde_json::Value::Null);
                    let reply = super::host_op(app, slug, &op).to_string();
                    stdin.write_all(reply.as_bytes()).and_then(|_| stdin.write_all(b"\n")).and_then(|_| stdin.flush()).map_err(|e| format!("the plugin stopped reading: {e}"))?;
                } else if until_end && text.trim_end() == END_FRAME {
                    break;
                } else if (out.len() as u64) < MAX_OUTPUT {
                    out.extend_from_slice(&line);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Err("timed out".into()),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                if until_end {
                    return Err("PHP stopped while answering".into());
                }
                break;
            }
        }
    }
    let out = String::from_utf8_lossy(&out).into_owned();
    // Programs may print other text first; the reply is the last JSON line.
    Ok(out.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or(out.trim()).to_string())
}

/// A bare program name (`node`, `python3`) as a full path when this process's PATH lacks it but
/// it is installed where hosts put it (Node.js apps often start with a bare PATH).
fn resolve_program(args: &mut [String]) {
    if let Some(first) = args.first_mut() {
        if !first.contains('/') && !first.contains('\\') {
            if let Some(p) = crate::ai::which(first) {
                *first = p;
            }
        }
    }
}

impl StdioPlugin {
    pub fn new(info: &PluginInfo, sdk: &Path, timeout: u64) -> Result<StdioPlugin, String> {
        let mut command = command_for(info, sdk)?;
        resolve_program(&mut command);
        let sandbox = sandboxed(info, sdk, &mut command, None)?;
        let php = php_worker_command(info, sdk).map(|mut c| {
            c[0] = command[0].clone(); // the same PHP, as the sandbox resolved it
            PhpWorkers { command: c, idle: Mutex::new(Vec::new()), fork: std::sync::atomic::AtomicU8::new(if crate::config::env("RP_PHP_PER_CALL", "WP_RS_PHP_PER_CALL").is_some() { 2 } else { 0 }) }
        });
        Ok(StdioPlugin { info: info.clone(), command, sdk: sdk.to_path_buf(), timeout: Duration::from_secs(timeout.max(1)), sandbox, php })
    }

    /// A PHP command run over pipes (worker or per call), with this plugin's environment.
    fn php_command(&self, args: &[String], worker: bool, token: &str, api_base: &str) -> Command {
        let mut cmd = Command::new(&args[0]);
        cmd.args(&args[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        env_for(&mut cmd, &self.info, &self.sdk);
        own_process_group(&mut cmd);
        if let Some(p) = &self.sandbox {
            super::sandbox::attach(&mut cmd, p);
        }
        cmd.env("WP_RS_TOKEN", token).env("WP_RS_API", api_base).env("RP_TOKEN", token).env("RP_API", api_base).env("WP_RS_PIPE", "1");
        let mode = if worker { "worker" } else { "stdio" };
        cmd.env("WP_RS_MODE", mode).env("RP_MODE", mode);
        cmd
    }

    /// PHP's errors and warnings go to the site log (a worker's copies share its stderr).
    fn log_stderr(&self, err: impl Read + Send + 'static) {
        let source = format!("plugin:{}", self.info.slug);
        std::thread::spawn(move || {
            let r = std::io::BufReader::new(err);
            for line in std::io::BufRead::lines(r).map_while(Result::ok) {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let lower = line.to_ascii_lowercase();
                if lower.contains("fatal error") || lower.contains("parse error") || lower.contains("uncaught") {
                    crate::logs::error(&source, line);
                } else {
                    crate::logs::warning(&source, line);
                }
            }
        });
    }

    /// Start a PHP worker and wait for it to say it can fork.
    fn start_worker(&self, w: &PhpWorkers, token: &str, api_base: &str) -> Result<PhpWorker, String> {
        let mut child = self.php_command(&w.command, true, token, api_base).spawn().map_err(|e| format!("could not start PHP: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let lines = line_reader(child.stdout.take().ok_or("no stdout")?);
        if let Some(err) = child.stderr.take() {
            self.log_stderr(err);
        }
        let mut worker = PhpWorker { child, stdin, lines, calls: 0 };
        match worker.lines.recv_timeout(Duration::from_secs(15)) {
            Ok(l) if String::from_utf8_lossy(&l).trim_end() == READY_FRAME => Ok(worker),
            _ => {
                end_group(&mut worker.child);
                Err("PHP can't fork here (no pcntl)".into())
            }
        }
    }

    /// One call through a kept-running PHP worker (None: workers don't work here).
    fn call_worker(&self, app: &crate::app::App, w: &PhpWorkers, request: &str, token: &str, api_base: &str) -> Option<Result<String, String>> {
        use std::sync::atomic::Ordering;
        if w.fork.load(Ordering::Relaxed) == 2 {
            return None;
        }
        let pooled = w.idle.lock().pop();
        let mut worker = match pooled {
            Some(x) => x,
            None => match self.start_worker(w, token, api_base) {
                Ok(x) => {
                    w.fork.store(1, Ordering::Relaxed);
                    x
                }
                Err(e) => {
                    if w.fork.swap(2, Ordering::Relaxed) != 2 {
                        crate::logs::warning("plugins", &format!("{}: {e}; PHP runs per call instead", self.info.slug));
                    }
                    return None;
                }
            },
        };
        let line = request.replace('\n', " ");
        if worker.stdin.write_all(line.as_bytes()).and_then(|_| worker.stdin.write_all(b"\n")).and_then(|_| worker.stdin.flush()).is_err() {
            // A worker that went away while idle: try once with a fresh one.
            drop(worker);
            worker = self.start_worker(w, token, api_base).ok()?;
            if worker.stdin.write_all(line.as_bytes()).and_then(|_| worker.stdin.write_all(b"\n")).and_then(|_| worker.stdin.flush()).is_err() {
                return Some(Err("PHP stopped".into()));
            }
        }
        let r = converse(app, &self.info.slug, &mut worker.stdin, &worker.lines, Instant::now() + self.timeout, true);
        worker.calls += 1;
        // A worker that timed out or failed is ended (dropping it ends its process group).
        if r.is_ok() && worker.calls < PHP_WORKER_CALLS {
            let mut idle = w.idle.lock();
            if idle.len() < PHP_WORKERS_KEPT {
                idle.push(worker);
            }
        }
        Some(r.map_err(|e| if e == "timed out" { format!("timed out after {}s", self.timeout.as_secs()) } else { e }))
    }

    /// One call as a new PHP, talking over its pipes (host calls included).
    fn call_php_once(&self, app: &crate::app::App, request: &str, token: &str, api_base: &str) -> Result<String, String> {
        let mut child = self.php_command(&self.command, false, token, api_base).spawn().map_err(|e| start_error(&self.command, &self.info.dir, self.sandbox.is_some(), e))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let lines = line_reader(child.stdout.take().ok_or("no stdout")?);
        let tail = std::sync::Arc::new(Mutex::new(String::new()));
        if let Some(mut err) = child.stderr.take() {
            let tail = tail.clone();
            std::thread::spawn(move || {
                let mut s = String::new();
                let _ = (&mut err).take(64 * 1024).read_to_string(&mut s);
                let _ = std::io::copy(&mut err, &mut std::io::sink());
                *tail.lock() = s;
            });
        }
        let line = request.replace('\n', " ");
        let _ = stdin.write_all(line.as_bytes()).and_then(|_| stdin.write_all(b"\n")).and_then(|_| stdin.flush());
        let r = converse(app, &self.info.slug, &mut stdin, &lines, Instant::now() + self.timeout, false);
        drop(stdin);
        end_group(&mut child);
        match r {
            Ok(out) if out.trim_start().starts_with('{') => Ok(out),
            Ok(_) => Err(format!("PHP gave no reply: {}", tail.lock().trim().chars().take(400).collect::<String>())),
            Err(e) if e == "timed out" => Err(format!("timed out after {}s", self.timeout.as_secs())),
            Err(e) => Err(e),
        }
    }

    pub fn call(&self, app: &crate::app::App, request: &str, token: &str, api_base: &str) -> Result<String, String> {
        if let Some(w) = &self.php {
            if let Some(r) = self.call_worker(app, w, request, token, api_base) {
                return r;
            }
            return self.call_php_once(app, request, token, api_base);
        }
        let mut cmd = Command::new(&self.command[0]);
        cmd.args(&self.command[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        env_for(&mut cmd, &self.info, &self.sdk);
        own_process_group(&mut cmd);
        if let Some(p) = &self.sandbox {
            super::sandbox::attach(&mut cmd, p);
        }
        cmd.env("WP_RS_TOKEN", token).env("WP_RS_API", api_base).env("WP_RS_MODE", "stdio").env("RP_TOKEN", token).env("RP_API", api_base).env("RP_MODE", "stdio");
        let mut child = cmd.spawn().map_err(|e| start_error(&self.command, &self.info.dir, self.sandbox.is_some(), e))?;
        let mut stdin = child.stdin.take().unwrap();
        let req = request.as_bytes().to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&req);
        });
        let mut stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        // Read at most MAX_OUTPUT, then keep draining so the program isn't blocked on a full pipe.
        fn capped(mut r: impl Read) -> String {
            let mut v = Vec::new();
            let _ = (&mut r).take(MAX_OUTPUT).read_to_end(&mut v);
            let _ = std::io::copy(&mut r, &mut std::io::sink());
            String::from_utf8_lossy(&v).into_owned()
        }
        let (out_tx, out_rx) = std::sync::mpsc::channel();
        let (err_tx, err_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = out_tx.send(capped(&mut stdout));
        });
        std::thread::spawn(move || {
            let _ = err_tx.send(capped(&mut stderr));
        });
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if started.elapsed() > self.timeout => {
                    end_group(&mut child);
                    return Err(format!("timed out after {}s", self.timeout.as_secs()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => return Err(e.to_string()),
            }
        };
        // Programs it left behind holding the pipes open don't hold the request: wait a moment
        // for the output, then end the group.
        let _ = writer.join();
        let left = self.timeout.saturating_sub(started.elapsed()).max(Duration::from_millis(200));
        let out = out_rx.recv_timeout(left);
        let err = err_rx.recv_timeout(Duration::from_millis(200)).unwrap_or_default();
        #[cfg(unix)]
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let out = out.map_err(|_| "its output never ended (a program it started kept it open)".to_string())?;
        if !status.success() && out.trim().is_empty() {
            return Err(format!("exited with {status}: {}", err.trim().chars().take(400).collect::<String>()));
        }
        // Programs may print other text first; the reply is the last JSON line.
        let line = out.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or(out.trim());
        Ok(line.to_string())
    }
}

pub struct HttpPlugin {
    url: Mutex<String>,
    child: Mutex<Option<Child>>,
    agent: ureq::Agent,
    /// How to start (or restart) a managed service: program arguments, folder and environment.
    spawn: Option<(Vec<String>, PathBuf, Vec<(String, String)>, u16)>,
    /// The running service's sandbox (its cgroup ends every process it left).
    sandbox: Mutex<Option<std::sync::Arc<super::sandbox::Prepared>>>,
    info: Option<(PluginInfo, PathBuf)>,
    /// Talks over the service's stdin/stdout instead of a port (hosts that refuse local TCP;
    /// Node.js services written with the SDK).
    pipe: Option<PipeLink>,
    /// The secret this launch of a managed service checks on each call (new every launch): the
    /// plugin's API token never goes to whatever listens on the port.
    call_token: Mutex<String>,
    /// Started before: a restart takes a new port, so a program that took the old one when the
    /// service stopped doesn't get the calls.
    launched: std::sync::atomic::AtomicBool,
    /// One start at a time: two calls finding the service down restart it once, not twice (the
    /// second would stop the first's new service).
    starting: Mutex<()>,
    /// A vendor's service (`url`): its slug. Calls are signed with the install's secret and
    /// skipped for a while when it stops answering (remote.rs).
    remote: Option<String>,
    /// More copies of the same service, each on its own port (PHP on Windows, see
    /// php_services): a call goes to one not answering another call.
    spares: Vec<HttpPlugin>,
    /// Calls this copy is answering now.
    busy: std::sync::atomic::AtomicUsize,
}

/// Copies of a PHP plugin's service to keep. PHP's built-in server answers several requests at
/// once with PHP_CLI_SERVER_WORKERS, which needs fork: on Windows one server answers one
/// request at a time, so a filter that calls back into the site, which runs the same plugin
/// again (user_has_cap reading the user), waited behind itself until it timed out.
pub fn php_services(info: &PluginInfo) -> usize {
    if php_serve_command(info).is_some() && one_worker() {
        4
    } else {
        1
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: services started on this thread act as on Windows (one PHP worker each).
    pub static ONE_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn one_worker() -> bool {
    #[cfg(test)]
    if ONE_WORKER.with(|c| c.get()) {
        return true;
    }
    cfg!(windows)
}

/// Marks a copy busy for one call.
struct Busy<'a>(&'a std::sync::atomic::AtomicUsize);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// A service reached over its pipes: tagged lines, so calls running at the same time don't mix.
///   core → service  "\x1eRPCALL <id> <request>"  and  "\x1eRPRES <host id> <result>"
///   service → core  "\x1eRPREPLY <id> <reply>"   and  "\x1eRPHOST <call id> <host id> <op>"
struct PipeLink {
    stdin: Mutex<Option<std::process::ChildStdin>>,
    pending: std::sync::Arc<Mutex<std::collections::HashMap<u64, std::sync::mpsc::Sender<PipeMsg>>>>,
    next: std::sync::atomic::AtomicU64,
    timeout: Duration,
}

enum PipeMsg {
    Host(String, serde_json::Value),
    Reply(String),
}

impl PipeLink {
    fn send(&self, line: &str) -> Result<(), String> {
        let mut g = self.stdin.lock();
        let w = g.as_mut().ok_or("the plugin service isn't running")?;
        w.write_all(line.as_bytes()).and_then(|_| w.write_all(b"\n")).and_then(|_| w.flush()).map_err(|e| format!("the plugin service stopped reading: {e}"))
    }

    /// Route the service's lines to the calls waiting for them; anything else goes to the log.
    fn read(&self, out: impl Read + Send + 'static, slug: String) {
        let pending = self.pending.clone();
        std::thread::spawn(move || {
            let r = std::io::BufReader::new(out);
            for line in std::io::BufRead::lines(r).map_while(Result::ok) {
                if let Some(rest) = line.strip_prefix("\u{1e}RPREPLY ") {
                    let (id, body) = rest.split_once(' ').unwrap_or((rest, ""));
                    if let Some(tx) = id.parse::<u64>().ok().and_then(|id| pending.lock().remove(&id)) {
                        let _ = tx.send(PipeMsg::Reply(body.to_string()));
                    }
                } else if let Some(rest) = line.strip_prefix("\u{1e}RPHOST ") {
                    let mut parts = rest.splitn(3, ' ');
                    let (call, hid, op) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or("null"));
                    let op: serde_json::Value = serde_json::from_str(op).unwrap_or(serde_json::Value::Null);
                    if let Some(tx) = call.parse::<u64>().ok().and_then(|id| pending.lock().get(&id).cloned()) {
                        let _ = tx.send(PipeMsg::Host(hid.to_string(), op));
                    }
                } else if !line.trim().is_empty() {
                    crate::logs::warning(&format!("plugin:{slug}"), line.trim());
                }
            }
            // The service ended: every waiting call fails now rather than at its time limit.
            pending.lock().clear();
        });
    }

    /// One call: host calls run here, on the thread answering the visitor (as for js plugins).
    fn call(&self, app: &crate::app::App, slug: &str, request: &str) -> Result<String, String> {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending.lock().insert(id, tx);
        let done = |r| {
            self.pending.lock().remove(&id);
            r
        };
        if let Err(e) = self.send(&format!("\u{1e}RPCALL {id} {}", request.replace('\n', " "))) {
            return done(Err(e));
        }
        let deadline = Instant::now() + self.timeout;
        loop {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(PipeMsg::Reply(body)) => return done(Ok(body)),
                Ok(PipeMsg::Host(hid, op)) => {
                    let result = super::host_op(app, slug, &op).to_string();
                    if let Err(e) = self.send(&format!("\u{1e}RPRES {hid} {result}")) {
                        return done(Err(e));
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return done(Err(format!("timed out after {}s", self.timeout.as_secs()))),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return done(Err("the plugin service stopped".into())),
            }
        }
    }
}

/// A Node.js service written with the SDK (`serve: ["node", …]`): it can answer over its pipes.
fn node_service(args: &[String]) -> bool {
    args.first().is_some_and(|a| a == "node" || a.ends_with("/node") || a.ends_with("node.exe"))
}

/// Why a plugin program couldn't start. "Permission denied" alone could be the plugin's folder,
/// the program file, the host's rules or the plugin sandbox: find out which.
fn start_error(args: &[String], dir: &Path, sandboxed: bool, e: std::io::Error) -> String {
    let base = format!("could not start `{}`: {e}", args.join(" "));
    if e.kind() != std::io::ErrorKind::PermissionDenied {
        return base;
    }
    let why = why_denied(args.first().map(String::as_str).unwrap_or(""), dir, sandboxed);
    crate::logs::error("plugins", &format!("{base}. {why}"));
    format!("{base}. {why}")
}

#[cfg(unix)]
fn why_denied(program: &str, dir: &Path, sandboxed: bool) -> String {
    use std::os::unix::ffi::OsStrExt;
    let runnable = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0);
    if !runnable(dir) {
        return format!("This account can't open the plugin's folder {} (check its permissions).", dir.display());
    }
    let prog = Path::new(program);
    if prog.is_absolute() && !runnable(prog) {
        return format!("This account may not run {program} (its file permissions or the host's rules).");
    }
    if !sandboxed {
        return "The host refused to start it (a hosting restriction on running programs).".into();
    }
    // Start the system program alone, outside the sandbox, to tell the two apart: never a file
    // of the plugin's or anything else inside the site (that would run plugin code unsandboxed).
    let site: Vec<PathBuf> = crate::ai::app_ref().map(|a| vec![a.cfg.root.clone(), a.cfg.content_path()]).unwrap_or_default();
    let real = crate::config::real_path(prog).unwrap_or(prog.to_path_buf());
    let outside = prog.is_absolute() && !real.starts_with(dir) && !site.iter().any(|s| real.starts_with(crate::config::real_path(s).unwrap_or(s.clone())));
    if !outside {
        return "The plugin sandbox may have refused it (see Tools › Site Health › This host).".into();
    }
    // Only whether the system lets it start matters: from `/`, with an empty environment (no
    // config the plugin's folder or the site could feed it), stopped at once.
    match Command::new(prog).arg("--version").current_dir("/").env_clear().stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut child) => {
            let _ = child.kill();
            let _ = child.wait();
            format!("{program} starts outside the plugin sandbox, so the sandbox (Landlock file rules or the plugin's cgroup) refused it on this host. Please report it with Tools › Site Health › This host.")
        }
        Err(e) => format!("The host refuses to start {program} at all ({e}), so plugin services using it can't run here."),
    }
}

#[cfg(not(unix))]
fn why_denied(_program: &str, _dir: &Path, _sandboxed: bool) -> String {
    "Check that the program exists and this account may run it.".into()
}

/// The client for a plugin's own service: `timeout` for each call, and up to 8 idle
/// connections kept for reuse (calls come in parallel).
fn service_agent(timeout: Duration) -> ureq::Agent {
    crate::util::http_config().timeout_global(Some(timeout)).max_idle_connections_per_host(8).build().new_agent()
}

/// Whether a call failed because the service couldn't be reached (it may have died), as opposed
/// to the service answering with an error status.
fn unreachable(e: &ureq::Error) -> bool {
    !matches!(e, ureq::Error::StatusCode(_))
}

impl HttpPlugin {
    pub fn start(info: &PluginInfo, sdk: &Path, timeout: u64) -> Result<HttpPlugin, String> {
        let timeout = Duration::from_secs(timeout.max(1));
        let agent = service_agent(timeout);
        if let Some(url) = info.manifest.url.clone().filter(|u| !u.is_empty()) {
            // A vendor's service (remote.rs): it gets every call (with visitor data), so it needs
            // "network"; https and public addresses only (no SSRF into this server's network)
            // unless RP_PLUGIN_LOCAL_URLS=1 (a developer's own service).
            if !super::permissions::has(&info.manifest.permissions, "network") {
                return Err("A plugin served from an address (`url`) needs the “network” permission.".into());
            }
            super::remote::check_url(&url)?;
            let _ = agent;
            let agent = super::remote::agent(timeout);
            return Ok(HttpPlugin {
                url: Mutex::new(url),
                child: Mutex::new(None),
                agent,
                spawn: None,
                sandbox: Mutex::new(None),
                info: None,
                pipe: None,
                call_token: Mutex::new(String::new()),
                launched: Default::default(),
                starting: Mutex::new(()),
                remote: Some(info.slug.clone()),
                spares: Vec::new(),
                busy: Default::default(),
            });
        }
        let serve = info.manifest.serve.clone().filter(|s| !s.is_empty()).ok_or("http plugins need a `url` or a `serve` command")?;
        let piped = !crate::hostcheck::local_tcp_ok();
        if piped && !node_service(&serve) {
            return Err("This host refuses local connections between programs, so this plugin service (runtime \"http\" with a `serve` command) can't run here; Node.js services written with the RustPress SDK can. Use a JavaScript (\"js\") or WebAssembly version of the plugin; Site Health › This host shows what the host allows.".into());
        }
        let port = if piped { 0 } else { free_port()? };
        // `{port}` stays in until each launch: a restart takes a new port.
        let mut args: Vec<String> = serve.iter().map(|a| a.replace("{sdk}", &sdk.display().to_string())).collect();
        // Cap Node's heap unless the plugin set its own.
        if args.first().is_some_and(|a| a == "node" || a.ends_with("/node") || a.ends_with("node.exe")) && !args.iter().any(|a| a.starts_with("--max-old-space-size")) {
            args.insert(1, NODE_HEAP.into());
        }
        let env = vec![
            ("WP_RS_PLUGIN".to_string(), info.slug.clone()),
            ("WP_RS_SDK".to_string(), sdk.display().to_string()),
            ("WP_RS_PLUGIN_DIR".to_string(), info.dir.display().to_string()),
            ("PORT".to_string(), port.to_string()),
            ("WP_RS_MODE".to_string(), if piped { "pipe" } else { "http" }.to_string()),
            // PHP's built-in server answers several requests at once with workers.
            ("PHP_CLI_SERVER_WORKERS".to_string(), if cfg!(test) && one_worker() { "1" } else { "4" }.to_string()),
            // Read once here, not by the SDK on every request of the server.
            ("WP_RS_OWN_PLUGGABLES".to_string(), if info.manifest.entry.as_deref().is_some_and(|e| e.ends_with(".php")) { php_own_pluggables(&info.dir) } else { String::new() }),
        ];
        let mut env = env;
        if let Some(app) = crate::ai::app_ref() {
            // The service answers only requests carrying this (the SDKs check it).
            env.push(("WP_RS_TOKEN".into(), super::host_token(&app, &info.slug)));
            env.extend(site_env(&app));
        }
        if let Some(app) = crate::ai::app_ref() {
            super::sandbox::allowed(&app)?;
        }
        let pipe = piped.then(|| PipeLink { stdin: Mutex::new(None), pending: Default::default(), next: std::sync::atomic::AtomicU64::new(1), timeout });
        let plugin = HttpPlugin {
            url: Mutex::new(format!("http://127.0.0.1:{port}/")),
            child: Mutex::new(None),
            agent,
            spawn: Some((args, info.dir.clone(), env, port)),
            sandbox: Mutex::new(None),
            info: Some((info.clone(), sdk.to_path_buf())),
            pipe,
            call_token: Mutex::new(String::new()),
            launched: Default::default(),
            starting: Mutex::new(()),
            remote: None,
            spares: Vec::new(),
            busy: Default::default(),
        };
        plugin.launch()?;
        Ok(plugin)
    }

    fn launch(&self) -> Result<(), String> {
        let Some((args, dir, env, first_port)) = &self.spawn else { return Ok(()) };
        let secret = crate::util::random_token(40);
        let mut env = env.clone();
        env.push(("WP_RS_CALL_TOKEN".into(), secret.clone()));
        let env = &env;
        if let Some(link) = &self.pipe {
            let args: Vec<String> = args.iter().map(|a| a.replace("{port}", "0")).collect();
            *self.call_token.lock() = secret;
            return self.launch_piped(link, &args, dir, env);
        }
        let again = self.launched.swap(true, std::sync::atomic::Ordering::Relaxed);
        // Try the chosen port, then fresh ones (it may have been taken since it was chosen).
        let mut last_err = String::new();
        for attempt in 0..3 {
            let port = if attempt == 0 && !again { *first_port } else { free_port()? };
            let args: Vec<String> = args.iter().map(|a| a.replace("{port}", &port.to_string())).collect();
            match self.launch_on(&args, dir, env, port) {
                Ok(()) => {
                    // Address and secret change together (post reads both under the url lock),
                    // so the new secret never goes to the old port.
                    let mut url = self.url.lock();
                    *url = format!("http://127.0.0.1:{port}/");
                    *self.call_token.lock() = secret;
                    return Ok(());
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    /// Start the service talking over its pipes (no port), and check it answers.
    fn launch_piped(&self, link: &PipeLink, args: &[String], dir: &Path, env: &[(String, String)]) -> Result<(), String> {
        let mut args = args.to_vec();
        resolve_program(&mut args);
        let sandbox = match &self.info {
            Some((info, sdk)) => sandboxed(info, sdk, &mut args, None)?,
            None => None,
        };
        let mut cmd = Command::new(&args[0]);
        cmd.args(&args[1..]).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let slug = env.iter().find(|(k, _)| k == "WP_RS_PLUGIN").map(|(_, v)| v.clone()).unwrap_or_default();
        clean_env(&mut cmd, &slug);
        for (k, v) in env {
            if k != "PORT" {
                cmd.env(k, v);
            }
        }
        own_process_group(&mut cmd);
        if let Some(p) = &sandbox {
            super::sandbox::attach(&mut cmd, p);
        }
        let boxed = sandbox.is_some();
        *self.sandbox.lock() = sandbox;
        let mut child = cmd.spawn().map_err(|e| start_error(&args, dir, boxed, e))?;
        *link.stdin.lock() = child.stdin.take();
        link.read(child.stdout.take().ok_or("no stdout")?, slug.clone());
        if let Some(err) = child.stderr.take() {
            let source = format!("plugin:{slug}");
            std::thread::spawn(move || {
                for line in std::io::BufRead::lines(std::io::BufReader::new(err)).map_while(Result::ok) {
                    let line = line.trim();
                    if !line.is_empty() {
                        crate::logs::warning(&source, line);
                    }
                }
            });
        }
        *self.child.lock() = Some(child);
        // It answers once its code has loaded: ask what it registers.
        let app = crate::ai::app_ref().ok_or("RustPress isn't running")?;
        link.call(&app, &slug, "{\"kind\":\"describe\",\"args\":[],\"context\":{}}").map(|_| ()).map_err(|e| {
            if let Some(mut c) = self.child.lock().take() {
                end_group(&mut c);
            }
            format!("the plugin service didn't answer over its pipes ({e}). It needs the RustPress SDK's `wp.run()`.")
        })
    }

    fn launch_on(&self, args: &[String], dir: &Path, env: &[(String, String)], port: u16) -> Result<(), String> {
        let mut args = args.to_vec();
        resolve_program(&mut args);
        let sandbox = match &self.info {
            Some((info, sdk)) => sandboxed(info, sdk, &mut args, Some(port))?,
            None => None,
        };
        let mut cmd = Command::new(&args[0]);
        cmd.args(&args[1..]).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        clean_env(&mut cmd, env.iter().find(|(k, _)| k == "WP_RS_PLUGIN").map(|(_, v)| v.as_str()).unwrap_or(""));
        for (k, v) in env {
            cmd.env(k, if k == "PORT" { port.to_string() } else { v.clone() });
        }
        own_process_group(&mut cmd);
        if let Some(p) = &sandbox {
            super::sandbox::attach(&mut cmd, p);
        }
        let boxed = sandbox.is_some();
        *self.sandbox.lock() = sandbox;
        let mut child = cmd.spawn().map_err(|e| start_error(&args, dir, boxed, e))?;
        // Keep the last lines the service printed, to explain a failed start.
        let tail = std::sync::Arc::new(Mutex::new(String::new()));
        if let Some(mut err) = child.stderr.take() {
            let tail = tail.clone();
            let quiet = args.iter().any(|a| a == "-S"); // php -S logs every request
            let source = format!("plugin:{}", env.iter().find(|(k, _)| k == "WP_RS_PLUGIN").map(|(_, v)| v.as_str()).unwrap_or("unknown"));
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = err.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    // PHP's built-in server mixes request lines with PHP errors: keep the errors.
                    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                        let lower = line.to_ascii_lowercase();
                        if lower.contains("fatal error") || lower.contains("parse error") || lower.contains("uncaught") {
                            crate::logs::error(&source, line);
                        } else if lower.contains("php warning") || lower.contains("warning:") || lower.contains("deprecated") || lower.contains("notice:") {
                            crate::logs::warning(&source, line);
                        } else if !quiet {
                            crate::logs::warning(&source, line);
                        }
                    }
                    let mut t = tail.lock();
                    t.push_str(&text);
                    if t.len() > 2000 {
                        let from = t.len() - 2000;
                        let from = (from..t.len()).find(|i| t.is_char_boundary(*i)).unwrap_or(t.len());
                        t.drain(..from);
                    }
                }
            });
        }
        *self.child.lock() = Some(child);
        let started = Instant::now();
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            let exited = self.child.lock().as_mut().and_then(|c| c.try_wait().ok().flatten());
            let explain = || {
                let t = tail.lock();
                let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
                let last = lines[lines.len().saturating_sub(3)..].join(" | ");
                if last.is_empty() {
                    String::new()
                } else {
                    format!(": {last}")
                }
            };
            if let Some(s) = exited {
                self.stop_one();
                return Err(format!("the plugin service exited early ({s}){}", explain()));
            }
            if started.elapsed() > Duration::from_secs(20) {
                self.stop_one();
                return Err(format!("the plugin service did not start listening on port {port}{}", explain()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Something else may have taken the port between choosing and binding it: calls (with
        // visitors' data) must reach the plugin, not another account's program.
        let pid = self.child.lock().as_ref().map(|c| c.id()).unwrap_or(0);
        if let Some(who) = foreign_listener(port, pid) {
            self.stop_one();
            return Err(format!("port {port} is held by another account's program ({who})"));
        }
        Ok(())
    }

    fn post(&self, request: &str, token: &str, render: bool, signed: &[(&'static str, String)]) -> Result<String, ureq::Error> {
        let (url, secret) = {
            let u = self.url.lock();
            (u.clone(), self.call_token.lock().clone())
        };
        if self.remote.is_some() {
            // A vendor never gets the plugin's token in a header: it proves the call with the
            // install's signature; a page waits for it at most RENDER_TIMEOUT.
            let mut req = self.agent.post(&url).header("Content-Type", "application/json");
            if render {
                req = req.config().timeout_global(Some(super::remote::RENDER_TIMEOUT)).build();
            }
            for (k, v) in signed {
                req = req.header(*k, v);
            }
            let mut resp = req.send(request)?;
            return Ok(resp.body_mut().read_to_string().unwrap_or_default());
        }
        let token = if secret.is_empty() { token } else { secret.as_str() };
        let mut resp = self.agent.post(&url).header("Content-Type", "application/json").header("X-WP-RS-Token", token).send(request)?;
        // At most 10 MB (more reads as an empty answer).
        Ok(resp.body_mut().read_to_string().unwrap_or_default())
    }

    /// The same service started again on other ports (php_services).
    pub fn with_spares(mut self, spares: Vec<HttpPlugin>) -> HttpPlugin {
        self.spares = spares;
        self
    }

    /// One call. `render`: answering while a page is built (filters, actions, shortcodes,
    /// blocks), where a vendor's service gets a short time limit.
    /// `signed`: a remote plugin's signature headers (remote::signed_headers).
    pub fn call(&self, request: &str, token: &str, render: bool, signed: &[(&'static str, String)]) -> Result<String, String> {
        use std::sync::atomic::Ordering::{AcqRel, Acquire};
        if self.spares.is_empty() {
            return self.call_one(request, token, render, signed);
        }
        // An idle copy; all busy: the first one (its server queues the call).
        let copy = std::iter::once(self).chain(self.spares.iter()).find(|c| c.busy.compare_exchange(0, 1, AcqRel, Acquire).is_ok()).unwrap_or_else(|| {
            self.busy.fetch_add(1, AcqRel);
            self
        });
        let _busy = Busy(&copy.busy);
        copy.call_one(request, token, render, signed)
    }

    fn call_one(&self, request: &str, token: &str, render: bool, signed: &[(&'static str, String)]) -> Result<String, String> {
        if let Some(slug) = &self.remote {
            // An unreachable vendor is skipped for a while: pages don't wait for it each time.
            if super::remote::is_down(slug) {
                return Err(format!("{} isn't answering; skipped for now", self.url.lock()));
            }
            let asked = std::time::Instant::now();
            return match self.post(request, token, render, signed) {
                Ok(body) => {
                    // Slow on a page (over half the limit) three times in a row: skipped for a
                    // while too, so a page with many of its calls doesn't add up the waits.
                    if render && asked.elapsed() > super::remote::RENDER_TIMEOUT / 2 {
                        super::remote::mark_slow(slug);
                    } else {
                        super::remote::mark_up(slug);
                    }
                    Ok(body)
                }
                Err(e) => {
                    if unreachable(&e) {
                        super::remote::mark_down(slug);
                    }
                    Err(format!("request to {} failed: {e}", self.url.lock()))
                }
            };
        }
        if let Some(link) = &self.pipe {
            let dead = self.child.lock().as_mut().map(|c| matches!(c.try_wait(), Ok(Some(_)))).unwrap_or(true);
            if dead {
                self.relaunch()?;
            }
            let app = crate::ai::app_ref().ok_or("RustPress isn't running")?;
            let slug = self.info.as_ref().map(|(i, _)| i.slug.clone()).unwrap_or_default();
            return link.call(&app, &slug, request);
        }
        match self.post(request, token, false, &[]) {
            Ok(body) => Ok(body),
            Err(t) if self.spawn.is_some() && unreachable(&t) => {
                // The service may have died: restart it once and retry.
                let dead = self.child.lock().as_mut().map(|c| matches!(c.try_wait(), Ok(Some(_)))).unwrap_or(true);
                if dead {
                    self.relaunch()?;
                    return self.post(request, token, false, &[]).map_err(|e| format!("request to {} failed after restart: {e}", self.url.lock()));
                }
                Err(format!("request to {} failed: {t}", self.url.lock()))
            }
            Err(e) => Err(format!("request to {} failed: {e}", self.url.lock())),
        }
    }

    /// Start a service that stopped again. A start that fails counts toward turning the plugin off
    /// (health.rs: 3 within 10 minutes, never for a visitor's request failing).
    fn relaunch(&self) -> Result<(), String> {
        let _one = self.starting.lock();
        // Another call restarted it while this one waited.
        if self.child.lock().as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
            return Ok(());
        }
        // The old service's workers go first: left running, they would outlive deactivation and
        // raise the next start's process limit (it counts this user's processes) by ~256 a time.
        self.stop_one();
        self.launch().inspect_err(|e| super::health::start_failed_in_call(self.info.as_ref().map(|(i, _)| i.slug.as_str()).unwrap_or(""), e))
    }

    /// Memory used by the service and its workers, in MB (Linux; None elsewhere or when not running).
    pub fn memory_mb(&self) -> Option<u64> {
        let all: Vec<u64> = std::iter::once(self.memory_one()).chain(self.spares.iter().map(|c| c.memory_one())).flatten().collect();
        (!all.is_empty()).then(|| all.iter().sum())
    }

    fn memory_one(&self) -> Option<u64> {
        if let Some(mb) = self.sandbox.lock().as_ref().and_then(|p| p.memory_mb()) {
            return Some(mb);
        }
        let pid = self.child.lock().as_ref()?.id();
        group_rss_mb(pid)
    }

    /// Restart a managed service (used by the memory watchdog).
    pub fn restart(&self) -> Result<(), String> {
        if self.spawn.is_none() {
            return Err("an external service can't be restarted from here".into());
        }
        for c in &self.spares {
            let _one = c.starting.lock();
            c.stop_one();
            c.launch()?;
        }
        let _one = self.starting.lock();
        self.stop_one();
        self.launch()
    }

    /// Stop the service and every process it started (PHP's built-in server forks workers).
    pub fn stop(&self) {
        for c in &self.spares {
            c.stop_one();
        }
        self.stop_one();
    }

    fn stop_one(&self) {
        if let Some(mut c) = self.child.lock().take() {
            end_group(&mut c);
        }
        if let Some(p) = self.sandbox.lock().as_ref() {
            p.kill_all();
        }
    }
}

/// The OS sandbox for a plugin's program (sandbox.rs), refusing to start without one unless the
/// owner allowed it. The interpreter is run from its real file (shims need what the sandbox hides).
fn sandboxed(info: &PluginInfo, sdk: &Path, command: &mut [String], bind_port: Option<u16>) -> Result<Option<std::sync::Arc<super::sandbox::Prepared>>, String> {
    // Never skipped when the system can sandbox: without the app (it isn't known yet) the
    // defaults apply, and without a sandbox the owner's permission can't be read, so it's refused.
    let app = crate::ai::app_ref();
    if !super::sandbox::status().available() {
        return match &app {
            Some(app) => super::sandbox::allowed(app).map(|_| None),
            None => Err(super::sandbox::failed_message(&info.slug)),
        };
    }
    let program = command.first().cloned().unwrap_or_default();
    super::sandbox::check_program(&program, &info.dir)?;
    let memory_mb = app.as_ref().map(|a| a.cfg.plugin_memory_mb).unwrap_or(256);
    let spec = super::sandbox::Spec { slug: &info.slug, dir: &info.dir, sdk, program: &program, bind_port, memory_mb };
    let p = super::sandbox::prepare(&spec).ok_or_else(|| super::sandbox::failed_message(&info.slug))?;
    if let (Some(real), Some(first)) = (&p.program, command.first_mut()) {
        if !first.starts_with("./") {
            *first = real.clone();
        }
    }
    Ok(Some(p))
}

/// Make `dir` (in a plugin's own temp folder) and keep it to the server's user. The plugin can
/// write there, so it may have put a link in its place: a link is refused, and the mode is set on
/// the opened folder (fchmod), never through a path that could point elsewhere.
fn private_dir(dir: &Path) -> bool {
    let _ = std::fs::create_dir(dir).or_else(|_| std::fs::create_dir_all(dir.parent().unwrap_or(dir)).and_then(|_| std::fs::create_dir(dir)));
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.file_type().is_dir() => {}
        _ => return false,
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let Ok(f) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir) else { return false };
        f.set_permissions(std::fs::Permissions::from_mode(0o700)).is_ok()
    }
    #[cfg(not(unix))]
    true
}

/// Run the service in its own process group, so stopping it stops its workers too, and ask
/// Linux to end it if RustPress itself goes away.
fn own_process_group(cmd: &mut Command) {
    #[cfg(not(unix))]
    let _ = cmd;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                limit_resources();
                #[cfg(target_os = "linux")]
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }
}

/// Ask the whole process group to stop, then force it after half a second.
fn end_group(c: &mut Child) {
    #[cfg(unix)]
    unsafe {
        let pgid = c.id() as i32;
        libc::kill(-pgid, libc::SIGTERM);
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = c.try_wait() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        libc::kill(-pgid, libc::SIGKILL);
    }
    let _ = c.kill();
    let _ = c.wait();
}

impl Drop for HttpPlugin {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The account holding a listening socket on 127.0.0.1:`port` that isn't ours, from
/// /proc/net/tcp (Linux; None elsewhere or when every listener is ours).
#[cfg_attr(windows, allow(dead_code))]
fn listener_uid(port: u16) -> Option<u32> {
    let want = format!(":{port:04X}");
    ["/proc/net/tcp", "/proc/net/tcp6"].iter().filter_map(|f| std::fs::read_to_string(f).ok()).find_map(|t| {
        t.lines().skip(1).find_map(|l| {
            let c: Vec<&str> = l.split_whitespace().collect();
            // local address, state 0A (listening), uid
            (c.len() > 7 && c[1].ends_with(&want) && c[3] == "0A").then(|| c[7].parse::<u32>().ok()).flatten().filter(|u| *u != own_uid())
        })
    })
}

/// Another account's program listening on 127.0.0.1:`port`, described; None when every listener
/// is ours (`pid` is the service we started).
fn foreign_listener(port: u16, pid: u32) -> Option<String> {
    #[cfg(windows)]
    {
        windows_listener(port, pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        listener_uid(port).map(|u| format!("uid {u}"))
    }
}

/// Windows has no /proc: the listeners' process ids from `netstat`, and for one that isn't the
/// service itself (a wrapper's child), its account from `tasklist` (another account's shows N/A).
#[cfg(windows)]
fn windows_listener(port: u16, pid: u32) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let run = |cmd: &str, args: &[&str]| {
        std::process::Command::new(cmd).args(args).creation_flags(NO_WINDOW).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let Some(table) = run("netstat", &["-ano", "-p", "TCP"]) else {
        return Some("its owner could not be checked: netstat failed".into());
    };
    let me = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
    netstat_listeners(&table, port).into_iter().filter(|p| *p != pid).find_map(|p| {
        let user = run("tasklist", &["/FI", &format!("PID eq {p}"), "/V", "/FO", "CSV", "/NH"]).and_then(|t| tasklist_user(&t));
        match user {
            Some(u) if u.eq_ignore_ascii_case(&me) => None,
            u => Some(format!("process {p}, {}", u.unwrap_or_else(|| "account unknown".into()))),
        }
    })
}

/// Process ids listening on `port` in `netstat -ano -p TCP` output. A listening row's remote
/// address ends in `:0` (the state word is translated, so it isn't read).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn netstat_listeners(table: &str, port: u16) -> Vec<u32> {
    let want = format!(":{port}");
    table
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split_whitespace().collect();
            (c.len() >= 5 && c[0].eq_ignore_ascii_case("TCP") && c[1].ends_with(&want) && c[2].ends_with(":0")).then(|| c[c.len() - 1].parse().ok()).flatten()
        })
        .collect()
}

/// The account (`DOMAIN\user`) in `tasklist /V /FO CSV /NH` output; None for N/A or nothing.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn tasklist_user(csv: &str) -> Option<String> {
    let line = csv.lines().find(|l| l.starts_with('"'))?;
    let cols: Vec<&str> = line.trim().trim_matches('"').split("\",\"").collect();
    cols.get(6).map(|u| u.to_string()).filter(|u| !u.is_empty() && u != "N/A")
}

fn own_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no preconditions and can't fail.
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

fn free_port() -> Result<u16, String> {
    // Windows gives outgoing connections the same dynamic range (49152-65535) that binding port 0
    // picks from, and Hyper-V, WSL and Docker reserve blocks of it, so PHP's server often can't
    // listen on a port that was free a moment earlier ("Failed to listen ... (reason: ?)"). Pick
    // one below that range there.
    #[cfg(windows)]
    for _ in 0..20 {
        let port = 20000 + rand::random::<u16>() % 10000;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Ok(port);
        }
    }
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(l.local_addr().map_err(|e| e.to_string())?.port())
}

/// Resident memory of a process group (the service and the workers it forked), in MB.
#[cfg(target_os = "linux")]
fn group_rss_mb(pgid: u32) -> Option<u64> {
    let page = 4096u64;
    let mut total = 0u64;
    for e in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
        // Fields after the command name (which is in parentheses and may contain spaces).
        let Some(rest) = stat.rsplit_once(')').map(|(_, r)| r) else { continue };
        let pgrp: u32 = rest.split_whitespace().nth(2).and_then(|v| v.parse().ok()).unwrap_or(0);
        if pgrp != pgid && pid != pgid {
            continue;
        }
        let rss_pages: u64 = std::fs::read_to_string(e.path().join("statm")).ok().and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse().ok())).unwrap_or(0);
        total += rss_pages * page;
    }
    Some(total / (1 << 20))
}

#[cfg(not(target_os = "linux"))]
fn group_rss_mb(_pgid: u32) -> Option<u64> {
    None
}

/// What plugin runtimes this server has, for agents choosing a plugin's language: each one's
/// version, or how to install it. Checked at most every 10 minutes.
pub fn runtimes_report() -> String {
    static CACHE: std::sync::LazyLock<parking_lot::Mutex<Option<(std::time::Instant, String)>>> = std::sync::LazyLock::new(Default::default);
    if let Some((at, r)) = CACHE.lock().as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(600) {
            return r.clone();
        }
    }
    let first_line = |cmd: &str, args: &[&str]| -> Option<String> {
        let o = std::process::Command::new(cmd).args(args).stdin(std::process::Stdio::null()).output().ok().filter(|o| o.status.success())?;
        let t = if o.stdout.is_empty() { o.stderr } else { o.stdout };
        String::from_utf8_lossy(&t).lines().next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
    };
    let php = php();
    let php_v = first_line(&php, &["-v"]);
    let php_curl = php_v.is_some() && first_line(&php, &["-r", "echo function_exists('curl_init') ? 'yes' : 'no';"]).as_deref() == Some("yes");
    let py = crate::ai::which("python3").and_then(|p| first_line(&p, &["--version"]));
    let node = crate::ai::which("node").and_then(|p| first_line(&p, &["--version"]));
    let node_ok = node.as_deref().and_then(|v| v.trim_start_matches('v').split('.').next()?.parse::<u32>().ok()).is_some_and(|m| m >= 18);
    let (cargo, target, bwrap) = crate::ai::wasm_build::toolchain();
    let mut out = String::from("Plugin runtimes on this server (choose among these; fastest first):\n");
    out.push_str("- js (sandboxed JavaScript): built in, always available. Fastest for page work, fully isolated.\n");
    out.push_str(&format!(
        "- wasm (Rust): runs built in; building here {}\n",
        if cargo && target && bwrap {
            "works (cargo, the WebAssembly target and the build sandbox are installed).".to_string()
        } else {
            format!(
                "needs {}. {}",
                [(!cargo).then_some("Rust (cargo)"), (cargo && !target).then_some("the wasm32-unknown-unknown target"), (!bwrap).then_some("bubblewrap (apt install bubblewrap)")]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", "),
                crate::ai::wasm_build::INSTALL_HELP
            )
        }
    ));
    out.push_str(&match &php_v {
        Some(v) => {
            format!("- php: {v}{}\n", if php_curl { " (with curl: core calls reuse one connection)" } else { " (no curl extension: each core call opens a connection; install php-curl for speed)" })
        }
        None => "- php: not installed. On Debian/Ubuntu the server admin runs `sudo apt install php-cli php-curl`.\n".into(),
    });
    out.push_str(&match &py {
        Some(v) => format!("- python: {v}\n"),
        None => "- python: not installed. On Debian/Ubuntu: `sudo apt install python3`.\n".into(),
    });
    out.push_str(&match (&node, node_ok) {
        (Some(v), true) => format!("- node (http services): {v}\n"),
        (Some(v), false) => format!("- node (http services): {v} is too old; Node 18 or later is needed (https://nodejs.org or the distribution's nodejs 18+).\n"),
        _ => "- node (http services): not installed. Node 18+ from https://nodejs.org or the distribution's packages.\n".into(),
    });
    *CACHE.lock() = Some((std::time::Instant::now(), out.clone()));
    out
}

#[cfg(test)]
mod listener_tests {
    /// netstat's listening rows for the port (state word in any language), and tasklist's account.
    #[test]
    fn windows_listener_tables_read() {
        let table = "\r\nActive Connections\r\n\r\n  Proto  Local Address          Foreign Address        State           PID\r\n  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING       1060\r\n  TCP    127.0.0.1:23456        0.0.0.0:0              ABH\u{d6}REN         4242\r\n  TCP    127.0.0.1:23456        127.0.0.1:50000        ESTABLISHED     4242\r\n  TCP    127.0.0.1:50000        127.0.0.1:23456        ESTABLISHED     77\r\n  TCP    [::]:23456             [::]:0                 LISTENING       99\r\n  TCP    127.0.0.1:123456       0.0.0.0:0              LISTENING       5\r\n";
        assert_eq!(super::netstat_listeners(table, 23456), vec![4242, 99]);
        assert_eq!(super::netstat_listeners(table, 2345), Vec::<u32>::new());
        let csv = "\"php.exe\",\"4242\",\"Console\",\"1\",\"25,000 K\",\"Running\",\"PC\\ana\",\"0:00:00\",\"N/A\"\r\n";
        assert_eq!(super::tasklist_user(csv).as_deref(), Some("PC\\ana"));
        let other = "\"php.exe\",\"99\",\"Services\",\"0\",\"25,000 K\",\"Unknown\",\"N/A\",\"0:00:00\",\"N/A\"\r\n";
        assert_eq!(super::tasklist_user(other), None);
        assert_eq!(super::tasklist_user("INFO: No tasks are running which match the specified criteria.\r\n"), None);
    }
}

#[cfg(all(test, unix))]
mod tests {
    /// A port our own program listens on passes the owner check; nothing is said of a free one.
    #[test]
    fn port_owner_check_passes_our_own_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert_eq!(super::listener_uid(port), None);
        if let Ok(t) = std::fs::read_to_string("/proc/net/tcp") {
            assert!(t.contains(&format!(":{port:04X}")), "the listener isn't in /proc/net/tcp");
        }
    }

    #[test]
    fn service_calls() {
        let agent = super::service_agent(std::time::Duration::from_secs(5));
        assert_eq!(agent.config().max_idle_connections_per_host(), 8);
        assert!(agent.config().proxy().is_none());
        assert_eq!(agent.config().timeouts().global, Some(std::time::Duration::from_secs(5)));
        let (port, _) = crate::util::test_server("127.0.0.1", |n, head| match n {
            0 if head.to_ascii_lowercase().contains("x-wp-rs-token: tok") && head.to_ascii_lowercase().contains("content-type: application/json") => {
                "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}".into()
            }
            1 => "HTTP/1.1 500 Oops\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope".into(),
            _ => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", (10 << 20) + 1, "a".repeat((10 << 20) + 1)),
        });
        let p = super::HttpPlugin {
            url: parking_lot::Mutex::new(format!("http://127.0.0.1:{port}/")),
            child: parking_lot::Mutex::new(None),
            agent,
            spawn: None,
            sandbox: parking_lot::Mutex::new(None),
            info: None,
            pipe: None,
            call_token: parking_lot::Mutex::new(String::new()),
            launched: Default::default(),
            starting: parking_lot::Mutex::new(()),
            remote: None,
            spares: Vec::new(),
            busy: Default::default(),
        };
        assert_eq!(p.post("{}", "tok", false, &[]).unwrap(), "{\"ok\":true}");
        // An error status is the service answering: no restart.
        let e = p.post("{}", "tok", false, &[]).unwrap_err();
        assert!(matches!(e, ureq::Error::StatusCode(500)) && !super::unreachable(&e));
        // More than 10 MB reads as an empty answer.
        assert_eq!(p.post("{}", "tok", false, &[]).unwrap(), "");
        // Nothing listening: the service is gone, so a managed one is restarted.
        *p.url.lock() = "http://127.0.0.1:9/".into();
        assert!(super::unreachable(&p.post("{}", "tok", false, &[]).unwrap_err()));
    }

    /// PHP stops with a fatal error on a relative or (Windows) non-ANSI opcache.file_cache, so
    /// such a folder is left out (issue #26).
    #[test]
    fn file_cache_needs_a_full_path() {
        assert!(!super::file_cache_usable(std::path::Path::new("site/rp-content/cache/plugin-tmp/hello/opcache")));
        let full = std::env::temp_dir().join("rp-plugin-tmp/hello/opcache");
        assert!(super::file_cache_usable(&full));
        assert_eq!(super::file_cache_usable(&std::env::temp_dir().join("café/opcache")), !cfg!(windows));
    }

    /// The opcache folder in a plugin's temp folder: a link the plugin put there is refused, not
    /// followed to chmod whatever it points at (audit 2026-12).
    #[test]
    fn private_dir_refuses_links() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("rp-privdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let target = root.join("elsewhere");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&target, root.join("opcache")).unwrap();
        assert!(!super::private_dir(&root.join("opcache")));
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        assert!(super::private_dir(&root.join("real/opcache")));
        assert_eq!(std::fs::metadata(root.join("real/opcache")).unwrap().permissions().mode() & 0o777, 0o700);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod pluggable_tests {
    /// The core's list is the SDK's, and its scan finds a plugin's own pluggables once.
    #[test]
    fn own_pluggables_are_found_once() {
        let sdk = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/bundled/sdk/php/rp/pluggable.php")).unwrap();
        let line = sdk.lines().find(|l| l.starts_with("const __WPRS_PLUGGABLE")).unwrap();
        let names: Vec<&str> = line.split('\'').skip(1).step_by(2).collect();
        assert_eq!(names, super::PHP_PLUGGABLES, "same list as the PHP SDK");
        let dir = std::env::temp_dir().join(format!("rp-pluggables-{}", crate::util::random_token(6)));
        std::fs::create_dir_all(dir.join("inc")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        std::fs::write(dir.join("main.php"), "<?php\nfunction wp_mail( $to ) {}\nfunction shop_mail() {}").unwrap();
        std::fs::write(dir.join("inc/user.php"), "<?php if ( ! function_exists( 'get_userdata' ) ) { function  &GET_USERDATA ( $id ) {} }").unwrap();
        std::fs::write(dir.join("node_modules/x.php"), "<?php function wp_logout() {}").unwrap();
        // Not its own functions: methods, comments, strings.
        std::fs::write(
            dir.join("inc/cls.php"),
            "<?php\nclass Auth { public function is_user_logged_in() { $f = function () {}; } static function wp_rand() {} }\n// function wp_redirect( $to ) {}\n/* function wp_create_nonce() */ $s = 'function wp_verify_nonce('; $c = new class { function get_user_by() {} };",
        )
        .unwrap();
        // Hidden folders don't (nor does the change stamp).
        std::fs::create_dir_all(dir.join(".inc")).unwrap();
        std::fs::write(dir.join(".inc/x.php"), "<?php function wp_redirect() {}").unwrap();
        // Deeper folders count (an entry in src/ requiring includes/).
        std::fs::create_dir_all(dir.join("includes/test")).unwrap();
        std::fs::write(dir.join("includes/test/m.php"), "<?php function wp_logout() {}").unwrap();
        // A huge file of junk is skipped, not read (the server's own memory).
        std::fs::write(dir.join("blob.php"), vec![0xFFu8; 3 << 20]).unwrap();
        assert_eq!(super::php_own_pluggables(&dir), "get_userdata,wp_logout,wp_mail");
        // Declarations after HTML with apostrophes, heredocs, backticks or attributes still count;
        // `class` in HTML or a heredoc isn't a class.
        for src in [
            "<?php ?>\n<p>Don't have an account?</p>\n<?php\nfunction wp_mail($t){}",
            "<?php\n$t = <<<EOT\nIt's {\nEOT;\nfunction wp_mail($t){}",
            "<?php\n$t = <<<'EOT'\n  It's\n  EOT;\nfunction wp_mail($t){}",
            "<?php\n$x = `echo it's`;\nfunction wp_mail($t){}",
            "<?php\n#[\\JetBrains\\PhpStorm\\Pure] function wp_mail($t){}",
            "<div class=\"wrap\"></div>\n<?php if (!function_exists('wp_mail')) { function wp_mail($t){} }",
            "<?php class A { function m() { $h = <<<X\n{ class\nX;\n } }\nfunction wp_mail($t){}",
            "<?php // a comment ?><?php function wp_mail($t){}",
        ] {
            assert_eq!(super::scan_pluggables_in(src.as_bytes()), vec!["wp_mail".to_string()], "{src}");
        }
        // Read once: a change shows after the plugin loads again.
        std::fs::write(dir.join("late.php"), "<?php function wp_rand() {}").unwrap();
        assert_eq!(super::php_own_pluggables(&dir), "get_userdata,wp_logout,wp_mail");
        super::forget_pluggables(&dir);
        assert_eq!(super::php_own_pluggables(&dir), "get_userdata,wp_logout,wp_mail,wp_rand");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod env_tests {
    /// Windows spells SystemRoot, windir and Path its own way; they must still reach plugin
    /// programs (PHP's curl stopped with "Unable to start curl module" without SystemRoot).
    #[test]
    fn windows_names_are_kept_in_any_case() {
        for name in ["SystemRoot", "windir", "Path", "ComSpec", "TEMP", "USERPROFILE", "LC_ALL"] {
            assert!(super::kept(name, true), "{name}");
        }
        assert!(!super::kept("RP_DATABASE_URL", true) && !super::kept("AWS_SECRET_ACCESS_KEY", true));
        // Unix names are case-sensitive.
        assert!(super::kept("PATH", false) && !super::kept("Path", false) && !super::kept("RP_DATABASE_URL", false));
    }

    /// Every allowed folder reaches PHP on Windows, where `;` would start an ini comment (#26).
    #[test]
    fn every_basedir_folder_reaches_php() {
        let dirs = [r"C:\site\rp-content\plugins\zz".to_string(), r"C:\site\sdk".to_string()];
        assert_eq!(super::basedir(&dirs, true), r#"open_basedir="C:\site\rp-content\plugins\zz;C:\site\sdk""#);
        assert_eq!(super::basedir(&["/a".to_string(), "/b".to_string()], false), "open_basedir=/a:/b");
        // PHP itself reads the quoted list whole (here with `:`, as this system separates).
        if let Ok(php) = std::env::var("RP_PHP") {
            let out = std::process::Command::new(php).args(["-n", "-d", "open_basedir=\"/a:/b;/c\"", "-r", "echo ini_get('open_basedir');"]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), "/a:/b;/c");
        }
    }
}
