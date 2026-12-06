//! The visitor's request as plugins see it (`context().request`), and cookies plugins set.
//!
//! * Plugins see the method, path, query arguments, the visitor's address, user agent and referer,
//!   and only their **own** cookies: `rp_<slug>__<name>` (shown to the plugin as `<name>`). They never
//!   see the login cookie, RustPress's other cookies or other plugins' cookies.
//! * A plugin sets a cookie with the host op `set_cookie`; it is always named `rp_<slug>__<name>`, so it
//!   can't replace anyone else's, and pages for visitors carrying it are never shared by the page
//!   cache or a CDN (any `rp_` cookie makes a page per-visitor). HttpOnly and SameSite=Lax by default,
//!   Secure on https.
//! * Plugins running as separate programs make host calls from another thread, so cookies are
//!   collected by the request's id (in the context) and added when the response goes out.

use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Default)]
struct Info {
    id: String,
    method: String,
    path: String,
    get: Vec<(String, String)>,
    cookies: HashMap<String, String>,
    ip: String,
    user_agent: String,
    referer: String,
    https: bool,
    /// The submitted fields (form or JSON body) of a POST, as plugins see them.
    post: Value,
}

thread_local! {
    static CURRENT: RefCell<Option<Info>> = const { RefCell::new(None) };
}

/// Requests being answered now: plugins in other processes name theirs by id, and only these
/// ids are accepted (so nothing piles up under ids no request will collect).
static LIVE: LazyLock<Mutex<std::collections::HashSet<String>>> = LazyLock::new(Default::default);

/// Whether a request with this id is being answered now.
pub fn is_live(id: &str) -> bool {
    live(id)
}

fn live(id: &str) -> bool {
    LIVE.lock().contains(id)
}

/// Ends the request's records when dropped, also when answering it failed part way.
pub struct RequestGuard(String);

impl Drop for RequestGuard {
    fn drop(&mut self) {
        LIVE.lock().remove(&self.0);
        crate::reqcache::drop_parked(&self.0);
        PENDING.lock().remove(&self.0);
        REDIRECTS.lock().remove(&self.0);
        SESSIONS.lock().remove(&self.0);
        CURRENT.with(|c| {
            let mut c = c.borrow_mut();
            if c.as_ref().is_some_and(|i| i.id == self.0) {
                *c = None;
            }
        });
    }
}

/// A request rendered inside another one (a theme preview for an agent or the admin): plugins see
/// the rendered page's path and query string; the outer request comes back afterwards.
pub struct NestedGuard {
    prev: Option<Info>,
    inner: Option<RequestGuard>,
}

impl Drop for NestedGuard {
    fn drop(&mut self) {
        self.inner.take();
        let prev = self.prev.take();
        CURRENT.with(|c| *c.borrow_mut() = prev);
    }
}

/// Set the current request aside while another one is answered inside it (timing a page for
/// an agent); it comes back when the guard is dropped.
pub struct Suspended(Option<Info>);

impl Drop for Suspended {
    fn drop(&mut self) {
        let prev = self.0.take();
        CURRENT.with(|c| *c.borrow_mut() = prev);
    }
}

#[must_use]
pub fn suspend() -> Suspended {
    Suspended(CURRENT.with(|c| c.borrow_mut().take()))
}

#[must_use]
pub fn begin_nested(req: &crate::http::Req) -> NestedGuard {
    let prev = CURRENT.with(|c| c.borrow_mut().take());
    NestedGuard { prev, inner: Some(begin(req)) }
}

/// Cookies to send, by request id.
static PENDING: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(Default::default);

/// A redirect a plugin asked for (wp_redirect), by request id: (address, status).
static REDIRECTS: LazyLock<Mutex<HashMap<String, (String, u16)>>> = LazyLock::new(Default::default);

