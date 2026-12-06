//! Authentication: login cookies with server-side session tokens, nonces and
//! application passwords (pluggable.php, class-wp-session-tokens.php, class-wp-application-passwords.php).

use crate::app::App;
use crate::db::MetaType;
use crate::http::Req;
use crate::util;
use serde_json::{json, Value};

pub const LOGGED_IN_COOKIE: &str = "rustpress_logged_in";

/// One user's login sessions are changed under this lock (striped by user id, as in apptokens.rs).
fn session_lock(uid: i64) -> parking_lot::MutexGuard<'static, ()> {
    static LOCKS: [parking_lot::Mutex<()>; 32] = [const { parking_lot::Mutex::new(()) }; 32];
    LOCKS[uid.rem_euclid(32) as usize].lock()
}

impl App {
    fn cookie_hash(&self) -> String {
        util::sha256_hex(self.opt("siteurl").as_bytes())[..32].to_string()
    }

    pub fn logged_in_cookie_name(&self) -> String {
        format!("{LOGGED_IN_COOKIE}_{}", self.cookie_hash())
    }

    pub(crate) fn sessions(&self, user_id: i64) -> serde_json::Map<String, Value> {
        let now = chrono::Utc::now().timestamp();
        let raw = self.db.get_meta(MetaType::User, user_id, "session_tokens").unwrap_or_default();
        let mut m: serde_json::Map<String, Value> = util::maybe_unserialize(&raw).as_object().cloned().unwrap_or_default();
        m.retain(|_, v| v["expiration"].as_i64().unwrap_or(0) > now);
        m
    }

    /// Read, change and save one user's sessions under that user's lock, so a sign-in running
    /// at the same time as a sign-out or a password change can't write back a session they
    /// just removed.
    pub(crate) fn update_sessions(&self, user_id: i64, f: impl FnOnce(&mut serde_json::Map<String, Value>)) {
        let _g = session_lock(user_id);
        let mut sessions = self.sessions(user_id);
        f(&mut sessions);
        self.db.update_meta(MetaType::User, user_id, "session_tokens", &util::php_serialize(&Value::Object(sessions)));
    }

    /// Remove all of a user's sessions (password change), under the same lock.
    pub(crate) fn destroy_all_sessions(&self, user_id: i64) {
        let _g = session_lock(user_id);
        self.db.delete_meta(MetaType::User, user_id, "session_tokens");
    }

    /// wp_set_auth_cookie(): create a session and return the Set-Cookie header value.
    pub fn create_session(&self, user_id: i64, remember: bool, ip: &str, ua: &str) -> String {
        let secs = if remember { 14 * 86400 } else { 2 * 86400 };
        let expiration = chrono::Utc::now().timestamp() + secs;
        let token = util::random_token(43);
        self.update_sessions(user_id, |s| {
            s.insert(util::sha256_hex(token.as_bytes()), json!({"expiration": expiration, "ip": ip, "ua": ua, "login": chrono::Utc::now().timestamp()}));
        });
        let user = self.get_user(user_id).map(|u| u.login).unwrap_or_default();
        let mac = util::hmac_hex(&self.cfg.secret_key, &format!("{user}|{expiration}|{token}"));
        let value = format!("{user}|{expiration}|{token}|{mac}");
        let max_age = if remember { format!("; Max-Age={secs}") } else { String::new() };
        // Only sent over HTTPS when the site is served over HTTPS.
        let secure = if self.opt("siteurl").starts_with("https://") { "; Secure" } else { "" };
        format!("{}={}; Path=/; HttpOnly; SameSite=Lax{max_age}{secure}", self.logged_in_cookie_name(), util::url_encode(&value))
    }

    /// wp_validate_auth_cookie(): returns (user id, session token).
    pub fn validate_cookie(&self, req: &Req) -> Option<(i64, String)> {
        let raw = req.cookie(&self.logged_in_cookie_name())?;
        let parts: Vec<&str> = raw.split('|').collect();
        if parts.len() != 4 {
            return None;
        }
        let (login, exp, token, mac) = (parts[0], parts[1], parts[2], parts[3]);
        if exp.parse::<i64>().ok()? < chrono::Utc::now().timestamp() {
            return None;
        }
        if !util::ct_eq(util::hmac_hex(&self.cfg.secret_key, &format!("{login}|{exp}|{token}")).as_bytes(), mac.as_bytes()) {
            return None;
        }
        let user = self.get_user_by("login", login)?;
        if !self.sessions(user.id).contains_key(&util::sha256_hex(token.as_bytes())) {
            return None;
        }
        Some((user.id, token.to_string()))
    }

