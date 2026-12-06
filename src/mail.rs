//! Outgoing email (wp_mail): password resets, comment notifications, plugins.
//!
//! Settings › Email chooses how mail leaves the site: SMTP (any provider: Gmail, SES, Mailgun,
//! Postmark…), the server's sendmail, or only the log (the default, so nothing is sent by
//! surprise). Every message passes the `wp_mail` filter; failures fire `wp_mail_failed`.

use crate::app::App;
use lettre::message::{header::ContentType, Attachment, Mailbox, Message, MultiPart, SinglePart};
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

/// One message. `html` adds an HTML part (the text part stays for mail apps without HTML; made
/// from the HTML when empty). Attachments are a plugin's private files, read when it is sent.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    /// Copies (comma-separated), as wp_mail's Cc: and Bcc: headers.
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
    /// (plugin slug, path in its private files)
    #[serde(default)]
    pub attachments: Vec<(String, String)>,
}

fn record(app: &App, to: &str, subject: &str, result: &Result<(), String>) {
    let mut log = app.opt_json("rp_mail_log").as_array().cloned().unwrap_or_default();
    log.insert(0, json!({"to": to, "subject": subject, "time": chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string(), "error": result.as_ref().err()}));
    log.truncate(25);
    app.update_option_json("rp_mail_log", &json!(log));
}

/// wp_mail(): send a plain-text message. `to` may hold several addresses separated by commas.
pub fn send(app: &App, to: &str, subject: &str, body: &str, reply_to: Option<&str>) -> Result<(), String> {
    send_mail(app, Mail { to: to.into(), subject: subject.into(), text: body.into(), reply_to: reply_to.map(String::from), ..Default::default() })
}

/// Send one message now (the `wp_mail` filter may change the recipients, subject and text).
pub fn send_mail(app: &App, mut m: Mail) -> Result<(), String> {
    let args = crate::hooks::apply_filters(
        app,
        "wp_mail",
        json!({"to": m.to, "subject": m.subject, "message": m.text, "html": m.html, "headers": m.reply_to.as_ref().map(|r| format!("Reply-To: {r}")).unwrap_or_default(), "cc": m.cc, "bcc": m.bcc}),
        &[],
    );
    if let Some(v) = args["to"].as_str() {
        m.to = v.to_string();
    }
    if let Some(v) = args["subject"].as_str() {
        m.subject = v.to_string();
    }
    if let Some(v) = args["message"].as_str() {
        m.text = v.to_string();
    }
    if let Some(v) = args["cc"].as_str() {
        m.cc = v.to_string();
    }
    if let Some(v) = args["bcc"].as_str() {
        m.bcc = v.to_string();
    }
    if args.get("html").is_some() {
        m.html = args["html"].as_str().filter(|h| !h.is_empty()).map(String::from);
    }
    let result = deliver(app, &m);
    if let Err(e) = &result {
        crate::hooks::do_action(app, "wp_mail_failed", &[json!({"message": e, "to": m.to, "subject": m.subject})]);
        app.log(&format!("email to {} failed: {e}", m.to));
    }
    record(app, &m.to, &m.subject, &result);
    result
}

// ------------------------------------------------------------------ queue

/// Wait before retry N (after the first failure: 1 min, 5 min, 30 min, 2 h), then give up.
const RETRY_AFTER: &[i64] = &[60, 300, 1800, 7200];
/// The job queue's name for mail (a core job: see queue.rs).
pub const JOB_HOOK: &str = "mail";

/// Queue a plain-text message (see `queue_mail`).
pub fn queue(app: &App, to: &str, subject: &str, body: &str, reply_to: Option<&str>) {
    queue_mail(app, Mail { to: to.into(), subject: subject.into(), text: body.into(), reply_to: reply_to.map(String::from), ..Default::default() });
}

