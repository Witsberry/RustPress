//! The OS sandbox for plugin programs (PHP, Python, Node, a manifest `command` or `serve`): the
//! `js` and `wasm` runtimes run inside RustPress and are sandboxed already.
//!
//! Linux, no root and no extra programs:
//! - Landlock: files only in the plugin's folder, its data and temp folders, the SDK, uploads (read)
//!   and the interpreter (read; it's located from the server's PATH, never by running plugin code); no `rp-config.toml`, other plugins, themes or home folders. TCP
//!   only to RustPress's API port (and a service's own port). Signals and abstract sockets only
//!   inside the sandbox.
//! - seccomp: no UDP, raw or local (unix) sockets, ptrace, namespaces, mounts, kernel modules,
//!   io_uring, BPF and the like.
//! - cgroups v2 when the server's cgroup is delegated (systemd `Delegate=yes`): per-plugin memory,
//!   process count and CPU, which forking or `setsid` can't escape.
//!
//! Elsewhere (macOS, Windows, a kernel without Landlock) plugin programs don't start unless the
//! owner allows running them unsandboxed (Tools › Site Health).
//!
//! Everything is prepared in the server (paths opened, rules built); the child only makes a few
//! system calls between fork and exec.

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const UNSANDBOXED_OPTION: &str = "rp_plugins_unsandboxed";

/// What this server can do, for Site Health and the refusal message.
#[derive(Clone, Debug, Default)]
pub struct Status {
    /// Landlock ABI version (0: none).
    pub landlock: i32,
    pub seccomp: bool,
    /// The cgroup plugins get their own groups under, when delegated.
    pub cgroups: Option<PathBuf>,
    pub cgroup_note: String,
}

impl Status {
    pub fn available(&self) -> bool {
        self.landlock >= 1 && self.seccomp
    }
    /// Outgoing TCP is limited to RustPress (Landlock ABI 4, Linux 6.7+).
    pub fn network_limited(&self) -> bool {
        self.available() && self.landlock >= 4
    }
    pub fn lines(&self) -> Vec<(String, String)> {
        let mut v = vec![(
            "Files".to_string(),
            match self.landlock {
                0 => "not isolated (Landlock isn't available on this system)".into(),
                n => format!("isolated: own folders only (Landlock ABI {n})"),
            },
        )];
        v.push((
            "Network".into(),
            if self.landlock >= 4 {
                "only to RustPress (Landlock TCP rules)".into()
            } else if self.landlock >= 1 {
                "NOT limited: plugin programs can open TCP connections to any address, including this server's local services (UDP and local sockets are blocked; Linux 6.7+ limits TCP)".into()
            } else {
                "not limited".into()
            },
        ));
        v.push(("System calls".into(), if self.seccomp { "dangerous ones blocked (seccomp)".into() } else { "not filtered".into() }));
        v.push((
            "CPU, memory, processes".into(),
            match &self.cgroups {
                Some(_) => "limited per plugin (cgroups)".into(),
                None => format!("memory watched, no hard limits ({})", self.cgroup_note),
            },
        ));
        v
    }
}

pub fn status() -> Status {
    static S: std::sync::OnceLock<Status> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        let s = detect();
        if s.available() && !s.network_limited() {
            crate::logs::error("plugins", "sandbox: this Linux kernel can't limit plugin programs' TCP connections (Landlock ABI < 4, needs Linux 6.7+): files are isolated, the network isn't");
        }
        s
    })
    .clone()
}

/// Plugin programs may start: sandboxed, or the owner allowed running them without.
pub fn allowed(app: &crate::app::App) -> Result<(), String> {
    if status().available() || app.opt(UNSANDBOXED_OPTION) == "1" {
        return Ok(());
    }
    Err("Plugin programs (PHP, Python, Node, commands) run only in the OS sandbox, which this system doesn't support (it needs Linux 5.13+ with Landlock). Use the js or wasm runtime, or allow unsandboxed plugin programs under Tools › Site Health if you trust this plugin's code.".into())
}

/// Paths and ports for one plugin's programs.
pub struct Spec<'a> {
    pub slug: &'a str,
    pub dir: &'a Path,
    pub sdk: &'a Path,
    /// The program (as in the command).
    pub program: &'a str,
    /// A service's own port.
    pub bind_port: Option<u16>,
    pub memory_mb: u64,
}

/// Built once per plugin; applied in each child.
pub struct Prepared {
    #[cfg(target_os = "linux")]
    ruleset: Option<std::os::fd::OwnedFd>,
    #[cfg(target_os = "linux")]
    filter: Vec<libc::sock_filter>,
    #[cfg(target_os = "linux")]
    cgroup_procs: Option<std::ffi::CString>,
    /// RLIMIT_NPROC for the program when there's no cgroup (0: leave as is).
    #[cfg(target_os = "linux")]
    nproc: libc::rlim_t,
    pub cgroup: Option<PathBuf>,
    /// The interpreter's real file (version-manager shims and wrappers skipped).
    pub program: Option<String>,
    pub tmp: PathBuf,
}

/// The plugin's private temp folder (TMPDIR, HOME, PHP's sys_temp_dir).
pub fn private_tmp(slug: &str) -> PathBuf {
    let base = crate::ai::app_ref().map(|a| a.cfg.content_path().join("cache").join("plugin-tmp")).unwrap_or_else(|| std::env::temp_dir().join("rp-plugin-tmp"));
    let d = base.join(slug);
    let _ = std::fs::create_dir_all(&d);
    d
}

