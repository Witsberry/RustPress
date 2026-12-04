//! Outgoing email (wp_mail): password resets, comment notifications, plugins.
//!
//! Settings › Email chooses how mail leaves the site: SMTP (any provider: Gmail, SES, Mailgun,
//! Postmark…), the server's sendmail, or only the log (the default, so nothing is sent by
//! surprise). Every message passes the `wp_mail` filter; failures fire `wp_mail_failed`.

use crate::app::App;
use lettre::message::{header::ContentType, Mailbox, Message};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{SendmailTransport, SmtpTransport, Transport};
use serde_json::{json, Value};

pub fn settings(app: &App) -> Value {
    let v = app.opt_json("rp_mail");
    if v.is_object() {
        v
    } else {
        json!({"mode": "log"})
    }
}

pub fn mode(app: &App) -> String {
    settings(app)["mode"].as_str().unwrap_or("log").to_string()
}

fn site_host(app: &App) -> String {
    let home = app.opt("home");
    let h = home.split("://").nth(1).unwrap_or(&home).split(['/', ':']).next().unwrap_or("localhost").to_string();
    if h.is_empty() {
        "localhost".into()
    } else {
        h
    }
}

fn record(app: &App, to: &str, subject: &str, result: &Result<(), String>) {
    let mut log = app.opt_json("rp_mail_log").as_array().cloned().unwrap_or_default();
    log.insert(0, json!({"to": to, "subject": subject, "time": chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string(), "error": result.as_ref().err()}));
    log.truncate(25);
    app.update_option_json("rp_mail_log", &json!(log));
}

/// wp_mail(): send a plain-text message. `to` may hold several addresses separated by commas.
pub fn send(app: &App, to: &str, subject: &str, body: &str, reply_to: Option<&str>) -> Result<(), String> {
    let args = crate::hooks::apply_filters(app, "wp_mail", json!({"to": to, "subject": subject, "message": body, "headers": reply_to.map(|r| format!("Reply-To: {r}")).unwrap_or_default()}), &[]);
    let to = args["to"].as_str().unwrap_or(to).to_string();
    let subject = args["subject"].as_str().unwrap_or(subject).to_string();
    let body = args["message"].as_str().unwrap_or(body).to_string();
    let result = deliver(app, &to, &subject, &body, reply_to);
    if let Err(e) = &result {
        crate::hooks::do_action(app, "wp_mail_failed", &[json!({"message": e, "to": to, "subject": subject})]);
        app.log(&format!("email to {to} failed: {e}"));
    }
    record(app, &to, &subject, &result);
    result
}

// ------------------------------------------------------------------ queue

/// Held briefly while the stored queue is read or written.
static STORE_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
/// Held by the one run that is sending (others skip).
static SEND_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
/// Wait before retry N (after the first failure: 1 min, 5 min, 30 min, 2 h), then give up.
const RETRY_AFTER: &[i64] = &[60, 300, 1800, 7200];

/// Queue a message: it is sent in the background right away, retried if it fails, and kept in
/// the database so a restart doesn't lose it. Pages never wait for the mail server.
pub fn queue(app: &App, to: &str, subject: &str, body: &str, reply_to: Option<&str>) {
    if app.read_only() {
        // Read-only mode sends nothing: the queue couldn't be saved, so what is in it would be
        // sent again on every try.
        crate::logs::warning("mail", "read-only mode: a message wasn't sent");
        return;
    }
    {
        let _g = STORE_LOCK.lock();
        let mut q = app.opt_json("rp_mail_queue").as_array().cloned().unwrap_or_default();
        q.push(json!({"id": crate::util::random_token(10), "to": to, "subject": subject, "body": body, "reply_to": reply_to, "attempts": 0, "next_try": 0}));
        app.update_option_json("rp_mail_queue", &json!(q));
    }
    match crate::ai::app_ref() {
        Some(a) => {
            std::thread::spawn(move || {
                process_queue(&a);
            });
        }
        None => {
            process_queue(app);
        }
    }
}

