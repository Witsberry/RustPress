//! Background jobs: work a plugin hands off to run later, with retries.
//!
//! A job is a hook of the plugin that queued it, with arguments (`queue_push`). Workers in
//! `rp serve` (and `rp cron run`) take jobs that are due, oldest first, and call the hook:
//!
//! * **Retries with backoff.** A job that fails (the plugin returns an error, throws, times out
//!   or isn't running) runs again after its backoff (default 30 s, 2 min, 10 min, with jitter so
//!   jobs that failed together don't retry together) until `attempts` is used up; then it is
//!   kept as failed with the error, for the owner to retry or delete (Tools › Scheduled Tasks),
//!   and `rp_job_failed` fires.
//! * **No stampedes.** A few workers per site (`queue_workers`, default 2), at most 50 jobs per
//!   pass, and a circuit breaker: after 5 failures in a row the plugin's hook rests instead of
//!   hammering a service that is down, then tries again. Rests grow with each trip (1 minute,
//!   5, 30, then an hour) and start over after an hour without failures. Each trip leaves a
//!   notice on the Plugins screen. Jobs only: hooks run for visitors are never put to rest (a
//!   visitor could make a plugin fail on purpose to switch its checks off for everyone).
//! * **Safe with many processes and servers.** A job is claimed with one conditional UPDATE in
//!   the database, so it runs once even with several servers on one database. A worker that
//!   dies mid-job leaves it claimed; it is released once its timeout has passed.
//! * **Unique jobs.** `unique` keeps one pending job per key (a "rebuild the index" that is
//!   requested many times runs once).

use crate::app::App;
use crate::db::Val;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

pub const DEFAULT_BACKOFF: &[i64] = &[30, 120, 600];
const MAX_PENDING_PER_PLUGIN: i64 = 10_000;
/// Arguments of one plugin's waiting jobs, together.
const MAX_PENDING_BYTES: i64 = 32 << 20;
const PER_PASS: usize = 50;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// What `queue_push` takes.
#[derive(Default, Debug, Clone)]
pub struct NewJob {
    pub source: String,
    pub hook: String,
    pub args: Vec<Value>,
    pub queue: String,
    pub delay: i64,
    pub attempts: i64,
    pub backoff: Vec<i64>,
    pub timeout: i64,
    pub unique: String,
}

fn valid_name(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':'))
}

