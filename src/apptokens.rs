//! Sign-in for apps (mobile, desktop, front ends on other domains):
//!
//! * `POST /rp-json/rp/v1/token` `{username, password, device}` → an access token (one hour,
//!   sent as `Authorization: Bearer rpat_…`) and a refresh token (60 days, renewed on use).
//! * `POST /rp-json/rp/v1/token/refresh` `{refresh_token}` → new tokens; the old refresh token
//!   stops working (used again later, it ends the sign-in: someone copied it).
//! * `POST /rp-json/rp/v1/token/revoke` → signs this app out (or `{refresh_token}`).
//! * `GET /rp-json/rp/v1/token/sessions`, `DELETE …/sessions/<id>` → the user's signed-in apps.
//!
//! Each sign-in is a session the user sees under Profile › Signed-in apps; changing the password
//! ends them all. The same throttle, answer and timing as the login form; https only (or this
//! computer). Routes see the signed-in user exactly as with a cookie.

use crate::app::App;
use crate::util;
use serde_json::{json, Value};

const ACCESS_TTL: i64 = 3600;
const REFRESH_TTL: i64 = 60 * 86400;
/// A rotated refresh token used again within this many seconds is a race between two requests
/// of the same app, not a stolen token.
const REUSE_GRACE: i64 = 60;
const MAX_SESSIONS: usize = 20;
const META: &str = "_rp_app_sessions";

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// One user's sessions are read, changed and saved under this lock, so a refresh, a sign-out and
/// a last-used update never undo each other (striped by user id).
fn lock(uid: i64) -> parking_lot::MutexGuard<'static, ()> {
    static LOCKS: [parking_lot::Mutex<()>; 32] = [const { parking_lot::Mutex::new(()) }; 32];
    LOCKS[uid.rem_euclid(32) as usize].lock()
}

fn valid_sid(sid: &str) -> bool {
    sid.len() == 16 && sid.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn sessions(app: &App, uid: i64) -> Vec<Value> {
    serde_json::from_str::<Value>(&app.user_meta(uid, META)).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

fn save(app: &App, uid: i64, list: &[Value]) {
    app.set_user_meta(uid, META, &Value::Array(list.to_vec()).to_string());
}

/// Changes whenever the password does, which ends every app sign-in.
fn pw_mark(app: &App, pass_hash: &str) -> String {
    util::hmac_hex(&app.cfg.secret_key, &format!("rp-app-pw:{pass_hash}"))[..16].to_string()
}

fn sign(app: &App, payload: &str) -> String {
    util::hmac_hex(&app.cfg.secret_key, &format!("rp-app-access:{payload}"))
}

fn access_token(app: &App, uid: i64, sid: &str) -> String {
    let payload = format!("{uid}.{sid}.{}", now() + ACCESS_TTL);
    format!("rpat_{payload}.{}", sign(app, &payload))
}

fn tokens(app: &App, uid: i64, sid: &str, refresh: &str) -> Value {
    json!({"access_token": access_token(app, uid, sid), "token_type": "Bearer", "expires_in": ACCESS_TTL, "refresh_token": refresh, "refresh_expires_in": REFRESH_TTL})
}

fn new_refresh(uid: i64, sid: &str) -> String {
    format!("rprt_{uid}.{sid}.{}", util::random_token(40))
}

fn hash(t: &str) -> String {
    util::sha256_hex(t.as_bytes())
}

fn user_json(app: &App, uid: i64) -> Value {
    let u = app.get_user(uid);
    json!({"id": uid, "username": u.as_ref().map(|u| u.login.clone()), "name": u.as_ref().map(|u| u.display_name.clone()), "email": u.as_ref().map(|u| u.email.clone()), "roles": app.user_roles(uid)})
}

/// A new sign-in for a user whose password was just checked.
fn issue(app: &App, uid: i64, pass_hash: &str, device: &str, ip: &str) -> Value {
    let sid = util::random_token(16);
    let refresh = new_refresh(uid, &sid);
    let t = now();
    let _g = lock(uid);
    let mut list = sessions(app, uid);
    list.retain(|s| s["expires"].as_i64().unwrap_or(0) > t);
    let device: String = device.trim().chars().take(80).collect();
    list.push(json!({"id": sid, "device": if device.is_empty() { "App".to_string() } else { device }, "created": t, "last_used": t, "ip": ip, "refresh": hash(&refresh), "prev": null, "rotated": 0, "pw": pw_mark(app, pass_hash), "expires": t + REFRESH_TTL}));
    // The oldest sign-ins go first.
    while list.len() > MAX_SESSIONS {
        let oldest = list.iter().enumerate().min_by_key(|(_, s)| s["last_used"].as_i64().unwrap_or(0)).map(|(i, _)| i).unwrap_or(0);
        list.remove(oldest);
    }
    save(app, uid, &list);
    let mut out = tokens(app, uid, &sid, &refresh);
    out["user"] = user_json(app, uid);
    out
}

/// The user an access token belongs to; Err with the reason.
pub fn verify(app: &App, token: &str) -> Result<i64, &'static str> {
    let body = token.strip_prefix("rpat_").ok_or("not an access token")?;
    let (payload, sig) = body.rsplit_once('.').ok_or("malformed")?;
    if !util::ct_eq(sign(app, payload).as_bytes(), sig.as_bytes()) {
        return Err("invalid");
    }
    let mut parts = payload.split('.');
    let (Some(uid), Some(sid), Some(exp)) = (parts.next().and_then(|v| v.parse::<i64>().ok()), parts.next(), parts.next().and_then(|v| v.parse::<i64>().ok())) else { return Err("malformed") };
    if !valid_sid(sid) {
        return Err("malformed");
    }
    if exp <= now() {
        return Err("expired");
    }
    let user = app.get_user(uid).ok_or("invalid")?;
    let mark = pw_mark(app, &user.pass);
    let live = |s: &Value| s["id"] == sid && s["pw"] == mark.as_str();
    let last = sessions(app, uid).iter().find(|s| live(s)).map(|s| s["last_used"].as_i64().unwrap_or(0)).ok_or("signed out")?;
    // Remember use, at most every five minutes (not a write on every request); only last_used
    // changes, on a fresh read under the lock.
    if now() - last > 300 {
        let _g = lock(uid);
        let mut list = sessions(app, uid);
        if let Some(s) = list.iter_mut().find(|s| live(s)) {
            s["last_used"] = json!(now());
            save(app, uid, &list);
        }
    }
    Ok(uid)
}

fn session_of(token: &str, prefix: &str) -> Option<(i64, String)> {
    let mut parts = token.strip_prefix(prefix)?.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.to_string()))
}