/// Send what is due in the queue (called right after queueing and by the cron runner).
/// Keeps going while new messages arrive during a run, so none wait for the next cron tick.
pub fn process_queue(app: &App) -> usize {
    if app.read_only() {
        return 0;
    }
    let Some(_g) = SEND_LOCK.try_lock() else { return 0 };
    let mut total = 0;
    for _ in 0..10 {
        let n = process_once(app);
        total += n;
        let now = chrono::Utc::now().timestamp();
        let due = app.opt_json("rp_mail_queue").as_array().is_some_and(|q| q.iter().any(|m| m["next_try"].as_i64().unwrap_or(0) <= now));
        if n == 0 || !due {
            break;
        }
    }
    total
}

fn process_once(app: &App) -> usize {
    let now = chrono::Utc::now().timestamp();
    let q = app.opt_json("rp_mail_queue").as_array().cloned().unwrap_or_default();
    if q.is_empty() {
        return 0;
    }
    let snapshot: Vec<String> = q.iter().map(|m| m["id"].as_str().unwrap_or("").to_string()).collect();
    let mut keep = Vec::new();
    let mut sent = 0;
    for mut m in q {
        if m["next_try"].as_i64().unwrap_or(0) > now {
            keep.push(m);
            continue;
        }
        let r = send(app, m["to"].as_str().unwrap_or(""), m["subject"].as_str().unwrap_or(""), m["body"].as_str().unwrap_or(""), m["reply_to"].as_str());
        match r {
            Ok(()) => sent += 1,
            Err(e) => {
                let attempts = m["attempts"].as_u64().unwrap_or(0) as usize;
                if attempts < RETRY_AFTER.len() {
                    m["attempts"] = json!(attempts + 1);
                    m["next_try"] = json!(now + RETRY_AFTER[attempts]);
                    m["last_error"] = json!(e);
                    keep.push(m);
                } else {
                    app.log(&format!("email to {} given up after {} attempts: {e}", m["to"].as_str().unwrap_or(""), attempts + 1));
                }
            }
        }
    }
    // Keep what this run left for later, plus anything queued while it was sending.
    let _s = STORE_LOCK.lock();
    let current = app.opt_json("rp_mail_queue").as_array().cloned().unwrap_or_default();
    let mut out = keep;
    out.extend(current.into_iter().filter(|m| !snapshot.contains(&m["id"].as_str().unwrap_or("").to_string())));
    app.update_option_json("rp_mail_queue", &json!(out));
    sent
}

/// “Retry now”: make every queued message due, then send.
pub fn process_queue_now(app: &App) -> usize {
    {
        let _s = STORE_LOCK.lock();
        let mut q = app.opt_json("rp_mail_queue").as_array().cloned().unwrap_or_default();
        for m in q.iter_mut() {
            m["next_try"] = json!(0);
        }
        app.update_option_json("rp_mail_queue", &json!(q));
    }
    process_queue(app)
}

pub fn send_later(app: &App, to: String, subject: String, body: String) {
    queue(app, &to, &subject, &body, None);
}