/// Queue a job; returns its id (an existing one for a `unique` key already waiting).
pub fn push(app: &App, j: NewJob) -> Result<i64, String> {
    if app.read_only() {
        return Err(crate::db::READ_ONLY_ERROR.into());
    }
    if !valid_name(&j.hook, 120) {
        return Err("Give the job a hook name (letters, digits, _ - . / :).".into());
    }
    let queue = if j.queue.is_empty() { "default".to_string() } else { j.queue.clone() };
    if !valid_name(&queue, 40) {
        return Err("A queue name is letters, digits, _ - . / : (at most 40).".into());
    }
    let args = serde_json::to_string(&j.args).unwrap_or_else(|_| "[]".into());
    // The core's own jobs (queued mail: an HTML message, encrypted) may be larger.
    let max = if j.source == crate::wpmigrate::finish::JOB_SOURCE { 4 << 20 } else { 64 * 1024 };
    if args.len() > max {
        return Err("Job arguments are limited to 64 KB: store the data (a table, an option) and pass its id.".into());
    }
    let unique: String = j.unique.chars().take(190).collect();
    if !unique.is_empty() {
        let existing =
            app.db.query_i64("SELECT id FROM {job_queue} WHERE source = ? AND unique_key = ? AND status IN ('pending', 'running') LIMIT 1", &[Val::Text(j.source.clone()), Val::Text(unique.clone())]);
        if existing > 0 {
            return Ok(existing);
        }
    }
    let row = app.db.rows("SELECT COUNT(*), COALESCE(SUM(LENGTH(args)), 0) FROM {job_queue} WHERE source = ? AND status = 'pending'", &[Val::Text(j.source.clone())]).into_iter().next();
    let (waiting, bytes) = row.map(|r| (r.i64(0), r.i64(1))).unwrap_or((0, 0));
    if waiting >= MAX_PENDING_PER_PLUGIN {
        return Err(format!("{} already has {waiting} jobs waiting; let them run (or delete them) before queuing more.", j.source));
    }
    if bytes + args.len() as i64 > MAX_PENDING_BYTES {
        return Err(format!("{}'s waiting jobs already hold {} of arguments; store data elsewhere and pass ids.", j.source, crate::util::size_format(bytes as u64)));
    }
    let source = j.source.clone();
    let backoff: Vec<i64> = if j.backoff.is_empty() { DEFAULT_BACKOFF.to_vec() } else { j.backoff.iter().map(|b| (*b).clamp(1, 86_400)).take(20).collect() };
    let t = now();
    let delay = j.delay.clamp(0, 365 * 86_400);
    let id = app.db.insert(
        "INSERT INTO {job_queue} (queue, source, hook, args, unique_key, status, attempts, max_attempts, backoff, timeout, available_at, reserved_at, reserved_by, created_at, finished_at, error) VALUES (?, ?, ?, ?, ?, 'pending', 0, ?, ?, ?, ?, 0, '', ?, 0, '')",
        &[
            Val::Text(queue),
            Val::Text(j.source.clone()),
            Val::Text(j.hook),
            Val::Text(args),
            Val::Text(unique.clone()),
            Val::Int(j.attempts.clamp(1, 25)),
            Val::Text(json!(backoff).to_string()),
            Val::Int(if j.timeout > 0 { j.timeout.clamp(5, 3600) } else { 120 }),
            Val::Int(t + delay),
            Val::Int(t),
        ],
    )?;
    // Two pushes with the same key at the same moment: the older job stays, this one goes.
    if !unique.is_empty() {
        let first = app.db.query_i64("SELECT MIN(id) FROM {job_queue} WHERE source = ? AND unique_key = ? AND status IN ('pending', 'running')", &[Val::Text(source.clone()), Val::Text(unique)]);
        if first > 0 && first != id {
            let _ = app.db.execute("DELETE FROM {job_queue} WHERE id = ?", &[Val::Int(id)]);
            return Ok(first);
        }
    }
    if delay == 0 {
        wake();
    }
    Ok(id)
}

/// Cancel a plugin's waiting job by id or unique key; returns how many.
pub fn cancel(app: &App, source: &str, id: i64, unique: &str) -> u64 {
    if id > 0 {
        return app.db.execute("DELETE FROM {job_queue} WHERE id = ? AND source = ? AND status = 'pending'", &[Val::Int(id), Val::Text(source.into())]).unwrap_or(0);
    }
    if !unique.is_empty() {
        return app.db.execute("DELETE FROM {job_queue} WHERE unique_key = ? AND source = ? AND status = 'pending'", &[Val::Text(unique.into()), Val::Text(source.into())]).unwrap_or(0);
    }
    0
}

// ------------------------------------------------------------------ circuit breaker

/// Failures in a row that trip the breaker.
const TRIP_AFTER: u32 = 5;
/// How long a tripped hook rests, by how many times it tripped since it last went an hour
/// without failing: 1 minute, 5, 30, then an hour each time.
const RESTS: [i64; 4] = [60, 300, 1800, 3600];
/// An hour without a failure forgets earlier trips (the next rest is 1 minute again).
const FORGET_AFTER: i64 = 3600;

/// In memory only: a few integers per (plugin, hook), O(1) per job. Only a trip is written to
/// the database (a notice for the Plugins screen, `plugins::health::record_trip`).
struct Breaker {
    failures: u32,
    trips: u32,
    open_until: i64,
    last_failure: i64,
}

static BREAKERS: LazyLock<Mutex<HashMap<String, Breaker>>> = LazyLock::new(Default::default);

fn breaker_key(source: &str, hook: &str) -> String {
    format!("{source}\u{1}{hook}")
}

fn resting(source: &str, hook: &str) -> bool {
    resting_at(source, hook, now())
}