/// The host op: `{"op": "redirect", "request", "url", "status": 302, "safe": false}`. `safe`
/// (wp_safe_redirect) keeps it on this site; otherwise any http(s) address (a payment page).
pub fn redirect_op(app: &crate::app::App, op: &Value) -> Value {
    let url = op["url"].as_str().unwrap_or("").trim();
    let status = match op["status"].as_u64().unwrap_or(302) {
        s @ (301 | 302 | 303 | 307 | 308) => s as u16,
        _ => 302,
    };
    let url = if url.starts_with('/') && !url.starts_with("//") { app.home_url(url) } else { url.to_string() };
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.contains(['\r', '\n', '\0']) || url.len() > 2000 {
        return json!({"error": "Redirects go to an http(s) address or a path on this site."});
    }
    if op["safe"] == true {
        let host = |u: &str| u.split("://").nth(1).and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or("").to_ascii_lowercase();
        if host(&url) != host(&app.home_url("/")) && host(&url) != host(&app.site_url("/")) {
            return json!({"error": "wp_safe_redirect only goes to this site; use wp_redirect for other sites."});
        }
    }
    let id = op["request"].as_str().map(String::from).filter(|s| !s.is_empty()).or_else(|| CURRENT.with(|c| c.borrow().as_ref().map(|i| i.id.clone())));
    let Some(id) = id.filter(|i| live(i)) else { return json!({"error": "There's no visitor request to redirect (or it has been answered)."}) };
    REDIRECTS.lock().insert(id, (url, status));
    json!({"ok": true})
}

/// The redirect for this request, if a plugin asked for one.
pub fn take_redirect() -> Option<(String, u16)> {
    let id = CURRENT.with(|c| c.borrow().as_ref().map(|i| i.id.clone()))?;
    REDIRECTS.lock().remove(&id)
}

/// Who a request is for (user, session token), by request id: plugins running as separate
/// programs make nonces for the request they are answering.
static SESSIONS: LazyLock<Mutex<HashMap<String, (i64, String)>>> = LazyLock::new(Default::default);

/// Remember this request's user and session (called when a plugin's context is built).
pub fn remember_session(uid: i64, token: &str) {
    let Some(id) = CURRENT.with(|c| c.borrow().as_ref().map(|i| i.id.clone())) else { return };
    SESSIONS.lock().insert(id, (uid, token.to_string()));
}

/// The user and session of a request (by id, or this thread's request).
pub fn session_of(request: Option<&str>) -> Option<(i64, String)> {
    let id = request.filter(|r| !r.is_empty()).map(String::from).or_else(|| CURRENT.with(|c| c.borrow().as_ref().map(|i| i.id.clone())))?;
    SESSIONS.lock().get(&id).cloned()
}

#[must_use]
pub fn begin(req: &crate::http::Req) -> RequestGuard {
    let id = crate::util::random_token(16);
    LIVE.lock().insert(id.clone());
    let info = Info {
        id: id.clone(),
        method: req.method.clone(),
        path: req.path.clone(),
        // Password-reset keys travel in the sign-in page's address: never to plugins.
        get: req.get.0.iter().filter(|(k, _)| !(login_path(&req.path) && reset_key(k))).take(100).cloned().collect(),
        cookies: req.cookies().clone(),
        ip: req.remote.clone(),
        user_agent: req.header("user-agent").chars().take(300).collect(),
        referer: {
            let r = req.header("referer");
            if login_path(r.split("://").nth(1).and_then(|x| x.find('/').map(|i| &x[i..])).unwrap_or(r)) {
                r.split('?').next().unwrap_or("").chars().take(500).collect()
            } else {
                r.chars().take(500).collect()
            }
        },
        https: req.header("x-forwarded-proto") == "https",
        post: post_fields(req),
    };
    CURRENT.with(|c| *c.borrow_mut() = Some(info));
    RequestGuard(id)
}

/// Cookies plugins set during this request, as Set-Cookie values; the request is over.
pub fn end() -> Vec<String> {
    let id = CURRENT.with(|c| c.borrow_mut().take().map(|i| i.id));
    if let Some(id) = &id {
        SESSIONS.lock().remove(id);
    }
    id.and_then(|id| PENDING.lock().remove(&id)).unwrap_or_default()
}

/// Whether a plugin set a cookie during this request (the page is then this visitor's own).
pub fn has_pending() -> bool {
    CURRENT.with(|c| c.borrow().as_ref().map(|i| i.id.clone())).is_some_and(|id| PENDING.lock().get(&id).is_some_and(|l| !l.is_empty()) || REDIRECTS.lock().contains_key(&id))
}

/// `rp_my-shop__` for plugin `my-shop`: the double underscore can't appear in a cookie name a
/// plugin chooses, so no plugin's prefix covers another's cookies or the core's (`rp_safe_mode`,
/// `rp_commenter_…`).
fn prefix(slug: &str) -> String {
    format!("rp_{}__", slug.to_ascii_lowercase())
}

