//! `rp cgi`: RustPress under a web server that starts programs for it, for hosting where
//! `rp serve` can't keep running (shared hosting: Apache, LiteSpeed, also nginx, Caddy, IIS).
//!
//! * **FastCGI** (preferred, picked by itself): the web server keeps RustPress running and passes
//!   it requests over a socket; one process answers many requests at once (a thread pool), with
//!   every cache warm. Started by Apache's mod_fcgid or LiteSpeed (the socket is on stdin), or
//!   listening by itself for nginx / Caddy / IIS (`--fcgi-listen 127.0.0.1:9000` or
//!   `unix:/path`).
//! * **CGI** (fallback, for hosts that only allow cgi-bin): one process per request. Made fast
//!   with caches on disk: compiled plugin modules, plugin registrations, and pages (files shared
//!   by every process). PHP plugins run per call; Node/HTTP plugin services can't run.
//!
//! With several processes, a change that needs a fresh start (activating or removing a plugin,
//! an update) is recorded in `rp-content/cache/state`; FastCGI processes finish their requests
//! and exit, and the web server starts new ones. Scheduled tasks: a cron job running
//! `rp cron run` (recommended), or under CGI after a response when something is due.

use crate::app::{App, AppRef};
use crate::http::{Req, Resp};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

const MAX_BODY: usize = 256 << 20;
const MAX_ANON_BODY: usize = 8 << 20;

/// 0: `rp serve` or a command; 1: FastCGI; 2: CGI.
static MODE: AtomicU8 = AtomicU8::new(0);

pub fn is_plain() -> bool {
    MODE.load(Ordering::Relaxed) == 2
}

pub fn is_cgi() -> bool {
    MODE.load(Ordering::Relaxed) != 0
}

pub enum Mode {
    FastCgiStdin,
    FastCgiListen(String),
    Cgi,
}

/// Work out how we were started (before the app is built: plugins load differently under CGI).
pub fn detect(listen: Option<String>) -> Result<Mode, String> {
    let mode = if let Some(l) = listen {
        Mode::FastCgiListen(l)
    } else if std::env::var_os("GATEWAY_INTERFACE").is_some() {
        Mode::Cgi
    } else if stdin_is_socket() {
        Mode::FastCgiStdin
    } else {
        return Err("rp cgi is started by a web server (CGI or FastCGI). To try it by hand: rp cgi --fcgi-listen 127.0.0.1:9000, with nginx or Caddy in front. See HOSTING.md › Shared hosting.".into());
    };
    MODE.store(if matches!(mode, Mode::Cgi) { 2 } else { 1 }, Ordering::Relaxed);
    if matches!(mode, Mode::Cgi) {
        // A new process per request: PHP plugins run per call instead of starting PHP's server.
        // SAFETY: still single-threaded here, before anything reads the environment.
        unsafe { std::env::set_var("RP_PHP_PER_CALL", "1") };
    }
    Ok(mode)
}

#[cfg(unix)]
fn stdin_is_socket() -> bool {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    unsafe { libc::fstat(0, &mut st) == 0 && (st.st_mode & libc::S_IFMT) == libc::S_IFSOCK }
}
#[cfg(not(unix))]
fn stdin_is_socket() -> bool {
    false
}

// ------------------------------------------------------------ the request

/// A request from CGI variables (`REQUEST_METHOD`, `REQUEST_URI`, `HTTP_*`…).
fn request(app: &App, vars: &HashMap<String, String>, body: Vec<u8>) -> Req {
    let var = |k: &str| vars.get(k).cloned().unwrap_or_default();
    let mut headers: HashMap<String, String> = HashMap::new();
    for (k, v) in vars {
        if let Some(h) = k.strip_prefix("HTTP_") {
            headers.insert(h.to_ascii_lowercase().replace('_', "-"), v.clone());
        }
    }
    // Apache hides Authorization from CGI; the .htaccess passes it on (renamed by the rewrite).
    if !headers.contains_key("authorization") {
        if let Some(v) = vars.get("REDIRECT_HTTP_AUTHORIZATION").or_else(|| vars.get("HTTP_AUTHORIZATION")).filter(|v| !v.is_empty()) {
            headers.insert("authorization".into(), v.clone());
        }
    }
    for (k, h) in [("CONTENT_TYPE", "content-type"), ("CONTENT_LENGTH", "content-length")] {
        if let Some(v) = vars.get(k).filter(|v| !v.is_empty()) {
            headers.insert(h.into(), v.clone());
        }
    }
    // HTTPS as the web server saw it, the way a reverse proxy would say it.
    if var("HTTPS").eq_ignore_ascii_case("on") || var("REQUEST_SCHEME") == "https" || var("SERVER_PORT") == "443" {
        headers.insert("x-forwarded-proto".into(), "https".into());
    } else {
        headers.remove("x-forwarded-proto");
    }
    // The address the visitor asked for (REQUEST_URI survives the rewrite to rp.cgi).
    let mut pq = var("REQUEST_URI");
    if pq.is_empty() {
        pq = format!("{}{}", var("SCRIPT_NAME"), var("PATH_INFO"));
        if !var("QUERY_STRING").is_empty() {
            pq = format!("{pq}?{}", var("QUERY_STRING"));
        }
    }
    if !pq.starts_with('/') {
        pq = format!("/{pq}");
    }
    let addr = var("REMOTE_ADDR");
    // Behind a trusted proxy (Cloudflare, a load balancer), the visitor is the last address it added.
    let trusted = addr.parse::<std::net::IpAddr>().is_ok_and(|ip| crate::util::ip_trusted(&app.cfg.trusted_proxies, ip));
    let forwarded = trusted.then(|| headers.get("x-forwarded-for").and_then(|v| v.rsplit(',').next()).map(|v| v.trim().to_string())).flatten();
    let remote = forwarded.filter(|v| v.parse::<std::net::IpAddr>().is_ok()).unwrap_or(addr);
    let method = if var("REQUEST_METHOD").is_empty() { "GET".to_string() } else { var("REQUEST_METHOD") };
    Req::new(&method, &pq, headers, body, &remote)
}