fn resting_at(source: &str, hook: &str, t: i64) -> bool {
    BREAKERS.lock().get(&breaker_key(source, hook)).is_some_and(|b| b.open_until > t)
}

/// A trip of the breaker: the hook rests until `until`; `trips` counts them (1 = first).
#[derive(Debug, PartialEq)]
struct Trip {
    until: i64,
    trips: u32,
}

/// Record a result at time `t`; returns the trip if this failure tripped the breaker.
fn note_at(source: &str, hook: &str, ok: bool, t: i64) -> Option<Trip> {
    let mut m = BREAKERS.lock();
    if m.len() > 5_000 {
        m.retain(|_, b| b.open_until > t || b.failures > 0 || t - b.last_failure.max(b.open_until) < FORGET_AFTER);
    }
    let b = m.entry(breaker_key(source, hook)).or_insert(Breaker { failures: 0, trips: 0, open_until: 0, last_failure: 0 });
    if ok {
        // A success ends the run of failures; earlier trips are forgotten only after a quiet hour,
        // so a hook that fails, recovers briefly and fails again rests longer each time.
        b.failures = 0;
        return None;
    }
    // Resting isn't "going without failures" (nothing ran): the quiet hour starts after the rest.
    if b.last_failure > 0 && t - b.last_failure.max(b.open_until) >= FORGET_AFTER {
        b.trips = 0;
    }
    b.last_failure = t;
    b.failures += 1;
    if b.failures < TRIP_AFTER {
        return None;
    }
    b.failures = 0;
    b.trips = b.trips.saturating_add(1).min(100);
    b.open_until = t + RESTS[(b.trips as usize - 1).min(RESTS.len() - 1)];
    Some(Trip { until: b.open_until, trips: b.trips })
}

/// Hooks resting after repeated failures: (plugin, hook, until).
pub fn resting_list() -> Vec<(String, String, i64)> {
    let t = now();
    BREAKERS
        .lock()
        .iter()
        .filter(|(_, b)| b.open_until > t)
        .map(|(k, b)| {
            let (s, h) = k.split_once('\u{1}').unwrap_or((k, ""));
            (s.to_string(), h.to_string(), b.open_until)
        })
        .collect()
}

// ------------------------------------------------------------------ workers

static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// Wakes idle workers when a job is queued (they also look every few seconds, for jobs that
/// become due and for jobs queued by other processes).
static WAKE: LazyLock<(std::sync::Mutex<bool>, std::sync::Condvar)> = LazyLock::new(|| (std::sync::Mutex::new(false), std::sync::Condvar::new()));

fn wake() {
    let (m, c) = &*WAKE;
    if let Ok(mut w) = m.lock() {
        *w = true;
        c.notify_all();
    }
}

/// The workers of `rp serve`: `queue_workers` threads taking due jobs.
pub fn start(app: crate::app::AppRef) {
    if app.read_only() {
        return; // read-only mode: no background work (it all writes)
    }
    for i in 0..app.cfg.queue_workers.clamp(1, 16) {
        let app = app.clone();
        let _ = std::thread::Builder::new().name(format!("rp-queue-{i}")).spawn(move || loop {
            if app.is_installed() {
                let n = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&app))).unwrap_or(0);
                if n > 0 {
                    continue;
                }
            }
            let (m, c) = &*WAKE;
            if let Ok(g) = m.lock() {
                let (mut g, _) = c.wait_timeout_while(g, std::time::Duration::from_secs(5), |w| !*w).unwrap_or_else(|e| e.into_inner());
                *g = false;
            }
        });
    }
}

/// Wait before attempt `n` (1-based) is retried: the job's own backoff (the last step repeats),
/// plus up to 20% jitter.
pub fn backoff_for(steps: &[i64], attempt: i64) -> i64 {
    let steps = if steps.is_empty() { DEFAULT_BACKOFF } else { steps };
    let base = steps[((attempt.max(1) - 1) as usize).min(steps.len() - 1)];
    let jitter = (rand::random::<u64>() % ((base as u64 / 5).max(1) + 1)) as i64;
    base + jitter
}