/// The request for this plugin's context (null outside a visitor's request: scheduled tasks…).
/// A request's submitted fields as one object: form fields (`name[]` collects a list; otherwise
/// the last value wins, as in PHP), or a JSON body as it is. Null when nothing was posted.
pub fn post_fields(req: &crate::http::Req) -> Value {
    if req.method == "GET" || req.method == "HEAD" {
        return Value::Null;
    }
    let path = req.path.to_ascii_lowercase();
    let under = |base: &str| path == base || path.starts_with(&format!("{base}/"));
    // Core forms and APIs are the core's business: the admin's own screens (plugin pages,
    // admin-ajax and admin-post excepted), the core's REST routes and plugins' host calls.
    let admin = under("/rp-admin") || under("/wp-admin");
    let plugin_admin = ["admin.php", "admin-ajax.php", "admin-post.php"].iter().any(|f| path.ends_with(&format!("/{f}")));
    let rest = path.strip_prefix("/rp-json/").or_else(|| path.strip_prefix("/wp-json/")).map(|r| r.trim_start_matches('/').to_string());
    let core_rest = rest.as_deref().is_some_and(|r| r.starts_with("wp/") || r.starts_with("rp/") || r.is_empty()) || req.get.has("rest_route");
    if (admin && !plugin_admin) || core_rest || req.body.len() > 256 << 10 {
        return Value::Null;
    }
    let mut v = submitted_fields(req);
    // The core's sign-in, registration and password forms: plugins (a captcha…) see every field
    // but the passwords.
    if under("/rp-login") || path.starts_with("/wp-login.php") {
        if let Value::Object(m) = &mut v {
            m.retain(|k, _| !matches!(k.as_str(), "pwd" | "pass1" | "pass2") && !k.contains("password") && !k.contains("user_pass") && !reset_key(k));
        }
    }
    v
}

/// The core's sign-in page (`/rp-login`, `/wp-login.php`), query string ignored.
fn login_path(path: &str) -> bool {
    let p = path.split('?').next().unwrap_or("").to_ascii_lowercase();
    p == "/rp-login" || p.starts_with("/rp-login/") || p.starts_with("/wp-login.php")
}

/// Fields that carry a password-reset or privacy-request confirmation key.
fn reset_key(k: &str) -> bool {
    matches!(k, "key" | "rp_key" | "confirm_key")
}

fn submitted_fields(req: &crate::http::Req) -> Value {
    if req.header("content-type").to_ascii_lowercase().contains("json") && req.body.len() <= 1 << 20 {
        if let Ok(v) = serde_json::from_slice::<Value>(&req.body) {
            return v;
        }
    }
    if req.post.0.is_empty() {
        return Value::Null;
    }
    let mut m = Map::new();
    for (k, v) in req.post.0.iter().take(1000) {
        if let Some(name) = k.strip_suffix("[]") {
            match m.entry(name.to_string()).or_insert_with(|| json!([])) {
                Value::Array(a) => a.push(json!(v)),
                other => *other = json!([v]),
            }
        } else {
            m.insert(k.clone(), json!(v));
        }
    }
    Value::Object(m)
}

pub fn for_plugin(slug: &str) -> Value {
    CURRENT.with(|c| {
        let Some(i) = c.borrow().clone() else { return json!({"post": crate::fields::submitted()}) };
        let p = prefix(slug);
        let cookies: Map<String, Value> = i.cookies.iter().filter_map(|(k, v)| k.strip_prefix(&p).map(|n| (n.to_string(), json!(v)))).collect();
        let mut get = Map::new();
        for (k, v) in &i.get {
            get.insert(k.clone(), json!(v));
        }
        json!({
            "id": i.id,
            "method": i.method,
            "path": i.path,
            "get": get,
            "cookies": cookies,
            "ip": i.ip,
            "user_agent": i.user_agent,
            "referer": i.referer,
            "https": i.https,
            // The editor's form while a post is saved; otherwise this request's fields.
            "post": match crate::fields::submitted() {
                Value::Null => i.post.clone(),
                v => v,
            },
        })
    })
}

