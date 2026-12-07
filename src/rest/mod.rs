//! The REST API (rest-api.php, class-wp-rest-server.php and the wp/v2 controllers).
//!
//! Same routes, parameters, response shapes and pagination headers as WordPress, so existing
//! API clients and headless front ends keep working. Authentication: login cookie + X-RP-Nonce (X-WP-Nonce accepted),
//! application passwords (HTTP Basic) or a plugin token (Bearer).

pub mod content;
mod people;
mod site;

use crate::app::{ctx, set_ctx, App};
use crate::hooks;
use crate::http::{Req, Resp, UploadedFile};
use base64::Engine;
use serde_json::{json, Map, Value};

pub struct RestReq {
    pub method: String,
    pub route: String,
    pub params: Map<String, Value>,
    pub headers: Vec<(String, String)>,
    pub files: Vec<UploadedFile>,
    pub raw_body: Vec<u8>,
}

impl RestReq {
    pub fn s(&self, k: &str) -> Option<String> {
        match self.params.get(k)? {
            Value::String(s) => Some(s.clone()),
            Value::Null => None,
            other => Some(other.to_string()),
        }
    }
    pub fn i(&self, k: &str) -> Option<i64> {
        match self.params.get(k)? {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.trim().parse().ok(),
            Value::Bool(b) => Some(*b as i64),
            _ => None,
        }
    }
    pub fn b(&self, k: &str) -> Option<bool> {
        match self.params.get(k)? {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => Some(n.as_i64().unwrap_or(0) != 0),
            Value::String(s) => Some(matches!(s.as_str(), "1" | "true" | "yes")),
            _ => None,
        }
    }
    /// A list of ids from `1,2,3`, `[1,2]` or repeated `x[]=` parameters.
    /// An id list (`include`, `exclude`, terms): at most MAX_IDS, the rest ignored. Ordering by
    /// a list costs more than its length (one CASE branch per id), so a visitor's list of
    /// hundreds of thousands would hold the database for minutes.
    pub fn ids(&self, k: &str) -> Option<Vec<i64>> {
        const MAX_IDS: usize = 1000;
        match self.params.get(k)? {
            Value::Array(a) => Some(a.iter().filter_map(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).take(MAX_IDS).collect()),
            Value::Number(n) => n.as_i64().map(|i| vec![i]),
            Value::String(s) => Some(s.split(',').filter_map(|x| x.trim().parse().ok()).take(MAX_IDS).collect()),
            _ => None,
        }
    }
    /// `title` may be a string or `{"raw": "..."}`.
    pub fn text(&self, k: &str) -> Option<String> {
        match self.params.get(k)? {
            Value::Object(o) => o.get("raw").and_then(|v| v.as_str()).map(String::from),
            Value::String(s) => Some(s.clone()),
            _ => None,
        }
    }
    pub fn header(&self, k: &str) -> String {
        self.headers.iter().find(|(h, _)| h.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone()).unwrap_or_default()
    }
    pub fn page(&self) -> (i64, i64) {
        let per = self.i("per_page").unwrap_or(10).clamp(1, 100);
        // Clamped, so `(page - 1) * per` can't overflow whatever is asked for.
        (self.i("page").unwrap_or(1).clamp(1, crate::posts::MAX_PAGE), per)
    }
    pub fn edit_context(&self) -> bool {
        self.s("context").as_deref() == Some("edit")
    }
}

pub struct Out {
    pub status: u16,
    pub data: Value,
    pub headers: Vec<(String, String)>,
}

pub type Result = std::result::Result<Out, Out>;

pub fn ok(data: Value) -> Result {
    Ok(Out { status: 200, data, headers: vec![] })
}
pub fn created(data: Value) -> Result {
    Ok(Out { status: 201, data, headers: vec![] })
}
/// An error for an API client: database details (SQL) go to the log, not to the client.
pub fn client_error(status: u16, code: &str, e: &str) -> Out {
    if ["INSERT INTO", "UPDATE ", "SELECT ", "DELETE FROM", "SQLITE", "constraint"].iter().any(|w| e.contains(w)) {
        crate::logs::error("database", e);
        return err(status, code, "The request couldn't be saved. The details are in Tools › Logs.");
    }
    err(status, code, e)
}