/// How much body this request may send (as in `rp serve`: more with a login or credentials).
/// The credentials are checked, not just present, before a large body is read.
fn body_limit(app: &App, vars: &HashMap<String, String>) -> usize {
    let len: usize = vars.get("CONTENT_LENGTH").and_then(|l| l.trim().parse().ok()).unwrap_or(0);
    if len <= MAX_ANON_BODY {
        return MAX_ANON_BODY;
    }
    let get = |k: &str| vars.get(k).cloned().unwrap_or_default();
    let auth = [get("HTTP_AUTHORIZATION"), get("REDIRECT_HTTP_AUTHORIZATION")].into_iter().find(|v| !v.is_empty()).unwrap_or_default();
    let cookie = get("HTTP_COOKIE");
    let claims = !auth.is_empty() || cookie.contains(crate::auth::LOGGED_IN_COOKIE);
    // The visitor's address, as `request` works it out (behind a trusted proxy: its last hop).
    let addr = get("REMOTE_ADDR");
    let trusted = addr.parse::<std::net::IpAddr>().is_ok_and(|ip| crate::util::ip_trusted(&app.cfg.trusted_proxies, ip));
    let forwarded = trusted.then(|| get("HTTP_X_FORWARDED_FOR").rsplit(',').next().map(|v| v.trim().to_string())).flatten();
    let remote = forwarded.filter(|v| v.parse::<std::net::IpAddr>().is_ok()).unwrap_or(addr);
    if claims && app.credentials_valid(&cookie, &auth, &remote) {
        MAX_BODY
    } else {
        MAX_ANON_BODY
    }
}

fn handle(app: &App, req: Req) -> Resp {
    let head = req.method == "HEAD";
    let accept_gzip = req.header("accept-encoding").contains("gzip");
    let mut r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::server::dispatch(app, req))).unwrap_or_else(|_| Resp::text(500, "Internal error"));
    if head {
        r.body.clear();
    } else if accept_gzip {
        compress(&mut r);
    }
    r
}

/// gzip text responses (web servers usually don't compress CGI output on shared hosting).
fn compress(r: &mut Resp) {
    let has = |name: &str| r.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    let ctype = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
    let texty = ctype.starts_with("text/") || ["json", "xml", "javascript", "svg"].iter().any(|t| ctype.contains(t));
    if r.body.len() < 1024 || !texty || has("content-encoding") {
        return;
    }
    let mut enc = flate2::write::GzEncoder::new(Vec::with_capacity(r.body.len() / 3), flate2::Compression::new(5));
    if enc.write_all(&r.body).is_ok() {
        if let Ok(z) = enc.finish() {
            r.body = z;
            r.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-length"));
            r.headers.push(("Content-Encoding".into(), "gzip".into()));
            r.headers.push(("Vary".into(), "Accept-Encoding".into()));
        }
    }
}

/// `Status:` line, headers, blank line, body: what CGI and FastCGI expect.
fn response_bytes(r: &Resp) -> Vec<u8> {
    let reason = axum::http::StatusCode::from_u16(r.status).ok().and_then(|s| s.canonical_reason()).unwrap_or("");
    let mut out = format!("Status: {} {reason}\r\n", r.status).into_bytes();
    for (k, v) in &r.headers {
        // Header injection is impossible here, but a bad value would break the whole reply.
        let v = if k.eq_ignore_ascii_case("location") { crate::http::encode_location(v) } else { v.clone() };
        if k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']) {
            continue;
        }
        out.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    }
    if !r.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
        out.extend_from_slice(b"Content-Type: text/html; charset=utf-8\r\n");
    }
    out.extend_from_slice(format!("Content-Length: {}\r\n\r\n", r.body.len()).as_bytes());
    out.extend_from_slice(&r.body);
    out
}

// ------------------------------------------------------------ CGI (one request per process)