/// The host op: `{"op": "set_cookie", "request": "<id>", "name", "value", "max_age": seconds
/// (0 = until the browser closes, negative = delete), "path": "/", "http_only": true,
/// "same_site": "Lax"|"Strict"|"None"}`.
/// `{"op": "login_user", "user_id", "remember": false, "request"}`: sign the visitor in as a user
/// the plugin just made (a customer after checkout), with the "users" permission. Only accounts
/// that can't edit content or manage the site: never an author, editor or administrator. One
/// sign-in per request; a fresh session, like a normal sign-in.
pub fn login_op(app: &crate::app::App, slug: &str, perms: &Option<Vec<String>>, op: &Value) -> Value {
    if !crate::plugins::permissions::has(perms, "users") {
        return json!({"error": crate::plugins::permissions::denied(slug, "users", "sign a visitor in")});
    }
    let uid = op["user_id"].as_i64().unwrap_or(0);
    let Some(user) = app.get_user(uid).filter(|_| uid > 0) else {
        return json!({"error": "No such user."});
    };
    const STAFF: &[&str] =
        &["edit_posts", "upload_files", "moderate_comments", "list_users", "edit_users", "promote_users", "manage_options", "activate_plugins", "edit_theme_options", "manage_categories"];
    if STAFF.iter().any(|c| app.user_can(uid, c, None)) {
        return json!({"error": "Plugins sign in only accounts that can't change the site (customers, members), never staff."});
    }
    let id = op["request"].as_str().map(String::from).filter(|s| !s.is_empty()).or_else(|| CURRENT.with(|c| c.borrow().as_ref().map(|i| i.id.clone())));
    let Some(id) = id.filter(|i| live(i)) else {
        return json!({"error": "There's no visitor request to sign in (scheduled tasks and the command line have none)."});
    };
    let (ip, ua) = CURRENT.with(|c| c.borrow().as_ref().filter(|i| i.id == id).map(|i| (i.ip.clone(), i.user_agent.clone()))).unwrap_or_default();
    let name = app.logged_in_cookie_name();
    {
        let pending = PENDING.lock();
        if pending.get(&id).is_some_and(|l| l.iter().any(|c| c.starts_with(&format!("{name}=")))) {
            return json!({"error": "This request already signed someone in."});
        }
    }
    let cookie = app.create_session(uid, op["remember"] == true, &ip, &ua);
    PENDING.lock().entry(id).or_default().push(cookie);
    crate::hooks::do_action(app, "wp_login", &[json!(user.login), json!({"ID": uid})]);
    app.log(&format!("plugin {slug} signed in user {} ({uid})", user.login));
    json!({"ok": true})
}

/// `{"op": "logout_user", "request"}`: wp_logout() in a plugin's own form handler (after its
/// nonce check): ends the visitor's session and clears the sign-in cookie, with the "users"
/// permission. Only the session of the request being answered.
pub fn logout_op(app: &crate::app::App, slug: &str, perms: &Option<Vec<String>>, op: &Value) -> Value {
    if !crate::plugins::permissions::has(perms, "users") {
        return json!({"error": crate::plugins::permissions::denied(slug, "users", "sign a visitor out")});
    }
    let id = op["request"].as_str().map(String::from).filter(|s| !s.is_empty()).or_else(|| CURRENT.with(|c| c.borrow().as_ref().map(|i| i.id.clone())));
    let Some(id) = id.filter(|i| live(i)) else {
        return json!({"error": "There's no visitor request to sign out (scheduled tasks and the command line have none)."});
    };
    let Some((uid, token)) = SESSIONS.lock().remove(&id).filter(|s| s.0 > 0) else {
        return json!({"ok": true}); // nobody signed in
    };
    let cookie = app.destroy_session(uid, &token);
    PENDING.lock().entry(id).or_default().push(cookie);
    crate::hooks::do_action(app, "wp_logout", &[json!(uid)]);
    app.log(&format!("plugin {slug} signed out user {uid}"));
    json!({"ok": true})
}