impl Prepared {
    /// Environment for the sandboxed program.
    pub fn env(&self) -> Vec<(String, String)> {
        let t = self.tmp.display().to_string();
        vec![
            ("TMPDIR".into(), t.clone()),
            ("TEMP".into(), t.clone()),
            ("TMP".into(), t.clone()),
            ("HOME".into(), t.clone()),
            ("PYTHONPYCACHEPREFIX".into(), self.tmp.join("pycache").display().to_string()),
        ]
    }

    /// Apply in the child (between fork and exec): join the cgroup, then Landlock and seccomp.
    /// System calls only, nothing allocated.
    #[cfg(target_os = "linux")]
    fn apply(&self) -> std::io::Result<()> {
        use std::io::Error;
        unsafe {
            if let Some(p) = &self.cgroup_procs {
                // Not starting outside the plugin's cgroup (its limits would be gone).
                let fd = libc::open(p.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                if fd < 0 {
                    return Err(Error::last_os_error());
                }
                let n = libc::write(fd, b"0".as_ptr() as *const libc::c_void, 1);
                let err = Error::last_os_error();
                libc::close(fd);
                if n != 1 {
                    return Err(err);
                }
            } else if self.nproc > 0 {
                // No cgroup: cap processes (counted per user, so the user's current count plus
                // room) so a fork bomb stops before it starves the server of threads.
                let l = libc::rlimit { rlim_cur: self.nproc, rlim_max: self.nproc };
                libc::setrlimit(libc::RLIMIT_NPROC, &l);
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(Error::last_os_error());
            }
            if let Some(fd) = &self.ruleset {
                use std::os::fd::AsRawFd;
                if libc::syscall(libc::SYS_landlock_restrict_self, fd.as_raw_fd(), 0) != 0 {
                    return Err(Error::last_os_error());
                }
            }
            if !self.filter.is_empty() {
                let prog = libc::sock_fprog { len: self.filter.len() as u16, filter: self.filter.as_ptr() as *mut libc::sock_filter };
                if libc::syscall(libc::SYS_seccomp, 1 /* SECCOMP_SET_MODE_FILTER */, 0, &prog as *const libc::sock_fprog) != 0 {
                    return Err(Error::last_os_error());
                }
            }
        }
        Ok(())
    }

    /// End every process of the plugin's cgroup (what forking or setsid left behind).
    pub fn kill_all(&self) {
        if let Some(cg) = &self.cgroup {
            let _ = std::fs::write(cg.join("cgroup.kill"), "1");
        }
    }

    pub fn memory_mb(&self) -> Option<u64> {
        let cg = self.cgroup.as_ref()?;
        std::fs::read_to_string(cg.join("memory.current")).ok()?.trim().parse::<u64>().ok().map(|b| b / (1024 * 1024))
    }
}

/// Add the sandbox to a command (after its other pre_exec steps).
pub fn attach(cmd: &mut std::process::Command, p: &Arc<Prepared>) {
    for (k, v) in p.env() {
        cmd.env(k, v);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let p = p.clone();
        unsafe {
            cmd.pre_exec(move || p.apply());
        }
    }
}

/// Prepare the sandbox for a plugin: None when it isn't available (the caller checked `allowed`).
pub fn prepare(spec: &Spec) -> Option<Arc<Prepared>> {
    let st = status();
    let tmp = private_tmp(spec.slug);
    let _ = std::fs::create_dir_all(tmp.join("pycache"));
    if !st.available() {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        let interp = interpreter(spec.program);
        let mut read: Vec<PathBuf> = ["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/proc", "/sys", "/nix/store"].iter().map(PathBuf::from).collect();
        // From /etc only what interpreters read (not service files that may hold passwords).
        read.extend(ETC.iter().map(|e| PathBuf::from("/etc").join(e)));
        read.extend(interp.prefixes.iter().cloned());
        read.push(spec.dir.to_path_buf());
        read.push(spec.sdk.to_path_buf());
        let mut write: Vec<PathBuf> = vec![tmp.clone()];
        if let Some(app) = crate::ai::app_ref() {
            read.push(app.cfg.uploads_dir());
            // Read-only mode: the plugin's files folder isn't made or writable.
            if let Some(d) = super::files::dir(&app, spec.slug).filter(|_| !app.read_only()) {
                let _ = std::fs::create_dir_all(&d);
                write.push(d);
            }
        }
        let devices: Vec<PathBuf> = ["/dev/null", "/dev/zero", "/dev/full", "/dev/random", "/dev/urandom"].iter().map(PathBuf::from).collect();
        let api_port = crate::ai::app_ref().and_then(|a| url::Url::parse(&a.plugin_api_base()).ok()).and_then(|u| u.port_or_known_default());
        let ruleset = match landlock::ruleset(st.landlock, &read, &write, &devices, api_port, spec.bind_port) {
            Ok(fd) => Some(fd),
            Err(e) => {
                crate::logs::error(&format!("plugin:{}", spec.slug), &format!("sandbox: couldn't build the file rules ({e}); the plugin won't start"));
                return None;
            }
        };
        let cgroup = cgroups::for_plugin(spec.slug, spec.memory_mb);
        let cgroup_procs = cgroup.as_ref().and_then(|c| std::ffi::CString::new(c.join("cgroup.procs").display().to_string()).ok());
        let nproc = if cgroup.is_none() { nproc_cap() } else { 0 };
        return Some(Arc::new(Prepared { ruleset, filter: seccomp::filter(), cgroup_procs, nproc, cgroup, program: interp.real, tmp }));
    }
    #[allow(unreachable_code)]
    None
}

/// A plugin's program must be an interpreter on the server's PATH, a system program (absolute
/// path outside the site), or a file in the plugin's own folder: never another plugin's file or
/// anything else inside the site.
pub fn check_program(program: &str, plugin_dir: &Path) -> Result<(), String> {
    if !program.contains('/') {
        return Ok(());
    }
    let path = if Path::new(program).is_absolute() { PathBuf::from(program) } else { plugin_dir.join(program) };
    let Ok(real) = crate::config::real_path(&path) else { return Ok(()) }; // fails to start anyway
    let own = crate::config::real_path(plugin_dir).unwrap_or(plugin_dir.to_path_buf());
    if real.starts_with(&own) {
        return Ok(());
    }
    if let Some(app) = crate::ai::app_ref() {
        for s in [app.cfg.root.clone(), app.cfg.content_path()] {
            if real.starts_with(crate::config::real_path(&s).unwrap_or(s)) {
                return Err(format!("the plugin's program {program} is inside the site but not in the plugin's own folder"));
            }
        }
    }
    Ok(())
}

/// A refusal to start, as a Prepared that blocks: used when the sandbox should exist but failed.
pub fn failed_message(slug: &str) -> String {
    format!("the OS sandbox for plugin “{slug}” couldn't be set up (see the logs); it doesn't start without it")
}

const ETC: &[&str] = &[
    "ld.so.cache",
    "ld.so.conf",
    "ld.so.conf.d",
    "ld.so.preload",
    "alternatives",
    "ssl/certs",
    "ssl/cert.pem",
    "ssl/openssl.cnf",
    "ca-certificates",
    "ca-certificates.conf",
    "pki/tls/certs",
    "pki/tls/cert.pem",
    "pki/tls/openssl.cnf",
    "pki/ca-trust/extracted",
    "crypto-policies",
    "localtime",
    "timezone",
    "zoneinfo",
    "passwd",
    "group",
    "nsswitch.conf",
    "hosts",
    "host.conf",
    "resolv.conf",
    "gai.conf",
    "os-release",
    "lsb-release",
    "debian_version",
    "mime.types",
    "locale.alias",
    "locale.conf",
    "default/locale",
    "php",
    "php.ini",
    "php.d",
    "php-fpm.d",
    "python3",
    "python3.10",
    "python3.11",
    "python3.12",
    "python3.13",
    "python3.14",
    "node",
    "nodejs",
    "fonts",
    "ImageMagick-6",
    "ImageMagick-7",
    "gss",
    "selinux/config",
];

#[derive(Default)]
struct Interp {
    real: Option<String>,
    prefixes: Vec<PathBuf>,
}

/// The interpreter's real file and the folders it loads from. Asked once per program.
#[cfg(target_os = "linux")]
fn interpreter(program: &str) -> Interp {
    static CACHE: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, (Option<String>, Vec<PathBuf>)>>> = std::sync::LazyLock::new(Default::default);
    if let Some((real, prefixes)) = CACHE.lock().get(program) {
        return Interp { real: real.clone(), prefixes: prefixes.clone() };
    }
    let base = Path::new(program).file_name().and_then(|n| n.to_str()).unwrap_or(program).to_string();
    // The site's own folders: a program there is the plugin's (or another's) code, never run to
    // ask it anything (that would run it outside the sandbox), and never granted as a prefix.
    let site: Vec<PathBuf> = crate::ai::app_ref()
        .map(|a| vec![crate::config::real_path(&a.cfg.root).unwrap_or(a.cfg.root.clone()), crate::config::real_path(a.cfg.content_path()).unwrap_or(a.cfg.content_path())])
        .unwrap_or_default();
    let inside_site = |p: &Path| site.iter().any(|s| p.starts_with(s) || s.starts_with(p));
    let target = which(program).and_then(|p| crate::config::real_path(p).ok());
    // Only a program found on the server's PATH or given as an absolute path outside the site.
    let trusted = target.as_ref().is_some_and(|t| !inside_site(t) && (!program.contains('/') || Path::new(program).is_absolute()));
    if !trusted {
        return Interp::default();
    }
    let target = target.unwrap_or_default();
    let ask = |args: &[&str]| -> Vec<String> {
        std::process::Command::new(&target)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
            .unwrap_or_default()
    };
    let lines: Vec<String> = if base.starts_with("node") {
        ask(&["-p", "process.execPath"])
    } else if base.starts_with("python") {
        ask(&["-c", "import sys;print(sys.executable);print(sys.prefix);print(sys.base_prefix)"])
    } else if base.starts_with("php") {
        ask(&["-r", "echo PHP_BINARY, \"\\n\", PHP_EXTENSION_DIR, \"\\n\", (string) php_ini_loaded_file(), \"\\n\";"])
    } else {
        Vec::new()
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let found = lines.first().map(PathBuf::from).unwrap_or_else(|| target.clone());
    let real = crate::config::real_path(found).ok().filter(|r| !inside_site(r));
    let mut prefixes: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        let p = crate::config::real_path(&p).unwrap_or(p);
        // Never a whole home folder (or what contains it), nor the site: only the install's own folder.
        if p.parent().is_none() || home.as_ref().is_some_and(|h| h.starts_with(&p)) || inside_site(&p) {
            return;
        }
        if !prefixes.contains(&p) {
            prefixes.push(p);
        }
    };
    if let Some(r) = &real {
        // …/bin/node → … (the install, with its libraries).
        if let Some(bin) = r.parent() {
            add(if bin.file_name().is_some_and(|n| n == "bin") { bin.parent().unwrap_or(bin).to_path_buf() } else { bin.to_path_buf() });
        }
    }
    for l in lines.iter().skip(1) {
        let p = PathBuf::from(l);
        add(if p.is_file() { p.parent().map(Path::to_path_buf).unwrap_or(p) } else { p });
    }
    let real_s = real.map(|r| r.display().to_string());
    CACHE.lock().insert(program.to_string(), (real_s.clone(), prefixes.clone()));
    Interp { real: real_s, prefixes }
}

/// This user's processes and threads now, plus room for the plugin (never above the current limit).
/// The kernel also charges this user for processes in user namespaces it owns (rootless podman or
/// docker: a database container runs as a sub-uid), so those count too, or plugins can't fork.
#[cfg(target_os = "linux")]
fn nproc_cap() -> libc::rlim_t {
    let uid = unsafe { libc::getuid() };
    let my_ns = std::fs::read_link("/proc/self/ns/user").ok();
    let mut used: u64 = 0;
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !e.file_name().to_str().is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        let Ok(st) = std::fs::read_to_string(e.path().join("status")) else { continue };
        let field = |k: &str| st.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.split_whitespace().next()).and_then(|v| v.parse::<u64>().ok());
        let ours = field("Uid:") == Some(uid as u64) || {
            let ns = e.path().join("ns/user");
            std::fs::read_link(&ns).ok().is_some_and(|n| Some(&n) != my_ns.as_ref()) && ns_owner(&ns) == Some(uid)
        };
        if ours {
            used += field("Threads:").unwrap_or(1);
        }
    }
    let want = used + 256;
    let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    if unsafe { libc::getrlimit(libc::RLIMIT_NPROC, &mut l) } == 0 && l.rlim_cur != libc::RLIM_INFINITY && l.rlim_cur < want {
        return l.rlim_cur;
    }
    want
}