fn deliver(app: &App, to: &str, subject: &str, body: &str, reply_to: Option<&str>) -> Result<(), String> {
    let s = settings(app);
    let mode = s["mode"].as_str().unwrap_or("log");
    if mode == "log" {
        // Never the body: it can hold password-reset links and other one-time keys, and logs are
        // read by agents and copied to the host's error log.
        app.log(&format!("email (not sent — Settings › Email is set to log only) to {to}: {subject} ({} characters; the text isn't logged)", body.chars().count()));
        return Ok(());
    }
    let from_email = s["from_email"].as_str().filter(|e| e.contains('@')).map(String::from).unwrap_or_else(|| format!("rustpress@{}", site_host(app)));
    let from_name = s["from_name"].as_str().filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| app.blogname());
    let from_email = crate::hooks::filter_str(app, "wp_mail_from", &from_email, &[]);
    let from_name = crate::hooks::filter_str(app, "wp_mail_from_name", &from_name, &[]);
    let from: Mailbox = format!("{} <{}>", from_name.replace(['<', '>', '"'], ""), from_email).parse().map_err(|e| format!("Invalid sender address: {e}"))?;
    let mut b = Message::builder().from(from).subject(subject).header(ContentType::TEXT_PLAIN);
    let mut any = false;
    for addr in to.split(',').map(|a| a.trim()).filter(|a| !a.is_empty()) {
        b = b.to(addr.parse::<Mailbox>().map_err(|e| format!("Invalid recipient “{addr}”: {e}"))?);
        any = true;
    }
    if !any {
        return Err("No recipient.".into());
    }
    if let Some(r) = reply_to {
        if let Ok(m) = r.parse::<Mailbox>() {
            b = b.reply_to(m);
        }
    }
    let msg = b.body(body.to_string()).map_err(|e| e.to_string())?;
    match mode {
        "sendmail" => SendmailTransport::new().send(&msg).map(|_| ()).map_err(|e| format!("sendmail: {e}")),
        "smtp" => {
            let host = s["host"].as_str().unwrap_or("").trim();
            if host.is_empty() {
                return Err("No SMTP server set in Settings › Email.".into());
            }
            let port = s["port"].as_u64().map(|p| p as u16);
            let mut t = match s["encryption"].as_str().unwrap_or("starttls") {
                "tls" => SmtpTransport::relay(host).map_err(|e| e.to_string())?,
                "none" => SmtpTransport::builder_dangerous(host),
                _ => SmtpTransport::starttls_relay(host).map_err(|e| e.to_string())?,
            };
            if let Some(p) = port {
                t = t.port(p);
            }
            let user = s["username"].as_str().unwrap_or("");
            if !user.is_empty() {
                let pass = crate::ai::decrypt(app, s["password"].as_str().unwrap_or("")).unwrap_or_default();
                t = t.credentials(Credentials::new(user.to_string(), pass));
            }
            t.timeout(Some(std::time::Duration::from_secs(20))).build().send(&msg).map(|_| ()).map_err(|e| format!("SMTP: {e}"))
        }
        other => Err(format!("Unknown email mode “{other}”.")),
    }
}

// ------------------------------------------------------------------ core notifications

/// New comment: tell the post author (comments_notify) or, when it waits for approval, the
/// site admin (moderation_notify) — like wp_notify_postauthor / wp_notify_moderator.
pub fn comment_notice(app: &App, comment_id: i64) {
    let Some(c) = app.get_comment(comment_id) else { return };
    let Some(p) = app.get_post(c.post_id) else { return };
    let title = crate::util::strip_tags(&app.the_title(&p));
    let admin = app.opt("admin_email");
    if c.approved == "0" {
        if app.opt("moderation_notify") == "1" && !admin.is_empty() {
            send_later(
                app,
                admin,
                format!("[{}] Please moderate: “{}”", app.blogname(), title),
                format!(
                    "A new comment on “{title}” is waiting for your approval.\n\nAuthor: {} ({})\n\n{}\n\nApprove or delete it: {}\n",
                    c.author,
                    c.author_email,
                    crate::util::strip_tags(&c.content),
                    app.admin_url("edit-comments.php?comment_status=moderated")
                ),
            );
        }
    } else if c.approved == "1" && app.opt("comments_notify") == "1" {
        if let Some(author) = app.get_user(p.author) {
            if !author.email.is_empty() && author.email != c.author_email {
                send_later(
                    app,
                    author.email.clone(),
                    format!("[{}] Comment: “{}”", app.blogname(), title),
                    format!(
                        "New comment on your post “{title}”.\n\nAuthor: {}\n\n{}\n\nYou can see all comments on this post here: {}#comments\n",
                        c.author,
                        crate::util::strip_tags(&c.content),
                        app.permalink(&p)
                    ),
                );
            }
        }
    }
}