pub fn err(status: u16, code: &str, message: &str) -> Out {
    Out { status, data: json!({"code": code, "message": message, "data": {"status": status}}), headers: vec![] }
}
pub fn no_route() -> Out {
    err(404, "rest_no_route", "No route was found matching the URL and request method.")
}
pub fn forbidden(message: &str) -> Out {
    let status = if crate::app::current_user_id() > 0 { 403 } else { 401 };
    err(status, "rest_forbidden", message)
}
pub fn paged(data: Value, total: i64, per: i64) -> Result {
    let pages = if total == 0 { 0 } else { (total + per - 1) / per };
    Ok(Out { status: 200, data, headers: vec![("X-WP-Total".into(), total.to_string()), ("X-WP-TotalPages".into(), pages.to_string())] })
}

/// The administrator that plugin tokens act as.
/// A plugin's own call (its SDK's get_terms or wp_insert_post, or its token): it reaches its
/// internal types and taxonomies (show_in_rest off) that the public REST API leaves out. Who may
/// read or change them is still checked per route.
pub fn plugin_call() -> bool {
    crate::app::ctx().plugin.is_some()
}

pub fn plugin_acting_user(app: &App) -> i64 {
    // Asked on every host call from a plugin process: worked out at most once a minute (it used
    // to read every user's roles, which grows with the number of customers).
    static CACHE: std::sync::LazyLock<parking_lot::Mutex<Option<(std::time::Instant, String, i64)>>> = std::sync::LazyLock::new(Default::default);
    let site = app.cfg.root.display().to_string();
    if let Some((at, s, id)) = CACHE.lock().as_ref() {
        if *s == site && at.elapsed() < std::time::Duration::from_secs(60) {
            return *id;
        }
    }
    let id = first_administrator(app);
    *CACHE.lock() = Some((std::time::Instant::now(), site, id));
    id
}

/// The administrator with the lowest id: one query through the capabilities meta.
fn first_administrator(app: &App) -> i64 {
    let key = format!("{}capabilities", app.db.prefix);
    app.db
        .col_i64(
            "SELECT u.ID FROM {users} u JOIN {usermeta} m ON m.user_id = u.ID WHERE m.meta_key = ? AND m.meta_value LIKE ? ORDER BY u.ID LIMIT 5",
            &[crate::db::Val::Text(key), crate::db::Val::Text("%administrator%".into())],
        )
        .into_iter()
        .find(|id| app.user_roles(*id).iter().any(|r| r == "administrator"))
        .or_else(|| app.db.col_i64("SELECT ID FROM {users} ORDER BY ID", &[]).into_iter().find(|id| app.user_roles(*id).iter().any(|r| r == "administrator")))
        .unwrap_or(1)
}

thread_local! {
    /// The user the next in-process API request runs as (call_route); taken by that request.
    pub static AS_USER: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// Serve /rp-json/… (also /wp-json/ for WordPress API clients, or ?rest_route=…).
pub fn handle(app: &App, req: &Req) -> Resp {
    // A plugin's host call is part of the request that plugin is answering, not a new one: firing
    // `init` for it would call the plugins again (each host call in an `init` callback starting
    // another `init`, until the call times out).
    // Only a real host call: the route the request is answered by (rest_route wins, as below) and a
    // valid plugin token.
    let route = if req.get.has("rest_route") { req.get.str("rest_route") } else { req.path.trim_start_matches("/rp-json").trim_start_matches("/wp-json").to_string() };
    let host_call = req.method == "POST"
        && route.trim_end_matches('/') == "/rp/v1/host"
        && req.header("authorization").strip_prefix("Bearer ").is_some_and(|t| app.plugins.slug_for_token(app, t.trim()).is_some());
    if !host_call {
        crate::hooks::request_init(app, false);
    }
    // Browsers on allowed front-end origins (Settings › Headless) may call the API.
    let cors = crate::headless::cors_headers(app, req.header("origin"));
    if req.method == "OPTIONS" {
        let mut r = Resp::new(204, "text/plain", Vec::new());
        for (k, v) in &cors {
            r = r.header(k, v);
        }
        return r;
    }
    // A host call made while a visitor's request is answered shares that request's cache.
    if host_call {
        crate::reqcache::borrow(req.header("x-rp-request"));
    }
    let mut r = handle_inner(app, req);
    if host_call {
        crate::reqcache::give_back();
    }
    for (k, v) in cors {
        r = r.header(&k, &v);
    }
    // Sandboxed pages (theme previews, origin "null") read public data: an anonymous GET answers
    // what anyone can fetch, and `*` never carries cookies.
    if req.header("origin") == "null"
        && matches!(req.method.as_str(), "GET" | "HEAD")
        && crate::app::current_user_id() == 0
        && req.header("authorization").is_empty()
        && !r.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("access-control-allow-origin"))
    {
        r = r.header("Access-Control-Allow-Origin", "*");
    }
    r
}