/// Jobs claimed but never finished (the worker or server stopped): back to waiting.
/// A job counts as stuck only once neither its own timeout nor the plugin call limit could still
/// be running it. One that used up its attempts this way (it crashes the worker) fails.
fn release_stuck(app: &App) {
    let limit = app.cfg.plugin_timeout_secs as i64;
    let stuck = "status = 'running' AND reserved_at > 0 AND reserved_at + (CASE WHEN timeout > ? THEN timeout ELSE ? END) + 60 < ?";
    let p = |extra: Val| -> Vec<Val> { vec![extra, Val::Int(limit), Val::Int(limit), Val::Int(now())] };
    let _ = app.db.execute(
        &format!("UPDATE {{job_queue}} SET status = 'failed', finished_at = ?, error = 'The worker stopped before the job finished, on every attempt.' WHERE attempts >= max_attempts AND {stuck}"),
        &p(Val::Int(now())),
    );
    let _ = app.db.execute(&format!("UPDATE {{job_queue}} SET status = 'pending', reserved_at = 0, reserved_by = '', available_at = ?, error = 'The worker stopped before the job finished.' WHERE attempts < max_attempts AND {stuck}"), &p(Val::Int(now() + 60)));
}

/// Run due jobs: at most `queue_workers` workers at once in this process, each taking jobs
/// one at a time until there are none or the pass is used up. Returns jobs run.
pub fn work(app: &App) -> usize {
    if app.read_only() {
        return 0; // read-only mode: no background work (it all writes)
    }
    // The resident workers, plus one for `rp cron run` or /rp-cron.
    let workers = app.cfg.queue_workers.clamp(1, 16) + 1;
    if RUNNING.fetch_add(1, Ordering::SeqCst) >= workers {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
        return 0;
    }
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            RUNNING.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let _done = Done;
    release_stuck(app);
    let me = format!("{}:{}", std::process::id(), crate::util::random_token(6));
    let started = std::time::Instant::now();
    let mut ran = 0;
    while ran < PER_PASS && started.elapsed() < std::time::Duration::from_secs(50) {
        let Some(job) = claim(app, &me) else { break };
        run_one(app, &job, &me);
        ran += 1;
    }
    ran
}

struct Job {
    id: i64,
    source: String,
    hook: String,
    args: Vec<Value>,
    attempts: i64,
    max_attempts: i64,
    backoff: Vec<i64>,
}

/// Take a due job. Plugins take turns (one plugin's backlog can't hold up the others), and within
/// a plugin the oldest due job goes first.
fn claim(app: &App, me: &str) -> Option<Job> {
    static TURN: AtomicUsize = AtomicUsize::new(0);
    let t = now();
    let sources: Vec<String> = app
        .db
        .rows("SELECT source FROM {job_queue} WHERE status = 'pending' AND available_at <= ? GROUP BY source ORDER BY MIN(available_at) LIMIT 100", &[Val::Int(t)])
        .into_iter()
        .map(|r| r.str(0))
        .collect();
    if sources.is_empty() {
        return None;
    }
    let start = TURN.fetch_add(1, Ordering::Relaxed) % sources.len();
    let mut rows = Vec::new();
    for source in sources[start..].iter().chain(sources[..start].iter()) {
        rows.extend(app.db.rows(
            "SELECT id, source, hook FROM {job_queue} WHERE status = 'pending' AND available_at <= ? AND source = ? ORDER BY available_at, id LIMIT 10",
            &[Val::Int(t), Val::Text(source.clone())],
        ));
        if rows.len() >= 10 {
            break;
        }
    }
    for r in rows {
        let (id, source, hook) = (r.i64(0), r.str(1), r.str(2));
        if resting(&source, &hook) {
            continue;
        }
        // Only one worker (in any process, on any server) wins this.
        let won = app
            .db
            .execute(
                "UPDATE {job_queue} SET status = 'running', reserved_at = ?, reserved_by = ?, attempts = attempts + 1 WHERE id = ? AND status = 'pending'",
                &[Val::Int(t), Val::Text(me.into()), Val::Int(id)],
            )
            .unwrap_or(0)
            == 1;
        if !won {
            continue;
        }
        let row = app.db.rows("SELECT args, attempts, max_attempts, backoff FROM {job_queue} WHERE id = ?", &[Val::Int(id)]).into_iter().next()?;
        return Some(Job {
            id,
            source,
            hook,
            args: serde_json::from_str(&row.str(0)).unwrap_or_default(),
            attempts: row.i64(1),
            max_attempts: row.i64(2),
            backoff: serde_json::from_str(&row.str(3)).unwrap_or_default(),
        });
    }
    None
}