/// The user that created a user namespace (`NS_GET_OWNER_UID`).
#[cfg(target_os = "linux")]
fn ns_owner(ns: &Path) -> Option<libc::uid_t> {
    use std::os::fd::AsRawFd;
    const NS_GET_OWNER_UID: libc::c_ulong = 0xb704;
    let f = std::fs::File::open(ns).ok()?;
    let mut owner: libc::uid_t = 0;
    // SAFETY: the fd is open for the call; the kernel writes one uid_t into `owner`.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), NS_GET_OWNER_UID as _, &mut owner) };
    (r == 0).then_some(owner)
}

#[cfg(target_os = "linux")]
fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        return Some(PathBuf::from(program));
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(program)).find(|f| f.is_file()))
}

fn detect() -> Status {
    #[cfg(target_os = "linux")]
    {
        let landlock = landlock::abi();
        let seccomp = seccomp::supported();
        let (cgroups, cgroup_note) = match cgroups::init() {
            Ok(p) => (Some(p), String::new()),
            Err(e) => (None, e),
        };
        return Status { landlock, seccomp, cgroups, cgroup_note };
    }
    #[allow(unreachable_code)]
    Status { cgroup_note: "Linux only".into(), ..Default::default() }
}

#[cfg(target_os = "linux")]
mod landlock {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::path::PathBuf;

