//! Tools › Scheduled tasks: every cron event (core, plugins, imported from WordPress) and the
//! AI agent tasks that run on a schedule.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};
use serde_json::{json, Value};

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-cron") {
            return expired(app);
        }
        let p = &s.req.post;
        msg = match p.str("do").as_str() {
            "run_due" => notice("success", &format!("Ran {} due event(s).", crate::cron::run_due(app))),
            "run" => {
                let hook = p.str("hook");
                let args: Value = serde_json::from_str(&p.str("args")).unwrap_or(json!([]));
                let a: Vec<Value> = args.as_array().cloned().unwrap_or_default();
                crate::hooks::do_action(app, &hook, &a);
                notice("success", &format!("Ran <code>{}</code> now. Its schedule is unchanged.", esc_html(&hook)))
            }
            "delete" => {
                let args: Value = serde_json::from_str(&p.str("args")).unwrap_or(json!([]));
                if crate::cron::unschedule(app, p.str("timestamp").parse().unwrap_or(0), &p.str("hook"), &args) {
                    notice("success", "Event deleted.")
                } else {
                    notice("error", "That event no longer exists.")
                }
            }
            "add_task" => {
                let first = chrono::NaiveDateTime::parse_from_str(&p.str("first"), "%Y-%m-%dT%H:%M")
                    .ok()
                    .map(|d| d.and_utc().timestamp() - (app.gmt_offset() * 3600.0) as i64)
                    .unwrap_or_else(|| crate::cron::now() + 60);
                match crate::ai::schedule::create(app, s.uid, &p.str("name"), &p.str("agent"), &p.str("prompt"), &p.str("recurrence"), first) {
                    Ok(t) => notice("success", &format!("Scheduled “{}”.", esc_html(t["name"].as_str().unwrap_or("")))),
                    Err(e) => notice("error", &esc_html(&e)),
                }
            }
            "run_task" => match crate::ai::schedule::run(app, &p.str("id")) {
                Ok(cid) => notice("success", &format!("Started. <a href=\"{}\">Watch the chat</a>", esc_attr(&s.url(&format!("ai?chat={cid}"))))),
                Err(e) => notice("error", &esc_html(&e)),
            },
            "delete_task" => {
                crate::ai::schedule::delete(app, &p.str("id"));
                notice("success", "Task deleted.")
            }
            "job_retry" => notice("success", &format!("{} job(s) will run again.", crate::queue::retry(app, Some(p.i64("id"))))),
            "job_retry_all" => notice("success", &format!("{} failed job(s) will run again.", crate::queue::retry(app, None))),
            "job_delete" => notice("success", &format!("{} job(s) deleted.", crate::queue::delete(app, p.i64("id")))),
            "clear_failures" => {
                crate::cron::clear_failures(app);
                notice("success", "Cleared.")
            }
            _ => String::new(),
        };
    }
    let nonce = s.nonce_field("rp-cron");
    let fmt = |ts: i64| {
        chrono::DateTime::from_timestamp(ts + (app.gmt_offset() * 3600.0) as i64, 0)
            .map(|d| crate::util::php_date(&format!("{} {}", app.opt("date_format"), app.opt("time_format")), &d.naive_utc()))
            .unwrap_or_default()
    };
    let last = app.opt("rp_cron_last_run").parse::<i64>().ok();
    let tasks = crate::ai::schedule::list(app);
    let mut rows = String::new();
    for e in crate::cron::list(app) {
        let args = e.args.to_string();
        let label = if e.hook == crate::ai::schedule::HOOK {
            let id = e.args[0].as_str().unwrap_or("");
            tasks.iter().find(|t| t["id"].as_str() == Some(id)).map(|t| format!("AI task: {}", esc_html(t["name"].as_str().unwrap_or("")))).unwrap_or_else(|| "AI task (deleted)".into())
        } else {
            String::new()
        };
        let form = |act: &str, text: &str| {
            format!("<form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"{act}\"><input type=\"hidden\" name=\"hook\" value=\"{}\"><input type=\"hidden\" name=\"args\" value=\"{}\"><input type=\"hidden\" name=\"timestamp\" value=\"{}\"><button class=\"button{}\">{text}</button></form>", esc_attr(&e.hook), esc_attr(&args), e.timestamp, if act == "delete" { " button-link-delete" } else { "" })
        };
        rows.push_str(&format!(
            "<tr><td><code>{}</code>{}</td><td>{}<br><small style=\"color:var(--rp-text-muted)\">{}</small></td><td>{}</td><td><code style=\"font-size:11px\">{}</code></td><td>{} {}</td></tr>",
            esc_html(&e.hook),
            if label.is_empty() { String::new() } else { format!("<br><small>{label}</small>") },
            esc_html(&crate::cron::relative(e.timestamp)),
            esc_html(&fmt(e.timestamp)),
            esc_html(e.schedule.as_deref().unwrap_or("once")),
            esc_html(&args.chars().take(80).collect::<String>()),
            form("run", "Run now"),
            form("delete", "Delete"),
        ));
    }
    if rows.is_empty() {
        rows = "<tr><td colspan=\"5\">Nothing is scheduled.</td></tr>".into();
    }
    let agents = crate::ai::agents(app);
    let agent_opts: String = agents.iter().map(|a| format!("<option value=\"{}\">{}</option>", esc_attr(&a.id), esc_html(&a.name))).collect();
    let mut task_rows = String::new();
    for t in &tasks {
        let id = t["id"].as_str().unwrap_or("");
        let agent = agents.iter().find(|a| Some(a.id.as_str()) == t["agent"].as_str()).map(|a| a.name.clone()).unwrap_or_else(|| "deleted agent".into());
        let next = crate::cron::next_scheduled(app, crate::ai::schedule::HOOK, &json!([id]));
        task_rows.push_str(&format!(
            "<tr><td><b>{}</b><br><small style=\"color:var(--rp-text-muted)\">{}</small></td><td>{}</td><td>{}</td><td>{}{}</td><td><form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"run_task\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"button\">Run now</button></form> <form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"delete_task\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"button-link-delete\">Delete</button></form></td></tr>",
            esc_html(t["name"].as_str().unwrap_or("")),
            esc_html(&t["prompt"].as_str().unwrap_or("").chars().take(120).collect::<String>()),
            esc_html(&agent),
            esc_html(t["recurrence"].as_str().unwrap_or("")),
            next.map(|n| format!("next {}", esc_html(&crate::cron::relative(n)))).unwrap_or_else(|| "done".into()),
            t["last_chat"].as_str().map(|c| format!("<br><a href=\"{}\">last run</a>", esc_attr(&s.url(&format!("ai?chat={c}"))))).unwrap_or_default(),
            esc_attr(id),
            esc_attr(id),
        ));
    }
    let schedules: String = ["once", "hourly", "twicedaily", "daily", "weekly"]
        .iter()
        .map(|r| {
            format!(
                "<option value=\"{r}\"{}>{}</option>",
                if *r == "weekly" { " selected" } else { "" },
                match *r {
                    "twicedaily" => "twice a day",
                    "once" => "once",
                    other => other,
                }
            )
        })
        .collect();
    let default_first = chrono::Utc::now().timestamp() + (app.gmt_offset() * 3600.0) as i64 + 3600;
    let default_first = chrono::DateTime::from_timestamp(default_first - default_first % 3600, 0).map(|d| d.format("%Y-%m-%dT%H:%M").to_string()).unwrap_or_default();
    let ai_section = if agents.is_empty() {
        format!("<p>Set up an agent under <a href=\"{}\">AI › Agents</a> to schedule work for it.</p>", esc_attr(&s.url("ai/agents")))
    } else {
        format!(
            r#"<table class="wp-list-table" style="margin-top:8px"><thead><tr><th>Task</th><th>Agent</th><th>Repeats</th><th>Status</th><th></th></tr></thead><tbody>{}</tbody></table>
<form method="post" class="postbox" style="margin-top:12px;padding:12px 16px;max-width:760px">{nonce}<input type="hidden" name="do" value="add_task"><h3 style="margin-top:0">Schedule a task for an agent</h3>
<p><label>Name<br><input type="text" name="name" class="regular-text" placeholder="Weekly roundup"></label></p>
<p><label>Agent<br><select name="agent">{agent_opts}</select></label> &nbsp; <label>Repeats<br><select name="recurrence">{schedules}</select></label> &nbsp; <label>First run<br><input type="datetime-local" name="first" value="{default_first}"></label></p>
<p><label>What should it do?<br><textarea name="prompt" rows="3" style="width:100%" placeholder="Draft a post summarising this week's articles, as a draft for me to review."></textarea></label></p>
<p><button class="button button-primary">Schedule</button> <span style="color:var(--rp-text-muted)">Each run opens a new chat; anything that changes the live site still waits for your approval.</span></p></form>"#,
            if task_rows.is_empty() { "<tr><td colspan=\"5\">No AI tasks yet.</td></tr>".to_string() } else { task_rows }
        )
    };
    // Background jobs (queue.rs).
    let st = crate::queue::stats(app);
    let job_form = |act: &str, id: i64, text: &str| {
        format!("<form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"{act}\"><input type=\"hidden\" name=\"id\" value=\"{id}\"><button class=\"button{}\">{text}</button></form>", if act == "job_delete" { " button-link-delete" } else { "" })
    };
    let job_rows = |status: &str| -> String {
        let jobs = crate::queue::list(app, status, 50);
        if jobs.is_empty() {
            return format!("<tr><td colspan=\"5\">{}</td></tr>", if status == "failed" { "No failed jobs." } else { "Nothing waiting." });
        }
        jobs.iter()
            .map(|j| {
                let id = j["id"].as_i64().unwrap_or(0);
                let when = if status == "failed" { j["finished_at"].as_i64().unwrap_or(0) } else { j["available_at"].as_i64().unwrap_or(0) };
                format!(
                    "<tr><td><code>{}</code><br><small style=\"color:var(--rp-text-muted)\">{} · #{id}</small></td><td>{}<br><small style=\"color:var(--rp-text-muted)\">{}</small></td><td>{}/{}</td><td><small>{}</small></td><td>{}</td></tr>",
                    esc_html(j["hook"].as_str().unwrap_or("")),
                    esc_html(j["plugin"].as_str().unwrap_or("")),
                    esc_html(&crate::cron::relative(when)),
                    esc_html(&fmt(when)),
                    j["attempts"].as_i64().unwrap_or(0),
                    j["max_attempts"].as_i64().unwrap_or(0),
                    esc_html(&j["error"].as_str().unwrap_or("").chars().take(300).collect::<String>()),
                    if status == "failed" { format!("{} {}", job_form("job_retry", id, "Retry"), job_form("job_delete", id, "Delete")) } else { job_form("job_delete", id, "Delete") },
                )
            })
            .collect()
    };
    let resting: String = crate::queue::resting_list()
        .iter()
        .map(|(p, h, until)| format!("<li><code>{}</code> from {} rests until {} (it failed 5 times in a row)</li>", esc_html(h), esc_html(p), esc_html(&fmt(*until))))
        .collect();
    let failures: String = crate::cron::failures(app)
        .iter()
        .take(20)
        .map(|f| {
            format!(
                "<tr><td><code>{}</code><br><small style=\"color:var(--rp-text-muted)\">{}</small></td><td>{}</td><td><small>{}</small></td><td>{}</td></tr>",
                esc_html(f["hook"].as_str().unwrap_or("")),
                esc_html(f["plugin"].as_str().unwrap_or("")),
                esc_html(&fmt(f["at"].as_i64().unwrap_or(0))),
                esc_html(f["error"].as_str().unwrap_or("")),
                if f["retried"] == true { "retried as a job" } else { "runs at its next time" }
            )
        })
        .collect();
    let failures_section = if failures.is_empty() {
        String::new()
    } else {
        format!(
            r#"<h3>Recent event failures</h3><table class="wp-list-table"><thead><tr><th>Event</th><th>When</th><th>Error</th><th></th></tr></thead><tbody>{failures}</tbody></table><form method="post" style="margin-top:6px">{nonce}<input type="hidden" name="do" value="clear_failures"><button class="button">Clear the list</button></form>"#
        )
    };
    let mode = if app.cfg.background_cron {
        "This server runs scheduled events every 30 seconds and background jobs as soon as they are due, by itself."
    } else {
        "<b>The server doesn't run them by itself</b> (<code>background_cron = false</code> in rp-config.toml): a system cron job must."
    };
    let body = format!(
        r#"<div class="wrap"><h1>Scheduled tasks</h1><hr class="wp-header-end">{msg}
<p>{mode} Last run: {last}.</p>
<details class="postbox" style="padding:8px 16px;max-width:900px"><summary style="cursor:pointer;font-weight:600">How scheduled tasks run (and how to set up a cron job)</summary>
<ul style="list-style:disc;padding-left:20px">
<li><b><code>rp serve</code></b> (a VPS, Docker, a platform like Render or Fly.io): nothing to set up. Events run every 30 seconds and {workers} job workers run plugins' background jobs; no visitors needed.</li>
<li><b>Shared hosting or CGI</b> (no long-running server): add a cron job in your control panel that runs every minute:<br><code>* * * * * cd {root} &amp;&amp; ./rp cron run &gt;/dev/null 2&gt;&amp;1</code><br>or, where only web requests are possible:<br><code>* * * * * curl -fsS {cron_url} &gt;/dev/null</code></li>
<li><b>Several servers on one database:</b> run them all; a lease in the database lets only one run the events at a time, and each job is claimed by exactly one worker. To run events from a cron job only, set <code>background_cron = false</code> in rp-config.toml on the servers that shouldn't.</li>
<li><b>Failures:</b> a failed job runs again after a pause that grows each time (30 seconds, 2 minutes, 10 minutes by default, with a little randomness so failures don't retry all at once), then is kept below to retry or delete. A plugin hook that fails 5 times in a row rests (from a minute up to an hour) instead of hammering a service that is down. <code>{cron_url}</code> answers at most once every 10 seconds.</li>
</ul></details>
<form method="post" style="margin:12px 0">{nonce}<input type="hidden" name="do" value="run_due"><button class="button">Run due events now</button></form>
<table class="wp-list-table"><thead><tr><th>Hook</th><th>Next run</th><th>Repeats</th><th>Arguments</th><th></th></tr></thead><tbody>{rows}</tbody></table>
{failures_section}
<h2 style="margin-top:28px">Background jobs</h2>
<p>Waiting: <b>{pending}</b> ({due} due now) · Running: <b>{running}</b> · Failed: <b>{failed}</b> · Done in the last day: <b>{done}</b></p>
{resting}
<h3>Failed</h3>
<table class="wp-list-table"><thead><tr><th>Job</th><th>Failed</th><th>Attempts</th><th>Error</th><th></th></tr></thead><tbody>{failed_rows}</tbody></table>
{retry_all}
<h3>Waiting</h3>
<table class="wp-list-table"><thead><tr><th>Job</th><th>Runs</th><th>Attempts</th><th>Last error</th><th></th></tr></thead><tbody>{pending_rows}</tbody></table>
<h2 style="margin-top:28px">AI agent tasks</h2>{ai_section}</div>"#,
        last = last.map(|t| esc_html(&crate::cron::relative(t).replace("overdue", "ago"))).unwrap_or_else(|| "not yet".into()),
        cron_url = esc_html(&app.site_url(crate::routes::CRON)),
        root = esc_html(&app.cfg.root.display().to_string()),
        workers = app.cfg.queue_workers.clamp(1, 16),
        pending = st["pending"],
        due = st["due"],
        running = st["running"],
        failed = st["failed"],
        done = st["done"],
        resting = if resting.is_empty() { String::new() } else { format!("<ul class=\"notice notice-warning\" style=\"padding:8px 24px\">{resting}</ul>") },
        failed_rows = job_rows("failed"),
        pending_rows = job_rows("pending"),
        retry_all = if st["failed"].as_i64().unwrap_or(0) > 1 {
            format!("<form method=\"post\" style=\"margin-top:6px\">{nonce}<input type=\"hidden\" name=\"do\" value=\"job_retry_all\"><button class=\"button\">Retry all failed</button></form>")
        } else {
            String::new()
        },
    );
    page(s, "Scheduled tasks", "cron.php", &body)
}
