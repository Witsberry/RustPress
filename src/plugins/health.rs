//! Plugin health the owner sees on the Plugins screen:
//!
//! * **Breaker notices.** A background job hook that tripped the queue's circuit breaker
//!   (`queue.rs`): plugin, hook, last error, until when it rests. Written once per trip.
//! * **Turned off after failing to start.** A plugin whose program or WebAssembly module fails
//!   to start or load 3 times within 10 minutes is deactivated, with the reason kept for the
//!   owner, who can turn it on again. Only start-up counts: a hook failing for a visitor never
//!   does (a visitor could make a security plugin fail on purpose to switch it off). Neither does
//!   a start that failed for want of memory, processes or time (a flood could cause those), nor
//!   a plugin listening on a security hook (`hooks::security_hook`): while it can't run, those
//!   checks refuse, and switching it off would let everyone through.
//!
//! Start failures are counted in memory (a few timestamps per plugin), so long-running servers
//! (`rp serve`, FastCGI) see a crash loop; under plain CGI every request is a new process and
//! nothing is counted.

use crate::app::App;
use parking_lot::Mutex;
use serde_json::json;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Breaker trips: `{slug: {hook: {"error", "at", "until", "trips"}}}`.
pub const NOTICES_OPTION: &str = "rp_plugin_notices";
/// Plugins turned off after failing to start: `{slug: {"reason", "error", "at"}}`.
/// Active plugins' security hooks, kept when they register: { slug: [hook…] }. A plugin that is
/// active but didn't load (start or describe failed, bad update, missing interpreter) has no
/// hooks registered, so without this list its checks would silently disappear.
pub const GUARDS_OPTION: &str = "rp_plugin_guards";

type Guards = std::sync::Arc<Vec<(String, Vec<String>)>>;

thread_local! {
    /// The parsed guard list, re-read only when the stored value changes (checked on every
    /// guarded filter call, such as each capability check). Per thread: no lock shared by
    /// every request on the filter path.
    static GUARDS: std::cell::RefCell<(String, Guards)> = std::cell::RefCell::new((String::new(), Default::default()));
}

/// After a plugin registered its hooks: remember its security hooks (writes only on a change).
pub fn remember_guards(app: &App, slug: &str) {
    // Its security checks, and filters it declared fail-closed (a paywall's `the_content`).
    let closed: Vec<String> = app.plugins.active_manifest(slug).map(|m| m.fail_closed).unwrap_or_default();
    let mut hooks: Vec<String> = app.hooks.hooks_of(slug).into_iter().filter(|h| crate::hooks::security_hook(h) || closed.contains(h)).collect();
    hooks.sort();
    hooks.dedup();
    let mut all = app.opt_json(GUARDS_OPTION);
    if !all.is_object() {
        all = json!({});
    }
    let now = json!(hooks);
    if all.get(slug) == Some(&now) || (hooks.is_empty() && all.get(slug).is_none()) {
        return;
    }
    let map = all.as_object_mut().unwrap();
    if hooks.is_empty() {
        map.remove(slug);
    } else {
        map.insert(slug.to_string(), now);
    }
    app.update_option_json(GUARDS_OPTION, &all);
}

/// The plugin was turned off or removed on purpose: its checks go with it.
pub fn forget_guards(app: &App, slug: &str) {
    let mut all = app.opt_json(GUARDS_OPTION);
    if let Some(m) = all.as_object_mut() {
        if m.remove(slug).is_some() {
            app.update_option_json(GUARDS_OPTION, &all);
        }
    }
}

fn stored_guards(app: &App) -> Guards {
    let raw = app.opt(GUARDS_OPTION);
    if raw.is_empty() || raw == "a:0:{}" {
        return Default::default();
    }
    if let Some(g) = GUARDS.with_borrow(|g| (g.0 == raw).then(|| g.1.clone())) {
        return g;
    }
    // Stored serialized like other array options; parsed only when it changed. Outside the
    // borrow: reading the option can run option filters, which can come back here.
    let parsed = crate::util::maybe_unserialize(&raw).as_object().cloned().unwrap_or_default();
    let g: Guards = std::sync::Arc::new(parsed.into_iter().map(|(s, v)| (s, v.as_array().map(|a| a.iter().filter_map(|h| h.as_str().map(String::from)).collect()).unwrap_or_default())).collect());
    GUARDS.set((raw, g.clone()));
    g
}