/// Application passwords travel in every request, so only over https, or to this computer
/// (localhost and the .localhost/.test development names), where nothing crosses a network.
fn secure_enough(app: &App, req: &Req) -> bool {
    req.header("x-forwarded-proto") == "https" || app.home_url("/").starts_with("https://") || local_host(req.header("host"))
}

fn local_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1") || name.ends_with(".localhost") || name.ends_with(".test")
}

#[cfg(test)]
mod https_tests {
    #[test]
    fn app_passwords_only_local_without_https() {
        for h in ["localhost", "localhost:8080", "127.0.0.1:3000", "[::1]:8080", "shop.localhost", "site.test:80"] {
            assert!(super::local_host(h), "{h}");
        }
        for h in ["example.com", "localhost.example.com", "127.0.0.1.nip.io", "[2001:db8::1]", "test", ""] {
            assert!(!super::local_host(h), "{h}");
        }
    }
}

fn handle_inner(app: &App, req: &Req) -> Resp {
    let route = if req.get.has("rest_route") { req.get.str("rest_route") } else { req.path.trim_start_matches("/rp-json").trim_start_matches("/wp-json").to_string() };
    let route = if route.is_empty() { "/".to_string() } else { route };
    let mut c = ctx();
    let auth = req.header("authorization").to_string();
    if let Some(uid) = AS_USER.with(|a| a.take()) {
        // An agent's call_route as a given user (set only in this thread, never from a request).
        c.user_id = uid;
    } else if let Some(token) = auth.strip_prefix("Bearer ").map(str::trim).filter(|t| t.starts_with("rpat_")) {
        // An app's access token (apptokens.rs): the signed-in user, as with a cookie.
        if !secure_enough(app, req) {
            return to_resp(err(401, "rest_https_required", "Access tokens need https. Serve the site over https (or use it from this computer)."));
        }
        // Sign-in, refresh and sign-out work whatever access token an app still attaches.
        let token_route = route.starts_with("/rp/v1/token") && !route.starts_with("/rp/v1/token/sessions");
        match crate::apptokens::verify(app, token) {
            Ok(uid) => c.user_id = uid,
            Err(_) if token_route => {}
            Err("expired") => return to_resp(err(401, "rest_token_expired", "The access token has expired. Get a new one with the refresh token (POST /rp-json/rp/v1/token/refresh).")),
            Err(_) => return to_resp(err(401, "rest_invalid_token", "The access token is not valid. Sign in again.")),
        }
    } else if let Some(token) = auth.strip_prefix("Bearer ") {
        match app.plugins.slug_for_token(app, token.trim()) {
            Some(slug) => {
                c.user_id = plugin_acting_user(app);
                c.plugin = Some(slug);
            }
            None => return to_resp(err(401, "rest_invalid_token", "The plugin token is not valid.")),
        }
    } else if let Some(basic) = auth.strip_prefix("Basic ") {
        use base64::Engine;
        let decoded = base64::engine::general_purpose::STANDARD.decode(basic.trim()).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
        let (login, pass) = decoded.split_once(':').unwrap_or(("", ""));
        if !secure_enough(app, req) {
            // As WordPress: a password sent in the clear can be read on the way.
            return to_resp(err(401, "application_passwords_disabled", "Application passwords need https. Serve the site over https (or use it from this computer)."));
        }
        let counted = app.throttle_name(login);
        let gate = crate::throttle::gate("api", &req.remote, &counted);
        if let crate::throttle::Gate::Wait(wait) = gate {
            return to_resp(err(429, "too_many_attempts", &crate::throttle::wait_message(wait)));
        }
        // An account over its limit gets the wrong-password answer (see throttle::Gate::Hold).
        // The same work either way (a held account answering sooner would show it is held).
        let checked = app.check_app_password(login, pass);
        match if gate == crate::throttle::Gate::Go { checked } else { None } {
            Some(uid) => {
                crate::throttle::succeeded("api", &req.remote, &counted);
                c.user_id = uid
            }
            None => {
                crate::throttle::failed("api", &req.remote, &counted);
                return to_resp(err(401, "incorrect_password", "The provided password is an invalid application password."));
            }
        }
    } else if c.user_id > 0 {
        // Cookie authentication needs a nonce (CSRF protection), as in WordPress.
        let nonce = if !req.header("x-rp-nonce").is_empty() {
            req.header("x-rp-nonce").to_string()
        } else if !req.header("x-wp-nonce").is_empty() {
            req.header("x-wp-nonce").to_string()
        } else {
            req.param("_wpnonce")
        };
        if nonce.is_empty() {
            c.user_id = 0;
        } else if !app.verify_nonce(&nonce, "wp_rest", c.user_id, &crate::app::session_token()) {
            return to_resp(err(403, "rest_cookie_invalid_nonce", "Cookie check failed"));
        }
    }
    set_ctx(c);
    // rest_authentication_errors: plugins may refuse API requests (a string is the reason). They
    // can deny, never grant: core and plugin permission checks still apply to whatever passes.
    if crate::hooks::checks(app, "rest_authentication_errors") {
        // A plugin that fails here refuses the request (503: try again), never lets it through.
        let v = match crate::hooks::apply_filters_strict(app, "rest_authentication_errors", Value::Null, &[json!({"route": route, "method": req.method, "user": crate::app::current_user_id()})]) {
            Ok(v) => v,
            Err(_) => return to_resp(err(503, "rest_authentication_unavailable", crate::hooks::SECURITY_CHECK_FAILED)),
        };
        if let Some(reason) = v.as_str().filter(|r| !r.is_empty()).or_else(|| v["message"].as_str()) {
            let status = if crate::app::current_user_id() > 0 { 403 } else { 401 };
            return to_resp(err(status, "rest_forbidden", reason));
        }
    }
    let mut params = Map::new();
    for (k, v) in req.get.0.iter().chain(req.post.0.iter()) {
        let key = k.trim_end_matches("[]").to_string();
        if k.ends_with("[]") {
            let entry = params.entry(key).or_insert_with(|| json!([]));
            if let Value::Array(a) = entry {
                a.push(json!(v));
            }
        } else {
            params.insert(key, json!(v));
        }
    }
    // A JSON body adds parameters to writes; a GET or HEAD body is ignored, as in WordPress.
    if req.method != "GET" && req.method != "HEAD" {
        if let Some(Value::Object(body)) = req.json() {
            params.extend(body);
        }
    }
    params.remove("rest_route");
    let method = match req.header("x-http-method-override") {
        "" => req.method.clone(),
        m => m.to_uppercase(),
    };
    let ct = req.header("content-type");
    let rr = RestReq {
        method,
        route,
        params,
        headers: req.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        files: req.files.clone(),
        // A file sent as the raw body (Content-Disposition: attachment; filename=…) is kept
        // whatever content type the client claims.
        raw_body: if req.header("content-disposition").contains("filename=") || !(ct.starts_with("multipart/") || ct.contains("json") || ct.contains("urlencoded")) {
            req.body.clone()
        } else {
            vec![]
        },
    };
    if let Some(rest) = rr.route.strip_prefix("/rp/v1/token").filter(|r| r.is_empty() || r.starts_with('/')) {
        let bearer = auth.strip_prefix("Bearer ").map(str::trim).filter(|t| t.starts_with("rpat_"));
        let (status, data) = crate::apptokens::rest(app, &rr.method, rest, &rr.params, &req.remote, secure_enough(app, req), bearer);
        return to_resp(Out { status, data, headers: vec![("Cache-Control".into(), "no-store".into())] });
    }
    let mut out = match route_request(app, &rr) {
        Ok(o) | Err(o) => o,
    };
    apply_fields(&rr.params, &mut out);
    if rr.params.contains_key("_envelope") {
        out.data = json!({"body": out.data, "status": out.status, "headers": out.headers.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<Map<_, _>>()});
        out.status = 200;
    }
    to_resp(out)
}

