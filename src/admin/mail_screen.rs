//! Settings › Email: how the site sends mail, a test message, the queue and recent mail.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};
use serde_json::json;

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-mail") {
            return expired(app);
        }
        let p = &s.req.post;
        match p.str("do").as_str() {
            "save" => {
                let mut v = crate::mail::settings(app);
                let mode = p.str("mode");
                v["mode"] = json!(if ["log", "smtp", "sendmail"].contains(&mode.as_str()) { mode } else { "log".into() });
                for k in ["host", "encryption", "username", "from_email", "from_name"] {
                    v[k] = json!(p.str(k).trim());
                }
                v["port"] = json!(p.str("port").trim().parse::<u64>().ok());
                // An empty password field keeps the saved one.
                if !p.str("password").is_empty() {
                    v["password"] = json!(crate::ai::encrypt(app, &p.str("password")));
                }
                app.update_option_json("rp_mail", &v);
                msg = notice("success", "Email settings saved.");
            }
            "test" => {
                let to = p.str("to");
                let to = if to.trim().is_empty() { app.get_user(s.uid).map(|u| u.email).unwrap_or_default() } else { to };
                // The test is sent right away (not queued) so you see the result.
                msg = match crate::mail::send(
                    app,
                    &to,
                    &format!("[{}] Test email", app.blogname()),
                    &format!("This is a test email from {} ({}).\n\nIf you received it, email is working.\n", app.blogname(), app.home_url("/")),
                    None,
                ) {
                    Ok(()) if crate::mail::mode(app) == "log" => notice("warning", "Email is set to “log only”: the test was written to the server log, not sent."),
                    Ok(()) => notice("success", &format!("Test email sent to {}.", esc_html(&to))),
                    Err(e) => notice("error", &format!("<b>Sending failed:</b> {}", esc_html(&e))),
                };
            }
            "retry" => msg = notice("success", &format!("Sent {} queued message(s).", crate::mail::process_queue_now(app))),
            _ => {}
        }
    }
    let v = crate::mail::settings(app);
    let mode = v["mode"].as_str().unwrap_or("log").to_string();
    let val = |k: &str| esc_attr(v[k].as_str().unwrap_or(""));
    let checked = |m: &str| if mode == m { " checked" } else { "" };
    let enc = v["encryption"].as_str().unwrap_or("starttls").to_string();
    let enc_opt = |e: &str, l: &str| format!("<option value=\"{e}\"{}>{l}</option>", if enc == e { " selected" } else { "" });
    let has_sendmail = std::path::Path::new("/usr/sbin/sendmail").exists() || std::path::Path::new("/usr/bin/sendmail").exists();
    // Waiting and failed messages in the job queue (recipient and subject decrypted for the owner).
    let queue: Vec<serde_json::Value> = app
        .db
        .rows(
            "SELECT args, attempts, error, status FROM {job_queue} WHERE source = ? AND hook = ? AND status IN ('pending', 'running', 'failed') ORDER BY id LIMIT 100",
            &[crate::db::Val::Text(crate::wpmigrate::finish::JOB_SOURCE.into()), crate::db::Val::Text(crate::mail::JOB_HOOK.into())],
        )
        .into_iter()
        .map(|r| {
            let (to, subject) = crate::mail::job_summary(app, &r.str(0)).unwrap_or_default();
            serde_json::json!({"to": to, "subject": subject, "attempts": r.i64(1), "last_error": if r.str(3) == "failed" { format!("Gave up: {}", r.str(2)) } else { r.str(2) }})
        })
        .collect();
    let log = app.opt_json("rp_mail_log").as_array().cloned().unwrap_or_default();
    let queue_html = if queue.is_empty() {
        "<p>The queue is empty.</p>".to_string()
    } else {
        format!(
            "<table class=\"wp-list-table\"><thead><tr><th>To</th><th>Subject</th><th>Tries</th><th>Last error</th></tr></thead><tbody>{}</tbody></table><form method=\"post\" style=\"margin-top:8px\">{}<input type=\"hidden\" name=\"do\" value=\"retry\"><button class=\"button\">Retry now</button></form>",
            queue.iter().map(|m| format!("<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>", esc_html(m["to"].as_str().unwrap_or("")), esc_html(m["subject"].as_str().unwrap_or("")), m["attempts"], esc_html(m["last_error"].as_str().unwrap_or("")))).collect::<String>(),
            s.nonce_field("rp-mail")
        )
    };
    let log_html: String = log
        .iter()
        .map(|m| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc_html(m["time"].as_str().unwrap_or("")),
                esc_html(m["to"].as_str().unwrap_or("")),
                esc_html(m["subject"].as_str().unwrap_or("")),
                m["error"].as_str().map(|e| format!("<span style=\"color:var(--rp-error)\">{}</span>", esc_html(e))).unwrap_or_else(|| "sent".into())
            )
        })
        .collect();
    let body = format!(
        r#"<div class="wrap"><h1>Email</h1><hr class="wp-header-end">{msg}
<form method="post">{nonce}<input type="hidden" name="do" value="save"><table class="form-table">
<tr><th>Send email with</th><td>
<label><input type="radio" name="mode" value="smtp"{c_smtp}> An SMTP server <span class="description">(Gmail, Outlook, Amazon SES, Mailgun, Postmark, your host…)</span></label><br>
<label><input type="radio" name="mode" value="sendmail"{c_send}{dis_send}> This server's sendmail{send_note}</label><br>
<label><input type="radio" name="mode" value="log"{c_log}> Don't send — write messages to the server log</label></td></tr>
<tr><th><label for="host">SMTP server</label></th><td><input name="host" id="host" type="text" class="regular-text" value="{host}" placeholder="smtp.example.com"> <label>Port <input name="port" type="number" style="width:90px" value="{port}" placeholder="587"></label></td></tr>
<tr><th>Encryption</th><td><select name="encryption">{enc_starttls}{enc_tls}{enc_none}</select> <span class="description">STARTTLS uses port 587; TLS uses 465.</span></td></tr>
<tr><th><label for="username">Username</label></th><td><input name="username" id="username" type="text" class="regular-text" value="{user}" autocomplete="off"></td></tr>
<tr><th><label for="password">Password</label></th><td><input name="password" id="password" type="password" class="regular-text" autocomplete="new-password" placeholder="{pw_ph}"> <span class="description">Stored encrypted. Leave empty to keep the saved one.</span></td></tr>
<tr><th><label for="from_email">From address</label></th><td><input name="from_email" id="from_email" type="email" class="regular-text" value="{from_email}" placeholder="hello@yourdomain.com"></td></tr>
<tr><th><label for="from_name">From name</label></th><td><input name="from_name" id="from_name" type="text" class="regular-text" value="{from_name}" placeholder="{site}"></td></tr>
</table><p class="submit"><button class="button button-primary">Save Changes</button></p></form>
<h2>Send a test email</h2><form method="post">{nonce}<input type="hidden" name="do" value="test"><input type="email" name="to" class="regular-text" placeholder="{me}"> <button class="button">Send test</button></form>
<h2>Queue</h2><p class="description">Mail is queued and sent in the background, so pages never wait for the mail server. Failed messages are retried after 1, 5 and 30 minutes and 2 hours.</p>{queue_html}
<h2>Recent mail</h2><table class="wp-list-table"><thead><tr><th>When (UTC)</th><th>To</th><th>Subject</th><th>Result</th></tr></thead><tbody>{log_rows}</tbody></table></div>"#,
        nonce = s.nonce_field("rp-mail"),
        c_smtp = checked("smtp"),
        c_send = checked("sendmail"),
        c_log = checked("log"),
        dis_send = if has_sendmail { "" } else { " disabled" },
        send_note = if has_sendmail { "" } else { " <span class=\"description\">(not installed)</span>" },
        host = val("host"),
        port = v["port"].as_u64().map(|p| p.to_string()).unwrap_or_default(),
        enc_starttls = enc_opt("starttls", "STARTTLS"),
        enc_tls = enc_opt("tls", "TLS"),
        enc_none = enc_opt("none", "None (local relay only)"),
        user = val("username"),
        pw_ph = if v["password"].as_str().is_some_and(|p| !p.is_empty()) { "•••••••• (saved)" } else { "" },
        from_email = val("from_email"),
        from_name = val("from_name"),
        site = esc_attr(&app.blogname()),
        me = esc_attr(&app.get_user(s.uid).map(|u| u.email).unwrap_or_default()),
        log_rows = if log_html.is_empty() { "<tr><td colspan=\"4\">Nothing sent yet.</td></tr>".to_string() } else { log_html },
    );
    page(s, "Email", "options-mail.php", &body)
}
