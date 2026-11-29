//! Scheduled events (wp-cron).
//!
//! Stored exactly like WordPress, in the `cron` option:
//! `{ "<timestamp>": { "<hook>": { "<md5 of serialized args>": {"schedule", "args", "interval"} } }, "version": 2 }`
//! so events already in an imported WordPress database show up and keep running.
//!
//! A background thread in `rp serve` runs due events every 30 seconds — no visitors needed.
//! `/rp-cron` (and `/wp-cron.php`) run them on demand for setups that prefer a system cron job.

use crate::app::App;
use crate::hooks;
use md5::{Digest, Md5};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};

static LOCK: Mutex<()> = Mutex::new(());
static IN_FILTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Built-in recurrences plus any a plugin adds through the `cron_schedules` filter.
pub fn schedules(app: &App) -> Map<String, Value> {
    let base = json!({
        "hourly": {"interval": 3600, "display": "Once Hourly"},
        "twicedaily": {"interval": 43200, "display": "Twice Daily"},
        "daily": {"interval": 86400, "display": "Once Daily"},
        "weekly": {"interval": 604800, "display": "Once Weekly"},
    });
    // A plugin that schedules while it is being asked for its schedules would loop; inner calls
    // see the built-in recurrences only.
    if IN_FILTER.load(std::sync::atomic::Ordering::SeqCst) > 0 {
        return base.as_object().cloned().unwrap();
    }
    IN_FILTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let v = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hooks::apply_filters(app, "cron_schedules", base.clone(), &[]))).unwrap_or(base.clone());
    IN_FILTER.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    v.as_object().cloned().filter(|o| !o.is_empty()).unwrap_or_else(|| base.as_object().cloned().unwrap())
}

fn key(args: &Value) -> String {
    let a = if args.is_array() { args.clone() } else { json!([]) };
    hex::encode(Md5::digest(crate::util::php_serialize(&a).as_bytes()))
}

fn load(app: &App) -> Map<String, Value> {
    match app.opt_json("cron") {
        Value::Object(o) => o,
        Value::Array(_) | Value::Null => Map::new(),
        _ => Map::new(),
    }
}

fn save(app: &App, mut cron: Map<String, Value>) {
    cron.remove("version");
    // Drop empty timestamps; keep keys sorted by time like WordPress does.
    let mut entries: Vec<(i64, Value)> = cron
        .into_iter()
        .filter_map(|(k, mut v)| {
            // Drop hooks with no events left, then timestamps with no hooks left.
            if let Some(o) = v.as_object_mut() {
                o.retain(|_, h| h.as_object().is_some_and(|h| !h.is_empty()));
            }
            Some((k.parse::<i64>().ok()?, v))
        })
        .filter(|(_, v)| v.as_object().is_some_and(|o| !o.is_empty()))
        .collect();
    entries.sort_by_key(|(t, _)| *t);
    let mut out = Map::new();
    for (t, v) in entries {
        out.insert(t.to_string(), v);
    }
    out.insert("version".into(), json!(2));
    app.update_option_json("cron", &Value::Object(out));
}

pub struct Event {
    pub timestamp: i64,
    pub hook: String,
    pub args: Value,
    pub schedule: Option<String>,
    pub interval: Option<i64>,
}

pub fn list(app: &App) -> Vec<Event> {
    let mut out = Vec::new();
    for (ts, hooks) in load(app) {
        let Ok(t) = ts.parse::<i64>() else { continue };
        for (hook, events) in hooks.as_object().into_iter().flatten() {
            for (_, e) in events.as_object().into_iter().flatten() {
                out.push(Event {
                    timestamp: t,
                    hook: hook.clone(),
                    args: e.get("args").cloned().filter(|a| a.is_array()).unwrap_or(json!([])),
                    schedule: e.get("schedule").and_then(|s| s.as_str()).map(String::from),
                    interval: e.get("interval").and_then(|i| i.as_i64().or_else(|| i.as_str().and_then(|s| s.parse().ok()))),
                });
            }
        }
    }
    out.sort_by_key(|e| e.timestamp);
    out
}