/// `_fields=id,meta.rating` (or `_fields[]=…`): only those fields of a successful answer, in
/// HTTP and internal requests (plugins' rest calls) alike.
fn apply_fields(params: &Map<String, Value>, out: &mut Out) {
    if out.status >= 400 {
        return;
    }
    let fields = match params.get("_fields") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(","),
        _ => return,
    };
    out.data = pick_fields(std::mem::take(&mut out.data), &fields);
}

/// WordPress's rest_filter_response_fields: `a` keeps the field, `a.b` only that part of it.
fn pick_fields(v: Value, fields: &str) -> Value {
    let paths: Vec<Vec<&str>> = fields.split(',').map(str::trim).filter(|f| !f.is_empty()).map(|f| f.split('.').collect()).collect();
    if paths.is_empty() {
        return v;
    }
    let refs: Vec<&[&str]> = paths.iter().map(|p| p.as_slice()).collect();
    // Values are moved, not copied; a nested list is only built for a key asked with dots.
    fn pick(o: Value, paths: &[&[&str]]) -> Value {
        let Value::Object(m) = o else { return o };
        let mut out = Map::new();
        for (k, val) in m {
            let mut whole = false;
            let mut nested = false;
            for p in paths.iter().filter(|p| p[0] == k) {
                if p.len() == 1 {
                    whole = true;
                } else {
                    nested = true;
                }
            }
            if whole || (nested && !val.is_object()) {
                out.insert(k, val);
            } else if nested {
                let sub: Vec<&[&str]> = paths.iter().filter(|p| p[0] == k && p.len() > 1).map(|p| &p[1..]).collect();
                out.insert(k, pick(val, &sub));
            }
        }
        Value::Object(out)
    }
    match v {
        Value::Array(a) => Value::Array(a.into_iter().map(|o| pick(o, &refs)).collect()),
        other => pick(other, &refs),
    }
}

