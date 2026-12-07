//! Scheduled agent tasks: “every Monday at 9, the Content Writer drafts a weekly roundup”.
//! Each run starts a new chat for the person who set it up; approvals apply as usual.

use crate::ai;
use crate::app::App;
use serde_json::{json, Value};

pub const HOOK: &str = "rp_ai_scheduled_task";

pub fn list(app: &App) -> Vec<Value> {
    app.opt_json("rp_ai_schedules").as_array().cloned().unwrap_or_default()
}

fn save(app: &App, v: &[Value]) {
    app.update_option_json("rp_ai_schedules", &json!(v));
}

/// Add a task; `recurrence` is once/hourly/twicedaily/daily/weekly.
pub fn create(app: &App, user: i64, name: &str, agent: &str, prompt: &str, recurrence: &str, first: i64) -> Result<Value, String> {
    let a = ai::agent(app, agent).ok_or("Choose an agent.")?;
    if prompt.trim().is_empty() {
        return Err("Describe the task.".into());
    }
    let id = ai::new_id("s");
    let task = json!({"id": id, "name": if name.trim().is_empty() { prompt.chars().take(40).collect::<String>() } else { name.trim().to_string() }, "agent": a.id, "prompt": prompt.trim(), "recurrence": recurrence, "user": user, "created": ai::now(), "runs": 0});
    if recurrence == "once" {
        crate::cron::schedule_single(app, first, HOOK, &json!([id]))?;
    } else {
        crate::cron::schedule_event(app, first, recurrence, HOOK, &json!([id]))?;
    }
    let mut all = list(app);
    all.push(task.clone());
    save(app, &all);
    ai::audit(app, json!({"event": "task_scheduled", "task": id, "agent": a.id, "user": user, "recurrence": recurrence}));
    Ok(task)
}

pub fn delete(app: &App, id: &str) -> bool {
    let mut all = list(app);
    let before = all.len();
    all.retain(|t| t["id"].as_str() != Some(id));
    crate::cron::clear_hook(app, HOOK, &json!([id]));
    save(app, &all);
    all.len() != before
}

/// Run a task now: a new chat for its owner, with the task as the first message.
pub fn run(app: &App, id: &str) -> Result<String, String> {
    let appref = ai::app_ref().ok_or("Agents run only in the web server.")?;
    let mut all = list(app);
    let t = all.iter_mut().find(|t| t["id"].as_str() == Some(id)).ok_or("No such task.")?;
    let user = t["user"].as_i64().unwrap_or(0);
    let c = ai::agent::create(app, user, t["agent"].as_str().unwrap_or(""))?;
    let cid = c["id"].as_str().unwrap_or("").to_string();
    let name = t["name"].as_str().unwrap_or("").to_string();
    let prompt = format!(
        "[Scheduled task “{name}”, run automatically — the owner is not watching. Do the work, leave live changes as proposals, and finish with a short report.]\n\n{}",
        t["prompt"].as_str().unwrap_or("")
    );
    t["runs"] = json!(t["runs"].as_u64().unwrap_or(0) + 1);
    t["last_run"] = json!(ai::now());
    t["last_chat"] = json!(cid);
    save(app, &all);
    ai::agent::update(app, &cid, |c| c["title"] = json!(format!("⏱ {name}")));
    // As the task's owner only for this call: later cron events in the same pass run as nobody.
    let _owner = crate::app::swap_ctx(crate::app::RequestCtx { user_id: user, ..crate::app::ctx() });
    ai::agent::send(&appref, &cid, user, &prompt)?;
    Ok(cid)
}

/// Called once by the server: the cron hook that runs tasks.
pub fn register(app: &App) {
    app.hooks.add_native(HOOK, 10, "AI scheduled task", |app, args| {
        if let Some(id) = args.first().and_then(|v| v.as_str()) {
            if let Err(e) = run(app, id) {
                app.log(&format!("scheduled AI task {id}: {e}"));
            }
        }
        Value::Null
    });
}