fn refresh(app: &App, token: &str) -> Result<Value, (u16, &'static str, &'static str)> {
    let bad = (401, "rest_invalid_token", "The refresh token is not valid or has expired. Sign in again.");
    let (uid, sid) = session_of(token, "rprt_").filter(|(_, sid)| valid_sid(sid)).ok_or(bad)?;
    let user = app.get_user(uid).ok_or(bad)?;
    let _g = lock(uid);
    let mut list = sessions(app, uid);
    let i = list.iter().position(|s| s["id"] == sid.as_str()).ok_or(bad)?;
    let s = &list[i];
    let h = hash(token);
    let t = now();
    if s["pw"] != pw_mark(app, &user.pass).as_str() || s["expires"].as_i64().unwrap_or(0) <= t {
        list.remove(i);
        save(app, uid, &list);
        return Err(bad);
    }
    if s["prev"] == h.as_str() {
        if t - s["rotated"].as_i64().unwrap_or(0) <= REUSE_GRACE {
            return Err((409, "rest_token_refreshed", "This refresh token was just used; use the tokens that request returned."));
        }
        // An old refresh token came back: a copy is in someone else's hands. End the sign-in.
        list.remove(i);
        save(app, uid, &list);
        return Err(bad);
    }
    if !util::ct_eq(s["refresh"].as_str().unwrap_or("").as_bytes(), h.as_bytes()) {
        return Err(bad);
    }
    let next = new_refresh(uid, &sid);
    let s = &mut list[i];
    s["prev"] = json!(h);
    s["refresh"] = json!(hash(&next));
    s["rotated"] = json!(t);
    s["last_used"] = json!(t);
    s["expires"] = json!(t + REFRESH_TTL);
    save(app, uid, &list);
    Ok(tokens(app, uid, &sid, &next))
}

fn revoke(app: &App, uid: i64, sid: &str) -> bool {
    let _g = lock(uid);
    let mut list = sessions(app, uid);
    let before = list.len();
    list.retain(|s| s["id"] != sid);
    if list.len() == before {
        return false;
    }
    save(app, uid, &list);
    true
}

/// The signed-in apps of a user, for the profile screen and the sessions route.
pub fn list(app: &App, uid: i64) -> Vec<Value> {
    let t = now();
    let mark = app.get_user(uid).map(|u| pw_mark(app, &u.pass)).unwrap_or_default();
    sessions(app, uid)
        .into_iter()
        .filter(|s| s["expires"].as_i64().unwrap_or(0) > t && s["pw"] == mark.as_str())
        .map(|s| json!({"id": s["id"], "device": s["device"], "created": s["created"], "last_used": s["last_used"], "ip": s["ip"]}))
        .collect()
}

pub fn sign_out(app: &App, uid: i64, sid: &str) -> bool {
    revoke(app, uid, sid)
}