fn run_one(app: &App, job: &Job, me: &str) {
    let _caller = AsNobody::begin();
    run_job(app, job, me);
}

/// A job runs as nobody, outside any request. When it runs inline (no shared app: CLI, tests),
/// the caller's user, cookies, session, visitor, form and page are set aside and come back
/// afterwards, even on panic: neither side sees the other's.
struct AsNobody {
    _ctx: crate::app::CtxGuard,
    _visit: crate::visitor::Suspended,
    cookies: HashMap<String, String>,
    token: String,
    scope: Option<(String, String)>,
    submitted: Option<Value>,
    query: Value,
}

impl AsNobody {
    fn begin() -> Self {
        AsNobody {
            _ctx: crate::app::swap_ctx(crate::app::RequestCtx::default()),
            _visit: crate::visitor::suspend(),
            cookies: crate::app::REQUEST_COOKIES.with(|c| std::mem::take(&mut *c.borrow_mut())),
            token: crate::app::SESSION_TOKEN.with(|t| std::mem::take(&mut *t.borrow_mut())),
            scope: crate::plugins::scope::swap_request(None),
            submitted: crate::fields::take_submitted(),
            query: {
                let q = crate::frontend::current_query();
                crate::frontend::set_query(Value::Null);
                q
            },
        }
    }
}

impl Drop for AsNobody {
    fn drop(&mut self) {
        crate::app::REQUEST_COOKIES.with(|c| *c.borrow_mut() = std::mem::take(&mut self.cookies));
        crate::app::SESSION_TOKEN.with(|t| *t.borrow_mut() = std::mem::take(&mut self.token));
        crate::plugins::scope::swap_request(self.scope.take());
        crate::fields::set_submitted(self.submitted.take());
        crate::frontend::set_query(std::mem::take(&mut self.query));
    }
}

