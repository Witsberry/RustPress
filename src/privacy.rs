//! Personal data export and erasure (Tools › Export Personal Data, Tools › Erase Personal Data),
//! as in WordPress: each request is a `user_request` post (title: the email address, name:
//! `export_personal_data` or `remove_personal_data`, status `request-pending`, `-confirmed`,
//! `-completed` or `-failed`). The person may be asked to confirm by email (`confirmaction` on
//! the sign-in page); the confirmation key is stored hashed in `post_password` and expires after
//! a day (its time is `post_modified_gmt`, as in WordPress).
//!
//! Unlike WordPress, an export is never written to a public file: it is built on demand and
//! sent only to the administrator who asks for it.
//!
//! Plugins add their own data through two filters, which need the `users` and `content:read`
//! permissions (plugins/permissions.rs):
//! - `wp_privacy_personal_data_exporters`: value `[]`, then the email address; return items
//!   `{group_id, group_label, group_description?, item_id, data: [{name, value}]}`.
//! - `wp_privacy_personal_data_erasers`: value `{items_removed, items_retained, messages}`, then
//!   the email address; erase your own data and add to the counts.

use crate::app::App;
use crate::db::params;
use crate::util::esc_html;
use serde_json::{json, Value};

pub const EXPORT: &str = "export_personal_data";
pub const ERASE: &str = "remove_personal_data";
/// How long a confirmation link works (WordPress: `user_request_key_expiration`, a day).
pub const KEY_TTL: i64 = 86_400;
/// Comments are read and changed this many at a time, so a big site never loads them all at once.
const BATCH: i64 = 500;
/// The user meta exported and erased. An allow-list: a meta key not named here is never exported,
/// so secrets (session tokens, application passwords, 2FA, keys) can't leak in by accident.
pub const PERSONAL_META: &[(&str, &str)] = &[("nickname", "Nickname"), ("first_name", "First Name"), ("last_name", "Last Name"), ("description", "Biographical Info")];
/// Hard limits on what plugins may add to one export.
const PLUGIN_ITEMS: usize = 10_000;
const PLUGIN_TEXT: usize = 65_536;

pub const STATUSES: &[(&str, &str)] = &[("request-pending", "Pending"), ("request-confirmed", "Confirmed"), ("request-failed", "Failed"), ("request-completed", "Completed")];

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub id: i64,
    pub email: String,
    pub action: String,
    pub status: String,
    pub created_gmt: String,
    pub modified_gmt: String,
    pub user_id: i64,
}

impl Request {
    pub fn is_export(&self) -> bool {
        self.action == EXPORT
    }
    /// Confirmed (or done before): the data may be exported or erased.
    pub fn ready(&self) -> bool {
        matches!(self.status.as_str(), "request-confirmed" | "request-completed")
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn gmt(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0).map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default()
}

fn ts_of(gmt: &str) -> i64 {
    chrono::NaiveDateTime::parse_from_str(gmt, "%Y-%m-%d %H:%M:%S").map(|d| d.and_utc().timestamp()).unwrap_or(0)
}

fn local(app: &App, ts: i64) -> String {
    gmt(ts + (app.gmt_offset() * 3600.0) as i64)
}

/// A valid email address, trimmed (None: not one).
pub fn clean_email(s: &str) -> Option<String> {
    let e = s.trim();
    (e.len() <= 100 && crate::util::is_email(e) && !e.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '\'' | ',' | ';' | '\\'))).then(|| e.to_string())
}

const COLS: &str = "ID, post_title, post_name, post_status, post_date_gmt, post_modified_gmt, post_author";

fn row(r: &crate::db::Row) -> Request {
    Request { id: r.i64(0), email: r.str(1), action: r.str(2), status: r.str(3), created_gmt: r.str(4), modified_gmt: r.str(5), user_id: r.i64(6) }
}

pub fn get(app: &App, id: i64) -> Option<Request> {
    app.db.row(&format!("SELECT {COLS} FROM {{posts}} WHERE ID=?1 AND post_type='user_request'"), &params![id]).map(|r| row(&r))
}