pub fn set_cookie_op(slug: &str, op: &Value) -> Value {
    let name = op["name"].as_str().unwrap_or("");
    if name.is_empty() || name.len() > 64 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') || name.contains("__") || name.starts_with('_') {
        return json!({"error": "Cookie names are 1–64 letters, digits, _ or - (not starting with _ or containing __)."});
    }
    let value = op["value"].as_str().map(String::from).unwrap_or_else(|| if op["value"].is_null() { String::new() } else { op["value"].to_string() });
    if value.len() > 3500 {
        return json!({"error": "A cookie holds at most 3,500 characters; keep the data on the server (plugin tables or the cache) and the id in the cookie."});
    }
    // The request this belongs to: the id from the context (other processes), or this thread's.
    let id = op["request"].as_str().map(String::from).filter(|s| !s.is_empty()).or_else(|| CURRENT.with(|c| c.borrow().as_ref().map(|i| i.id.clone())));
    let Some(id) = id.filter(|i| live(i)) else {
        return json!({"error": "There's no visitor request to set a cookie on (scheduled tasks and the command line have none, and an answered request takes no more)."});
    };
    let https = CURRENT.with(|c| c.borrow().as_ref().map(|i| i.https)).unwrap_or(false) || op["secure"] == true;
    let path = op["path"].as_str().filter(|p| p.starts_with('/') && !p.contains([';', ',', ' ', '\r', '\n'])).unwrap_or("/");
    let same = match op["same_site"].as_str().unwrap_or("Lax") {
        "Strict" => "Strict",
        "None" if https => "None",
        _ => "Lax",
    };
    let max_age = op["max_age"].as_i64().unwrap_or(0);
    let mut c = format!("{}{name}={}; Path={path}; SameSite={same}", prefix(slug), crate::util::url_encode(&value));
    if max_age < 0 {
        c.push_str("; Max-Age=0");
    } else if max_age > 0 {
        c.push_str(&format!("; Max-Age={}", max_age.min(400 * 86_400)));
    }
    if op["http_only"] != false {
        c.push_str("; HttpOnly");
    }
    if https {
        c.push_str("; Secure");
    }
    let mut pending = PENDING.lock();
    let list = pending.entry(id).or_default();
    if list.len() < 30 {
        list.push(c);
    }
    json!({"ok": true})
}

#[cfg(test)]
mod login_tests {
    use serde_json::json;

    /// A plugin signs out the visitor of the request it answers (with "users"): the session ends
    /// and the sign-in cookie is cleared; nobody signed in is fine.
    #[test]
    fn plugins_sign_out_the_visitor() {
        let app = crate::testsite::site("visitor-logout");
        let uid = app.insert_user("buyer2", "buyer2@example.com", &crate::util::random_token(16), "subscriber", "Buyer").unwrap();
        let cookie = app.create_session(uid, false, "198.51.100.7", "");
        let pair = cookie.split(';').next().unwrap().to_string();
        let req = crate::http::Req::new("POST", "/my-account/", [("cookie".to_string(), pair.clone())].into(), Vec::new(), "198.51.100.7");
        let token = app.validate_cookie(&req).unwrap().1;
        let users = Some(vec!["users".to_string()]);
        let op = json!({"op": "logout_user"});
        let _g = super::begin(&req);
        super::remember_session(uid, &token);
        assert!(super::logout_op(&app, "shop", &Some(vec![]), &op)["error"].as_str().unwrap().contains("users"));
        assert_eq!(super::logout_op(&app, "shop", &users, &op)["ok"], true);
        assert!(app.validate_cookie(&req).is_none(), "the session is over");
        assert_eq!(super::logout_op(&app, "shop", &users, &op)["ok"], true, "already out");
        let cleared = super::end();
        assert!(cleared.iter().any(|c| c.starts_with(&format!("{}=", app.logged_in_cookie_name()))), "{cleared:?}");
    }

    /// A plugin signs in a customer it made (a fresh session the core accepts); never staff, never
    /// twice in one request, never outside a visitor's request, never without "users".
    #[test]
    fn plugins_sign_in_customers_only() {
        let app = crate::testsite::site("visitor-login");
        let customer = app.insert_user("buyer", "buyer@example.com", &crate::util::random_token(16), "subscriber", "Buyer").unwrap();
        let users = Some(vec!["users".to_string()]);
        let op = |uid: i64| json!({"op": "login_user", "user_id": uid});
        assert!(super::login_op(&app, "shop", &users, &op(customer))["error"].is_string(), "no request");
        let req = crate::http::Req::new("POST", "/checkout", Default::default(), Vec::new(), "198.51.100.7");
        let _g = super::begin(&req);
        assert!(super::login_op(&app, "shop", &Some(vec![]), &op(customer))["error"].as_str().unwrap().contains("users"));
        assert!(super::login_op(&app, "shop", &users, &op(1))["error"].is_string(), "never the administrator");
        assert_eq!(super::login_op(&app, "shop", &users, &op(customer))["ok"], true);
        assert!(super::login_op(&app, "shop", &users, &op(customer))["error"].is_string(), "once per request");
        let cookies = super::end();
        let name = app.logged_in_cookie_name();
        let c = cookies.iter().find(|c| c.starts_with(&format!("{name}="))).expect("session cookie").split(';').next().unwrap().to_string();
        let mut h = std::collections::HashMap::new();
        h.insert("cookie".to_string(), c);
        assert_eq!(app.validate_cookie(&crate::http::Req::new("GET", "/", h, Vec::new(), "198.51.100.7")).map(|x| x.0), Some(customer));
    }
}