pub fn run_cgi(app: &AppRef) {
    crate::ai::set_app(app);
    let vars: HashMap<String, String> = std::env::vars().collect();
    let len: usize = vars.get("CONTENT_LENGTH").and_then(|l| l.trim().parse().ok()).unwrap_or(0);
    let resp = if len > body_limit(app, &vars) {
        Resp::text(413, "Request too large")
    } else {
        let mut body = Vec::with_capacity(len);
        let _ = std::io::stdin().take(len as u64).read_to_end(&mut body);
        let req = request(app, &vars, body);
        handle(app, req)
    };
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(&response_bytes(&resp));
    let _ = out.flush();
    drop(out);
    pseudo_cron(app);
}

fn stamp(app: &App, name: &str) -> std::path::PathBuf {
    app.cfg.content_path().join("cache").join(name)
}

fn age(path: &std::path::Path) -> Duration {
    std::fs::metadata(path).and_then(|m| m.modified()).map(|t| SystemTime::now().duration_since(t).unwrap_or_default()).unwrap_or(Duration::MAX)
}

fn touch(path: &std::path::Path) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(path, b"");
}

/// Work was just queued (an email): this request's end starts the detached tick even if one ran
/// in the last minute, so it goes out now in a process that outlives the request.
pub fn wake_soon(app: &App) {
    let _ = std::fs::remove_file(stamp(app, "pseudo-cron.stamp"));
}

/// Under CGI without a cron job: at most once a minute, after a response, run what's due.
fn pseudo_cron(app: &App) {
    if app.read_only() || !app.is_installed() || app.opt("rp_pseudo_cron") == "0" {
        return;
    }
    // A real cron job (`rp cron run`) ran in the last 15 minutes: leave it to that.
    if age(&stamp(app, "cron-job.stamp")) < Duration::from_secs(900) {
        return;
    }
    let p = stamp(app, "pseudo-cron.stamp");
    if age(&p) < Duration::from_secs(60) {
        return;
    }
    touch(&p);
    // In its own process, detached: web servers wait for (or kill) the CGI program, and the
    // visitor shouldn't wait for scheduled tasks.
    let mut cmd = std::process::Command::new(crate::update::current_exe());
    cmd.args(["cgi-tick", "--root"]).arg(&app.cfg.root).env_clear();
    for (k, v) in std::env::vars() {
        if ["PATH", "HOME", "LANG", "TZ"].contains(&k.as_str()) || k.starts_with("RP_") {
            cmd.env(k, v);
        }
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe; nothing else runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    let _ = cmd.spawn();
}

/// Everything `rp serve` does in the background, once.
pub fn background(app: &App) {
    if app.read_only() {
        return; // read-only mode: no background work (it all writes)
    }
    crate::app::set_ctx(crate::app::RequestCtx::default());
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::cron::run_due(app);
        crate::queue::work(app);
        app.db.build_search_index(std::time::Duration::from_secs(20));
        crate::housekeeping::daily(app);
        crate::update::background_check(app);
        crate::directory::background_check(app);
        crate::server::fire_purged(app);
    }));
}

/// `rp cron run`: what a cron job calls (every 5 minutes is plenty).
pub fn cron_job(app: &App) -> usize {
    touch(&stamp(app, "cron-job.stamp"));
    crate::app::set_ctx(crate::app::RequestCtx::default());
    let n = crate::cron::run_due(app);
    crate::queue::work(app);
    crate::queue::prune(app);
    app.db.build_search_index(std::time::Duration::from_secs(60));
    crate::housekeeping::daily(app);
    crate::update::background_check(app);
    crate::directory::background_check(app);
    crate::server::fire_purged(app);
    n
}

// ------------------------------------------------------------ state shared between processes

/// An exclusive lock between processes, without waiting (None: another process holds it).
/// Released when the file is dropped.
pub fn try_lock(path: &std::path::Path) -> Option<std::fs::File> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return None;
        }
    }
    Some(f)
}

/// Something changed that running processes can't pick up by themselves (plugins activated or
/// removed, a new version installed): FastCGI processes restart after their current requests.
pub fn bump_state(app: &App) {
    touch(&stamp(app, "state"));
}

pub fn state_time(app: &App) -> Option<SystemTime> {
    std::fs::metadata(stamp(app, "state")).and_then(|m| m.modified()).ok()
}

// ------------------------------------------------------------ rp cgi-setup

const HTACCESS: &str = r#"# RustPress (written by `rp cgi-setup`; safe to edit)
Options -Indexes +ExecCGI +SymLinksIfOwnerMatch
AddHandler cgi-script .cgi
<IfModule mod_fcgid.c>
AddHandler fcgid-script .fcgi
</IfModule>