fn insert(cron: &mut Map<String, Value>, ts: i64, hook: &str, args: &Value, schedule: Option<&str>, interval: Option<i64>) {
    let slot = cron.entry(ts.to_string()).or_insert_with(|| json!({}));
    if !slot.is_object() {
        *slot = json!({});
    }
    let h = slot.as_object_mut().unwrap().entry(hook.to_string()).or_insert_with(|| json!({}));
    if !h.is_object() {
        *h = json!({});
    }
    let mut ev = json!({"schedule": schedule.map(Value::from).unwrap_or(Value::Bool(false)), "args": if args.is_array() { args.clone() } else { json!([]) }});
    if let Some(i) = interval {
        ev["interval"] = json!(i);
    }
    h.as_object_mut().unwrap().insert(key(args), ev);
}

/// wp_next_scheduled()
pub fn next_scheduled(app: &App, hook: &str, args: &Value) -> Option<i64> {
    let k = key(args);
    list(app).into_iter().find(|e| e.hook == hook && key(&e.args) == k).map(|e| e.timestamp)
}

/// wp_schedule_single_event(): refused when the same event is already due within 10 minutes.
pub fn schedule_single(app: &App, ts: i64, hook: &str, args: &Value) -> Result<(), String> {
    if hook.trim().is_empty() {
        return Err("A hook name is required.".into());
    }
    let _g = LOCK.lock();
    let k = key(args);
    if list(app).iter().any(|e| e.hook == hook && key(&e.args) == k && (e.timestamp - ts).abs() < 600) {
        return Err("This event is already scheduled.".into());
    }
    let mut cron = load(app);
    insert(&mut cron, ts, hook, args, None, None);
    save(app, cron);
    Ok(())
}

/// wp_schedule_event()
pub fn schedule_event(app: &App, ts: i64, recurrence: &str, hook: &str, args: &Value) -> Result<(), String> {
    if hook.trim().is_empty() {
        return Err("A hook name is required.".into());
    }
    let interval = schedules(app).get(recurrence).and_then(|s| s["interval"].as_i64()).ok_or_else(|| format!("Unknown recurrence “{recurrence}”."))?;
    let _g = LOCK.lock();
    let k = key(args);
    if list(app).iter().any(|e| e.hook == hook && key(&e.args) == k) {
        return Err("This event is already scheduled.".into());
    }
    let mut cron = load(app);
    insert(&mut cron, ts, hook, args, Some(recurrence), Some(interval));
    save(app, cron);
    Ok(())
}

/// wp_unschedule_event()
pub fn unschedule(app: &App, ts: i64, hook: &str, args: &Value) -> bool {
    let _g = LOCK.lock();
    let mut cron = load(app);
    let k = key(args);
    let removed = cron.get_mut(&ts.to_string()).and_then(|s| s.get_mut(hook)).and_then(|h| h.as_object_mut()).map(|h| h.remove(&k).is_some()).unwrap_or(false);
    if let Some(slot) = cron.get_mut(&ts.to_string()).and_then(|s| s.as_object_mut()) {
        if slot.get(hook).and_then(|h| h.as_object()).is_some_and(|h| h.is_empty()) {
            slot.remove(hook);
        }
    }
    if removed {
        save(app, cron);
    }
    removed
}

/// wp_clear_scheduled_hook(): every event of `hook` (with these args, or all when args is null).
pub fn clear_hook(app: &App, hook: &str, args: &Value) -> usize {
    let events: Vec<Event> = list(app).into_iter().filter(|e| e.hook == hook && (args.is_null() || key(&e.args) == key(args))).collect();
    let n = events.len();
    for e in events {
        unschedule(app, e.timestamp, &e.hook, &e.args);
    }
    n
}