/// Queue a message: it is sent in the background right away, retried if it fails, and kept in
/// the job queue so a restart doesn't lose it. Pages never wait for the mail server. The stored
/// message is encrypted: it can hold password-reset links, and the job list is shown in the admin.
pub fn queue_mail(app: &App, m: Mail) {
    if app.read_only() {
        // Read-only mode sends nothing: the queue couldn't be saved.
        crate::logs::warning("mail", "read-only mode: a message wasn't sent");
        return;
    }
    let payload = crate::ai::encrypt(app, &serde_json::to_string(&m).unwrap_or_default());
    let job = crate::queue::NewJob {
        source: crate::wpmigrate::finish::JOB_SOURCE.into(),
        hook: JOB_HOOK.into(),
        args: vec![json!(payload)],
        attempts: RETRY_AFTER.len() as i64 + 1,
        backoff: RETRY_AFTER.to_vec(),
        timeout: 120,
        ..Default::default()
    };
    if let Err(e) = crate::queue::push(app, job) {
        app.log(&format!("email to {} couldn't be queued ({e}); sending it now", m.to));
        let _ = send_mail(app, m);
        return;
    }
    crate::queue::kick(app);
}

/// The plain-text part of an HTML message: tags gone, entities decoded, at most one blank line.
fn html_to_text(html: &str) -> String {
    let t = crate::util::decode_entities(&crate::util::strip_tags(html));
    let mut out = String::new();
    let mut blank = 0;
    for line in t.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")) {
        if line.is_empty() {
            blank += 1;
            if blank > 1 || out.is_empty() {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// The job: decrypt and send (an error makes the queue retry it with the backoff above).
pub fn run_job(app: &App, args: &[Value]) -> Result<(), String> {
    let plain = args.first().and_then(|a| a.as_str()).and_then(|a| crate::ai::decrypt(app, a)).ok_or("The queued message can't be read (the site's key changed).")?;
    let m: Mail = serde_json::from_str(&plain).map_err(|e| e.to_string())?;
    send_mail(app, m)
}

/// A queued message's recipient and subject, for the Email screen.
pub fn job_summary(app: &App, args: &str) -> Option<(String, String)> {
    let args: Vec<Value> = serde_json::from_str(args).ok()?;
    let m: Mail = serde_json::from_str(&crate::ai::decrypt(app, args.first()?.as_str()?)?).ok()?;
    Some((m.to, m.subject))
}

/// Messages queued by an older version (one stored list) move to the job queue.
pub fn process_queue(app: &App) -> usize {
    if app.read_only() {
        return 0;
    }
    let old = app.opt_json("rp_mail_queue");
    let Some(list) = old.as_array().filter(|l| !l.is_empty()) else { return 0 };
    let n = list.len();
    for m in list {
        queue_mail(
            app,
            Mail {
                to: m["to"].as_str().unwrap_or("").into(),
                subject: m["subject"].as_str().unwrap_or("").into(),
                text: m["body"].as_str().unwrap_or("").into(),
                reply_to: m["reply_to"].as_str().map(String::from),
                ..Default::default()
            },
        );
    }
    app.delete_option("rp_mail_queue");
    n
}

/// “Retry now”: failed and waiting messages become due, then a worker sends them.
pub fn process_queue_now(app: &App) -> usize {
    let n = app
        .db
        .execute(
            "UPDATE {job_queue} SET status = 'pending', attempts = CASE WHEN status = 'failed' THEN 0 ELSE attempts END, available_at = 0, finished_at = 0 WHERE source = ? AND hook = ? AND status IN ('pending', 'failed')",
            &[crate::db::Val::Text(crate::wpmigrate::finish::JOB_SOURCE.into()), crate::db::Val::Text(JOB_HOOK.into())],
        )
        .unwrap_or(0);
    crate::queue::work(app);
    n as usize
}

pub fn send_later(app: &App, to: String, subject: String, body: String) {
    queue(app, &to, &subject, &body, None);
}

/// The message as it goes out: sender from the settings, recipients, text, HTML, attachments.
fn build_message(app: &App, s: &Value, m: &Mail) -> Result<Message, String> {
    let (to, subject, body, reply_to) = (m.to.as_str(), m.subject.as_str(), m.text.as_str(), m.reply_to.as_deref());
    let from_email = s["from_email"].as_str().filter(|e| e.contains('@')).map(String::from).unwrap_or_else(|| format!("rustpress@{}", site_host(app)));
    let from_name = s["from_name"].as_str().filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| app.blogname());
    let from_email = crate::hooks::filter_str(app, "wp_mail_from", &from_email, &[]);
    let from_name = crate::hooks::filter_str(app, "wp_mail_from_name", &from_name, &[]);
    let from: Mailbox = format!("{} <{}>", from_name.replace(['<', '>', '"'], ""), from_email).parse().map_err(|e| format!("Invalid sender address: {e}"))?;
    let mut b = Message::builder().from(from).subject(subject);
    let mut any = false;
    for addr in to.split(',').map(|a| a.trim()).filter(|a| !a.is_empty()) {
        b = b.to(addr.parse::<Mailbox>().map_err(|e| format!("Invalid recipient “{addr}”: {e}"))?);
        any = true;
    }
    if !any {
        return Err("No recipient.".into());
    }
    for addr in m.cc.split(',').map(|a| a.trim()).filter(|a| !a.is_empty()) {
        b = b.cc(addr.parse::<Mailbox>().map_err(|e| format!("Invalid Cc “{addr}”: {e}"))?);
    }
    for addr in m.bcc.split(',').map(|a| a.trim()).filter(|a| !a.is_empty()) {
        b = b.bcc(addr.parse::<Mailbox>().map_err(|e| format!("Invalid Bcc “{addr}”: {e}"))?);
    }
    if let Some(r) = reply_to {
        if let Ok(m) = r.parse::<Mailbox>() {
            b = b.reply_to(m);
        }
    }
    // Plain text alone, or text and HTML as alternatives, with any attachments around them.
    let text = if body.is_empty() { m.html.as_deref().map(html_to_text).unwrap_or_default() } else { body.to_string() };
    let msg = if m.html.is_none() && m.attachments.is_empty() {
        b.header(ContentType::TEXT_PLAIN).body(text).map_err(|e| e.to_string())?
    } else {
        let content = match &m.html {
            Some(h) => MultiPart::alternative_plain_html(text, h.clone()),
            None => MultiPart::mixed().singlepart(SinglePart::plain(text)),
        };
        let mut all = MultiPart::mixed().multipart(content);
        let mut total = 0usize;
        for (slug, path) in m.attachments.iter().take(10) {
            let (name, ctype, bytes) = crate::plugins::files::attachment(app, slug, path)?;
            total += bytes.len();
            if total > 20 << 20 {
                return Err("Attachments add up to more than 20 MB.".into());
            }
            let ct = ContentType::parse(&ctype).unwrap_or(ContentType::parse("application/octet-stream").unwrap());
            all = all.singlepart(Attachment::new(name).body(bytes, ct));
        }
        b.multipart(all).map_err(|e| e.to_string())?
    };
    Ok(msg)
}

fn deliver(app: &App, m: &Mail) -> Result<(), String> {
    let (to, subject, body) = (m.to.as_str(), m.subject.as_str(), m.text.as_str());
    let s = settings(app);
    let mode = s["mode"].as_str().unwrap_or("log");
    if mode == "log" {
        // Never the body: it can hold password-reset links and other one-time keys, and logs are
        // read by agents and copied to the host's error log.
        app.log(&format!(
            "email (not sent — Settings › Email is set to log only) to {to}: {subject} ({} characters; the text isn't logged)",
            body.chars().count() + m.html.as_ref().map_or(0, |h| h.chars().count())
        ));
        return Ok(());
    }
    let msg = build_message(app, &s, m)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// HTML and attachments go out as MIME parts; a queued message is stored encrypted, sent by
    /// the job queue, and messages from the old stored list move over.
    #[test]
    fn html_attachments_and_the_job_queue() {
        let app = crate::testsite::site("mail-jobs");
        let dir = crate::plugins::files::dir(&app, "zz-mail").unwrap();
        std::fs::create_dir_all(dir.join("invoices")).unwrap();
        std::fs::write(dir.join("invoices/7.pdf"), b"%PDF-1.4 test").unwrap();
        let m = Mail {
            to: "a@example.com".into(),
            subject: "Order 7".into(),
            html: Some("<p>Thanks <b>Ann</b></p>".into()),
            attachments: vec![("zz-mail".into(), "invoices/7.pdf".into())],
            ..Default::default()
        };
        let raw = String::from_utf8_lossy(&build_message(&app, &json!({}), &m).unwrap().formatted()).to_string();
        assert!(raw.contains("multipart/alternative") && raw.contains("text/html") && raw.contains("Thanks Ann") && raw.contains("7.pdf") && raw.contains("application/pdf"), "{raw}");
        let missing = Mail { attachments: vec![("zz-mail".into(), "invoices/8.pdf".into())], ..m.clone() };
        assert!(build_message(&app, &json!({}), &missing).is_err());
        // Cc shows in the message; Bcc goes in the envelope only.
        let copies = Mail { cc: "c@example.com".into(), bcc: "boss@example.com".into(), ..m.clone() };
        let built = build_message(&app, &json!({}), &copies).unwrap();
        let raw = String::from_utf8_lossy(&built.formatted()).to_string();
        assert!(raw.contains("Cc: c@example.com") && !raw.contains("boss@example.com"), "{raw}");
        assert!(built.envelope().to().iter().any(|a| a.to_string() == "boss@example.com"));
        assert!(crate::plugins::files::attachment(&app, "zz-mail", "../secret").is_err());

        queue_mail(&app, Mail { to: "b@example.com".into(), subject: "Reset".into(), text: "secret-link-123".into(), ..Default::default() });
        let stored: Vec<String> = app.db.rows("SELECT args FROM {job_queue} WHERE hook = 'mail'", &[]).iter().map(|r| r.str(0)).collect();
        assert!(!stored.is_empty() && stored.iter().all(|a| !a.contains("secret-link") && !a.contains("b@example.com")), "stored encrypted");
        crate::queue::work(&app);
        let log = app.opt_json("rp_mail_log");
        assert!(log.to_string().contains("Reset"), "sent by the queue: {log}");
        app.update_option_json("rp_mail_queue", &json!([{"to": "c@example.com", "subject": "Old", "body": "x"}]));
        assert_eq!(process_queue(&app), 1);
        crate::queue::work(&app);
        assert!(app.opt_json("rp_mail_queue").is_null() || app.opt_json("rp_mail_queue").as_array().is_none_or(|a| a.is_empty()));
        assert!(app.opt_json("rp_mail_log").to_string().contains("Old"));
        // A large HTML message (a shop's order email) still waits in the queue, not in the request.
        let before = app.db.query_i64("SELECT COUNT(*) FROM {job_queue} WHERE hook = 'mail'", &[]);
        queue_mail(&app, Mail { to: "d@example.com".into(), subject: "Big".into(), html: Some(format!("<table>{}</table>", "<tr><td>Item &amp; more</td></tr>".repeat(4000))), ..Default::default() });
        assert_eq!(app.db.query_i64("SELECT COUNT(*) FROM {job_queue} WHERE hook = 'mail'", &[]), before + 1, "queued");
        assert_eq!(html_to_text("<p>Tom &amp; Jerry&#8217;s</p>\n\n\n\n<p>  two   words </p>"), "Tom & Jerry\u{2019}s\n\ntwo words");
        let _ = std::fs::remove_dir_all(dir);
    }
}