<IfModule mod_rewrite.c>
RewriteEngine On
RewriteBase /
# Logins from apps and API keys reach RustPress (Apache hides this header from CGI).
RewriteRule .* - [E=HTTP_AUTHORIZATION:%{HTTP:Authorization}]
# Uploaded media is served straight from disk, except files a browser could run as a page
# (SVG, HTML, XML): RustPress serves those with headers that stop their scripts.
RewriteCond %{REQUEST_URI} ^/rp-content/uploads/
RewriteCond %{REQUEST_URI} !\.(svgz?|x?html?|xht|xml|xsl|xslt)$ [NC]
RewriteCond %{REQUEST_FILENAME} -f
RewriteRule ^ - [L]
RewriteRule ^rp\.f?cgi$ - [L]
# Everything else goes to RustPress: FastCGI when the server has it, else CGI.
<IfModule mod_fcgid.c>
RewriteRule ^ rp.fcgi [L]
</IfModule>
<IfModule !mod_fcgid.c>
RewriteRule ^ rp.cgi [L]
</IfModule>
</IfModule>
"#;

/// For hosts that run PHP but not CGI programs (`--php`).
const HTACCESS_PHP: &str = r#"# RustPress through PHP (written by `rp cgi-setup --php`; safe to edit)
Options -Indexes +SymLinksIfOwnerMatch
<FilesMatch "^rp\.f?cgi$">
Require all denied
</FilesMatch>

<IfModule mod_rewrite.c>
RewriteEngine On
RewriteBase /
RewriteRule .* - [E=HTTP_AUTHORIZATION:%{HTTP:Authorization}]
RewriteCond %{REQUEST_URI} ^/rp-content/uploads/
RewriteCond %{REQUEST_URI} !\.(svgz?|x?html?|xht|xml|xsl|xslt)$ [NC]
RewriteCond %{REQUEST_FILENAME} -f
RewriteRule ^ - [L]
RewriteRule ^rp\.php$ - [L]
RewriteRule ^ rp.php [L]
</IfModule>
"#;

/// The PHP bridge (`rp.php`): `rp cgi` per request, started by PHP.
const PHP_BRIDGE: &str = r#"<?php
// RustPress through PHP (written by `rp cgi-setup --php`): for hosts that run PHP but not CGI
// programs. Each request starts `rp cgi` with the request as CGI variables and relays its reply.
header_remove('X-Powered-By');
$rp = '__RP__';
$root = '__ROOT__';
if (!function_exists('proc_open')) {
	http_response_code(500);
	exit('RustPress: this host turned off PHP\'s proc_open, so RustPress can\'t start through PHP. Ask the host to allow it or to enable CGI/FastCGI. See HOSTING.md › Shared hosting.');
}
$env = array('GATEWAY_INTERFACE' => 'CGI/1.1', 'RP_PHP_BRIDGE' => '1');
foreach ($_SERVER as $k => $v) {
	if (is_string($v) && $k !== 'HTTP_PROXY' && preg_match('/^(HTTP_|REDIRECT_HTTP_AUTHORIZATION$|REQUEST_|QUERY_STRING$|CONTENT_|SERVER_|REMOTE_ADDR$|REMOTE_PORT$|HTTPS$|SCRIPT_NAME$|PATH_INFO$)/', $k)) {
		$env[$k] = $v;
	}
}
foreach (array('PATH', 'HOME', 'LANG', 'TMPDIR') as $k) {
	if (getenv($k) !== false) { $env[$k] = getenv($k); }
}
$body = file_get_contents('php://input');
// PHP already read a file upload into $_FILES (php://input is empty): send it on as it came.
if ($body === '' && (!empty($_FILES) || !empty($_POST))) {
	$b = '----rp' . bin2hex(random_bytes(12));
	$add = function ($name, $value) use (&$body, $b) { $body .= "--$b\r\nContent-Disposition: form-data; name=\"" . addcslashes($name, "\"\\") . "\"\r\n\r\n$value\r\n"; };
	$walk = function ($prefix, $v) use (&$walk, $add) { if (is_array($v)) { foreach ($v as $k => $x) { $walk($prefix === '' ? $k : $prefix . '[' . $k . ']', $x); } } else { $add($prefix, (string) $v); } };
	$walk('', $_POST);
	foreach ($_FILES as $field => $f) {
		$names = (array) $f['name']; $tmps = (array) $f['tmp_name']; $types = (array) $f['type']; $errs = (array) $f['error'];
		foreach ($names as $i => $n) {
			if ($errs[$i] !== UPLOAD_ERR_OK) { continue; }
			$key = is_array($f['name']) ? $field . '[' . $i . ']' : $field;
			$body .= "--$b\r\nContent-Disposition: form-data; name=\"" . addcslashes($key, "\"\\") . "\"; filename=\"" . addcslashes($n, "\"\\") . "\"\r\nContent-Type: " . ($types[$i] ?: 'application/octet-stream') . "\r\n\r\n" . file_get_contents($tmps[$i]) . "\r\n";
		}
	}
	$body .= "--$b--\r\n";
	$env['CONTENT_TYPE'] = 'multipart/form-data; boundary=' . $b;
}
$env['CONTENT_LENGTH'] = (string) strlen($body);
// Error output goes to a file, not a pipe: a pipe left unread while the reply streams could
// fill up and stall the request.
$log = $root . '/rp-php-bridge.log';
if (@filesize($log) > 1048576) { @unlink($log); }
$p = proc_open(array($rp, 'cgi', '--root', $root), array(0 => array('pipe', 'r'), 1 => array('pipe', 'w'), 2 => array('file', $log, 'a')), $pipes, $root, $env);
if (!is_resource($p)) {
	http_response_code(500);
	exit('RustPress: could not start the program. Check that it exists and is executable (chmod +x).');
}
fwrite($pipes[0], $body);
fclose($pipes[0]);
while (($line = fgets($pipes[1])) !== false) {
	$line = rtrim($line, "\r\n");
	if ($line === '') { break; }
	if (stripos($line, 'Status:') === 0) {
		http_response_code((int) trim(substr($line, 7)));
	} elseif (stripos($line, 'Content-Length:') !== 0) {
		header($line, false);
	}
}
while (!feof($pipes[1])) {
	echo fread($pipes[1], 65536);
}
fclose($pipes[1]);
proc_close($p);
"#;