    /// Whether a request's login cookie or Authorization header is real (checked, not just
    /// present): only then may it send a large body (uploads, imports). Wrong application
    /// passwords count as failed guesses.
    pub fn credentials_valid(&self, cookie: &str, authorization: &str, remote: &str) -> bool {
        if !cookie.is_empty() {
            let mut h = std::collections::HashMap::new();
            h.insert("cookie".to_string(), cookie.to_string());
            if self.validate_cookie(&Req::new("GET", "/", h, Vec::new(), remote)).is_some() {
                return true;
            }
        }
        let auth = authorization.trim();
        if let Some(t) = auth.strip_prefix("Bearer ").map(str::trim) {
            return if t.starts_with("rpat_") { crate::apptokens::verify(self, t).is_ok() } else { self.plugins.slug_for_token(self, t).is_some() };
        }
        if let Some(basic) = auth.strip_prefix("Basic ") {
            use base64::Engine;
            let decoded = base64::engine::general_purpose::STANDARD.decode(basic.trim()).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
            let (login, pass) = decoded.split_once(':').unwrap_or(("", ""));
            let counted = self.throttle_name(login);
            if crate::throttle::blocked("api", remote, &counted).is_some() {
                return false;
            }
            let ok = self.check_app_password(login, pass).is_some();
            if !ok {
                crate::throttle::failed("api", remote, &counted);
            }
            return ok;
        }
        false
    }

    /// wp_logout(): destroy the current session; returns a cookie that clears the browser's.
    pub fn destroy_session(&self, user_id: i64, token: &str) -> String {
        self.update_sessions(user_id, |s| {
            s.remove(&util::sha256_hex(token.as_bytes()));
        });
        format!("{}=deleted; Path=/; Max-Age=0; HttpOnly; SameSite=Lax", self.logged_in_cookie_name())
    }

    pub fn session_count(&self, user_id: i64) -> usize {
        self.sessions(user_id).len()
    }

    /// wp_create_nonce(): valid for 12–24 hours, tied to user, session and action.
    pub fn create_nonce(&self, action: &str, user_id: i64, token: &str) -> String {
        let tick = nonce_tick();
        util::hmac_hex(&self.cfg.secret_key, &format!("{tick}|{action}|{user_id}|{token}"))[..10].to_string()
    }

    pub fn verify_nonce(&self, nonce: &str, action: &str, user_id: i64, token: &str) -> bool {
        if nonce.is_empty() {
            return false;
        }
        let tick = nonce_tick();
        [tick, tick - 1].iter().any(|t| util::ct_eq(util::hmac_hex(&self.cfg.secret_key, &format!("{t}|{action}|{user_id}|{token}"))[..10].as_bytes(), nonce.as_bytes()))
    }

    // ------------------------------------------------------- application passwords

    /// Create an application password; the plain value is shown once.
    pub fn create_app_password(&self, user_id: i64, name: &str) -> (String, String) {
        let plain = util::random_token(24);
        let uuid = util::random_token(16);
        let mut list = self.app_passwords(user_id);
        list.push(json!({"uuid": uuid, "name": name, "password": crate::users::hash_password(&plain), "created": chrono::Utc::now().timestamp(), "last_used": null}));
        self.db.update_meta(MetaType::User, user_id, "_application_passwords", &util::php_serialize(&Value::Array(list)));
        // Shown in groups of four, like WordPress.
        let pretty = plain.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join(" ");
        (uuid, pretty)
    }

    pub fn app_passwords(&self, user_id: i64) -> Vec<Value> {
        util::maybe_unserialize(&self.db.get_meta(MetaType::User, user_id, "_application_passwords").unwrap_or_default()).as_array().cloned().unwrap_or_default()
    }

