//! The site's error log: everything that goes wrong (plugin failures, PHP errors, database errors,
//! template errors, crashes, failed emails and scheduled events, update problems) plus notable
//! events, one file per day in `rp-content/logs/`, split into parts of at most `log_max_lines`
//! lines (`2026-11-29.log`, `2026-11-29.2.log`…). The folder is never served over HTTP; Tools ›
//! Logs shows it to administrators and agents read it with `read_logs`. Secrets (passwords in
//! addresses, API keys, tokens) are masked before anything is written. Kept 30 days.
//!
//! Line format: `2026-11-29 17:42:01 ERROR plugin:grab | message` (newlines become ` ⏎ `).

use parking_lot::Mutex;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Error,
    Warning,
    Info,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warning => "WARNING",
            Level::Info => "INFO",
        }
    }
}

struct Sink {
    dir: PathBuf,
    max_lines: usize,
    /// (date, part, lines in that part)
    current: Option<(String, u32, usize)>,
}

static SINK: OnceLock<Mutex<Sink>> = OnceLock::new();

pub fn init(content_dir: &Path, max_lines: usize) {
    let _ = SINK.set(Mutex::new(Sink { dir: content_dir.join("logs"), max_lines: max_lines.max(100), current: None }));
}

pub fn dir() -> Option<PathBuf> {
    SINK.get().map(|s| s.lock().dir.clone())
}

fn part_path(dir: &Path, date: &str, part: u32) -> PathBuf {
    if part <= 1 { dir.join(format!("{date}.log")) } else { dir.join(format!("{date}.{part}.log")) }
}

/// Mask secrets: passwords in URLs, key=value secrets, bearer tokens and common API key shapes.
pub fn redact(s: &str) -> String {
    static RES: OnceLock<Vec<(regex::Regex, &'static str)>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        vec![
            (regex::Regex::new(r"(?i)([a-z][a-z0-9+.-]*://[^\s:/@]+:)[^\s@/]+@").unwrap(), "${1}***@"),
            (regex::Regex::new(r"(?i)\b(bearer|basic)\s+[a-z0-9._~+/=-]{8,}").unwrap(), "${1} ***"),
            (regex::Regex::new(r#"(?i)\b(password|passwd|pwd|secret|secret_key|api[_-]?key|token)(["']?\s*[:=]\s*["']?)[^\s"'&,;]+"#).unwrap(), "${1}${2}***"),
            // One-time keys in links (password reset, activation, confirmation).
            (regex::Regex::new(r"(?i)([?&](?:key|rp_key|activation_key|confirm_key|reset_key|moderation-hash)=)[^&\s#]+").unwrap(), "${1}***"),
            (regex::Regex::new(r"\b(sk-[A-Za-z0-9_-]{12,}|sk-ant-[A-Za-z0-9_-]{12,}|AIza[0-9A-Za-z_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,})").unwrap(), "***"),
        ]
    });
    let mut out = s.to_string();
    for (re, rep) in res {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out
}

const MAX_PARTS_PER_DAY: u32 = 50;

/// One line, secrets masked, no control characters (escape sequences would act on the terminal
/// of whoever reads the log), at most 8000 characters.
pub(crate) fn clean(msg: &str) -> String {
    let msg = redact(msg.trim()).replace("\r\n", "\n").replace('\n', " ⏎ ");
    msg.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).take(8000).collect()
}

/// Write one entry. Also printed to standard error (journalctl, docker logs).
pub fn write(level: Level, source: &str, msg: &str) {
    let now = chrono::Utc::now();
    let msg = clean(msg);
    let source: String = source.chars().filter(|c| !c.is_whitespace() && *c != '|').take(60).collect();
    let line = format!("{} {} {} | {msg}", now.format("%Y-%m-%d %H:%M:%S"), level.as_str(), if source.is_empty() { "site" } else { &source });
    eprintln!("{line}");
    let Some(sink) = SINK.get() else { return };
    let mut s = sink.lock();
    let date = now.format("%Y-%m-%d").to_string();
    if s.current.as_ref().is_none_or(|(d, _, _)| *d != date) {
        // Continue the newest part of today (after a restart), or start the day.
        let _ = std::fs::create_dir_all(&s.dir);
        let mut part = 1;
        while part_path(&s.dir, &date, part + 1).exists() {
            part += 1;
        }
        let lines = std::fs::read_to_string(part_path(&s.dir, &date, part)).map(|t| t.lines().count()).unwrap_or(0);
        s.current = Some((date.clone(), part, lines));
    }
    let (d, mut part, mut lines) = s.current.clone().unwrap_or((date.clone(), 1, 0));
    if lines >= s.max_lines {
        part += 1;
        lines = 0;
    }
    // A day's log is capped (a flood can't fill the disk); stderr still gets every line.
    if part > MAX_PARTS_PER_DAY {
        s.current = Some((d, part, lines));
        return;
    }
    let path = part_path(&s.dir, &d, part);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        #[cfg(unix)]
        if lines == 0 {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        let _ = writeln!(f, "{line}");
        lines += 1;
    }
    s.current = Some((d, part, lines));
}