/// Requests of one kind, newest first; `status` empty for all.
pub fn list(app: &App, action: &str, status: &str, per: i64, offset: i64) -> (Vec<Request>, i64) {
    let (wh, args) = if status.is_empty() {
        ("post_type='user_request' AND post_name=?1".to_string(), params![action])
    } else {
        ("post_type='user_request' AND post_name=?1 AND post_status=?2".to_string(), params![action, status])
    };
    let total = app.db.query_i64(&format!("SELECT COUNT(*) FROM {{posts}} WHERE {wh}"), &args);
    let rows = app.db.rows(&format!("SELECT {COLS} FROM {{posts}} WHERE {wh} ORDER BY ID DESC LIMIT {} OFFSET {}", per.clamp(1, 500), offset.max(0)), &args);
    (rows.iter().map(row).collect(), total)
}

pub fn count(app: &App, action: &str, status: &str) -> i64 {
    app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='user_request' AND post_name=?1 AND post_status=?2", &params![action, status])
}

// Request rows are bookkeeping visitors never see: writing them leaves cached pages alone.
pub fn create(app: &App, email: &str, action: &str, confirm: bool) -> Result<(i64, Option<String>), String> {
    crate::pagecache::quietly(|| create_rows(app, email, action, confirm))
}

pub fn new_key(app: &App, id: i64) -> String {
    crate::pagecache::quietly(|| new_key_rows(app, id))
}

pub fn confirm(app: &App, id: i64, key: &str) -> Result<Request, KeyError> {
    crate::pagecache::quietly(|| confirm_rows(app, id, key))
}

pub fn expire_old(app: &App) {
    crate::pagecache::quietly(|| expire_old_rows(app))
}

pub fn set_status(app: &App, id: i64, status: &str) -> bool {
    crate::pagecache::quietly(|| set_status_rows(app, id, status))
}

pub fn delete(app: &App, id: i64) -> bool {
    crate::pagecache::quietly(|| delete_rows(app, id))
}

/// wp_create_user_request(): a new request; with `confirm`, it waits for the person to confirm
/// and the confirmation key is returned (to send with `send_confirmation`).
fn create_rows(app: &App, email: &str, action: &str, confirm: bool) -> Result<(i64, Option<String>), String> {
    let email = clean_email(email).ok_or("Invalid email address.")?;
    if action != EXPORT && action != ERASE {
        return Err("Invalid action name.".into());
    }
    // One open request per address and kind.
    let open = app.db.query_i64(
        "SELECT COUNT(*) FROM {posts} WHERE post_type='user_request' AND post_name=?1 AND LOWER(post_title)=?2 AND post_status IN ('request-pending','request-confirmed')",
        &params![action, email.to_lowercase()],
    );
    if open > 0 {
        return Err("A request for this email address already exists.".into());
    }
    let author = app.get_user_by("email", &email).map(|u| u.id).unwrap_or(0);
    let t = now();
    let status = if confirm { "request-pending" } else { "request-confirmed" };
    let id = app.db.insert(
        "INSERT INTO {posts} (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_password, post_name, to_ping, pinged, post_modified, post_modified_gmt, post_content_filtered, post_parent, post_type, post_mime_type, guid) VALUES (?1,?2,?3,'{}',?4,'',?5,'closed','closed','',?6,'','',?2,?3,'',0,'user_request','','')",
        &params![author, local(app, t), gmt(t), email.clone(), status, action],
    )?;
    if !confirm {
        app.db.update_meta(crate::db::MetaType::Post, id, "_wp_user_request_confirmed_timestamp", &t.to_string());
    }
    let key = if confirm { Some(new_key(app, id)) } else { None };
    Ok((id, key))
}

/// wp_generate_user_request_key(): a new random key; only its hash is stored, and its time
/// starts the 24 hours it works for. The request waits for confirmation again.
fn new_key_rows(app: &App, id: i64) -> String {
    let key = crate::util::random_token(20);
    let t = now();
    let _ = app.db.execute(
        "UPDATE {posts} SET post_password=?1, post_modified=?2, post_modified_gmt=?3, post_status='request-pending' WHERE ID=?4 AND post_type='user_request'",
        &params![crate::users::hash_password(&key), local(app, t), gmt(t), id],
    );
    key
}

pub fn confirm_url(app: &App, id: i64, key: &str) -> String {
    app.site_url(&format!("{}?action=confirmaction&request_id={id}&confirm_key={key}", crate::routes::LOGIN))
}