    pub fn revoke_app_password(&self, user_id: i64, uuid: &str) {
        let mut list = self.app_passwords(user_id);
        list.retain(|p| p["uuid"] != uuid);
        self.db.update_meta(MetaType::User, user_id, "_application_passwords", &util::php_serialize(&Value::Array(list)));
    }

    /// wp_authenticate_application_password()
    pub fn check_app_password(&self, login: &str, password: &str) -> Option<i64> {
        let user = self.get_user_by("login", login).or_else(|| self.get_user_by("email", login))?;
        let plain: String = password.chars().filter(|c| !c.is_whitespace()).collect();
        let mut list = self.app_passwords(user.id);
        let now = chrono::Utc::now().timestamp();
        for p in list.iter_mut() {
            let hash = p["password"].as_str().unwrap_or("");
            // bcrypt takes ~50 ms by design; an API client sends the same password on every
            // request, so a match is remembered for a few minutes, keyed by the password and the
            // stored hash together (revoking removes the hash, so the memory stops matching).
            let key = util::sha256_hex(format!("{}\0{plain}\0{hash}", user.id).as_bytes());
            if !verified_recently(&key) {
                if !crate::users::check_password(&plain, hash) {
                    continue;
                }
                remember_verified(key);
            }
            // last_used to the nearest 5 minutes: no database write on every API call.
            if p["last_used"].as_i64().is_none_or(|t| now - t >= 300) {
                p["last_used"] = json!(now);
                self.db.update_meta(MetaType::User, user.id, "_application_passwords", &util::php_serialize(&Value::Array(list)));
            }
            return Some(user.id);
        }
        None
    }
}

static VERIFIED: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, std::time::Instant>>> = std::sync::LazyLock::new(Default::default);
const VERIFIED_FOR: std::time::Duration = std::time::Duration::from_secs(300);

fn verified_recently(key: &str) -> bool {
    VERIFIED.lock().get(key).is_some_and(|t| t.elapsed() < VERIFIED_FOR)
}

fn remember_verified(key: String) {
    let mut m = VERIFIED.lock();
    if m.len() >= 1000 {
        m.retain(|_, t| t.elapsed() < VERIFIED_FOR);
        if m.len() >= 1000 {
            m.clear();
        }
    }
    m.insert(key, std::time::Instant::now());
}

fn nonce_tick() -> i64 {
    // Half of a 24-hour nonce life, as wp_nonce_tick() computes.
    (chrono::Utc::now().timestamp() as f64 / 43200.0).ceil() as i64
}

#[cfg(test)]
mod tests {
    fn token_of(cookie: &str) -> String {
        let v = cookie.split(';').next().unwrap().split_once('=').unwrap().1;
        crate::util::url_decode(v).split('|').nth(2).unwrap().to_string()
    }

    #[test]
    fn sessions_changed_together_are_not_lost_or_resurrected() {
        let app = crate::testsite::site("auth-sessions");
        let uid = crate::testsite::user(&app, "sess", "subscriber");
        let old: Vec<String> = (0..10).map(|_| token_of(&app.create_session(uid, false, "", ""))).collect();
        // Sign-outs of the old sessions while new sign-ins run at the same time.
        let outs: Vec<_> = old
            .iter()
            .cloned()
            .map(|t| {
                let a = app.clone();
                std::thread::spawn(move || {
                    a.destroy_session(uid, &t);
                })
            })
            .collect();
        let ins: Vec<_> = (0..10)
            .map(|_| {
                let a = app.clone();
                std::thread::spawn(move || token_of(&a.create_session(uid, false, "", "")))
            })
            .collect();
        for t in outs {
            t.join().unwrap();
        }
        let new: Vec<String> = ins.into_iter().map(|h| h.join().unwrap()).collect();
        let live = app.sessions(uid);
        for t in &old {
            assert!(!live.contains_key(&crate::util::sha256_hex(t.as_bytes())), "a destroyed session came back");
        }
        for t in &new {
            assert!(live.contains_key(&crate::util::sha256_hex(t.as_bytes())), "a new session was lost");
        }
        assert_eq!(live.len(), 10);
        app.set_password(uid, "another password");
        assert_eq!(app.session_count(uid), 0);
    }
}
