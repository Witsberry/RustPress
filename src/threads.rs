//! How many threads RustPress starts. Shared hosts (CloudLinux LVE, cgroups) often report dozens of
//! CPUs but cap an account at a few dozen processes and threads in all: sizing by CPU count alone
//! fails there ("can't spawn worker thread"). The budget follows the account's process limit.

/// How many more threads this account may start, when the system limits it: the user's process
/// limit (RLIMIT_NPROC, counted over all of this user's threads) and each enclosing cgroup's
/// pids.max (counted against that cgroup's own pids.current), whichever leaves fewer.
pub fn headroom() -> Option<u64> {
    let mut best: Option<u64> = None;
    let mut take = |n: u64| best = Some(best.map_or(n, |b: u64| b.min(n)));
    #[cfg(unix)]
    {
        let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if unsafe { libc::getrlimit(libc::RLIMIT_NPROC, &mut l) } == 0 && l.rlim_cur != libc::RLIM_INFINITY {
            take((l.rlim_cur as u64).saturating_sub(used()));
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(rel) = std::fs::read_to_string("/proc/self/cgroup").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("0::").map(|s| s.trim().to_string()))) {
        let num = |p: &std::path::Path, f: &str| std::fs::read_to_string(p.join(f)).ok().and_then(|t| t.trim().parse::<u64>().ok());
        let mut p = std::path::PathBuf::from("/sys/fs/cgroup").join(rel.trim_start_matches('/'));
        loop {
            if let Some(max) = num(&p, "pids.max") {
                take(max.saturating_sub(num(&p, "pids.current").unwrap_or(0)));
            }
            if !p.pop() || p == std::path::Path::new("/sys/fs/cgroup") {
                break;
            }
        }
    }
    best
}

/// Threads already used by this user's processes (Linux), counted against RLIMIT_NPROC.
fn used() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let uid = unsafe { libc::getuid() };
        let mut n = 0u64;
        if let Ok(rd) = std::fs::read_dir("/proc") {
            for e in rd.flatten() {
                if !e.file_name().to_str().is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit())) {
                    continue;
                }
                let Ok(status) = std::fs::read_to_string(e.path().join("status")) else { continue };
                let field = |k: &str| status.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.split_whitespace().next().unwrap_or("").to_string());
                if field("Uid:").and_then(|u| u.parse::<u32>().ok()) == Some(uid) {
                    n += field("Threads:").and_then(|t| t.parse().ok()).unwrap_or(1);
                }
            }
        }
        n
    }
    #[cfg(not(target_os = "linux"))]
    0
}

/// Worker and blocking threads for the server: `threads` in the config or RP_THREADS sets the
/// workers; else up to 8 by CPU count, fewer under a process limit (a quarter of what's left
/// for workers, half for blocking work, leaving room for plugins, PHP and cron).
pub fn server(configured: Option<usize>) -> (usize, usize) {
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let mut workers = configured.filter(|n| *n > 0).unwrap_or_else(|| cpus.min(8));
    let mut blocking = 64usize;
    if let Some(left) = headroom() {
        let left = left as usize;
        if configured.is_none() {
            workers = workers.min((left / 4).max(1));
        }
        blocking = blocking.min((left / 2).max(4));
    }
    (workers.max(1), blocking.max(2))
}

/// FastCGI connection threads, by the same rule.
pub fn fastcgi(configured: Option<usize>) -> usize {
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let mut n = configured.unwrap_or(cpus * 4).clamp(2, 256);
    if configured.is_none() {
        if let Some(left) = headroom() {
            n = n.min((left as usize / 2).max(2));
        }
    }
    n
}

/// The server's runtime, sized for this host; if threads can't be started, again with the least.
pub fn runtime(configured: Option<usize>) -> tokio::runtime::Runtime {
    let (workers, blocking) = server(configured);
    let build = |w: usize, b: usize| std::panic::catch_unwind(|| tokio::runtime::Builder::new_multi_thread().worker_threads(w).max_blocking_threads(b).enable_all().build());
    match build(workers, blocking) {
        Ok(Ok(rt)) => rt,
        _ => {
            eprintln!("Couldn't start {workers} worker threads (the host limits processes); running with 1.");
            match build(1, 4) {
                Ok(Ok(rt)) => rt,
                _ => {
                    eprintln!("This host allows no more threads. Close other programs of this account, or ask the host about its process limit (ulimit -u).");
                    std::process::exit(1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_are_sane() {
        let (w, b) = super::server(None);
        assert!((1..=8).contains(&w) && b >= 2, "{w} {b}");
        assert_eq!(super::server(Some(3)).0.min(3), super::server(Some(3)).0);
        assert!(super::fastcgi(Some(1)) >= 2);
    }
}
