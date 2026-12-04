//! Notification center for the admin: things waiting for you (a change to approve, an agent's
//! question, a finished task, a comment to moderate, an update) even while you're on another
//! screen. Stored per user (usermeta `rp_notifications`, newest 200) and pushed live to open
//! admin tabs through the realtime hub; tabs without a WebSocket poll.

use crate::app::App;
use serde_json::{json, Value};

const META: &str = "rp_notifications";
const KEEP: usize = 200;

pub fn list(app: &App, user: i64) -> Vec<Value> {
    serde_json::from_str::<Value>(&app.user_meta(user, META)).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

fn store(app: &App, user: i64, items: &[Value]) {
    app.set_user_meta(user, META, &Value::Array(items.to_vec()).to_string());
}

/// Add a notification for one user and tell their open admin tabs. Notifications with the same
/// `group` replace each other (one "3 changes waiting" instead of three lines).
pub fn push(app: &App, user: i64, kind: &str, title: &str, body: &str, url: &str, group: &str) {
    if user <= 0 {
        return;
    }
    let mut items = list(app, user);
    if !group.is_empty() {
        items.retain(|n| n["group"] != group);
    }
    let n = json!({
        "id": crate::util::random_token(10).to_ascii_lowercase(),
        "kind": kind,
        "title": title.chars().take(160).collect::<String>(),
        "body": body.chars().take(400).collect::<String>(),
        "url": url,
        "group": group,
        "created": chrono::Utc::now().timestamp(),
        "read": false,
    });
    items.insert(0, n.clone());
    items.truncate(KEEP);
    store(app, user, &items);
    crate::realtime::to_user(user, "notification", &json!({"notification": n, "unread": items.iter().filter(|x| x["read"] != true).count()}));
}

/// The same notification for every administrator.
pub fn push_admins(app: &App, kind: &str, title: &str, body: &str, url: &str, group: &str) {
    for uid in admins(app) {
        push(app, uid, kind, title, body, url, group);
    }
}

pub fn admins(app: &App) -> Vec<i64> {
    // Users whose role list names administrator (any table prefix), confirmed by capability.
    let ids: Vec<i64> =
        app.db.rows("SELECT user_id FROM {usermeta} WHERE meta_key LIKE '%capabilities' AND meta_value LIKE '%administrator%' ORDER BY user_id LIMIT 200", &[]).iter().map(|r| r.i64(0)).collect();
    let mut out: Vec<i64> = ids.into_iter().filter(|id| app.user_can(*id, "manage_options", None)).take(20).collect();
    out.dedup();
    out
}

pub fn mark_read(app: &App, user: i64, id: Option<&str>) -> usize {
    let mut items = list(app, user);
    for n in items.iter_mut() {
        if id.is_none_or(|i| n["id"] == i) {
            n["read"] = json!(true);
        }
    }
    store(app, user, &items);
    let left = items.iter().filter(|x| x["read"] != true).count();
    crate::realtime::to_user(user, "notifications_read", &json!({"unread": left}));
    left
}

pub fn clear(app: &App, user: i64) {
    store(app, user, &[]);
    crate::realtime::to_user(user, "notifications_read", &json!({"unread": 0}));
}

/// Live badge counts for a user's open admin tabs (AI menu, Changes button).
pub fn badges(app: &App, user: i64) {
    if user <= 0 {
        return;
    }
    crate::realtime::to_user(user, "badges", &json!({"pending_changes": crate::ai::changes::pending_count(app), "unread_chats": crate::ai::agent::unread_chats(app, user)}));
}

/// Badge counts for every administrator (after a change is proposed or decided).
pub fn badges_admins(app: &App) {
    for uid in admins(app) {
        badges(app, uid);
    }
}