pub fn error(source: &str, msg: &str) {
    write(Level::Error, source, msg);
}

pub fn info(source: &str, msg: &str) {
    write(Level::Info, source, msg);
}

pub fn warning(source: &str, msg: &str) {
    write(Level::Warning, source, msg);
}

/// For `App::log`, which is called with plain messages: work out where it came from and how bad it is.
pub fn classify(msg: &str) -> (Level, String) {
    let lower = msg.to_ascii_lowercase();
    let level = if ["failed", "could not", "given up", "error", "stopped:", "is missing", "crash", "panicked"].iter().any(|w| lower.contains(w)) {
        Level::Error
    } else if ["rolled back", "may leak", "not activated", "unavailable", "restarted", "warning", "not sent"].iter().any(|w| lower.contains(w)) {
        Level::Warning
    } else {
        Level::Info
    };
    let word = |prefix: &str| lower.strip_prefix(prefix).and_then(|r| r.split_whitespace().next()).map(|s| s.trim_end_matches(':').to_string());
    let source = if let Some(rest) = msg.strip_prefix('[') {
        format!("plugin:{}", rest.split(']').next().unwrap_or(""))
    } else if let Some(slug) = word("plugin ").or_else(|| word("active plugin ")).or_else(|| word("example plugin ")) {
        format!("plugin:{slug}")
    } else if let Some(i) = lower.find(" in plugin ") {
        format!("plugin:{}", lower[i + 11..].split(|c: char| c == ':' || c.is_whitespace()).next().unwrap_or(""))
    } else if lower.starts_with("email") {
        "email".into()
    } else if lower.starts_with("cron") || lower.starts_with("scheduled") {
        "cron".into()
    } else if lower.starts_with("tailwind") {
        "tailwind".into()
    } else if lower.starts_with("theme") {
        "theme".into()
    } else if lower.starts_with("update") || lower.contains("rustpress ") && lower.contains("update") {
        "update".into()
    } else if lower.starts_with("change") || lower.contains("rust build") {
        "ai".into()
    } else if lower.starts_with("cleanup") {
        "cleanup".into()
    } else {
        "site".into()
    };
    (level, source)
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Entry {
    pub time: String,
    pub level: String,
    pub source: String,
    pub message: String,
}

fn parse(line: &str) -> Option<Entry> {
    let (head, message) = line.split_once(" | ")?;
    let mut p = head.split(' ');
    let (d, t, level, source) = (p.next()?, p.next()?, p.next()?, p.next()?);
    Some(Entry { time: format!("{d} {t}"), level: level.into(), source: source.into(), message: message.into() })
}

/// Days that have a log, newest first, with (entries, errors).
pub fn days() -> Vec<(String, usize, usize)> {
    let Some(dir) = dir() else { return vec![] };
    let mut by_day: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(day) = name.strip_suffix(".log").map(|n| n.split('.').next().unwrap_or("").to_string()) else { continue };
        if day.len() != 10 {
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        let entry = by_day.entry(day).or_default();
        entry.0 += text.lines().count();
        entry.1 += text.lines().filter(|l| l.contains(" ERROR ")).count();
    }
    by_day.into_iter().rev().map(|(d, (n, e))| (d, n, e)).collect()
}

pub struct Query<'a> {
    pub day: &'a str,
    pub level: &'a str,
    pub source: &'a str,
    pub search: &'a str,
    pub offset: usize,
    pub limit: usize,
}