/// Marks an Out whose data is base64 bytes to send as they are (plugins can't set it).
const RAW_BODY: &str = "X-RP-Raw-Body";

fn to_resp(o: Out) -> Resp {
    if o.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(RAW_BODY)) {
        use base64::Engine;
        let bytes = o.data.as_str().and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok()).unwrap_or_default();
        let ct = o.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.clone()).unwrap_or_else(|| "application/octet-stream".into());
        let mut r = Resp::new(o.status, &ct, bytes).header("X-Content-Type-Options", "nosniff");
        for (k, v) in o.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("content-type") && !k.eq_ignore_ascii_case(RAW_BODY) && !k.eq_ignore_ascii_case("x-content-type-options")) {
            r = r.header(k, v);
        }
        return r;
    }
    // A route that sets a non-JSON Content-Type and returns a string (XML, text, CSV…) sends it as is.
    let ct = o.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.clone());
    if let (Some(ct), Some(body)) = (&ct, o.data.as_str()) {
        if !ct.contains("json") {
            let mut r = Resp::new(o.status, ct, body.as_bytes().to_vec());
            for (k, v) in o.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("content-type")) {
                r = r.header(k, v);
            }
            return r;
        }
    }
    let mut r = Resp::json(o.status, &o.data)
        .header("Access-Control-Expose-Headers", "X-WP-Total, X-WP-TotalPages, Link")
        .header("X-Robots-Tag", "noindex")
        .header("Cache-Control", "no-cache, must-revalidate, max-age=0");
    // A route's own Cache-Control replaces the default (one header, not two).
    if o.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cache-control")) {
        r.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("cache-control"));
    }
    for (k, v) in o.headers {
        r = r.header(&k, &v);
    }
    r
}