fn run_job(app: &App, job: &Job, me: &str) {
    // The core's own jobs (no plugin slug contains ':').
    let result = if job.source == crate::wpmigrate::finish::JOB_SOURCE {
        match job.hook.as_str() {
            crate::wpmigrate::finish::JOB_HOOK => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::wpmigrate::finish::run(app))).unwrap_or_else(|_| {
                // Not left "running" for ever: the panel offers to resume.
                crate::wpmigrate::finish::crashed(app);
                Err("The job crashed.".into())
            }),
            crate::mail::JOB_HOOK => crate::mail::run_job(app, &job.args),
            crate::publish::JOB_HOOK => crate::publish::run_job(app),
            crate::webp::JOB_HOOK => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::webp::run_job(app))).unwrap_or_else(|_| Err("The job crashed.".into())),
            other => Err(format!("Unknown core job {other}.")),
        }
    } else if !app.plugins.is_active(&job.source) {
        Err(format!("The plugin {} isn't active.", job.source))
    } else {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.plugins.call_hook(app, &job.source, crate::hooks::HookKind::Action, &job.hook, &job.args))) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("The job crashed.".into()),
        }
    };
    let t = now();
    if let Some(trip) = note_at(&job.source, &job.hook, result.is_ok(), t) {
        let until = trip.until;
        let error = result.as_ref().err().map(String::as_str).unwrap_or("");
        crate::logs::warning(
            &format!("plugin:{}", job.source),
            &format!("job {} failed {TRIP_AFTER} times in a row; resting {} before trying again", job.hook, crate::cron::relative(until).trim_start_matches("in ")),
        );
        // The owner sees it on the Plugins screen (one write per trip, never per job).
        crate::plugins::health::record_trip(app, &job.source, &job.hook, error, until, trip.trips);
        // The hook rests: its waiting jobs step aside instead of filling every worker's view.
        let _ = app.db.execute(
            "UPDATE {job_queue} SET available_at = ? WHERE source = ? AND hook = ? AND status = 'pending' AND available_at < ?",
            &[Val::Int(until), Val::Text(job.source.clone()), Val::Text(job.hook.clone()), Val::Int(until)],
        );
    }
    // Only while this worker still holds the job (one presumed stopped may have lost it).
    let mine = [Val::Int(job.id), Val::Text(me.to_string())];
    match result {
        Ok(()) => {
            let _ = app.db.execute(
                "UPDATE {job_queue} SET status = 'done', finished_at = ?, error = '' WHERE id = ? AND reserved_by = ? AND status = 'running'",
                &[Val::Int(t), mine[0].clone(), mine[1].clone()],
            );
        }
        Err(e) => {
            let e: String = e.chars().take(2000).collect();
            if job.attempts < job.max_attempts {
                let at = t + backoff_for(&job.backoff, job.attempts);
                let _ = app.db.execute(
                    "UPDATE {job_queue} SET status = 'pending', reserved_at = 0, reserved_by = '', available_at = ?, error = ? WHERE id = ? AND reserved_by = ? AND status = 'running'",
                    &[Val::Int(at), Val::Text(e), mine[0].clone(), mine[1].clone()],
                );
            } else {
                if app
                    .db
                    .execute(
                        "UPDATE {job_queue} SET status = 'failed', finished_at = ?, error = ? WHERE id = ? AND reserved_by = ? AND status = 'running'",
                        &[Val::Int(t), Val::Text(e.clone()), mine[0].clone(), mine[1].clone()],
                    )
                    .unwrap_or(0)
                    == 0
                {
                    return;
                }
                crate::logs::error(&format!("plugin:{}", job.source), &format!("job {} (#{}) failed after {} attempts: {e}", job.hook, job.id, job.attempts));
                crate::hooks::do_action(app, "rp_job_failed", &[json!({"id": job.id, "plugin": job.source, "hook": job.hook, "args": job.args, "attempts": job.attempts, "error": e})]);
                crate::notify::push_admins(
                    app,
                    "error",
                    &format!("A background job of {} failed", job.source),
                    &format!("{} failed after {} attempts: {}", job.hook, job.attempts, e.chars().take(200).collect::<String>()),
                    &app.admin_url("cron.php"),
                    &format!("job-failed-{}", job.source),
                );
            }
        }
    }
}

/// Finished jobs are kept a day (failed ones a month) for the screen, then removed.
pub fn prune(app: &App) {
    if app.read_only() {
        return; // read-only mode: no background work (it all writes)
    }
    let t = now();
    let _ = app.db.execute("DELETE FROM {job_queue} WHERE (status = 'done' AND finished_at < ?) OR (status = 'failed' AND finished_at < ?)", &[Val::Int(t - 86_400), Val::Int(t - 30 * 86_400)]);
}

/// Counts by status, for the screen and `rp cron list`.
pub fn stats(app: &App) -> Value {
    let mut out = json!({"pending": 0, "running": 0, "failed": 0, "done": 0, "due": 0});
    for r in app.db.rows("SELECT status, COUNT(*) FROM {job_queue} GROUP BY status", &[]) {
        out[r.str(0)] = json!(r.i64(1));
    }
    out["due"] = json!(app.db.query_i64("SELECT COUNT(*) FROM {job_queue} WHERE status = 'pending' AND available_at <= ?", &[Val::Int(now())]));
    out
}

/// Jobs for the screen: failed ones (newest first), or what's waiting.
pub fn list(app: &App, status: &str, limit: i64) -> Vec<Value> {
    let order = if status == "pending" { "available_at, id" } else { "finished_at DESC, id DESC" };
    app.db
        .rows(&format!("SELECT id, queue, source, hook, args, attempts, max_attempts, available_at, finished_at, error, created_at FROM {{job_queue}} WHERE status = ? ORDER BY {order} LIMIT ?"), &[Val::Text(status.into()), Val::Int(limit.clamp(1, 500))])
        .into_iter()
        .map(|r| json!({"id": r.i64(0), "queue": r.str(1), "plugin": r.str(2), "hook": r.str(3), "args": r.str(4), "attempts": r.i64(5), "max_attempts": r.i64(6), "available_at": r.i64(7), "finished_at": r.i64(8), "error": r.str(9), "created_at": r.i64(10)}))
        .collect()
}

