//! What this host allows: the limits shared hosting (Node.js apps, CloudLinux, cPanel) puts on a
//! site, measured rather than guessed. Shown in Site Health › This host and by `rp doctor`.

use std::io::{BufRead, Read, Write};
use std::time::Duration;

/// One finding: a name, whether it is fine (None: for information), and what was seen.
pub struct Check {
    pub name: &'static str,
    pub ok: Option<bool>,
    pub detail: String,
}

fn check(name: &'static str, ok: Option<bool>, detail: impl Into<String>) -> Check {
    Check { name, ok, detail: detail.into() }
}

/// `rp host-probe tcp|unix [PATH]`: a helper process that listens, reports where, answers one
/// connection with "ok" and exits. Run by the checks below to test connections between processes.
pub fn probe_child(kind: &str, path: Option<&str>) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    match kind {
        "tcp" => {
            let Ok(l) = std::net::TcpListener::bind("127.0.0.1:0") else { return };
            let Ok(a) = l.local_addr() else { return };
            println!("{}", a.port());
            let _ = std::io::stdout().flush();
            let _ = l.set_nonblocking(true);
            while std::time::Instant::now() < deadline {
                if let Ok((mut s, _)) = l.accept() {
                    let _ = s.write_all(b"ok");
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        #[cfg(unix)]
        "unix" => {
            let Some(p) = path else { return };
            let _ = std::fs::remove_file(p);
            let Ok(l) = std::os::unix::net::UnixListener::bind(p) else { return };
            println!("ready");
            let _ = std::io::stdout().flush();
            let _ = l.set_nonblocking(true);
            while std::time::Instant::now() < deadline {
                if let Ok((mut s, _)) = l.accept() {
                    let _ = s.write_all(b"ok");
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = std::fs::remove_file(p);
        }
        _ => {}
    }
}

/// Start the helper and read its first line.
fn spawn_probe(args: &[&str]) -> Result<(std::process::Child, String), String> {
    let mut c = std::process::Command::new(crate::update::current_exe())
        .arg("host-probe")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("can't start a helper process: {e}"))?;
    let mut line = String::new();
    let out = c.stdout.take().ok_or("no output")?;
    std::io::BufReader::new(out).read_line(&mut line).map_err(|e| e.to_string())?;
    if line.trim().is_empty() {
        let _ = c.kill();
        let _ = c.wait();
        return Err("the helper couldn't listen".into());
    }
    Ok((c, line.trim().to_string()))
}

fn read_ok(mut s: impl Read) -> Result<(), String> {
    let mut b = [0u8; 2];
    s.read_exact(&mut b).map_err(|e| e.to_string())?;
    if &b == b"ok" {
        Ok(())
    } else {
        Err("unexpected answer".into())
    }
}

/// Local TCP between two processes (what plugin programs use to reach RustPress).
pub fn tcp_between_processes() -> Result<(), String> {
    let (mut child, port) = spawn_probe(&["tcp"])?;
    let r = (|| {
        let addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().map_err(|_| "bad port".to_string())?;
        let s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        read_ok(s)
    })();
    let _ = child.kill();
    let _ = child.wait();
    r
}

/// Whether programs this process starts can be reached over local TCP, tested once (some shared
/// hosts refuse it: plugin services then can't be kept running, so RustPress doesn't wait for one).
pub fn local_tcp_ok() -> bool {
    // Tests run as the test harness, which has no `host-probe` command.
    if cfg!(test) {
        return true;
    }
    // RP_LOCAL_TCP=0: behave as on a host that refuses it (testing, or hosts where the probe passes
    // but plugin services still can't be reached).
    if std::env::var("RP_LOCAL_TCP").is_ok_and(|v| v == "0") {
        return false;
    }
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| match tcp_between_processes() {
        Ok(()) => true,
        Err(e) => {
            crate::logs::warning(
                "core",
                &format!(
                    "This host refuses local TCP connections between programs ({e}): PHP and Python plugins run per call, and service plugins (runtime \"http\" with a serve command) can't run here."
                ),
            );
            false
        }
    })
}

/// Local TCP inside this process.
fn tcp_same_process() -> Result<(), String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let addr = l.local_addr().map_err(|e| e.to_string())?;
    let t = std::thread::spawn(move || {
        if let Ok((mut s, _)) = l.accept() {
            let _ = s.write_all(b"ok");
        }
    });
    let s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let r = read_ok(s);
    let _ = t.join();
    r
}

#[cfg(unix)]
fn unix_between_processes(dir: &std::path::Path) -> Result<(), String> {
    // Socket paths are limited to about 100 bytes: the site folder, else the temp folder.
    let name = format!(".rp-probe-{}.sock", std::process::id());
    let p = [dir.join(&name), std::env::temp_dir().join(&name)].into_iter().find(|p| p.as_os_str().len() < 100).unwrap_or_else(|| std::path::PathBuf::from("/tmp").join(&name));
    let ps = p.to_string_lossy().to_string();
    let (mut child, _) = spawn_probe(&["unix", &ps])?;
    let r = (|| {
        let s = std::os::unix::net::UnixStream::connect(&p).map_err(|e| e.to_string())?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        read_ok(s)
    })();
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&p);
    r
}