/// Uploads never run as programs, even if something slipped past the upload filter.
const UPLOADS_HTACCESS: &str = r#"# RustPress: files here are only ever downloaded, never run.
Options -ExecCGI -Indexes
<FilesMatch "\.(php[0-9]?|phtml|phar|cgi|fcgi|pl|py|sh|shtml|asp|aspx|jsp)$">
SetHandler default-handler
ForceType text/plain
</FilesMatch>
# Whatever the server sends from here runs no script and isn't read as another type.
<IfModule mod_headers.c>
Header set X-Content-Type-Options "nosniff"
Header set Content-Security-Policy "script-src 'none'; object-src 'none'; base-uri 'none'"
</IfModule>
"#;

/// `rp cgi-setup --public DIR [--force]`: the files a shared host needs in its public folder.
pub fn setup(app: &App, public: &std::path::Path, force: bool, php: bool) -> Result<Vec<String>, String> {
    let public = crate::config::real_path(public).map_err(|e| format!("{}: {e}", public.display()))?;
    let root = crate::config::real_path(&app.cfg.root).map_err(|e| e.to_string())?;
    // The site folder holds the configuration, the database and the logs: never under the web root.
    if root.starts_with(&public) {
        return Err(format!(
            "The site folder ({}) is inside the public folder ({}), so its configuration and database could be downloaded. Move the site folder next to it (for example {}), then run this again.",
            root.display(),
            public.display(),
            public.parent().map(|p| p.join("rustpress-site").display().to_string()).unwrap_or_default()
        ));
    }
    let exe = crate::config::real_path(crate::update::current_exe()).map_err(|e| e.to_string())?;
    let q = |p: &std::path::Path| format!("'{}'", p.display().to_string().replace('\'', "'\\''"));
    let script = format!("#!/bin/sh\n# RustPress, started by the web server (FastCGI as rp.fcgi, CGI as rp.cgi).\nexec {} cgi --root {}\n", q(&exe), q(&root));
    let mut done = Vec::new();
    for name in ["rp.cgi", "rp.fcgi"] {
        let p = public.join(name);
        std::fs::write(&p, &script).map_err(|e| format!("{}: {e}", p.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        }
        done.push(format!("wrote {}", p.display()));
    }
    // The PHP bridge, always written; used when the host doesn't run CGI programs (`--php`).
    let php_q = |s: &str| s.replace('\\', "\\\\").replace('\'', "\\'");
    let bridge = PHP_BRIDGE.replace("__RP__", &php_q(&exe.display().to_string())).replace("__ROOT__", &php_q(&root.display().to_string()));
    std::fs::write(public.join("rp.php"), bridge).map_err(|e| e.to_string())?;
    done.push(format!("wrote {}", public.join("rp.php").display()));
    if php {
        // PHP must leave request bodies alone (uploads are passed on as they came).
        let ini = public.join(".user.ini");
        let old = std::fs::read_to_string(&ini).unwrap_or_default();
        if !old.contains("enable_post_data_reading") {
            std::fs::write(
                &ini,
                format!(
                    "{old}{}; RustPress (rp cgi-setup --php): request bodies go to RustPress unread.\nenable_post_data_reading = Off\n",
                    if old.is_empty() || old.ends_with('\n') { "" } else { "\n" }
                ),
            )
            .map_err(|e| e.to_string())?;
            done.push(format!("wrote {}", ini.display()));
        }
    }
    let htaccess = if php { HTACCESS_PHP } else { HTACCESS };
    let ht = public.join(".htaccess");
    let existing = std::fs::read_to_string(&ht).unwrap_or_default();
    if existing.is_empty() || existing.starts_with("# RustPress") || force {
        if !existing.is_empty() && !existing.starts_with("# RustPress") {
            let _ = std::fs::write(public.join(".htaccess.before-rustpress"), &existing);
            done.push("kept the old .htaccess as .htaccess.before-rustpress".into());
        }
        std::fs::write(&ht, htaccess).map_err(|e| e.to_string())?;
        done.push(format!("wrote {}", ht.display()));
    } else {
        std::fs::write(public.join(".htaccess.rustpress"), htaccess).map_err(|e| e.to_string())?;
        done.push(format!("{} already exists: wrote .htaccess.rustpress next to it (merge it, or run again with --force to replace it)", ht.display()));
    }
    // Only the uploads folder is linked into the public folder; everything else goes through RustPress.
    let uploads = app.cfg.uploads_dir();
    std::fs::create_dir_all(&uploads).map_err(|e| e.to_string())?;
    std::fs::write(uploads.join(".htaccess"), UPLOADS_HTACCESS).map_err(|e| e.to_string())?;
    let link_dir = public.join("rp-content");
    std::fs::create_dir_all(&link_dir).map_err(|e| e.to_string())?;
    let link = link_dir.join("uploads");
    if std::fs::symlink_metadata(&link).is_err() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(&uploads, &link).map_err(|e| format!("linking uploads: {e}"))?;
        done.push(format!("linked {} → {}", link.display(), uploads.display()));
    }
    done.push(format!("cron job (every 5 minutes): {} cron run --root {} >/dev/null 2>&1", q(&exe), q(&root)));
    Ok(done)
}

