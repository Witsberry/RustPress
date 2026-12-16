//! Scheduled events (wp-cron).
//!
//! Stored exactly like WordPress, in the `cron` option:
//! `{ "<timestamp>": { "<hook>": { "<md5 of serialized args>": {"schedule", "args", "interval"} } }, "version": 2 }`
//! so events already in an imported WordPress database show up and keep running.
//!
//! A background thread in `rp serve` runs due events every 30 seconds — no visitors needed, and
//! background job workers (queue.rs) run plugins' jobs as soon as they are due. Without
//! `rp serve` (CGI, shared hosting) a system cron job runs them: `rp cron run` every minute, or
//! a request to `/rp-cron` (also `/wp-cron.php`).
//!
//! Several processes or servers on one database never run the same event twice: a run takes a
//! lease in the database first (and a lock file per machine). A plugin callback that fails on a
//! one-off event is retried through the job queue with backoff; failures are listed under
//! Tools › Scheduled Tasks.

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

const LEASE: &str = "rp_cron_lease";
const FAILURES: &str = "rp_cron_failures";

/// A lease in the database: whoever updates it first runs the events (other processes and
/// servers on the same database see it taken). Timestamps are zero-padded so they compare as text.
fn take_lease(app: &App, seconds: i64) -> Option<String> {
    use crate::db::Val;
    let t = now();
    let mine = format!("{:012}", t + seconds);
    if app.db.query_i64("SELECT COUNT(*) FROM {options} WHERE option_name = ?", &[Val::Text(LEASE.into())]) == 0 {
        let _ = app.db.execute("INSERT INTO {options} (option_name, option_value, autoload) VALUES (?, '000000000000', 'no')", &[Val::Text(LEASE.into())]);
    }
    let won = app
        .db
        .execute("UPDATE {options} SET option_value = ? WHERE option_name = ? AND option_value < ?", &[Val::Text(mine.clone()), Val::Text(LEASE.into()), Val::Text(format!("{t:012}"))])
        .unwrap_or(0)
        == 1;
    won.then_some(mine)
}

fn release_lease(app: &App, mine: &str) {
    use crate::db::Val;
    let _ =
        app.db.execute("UPDATE {options} SET option_value = ? WHERE option_name = ? AND option_value = ?", &[Val::Text(format!("{:012}", now() - 1)), Val::Text(LEASE.into()), Val::Text(mine.into())]);
}

/// Note a failed event (shown under Tools › Scheduled Tasks; the last 50).
fn note_failure(app: &App, hook: &str, plugin: &str, error: &str, retried: bool) {
    let mut f = app.opt_json(FAILURES).as_array().cloned().unwrap_or_default();
    f.insert(0, json!({"at": now(), "hook": hook, "plugin": plugin, "error": error.chars().take(500).collect::<String>(), "retried": retried}));
    f.truncate(50);
    app.update_option_json(FAILURES, &json!(f));
}

/// Recent event failures, newest first.
pub fn failures(app: &App) -> Vec<Value> {
    app.opt_json(FAILURES).as_array().cloned().unwrap_or_default()
}

pub fn clear_failures(app: &App) {
    app.delete_option(FAILURES);
}