/// Run a failed job again (fresh attempts), or all of them.
pub fn retry(app: &App, id: Option<i64>) -> u64 {
    let t = Val::Int(now());
    match id {
        Some(id) => app.db.execute("UPDATE {job_queue} SET status = 'pending', attempts = 0, available_at = ?, finished_at = 0 WHERE id = ? AND status = 'failed'", &[t, Val::Int(id)]).unwrap_or(0),
        None => app.db.execute("UPDATE {job_queue} SET status = 'pending', attempts = 0, available_at = ?, finished_at = 0 WHERE status = 'failed'", &[t]).unwrap_or(0),
    }
}

/// Delete a failed or waiting job.
pub fn delete(app: &App, id: i64) -> u64 {
    app.db.execute("DELETE FROM {job_queue} WHERE id = ? AND status IN ('failed', 'pending')", &[Val::Int(id)]).unwrap_or(0)
}

/// The host operations: `queue_push`, `queue_cancel`.
pub fn plugin_op(app: &App, slug: &str, op: &Value) -> Value {
    // Sources with ':' are the core's own (rp:core); no plugin may pose as one.
    if slug.is_empty() || slug.contains(':') {
        return json!({"error": "Not a plugin slug."});
    }
    match op["op"].as_str().unwrap_or("") {
        "queue_push" => {
            let nums = |k: &str| op[k].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
            let j = NewJob {
                source: slug.to_string(),
                hook: op["hook"].as_str().unwrap_or("").to_string(),
                args: op["args"].as_array().cloned().unwrap_or_default(),
                queue: op["queue"].as_str().unwrap_or("").to_string(),
                delay: op["delay"].as_i64().unwrap_or(0),
                attempts: op["attempts"].as_i64().unwrap_or(3),
                backoff: nums("backoff"),
                timeout: op["timeout"].as_i64().unwrap_or(0),
                unique: op["unique"].as_str().unwrap_or("").to_string(),
            };
            match push(app, j) {
                Ok(id) => json!({"id": id}),
                Err(e) => json!({"error": e}),
            }
        }
        "queue_cancel" => json!({"cancelled": cancel(app, slug, op["id"].as_i64().unwrap_or(0), op["unique"].as_str().unwrap_or(""))}),
        _ => json!({"error": "unknown queue operation"}),
    }
}