/// `/rp/v1/token…`. `secure`: https or this computer; `ip`: the client's address; `bearer`: the
/// request's access token, if any.
pub fn rest(app: &App, method: &str, rest_of_route: &str, params: &serde_json::Map<String, Value>, ip: &str, secure: bool, bearer: Option<&str>) -> (u16, Value) {
    let e = |status: u16, code: &str, message: &str| (status, json!({"code": code, "message": message, "data": {"status": status}}));
    if !secure {
        return e(403, "rest_https_required", "App sign-in needs https. Serve the site over https (or use it from this computer).");
    }
    if crate::app::ctx().plugin.is_some() {
        return e(403, "rest_forbidden", "Plugins can't sign users in.");
    }
    let p = |k: &str| params.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let seg: Vec<&str> = rest_of_route.split('/').filter(|s| !s.is_empty()).collect();
    match (method, seg.as_slice()) {
        ("POST", []) => {
            let login = [p("username"), p("email"), p("login")].into_iter().find(|v| !v.trim().is_empty()).unwrap_or_default();
            let login = login.trim();
            let counted = app.throttle_name(login);
            let gate = crate::throttle::gate("login", ip, &counted);
            if let crate::throttle::Gate::Wait(wait) = gate {
                return e(429, "too_many_attempts", &crate::throttle::wait_message(wait));
            }
            // Second factors and sign-in policies (the login form's `authenticate` filter) apply
            // here too; plugins get the other fields (a code), never the password.
            // Err(None): wrong sign-in; Err(Some(message)): a plugin refused it.
            // An account over its limit gets the wrong-password answer (see throttle::Gate::Hold).
            let checked = if gate == crate::throttle::Gate::Go { app.authenticate(login, &p("password")) } else { Err(app.refuse_sign_in(login, &p("password"))) };
            let result = checked.map_err(|_| None).and_then(|user| {
                if !crate::hooks::checks(app, "authenticate") {
                    return Ok(user);
                }
                let fields: serde_json::Map<String, Value> = params.iter().filter(|(k, _)| k.as_str() != "password").map(|(k, v)| (k.clone(), v.clone())).collect();
                // A plugin that fails here refuses the sign-in (see login.rs).
                let v = crate::hooks::apply_filters_strict(app, "authenticate", json!({"user": user.id, "login": user.login}), &[Value::Object(fields)])
                    .map_err(|_| Some(crate::hooks::SECURITY_CHECK_FAILED.to_string()))?;
                match v["error"].as_str().filter(|e| !e.is_empty()) {
                    Some(msg) => Err(Some(msg.to_string())),
                    None => Ok(user),
                }
            });
            match result {
                Ok(user) => {
                    crate::throttle::succeeded("login", ip, &counted);
                    let out = issue(app, user.id, &app.get_user(user.id).map(|u| u.pass).unwrap_or(user.pass), &p("device"), ip);
                    crate::hooks::do_action(app, "rp_app_signed_in", &[json!(user.id), json!(p("device"))]);
                    (200, out)
                }
                Err(refused) => {
                    crate::throttle::failed("login", ip, &counted);
                    match refused {
                        // Second factor needed, policy: the plugin's words, so the app can ask.
                        Some(msg) => e(401, "rest_authenticate_refused", &msg),
                        None => e(401, "invalid_credentials", "The username, email address or password is incorrect."),
                    }
                }
            }
        }
        ("POST", ["refresh"]) => match refresh(app, &p("refresh_token")) {
            Ok(v) => (200, v),
            Err((status, code, message)) => e(status, code, message),
        },
        ("POST", ["revoke"]) => {
            let target = bearer.and_then(|t| verify(app, t).ok().and_then(|_| session_of(t, "rpat_"))).or_else(|| {
                let r = p("refresh_token");
                let (uid, sid) = session_of(&r, "rprt_")?;
                sessions(app, uid).iter().any(|s| s["id"] == sid.as_str() && util::ct_eq(s["refresh"].as_str().unwrap_or("").as_bytes(), hash(&r).as_bytes())).then_some((uid, sid))
            });
            match target {
                Some((uid, sid)) => {
                    revoke(app, uid, &sid);
                    (200, json!({"revoked": true}))
                }
                None => e(401, "rest_invalid_token", "Send the access token (Authorization: Bearer) or the refresh token to sign out."),
            }
        }
        ("GET", ["sessions"]) => {
            let uid = crate::app::current_user_id();
            if uid <= 0 {
                return e(401, "rest_not_logged_in", "Sign in first.");
            }
            let current = bearer.and_then(|t| session_of(t, "rpat_")).map(|(_, s)| s).unwrap_or_default();
            let mut items = list(app, uid);
            for s in items.iter_mut() {
                s["current"] = json!(s["id"] == current.as_str());
            }
            (200, Value::Array(items))
        }
        ("DELETE", ["sessions", id]) => {
            let uid = crate::app::current_user_id();
            if uid <= 0 {
                return e(401, "rest_not_logged_in", "Sign in first.");
            }
            if revoke(app, uid, id) {
                (200, json!({"revoked": true}))
            } else {
                e(404, "rest_not_found", "No such signed-in app.")
            }
        }
        _ => e(404, "rest_no_route", "No route was found matching the URL and request method."),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn token_parts() {
        assert_eq!(super::session_of("rprt_12.abc.xyz", "rprt_"), Some((12, "abc".to_string())));
        assert_eq!(super::session_of("rpat_7.s1.123.sig", "rpat_"), Some((7, "s1".to_string())));
        assert_eq!(super::session_of("rprt_x.abc.xyz", "rprt_"), None);
        assert_eq!(super::session_of("other", "rprt_"), None);
    }
}