    #[repr(C)]
    struct RulesetAttr {
        fs: u64,
        net: u64,
        scoped: u64,
    }
    #[repr(C, packed)]
    struct PathBeneath {
        allowed: u64,
        fd: i32,
    }
    #[repr(C)]
    struct NetPort {
        allowed: u64,
        port: u64,
    }

    const EXECUTE: u64 = 1;
    const WRITE_FILE: u64 = 1 << 1;
    const READ_FILE: u64 = 1 << 2;
    const READ_DIR: u64 = 1 << 3;
    const TRUNCATE: u64 = 1 << 14;
    const IOCTL_DEV: u64 = 1 << 15;
    const FILE_ONLY: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE | IOCTL_DEV;

    pub fn abi() -> i32 {
        let v = unsafe {
            libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<RulesetAttr>(), 0usize, 1u32 /* VERSION */)
        };
        if v < 0 {
            0
        } else {
            v as i32
        }
    }

    fn fs_rights(abi: i32) -> u64 {
        let mut r = (1u64 << 13) - 1; // v1: execute … make_sym
        if abi >= 2 {
            r |= 1 << 13; // refer
        }
        if abi >= 3 {
            r |= TRUNCATE;
        }
        if abi >= 5 {
            r |= IOCTL_DEV;
        }
        r
    }

    pub fn ruleset(abi: i32, read: &[PathBuf], write: &[PathBuf], devices: &[PathBuf], connect: Option<u16>, bind: Option<u16>) -> Result<OwnedFd, String> {
        let handled = fs_rights(abi);
        let attr = RulesetAttr { fs: handled, net: if abi >= 4 { 3 } else { 0 }, scoped: if abi >= 6 { 3 } else { 0 } };
        let size = if abi >= 6 {
            24
        } else if abi >= 4 {
            16
        } else {
            8
        };
        let fd = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &attr as *const RulesetAttr, size as usize, 0u32) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let fd = fd as i32;
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        let ruleset = unsafe { OwnedFd::from_raw_fd(fd) };
        let add_path = |p: &PathBuf, rights: u64| -> Result<(), String> {
            let Ok(c) = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()) else { return Ok(()) };
            let pfd = unsafe { libc::open(c.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
            if pfd < 0 {
                return Ok(()); // not on this system
            }
            let is_dir = std::fs::metadata(p).is_ok_and(|m| m.is_dir());
            let allowed = (if is_dir { rights } else { rights & FILE_ONLY }) & handled;
            let rule = PathBeneath { allowed, fd: pfd };
            let r = unsafe {
                libc::syscall(libc::SYS_landlock_add_rule, fd, 1u32 /* PATH_BENEATH */, &rule as *const PathBeneath, 0u32)
            };
            unsafe { libc::close(pfd) };
            if r < 0 {
                Err(format!("{}: {}", p.display(), std::io::Error::last_os_error()))
            } else {
                Ok(())
            }
        };
        for p in read {
            add_path(p, EXECUTE | READ_FILE | READ_DIR)?;
        }
        for p in write {
            add_path(p, handled)?;
        }
        for p in devices {
            add_path(p, READ_FILE | WRITE_FILE | TRUNCATE)?;
        }
        if abi >= 4 {
            for (port, access) in [(connect, 2u64 /* CONNECT_TCP */), (bind, 1u64 /* BIND_TCP */)] {
                if let Some(port) = port {
                    let rule = NetPort { allowed: access, port: port as u64 };
                    if unsafe {
                        libc::syscall(libc::SYS_landlock_add_rule, fd, 2u32 /* NET_PORT */, &rule as *const NetPort, 0u32)
                    } < 0
                    {
                        return Err(format!("port {port}: {}", std::io::Error::last_os_error()));
                    }
                }
            }
        }
        Ok(ruleset)
    }
}

