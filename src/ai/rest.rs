//! REST routes for the chat screen: `/<rest root>/rp/v1/ai/…`. Administrators only; every call
//! needs the REST nonce (cookie auth) or an application password.

use crate::ai::{agent, changes, workspace};
use crate::app::{current_user_id, App};
use crate::rest::{err, forbidden, no_route, ok, RestReq, Result};
use serde_json::{json, Value};

pub fn route(app: &App, r: &RestReq, seg: &[&str]) -> Result {
    if !app.current_user_can("manage_options") {
        return Err(forbidden("Only administrators can use AI agents."));
    }
    let uid = current_user_id();
    let bad = |e: String| err(400, "rp_ai_error", &e);
    let own = |id: &str| -> std::result::Result<serde_json::Value, crate::rest::Out> {
        let c = agent::load_meta(app, id).ok_or_else(|| err(404, "rp_ai_not_found", "No such conversation."))?;
        if c["user"].as_i64() != Some(uid) {
            return Err(forbidden("This conversation belongs to someone else."));
        }
        Ok(c)
    };
    match (r.method.as_str(), seg) {
        // MCP over HTTP (JSON responses; one message per request).
        ("POST", ["mcp"]) => {
            let abilities: Vec<String> = r
                .s("abilities")
                .or_else(|| r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("x-rp-abilities")).map(|(_, v)| v.clone()))
                .unwrap_or_else(|| "content".into())
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| ["site", "content"].contains(&s.as_str()))
                .collect();
            // Writing code and proposing installs needs a scoped connection (AI › Connections, /rp-mcp).
            let rc = crate::ai::tools::RunCtx { user: uid, agent: "mcp-http".into(), abilities, conversation: String::new() };
            let msg = Value::Object(r.params.iter().filter(|(k, _)| ["jsonrpc", "id", "method", "params"].contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect());
            match crate::ai::connections::handle_unscoped(app, &rc, &msg) {
                Some(resp) => ok(resp),
                None => Ok(crate::rest::Out { status: 202, data: Value::Null, headers: vec![] }),
            }
        }
        ("GET", ["agents"]) => ok(json!(crate::ai::agents(app).iter().map(|a| json!({"id": a.id, "name": a.name, "description": a.description, "model": a.model})).collect::<Vec<_>>())),
        ("GET", ["conversations"]) => ok(json!(agent::list(app, uid))),
        // Counts for badges (Changes button, AI menu): cheap, polled.
        ("GET", ["summary"]) => ok(json!({"pending_changes": crate::ai::changes::pending_count(app), "unread_chats": agent::unread_chats(app, uid)})),
        ("POST", ["conversations"]) => ok(agent::create(app, uid, &r.s("agent").unwrap_or_default()).map_err(bad)?),
        ("GET", ["conversations", id]) => {
            let _ = own(id)?;
            if crate::cgi::is_cgi() {
                agent::check_stuck(app, id);
            }
            let c = own(id)?;
            // What is waiting for the owner here: an unanswered question, changes to approve.
            let question = if agent::open_question(app, id) { agent::last_question_seq(app, id) } else { None };
            let pending = changes::pending_for(app, id);
            let waiting = json!({"question": question, "changes": pending});
            // New events since `after` (polling), or a page of whole turns: the latest ones when
            // the chat opens, or those before `before` ("Load earlier messages"). Only the
            // transcript chunks needed are read.
            let count = c["event_count"].as_u64().unwrap_or(0);
            let (events, more) = match (r.i("after"), r.i("before")) {
                (Some(after), _) if after > 0 => (agent::events_between(app, id, after as u64 + 1, u64::MAX), false),
                (_, before) => {
                    let limit = r.i("limit").unwrap_or(60).clamp(10, 500) as u64;
                    let end = before.map(|b| b.max(1) as u64).unwrap_or(count + 1).min(count + 1);
                    let lo = end.saturating_sub(limit + 400).max(1);
                    let window = agent::events_between(app, id, lo, end);
                    let start = agent::page_start(&window, limit as usize);
                    let more = start > 0 || lo > 1;
                    (window[start..].to_vec(), more)
                }
            };
            ok(
                json!({"id": c["id"], "title": c["title"], "agent": c["agent"], "agent_name": c["agent_name"], "status": c["status"], "running": agent::is_running(id), "tokens": c["tokens"], "tokens_cached": c["tokens_cached"], "parent": c["parent"], "parent_title": c["parent"].as_str().filter(|p| !p.is_empty()).and_then(|p| agent::load_meta(app, p)).map(|p| p["title"].clone()).unwrap_or(Value::Null), "draft": c["draft"], "activity": c["activity"], "activity_at": c["activity_at"], "events": events, "more": more, "waiting": waiting, "queue": c["queue"].as_array().cloned().unwrap_or_default(), "model": model_info(app, &c)}),
            )
        }
        ("DELETE", ["conversations", id]) => {
            own(id)?;
            agent::delete(app, id);
            ok(json!({"deleted": true}))
        }
        ("POST", ["conversations", id, "read_all"]) => {
            own(id)?;
            ok(json!({"read": agent::mark_read_all(app, uid, id)}))
        }
        ("GET", ["conversations", id, "usage"]) => {
            own(id)?;
            ok(agent::usage_tree(app, uid, id))
        }
        ("POST", ["conversations", id, "read"]) => {
            own(id)?;
            agent::mark_read(app, id, r.i("seq").unwrap_or(0).max(0) as u64);
            ok(json!({"read": true}))
        }
        ("POST", ["conversations", id, "messages"]) => {
            own(id)?;
            // Replying means the owner has seen everything so far.
            agent::mark_read(app, id, u64::MAX);
            let appref = crate::ai::app_ref().ok_or_else(|| err(500, "rp_ai_unavailable", "Agents run only in the web server."))?;
            let atts = r.params.get("attachments").cloned().unwrap_or(Value::Null);
            let text = r.text("text").or_else(|| r.s("text")).unwrap_or_default();
            // While the agent works: "queue" waits for the run to end, "now" stops it and goes first.
            let when = r.s("when").unwrap_or_default();
            if (when == "queue" || when == "now") && agent::is_running(id) {
                let q = agent::enqueue(app, id, uid, &text, &atts, when == "now").map_err(bad)?;
                // The run may have ended meanwhile: nothing would pick the message up.
                if !agent::is_running(id) {
                    agent::next_queued(&appref, id, uid, false);
                }
                return ok(json!({"queued": true, "queue": q}));
            }
            agent::send_with(&appref, id, uid, &text, &atts).map_err(bad)?;
            ok(json!({"started": true}))
        }
        // Files for the next message: images, PDFs, text files, theme or plugin zips.
        ("POST", ["conversations", id, "attachments"]) => {
            own(id)?;
            if r.files.is_empty() || r.files.len() > 10 {
                return Err(bad("Attach between 1 and 10 files.".into()));
            }
            let mut out = Vec::new();
            for f in &r.files {
                out.push(crate::ai::attachments::store(app, id, &f.filename, &f.data).map_err(bad)?);
            }
            crate::ai::audit(app, json!({"event": "attachments", "conversation": id, "files": out.iter().map(|a| a["name"].clone()).collect::<Vec<_>>(), "user": uid}));
            ok(json!({"attachments": out}))
        }
        // The chat's model: "" (the agent's), "auto", or one of the agent's provider's models.
        ("POST", ["conversations", id, "model"]) => {
            let c = own(id)?;
            let m = r.s("model").unwrap_or_default().trim().to_string();
            let p =
                crate::ai::agent(app, c["agent"].as_str().unwrap_or("")).and_then(|a| crate::ai::provider(app, &a.provider)).ok_or_else(|| bad("This chat's agent or provider was removed.".into()))?;
            if !m.is_empty() && m != crate::ai::models::AUTO && !p.models.contains(&m) {
                return Err(bad("Pick one of the provider's models.".into()));
            }
            agent::set_model_choice(app, id, &m);
            ok(model_info(app, &agent::load_meta(app, id).unwrap_or_default()))
        }
        // A queued message: removed (Cancel, Edit), or sent now when the queue is held.
        ("DELETE", ["conversations", id, "queue", qid]) => {
            own(id)?;
            let (item, queue) = agent::unqueue(app, id, uid, qid);
            ok(json!({"item": item, "queue": queue}))
        }
        ("POST", ["conversations", id, "queue", qid]) => {
            own(id)?;
            let appref = crate::ai::app_ref().ok_or_else(|| err(500, "rp_ai_unavailable", "Agents run only in the web server."))?;
            if agent::is_running(id) {
                return Err(bad("The agent is still working. Use Send now.".into()));
            }
            let (item, _) = agent::unqueue(app, id, uid, qid);
            let item = item.ok_or_else(|| err(404, "rp_ai_not_found", "That message was already sent or removed."))?;
            agent::send_with(&appref, id, uid, item["text"].as_str().unwrap_or(""), &item["attachments"]).map_err(bad)?;
            ok(json!({"started": true}))
        }
        ("POST", ["conversations", id, "stop"]) => {
            own(id)?;
            ok(json!({"stopped": agent::cancel(id)}))
        }
        ("GET", ["changes"]) => ok(json!(changes::list(app, 100)
            .into_iter()
            .map(|mut c| {
                c.as_object_mut().map(|o| o.remove("diff"));
                c
            })
            .collect::<Vec<_>>())),
        ("GET", ["changes", id]) => ok(changes::get(app, id).ok_or_else(|| err(404, "rp_ai_not_found", "No such change."))?),
        ("POST", ["changes", id, action]) => {
            let c = match *action {
                "approve" => changes::approve(app, id, uid),
                "reject" => changes::reject(app, id, uid, &r.s("note").unwrap_or_default()),
                "rollback" => changes::rollback(app, id, uid),
                _ => return Err(no_route()),
            }
            .map_err(bad)?;
            ok(c)
        }
        ("POST", ["imports"]) => {
            let f = r.files.first().ok_or_else(|| bad("Upload a WordPress theme or plugin .zip file.".into()))?;
            let (slug, n) = workspace::import_zip(app, &f.filename, &f.data).map_err(bad)?;
            crate::ai::audit(app, json!({"event": "import", "import": slug, "files": n, "user": uid}));
            ok(json!({"import": slug, "files": n}))
        }
        _ => Err(no_route()),
    }
}

/// What the chat's model picker shows: the choice, the agent's own setting, the models it may
/// use and which of them auto mode uses for light, standard and heavy work.
fn model_info(app: &App, c: &Value) -> Value {
    let Some(a) = crate::ai::agent(app, c["agent"].as_str().unwrap_or("")) else { return Value::Null };
    let Some(p) = crate::ai::provider(app, &a.provider) else { return Value::Null };
    json!({"choice": c["model_choice"].as_str().unwrap_or(""), "agent": a.model, "models": p.models, "tiers": crate::ai::models::tiers(&p), "tier": c["auto_tier"]})
}