fn version(bin: &str, arg: &str) -> Option<String> {
    let o = std::process::Command::new(bin).arg(arg).env("PATH", crate::ai::cli_path(bin)).stdin(std::process::Stdio::null()).output().ok()?;
    let text = if o.stdout.is_empty() { o.stderr } else { o.stdout };
    String::from_utf8_lossy(&text).lines().next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
}

/// The memory limit of this process's cgroup (bytes), when there is one.
#[cfg(target_os = "linux")]
fn memory_limit() -> Option<u64> {
    let rel = std::fs::read_to_string("/proc/self/cgroup").ok()?.lines().find_map(|l| l.strip_prefix("0::").map(|s| s.trim().to_string()))?;
    let mut p = std::path::PathBuf::from("/sys/fs/cgroup").join(rel.trim_start_matches('/'));
    let mut best: Option<u64> = None;
    loop {
        if let Some(n) = std::fs::read_to_string(p.join("memory.max")).ok().and_then(|t| t.trim().parse::<u64>().ok()) {
            best = Some(best.map_or(n, |b| b.min(n)));
        }
        if !p.pop() || p == std::path::Path::new("/sys/fs/cgroup") {
            break;
        }
    }
    best
}

#[cfg(not(target_os = "linux"))]
fn memory_limit() -> Option<u64> {
    None
}

/// Free space where the site keeps its files.
#[cfg(unix)]
pub(crate) fn free_space(p: &std::path::Path) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(p.to_string_lossy().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some((s.f_bavail as u64 * s.f_frsize as u64, s.f_favail as u64))
}

#[cfg(not(unix))]
pub(crate) fn free_space(_p: &std::path::Path) -> Option<(u64, u64)> {
    None
}

/// Whether this RustPress runs inside the Node.js app (server.js).
pub fn under_node_app() -> bool {
    std::env::var_os("RP_PROXY_SECRET").is_some() && std::env::var_os("RP_NODE").is_some()
}