#[cfg(target_os = "linux")]
mod seccomp {
    use libc::sock_filter;

    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xC000_00B7;

    const LD_W_ABS: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
    const JEQ_K: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
    const JGE_K: u16 = 0x35;
    const JSET_K: u16 = 0x45;
    const AND_K: u16 = 0x54; // BPF_ALU | BPF_AND | BPF_K
    const RET_K: u16 = 0x06;
    const ALLOW: u32 = 0x7fff_0000;
    const KILL_PROCESS: u32 = 0x8000_0000;
    const ERRNO: u32 = 0x0005_0000;

    fn st(code: u16, jt: u8, jf: u8, k: u32) -> sock_filter {
        sock_filter { code, jt, jf, k }
    }

    pub fn supported() -> bool {
        // Seccomp filters exist (mode 2) on this kernel and architecture.
        cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) && unsafe { libc::prctl(libc::PR_GET_SECCOMP, 0, 0, 0, 0) } >= 0
    }

    // libc has no kexec_file_load for aarch64 musl: the kernel's number (asm-generic table).
    #[cfg(target_arch = "x86_64")]
    const SYS_KEXEC_FILE_LOAD: i64 = libc::SYS_kexec_file_load;
    #[cfg(target_arch = "aarch64")]
    const SYS_KEXEC_FILE_LOAD: i64 = 294;

    /// System calls a plugin never needs.
    pub(super) fn denied() -> Vec<i64> {
        let mut v: Vec<i64> = vec![
            libc::SYS_ptrace,
            libc::SYS_process_vm_readv,
            libc::SYS_process_vm_writev,
            libc::SYS_mount,
            libc::SYS_umount2,
            libc::SYS_pivot_root,
            libc::SYS_chroot,
            libc::SYS_kexec_load,
            SYS_KEXEC_FILE_LOAD,
            libc::SYS_init_module,
            libc::SYS_finit_module,
            libc::SYS_delete_module,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_request_key,
            libc::SYS_userfaultfd,
            libc::SYS_unshare,
            libc::SYS_setns,
            libc::SYS_swapon,
            libc::SYS_swapoff,
            libc::SYS_reboot,
            libc::SYS_acct,
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
            libc::SYS_open_by_handle_at,
            libc::SYS_name_to_handle_at,
            libc::SYS_fanotify_init,
            libc::SYS_quotactl,
            libc::SYS_settimeofday,
            libc::SYS_clock_settime,
            libc::SYS_fsopen,
            libc::SYS_fsmount,
            libc::SYS_move_mount,
            libc::SYS_open_tree,
            libc::SYS_mount_setattr,
            libc::SYS_personality,
            libc::SYS_vhangup,
            libc::SYS_lookup_dcookie,
            // Truncating a file by path: Landlock before ABI 3 (Linux 6.2) doesn't govern it, so a
            // plugin could empty rp-config.toml or the database. ftruncate on a file it opened for
            // writing (which Landlock does govern) still works.
            libc::SYS_truncate,
            // A new session or process group: stopping the plugin ends its process group, so a
            // worker moved out of it would outlive deactivation (without cgroups to catch it).
            // The server puts each plugin program in its own group before this filter applies.
            libc::SYS_setsid,
            libc::SYS_setpgid,
        ];
        #[cfg(target_arch = "x86_64")]
        v.extend([libc::SYS_iopl, libc::SYS_ioperm, libc::SYS_uselib, libc::SYS_modify_ldt]);
        v
    }

    pub fn filter() -> Vec<sock_filter> {
        if !supported() {
            return Vec::new();
        }
        let eperm = ERRNO | libc::EPERM as u32;
        let eacces = ERRNO | libc::EACCES as u32;
        let mut f = vec![st(LD_W_ABS, 0, 0, 4), st(JEQ_K, 1, 0, ARCH), st(RET_K, 0, 0, KILL_PROCESS), st(LD_W_ABS, 0, 0, 0)];
        // x32 system calls (x86_64 numbers with bit 30) are refused outright.
        #[cfg(target_arch = "x86_64")]
        f.extend([st(JGE_K, 0, 1, 0x4000_0000), st(RET_K, 0, 0, eperm)]);
        for nr in denied() {
            f.extend([st(JEQ_K, 0, 1, nr as u32), st(RET_K, 0, 0, eperm)]);
        }
        // clone3 can't be inspected: "not implemented", so the C library falls back to clone.
        f.extend([st(JEQ_K, 0, 1, libc::SYS_clone3 as u32), st(RET_K, 0, 0, ERRNO | libc::ENOSYS as u32)]);
        // clone: no new namespaces.
        let ns = (libc::CLONE_NEWNS | libc::CLONE_NEWCGROUP | libc::CLONE_NEWUTS | libc::CLONE_NEWIPC | libc::CLONE_NEWUSER | libc::CLONE_NEWPID | libc::CLONE_NEWNET) as u32 | 0x80 /* CLONE_NEWTIME */;
        f.extend([st(JEQ_K, 0, 4, libc::SYS_clone as u32), st(LD_W_ABS, 0, 0, 16), st(JSET_K, 0, 1, ns), st(RET_K, 0, 0, eperm), st(RET_K, 0, 0, ALLOW)]);
        // socket: TCP over IPv4/IPv6 only (no UDP, raw, netlink or unix sockets), and plain TCP:
        // protocol 0 or IPPROTO_TCP (SCTP and MPTCP stream sockets aren't covered by Landlock).
        f.extend([
            st(JEQ_K, 0, 12, libc::SYS_socket as u32),
            st(LD_W_ABS, 0, 0, 16),
            st(JEQ_K, 2, 0, libc::AF_INET as u32),
            st(JEQ_K, 1, 0, libc::AF_INET6 as u32),
            st(RET_K, 0, 0, eacces),
            st(LD_W_ABS, 0, 0, 24),
            st(AND_K, 0, 0, 0xf),
            st(JEQ_K, 0, 4, libc::SOCK_STREAM as u32),
            st(LD_W_ABS, 0, 0, 32),
            st(JEQ_K, 1, 0, 0),
            st(JEQ_K, 0, 1, libc::IPPROTO_TCP as u32),
            st(RET_K, 0, 0, ALLOW),
            st(RET_K, 0, 0, eacces),
        ]);
        // Signals: never to the server, its process group, the program that started it (a
        // launcher such as server.js) or everyone at once (kill(-1)). Landlock scopes signals only
        // from kernel 6.12; this works on every kernel. tkill (an old call; libraries use tgkill)
        // is refused outright, since it takes any thread id of the server.
        let protected = protected_pids();
        f.extend([st(JEQ_K, 0, 1, libc::SYS_tkill as u32), st(RET_K, 0, 0, eperm)]);
        for nr in [libc::SYS_kill, libc::SYS_tgkill, libc::SYS_rt_sigqueueinfo, libc::SYS_rt_tgsigqueueinfo, libc::SYS_pidfd_open] {
            let n = protected.len();
            f.push(st(JEQ_K, 0, (n + 3) as u8, nr as u32));
            f.push(st(LD_W_ABS, 0, 0, 16));
            for (i, p) in protected.iter().enumerate() {
                f.push(st(JEQ_K, (n - i) as u8, 0, *p));
            }
            f.push(st(RET_K, 0, 0, ALLOW));
            f.push(st(RET_K, 0, 0, eperm));
        }
        f.push(st(RET_K, 0, 0, ALLOW));
        f
    }

    /// The process ids (as the low 32 bits the kernel reads) a plugin may not signal: this server,
    /// its process group, its parent and the parent's group (negative: a whole group), and -1.
    fn protected_pids() -> Vec<u32> {
        let me = std::process::id() as i32;
        let parent = unsafe { libc::getppid() };
        let mut v: Vec<i32> = vec![me, -me, -1, -unsafe { libc::getpgid(0) }];
        if parent > 1 {
            v.extend([parent, -parent, -unsafe { libc::getpgid(parent) }]);
        }
        let mut out: Vec<u32> = v.into_iter().filter(|p| *p != 0 && *p != 1 && *p != -0).map(|p| p as u32).collect();
        out.sort_unstable();
        out.dedup();
        out.truncate(16);
        out
    }
}