/// wp_send_user_request(): email the confirmation link.
pub fn send_confirmation(app: &App, r: &Request, key: &str) {
    let what = if r.is_export() { "Export Personal Data" } else { "Erase Personal Data" };
    crate::mail::queue(
        app,
        &r.email,
        &format!("[{}] Confirm Action: {what}", app.blogname()),
        &format!(
            "Howdy,\n\nA request has been made to perform the following action on your account:\n\n     {what}\n\nTo confirm this, please click on the following link:\n{}\n\nThis link works for 24 hours. You can safely ignore and delete this email if you do not want to take this action.\n\nRegards,\nAll at {}\n{}\n",
            confirm_url(app, r.id, key),
            app.blogname(),
            app.home_url("/")
        ),
        None,
    );
}

/// Why a confirmation link was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyError {
    Invalid,
    Expired,
}

impl KeyError {
    pub fn message(&self) -> &'static str {
        match self {
            KeyError::Invalid => "The confirmation key is invalid for this personal data request.",
            KeyError::Expired => "The confirmation key has expired for this personal data request.",
        }
    }
}

/// wp_validate_user_request_key() and wp_user_request_action_confirmed(): check the key (hashed,
/// compared in constant time by the password check) and mark the request confirmed.
fn confirm_rows(app: &App, id: i64, key: &str) -> Result<Request, KeyError> {
    let r = get(app, id).filter(|r| r.status == "request-pending").ok_or(KeyError::Invalid)?;
    let hash = app.db.query_string("SELECT post_password FROM {posts} WHERE ID=?1", &params![id]).unwrap_or_default();
    if hash.is_empty() || key.is_empty() || key.len() > 100 {
        return Err(KeyError::Invalid);
    }
    // The hash is checked first, so an old key and a wrong one cost the same.
    let ok = crate::users::check_password(key, &hash);
    if !ok {
        return Err(KeyError::Invalid);
    }
    if now() - ts_of(&r.modified_gmt) > KEY_TTL {
        return Err(KeyError::Expired);
    }
    // Only one confirmation wins if two arrive at once.
    let n = app.db.execute("UPDATE {posts} SET post_status='request-confirmed', post_password='' WHERE ID=?1 AND post_status='request-pending'", &params![id]).unwrap_or(0);
    if n == 0 {
        return Err(KeyError::Invalid);
    }
    app.db.update_meta(crate::db::MetaType::Post, id, "_wp_user_request_confirmed_timestamp", &now().to_string());
    crate::hooks::do_action(app, "user_request_action_confirmed", &[json!(id)]);
    // _wp_privacy_send_request_confirmation_notification()
    let what = if r.is_export() { "Export Personal Data" } else { "Erase Personal Data" };
    let manage = app.admin_url(if r.is_export() { "export-personal-data.php" } else { "erase-personal-data.php" });
    crate::mail::queue(
        app,
        &app.opt("admin_email"),
        &format!("[{}] Action Confirmed: {what}", app.blogname()),
        &format!(
            "Howdy,\n\nA user data privacy request has been confirmed on {}:\n\nUser: {}\nRequest: {what}\n\nYou can view and manage these data privacy requests here:\n\n{manage}\n",
            app.blogname(),
            r.email
        ),
        None,
    );
    Ok(Request { status: "request-confirmed".into(), ..r })
}

/// Requests waiting longer than a key works are marked failed (WordPress does this when the
/// requests screen loads).
fn expire_old_rows(app: &App) {
    let _ = app.db.execute(
        "UPDATE {posts} SET post_status='request-failed', post_password='' WHERE post_type='user_request' AND post_status='request-pending' AND post_modified_gmt<?1",
        &params![gmt(now() - KEY_TTL)],
    );
}

fn set_status_rows(app: &App, id: i64, status: &str) -> bool {
    if !STATUSES.iter().any(|(s, _)| *s == status) {
        return false;
    }
    let ok = app.db.execute("UPDATE {posts} SET post_status=?1 WHERE ID=?2 AND post_type='user_request'", &params![status, id]).unwrap_or(0) > 0;
    if ok && status == "request-completed" {
        app.db.update_meta(crate::db::MetaType::Post, id, "_wp_user_request_completed_timestamp", &now().to_string());
    }
    ok
}

fn delete_rows(app: &App, id: i64) -> bool {
    let ok = app.db.execute("DELETE FROM {posts} WHERE ID=?1 AND post_type='user_request'", &params![id]).unwrap_or(0) > 0;
    if ok {
        app.db.delete_all_meta(crate::db::MetaType::Post, id);
    }
    ok
}

// ------------------------------------------------------------------ export

pub struct Group {
    pub id: String,
    pub label: String,
    pub description: String,
    /// (item id, [(name, value)])
    pub items: Vec<(String, Vec<(String, String)>)>,
}