/// An active plugin that guards `hook` but isn't running (so its check would be skipped).
/// Safe mode runs without plugins on purpose (recovery), so nothing is missing there.
pub fn missing_guard(app: &App, hook: &str) -> Option<String> {
    let guards = stored_guards(app);
    if guards.is_empty() || crate::safe_mode::active() {
        return None;
    }
    // Usually every guard is running: a map lookup each, no option parsing.
    let down: Vec<&String> = guards.iter().filter(|(s, hs)| hs.iter().any(|h| h == hook) && !app.plugins.is_active(s)).map(|(s, _)| s).collect();
    if down.is_empty() {
        return None;
    }
    let active = super::active_slugs(app);
    down.into_iter().find(|s| active.contains(s)).cloned()
}

pub const AUTO_OFF_OPTION: &str = "rp_plugin_auto_off";

/// Start failures within this window...
pub const START_WINDOW: i64 = 600;
/// ...that turn a plugin off.
pub const START_FAILURES: usize = 3;
/// Notices older than this aren't shown.
const NOTICE_DAYS: i64 = 7;

/// A plugin's error as kept and shown: control characters (terminal escapes, newlines) removed,
/// runs of spaces collapsed, at most 300 characters. Still escaped where it is shown.
pub fn clean_error(e: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in e.chars() {
        if c.is_control() || c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
        if out.chars().count() >= 300 {
            out.push('…');
            break;
        }
    }
    out
}

/// Keep a breaker trip for the Plugins screen (one database write per trip).
pub fn record_trip(app: &App, slug: &str, hook: &str, error: &str, until: i64, trips: u32) {
    let mut all = app.opt_json(NOTICES_OPTION);
    if !all.is_object() {
        all = json!({});
    }
    let map = all.as_object_mut().unwrap();
    if !map.contains_key(slug) && map.len() >= 200 {
        return;
    }
    let hooks = map.entry(slug.to_string()).or_insert_with(|| json!({}));
    if !hooks.is_object() {
        *hooks = json!({});
    }
    let hooks = hooks.as_object_mut().unwrap();
    if !hooks.contains_key(hook) && hooks.len() >= 20 {
        // The oldest gives way.
        if let Some(oldest) = hooks.iter().min_by_key(|(_, v)| v["at"].as_i64().unwrap_or(0)).map(|(k, _)| k.clone()) {
            hooks.remove(&oldest);
        }
    }
    let hook: String = clean_error(hook).chars().take(120).collect();
    hooks.insert(hook, json!({"error": clean_error(error), "at": chrono::Utc::now().timestamp(), "until": until, "trips": trips}));
    app.update_option_json(NOTICES_OPTION, &all);
}

/// A plugin's breaker notices from the last week: (hook, last error, when, rests until, trips).
pub fn notices(app: &App, slug: &str) -> Vec<(String, String, i64, i64, u32)> {
    let since = chrono::Utc::now().timestamp() - NOTICE_DAYS * 86_400;
    let mut out: Vec<_> = app.opt_json(NOTICES_OPTION)[slug]
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(_, v)| v["at"].as_i64().unwrap_or(0) >= since)
                .map(|(h, v)| (h.clone(), v["error"].as_str().unwrap_or("").to_string(), v["at"].as_i64().unwrap_or(0), v["until"].as_i64().unwrap_or(0), v["trips"].as_u64().unwrap_or(0) as u32))
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|n| std::cmp::Reverse(n.2));
    out
}

/// Why a plugin was turned off by itself, if it was: (reason, error, when).
pub fn auto_off(app: &App, slug: &str) -> Option<(String, String, i64)> {
    let v = &app.opt_json(AUTO_OFF_OPTION)[slug];
    v.is_object().then(|| (v["reason"].as_str().unwrap_or("").to_string(), v["error"].as_str().unwrap_or("").to_string(), v["at"].as_i64().unwrap_or(0)))
}

/// Forget a plugin's notices and why it was turned off (it was turned on again, updated or
/// removed). Writes only when there is something to forget.
pub fn clear(app: &App, slug: &str) {
    for name in [NOTICES_OPTION, AUTO_OFF_OPTION] {
        let mut all = app.opt_json(name);
        if let Some(m) = all.as_object_mut() {
            if m.remove(slug).is_some() {
                app.update_option_json(name, &all);
            }
        }
    }
    STARTS.lock().remove(slug);
}

