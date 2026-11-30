//! Cross-site request forgery protection for plugin endpoints and the site's forms, inspired by
//! Laravel's VerifyCsrfToken middleware.
//!
//! Every request that can change something (POST, PUT, PATCH, DELETE) to a plugin's public
//! address, a plugin's admin-ajax action, a plugin's REST route or the comment form is checked:
//!
//! 1. A request without cookies passes: without the visitor's cookies there is nothing to forge
//!    (server-to-server webhooks, API clients with application passwords).
//! 2. The browser says where it came from: `Sec-Fetch-Site: same-origin`, else an `Origin` (else
//!    `Referer`) whose host is this request's host or the site's. Every current browser sends
//!    these on POST, so the site's own forms and scripts pass without doing anything.
//! 3. Otherwise a token must come with it: `X-CSRF-Token` header or `_rp_csrf` field, equal to the
//!    signed `csrftoken` cookie (`GET /rp-csrf` issues both; `rpCsrfToken()` in pages).
//!
//! Exempt (Laravel's `$except`): a plugin's page or route declared with `"csrf": false`, an
//! admin-ajax action in its `csrf_except_ajax`, and the addresses in Settings › General ›
//! "Accept posts from other sites" (payment gateways posting back through the visitor's browser).
//! A rejected request gets 419 Page Expired.

use crate::app::App;
use crate::http::Resp;
use serde_json::json;

pub const COOKIE: &str = "csrftoken";
pub const FIELD: &str = "_rp_csrf";
pub const OPTION_EXCEPT: &str = "rp_csrf_except";

fn safe_method(m: &str) -> bool {
    matches!(m, "GET" | "HEAD" | "OPTIONS" | "TRACE")
}

fn host_of(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase()
}

/// A new signed token: random part + "." + its signature.
fn mint(app: &App) -> String {
    let r = crate::util::random_token(24);
    format!("{r}.{}", &crate::util::hmac_hex(&app.cfg.secret_key, &format!("csrf|{r}"))[..20])
}

fn signed_ok(app: &App, token: &str) -> bool {
    let Some((r, sig)) = token.split_once('.') else { return false };
    r.len() == 24 && crate::util::ct_eq(crate::util::hmac_hex(&app.cfg.secret_key, &format!("csrf|{r}"))[..20].as_bytes(), sig.as_bytes())
}

/// Does this path match one of the site's exceptions (`/webhooks/*`, `/checkout/return`)?
pub fn site_exempt(app: &App, path: &str) -> bool {
    app.opt(OPTION_EXCEPT).lines().map(str::trim).filter(|l| l.starts_with('/')).any(|pat| match pat.strip_suffix('*') {
        Some(prefix) => path.starts_with(prefix),
        None => path == pat || path == format!("{pat}/"),
    })
}

/// The check. `header` reads a request header (lower-case name), `field` the submitted token.
pub fn allowed(app: &App, method: &str, header: &dyn Fn(&str) -> String, cookie: Option<&str>, field: Option<&str>) -> bool {
    if safe_method(method) {
        return true;
    }
    if header("cookie").trim().is_empty() {
        return true;
    }
    let req_host = header("host").to_ascii_lowercase();
    let site_hosts = [host_of(&app.home_url("/")), host_of(&app.site_url("/"))];
    let ours = |h: &str| !h.is_empty() && (h == req_host || site_hosts.iter().any(|s| s == h));
    match header("sec-fetch-site").as_str() {
        "same-origin" => return true,
        "cross-site" | "same-site" => {}
        _ => {
            let origin = header("origin");
            if !origin.is_empty() && origin != "null" {
                if ours(&host_of(&origin)) {
                    return true;
                }
            } else {
                let referer = header("referer");
                if !referer.is_empty() && ours(&host_of(&referer)) {
                    return true;
                }
            }
        }
    }
    // Neither says it's ours: a valid token decides.
    let sent = Some(header("x-csrf-token")).filter(|t| !t.is_empty()).or_else(|| field.map(String::from)).unwrap_or_default();
    match cookie {
        Some(c) if !sent.is_empty() && signed_ok(app, c) => crate::util::ct_eq(c.as_bytes(), sent.as_bytes()),
        _ => false,
    }
}

/// Check a request the server received.
pub fn check_req(app: &App, req: &crate::http::Req) -> bool {
    let field = req.post.get(FIELD).map(String::from);
    allowed(app, &req.method, &|h| req.header(h).to_string(), req.cookies().get(COOKIE).map(String::as_str), field.as_deref())
}

/// 419, as JSON for scripts and as a page for forms.
pub fn rejected(app: &App, wants_json: bool) -> Resp {
    crate::logs::warning("csrf", "Refused a request from another site (no same-origin header and no valid CSRF token).");
    if wants_json {
        return Resp::json(419, &json!({"code": "rp_csrf", "message": "This request came from another site, or the page is too old. Reload the page and try again.", "data": {"status": 419}})).header("Cache-Control", "no-store");
    }
    crate::login::die(app, "Page Expired", "<p>This form was sent from another site, or the page was open too long. Go back, reload the page and try again.</p>", 419)
}

/// `GET /rp-csrf`: a token for this browser (sets the signed cookie when it has none).
pub fn issue(app: &App, req: &crate::http::Req) -> Resp {
    let existing = req.cookies().get(COOKIE).filter(|c| signed_ok(app, c)).cloned();
    let token = existing.clone().unwrap_or_else(|| mint(app));
    let mut r = Resp::json(200, &json!({"token": token, "header": "X-CSRF-Token", "field": FIELD})).header("Cache-Control", "no-store, private");
    if existing.is_none() {
        let secure = req.header("x-forwarded-proto") == "https" || app.home_url("/").starts_with("https://");
        r = r.header("Set-Cookie", &format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict{}", if secure { "; Secure" } else { "" }));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosts() {
        assert_eq!(host_of("https://Shop.example.com:8443/x?y"), "shop.example.com:8443");
        assert_eq!(host_of("http://a.b"), "a.b");
        assert!(safe_method("GET") && !safe_method("POST"));
    }
}