/// Run every due event once. Recurring events are rescheduled before they run, like WordPress.
pub fn run_due(app: &App) -> usize {
    app.publish_due_posts();
    crate::mail::process_queue(app);
    let due: Vec<Event> = {
        let _g = match LOCK.try_lock() {
            Some(g) => g,
            None => return 0, // another run is in progress
        };
        // …or in another process (several FastCGI processes, a cron job, a worker).
        let Some(_file_lock) = crate::cgi::try_lock(&app.cfg.content_path().join("cache").join("cron.lock")) else { return 0 };
        let t = now();
        let mut cron = load(app);
        let due: Vec<Event> = list_from(&cron).into_iter().filter(|e| e.timestamp <= t).take(100).collect();
        for e in &due {
            let k = key(&e.args);
            if let Some(h) = cron.get_mut(&e.timestamp.to_string()).and_then(|s| s.get_mut(&e.hook)).and_then(|h| h.as_object_mut()) {
                h.remove(&k);
            }
            if let (Some(s), Some(i)) = (&e.schedule, e.interval.filter(|i| *i > 0)) {
                // Next run: the next slot after now (skip missed ones).
                let mut next = e.timestamp + i;
                if next <= t {
                    next = t + i - ((t - e.timestamp) % i);
                }
                insert(&mut cron, next, &e.hook, &e.args, Some(s), Some(i));
            }
        }
        if !due.is_empty() {
            save(app, cron);
        }
        due
    };
    for e in &due {
        let args: Vec<Value> = e.args.as_array().cloned().unwrap_or_default();
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hooks::do_action(app, &e.hook, &args))).is_ok();
        if !ok {
            app.log(&format!("cron: the event {} failed", e.hook));
        }
    }
    hooks::do_action(app, "wp_cron", &[]);
    app.update_option("rp_cron_last_run", &now().to_string());
    due.len()
}

fn list_from(cron: &Map<String, Value>) -> Vec<Event> {
    let mut out = Vec::new();
    for (ts, hooks) in cron {
        let Ok(t) = ts.parse::<i64>() else { continue };
        for (hook, events) in hooks.as_object().into_iter().flatten() {
            for (_, e) in events.as_object().into_iter().flatten() {
                out.push(Event {
                    timestamp: t,
                    hook: hook.clone(),
                    args: e.get("args").cloned().filter(|a| a.is_array()).unwrap_or(json!([])),
                    schedule: e.get("schedule").and_then(|s| s.as_str()).map(String::from),
                    interval: e.get("interval").and_then(|i| i.as_i64().or_else(|| i.as_str().and_then(|s| s.parse().ok()))),
                });
            }
        }
    }
    out.sort_by_key(|e| e.timestamp);
    out
}

/// The background runner started by `rp serve`.
pub fn start(app: crate::app::AppRef) {
    std::thread::Builder::new()
        .name("rp-cron".into())
        .spawn(move || {
            // Give the server a moment to listen, then let plugins finish booting.
            std::thread::sleep(std::time::Duration::from_secs(2));
            if app.is_installed() {
                crate::app::set_ctx(crate::app::RequestCtx::default());
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    hooks::do_action_plugins(&app, "plugins_loaded", &[]);
                    hooks::do_action_plugins(&app, "init", &[]);
                    hooks::do_action_plugins(&app, "wp_loaded", &[]);
                    run_due(&app);
                }));
            }
            loop {
            std::thread::sleep(std::time::Duration::from_secs(30));
            if !app.is_installed() {
                continue;
            }
            crate::app::set_ctx(crate::app::RequestCtx::default());
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_due(&app);
                app.plugins.check_memory(&app);
                crate::housekeeping::daily(&app);
                crate::update::background_check(&app);
                crate::server::fire_purged(&app);
            }));
            }
        })
        .ok();
}

/// “in 5 minutes”, “3 hours ago”.
pub fn relative(ts: i64) -> String {
    let d = ts - now();
    let a = d.abs();
    let s = if a < 60 {
        format!("{a} s")
    } else if a < 3600 {
        format!("{} min", a / 60)
    } else if a < 86400 {
        format!("{} h {} min", a / 3600, (a % 3600) / 60)
    } else {
        format!("{} days", a / 86400)
    };
    if d >= 0 { format!("in {s}") } else { format!("{s} overdue") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn args_key_matches_wordpress() {
        // md5(serialize(array())) in PHP.
        assert_eq!(super::key(&serde_json::json!([])), "40cd750bba9870f18aada2478b24840a");
    }
}