/// An administrator (by role or capability): their data is never erased through this tool.
fn is_admin(app: &App, uid: i64) -> bool {
    app.user_roles(uid).iter().any(|r| r == "administrator") || app.user_can(uid, "manage_options", None)
}

/// The personal data held for an email address: profile, comments, sessions, then plugins'.
pub fn collect(app: &App, email: &str) -> Vec<Group> {
    let mut groups = Vec::new();
    if let Some(u) = app.get_user_by("email", email) {
        // wp_user_personal_data_exporter(): the profile and allow-listed meta, never the
        // password hash or keys.
        let mut data = vec![
            ("User ID".to_string(), u.id.to_string()),
            ("User Login Name".into(), u.login.clone()),
            ("User Nice Name".into(), u.nicename.clone()),
            ("User Email".into(), u.email.clone()),
            ("User URL".into(), u.url.clone()),
            ("User Registration Date".into(), u.registered.clone()),
            ("User Display Name".into(), u.display_name.clone()),
        ];
        for (key, label) in PERSONAL_META {
            if let Some(v) = app.db.get_meta(crate::db::MetaType::User, u.id, key).filter(|v| !v.is_empty()) {
                data.push((label.to_string(), v));
            }
        }
        data.retain(|(_, v)| !v.is_empty());
        groups.push(Group { id: "user".into(), label: "User".into(), description: "User’s profile data.".into(), items: vec![(format!("user-{}", u.id), data)] });
        // Sessions: where and with what the account signed in, not the tokens.
        let sessions: Vec<(String, Vec<(String, String)>)> = app
            .sessions(u.id)
            .values()
            .enumerate()
            .map(|(i, s)| (format!("session-{}", i + 1), vec![("IP".to_string(), s["ip"].as_str().unwrap_or("").to_string()), ("User Agent".to_string(), s["ua"].as_str().unwrap_or("").to_string())]))
            .collect();
        if !sessions.is_empty() {
            groups.push(Group { id: "user-sessions".into(), label: "User Sessions".into(), description: "Browser and address of the account’s signed-in sessions.".into(), items: sessions });
        }
    }
    // wp_comments_personal_data_exporter(), a batch at a time.
    let mut comments = Vec::new();
    let mut links: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
    let mut after = 0i64;
    loop {
        let rows = app.db.rows(
            &format!("SELECT comment_ID, comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_agent, comment_date, comment_content FROM {{comments}} WHERE LOWER(comment_author_email)=?1 AND comment_ID>?2 ORDER BY comment_ID LIMIT {BATCH}"),
            &params![email.to_lowercase(), after],
        );
        for r in &rows {
            let (id, post) = (r.i64(0), r.i64(1));
            let link = links.entry(post).or_insert_with(|| app.get_post(post).map(|p| app.permalink(&p)).unwrap_or_default()).clone();
            let data: Vec<(String, String)> = [
                ("Comment Author", r.str(2)),
                ("Comment Author Email", r.str(3)),
                ("Comment Author URL", r.str(4)),
                ("Comment Author IP", r.str(5)),
                ("Comment Author User Agent", r.str(6)),
                ("Comment Date", r.str(7)),
                ("Comment Content", r.str(8)),
                ("Comment URL", if link.is_empty() { String::new() } else { format!("{link}#comment-{id}") }),
            ]
            .into_iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| (k.to_string(), v))
            .collect();
            comments.push((format!("comment-{id}"), data));
            after = id;
        }
        if (rows.len() as i64) < BATCH {
            break;
        }
    }
    if !comments.is_empty() {
        groups.push(Group { id: "comments".into(), label: "Comments".into(), description: "User’s comment data.".into(), items: comments });
    }
    plugin_items(app, email, &mut groups);
    groups
}

fn text(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    s.chars().take(PLUGIN_TEXT).collect()
}