/// Start a worker now so a queued core job (mail, a publish) runs at once (the resident workers
/// and cron also run it).
pub fn kick(app: &App) {
    // A process that ends with the request (CGI): a worker thread would be cut off mid-send and
    // the message sent again after the timeout. The detached tick after this response sends it.
    if crate::cgi::is_cgi() {
        crate::cgi::wake_soon(app);
        return;
    }
    match crate::ai::app_ref() {
        Some(a) => {
            std::thread::spawn(move || {
                work(&a);
            });
        }
        None => {
            work(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A job run inline sees nothing of the request that queued it, and the request gets all of
    /// it back afterwards (even when the job panics).
    #[test]
    fn inline_job_runs_as_nobody_and_the_caller_keeps_its_request() {
        let set = || {
            crate::app::set_current_user(5);
            crate::app::REQUEST_COOKIES.with(|c| c.borrow_mut().insert("zz".into(), "1".into()));
            crate::app::SESSION_TOKEN.with(|t| *t.borrow_mut() = "tok".into());
            crate::plugins::scope::swap_request(Some(("front".into(), "/shop/".into())));
            crate::fields::set_submitted(Some(json!({"a": 1})));
            crate::frontend::set_query(json!({"is": "page"}));
        };
        let state = || {
            let scope = crate::plugins::scope::swap_request(None);
            crate::plugins::scope::swap_request(scope.clone());
            (
                crate::app::current_user_id(),
                crate::app::REQUEST_COOKIES.with(|c| c.borrow().len()),
                crate::app::SESSION_TOKEN.with(|t| t.borrow().clone()),
                scope.is_some(),
                crate::fields::submitted(),
                crate::frontend::current_query(),
            )
        };
        set();
        let before = state();
        {
            let _g = AsNobody::begin();
            assert_eq!(state(), (0, 0, String::new(), false, Value::Null, Value::Null));
            crate::app::set_current_user(9);
        }
        assert_eq!(state(), before);
        let r = std::panic::catch_unwind(|| {
            let _g = AsNobody::begin();
            panic!("job crashed");
        });
        assert!(r.is_err());
        assert_eq!(state(), before);
        crate::app::set_ctx(crate::app::RequestCtx::default());
        crate::app::REQUEST_COOKIES.with(|c| c.borrow_mut().clear());
        crate::app::SESSION_TOKEN.with(|t| t.borrow_mut().clear());
        crate::plugins::scope::swap_request(None);
        crate::fields::set_submitted(None);
        crate::frontend::set_query(Value::Null);
    }
    #[test]
    fn backoff_grows_and_repeats() {
        for _ in 0..50 {
            let a = backoff_for(&[30, 120], 1);
            assert!((30..=36).contains(&a), "{a}");
            let c = backoff_for(&[30, 120], 5);
            assert!((120..=144).contains(&c), "{c}");
        }
        assert!(backoff_for(&[], 1) >= 30);
        assert!(valid_name("shop_sync/orders", 120) && !valid_name("x y", 120) && !valid_name("", 10));
    }
    #[test]
    fn breaker_rests_after_five_failures() {
        let t = now();
        for _ in 0..4 {
            assert_eq!(note_at("p", "h", false, t), None);
        }
        assert!(!resting_at("p", "h", t));
        assert_eq!(note_at("p", "h", false, t), Some(Trip { until: t + 60, trips: 1 }));
        assert!(resting_at("p", "h", t));
        note_at("p", "h", true, t);
        assert!(resting_at("p", "h", t), "a success elsewhere doesn't reopen early, the rest runs out");
    }

    /// Trips escalate (1 min, 5, 30, then an hour, capped), a success between them doesn't reset
    /// that, and an hour without failures (after the rest) does.
    #[test]
    fn breaker_rests_escalate_and_reset_after_a_quiet_hour() {
        let (s, h) = ("esc-plugin", "esc_hook");
        let mut t = 1_000_000;
        let trip = |t: i64| {
            for _ in 0..TRIP_AFTER - 1 {
                assert_eq!(note_at(s, h, false, t), None);
            }
            note_at(s, h, false, t).expect("fifth failure trips")
        };
        let mut rests = Vec::new();
        for _ in 0..6 {
            let tr = trip(t);
            rests.push(tr.until - t);
            assert!(resting_at(s, h, t) && !resting_at(s, h, tr.until));
            // It runs again after the rest; one success doesn't forget the trips.
            t = tr.until;
            note_at(s, h, true, t);
            t += 10;
        }
        assert_eq!(rests, vec![60, 300, 1800, 3600, 3600, 3600]);
        // The last rest ended; an hour later with no failure, the next trip rests 1 minute again.
        t += FORGET_AFTER;
        assert_eq!(trip(t).until - t, 60);
        // Resting doesn't count as quiet: right after an hour-long rest the next trip is longer.
        let (s2, h2) = ("esc-plugin", "esc_hook_2");
        let mut t2 = 2_000_000;
        let mut last = 0;
        for _ in 0..4 {
            for _ in 0..TRIP_AFTER {
                if let Some(tr) = note_at(s2, h2, false, t2) {
                    last = tr.until - t2;
                    t2 = tr.until;
                }
            }
        }
        assert_eq!(last, 3600);
        for _ in 0..TRIP_AFTER {
            if let Some(tr) = note_at(s2, h2, false, t2 + 5) {
                last = tr.until - (t2 + 5);
            }
        }
        assert_eq!(last, 3600, "an hour of rest isn't an hour without failures");
    }
}
