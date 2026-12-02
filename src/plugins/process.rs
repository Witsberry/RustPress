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
    let sep = if cfg!(windows) { ";" } else { ":" };
    vec![
        "-d".into(),
        "disable_functions=exec,passthru,shell_exec,system,proc_open,popen,proc_nice,pcntl_exec,pcntl_fork,pcntl_signal,pcntl_alarm,putenv,dl,mail,posix_kill,posix_setuid,posix_setgid,posix_setsid,apache_setenv,ini_alter".into(),
        "-d".into(),
        "ffi.enable=0".into(),
        "-d".into(),
        format!("open_basedir={}", allowed.join(sep)),
        "-d".into(),
        "allow_url_include=0".into(),
        "-d".into(),
        format!("sys_temp_dir={tmp}"),
        "-d".into(),
        format!("upload_tmp_dir={tmp}"),
    ]
}

/// Environment variables a plugin program keeps from the server's own (the rest, such as
/// database addresses or keys set for RustPress, isn't passed on).
const ENV_KEEP: &[&str] = &["PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "LC_ALL", "LC_CTYPE", "TZ", "TMPDIR", "TEMP", "TMP", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC", "PATHEXT", "NODE_PATH", "PYTHONPATH", "PHPRC", "PHP_INI_SCAN_DIR", "SSL_CERT_FILE", "SSL_CERT_DIR"];

/// Version managers' settings (their `node`/`python`/`php` shims need them).
const ENV_KEEP_PREFIX: &[&str] = &["LC_", "XDG_", "FNM_", "NVM_", "ASDF_", "VOLTA_", "PYENV_", "RBENV_", "PHPENV_", "MISE_", "LERD_"];

/// Start from an empty environment with only ENV_KEEP and ENV_KEEP_PREFIX.
fn clean_env(cmd: &mut Command, _slug: &str) {
    cmd.env_clear();
    for (k, v) in std::env::vars_os() {
        let Some(name) = k.to_str() else { continue };
        if ENV_KEEP.contains(&name) || ENV_KEEP_PREFIX.iter().any(|p| name.starts_with(p)) {
            cmd.env(&k, v);
        }
    }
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

fn env_for(cmd: &mut Command, info: &PluginInfo, sdk: &Path) {
    clean_env(cmd, &info.slug);
    // Where uploads live, for storage plugins (S3, R2…) that copy them.
    if let Some(app) = crate::ai::app_ref() {
        cmd.env("RP_UPLOADS_DIR", app.cfg.uploads_dir()).env("RP_UPLOADS_URL", crate::media::local_uploads_url(&app));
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
            if std::fs::create_dir_all(&dir).is_ok() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
                }
                s.push(format!("opcache.file_cache={}", dir.display()));
            }
        }
    }
    if let Some(app) = app {
        s.extend(app.cfg.php_options.iter().filter(|o| o.contains('=') && !o.contains(['\n', '\r'])).cloned());
    }
    s.into_iter().flat_map(|x| ["-d".to_string(), x]).collect()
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
            crate::logs::warning("plugins", &format!("PHP: only wrapper scripts found ({}); PHP plugins run one call at a time. Set php_binary in rp-config.toml to a real PHP program for speed.", skipped.join(", ")));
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
    Some(vec![
        php(),
        "-d".into(),
        "auto_prepend_file={sdk}/php/wp-plugin.php".into(),
        "-d".into(),
        "display_errors=stderr".into(),
        "-d".into(),
        PHP_MEMORY.into(),
    ]
    .into_iter()
    .chain(php_guard(&info.dir, sdk, &info.slug))
    .chain(php_ini(None))
    .chain(["-S".into(), "127.0.0.1:{port}".into(), entry])
    .collect())
}