/// What plugins add (`wp_privacy_personal_data_exporters`), checked and capped.
fn plugin_items(app: &App, email: &str, groups: &mut Vec<Group>) {
    if !app.hooks.has("wp_privacy_personal_data_exporters") {
        return;
    }
    let out = crate::hooks::apply_filters(app, "wp_privacy_personal_data_exporters", json!([]), &[json!(email)]);
    let Some(items) = out.as_array() else { return };
    for it in items.iter().take(PLUGIN_ITEMS) {
        let gid = text(&it["group_id"]);
        let Some(data) = it["data"].as_array() else { continue };
        if gid.is_empty() || ["user", "user-sessions", "comments"].contains(&gid.as_str()) {
            continue;
        }
        let data: Vec<(String, String)> = data.iter().take(200).filter_map(|d| Some((text(d.get("name")?), text(d.get("value")?)))).filter(|(n, _)| !n.is_empty()).collect();
        let item = (text(&it["item_id"]), data);
        match groups.iter_mut().find(|g| g.id == gid) {
            Some(g) => g.items.push(item),
            None => {
                let label = text(&it["group_label"]);
                groups.push(Group { label: if label.is_empty() { gid.clone() } else { label }, id: gid, description: text(&it["group_description"]), items: vec![item] })
            }
        }
    }
}