/// Call a route from inside the server (plugins' `rest` host operation).
pub fn internal_request(app: &App, method: &str, path: &str, body: Value) -> (u16, Value, Vec<(String, String)>) {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let mut params = Map::new();
    for (k, v) in form_urlencoded::parse(query.as_bytes()) {
        params.insert(k.trim_end_matches("[]").to_string(), json!(v.to_string()));
    }
    if let Value::Object(b) = body {
        params.extend(b);
    }
    let route = format!("/{}", route.trim_start_matches("/rp-json").trim_start_matches("/wp-json").trim_start_matches('/'));
    let rr = RestReq { method: method.to_uppercase(), route, params, headers: vec![], files: vec![], raw_body: vec![] };
    let mut out = match route_request(app, &rr) {
        Ok(o) | Err(o) => o,
    };
    apply_fields(&rr.params, &mut out);
    (out.status, out.data, out.headers)
}

/// Puts the request context back when a cross-plugin call ends.
struct CtxRestore(Option<crate::app::RequestCtx>);
impl Drop for CtxRestore {
    fn drop(&mut self) {
        if let Some(c) = self.0.take() {
            crate::app::set_ctx(c);
        }
    }
}
fn scopeguard_ctx(prev: crate::app::RequestCtx, active: bool) -> CtxRestore {
    CtxRestore(active.then_some(prev))
}