/// Per-plugin cgroups under the server's own, when it may manage it (delegated).
#[cfg(target_os = "linux")]
mod cgroups {
    use std::path::PathBuf;

    static BASE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

    /// Move the server into a leaf of its cgroup and enable memory, pids and cpu for siblings.
    pub fn init() -> Result<PathBuf, String> {
        if crate::config::env("RP_PLUGIN_CGROUPS", "WP_RS_PLUGIN_CGROUPS").is_some_and(|v| v == "0") {
            return Err("turned off with RP_PLUGIN_CGROUPS=0".into());
        }
        let line = std::fs::read_to_string("/proc/self/cgroup").map_err(|_| "no cgroup information".to_string())?;
        let rel = line.lines().find_map(|l| l.strip_prefix("0::")).ok_or("cgroups v2 isn't in use")?.trim().to_string();
        let mut base = PathBuf::from("/sys/fs/cgroup").join(rel.trim_start_matches('/'));
        // Already moved (a restart in the same group): use the parent.
        if base.file_name().is_some_and(|n| n == "rp-server") {
            base.pop();
        }
        let controllers = std::fs::read_to_string(base.join("cgroup.controllers")).map_err(|_| "the server's cgroup can't be read".to_string())?;
        for c in ["memory", "pids", "cpu"] {
            if !controllers.split_whitespace().any(|x| x == c) {
                return Err(format!("the {c} controller isn't delegated to RustPress (systemd: Delegate=yes)"));
            }
        }
        let others: Vec<i32> =
            std::fs::read_to_string(base.join("cgroup.procs")).unwrap_or_default().lines().filter_map(|l| l.trim().parse().ok()).filter(|p| *p != std::process::id() as i32).collect();
        if !others.is_empty() {
            return Err("other programs share RustPress's cgroup (run it as its own systemd service with Delegate=yes)".into());
        }
        let leaf = base.join("rp-server");
        std::fs::create_dir_all(&leaf).map_err(|e| format!("can't create cgroups here ({e}; systemd: Delegate=yes)"))?;
        std::fs::write(leaf.join("cgroup.procs"), "0").map_err(|e| format!("can't move into its own cgroup ({e})"))?;
        std::fs::write(base.join("cgroup.subtree_control"), "+memory +pids +cpu").map_err(|e| format!("can't enable controllers ({e})"))?;
        let _ = BASE.set(base.clone());
        Ok(base)
    }