// ------------------------------------------------------------ FastCGI

const FCGI_BEGIN_REQUEST: u8 = 1;
const FCGI_ABORT_REQUEST: u8 = 2;
const FCGI_END_REQUEST: u8 = 3;
const FCGI_PARAMS: u8 = 4;
const FCGI_STDIN: u8 = 5;
const FCGI_STDOUT: u8 = 6;
const FCGI_GET_VALUES: u8 = 9;
const FCGI_GET_VALUES_RESULT: u8 = 10;
const FCGI_UNKNOWN_TYPE: u8 = 11;
const FCGI_RESPONDER: u16 = 1;
const FCGI_KEEP_CONN: u8 = 1;

static DRAINING: AtomicBool = AtomicBool::new(false);
/// Requests begun and not yet answered (idle keep-alive connections don't count).
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

trait Conn: Read + Write + Send {}
impl<T: Read + Write + Send> Conn for T {}

fn workers() -> usize {
    crate::threads::fastcgi(std::env::var("RP_FCGI_THREADS").ok().and_then(|v| v.parse().ok()))
}

pub fn run_fastcgi(app: &AppRef, mode: Mode) -> Result<(), String> {
    // Like `rp serve`: scheduled tasks, AI agents and headless webhooks keep running while the
    // process lives. Several processes may run at once, so running chats are left alone.
    crate::ai::set_app(app);
    crate::headless::register(app);
    crate::cron::start(app.clone());
    let started_state = state_time(app);
    let (tx, rx) = std::sync::mpsc::sync_channel::<Box<dyn Conn>>(1024);
    let rx = std::sync::Arc::new(parking_lot::Mutex::new(rx));
    for _ in 0..workers() {
        let (rx, app) = (rx.clone(), app.clone());
        std::thread::spawn(move || loop {
            let conn = { rx.lock().recv() };
            let Ok(conn) = conn else { return };
            serve_conn(&app, conn, started_state);
        });
    }
    // Exit once a fresh start is wanted and nothing is in flight (the web server starts anew).
    {
        let app = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(500));
            if !DRAINING.load(Ordering::SeqCst) && state_time(&app) != started_state {
                DRAINING.store(true, Ordering::SeqCst);
            }
            if DRAINING.load(Ordering::SeqCst) && ACTIVE.load(Ordering::SeqCst) == 0 {
                app.plugins.stop_all();
                std::process::exit(0);
            }
        });
    }
    match mode {
        Mode::FastCgiStdin => accept_stdin(tx),
        Mode::FastCgiListen(addr) => accept_listen(&addr, tx),
        Mode::Cgi => Err("not FastCGI".into()),
    }
}

#[cfg(unix)]
fn accept_stdin(tx: std::sync::mpsc::SyncSender<Box<dyn Conn>>) -> Result<(), String> {
    use std::os::fd::FromRawFd;
    // The web server's socket is on file descriptor 0: Unix (mod_fcgid, LiteSpeed) or TCP.
    let mut addr: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    unsafe { libc::getsockname(0, &mut addr as *mut _ as *mut libc::sockaddr, &mut len) };
    if addr.ss_family as i32 == libc::AF_UNIX {
        let l = unsafe { std::os::unix::net::UnixListener::from_raw_fd(0) };
        for c in l.incoming().flatten() {
            if DRAINING.load(Ordering::SeqCst) {
                break;
            }
            let _ = tx.send(Box::new(c));
        }
    } else {
        let l = unsafe { std::net::TcpListener::from_raw_fd(0) };
        for c in l.incoming().flatten() {
            if DRAINING.load(Ordering::SeqCst) {
                break;
            }
            let _ = c.set_nodelay(true);
            let _ = tx.send(Box::new(c));
        }
    }
    wait_forever()
}
#[cfg(not(unix))]
fn accept_stdin(_tx: std::sync::mpsc::SyncSender<Box<dyn Conn>>) -> Result<(), String> {
    Err("FastCGI on stdin needs Linux or macOS; use --fcgi-listen 127.0.0.1:9000".into())
}