fn route_request(app: &App, r: &RestReq) -> Result {
    hooks::do_action(app, "rest_api_init", &[]);
    let route = r.route.trim_end_matches('/');
    let route = if route.is_empty() { "/" } else { route };
    let m = r.method.as_str();
    if route == "/" {
        return ok(site::index(app));
    }
    // Plugin routes first: a plugin may add its own namespace.
    let plugin_route = app
        .registry
        .read()
        .routes
        .iter()
        .find(|pr| {
            let rest = route.strip_prefix(&format!("/{}", pr.namespace)).filter(|r| r.is_empty() || r.starts_with('/'));
            rest.is_some_and(|rest| pr.pattern.as_ref().is_some_and(|p| p.is_match(rest))) && pr.methods.iter().any(|x| x == m || x == "ANY" || (m == "HEAD" && x == "GET"))
        })
        .cloned();
    if let Some(pr) = plugin_route {
        // Changes from other sites carrying the visitor's cookies are refused (csrf.rs).
        if pr.csrf && !crate::csrf::site_exempt(app, &format!("/rp-json{route}")) {
            let hdr = |name: &str| r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()).unwrap_or_default();
            let cookie_hdr = hdr("cookie");
            let jar: Vec<(&str, &str)> = cookie_hdr.split(';').filter_map(|c| c.trim().split_once('=')).collect();
            let token_cookie = crate::csrf::cookie_of(|n| jar.iter().find(|(k, _)| *k == n).map(|(_, v)| *v)).map(String::from);
            let field = r.s(crate::csrf::FIELD);
            if !crate::csrf::allowed(app, m, &hdr, token_cookie.as_deref(), field.as_deref()) {
                return Err(err(419, "rp_csrf", "This request came from another site, or the page is too old. Reload the page and try again."));
            }
        }
        // A plugin calling another plugin's route (with its own token) does so as a visitor, never
        // as the administrator it acts as for its own host calls.
        let caller = ctx().plugin;
        let cross_plugin = caller.as_ref().is_some_and(|c| *c != pr.source);
        let prev_ctx = ctx();
        if cross_plugin {
            crate::app::set_ctx(crate::app::RequestCtx { user_id: 0, plugin: None, ..ctx() });
        }
        let _restore = scopeguard_ctx(prev_ctx, cross_plugin);
        // Never hand a plugin the visitor's credentials (session cookie, authorization, nonces).
        const PRIVATE: &[&str] = &["cookie", "authorization", "proxy-authorization", "x-rp-nonce", "x-wp-nonce", "x-rp-admin", "x-wp-rs-token"];
        let headers: Map<String, Value> = r.headers.iter().filter(|(k, _)| !PRIVATE.contains(&k.to_ascii_lowercase().as_str())).map(|(k, v)| (k.clone(), json!(v))).collect();
        let args = json!({"method": m, "route": route, "params": r.params, "body": r.params, "headers": headers});
        return match app.plugins.call(app, &pr.source, "rest", route, &[args]) {
            Ok(reply) => {
                let res = reply.result.unwrap_or(Value::Null);
                let status = res.get("status").and_then(|s| s.as_u64()).filter(|s| (100..600).contains(s)).unwrap_or(200) as u16;
                let mut headers: Vec<(String, String)> = res
                    .get("headers")
                    .and_then(|h| h.as_object())
                    // Plugins can't set cookies on the site's origin or break header framing.
                    .map(|h| {
                        h.iter()
                            .filter(|(k, _)| !k.to_ascii_lowercase().starts_with("set-cookie") && !k.eq_ignore_ascii_case(RAW_BODY) && !k.contains(['\r', '\n', ':']))
                            .map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string()).replace(['\r', '\n'], " ")))
                            .collect()
                    })
                    .unwrap_or_default();
                // A file from the plugin's private folder, or bytes: sent as they are.
                if let Some(o) = res.as_object().filter(|o| o.get("file").is_some_and(|f| f.is_string())) {
                    return match crate::plugins::files::response(app, &pr.source, o, status) {
                        Ok(resp) if resp.body.len() <= 50 << 20 => {
                            let mut h: Vec<(String, String)> = resp.headers.clone();
                            h.push((RAW_BODY.into(), "base64".into()));
                            Ok(Out { status, data: json!(base64::engine::general_purpose::STANDARD.encode(&resp.body)), headers: h })
                        }
                        Ok(_) => Err(err(500, "rest_plugin_error", "Files over 50 MB are sent from a plugin page, not a REST route.")),
                        Err(e) => Err(err(500, "rest_plugin_error", &e)),
                    };
                }
                if let Some(b) = res.get("body_base64").and_then(|b| b.as_str()) {
                    if base64::engine::general_purpose::STANDARD.decode(b.trim()).is_err() {
                        return Err(err(500, "rest_plugin_error", "body_base64 isn't valid base64."));
                    }
                    headers.push((RAW_BODY.into(), "base64".into()));
                    return Ok(Out { status, data: json!(b.trim()), headers });
                }
                Ok(Out { status, data: res.get("data").cloned().unwrap_or(Value::Null), headers })
            }
            Err(e) => Err(err(500, "rest_plugin_error", &e)),
        };
    }
    // A plugin (its token, or a host call) only reaches what its permissions allow.
    if let Some(slug) = ctx().plugin {
        if let Some(need) = crate::plugins::permissions::rest_needs(&slug, m, route) {
            let perms = app.plugins.find(app, &slug).map(|p| p.manifest.permissions).unwrap_or(Some(vec![]));
            if !crate::plugins::permissions::has(&perms, need) {
                return Err(err(403, "rest_plugin_permission", &crate::plugins::permissions::denied(&slug, need, &format!("{m} {route}"))));
            }
        }
    }
    let seg: Vec<&str> = route.trim_start_matches('/').split('/').collect();
    if seg[0] == "rp" && seg.get(1) == Some(&"v1") && seg.get(2) == Some(&"ai") {
        return crate::ai::rest::route(app, r, &seg[3..]);
    }
    if (seg[0] == "rp" || seg[0] == "wp-rs") && seg.get(1) == Some(&"v1") {
        return site::rustpress_routes(app, r, &seg[2..]);
    }
    if seg[0] != "wp" || seg.get(1) != Some(&"v2") {
        return Err(no_route());
    }
    let base = seg.get(2).copied().unwrap_or("");
    if base.is_empty() {
        return ok(site::namespace_index(app, "wp/v2"));
    }
    let id_of = |i: usize| -> Option<i64> { seg.get(i).and_then(|s| s.parse().ok()) };
    let pt = app.registry.read().post_types.iter().find(|p| p.rest_base == base && (p.in_rest() || crate::rest::plugin_call())).cloned();
    if let Some(pt) = pt {
        return content::posts_route(app, r, &pt.name, &seg, id_of(3));
    }
    let tax = app.registry.read().taxonomies.iter().find(|t| t.rest_base == base && (t.in_rest() || crate::rest::plugin_call())).cloned();
    if let Some(tax) = tax {
        return content::terms_route(app, r, &tax.name, &seg, id_of(3));
    }
    match base {
        "comments" => people::comments_route(app, r, &seg, id_of(3)),
        "users" => people::users_route(app, r, &seg),
        _ => site::site_route(app, r, &seg),
    }
}