/// A start that failed for a reason outside the plugin (memory, processes, files, time, a signal
/// from outside): a flood of visitors could cause it, so it never counts toward turning one off.
pub fn transient(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    [
        "resource temporarily unavailable",
        "cannot allocate memory",
        "out of memory",
        "too many open files",
        "no space left",
        "timed out",
        "timeout",
        "did not start listening",
        "address already in use",
        "eaddrinuse",
        "os error 98",
        "signal:",
        "os error 11",
        "os error 12",
        "os error 23",
        "os error 24",
        "os error 28",
        "safe mode",
    ]
    .iter()
    .any(|m| e.contains(m))
}

static STARTS: LazyLock<Mutex<HashMap<String, Vec<i64>>>> = LazyLock::new(Default::default);

/// Count a failed start at time `t`; true when it makes `START_FAILURES` within `START_WINDOW`
/// (the plugin should be turned off). O(1): at most `START_FAILURES` times kept per plugin.
pub fn count_start_failure(slug: &str, error: &str, t: i64) -> bool {
    if transient(error) {
        return false;
    }
    let mut m = STARTS.lock();
    if m.len() > 1_000 {
        m.retain(|_, v| v.last().is_some_and(|l| t - l < START_WINDOW));
    }
    let v = m.entry(slug.to_string()).or_default();
    v.retain(|at| t - at < START_WINDOW);
    v.push(t);
    if v.len() > START_FAILURES {
        v.remove(0);
    }
    v.len() >= START_FAILURES
}

/// A plugin's program or module failed to start or load. Under plain CGI nothing is counted.
pub fn start_failed(app: &App, slug: &str, error: &str) {
    if crate::cgi::is_plain() {
        return;
    }
    if count_start_failure(slug, error, chrono::Utc::now().timestamp()) {
        app.plugins.auto_deactivate(app, slug, error);
    }
}

/// The same from inside a running call (no site at hand, and the visitor shouldn't wait for it).
pub fn start_failed_in_call(slug: &str, error: &str) {
    if crate::cgi::is_plain() || slug.is_empty() {
        return;
    }
    if count_start_failure(slug, error, chrono::Utc::now().timestamp()) {
        let Some(app) = crate::ai::app_ref() else { return };
        let (slug, error) = (slug.to_string(), error.to_string());
        let _ = std::thread::Builder::new().name("rp-plugin-off".into()).spawn(move || app.plugins.auto_deactivate(&app, &slug, &error));
    }
}

/// Whether a plugin listens on a hook that decides who gets in or what they may do.
pub fn guards_security(app: &App, slug: &str) -> bool {
    app.hooks.hooks_of(slug).iter().any(|h| crate::hooks::security_hook(h)) || stored_guards(app).iter().any(|(s, hs)| s == slug && !hs.is_empty())
}

/// Keep why a plugin was turned off (one write, at deactivation).
pub fn record_auto_off(app: &App, slug: &str, error: &str) {
    let mut all = app.opt_json(AUTO_OFF_OPTION);
    if !all.is_object() {
        all = json!({});
    }
    let reason = format!("Turned off by RustPress: it failed to start {START_FAILURES} times within {} minutes.", START_WINDOW / 60);
    all[slug] = json!({"reason": reason, "error": clean_error(error), "at": chrono::Utc::now().timestamp()});
    app.update_option_json(AUTO_OFF_OPTION, &all);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_cleaned_for_the_screen() {
        assert_eq!(clean_error("bad\x1b[31m red\r\n\tline\u{202e}x"), "bad [31m red line x");
        let long = "é".repeat(1000);
        let c = clean_error(&long);
        assert_eq!(c.chars().count(), 301);
        assert!(c.ends_with('…'));
        assert_eq!(clean_error("  \n "), "");
    }

    #[test]
    fn three_start_failures_in_ten_minutes_turn_a_plugin_off() {
        let s = "health-test-starts";
        let t = 5_000_000;
        assert!(!count_start_failure(s, "the plugin service exited early (exit status: 1)", t));
        assert!(!count_start_failure(s, "the plugin service exited early (exit status: 1)", t + 100));
        // Spread out over more than ten minutes: the first one no longer counts.
        assert!(!count_start_failure(s, "describe failed: bad", t + 650));
        assert!(count_start_failure(s, "describe failed: bad", t + 660));
        // A flood can cause these: never counted.
        let s2 = "health-test-transient";
        for i in 0..10 {
            for e in [
                "Resource temporarily unavailable (os error 11)",
                "Cannot allocate memory (os error 12)",
                "the plugin service did not start listening on port 1",
                "the plugin service exited early (signal: 9 (SIGKILL))",
                "describe failed: timed out",
            ] {
                assert!(!count_start_failure(s2, e, t + i), "{e}");
            }
        }
    }
}