fn accept_listen(addr: &str, tx: std::sync::mpsc::SyncSender<Box<dyn Conn>>) -> Result<(), String> {
    #[cfg(unix)]
    if let Some(path) = addr.strip_prefix("unix:") {
        let _ = std::fs::remove_file(path);
        let l = std::os::unix::net::UnixListener::bind(path).map_err(|e| format!("{path}: {e}"))?;
        eprintln!("RustPress FastCGI on unix:{path}");
        for c in l.incoming().flatten() {
            if DRAINING.load(Ordering::SeqCst) {
                break;
            }
            let _ = tx.send(Box::new(c));
        }
        return wait_forever();
    }
    let l = std::net::TcpListener::bind(addr).map_err(|e| format!("{addr}: {e}"))?;
    eprintln!("RustPress FastCGI on {addr}");
    for c in l.incoming().flatten() {
        if DRAINING.load(Ordering::SeqCst) {
            break;
        }
        let _ = c.set_nodelay(true);
        let _ = tx.send(Box::new(c));
    }
    wait_forever()
}

/// After the listener stops (draining), the exit thread ends the process.
fn wait_forever() -> Result<(), String> {
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

struct Pending {
    keep: bool,
    params: Vec<u8>,
    params_done: bool,
    stdin: Vec<u8>,
    vars: HashMap<String, String>,
    limit: usize,
    too_big: bool,
}

fn read_record(c: &mut dyn Conn) -> std::io::Result<(u8, u16, Vec<u8>)> {
    let mut h = [0u8; 8];
    c.read_exact(&mut h)?;
    let (kind, id, len, pad) = (h[1], u16::from_be_bytes([h[2], h[3]]), u16::from_be_bytes([h[4], h[5]]) as usize, h[6] as usize);
    let mut data = vec![0u8; len + pad];
    c.read_exact(&mut data)?;
    data.truncate(len);
    Ok((kind, id, data))
}

fn write_record(out: &mut Vec<u8>, kind: u8, id: u16, data: &[u8]) {
    let pad = (8 - data.len() % 8) % 8;
    out.extend_from_slice(&[1, kind, (id >> 8) as u8, id as u8, (data.len() >> 8) as u8, data.len() as u8, pad as u8, 0]);
    out.extend_from_slice(data);
    out.extend(std::iter::repeat_n(0u8, pad));
}

fn pair_len(b: &[u8], i: &mut usize) -> Option<usize> {
    let first = *b.get(*i)?;
    if first & 0x80 == 0 {
        *i += 1;
        Some(first as usize)
    } else {
        let v = u32::from_be_bytes(b.get(*i..*i + 4)?.try_into().ok()?) & 0x7fff_ffff;
        *i += 4;
        Some(v as usize)
    }
}

fn parse_pairs(b: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut i = 0;
    while i < b.len() {
        let (Some(nl), Some(vl)) = (pair_len(b, &mut i), pair_len(b, &mut i)) else { break };
        let (Some(n), Some(v)) = (b.get(i..i + nl), b.get(i + nl..i + nl + vl)) else { break };
        out.insert(String::from_utf8_lossy(n).to_string(), String::from_utf8_lossy(v).to_string());
        i += nl + vl;
    }
    out
}

fn encode_pair(out: &mut Vec<u8>, n: &str, v: &str) {
    for l in [n.len(), v.len()] {
        if l < 128 {
            out.push(l as u8);
        } else {
            out.extend_from_slice(&((l as u32) | 0x8000_0000).to_be_bytes());
        }
    }
    out.extend_from_slice(n.as_bytes());
    out.extend_from_slice(v.as_bytes());
}

/// Keeps ACTIVE right however a connection ends.
struct InFlight(HashMap<u16, Pending>);

impl InFlight {
    fn insert(&mut self, id: u16, p: Pending) {
        if self.0.insert(id, p).is_none() {
            ACTIVE.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn remove(&mut self, id: &u16) -> Option<Pending> {
        let p = self.0.remove(id);
        if p.is_some() {
            ACTIVE.fetch_sub(1, Ordering::SeqCst);
        }
        p
    }
    fn get_mut(&mut self, id: &u16) -> Option<&mut Pending> {
        self.0.get_mut(id)
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(self.0.len(), Ordering::SeqCst);
    }
}

fn serve_conn(app: &AppRef, mut c: Box<dyn Conn>, started_state: Option<SystemTime>) {
    let mut pending = InFlight(HashMap::new());
    loop {
        let Ok((kind, id, data)) = read_record(&mut *c) else { return };
        match kind {
            FCGI_BEGIN_REQUEST => {
                let role = u16::from_be_bytes([*data.first().unwrap_or(&0), *data.get(1).unwrap_or(&0)]);
                let keep = data.get(2).is_some_and(|f| f & FCGI_KEEP_CONN != 0);
                if role != FCGI_RESPONDER {
                    let mut out = Vec::new();
                    write_record(&mut out, FCGI_END_REQUEST, id, &[0, 0, 0, 0, 3, 0, 0, 0]); // unknown role
                    if c.write_all(&out).is_err() || !keep {
                        return;
                    }
                    continue;
                }
                pending.insert(id, Pending { keep, params: Vec::new(), params_done: false, stdin: Vec::new(), vars: HashMap::new(), limit: MAX_ANON_BODY, too_big: false });
            }
            FCGI_ABORT_REQUEST => {
                if let Some(p) = pending.remove(&id) {
                    let mut out = Vec::new();
                    write_record(&mut out, FCGI_END_REQUEST, id, &[0, 0, 0, 0, 0, 0, 0, 0]);
                    if c.write_all(&out).is_err() || !p.keep {
                        return;
                    }
                }
            }
            FCGI_PARAMS => {
                let Some(p) = pending.get_mut(&id) else { continue };
                if data.is_empty() {
                    p.params_done = true;
                    p.vars = parse_pairs(&p.params);
                    p.limit = body_limit(app, &p.vars);
                    p.params = Vec::new();
                } else if p.params.len() + data.len() <= 1 << 20 {
                    p.params.extend_from_slice(&data);
                }
            }
            FCGI_STDIN => {
                let Some(p) = pending.get_mut(&id) else { continue };
                if !data.is_empty() {
                    if p.stdin.len() + data.len() > p.limit {
                        p.too_big = true;
                    } else {
                        p.stdin.extend_from_slice(&data);
                    }
                    continue;
                }
                // The request is complete.
                let Some(p) = pending.remove(&id) else { continue };
                let resp = if p.too_big {
                    Resp::text(413, "Request too large")
                } else {
                    let req = request(app, &p.vars, p.stdin);
                    handle(app, req)
                };
                let bytes = response_bytes(&resp);
                let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 8192 * 8 + 64);
                for chunk in bytes.chunks(65_528) {
                    write_record(&mut out, FCGI_STDOUT, id, chunk);
                }
                write_record(&mut out, FCGI_STDOUT, id, &[]);
                write_record(&mut out, FCGI_END_REQUEST, id, &[0, 0, 0, 0, 0, 0, 0, 0]);
                if c.write_all(&out).is_err() || c.flush().is_err() {
                    return;
                }
                if state_time(app) != started_state {
                    DRAINING.store(true, Ordering::SeqCst);
                }
                if !p.keep || DRAINING.load(Ordering::SeqCst) {
                    return;
                }
            }
            FCGI_GET_VALUES => {
                let mut body = Vec::new();
                let n = workers().to_string();
                encode_pair(&mut body, "FCGI_MAX_CONNS", &n);
                encode_pair(&mut body, "FCGI_MAX_REQS", &n);
                encode_pair(&mut body, "FCGI_MPXS_CONNS", "0");
                let mut out = Vec::new();
                write_record(&mut out, FCGI_GET_VALUES_RESULT, 0, &body);
                if c.write_all(&out).is_err() {
                    return;
                }
            }
            other => {
                let mut out = Vec::new();
                write_record(&mut out, FCGI_UNKNOWN_TYPE, 0, &[other, 0, 0, 0, 0, 0, 0, 0]);
                if c.write_all(&out).is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pairs_round_trip() {
        let mut b = Vec::new();
        super::encode_pair(&mut b, "REQUEST_METHOD", "GET");
        let long = "x".repeat(300);
        super::encode_pair(&mut b, "HTTP_COOKIE", &long);
        let m = super::parse_pairs(&b);
        assert_eq!(m["REQUEST_METHOD"], "GET");
        assert_eq!(m["HTTP_COOKIE"].len(), 300);
    }

    #[test]
    fn uploads_that_could_run_go_through_rustpress() {
        // Apache serves uploads from disk; SVG, HTML and XML must reach RustPress, which sends
        // them with a CSP that stops their scripts, and the folder adds nosniff and the CSP.
        for h in [super::HTACCESS, super::HTACCESS_PHP] {
            assert!(h.contains(r"RewriteCond %{REQUEST_URI} !\.(svgz?|x?html?|xht|xml|xsl|xslt)$ [NC]"), "{h}");
        }
        assert!(super::UPLOADS_HTACCESS.contains("X-Content-Type-Options \"nosniff\""));
        assert!(super::UPLOADS_HTACCESS.contains("script-src 'none'"));
    }

    #[test]
    fn records_pad_to_eight() {
        let mut out = Vec::new();
        super::write_record(&mut out, super::FCGI_STDOUT, 1, b"abc");
        assert_eq!(out.len(), 16);
        assert_eq!(out[1], super::FCGI_STDOUT);
    }
}