pub struct StdioPlugin {
    info: PluginInfo,
    command: Vec<String>,
    sdk: PathBuf,
    timeout: Duration,
    sandbox: Option<std::sync::Arc<super::sandbox::Prepared>>,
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
        Ok(StdioPlugin { info: info.clone(), command, sdk: sdk.to_path_buf(), timeout: Duration::from_secs(timeout.max(1)), sandbox })
    }

    pub fn call(&self, request: &str, token: &str, api_base: &str) -> Result<String, String> {
        let mut cmd = Command::new(&self.command[0]);
        cmd.args(&self.command[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        env_for(&mut cmd, &self.info, &self.sdk);
        own_process_group(&mut cmd);
        if let Some(p) = &self.sandbox {
            super::sandbox::attach(&mut cmd, p);
        }
        cmd.env("WP_RS_TOKEN", token).env("WP_RS_API", api_base).env("WP_RS_MODE", "stdio").env("RP_TOKEN", token).env("RP_API", api_base).env("RP_MODE", "stdio");
        let mut child = cmd.spawn().map_err(|e| format!("could not start `{}`: {e}", self.command.join(" ")))?;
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
}

impl HttpPlugin {
    pub fn start(info: &PluginInfo, sdk: &Path, timeout: u64) -> Result<HttpPlugin, String> {
        let timeout = Duration::from_secs(timeout.max(1));
        let agent = ureq::AgentBuilder::new().timeout(timeout).max_idle_connections_per_host(8).build();
        if let Some(url) = info.manifest.url.clone().filter(|u| !u.is_empty()) {
            // A service elsewhere: it gets every call (with the plugin's token and visitor
            // data), so it needs "network", and only public addresses are reached (no SSRF into
            // this server's network) unless RP_PLUGIN_LOCAL_URLS=1 (a developer's own service).
            if !super::permissions::has(&info.manifest.permissions, "network") {
                return Err("A plugin served from an address (`url`) needs the “network” permission.".into());
            }
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err("The plugin's `url` must be an http(s) address.".into());
            }
            let agent = if crate::config::env("RP_PLUGIN_LOCAL_URLS", "WP_RS_PLUGIN_LOCAL_URLS").is_some_and(|v| v == "1") {
                agent
            } else {
                crate::util::public_http_with(timeout.as_secs().max(1), 0)
            };
            return Ok(HttpPlugin { url: Mutex::new(url), child: Mutex::new(None), agent, spawn: None, sandbox: Mutex::new(None), info: None });
        }
        let serve = info.manifest.serve.clone().filter(|s| !s.is_empty()).ok_or("http plugins need a `url` or a `serve` command")?;
        if !crate::hostcheck::local_tcp_ok() {
            return Err("This host refuses local connections between programs, so a plugin service (runtime \"http\" with a `serve` command) can't run here. Use a JavaScript (\"js\") or WebAssembly version of the plugin; Site Health › This host shows what the host allows.".into());
        }
        let port = free_port()?;
        let mut args: Vec<String> = serve.iter().map(|a| a.replace("{port}", &port.to_string()).replace("{sdk}", &sdk.display().to_string())).collect();
        // Cap Node's heap unless the plugin set its own.
        if args.first().is_some_and(|a| a == "node" || a.ends_with("/node") || a.ends_with("node.exe")) && !args.iter().any(|a| a.starts_with("--max-old-space-size")) {
            args.insert(1, NODE_HEAP.into());
        }
        let env = vec![
            ("WP_RS_PLUGIN".to_string(), info.slug.clone()),
            ("WP_RS_SDK".to_string(), sdk.display().to_string()),
            ("WP_RS_PLUGIN_DIR".to_string(), info.dir.display().to_string()),
            ("PORT".to_string(), port.to_string()),
            ("WP_RS_MODE".to_string(), "http".to_string()),
            // PHP's built-in server answers several requests at once with workers.
            ("PHP_CLI_SERVER_WORKERS".to_string(), "4".to_string()),
        ];
        let mut env = env;
        if let Some(app) = crate::ai::app_ref() {
            // The service answers only requests carrying this (the SDKs check it).
            env.push(("WP_RS_TOKEN".into(), super::host_token(&app, &info.slug)));
            env.push(("RP_UPLOADS_DIR".into(), app.cfg.uploads_dir().to_string_lossy().to_string()));
            env.push(("RP_UPLOADS_URL".into(), crate::media::local_uploads_url(&app)));
        }
        if let Some(app) = crate::ai::app_ref() {
            super::sandbox::allowed(&app)?;
        }
        let plugin = HttpPlugin { url: Mutex::new(format!("http://127.0.0.1:{port}/")), child: Mutex::new(None), agent, spawn: Some((args, info.dir.clone(), env, port)), sandbox: Mutex::new(None), info: Some((info.clone(), sdk.to_path_buf())) };
        plugin.launch()?;
        Ok(plugin)
    }

    fn launch(&self) -> Result<(), String> {
        let Some((args, dir, env, first_port)) = &self.spawn else { return Ok(()) };
        // Try the chosen port, then once more on a fresh one (the first may have been taken).
        let mut last_err = String::new();
        for attempt in 0..2 {
            let port = if attempt == 0 { *first_port } else { free_port()? };
            let args: Vec<String> = args.iter().map(|a| a.replace(&format!(":{first_port}"), &format!(":{port}"))).collect();
            match self.launch_on(&args, dir, env, port) {
                Ok(()) => {
                    *self.url.lock() = format!("http://127.0.0.1:{port}/");
                    return Ok(());
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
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
        *self.sandbox.lock() = sandbox;
        let mut child = cmd.spawn().map_err(|e| format!("could not start `{}`: {e}", args.join(" ")))?;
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
                if last.is_empty() { String::new() } else { format!(": {last}") }
            };
            if let Some(s) = exited {
                self.stop();
                return Err(format!("the plugin service exited early ({s}){}", explain()));
            }
            if started.elapsed() > Duration::from_secs(20) {
                self.stop();
                return Err(format!("the plugin service did not start listening on port {port}{}", explain()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn post(&self, request: &str, token: &str) -> Result<String, ureq::Error> {
        let url = self.url.lock().clone();
        let resp = self.agent.post(&url).set("Content-Type", "application/json").set("X-WP-RS-Token", token).send_string(request)?;
        Ok(resp.into_string().unwrap_or_default())
    }

    pub fn call(&self, request: &str, token: &str) -> Result<String, String> {
        match self.post(request, token) {
            Ok(body) => Ok(body),
            Err(ureq::Error::Transport(t)) if self.spawn.is_some() => {
                // The service may have died: restart it once and retry.
                let dead = self.child.lock().as_mut().map(|c| matches!(c.try_wait(), Ok(Some(_)))).unwrap_or(true);
                if dead {
                    self.launch()?;
                    return self.post(request, token).map_err(|e| format!("request to {} failed after restart: {e}", self.url.lock()));
                }
                Err(format!("request to {} failed: {t}", self.url.lock()))
            }
            Err(e) => Err(format!("request to {} failed: {e}", self.url.lock())),
        }
    }

    /// Memory used by the service and its workers, in MB (Linux; None elsewhere or when not running).
    pub fn memory_mb(&self) -> Option<u64> {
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
        self.stop();
        self.launch()
    }

    /// Stop the service and every process it started (PHP's built-in server forks workers).
    pub fn stop(&self) {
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

fn free_port() -> Result<u16, String> {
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
        if cargo && target && bwrap { "works (cargo, the WebAssembly target and the build sandbox are installed).".to_string() } else { format!("needs {}. {}", [(!cargo).then_some("Rust (cargo)"), (cargo && !target).then_some("the wasm32-unknown-unknown target"), (!bwrap).then_some("bubblewrap (apt install bubblewrap)")].into_iter().flatten().collect::<Vec<_>>().join(", "), crate::ai::wasm_build::INSTALL_HELP) }
    ));
    out.push_str(&match &php_v {
        Some(v) => format!("- php: {v}{}\n", if php_curl { " (with curl: core calls reuse one connection)" } else { " (no curl extension: each core call opens a connection; install php-curl for speed)" }),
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