    pub fn for_plugin(slug: &str, memory_mb: u64) -> Option<PathBuf> {
        let base = BASE.get()?;
        let d = base.join(format!("plugin-{slug}"));
        std::fs::create_dir_all(&d).ok()?;
        let mb = memory_mb.clamp(64, 8192);
        let _ = std::fs::write(d.join("memory.max"), format!("{}", mb * 1024 * 1024));
        let _ = std::fs::write(d.join("memory.swap.max"), "0");
        let _ = std::fs::write(d.join("pids.max"), "128");
        // At most one CPU's worth of time.
        let _ = std::fs::write(d.join("cpu.max"), "100000 100000");
        Some(d)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Run a shell snippet in the sandbox; its exit code.
    fn run(prep: &Arc<Prepared>, script: &str) -> i32 {
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.arg("-c").arg(script).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        attach(&mut cmd, prep);
        cmd.status().map(|s| s.code().unwrap_or(-1)).unwrap_or(-2)
    }

    fn command_exists(c: &str) -> bool {
        std::process::Command::new("sh").arg("-c").arg(format!("command -v {c}")).output().is_ok_and(|o| o.status.success())
    }

    /// A plugin program can't leave its process group (setsid, setpgid), so stopping the group on
    /// deactivation stops all of it (audit 2026-12).
    #[test]
    fn no_new_session_or_group() {
        let d = seccomp::denied();
        assert!(d.contains(&libc::SYS_setsid) && d.contains(&libc::SYS_setpgid));
        if !seccomp::supported() || !std::path::Path::new("/usr/bin/python3").exists() {
            return;
        }
        let only_filter = std::sync::Arc::new(Prepared { ruleset: None, filter: seccomp::filter(), cgroup_procs: None, nproc: 0, cgroup: None, program: None, tmp: std::env::temp_dir() });
        assert_ne!(run(&only_filter, "/usr/bin/python3 -c 'import os; os.setsid()'"), 0, "setsid refused");
        assert_ne!(run(&only_filter, "/usr/bin/python3 -c 'import os; os.setpgid(0, 0)'"), 0, "setpgid refused");
        assert_eq!(run(&only_filter, "/usr/bin/python3 -c 'import os; os.getpid()'"), 0, "python starts");
    }

    /// Processes in user namespaces this user owns (rootless containers) count toward the cap,
    /// as the kernel counts them: the namespace owner is readable.
    #[test]
    fn namespace_owner_is_read() {
        // The first namespace belongs to root; one made by this user (if any) to this user.
        if let Some(o) = ns_owner(Path::new("/proc/self/ns/user")) {
            let me = unsafe { libc::getuid() };
            assert!(o == 0 || o == me, "{o}");
        }
        assert!(ns_owner(Path::new("/nonexistent")).is_none());
    }

    #[test]
    fn contains_files_and_sockets() {
        if !status().available() {
            eprintln!("no Landlock/seccomp here; skipped");
            return;
        }
        let root = std::env::temp_dir().join(format!("rp-sbx-{}", std::process::id()));
        let plugin = root.join("plugins/p");
        let other = root.join("plugins/other");
        let sdk = root.join("sdk");
        for d in [&plugin, &other, &sdk] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(plugin.join("main.txt"), "ok").unwrap();
        std::fs::write(root.join("rp-config.toml"), "secret_key = 'x'").unwrap();
        std::fs::write(other.join("x.php"), "<?php").unwrap();
        let prep = prepare(&Spec { slug: "sbx-test", dir: &plugin, sdk: &sdk, program: "/bin/sh", bind_port: None, memory_mb: 128 }).expect("prepared");
        let p = |x: &Path| x.display().to_string();
        assert_eq!(run(&prep, &format!("cat {}", p(&plugin.join("main.txt")))), 0, "own files readable");
        assert_ne!(run(&prep, &format!("cat {}", p(&root.join("rp-config.toml")))), 0, "config unreadable");
        assert_ne!(run(&prep, &format!("cat {}", p(&other.join("x.php")))), 0, "other plugins unreadable");
        assert_ne!(run(&prep, &format!("echo x > {}", p(&plugin.join("new.txt")))), 0, "plugin folder read-only");
        assert_eq!(run(&prep, &format!("echo x > {}", p(&prep.tmp.join("t.txt")))), 0, "temp writable");
        assert_ne!(run(&prep, "ls $(getent passwd $(id -u) | cut -d: -f6 2>/dev/null || echo /root) >/dev/null"), 0, "home unreadable");
        // UDP refused by seccomp (python or perl may be missing: then skip the check).
        if std::path::Path::new("/usr/bin/python3").exists() {
            assert_ne!(run(&prep, "/usr/bin/python3 -c 'import socket; socket.socket(socket.AF_INET, socket.SOCK_DGRAM)'"), 0, "UDP refused");
            assert_ne!(run(&prep, "/usr/bin/python3 -c 'import socket; socket.socket(socket.AF_UNIX)'"), 0, "unix sockets refused");
            assert_ne!(run(&prep, "/usr/bin/python3 -c 'import socket; socket.socket(socket.AF_INET, socket.SOCK_STREAM, 132)'"), 0, "SCTP refused");
            assert_ne!(run(&prep, "/usr/bin/python3 -c 'import socket; socket.socket(socket.AF_INET, socket.SOCK_STREAM, 262)'"), 0, "MPTCP refused");
            assert_eq!(run(&prep, "/usr/bin/python3 -c 'import socket; socket.socket(socket.AF_INET, socket.SOCK_STREAM, 6); socket.socket()'"), 0, "plain TCP sockets allowed");
            if status().landlock >= 4 {
                assert_ne!(run(&prep, "/usr/bin/python3 -c 'import socket; s=socket.socket(); s.settimeout(2); s.connect((\"1.1.1.1\", 443))'"), 0, "TCP out refused");
            }
        }
        // truncate(2) by path is refused by the system-call filter alone (Landlock before ABI 3
        // doesn't cover it), and with the full sandbox the file can't be emptied either way.
        let cfg = p(&root.join("rp-config.toml"));
        if std::path::Path::new("/usr/bin/python3").exists() {
            let only_filter = std::sync::Arc::new(Prepared { ruleset: None, filter: seccomp::filter(), cgroup_procs: None, nproc: 0, cgroup: None, program: None, tmp: prep.tmp.clone() });
            assert_ne!(run(&only_filter, &format!("/usr/bin/python3 -c 'import os; os.truncate(\"{cfg}\", 0)'")), 0, "filter: truncate(2) refused");
        }
        if command_exists("truncate") {
            assert_ne!(run(&prep, &format!("truncate -s 0 {cfg}")), 0, "can't empty the config");
        }
        assert!(!std::fs::read_to_string(root.join("rp-config.toml")).unwrap().is_empty());
        // Signals: not to the server (this test process) or everyone; its own children, yes.
        assert_ne!(run(&prep, &format!("kill -0 {}", std::process::id())), 0, "server can't be signalled");
        assert_ne!(run(&prep, "kill -0 -1"), 0, "kill(-1) refused");
        assert_eq!(run(&prep, "sleep 5 & kill $!"), 0, "own children can be signalled");
        // The same with the system-call filter alone (kernels before 6.12 have no Landlock signal
        // scoping).
        let only_filter = std::sync::Arc::new(Prepared { ruleset: None, filter: seccomp::filter(), cgroup_procs: None, nproc: 0, cgroup: None, program: None, tmp: prep.tmp.clone() });
        assert_ne!(run(&only_filter, &format!("kill -0 {}", std::process::id())), 0, "filter: server can't be signalled");
        assert_ne!(run(&only_filter, "kill -0 -1"), 0, "filter: kill(-1) refused");
        assert_eq!(run(&only_filter, "sleep 5 & kill $!"), 0, "filter: own children can be signalled");
        // Control: an unrelated process of this user is still reachable with the filter alone, so
        // the refusals above are the protected list, not a blanket ban.
        let mut other_proc = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        assert_eq!(run(&only_filter, &format!("kill -0 {}", other_proc.id())), 0, "filter: other processes reachable");
        let _ = other_proc.kill();
        // With delegated cgroups (systemd Delegate=yes), the program lands in the plugin's group.
        if let Some(cg) = &prep.cgroup {
            let mut cmd = std::process::Command::new("/bin/cat");
            cmd.arg("/proc/self/cgroup");
            attach(&mut cmd, &prep);
            let out = String::from_utf8_lossy(&cmd.output().unwrap().stdout).to_string();
            assert!(out.trim_end().ends_with("/plugin-sbx-test"), "{out} (cgroup {})", cg.display());
            assert_eq!(std::fs::read_to_string(cg.join("pids.max")).unwrap().trim(), "128");
            eprintln!("cgroups: ok at {}", cg.display());
        } else {
            eprintln!("cgroups: not available ({})", status().cgroup_note);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