/// Entries of one day (all its parts), newest first, filtered. Returns (page, total matches).
pub fn read(q: &Query) -> (Vec<Entry>, usize) {
    let Some(dir) = dir() else { return (vec![], 0) };
    if q.day.len() != 10 || !q.day.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return (vec![], 0);
    }
    let mut all = Vec::new();
    let mut part = 1;
    while let Ok(text) = std::fs::read_to_string(part_path(&dir, q.day, part)) {
        all.extend(text.lines().filter_map(parse));
        part += 1;
    }
    let search = q.search.to_lowercase();
    let level = q.level.to_ascii_uppercase();
    let matching: Vec<Entry> = all
        .into_iter()
        .rev()
        .filter(|e| level.is_empty() || level == "ALL" || e.level == level || (level == "PROBLEMS" && e.level != "INFO"))
        .filter(|e| q.source.is_empty() || e.source == q.source || e.source.starts_with(&format!("{}:", q.source)))
        .filter(|e| search.is_empty() || e.message.to_lowercase().contains(&search) || e.source.to_lowercase().contains(&search))
        .collect();
    let total = matching.len();
    (matching.into_iter().skip(q.offset).take(q.limit).collect(), total)
}

/// Remove days older than `keep_days`; returns (files, bytes).
pub fn prune(keep_days: i64, dry: bool) -> (usize, u64) {
    let Some(dir) = dir() else { return (0, 0) };
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(keep_days)).format("%Y-%m-%d").to_string();
    let mut n = (0, 0);
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let day = name.split('.').next().unwrap_or("");
        if day.len() == 10 && name.ends_with(".log") && day < cutoff.as_str() {
            n.0 += 1;
            n.1 += e.metadata().map(|m| m.len()).unwrap_or(0);
            if !dry {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    #[test]
    fn masks_secrets() {
        let s = super::redact("db mysql://root:hunter2@localhost/x password=abc123 Authorization: Bearer abcdefghijkl key sk-ant-abcdefghijklmnop");
        assert!(!s.contains("hunter2") && !s.contains("abc123") && !s.contains("abcdefghijkl") && !s.contains("sk-ant-abcdef"), "{s}");
        assert!(s.contains("mysql://root:***@localhost"), "{s}");
        let s = super::redact("visit https://x.test/rp-login?action=rp&key=AbC123xyz&login=admin");
        assert!(!s.contains("AbC123xyz") && s.contains("login=admin"), "{s}");
    }

    #[test]
    fn no_control_characters_in_the_log() {
        let m = super::clean("boom \x1b[2J\x1b]0;pwned\x07 \r done\nnext");
        assert!(!m.contains('\x1b') && !m.contains('\x07') && !m.contains('\r') && m.contains("done ⏎ next"), "{m:?}");
    }

    #[test]
    fn classifies_messages() {
        assert_eq!(super::classify("plugin grab failed on filter the_content: boom"), (super::Level::Error, "plugin:grab".into()));
        assert_eq!(super::classify("[hello-js] hi"), (super::Level::Info, "plugin:hello-js".into()));
        assert_eq!(super::classify("email to a@b.c failed: x").1, "email");
        assert_eq!(super::classify("shortcode [x] in plugin acme: bad").1, "plugin:acme");
    }
}

// ------------------------------------------------------------------ browser errors

/// Where pages send JavaScript errors (same origin only).
pub const BROWSER_PATH: &str = "/rp-log";

/// The script that reports JavaScript errors from the site's own pages: uncaught errors and
/// rejected promises, at most 10 different ones per page view, sent with sendBeacon.
pub fn browser_script(admin: bool) -> String {
    format!(
        "<script>(function(){{var n=0,seen={{}};function send(d){{if(n>=10||!navigator.sendBeacon)return;var k=d.m+'|'+d.f+'|'+d.l;if(seen[k])return;seen[k]=1;n++;d.u=location.href.slice(0,300);d.a={a};try{{navigator.sendBeacon('{BROWSER_PATH}',JSON.stringify(d));}}catch(_){{}}}}\
addEventListener('error',function(e){{if(!e||!e.message)return;send({{m:String(e.message).slice(0,500),f:String(e.filename||'').slice(0,300),l:e.lineno||0,c:e.colno||0,k:'error'}});}});\
addEventListener('unhandledrejection',function(e){{var r=e&&e.reason;send({{m:String((r&&(r.stack||r.message))||r).slice(0,500),f:'',l:0,c:0,k:'promise'}});}});}})();</script>",
        a = if admin { 1 } else { 0 }
    )
}

/// Per-address and site-wide limits for browser reports (a public endpoint).
static BROWSER_RATE: Mutex<Option<(std::time::Instant, std::collections::HashMap<String, u32>, u32)>> = Mutex::new(None);

fn allow_browser_report(ip: &str) -> bool {
    let mut g = BROWSER_RATE.lock();
    let now = std::time::Instant::now();
    let state = g.get_or_insert_with(|| (now, Default::default(), 0));
    if now.duration_since(state.0).as_secs() >= 60 || state.1.len() > 10_000 {
        *state = (now, Default::default(), 0);
    }
    // Per network for IPv6 (one host has a whole /64).
    let per_ip = state.1.entry(crate::throttle::net(ip)).or_insert(0);
    if *per_ip >= 20 || state.2 >= 300 {
        return false;
    }
    *per_ip += 1;
    state.2 += 1;
    true
}

/// Receive one browser error. Always answers 204 (nothing to learn for a caller).
pub fn browser(app: &crate::app::App, req: &crate::http::Req) -> crate::http::Resp {
    let done = crate::http::Resp::new(204, "text/plain", Vec::new());
    if req.method != "POST" || req.body.len() > 4096 || !app.opt_json("rp_browser_logs").as_bool().unwrap_or(true) {
        return done;
    }
    // Only the site's own pages report (Origin, or Referer when a browser leaves Origin out).
    let home = app.home_url("/");
    let origin_of = |u: &str| u.split('/').take(3).collect::<Vec<_>>().join("/");
    let site = origin_of(&home);
    let from = if !req.header("origin").is_empty() { req.header("origin").to_string() } else { origin_of(req.header("referer")) };
    if from.is_empty() || !from.eq_ignore_ascii_case(&site) || !allow_browser_report(&req.remote) {
        return done;
    }
    let Ok(d) = serde_json::from_slice::<serde_json::Value>(&req.body) else { return done };
    let s = |k: &str, n: usize| d[k].as_str().unwrap_or("").chars().take(n).collect::<String>();
    let (msg, file, page) = (s("m", 500), s("f", 300), s("u", 300));
    // Noise from browser extensions and other sites' scripts isn't the site's problem.
    if msg.is_empty() || msg == "Script error." || (!file.is_empty() && !file.starts_with(&site)) || !page.starts_with(&site) {
        return done;
    }
    let at = if file.is_empty() { String::new() } else { format!(" at {}:{}:{}", file.trim_start_matches(&site), d["l"].as_u64().unwrap_or(0), d["c"].as_u64().unwrap_or(0)) };
    let ua: String = req.header("user-agent").chars().take(120).collect();
    // "admin" from what the server knows (a signed-in administrator on an admin page), never the report.
    let admin = page.trim_start_matches(&site).starts_with(crate::routes::ADMIN) && crate::app::current_user_id() > 0 && app.current_user_can("manage_options");
    let source = if admin { "browser:admin" } else { "browser" };
    write(Level::Error, source, &format!("{msg}{at} on {} ({ua})", page.trim_start_matches(&site)));
    done
}

/// Delete one day's log (all its parts), or every day's with `None`. Only files named like logs
/// (`YYYY-MM-DD.log`, `YYYY-MM-DD.N.log`) in the log folder are touched. Returns files removed.
pub fn delete(day: Option<&str>) -> usize {
    let Some(sink) = SINK.get() else { return 0 };
    let mut s = sink.lock();
    let mut n = 0;
    for e in std::fs::read_dir(&s.dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".log") else { continue };
        let mut parts = stem.splitn(2, '.');
        let d = parts.next().unwrap_or("");
        let part_ok = parts.next().is_none_or(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
        let is_log = d.len() == 10 && d.chars().all(|c| c.is_ascii_digit() || c == '-') && part_ok;
        if is_log && day.is_none_or(|x| x == d) && e.file_type().is_ok_and(|t| t.is_file()) && std::fs::remove_file(e.path()).is_ok() {
            n += 1;
        }
    }
    s.current = None; // start the day's numbering again
    n
}
