//! A CDN in front of the site (Cloudflare): public pages may be kept at the edge, close to
//! visitors, and are purged there the moment something they show changes.
//!
//! * `rp_cdn_max_age` (seconds, 0 = off): anonymous pages the page cache may share carry
//!   `Cache-Control: public, max-age=0, s-maxage=N`; browsers always ask again, CDNs keep them.
//!   Pages for logged-in users, commenters or anything personal say `private, no-store`.
//! * `rp_cdn` (secret: plugins can't read it): `{"provider": "cloudflare", "zone": "…", "token":
//!   "<encrypted>"}`. When pages go stale (`pagecache::content_changed`), the whole zone cache
//!   is purged, at most every few seconds (changes in a burst are purged once).

use crate::app::App;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

pub const OPTION: &str = "rp_cdn";

/// Seconds CDNs may keep a public page (0: they aren't told they may).
pub fn max_age(app: &App) -> i64 {
    app.opt_i64("rp_cdn_max_age", 0).clamp(0, 30 * 86_400)
}

/// Cloudflare zone and API token, if set.
pub fn cloudflare(app: &App) -> Option<(String, String)> {
    let v = app.opt_json(OPTION);
    if v["provider"] != "cloudflare" {
        return None;
    }
    let zone = v["zone"].as_str().filter(|z| !z.is_empty())?.to_string();
    let token = crate::ai::decrypt(app, v["token"].as_str().unwrap_or(""))?;
    Some((zone, token))
}

pub fn save_cloudflare(app: &App, zone: &str, token: Option<&str>) {
    let mut v = app.opt_json(OPTION);
    if !v.is_object() {
        v = json!({});
    }
    v["provider"] = json!("cloudflare");
    v["zone"] = json!(zone.trim());
    if let Some(t) = token.filter(|t| !t.trim().is_empty()) {
        v["token"] = json!(crate::ai::encrypt(app, t.trim()));
    }
    app.update_option_json(OPTION, &v);
}

pub fn forget(app: &App) {
    app.delete_option(OPTION);
}

/// Is a CDN (Cloudflare) purge set up?
pub fn configured(app: &App) -> bool {
    cloudflare(app).is_some()
}

/// Purge everything in the zone now. Returns Cloudflare's answer as an error when it refuses.
pub fn purge_now(app: &App) -> Result<(), String> {
    let Some((zone, token)) = cloudflare(app) else { return Err("Cloudflare isn't set up.".into()) };
    if !zone.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("The zone ID looks wrong (32 letters and digits, from the zone's Overview page).".into());
    }
    let url = format!("https://api.cloudflare.com/client/v4/zones/{zone}/purge_cache");
    // Error answers are read here (Cloudflare explains them in the body).
    let resp = crate::util::public_http(15).post(&url).header("Authorization", &format!("Bearer {token}")).config().http_status_as_error(false).build().send_json(json!({"purge_everything": true}));
    let result = purge_answer(resp);
    app.update_option_json("rp_cdn_last", &json!({"at": chrono::Utc::now().timestamp(), "error": result.as_ref().err()}));
    result
}

/// Cloudflare's answer to a purge: its own message when it refuses.
fn purge_answer(resp: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<(), String> {
    match resp {
        Ok(r) if r.status().as_u16() < 400 => Ok(()),
        Ok(mut r) => {
            let code = r.status().as_u16();
            let body: Value = r.body_mut().read_json().unwrap_or(Value::Null);
            let msg = body["errors"][0]["message"].as_str().unwrap_or("").to_string();
            Err(format!("Cloudflare said {code}{}", if msg.is_empty() { String::new() } else { format!(": {msg}") }))
        }
        Err(e) => Err(format!("couldn't reach Cloudflare: {e}")),
    }
}

static PENDING: AtomicBool = AtomicBool::new(false);
static WORKER: std::sync::Once = std::sync::Once::new();

/// Pages went stale: purge the CDN soon (one purge for a burst of changes).
pub fn purged(app: &App) {
    if cloudflare(app).is_none() {
        return;
    }
    // A CGI process ends with the request: purge now rather than in a thread that won't live.
    if crate::cgi::is_plain() {
        if let Err(e) = purge_now(app) {
            crate::logs::warning("cdn", &format!("Purging Cloudflare failed: {e}"));
        }
        return;
    }
    PENDING.store(true, Ordering::SeqCst);
    let Some(app) = crate::ai::app_ref() else { return };
    WORKER.call_once(|| {
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if PENDING.swap(false, Ordering::SeqCst) {
                if let Err(e) = purge_now(&app) {
                    crate::logs::warning("cdn", &format!("Purging Cloudflare failed: {e}"));
                }
            }
        });
    });
}

/// The Cloudflare Cache Rule that matches what RustPress allows: anonymous visitors only, never
/// the admin, login, API or anyone carrying a RustPress cookie.
pub fn cloudflare_rule() -> String {
    format!(
        "(http.request.method eq \"GET\" and not starts_with(http.request.uri.path, \"/rp-admin\") and not starts_with(http.request.uri.path, \"/rp-json\") and not starts_with(http.request.uri.path, \"/rp-login\") and not starts_with(http.request.uri.path, \"/rp-cron\") and not http.cookie contains \"{}\" and not http.cookie contains \"rp_\" and not http.cookie contains \"rp-\")",
        crate::auth::LOGGED_IN_COOKIE
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn purge_errors_carry_cloudflares_message() {
        let (p, _) = crate::util::test_server("127.0.0.1", |n, _| match n {
            0 => "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".into(),
            1 => {
                let b = r#"{"errors":[{"message":"Authentication error"}]}"#;
                format!("HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
            }
            _ => "HTTP/1.1 500 Oops\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope".into(),
        });
        let send = || crate::util::http_agent(5).post(&format!("http://127.0.0.1:{p}/")).config().http_status_as_error(false).build().send_json(serde_json::json!({"purge_everything": true}));
        assert_eq!(super::purge_answer(send()), Ok(()));
        assert_eq!(super::purge_answer(send()), Err("Cloudflare said 403: Authentication error".into()));
        assert_eq!(super::purge_answer(send()), Err("Cloudflare said 500".into()));
        assert!(super::purge_answer(crate::util::http_agent(5).post("http://127.0.0.1:9/").send_json(1)).unwrap_err().starts_with("couldn't reach Cloudflare: "));
    }
}