/// Run every due event once. Recurring events are rescheduled before they run, like WordPress.
pub fn run_due(app: &App) -> usize {
    if app.read_only() {
        return 0; // read-only mode: no background work (it all writes)
    }
    app.publish_due_posts();
    crate::mail::process_queue(app);
    let _g = match LOCK.try_lock() {
        Some(g) => g,
        None => return 0, // another run is in progress
    };
    // …or in another process on this machine (FastCGI processes, a cron job)…
    let Some(_file_lock) = crate::cgi::try_lock(&app.cfg.content_path().join("cache").join("cron.lock")) else { return 0 };
    // …or on another server using the same database.
    let Some(lease) = take_lease(app, 300) else { return 0 };
    let due: Vec<Event> = {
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
    let started = std::time::Instant::now();
    let mut ran = 0;
    for e in &due {
        ran += 1;
        let args: Vec<Value> = e.args.as_array().cloned().unwrap_or_default();
        // Each event runs as nobody, whatever the one before it or the request (/rp-cron) set.
        let _nobody = crate::app::swap_ctx(crate::app::RequestCtx::default());
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hooks::do_action_reporting(app, &e.hook, &args))) {
            Ok(failed) => {
                for (plugin, error) in failed {
                    // A one-off event would be lost: the plugin's part runs again as a job (with
                    // backoff). A recurring one simply runs at its next time.
                    let retried = e.schedule.is_none()
                        && crate::queue::push(
                            app,
                            crate::queue::NewJob {
                                source: plugin.clone(),
                                hook: e.hook.clone(),
                                args: args.clone(),
                                delay: crate::queue::backoff_for(&[], 1),
                                attempts: 3,
                                unique: format!("cron:{}:{}", e.hook, key(&e.args)),
                                ..Default::default()
                            },
                        )
                        .is_ok();
                    note_failure(app, &e.hook, &plugin, &error, retried);
                }
            }
            Err(_) => {
                app.log(&format!("cron: the event {} crashed", e.hook));
                note_failure(app, &e.hook, "", "crashed", false);
            }
        }
        // Keep the lease while a long batch runs.
        if started.elapsed() > std::time::Duration::from_secs(240) {
            break;
        }
    }
    // Stopped early: one-off events that didn't get their turn go back on the schedule (recurring
    // ones already have their next run).
    let left: Vec<&Event> = due[ran..].iter().filter(|e| e.schedule.is_none()).collect();
    if !left.is_empty() {
        let mut cron = load(app);
        for e in left {
            insert(&mut cron, e.timestamp, &e.hook, &e.args, None, None);
        }
        save(app, cron);
    }
    hooks::do_action(app, "wp_cron", &[]);
    app.update_option("rp_cron_last_run", &now().to_string());
    release_lease(app, &lease);
    due.len()
}

/// `/rp-cron` from outside: at most once every 10 seconds per process, so a burst of requests
/// (a misconfigured monitor, an attack) can't make the site run its schedule over and over.
pub fn run_due_throttled(app: &App) -> Option<usize> {
    static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let t = now();
    let last = LAST.load(std::sync::atomic::Ordering::Relaxed);
    if t - last < 10 || LAST.compare_exchange(last, t, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::Relaxed).is_err() {
        return None;
    }
    let n = run_due(app);
    crate::queue::work(app);
    Some(n)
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
            if app.cfg.background_cron {
                crate::queue::start(app.clone());
            }
            loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                if !app.is_installed() {
                    continue;
                }
                crate::app::set_ctx(crate::app::RequestCtx::default());
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // Off when a system cron job runs `rp cron run` instead (background_cron = false).
                    if app.cfg.background_cron {
                        run_due(&app);
                    }
                    crate::queue::prune(&app);
                    // A large site's search index, a few seconds at a time (short locks).
                    app.db.build_search_index(std::time::Duration::from_secs(10));
                    app.plugins.check_memory(&app);
                    crate::housekeeping::daily(&app);
                    crate::update::background_check(&app);
                    crate::directory::background_check(&app);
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
    if d >= 0 {
        format!("in {s}")
    } else {
        format!("{s} overdue")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn args_key_matches_wordpress() {
        // md5(serialize(array())) in PHP.
        assert_eq!(super::key(&serde_json::json!([])), "40cd750bba9870f18aada2478b24840a");
    }

    /// A due event that signs someone in (a scheduled AI task runs as its owner) doesn't hand
    /// that user to the next event, and the caller (/rp-cron's request) keeps its own.
    #[test]
    fn each_event_runs_as_nobody() {
        use serde_json::{json, Value};
        let app = crate::testsite::site("cron-ctx");
        let seen = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
        app.hooks.add_native("zz_cron_a", 10, "test", |_, _| {
            crate::app::set_current_user(7);
            Value::Null
        });
        let s = seen.clone();
        app.hooks.add_native("zz_cron_b", 10, "test", move |_, _| {
            s.lock().push(crate::app::current_user_id());
            Value::Null
        });
        let past = super::now() - 60;
        super::schedule_single(&app, past, "zz_cron_a", &json!([])).unwrap();
        super::schedule_single(&app, past + 1, "zz_cron_b", &json!([])).unwrap();
        crate::app::set_current_user(3);
        super::run_due(&app);
        assert_eq!(*seen.lock(), vec![0]);
        assert_eq!(crate::app::current_user_id(), 3);
        crate::app::set_current_user(0);
    }
}