pub fn to_json(app: &App, email: &str, groups: &[Group]) -> Value {
    json!({
        "site": app.blogname(),
        "url": app.home_url("/"),
        "email": email,
        "generated": gmt(now()),
        "groups": groups.iter().map(|g| json!({
            "id": g.id,
            "label": g.label,
            "description": g.description,
            "items": g.items.iter().map(|(id, data)| json!({"id": id, "data": data.iter().map(|(n, v)| json!({"name": n, "value": v})).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

/// The readable copy: every value escaped, and no scripts allowed to run.
pub fn to_html(app: &App, email: &str, groups: &[Group]) -> String {
    let mut h = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\"><title>Personal Data Export</title><style>body{{font:14px/1.5 sans-serif;color:#1d2327;margin:2em}}table{{border-collapse:collapse;width:100%;margin:0 0 1.5em}}th,td{{border:1px solid #c3c4c7;padding:6px 8px;text-align:left;vertical-align:top}}th{{width:25%;background:#f6f7f7}}td{{white-space:pre-wrap;word-break:break-word}}</style></head><body><h1>Personal Data Export</h1><p>{} &middot; {} &middot; {}</p>",
        esc_html(&app.blogname()),
        esc_html(email),
        esc_html(&gmt(now()))
    );
    if groups.is_empty() {
        h.push_str("<p>No personal data was found for this email address.</p>");
    }
    for g in groups {
        h.push_str(&format!("<h2>{} <small>({})</small></h2>", esc_html(&g.label), g.items.len()));
        if !g.description.is_empty() {
            h.push_str(&format!("<p>{}</p>", esc_html(&g.description)));
        }
        for (_, data) in &g.items {
            h.push_str("<table>");
            for (n, v) in data {
                h.push_str(&format!("<tr><th>{}</th><td>{}</td></tr>", esc_html(n), esc_html(v)));
            }
            h.push_str("</table>");
        }
    }
    h.push_str("</body></html>");
    h
}

/// The export as a zip (export.json and index.html), built in memory.
pub fn export_zip(app: &App, email: &str) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let groups = collect(app, email);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).unix_permissions(0o600);
    zip.start_file("export.json", opts).map_err(|e| e.to_string())?;
    zip.write_all(&serde_json::to_vec_pretty(&to_json(app, email, &groups)).unwrap_or_default()).map_err(|e| e.to_string())?;
    zip.start_file("index.html", opts).map_err(|e| e.to_string())?;
    zip.write_all(to_html(app, email, &groups).as_bytes()).map_err(|e| e.to_string())?;
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

pub fn export_filename(email: &str) -> String {
    let slug: String = email.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    format!("personal-data-{}-{}.zip", slug.trim_matches('-'), chrono::Utc::now().format("%Y-%m-%d"))
}

// ------------------------------------------------------------------ erasure

#[derive(Debug, Default)]
pub struct Erased {
    pub removed: i64,
    pub retained: i64,
    pub messages: Vec<String>,
}

/// Erase (anonymize) what is held for an email address. Comments become "Anonymous" with no
/// email, address, browser or link; the allow-listed profile meta is removed; the account itself
/// stays. An administrator's data is kept and reported as retained.
pub fn erase(app: &App, email: &str) -> Result<Erased, String> {
    let email = clean_email(email).ok_or("Invalid email address.")?;
    let user = app.get_user_by("email", &email);
    let mut out = Erased::default();
    if let Some(u) = user.as_ref().filter(|u| is_admin(app, u.id)) {
        let comments = app.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE LOWER(comment_author_email)=?1", &params![email.to_lowercase()]);
        let meta = PERSONAL_META.iter().filter(|(k, _)| app.db.get_meta(crate::db::MetaType::User, u.id, k).is_some_and(|v| !v.is_empty())).count() as i64;
        out.retained = comments + meta;
        out.messages.push("This email address belongs to an administrator: their data was not erased.".into());
        return Ok(out);
    }
    app.db.transaction(|| {
        // wp_comments_personal_data_eraser(), a batch at a time.
        let mut after = 0i64;
        loop {
            let ids = app.db.col_i64(
                &format!("SELECT comment_ID FROM {{comments}} WHERE LOWER(comment_author_email)=?1 AND comment_ID>?2 ORDER BY comment_ID LIMIT {BATCH}"),
                &params![email.to_lowercase(), after],
            );
            let Some(&max) = ids.last() else { break };
            let list = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            out.removed += app.db.execute(
                &format!("UPDATE {{comments}} SET comment_author='Anonymous', comment_author_email='', comment_author_url='', comment_author_IP='0.0.0.0', comment_agent='', user_id=0 WHERE comment_ID IN ({list})"),
                &[],
            )? as i64;
            if (ids.len() as i64) < BATCH {
                break;
            }
            after = max;
        }
        if let Some(u) = &user {
            for (k, _) in PERSONAL_META {
                let n = app.db.execute("DELETE FROM {usermeta} WHERE user_id=?1 AND meta_key=?2", &params![u.id, *k])?;
                out.removed += n as i64;
            }
        }
        Ok(())
    })?;
    if let Some(u) = &user {
        // Where the account signed in from: kept as sessions (so nobody is signed out), without
        // the address and browser.
        let mut n = 0;
        app.update_sessions(u.id, |s| {
            for v in s.values_mut() {
                if v["ip"].as_str().is_some_and(|x| !x.is_empty()) || v["ua"].as_str().is_some_and(|x| !x.is_empty()) {
                    v["ip"] = json!("");
                    v["ua"] = json!("");
                    n += 1;
                }
            }
        });
        out.removed += n;
        out.messages.push("The user account itself was kept; remove it under Users if it should go too.".into());
    }
    if app.hooks.has("wp_privacy_personal_data_erasers") {
        let r = crate::hooks::apply_filters(app, "wp_privacy_personal_data_erasers", json!({"items_removed": 0, "items_retained": 0, "messages": []}), &[json!(email)]);
        out.removed += r["items_removed"].as_i64().unwrap_or(0).clamp(0, 1_000_000_000);
        out.retained += r["items_retained"].as_i64().unwrap_or(0).clamp(0, 1_000_000_000);
        if let Some(m) = r["messages"].as_array() {
            out.messages.extend(m.iter().take(50).filter_map(|x| x.as_str()).map(|x| x.chars().take(500).collect::<String>()));
        }
    }
    crate::pagecache::content_changed_by("personal data erased");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(app: &App, post: i64, email: &str, ip: &str) -> i64 {
        app.db
            .insert(
                "INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_approved, comment_agent, comment_type, comment_parent, user_id) VALUES (?1,'Jane Doe',?2,'https://jane.example',?3,'2026-01-01 00:00:00','2026-01-01 00:00:00','Nice post','1','Mozilla/5.0 Jane','comment',0,0)",
                &params![post, email, ip],
            )
            .unwrap()
    }

    fn post(app: &App) -> i64 {
        app.save_post(crate::posts::PostInput { title: Some("Hello".into()), status: Some("publish".into()), ..Default::default() }).unwrap()
    }

    #[test]
    fn request_bookkeeping_keeps_the_page_cache() {
        let app = crate::testsite::site("privacy-cache");
        let before = crate::pagecache::recent_reasons().len();
        let (id, _) = create(&app, "cache@example.com", EXPORT, true).unwrap();
        new_key(&app, id);
        set_status(&app, id, "request-completed");
        delete(&app, id);
        expire_old(&app);
        assert_eq!(crate::pagecache::recent_reasons().len(), before);
        // Content writes still count.
        app.db.execute("UPDATE {posts} SET post_title=post_title WHERE ID=?1", &crate::params![1]).ok();
    }

    #[test]
    fn request_lifecycle_and_keys() {
        let app = crate::testsite::site("privacy-life");
        assert!(create(&app, "not an email", EXPORT, true).is_err());
        assert!(create(&app, "a@b.example", "delete_everything", true).is_err());
        let (id, key) = create(&app, "Jane@Example.com", EXPORT, true).unwrap();
        let key = key.unwrap();
        let r = get(&app, id).unwrap();
        assert_eq!((r.status.as_str(), r.action.as_str(), r.email.as_str()), ("request-pending", EXPORT, "Jane@Example.com"));
        // The key is stored hashed.
        let stored = app.db.query_string("SELECT post_password FROM {posts} WHERE ID=?1", &params![id]).unwrap();
        assert!(!stored.contains(&key) && stored.starts_with("$wp"));
        // The same address and kind again: refused while open; the other kind is fine.
        assert!(create(&app, "jane@example.com", EXPORT, false).unwrap_err().contains("already exists"));
        let (erase_id, none) = create(&app, "jane@example.com", ERASE, false).unwrap();
        assert!(none.is_none());
        assert_eq!(get(&app, erase_id).unwrap().status, "request-confirmed");
        // A wrong key, then the right one.
        assert_eq!(confirm(&app, id, "wrong").unwrap_err(), KeyError::Invalid);
        assert_eq!(confirm(&app, id, "").unwrap_err(), KeyError::Invalid);
        assert_eq!(confirm(&app, id + 1000, &key).unwrap_err(), KeyError::Invalid);
        assert_eq!(confirm(&app, id, &key).unwrap().status, "request-confirmed");
        assert_eq!(get(&app, id).unwrap().status, "request-confirmed");
        assert!(app.db.query_string("SELECT post_password FROM {posts} WHERE ID=?1", &params![id]).unwrap().is_empty());
        // A key works once.
        assert_eq!(confirm(&app, id, &key).unwrap_err(), KeyError::Invalid);
        assert!(set_status(&app, id, "request-completed"));
        assert_eq!(get(&app, id).unwrap().status, "request-completed");
        assert!(!set_status(&app, id, "publish"));
        // Completed: a new request for the address may be made.
        assert!(create(&app, "jane@example.com", EXPORT, false).is_ok());
        // An expired key.
        let (old, key) = create(&app, "old@example.com", ERASE, true).unwrap();
        let key = key.unwrap();
        app.db.execute("UPDATE {posts} SET post_modified_gmt=?1 WHERE ID=?2", &params![gmt(now() - KEY_TTL - 60), old]).unwrap();
        assert_eq!(confirm(&app, old, &key).unwrap_err(), KeyError::Expired);
        expire_old(&app);
        assert_eq!(get(&app, old).unwrap().status, "request-failed");
        assert_eq!(confirm(&app, old, &key).unwrap_err(), KeyError::Invalid);
        // Resending makes a new key and the old one stops working.
        let fresh = new_key(&app, old);
        assert_eq!(get(&app, old).unwrap().status, "request-pending");
        assert_eq!(confirm(&app, old, &key).unwrap_err(), KeyError::Invalid);
        assert!(confirm(&app, old, &fresh).is_ok());
        assert!(delete(&app, old) && get(&app, old).is_none());
        // Requests aren't content: not a post type anyone can list.
        assert!(app.post_type("user_request").is_none());
    }

    #[test]
    fn export_has_the_data_and_no_secrets() {
        let app = crate::testsite::site("privacy-export");
        let uid = crate::testsite::user(&app, "jane", "subscriber");
        let email = "jane@example.com";
        app.db.update_meta(crate::db::MetaType::User, uid, "first_name", "Jane");
        app.db.update_meta(crate::db::MetaType::User, uid, "rp_2fa_secret", "TOTPSECRET123");
        app.db.update_meta(crate::db::MetaType::User, uid, "_application_passwords", "APPPASSHASH");
        let cookie = app.create_session(uid, false, "198.51.100.7", "JaneBrowser/1.0");
        let token = crate::util::url_decode(cookie.split(';').next().unwrap().split_once('=').unwrap().1).split('|').nth(2).unwrap().to_string();
        let p = post(&app);
        // More than one batch of comments.
        for _ in 0..(BATCH + 3) {
            comment(&app, p, email, "203.0.113.5");
        }
        comment(&app, p, "someone@else.example", "192.0.2.1");
        app.db.execute("UPDATE {users} SET user_activation_key='1700000000:RESETHASH' WHERE ID=?1", &params![uid]).unwrap();
        let pass_hash = app.get_user(uid).unwrap().pass;
        assert!(!pass_hash.is_empty());

        let groups = collect(&app, email);
        let json = serde_json::to_string(&to_json(&app, email, &groups)).unwrap();
        let html = to_html(&app, email, &groups);
        for out in [&json, &html] {
            assert!(out.contains("jane") && out.contains("Jane") && out.contains("198.51.100.7") && out.contains("JaneBrowser/1.0"));
            assert!(out.contains("Nice post") && out.contains("203.0.113.5"));
            for secret in [pass_hash.as_str(), token.as_str(), &crate::util::sha256_hex(token.as_bytes()), "TOTPSECRET123", "APPPASSHASH", "RESETHASH", "session_tokens", "someone@else.example"] {
                assert!(!out.contains(secret), "export leaks {secret}");
            }
        }
        let comments = groups.iter().find(|g| g.id == "comments").unwrap();
        assert_eq!(comments.items.len() as i64, BATCH + 3);
        // The zip holds both files.
        let zip = export_zip(&app, email).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        assert!(z.by_name("export.json").is_ok() && z.by_name("index.html").is_ok());
        // Values are escaped in the HTML copy.
        app.db.update_meta(crate::db::MetaType::User, uid, "description", "<script>alert(1)</script>");
        let html = to_html(&app, email, &collect(&app, email));
        assert!(!html.contains("<script>") && html.contains("&lt;script&gt;"));
    }

    #[test]
    fn erasure_anonymizes_and_keeps_the_account() {
        let app = crate::testsite::site("privacy-erase");
        let uid = crate::testsite::user(&app, "jane", "author");
        let email = "jane@example.com";
        app.db.update_meta(crate::db::MetaType::User, uid, "first_name", "Jane");
        app.db.update_meta(crate::db::MetaType::User, uid, "rp_admin_color", "blue");
        app.create_session(uid, false, "198.51.100.7", "JaneBrowser/1.0");
        let p = post(&app);
        let mine: Vec<i64> = (0..(BATCH + 2)).map(|_| comment(&app, p, email, "203.0.113.5")).collect();
        let other = comment(&app, p, "someone@else.example", "192.0.2.1");
        // The same address written differently (SQLite and Postgres compare case).
        let upper = comment(&app, p, "JANE@Example.com", "203.0.113.5");
        let r = erase(&app, email).unwrap();
        assert!(r.removed >= BATCH + 3 + 1 + 1, "{r:?}");
        assert_eq!(r.retained, 0);
        for id in [mine[0], *mine.last().unwrap(), upper] {
            let c = app.get_comment(id).unwrap();
            assert_eq!((c.author.as_str(), c.author_email.as_str(), c.author_url.as_str(), c.author_ip.as_str(), c.agent.as_str()), ("Anonymous", "", "", "0.0.0.0", ""));
            assert_eq!(c.content, "Nice post");
        }
        assert_eq!(app.get_comment(other).unwrap().author_email, "someone@else.example");
        // The account stays, without the personal meta; other settings stay.
        let u = app.get_user(uid).unwrap();
        assert_eq!(u.email, email);
        assert!(app.db.get_meta(crate::db::MetaType::User, uid, "first_name").is_none());
        assert_eq!(app.db.get_meta(crate::db::MetaType::User, uid, "rp_admin_color").as_deref(), Some("blue"));
        let s = app.sessions(uid);
        assert_eq!(s.len(), 1);
        assert!(s.values().all(|v| v["ip"] == "" && v["ua"] == ""));
        assert!(collect(&app, email).iter().all(|g| g.id != "comments"));
    }

    #[test]
    fn an_administrators_data_is_retained() {
        let app = crate::testsite::site("privacy-admin");
        let admin = app.get_user_by("login", "admin").unwrap();
        app.db.update_meta(crate::db::MetaType::User, admin.id, "first_name", "Boss");
        let p = post(&app);
        let c = comment(&app, p, &admin.email, "203.0.113.9");
        let r = erase(&app, &admin.email).unwrap();
        assert_eq!(r.removed, 0);
        assert!(r.retained >= 2, "{r:?}");
        assert!(r.messages.iter().any(|m| m.contains("administrator")));
        assert_eq!(app.get_comment(c).unwrap().author_email, admin.email);
        assert_eq!(app.db.get_meta(crate::db::MetaType::User, admin.id, "first_name").as_deref(), Some("Boss"));
    }

    #[test]
    fn emails_are_validated() {
        assert_eq!(clean_email("  a@b.example ").as_deref(), Some("a@b.example"));
        for bad in ["", "a", "a@b", "a b@c.example", "a@b.example\r\nBcc: x@y.z", "<a@b.example>", &format!("{}@b.example", "a".repeat(120))] {
            assert!(clean_email(bad).is_none(), "{bad}");
        }
    }
}