/// Every check (takes about a second: it starts two helper processes and may go online).
pub fn run(root: &std::path::Path, online: bool, cron_url: Option<String>) -> Vec<Check> {
    let human = crate::housekeeping::human;
    let mut v = Vec::new();
    v.push(check("Runs as", None, if under_node_app() { "Node.js app (server.js starts RustPress and passes requests over a private socket)".to_string() } else { "its own server".to_string() }));
    v.push(match crate::threads::headroom() {
        Some(n) if n < 32 => check("Threads", Some(false), format!("only {n} more threads or processes allowed for this account: plugins, PHP and agents may fail to start. Ask the host for a higher process limit, or set fewer threads (`RP_THREADS=2`).")),
        Some(n) => check("Threads", Some(true), format!("{n} more threads or processes allowed (RustPress sizes itself to fit)")),
        None => check("Threads", Some(true), "no process limit"),
    });
    v.push(match memory_limit() {
        Some(m) if m < 768 << 20 => check("Memory", Some(false), format!("{} for this account: tight for RustPress plus Node.js and plugin programs", human(m))),
        Some(m) => check("Memory", Some(true), format!("{} for this account", human(m))),
        None => check("Memory", None, "no limit this process can see (CloudLinux limits don't show here; see the hosting panel)"),
    });
    #[cfg(unix)]
    {
        let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        let capped = unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut l) } == 0 && l.rlim_cur != libc::RLIM_INFINITY;
        v.push(if capped {
            check("Address space", Some(true), format!("capped at {}: WebAssembly and JavaScript plugins use compact memories", human(l.rlim_cur as u64)))
        } else {
            check("Address space", Some(true), "not capped")
        });
    }
    v.push(match tcp_same_process() {
        Ok(()) => check("Local TCP (same process)", Some(true), "works"),
        Err(e) => check("Local TCP (same process)", Some(false), format!("refused ({e})")),
    });
    v.push(match tcp_between_processes() {
        Ok(()) => check("Local TCP (between processes)", Some(true), "works: PHP, Python and Node plugins can reach RustPress"),
        Err(e) => check("Local TCP (between processes)", Some(false), format!("refused ({e}): this host blocks local connections between programs, so PHP, Python and Node plugins can't call RustPress or be kept running. Use JavaScript (`js`) or WebAssembly plugins here, which run inside RustPress.")),
    });
    #[cfg(unix)]
    v.push(match unix_between_processes(root) {
        Ok(()) => check("Unix sockets", Some(true), "work"),
        Err(e) => check("Unix sockets", Some(false), format!("refused ({e})")),
    });
    for (bin, label, arg) in [("node", "Node.js", "--version"), ("php", "PHP", "--version"), ("python3", "Python", "--version")] {
        v.push(match crate::ai::which(bin) {
            Some(p) => {
                let mut d = format!("{} ({p})", version(&p, arg).unwrap_or_else(|| "found".into()));
                if bin == "php" {
                    let m = std::process::Command::new(&p).arg("-m").stdin(std::process::Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase()).unwrap_or_default();
                    let has = |x: &str| if m.lines().any(|l| l.trim() == x) { "yes" } else { "no" };
                    d.push_str(&format!("; OPcache {}, pcntl {}", has("zend opcache"), has("pcntl")));
                }
                check(label, None, d)
            }
            None => check(label, None, "not found: plugins in it can't run here"),
        });
    }
    for (bin, label) in [("claude", "Claude Code CLI"), ("agy", "Antigravity CLI")] {
        if let Some(p) = crate::ai::which(bin) {
            v.push(check(label, None, format!("{} ({p})", version(&p, "--version").unwrap_or_else(|| "found, but `--version` failed".into()))));
        }
    }
    if let Some((bytes, inodes)) = free_space(root) {
        let low = bytes < 1 << 30 || inodes < 20_000;
        v.push(check("Disk", Some(!low), format!("{} free, room for {inodes} more files", human(bytes))));
    }
    if online {
        let t = std::time::Instant::now();
        v.push(match crate::util::public_http(8).get("https://api.github.com/").call() {
            Ok(_) => check("Outgoing HTTPS", Some(true), format!("works ({} ms to GitHub): updates, AI providers and fetching pages", t.elapsed().as_millis())),
            Err(e) => check("Outgoing HTTPS", Some(false), format!("failed ({e}): updates and AI providers need it")),
        });
    }
    if under_node_app() {
        v.push(check(
            "When idle",
            None,
            format!(
                "Node.js hosts may stop the app when nobody visits. Scheduled posts, emails and plugin tasks then run on the next visit; for exact times add a cron job in the hosting panel that runs every 5 minutes: curl -s {} >/dev/null",
                cron_url.unwrap_or_else(|| "https://YOUR-SITE/rp-cron".into())
            ),
        ));
    }
    v
}
