//! MCP connections: how AI apps outside the site (Claude, ChatGPT, Claude Code, Cursor…) use its
//! tools, with the powers the owner chose and nothing more.
//!
//! * The endpoint is `/rp-mcp` (MCP over HTTP: one JSON-RPC message per POST, JSON replies).
//! * Every caller is a **connection** (AI › Connections): a name, the abilities it has (content,
//!   site, code, deploy), a mode (`read`: only tools that look; `draft`: also drafts and workspace
//!   files; `full`: everything, with live changes still waiting for the owner's approval), an
//!   optional list of allowed tools, an expiry, an optional IP allow-list and a rate limit. Its key
//!   (`rpmcp_<id>_<secret>`) is shown once; only a hash is kept. Every call is in the audit log.
//! * Connectors that add servers by URL (Claude.ai, ChatGPT) sign in with OAuth 2.1: discovery
//!   metadata, dynamic client registration, an authorization page where the owner picks the powers
//!   (authorization code with PKCE S256 only), and access and refresh tokens. Approving creates a
//!   connection like any other, revocable in one click.

use crate::ai::tools::{self, RunCtx};
use crate::app::App;
use crate::http::{Req, Resp};
use crate::util::{esc_attr, esc_html};
use parking_lot::Mutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::LazyLock;

const OPTION: &str = "rp_ai_connections";
const CLIENTS: &str = "rp_ai_oauth_clients";
const CODES: &str = "rp_ai_oauth_codes";
pub const ENDPOINT: &str = "/rp-mcp";
const ABILITIES: &[&str] = &["content", "site", "code", "deploy"];

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

fn list(app: &App) -> Vec<Value> {
    app.opt_json(OPTION).as_array().cloned().unwrap_or_default()
}

fn save_list(app: &App, l: &[Value]) {
    app.update_option_json(OPTION, &json!(l));
}

/// Connections, clients and codes are read, changed and written back under one lock, so two
/// requests at once (a refresh and a use, two approvals) can't overwrite each other's change.
static STORE: Mutex<()> = Mutex::new(());

fn edit_list<T>(app: &App, f: impl FnOnce(&mut Vec<Value>) -> T) -> T {
    let _g = STORE.lock();
    let mut l = list(app);
    let out = f(&mut l);
    save_list(app, &l);
    out
}

fn edit_map<T>(app: &App, option: &str, f: impl FnOnce(&mut serde_json::Map<String, Value>) -> T) -> T {
    let _g = STORE.lock();
    let mut m = app.opt_json(option).as_object().cloned().unwrap_or_default();
    let out = f(&mut m);
    app.update_option_json(option, &Value::Object(m));
    out
}

/// OAuth access tokens last an hour; the client refreshes them (keys made by hand don't expire
/// this way).
const ACCESS_SECONDS: i64 = 3600;

pub fn endpoint_url(app: &App) -> String {
    app.home_url(ENDPOINT)
}

/// A new connection; returns its key (shown once).
#[allow(clippy::too_many_arguments)]
pub fn create(app: &App, name: &str, user: i64, abilities: &[String], mode: &str, tools_allow: &[String], expires_days: i64, ips: &[String], rate: u64, client: &str) -> (String, String) {
    let id = crate::util::random_token(10).to_ascii_lowercase();
    let secret = crate::util::random_token(32);
    let abilities: Vec<String> = abilities.iter().filter(|a| ABILITIES.contains(&a.as_str())).cloned().collect();
    let mode = match mode {
        "draft" | "full" => mode,
        _ => "read",
    };
    edit_list(app, |l| {
        l.push(json!({
            "id": id, "name": name.chars().take(80).collect::<String>(), "user": user, "abilities": abilities, "mode": mode,
            "tools": tools_allow, "expires": if expires_days > 0 { now() + expires_days * 86_400 } else { 0 },
            "ips": ips, "rate": rate.clamp(1, 600), "created": now(), "secret": hash(&secret), "client": client,
            "last_used": 0, "last_ip": "", "calls": 0,
        }))
    });
    crate::ai::audit(app, json!({"event": "mcp_connection_created", "connection": id, "name": name, "abilities": abilities, "mode": mode, "user": user, "client": client}));
    (id.clone(), format!("rpmcp_{id}_{secret}"))
}

pub fn revoke(app: &App, id: &str, by: i64) {
    edit_list(app, |l| l.retain(|c| c["id"].as_str() != Some(id)));
    crate::ai::audit(app, json!({"event": "mcp_connection_revoked", "connection": id, "user": by}));
}

/// The connection a key belongs to, if it is valid now.
fn by_key(app: &App, key: &str) -> Option<Value> {
    let rest = key.strip_prefix("rpmcp_")?;
    let (id, secret) = rest.split_once('_')?;
    let c = list(app).into_iter().find(|c| c["id"].as_str() == Some(id))?;
    if !crate::util::ct_eq(c["secret"].as_str().unwrap_or("").as_bytes(), hash(secret).as_bytes()) {
        return None;
    }
    let exp = c["expires"].as_i64().unwrap_or(0);
    let access = c["access_expires"].as_i64().unwrap_or(0);
    ((exp == 0 || exp > now()) && (access == 0 || access > now())).then_some(c)
}

static RATE: LazyLock<Mutex<HashMap<String, (i64, u64)>>> = LazyLock::new(Default::default);
static USAGE: LazyLock<Mutex<HashMap<String, (i64, String, u64)>>> = LazyLock::new(Default::default);

fn rate_ok(id: &str, per_minute: u64) -> bool {
    let minute = now() / 60;
    let mut r = RATE.lock();
    if r.len() > 10_000 {
        r.clear();
    }
    let e = r.entry(id.to_string()).or_insert((minute, 0));
    if e.0 != minute {
        *e = (minute, 0);
    }
    e.1 += 1;
    e.1 <= per_minute
}

/// Record use (written at most once a minute per connection, so calls don't rewrite the option).
fn note_use(app: &App, id: &str, ip: &str) {
    let mut u = USAGE.lock();
    let e = u.entry(id.to_string()).or_insert((0, String::new(), 0));
    e.2 += 1;
    let flush = now() - e.0 >= 60 || e.1 != ip;
    e.1 = ip.to_string();
    if !flush {
        return;
    }
    e.0 = now();
    let calls = std::mem::take(&mut e.2);
    drop(u);
    edit_list(app, |l| {
        if let Some(c) = l.iter_mut().find(|c| c["id"].as_str() == Some(id)) {
            c["last_used"] = json!(now());
            c["last_ip"] = json!(ip);
            c["calls"] = json!(c["calls"].as_u64().unwrap_or(0) + calls);
        }
    });
}

/// Tools that only make sense inside a chat on the site. Every other tool the built-in agents have
/// is offered over MCP too (and the other way round): one registry, tools::all().
pub const CHAT_ONLY: &[&str] = &["ask_owner", "ask_agent"];

/// Tools that change what agents remember about the owner: only the site's own agents in chat.
pub const MEMORY_WRITE: &[&str] = &["remember", "forget"];

const OUTBOUND: &[&str] = &["fetch_url", "save_media_from_url"];

/// "Read" tools that still write: they copy installed code into the workspace or build it
/// (Tailwind, WASM) before reading. Not on read-only connections.
const BUILDS: &[&str] = &["check_project", "preview_theme", "screenshot_preview", "compare_installed", "browse"];

/// MCP for a caller outside a connection (the REST route): the same tool rules as a full-access
/// connection (nothing chat-only, no memory writes).
pub fn handle_unscoped(app: &App, rc: &RunCtx, msg: &Value) -> Option<Value> {
    let full = json!({"mode": "full"});
    if msg["method"] == "tools/call" {
        let name = msg.pointer("/params/name").and_then(|n| n.as_str()).unwrap_or("");
        if !tool_allowed(app, &full, name) {
            return Some(json!({"jsonrpc": "2.0", "id": msg["id"], "result": {"content": [{"type": "text", "text": format!("{name} isn't available here.")}], "isError": true}}));
        }
    }
    let mut resp = crate::ai::mcp::handle(app, rc, msg)?;
    if msg["method"] == "tools/list" {
        if let Some(t) = resp.pointer_mut("/result/tools").and_then(|t| t.as_array_mut()) {
            t.retain(|x| tool_allowed(app, &full, x["name"].as_str().unwrap_or("")));
        }
    }
    Some(resp)
}

/// Is this tool allowed for the connection (mode and allow-list)?
pub(crate) fn tool_allowed(app: &App, c: &Value, name: &str) -> bool {
    let allow: Vec<&str> = c["tools"].as_array().into_iter().flatten().filter_map(|t| t.as_str()).collect();
    if !allow.is_empty() && !allow.contains(&name) {
        return false;
    }
    if CHAT_ONLY.contains(&name) {
        return false; // there is no chat to ask in
    }
    // Memory shapes every future chat of the owner: an outside AI app may read it only on a
    // full-access connection, and never write it.
    if MEMORY_WRITE.contains(&name) || (name == "recall" && c["mode"].as_str().unwrap_or("full") != "full") {
        return false;
    }
    // Outside a chat nothing records which addresses the owner gave, so fetching any address
    // (a way to send site data out) only on a full-access connection.
    if OUTBOUND.contains(&name) && c["mode"].as_str().unwrap_or("full") != "full" {
        return false;
    }
    // An outside service's tool the owner lets run at once can still write or send data there:
    // only on full-access connections.
    if name.starts_with("mcp__") && c["mode"].as_str().unwrap_or("full") != "full" {
        return false;
    }
    if BUILDS.contains(&name) && c["mode"].as_str().unwrap_or("full") == "read" {
        return false;
    }
    let risk = tools::risk_of(app, name).unwrap_or_else(|| "ask".into());
    match c["mode"].as_str().unwrap_or("full") {
        "read" => risk == "read",
        "draft" => risk == "read" || risk == "draft",
        _ => true,
    }
}

fn unauthorized(app: &App, why: &str) -> Resp {
    Resp::json(401, &json!({"error": "invalid_token", "error_description": why}))
        .header("WWW-Authenticate", &format!("Bearer resource_metadata=\"{}\", error=\"invalid_token\"", app.home_url("/.well-known/oauth-protected-resource")))
        .header("Cache-Control", "no-store")
}

/// `/rp-mcp`: MCP over HTTP for a connection.
pub fn mcp_endpoint(app: &App, req: &Req) -> Resp {
    if req.method == "OPTIONS" {
        return Resp::new(204, "text/plain", Vec::new()).header("Allow", "POST, OPTIONS");
    }
    let auth = req.header("authorization");
    let Some(key) = auth.strip_prefix("Bearer ").map(str::trim) else { return unauthorized(app, "Sign in: this MCP server needs a connection key or an OAuth token.") };
    let Some(c) = by_key(app, key) else { return unauthorized(app, "The key is unknown, revoked or expired.") };
    if req.method != "POST" {
        return Resp::json(405, &json!({"error": "Use POST with one JSON-RPC message."})).header("Allow", "POST");
    }
    let id = c["id"].as_str().unwrap_or("").to_string();
    let ip = req.remote.clone();
    let ips: Vec<&str> = c["ips"].as_array().into_iter().flatten().filter_map(|i| i.as_str()).collect();
    if !ips.is_empty() && !ips.iter().any(|allowed| *allowed == ip) {
        crate::ai::audit(app, json!({"event": "mcp_refused", "connection": id, "reason": "ip", "ip": ip}));
        return Resp::json(403, &json!({"error": "This connection may not be used from this address."}));
    }
    if !rate_ok(&id, c["rate"].as_u64().unwrap_or(60)) {
        return Resp::json(429, &json!({"error": "Too many calls; slow down."})).header("Retry-After", "60");
    }
    let user = c["user"].as_i64().unwrap_or(0);
    crate::app::set_current_user(user);
    if !app.current_user_can("manage_options") {
        return unauthorized(app, "The administrator who created this connection no longer is one.");
    }
    note_use(app, &id, &ip);
    let msg: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let abilities: Vec<String> = c["abilities"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
    let rc = RunCtx { user, agent: format!("mcp:{}", c["name"].as_str().unwrap_or(&id)), abilities, conversation: String::new() };
    // tools/list and tools/call honour the connection's mode and allow-list.
    let method = msg["method"].as_str().unwrap_or("");
    if method == "tools/call" {
        let name = msg.pointer("/params/name").and_then(|n| n.as_str()).unwrap_or("");
        if !tool_allowed(app, &c, name) {
            return Resp::json(
                200,
                &json!({"jsonrpc": "2.0", "id": msg["id"], "result": {"content": [{"type": "text", "text": format!("This connection may not use {name} (mode “{}”). The owner can change it under AI › Connections.", c["mode"].as_str().unwrap_or(""))}], "isError": true}}),
            );
        }
    }
    let read_only = c["mode"].as_str().unwrap_or("full") == "read";
    tools::READ_ONLY_CALL.with(|r| r.set(read_only));
    let handled = crate::ai::mcp::handle(app, &rc, &msg);
    tools::READ_ONLY_CALL.with(|r| r.set(false));
    match handled {
        Some(mut resp) => {
            if method == "tools/list" {
                if let Some(t) = resp.pointer_mut("/result/tools").and_then(|t| t.as_array_mut()) {
                    t.retain(|x| tool_allowed(app, &c, x["name"].as_str().unwrap_or("")));
                }
            }
            Resp::json(200, &resp).header("Cache-Control", "no-store")
        }
        None => Resp::new(202, "application/json", Vec::new()),
    }
}

// ------------------------------------------------------------------ OAuth 2.1

pub fn protected_resource(app: &App) -> Resp {
    Resp::json(
        200,
        &json!({"resource": endpoint_url(app), "authorization_servers": [app.home_url("/").trim_end_matches('/')], "bearer_methods_supported": ["header"], "resource_name": app.blogname()}),
    )
    .header("Cache-Control", "public, max-age=3600")
}

pub fn authorization_server(app: &App) -> Resp {
    let base = app.home_url("/").trim_end_matches('/').to_string();
    Resp::json(
        200,
        &json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/rp-oauth/authorize"),
            "token_endpoint": format!("{base}/rp-oauth/token"),
            "registration_endpoint": format!("{base}/rp-oauth/register"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"],
            "scopes_supported": ABILITIES,
        }),
    )
    .header("Cache-Control", "public, max-age=3600")
}

fn oauth_error(status: u16, code: &str, desc: &str) -> Resp {
    Resp::json(status, &json!({"error": code, "error_description": desc})).header("Cache-Control", "no-store")
}

/// Redirect addresses a client may use: https, or http on this machine (desktop apps); never
/// with a user name or password in them (`https://trusted.example@evil.example/` shows one host
/// and goes to another).
fn redirect_ok(u: &str) -> bool {
    if u.len() >= 500 || u.contains(['#', ' ', '<', '>', '"', '\\']) {
        return false;
    }
    let Ok(parsed) = url::Url::parse(u) else { return false };
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.fragment().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else { return false };
    match parsed.scheme() {
        "https" => true,
        "http" => ["localhost", "127.0.0.1", "[::1]"].contains(&host),
        _ => false,
    }
}

/// The host a redirect address goes to, as the browser will see it.
fn redirect_host(u: &str) -> String {
    url::Url::parse(u)
        .ok()
        .and_then(|p| {
            p.host_str().map(|h| match p.port() {
                Some(port) => format!("{h}:{port}"),
                None => h.to_string(),
            })
        })
        .unwrap_or_default()
}

/// RFC 7591 dynamic client registration (public clients with PKCE).
pub fn register(app: &App, req: &Req) -> Resp {
    if req.method != "POST" {
        return oauth_error(405, "invalid_request", "POST the client's metadata.");
    }
    if let Some(wait) = crate::throttle::blocked("oauth-register", &req.remote, "") {
        return oauth_error(429, "slow_down", &crate::throttle::wait_message(wait));
    }
    crate::throttle::failed("oauth-register", &req.remote, "");
    let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let uris: Vec<String> = v["redirect_uris"].as_array().into_iter().flatten().filter_map(|u| u.as_str().map(String::from)).take(5).collect();
    if uris.is_empty() || !uris.iter().all(|u| redirect_ok(u)) {
        return oauth_error(400, "invalid_redirect_uri", "Redirect addresses must be https (or http on localhost).");
    }
    let name: String = crate::util::strip_tags(v["client_name"].as_str().unwrap_or("MCP client")).chars().take(80).collect();
    let client_id = format!("rpc_{}", crate::util::random_token(20));
    let full = edit_map(app, CLIENTS, |clients| {
        // Registrations nobody approved within a day go; approved ones stay while they have a
        // connection. Anyone may register, so a flood only ever pushes out the oldest unapproved.
        let cutoff = now() - 86_400;
        clients.retain(|_, c| c["used"] == true || c["created"].as_i64().unwrap_or(0) > cutoff);
        while clients.len() >= 200 {
            let oldest = clients.iter().filter(|(_, c)| c["used"] != true).min_by_key(|(_, c)| c["created"].as_i64().unwrap_or(0)).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    clients.remove(&k);
                }
                None => return true,
            }
        }
        clients.insert(client_id.clone(), json!({"name": name, "redirect_uris": uris, "created": now(), "used": false}));
        false
    });
    if full {
        return oauth_error(400, "invalid_client_metadata", "Too many approved apps; revoke unused ones under AI › Connections.");
    }
    Resp::json(201, &json!({"client_id": client_id, "client_id_issued_at": now(), "client_name": name, "redirect_uris": uris, "token_endpoint_auth_method": "none", "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"]})).header("Cache-Control", "no-store")
}

/// The owner approves (or refuses) a client, choosing its powers.
pub fn authorize(app: &App, req: &Req) -> Resp {
    let q = if req.is_post() { &req.post } else { &req.get };
    let client_id = q.str("client_id");
    let redirect = q.str("redirect_uri");
    let clients = app.opt_json(CLIENTS);
    let Some(client) = clients.get(&client_id).cloned() else { return crate::login::die(app, "Unknown app", "<p>This app isn't registered with the site. Add the connector again.</p>", 400) };
    if !client["redirect_uris"].as_array().is_some_and(|l| l.iter().any(|u| u.as_str() == Some(redirect.as_str()))) {
        return crate::login::die(app, "Wrong address", "<p>The app asked to return to an address it didn't register.</p>", 400);
    }
    let back = |params: &[(&str, &str)]| {
        let mut u = redirect.clone();
        u.push(if u.contains('?') { '&' } else { '?' });
        u.push_str(&params.iter().map(|(k, v)| format!("{k}={}", crate::util::url_encode(v))).collect::<Vec<_>>().join("&"));
        Resp::redirect(&u)
    };
    let state = q.str("state");
    // A bad request gets a page here, not a redirect: anyone can register a client, so sending
    // browsers on to its address before an administrator has looked would make this an open redirect.
    if q.str("response_type") != "code" || q.str("code_challenge_method") != "S256" || q.str("code_challenge").len() < 43 || q.str("code_challenge").len() > 128 {
        return crate::login::die(app, "Can't connect", "<p>The app must use the authorization code flow with PKCE (S256).</p>", 400);
    }
    let uid = crate::app::current_user_id();
    if uid == 0 {
        return Resp::redirect(&app.site_url(&format!("/rp-login?redirect_to={}", crate::util::url_encode(&req.full_path()))));
    }
    if !app.current_user_can("manage_options") {
        return crate::login::die(app, "Administrators only", "<p>Only an administrator can connect AI apps to this site.</p>", 403);
    }
    let nonce_action = format!("rp-oauth-{client_id}");
    if req.is_post() {
        if !app.verify_nonce(&req.post.str("_wpnonce"), &nonce_action, uid, &crate::app::session_token()) {
            return crate::login::die(app, "Expired", "<p>The page expired. Go back and try again.</p>", 403);
        }
        if req.post.str("decision") != "allow" {
            return back(&[("error", "access_denied"), ("state", &state)]);
        }
        let abilities: Vec<String> = req.post.all("abilities").into_iter().filter(|a| ABILITIES.contains(&a.as_str())).collect();
        let days = req.post.i64("expires").clamp(0, 3650);
        let (conn_id, key) = create(app, client["name"].as_str().unwrap_or("MCP app"), uid, &abilities, &req.post.str("mode"), &[], days, &[], 120, &format!("oauth:{client_id}"));
        let code = crate::util::random_token(32);
        edit_map(app, CODES, |codes| {
            codes.retain(|_, c| c["expires"].as_i64().unwrap_or(0) > now());
            codes.insert(
                hash(&code),
                json!({"client_id": client_id, "redirect_uri": redirect, "challenge": q.str("code_challenge"), "connection": conn_id, "key": crate::ai::encrypt(app, &key), "expires": now() + 600}),
            );
        });
        edit_map(app, CLIENTS, |clients| {
            if let Some(c) = clients.get_mut(&client_id) {
                c["used"] = json!(true);
            }
        });
        return back(&[("code", &code), ("state", &state)]);
    }
    let host = redirect_host(&redirect);
    let hidden: String = ["client_id", "redirect_uri", "state", "response_type", "code_challenge", "code_challenge_method", "scope", "resource"]
        .iter()
        .map(|k| format!("<input type=\"hidden\" name=\"{k}\" value=\"{}\">", esc_attr(&q.str(k))))
        .collect();
    let asked: Vec<String> = q.str("scope").split_whitespace().map(String::from).collect();
    let boxes: String = [
        ("content", "Read and edit content (drafts; publishing waits for your approval)"),
        ("site", "Look at the site: settings, plugins, themes, logs, database structure"),
        ("code", "Write themes and plugins in the agent workspace"),
        ("deploy", "Propose installing themes and plugins (you approve each one)"),
    ]
    .iter()
    .map(|(k, l)| {
        format!(
            "<label style=\"display:block;margin:6px 0\"><input type=\"checkbox\" name=\"abilities[]\" value=\"{k}\"{}> <b>{k}</b>: {l}</label>",
            if asked.is_empty() && *k == "content" || asked.iter().any(|a| a == k) { " checked" } else { "" }
        )
    })
    .collect();
    let body = format!(
        "<p><b>{name}</b> wants to use this site's tools through MCP. It will return to <code>{host}</code>.</p><form method=\"post\">{hidden}<input type=\"hidden\" name=\"_wpnonce\" value=\"{nonce}\"><h3>What it may do</h3>{boxes}<h3>Mode</h3><label style=\"display:block\"><input type=\"radio\" name=\"mode\" value=\"read\" checked> Read only (it can look, not change)</label><label style=\"display:block\"><input type=\"radio\" name=\"mode\" value=\"draft\"> Drafts (drafts and workspace files, nothing live)</label><label style=\"display:block\"><input type=\"radio\" name=\"mode\" value=\"full\"> Full (live changes still wait for your approval)</label><h3>For how long</h3><select name=\"expires\"><option value=\"30\">30 days</option><option value=\"90\" selected>90 days</option><option value=\"365\">1 year</option><option value=\"0\">Until I revoke it</option></select><p style=\"margin-top:18px\"><button class=\"button button-primary\" name=\"decision\" value=\"allow\">Allow</button> <button class=\"button\" name=\"decision\" value=\"deny\">Deny</button></p><p style=\"color:var(--rp-text-muted)\">You can revoke it any time under AI › Connections.</p></form>",
        name = esc_html(client["name"].as_str().unwrap_or("An app")),
        host = esc_html(&host),
        nonce = app.create_nonce(&nonce_action, uid, &crate::app::session_token()),
    );
    crate::login::die(app, "Connect an AI app", &body, 200).header("X-Frame-Options", "DENY").header("Content-Security-Policy", "frame-ancestors 'none'")
}

/// Token endpoint: authorization_code (with the PKCE verifier) and refresh_token.
pub fn token(app: &App, req: &Req) -> Resp {
    if req.method != "POST" {
        return oauth_error(405, "invalid_request", "POST to the token endpoint.");
    }
    let p = if req.post.0.is_empty() {
        // Some clients send JSON.
        let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
        crate::http::Params(v.as_object().map(|o| o.iter().map(|(k, x)| (k.clone(), x.as_str().map(String::from).unwrap_or_else(|| x.to_string()))).collect()).unwrap_or_default())
    } else {
        req.post.clone()
    };
    match p.str("grant_type").as_str() {
        "authorization_code" => {
            // Single use, even when the rest fails: taken out under the lock.
            let Some(c) = edit_map(app, CODES, |codes| codes.remove(&hash(&p.str("code")))) else { return oauth_error(400, "invalid_grant", "The code is unknown or already used.") };
            if c["expires"].as_i64().unwrap_or(0) < now() || c["client_id"].as_str() != Some(p.str("client_id").as_str()) || c["redirect_uri"].as_str() != Some(p.str("redirect_uri").as_str()) {
                return oauth_error(400, "invalid_grant", "The code doesn't match this client or has expired.");
            }
            use base64::Engine;
            let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(p.str("code_verifier").as_bytes()));
            if p.str("code_verifier").len() < 43 || !crate::util::ct_eq(challenge.as_bytes(), c["challenge"].as_str().unwrap_or("").as_bytes()) {
                if let Some(id) = c["connection"].as_str() {
                    revoke(app, id, 0);
                }
                return oauth_error(400, "invalid_grant", "The PKCE verifier doesn't match.");
            }
            let Some(key) = c["key"].as_str().and_then(|k| crate::ai::decrypt(app, k)) else { return oauth_error(500, "server_error", "The connection is gone.") };
            let refresh = issue_refresh(app, c["connection"].as_str().unwrap_or(""));
            Resp::json(
                200,
                &json!({"access_token": key, "token_type": "Bearer", "expires_in": ACCESS_SECONDS, "refresh_token": refresh, "scope": connection_scope(app, c["connection"].as_str().unwrap_or(""))}),
            )
            .header("Cache-Control", "no-store")
        }
        "refresh_token" => {
            let r = p.str("refresh_token");
            let Some((id, _)) = r.strip_prefix("rprt_").and_then(|x| x.split_once('_')) else { return oauth_error(400, "invalid_grant", "Unknown refresh token.") };
            let id = id.to_string();
            enum Out {
                Ok(String, String, String),
                Err(&'static str),
                Reused,
            }
            let out = edit_list(app, |l| {
                let Some(c) = l.iter_mut().find(|c| c["id"].as_str() == Some(id.as_str())) else { return Out::Err("The connection was revoked.") };
                let h = hash(&r);
                if !crate::util::ct_eq(c["refresh"].as_str().unwrap_or("").as_bytes(), h.as_bytes()) {
                    // A refresh token that was already exchanged: someone else has a copy (RFC 9700
                    // §4.14). The whole connection ends; the owner reconnects.
                    if crate::util::ct_eq(c["refresh_prev"].as_str().unwrap_or("").as_bytes(), h.as_bytes()) {
                        return Out::Reused;
                    }
                    return Out::Err("Unknown refresh token.");
                }
                let exp = c["expires"].as_i64().unwrap_or(0);
                if exp != 0 && exp < now() {
                    return Out::Err("The connection has expired.");
                }
                let sent = p.str("client_id");
                if !sent.is_empty() && c["client"].as_str().and_then(|x| x.strip_prefix("oauth:")).is_some_and(|cid| cid != sent) {
                    return Out::Err("The refresh token belongs to another client.");
                }
                // New key and refresh token; the old ones stop working.
                let secret = crate::util::random_token(32);
                let refresh = format!("rprt_{id}_{}", crate::util::random_token(32));
                c["secret"] = json!(hash(&secret));
                c["refresh_prev"] = json!(h);
                c["refresh"] = json!(hash(&refresh));
                c["access_expires"] = json!(now() + ACCESS_SECONDS);
                let scope = c["abilities"].as_array().into_iter().flatten().filter_map(|a| a.as_str()).collect::<Vec<_>>().join(" ");
                Out::Ok(format!("rpmcp_{id}_{secret}"), refresh, scope)
            });
            match out {
                Out::Ok(access, refresh, scope) => Resp::json(200, &json!({"access_token": access, "token_type": "Bearer", "expires_in": ACCESS_SECONDS, "refresh_token": refresh, "scope": scope}))
                    .header("Cache-Control", "no-store"),
                Out::Err(why) => oauth_error(400, "invalid_grant", why),
                Out::Reused => {
                    revoke(app, &id, 0);
                    crate::logs::warning("mcp", &format!("A used refresh token for connection {id} came back; the connection was revoked."));
                    oauth_error(400, "invalid_grant", "This refresh token was already used; the connection was revoked for safety. Connect again.")
                }
            }
        }
        _ => oauth_error(400, "unsupported_grant_type", "Use authorization_code or refresh_token."),
    }
}

/// The first refresh token, and the hour the first access token lasts.
fn issue_refresh(app: &App, id: &str) -> String {
    let refresh = format!("rprt_{id}_{}", crate::util::random_token(32));
    edit_list(app, |l| {
        if let Some(c) = l.iter_mut().find(|c| c["id"].as_str() == Some(id)) {
            c["refresh"] = json!(hash(&refresh));
            c["access_expires"] = json!(now() + ACCESS_SECONDS);
        }
    });
    refresh
}

fn connection_scope(app: &App, id: &str) -> String {
    list(app).iter().find(|c| c["id"].as_str() == Some(id)).map(|c| c["abilities"].as_array().into_iter().flatten().filter_map(|a| a.as_str()).collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

// ------------------------------------------------------------------ admin screen

pub fn screen(s: &crate::admin::Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return crate::admin::die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-mcp-connections") {
            return crate::admin::expired(app);
        }
        let p = &s.req.post;
        match p.str("do").as_str() {
            "create" => {
                let name = p.str("name");
                let abilities = p.all("abilities");
                if name.trim().is_empty() || abilities.is_empty() {
                    msg = crate::admin::notice("error", "Give the connection a name and at least one ability.");
                } else {
                    let tools_allow: Vec<String> = p.str("tools").split([',', ' ', '\n']).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).take(100).collect();
                    let ips: Vec<String> = p.str("ips").split([',', ' ', '\n']).map(|t| t.trim().to_string()).filter(|t| t.parse::<std::net::IpAddr>().is_ok()).take(20).collect();
                    let (_, key) = create(app, name.trim(), s.uid, &abilities, &p.str("mode"), &tools_allow, p.i64("expires"), &ips, p.str("rate").parse().unwrap_or(60), "manual");
                    msg = crate::admin::notice(
                        "success",
                        &format!("Connection created. Copy its key now; it won't be shown again:<br><code style=\"user-select:all;font-size:13px\">{}</code>", esc_html(&key)),
                    );
                }
            }
            "revoke" => {
                revoke(app, &p.str("id"), s.uid);
                msg = crate::admin::notice("success", "Connection revoked; its key stopped working.");
            }
            _ => {}
        }
    }
    let url = endpoint_url(app);
    let rows: String = list(app)
        .iter()
        .map(|c| {
            let when = |t: i64| if t == 0 { "never".to_string() } else { chrono::DateTime::from_timestamp(t, 0).map(|d| d.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default() };
            let exp = c["expires"].as_i64().unwrap_or(0);
            format!(
                "<tr><td><b>{}</b><br><span style=\"color:var(--rp-text-muted)\">{}</span></td><td>{}</td><td>{}</td><td>{}</td><td>{}<br><span style=\"color:var(--rp-text-muted)\">{} · {} calls</span></td><td><form method=\"post\" onsubmit=\"return confirm('Revoke this connection? Its key stops working at once.')\">{}<input type=\"hidden\" name=\"do\" value=\"revoke\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"button-link-delete\">Revoke</button></form></td></tr>",
                esc_html(c["name"].as_str().unwrap_or("")),
                esc_html(if c["client"].as_str().unwrap_or("").starts_with("oauth:") { "signed in with OAuth" } else { "key" }),
                esc_html(&c["abilities"].as_array().into_iter().flatten().filter_map(|a| a.as_str()).collect::<Vec<_>>().join(", ")),
                esc_html(c["mode"].as_str().unwrap_or("")),
                if exp == 0 { "no expiry".to_string() } else if exp < now() { "<b style=\"color:var(--rp-error)\">expired</b>".to_string() } else { when(exp) },
                when(c["last_used"].as_i64().unwrap_or(0)),
                esc_html(c["last_ip"].as_str().unwrap_or("")),
                c["calls"].as_u64().unwrap_or(0),
                s.nonce_field("rp-mcp-connections"),
                esc_attr(c["id"].as_str().unwrap_or("")),
            )
        })
        .collect();
    let activity: String = crate::ai::audit_tail(app, 400)
        .into_iter()
        .filter(|e| e["agent"].as_str().is_some_and(|a| a.starts_with("mcp")) || e["event"].as_str().is_some_and(|ev| ev.starts_with("mcp_")))
        .rev()
        .take(30)
        .map(|e| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc_html(&e["time"].to_string().trim_matches('"').to_string()),
                esc_html(e["agent"].as_str().or(e["name"].as_str()).unwrap_or("")),
                esc_html(e["tool"].as_str().or(e["event"].as_str()).unwrap_or("")),
                if e["ok"] == false { "<span style=\"color:var(--rp-error)\">failed</span>" } else { "ok" }
            )
        })
        .collect();
    let nonce = s.nonce_field("rp-mcp-connections");
    let body = format!(
        r#"<div class="wrap"><h1>Connections</h1><hr class="wp-header-end">{msg}
<p style="max-width:780px">AI apps outside the site (Claude, ChatGPT, Claude Code, Cursor…) can use this site's tools through MCP, with the powers you give each one. Live changes always wait for your approval under AI › Changes.</p>
<p class="description" style="max-width:780px">AI agents and connected apps never see your secret keys, passwords or tokens: they see that a value is set, never the value. Don't paste secrets into chat; enter them in the settings screens.</p>
<div class="panel"><h2>Address</h2><p><code style="user-select:all;font-size:14px">{url}</code></p>
<details><summary><b>Claude (claude.ai and the Claude apps)</b></summary><p>Settings › Connectors › Add custom connector, paste the address. Claude opens a page here where you choose what it may do. (Needs your site on a public https address.)</p></details>
<details><summary><b>ChatGPT</b></summary><p>Settings › Connectors (developer mode) › Create, paste the address, authentication OAuth. You approve it on this site.</p></details>
<details><summary><b>Claude Code</b></summary><p>Create a key below, then run:</p><pre style="white-space:pre-wrap">claude mcp add --transport http rustpress {url} --header "Authorization: Bearer rpmcp_…"</pre></details>
<details><summary><b>Cursor, VS Code and other MCP clients</b></summary><p>Create a key below and add to the client's MCP settings:</p><pre style="white-space:pre-wrap">{{"mcpServers": {{"rustpress": {{"url": "{url}", "headers": {{"Authorization": "Bearer rpmcp_…"}}}}}}}}</pre></details>
</div>
<h2>Connections</h2>
<table class="widefat striped"><thead><tr><th>Name</th><th>Abilities</th><th>Mode</th><th>Expires</th><th>Last used</th><th></th></tr></thead><tbody>{rows_or_empty}</tbody></table>
<h2>New connection with a key</h2>
<form method="post" class="panel">{nonce}<input type="hidden" name="do" value="create">
<label class="f"><span>Name</span><input type="text" name="name" required placeholder="e.g. Claude Code on my laptop"></label>
<p><b>Abilities</b><br><label><input type="checkbox" name="abilities[]" value="content" checked> content</label> <label><input type="checkbox" name="abilities[]" value="site"> site</label> <label><input type="checkbox" name="abilities[]" value="code"> code</label> <label><input type="checkbox" name="abilities[]" value="deploy"> deploy</label></p>
<p><b>Mode</b><br><label><input type="radio" name="mode" value="read" checked> Read only</label> <label><input type="radio" name="mode" value="draft"> Drafts</label> <label><input type="radio" name="mode" value="full"> Full (live changes need your approval)</label></p>
<label class="f"><span>Only these tools (optional, comma-separated)</span><input type="text" name="tools" placeholder="e.g. list_content, read_content"></label>
<label class="f"><span>Only from these IP addresses (optional)</span><input type="text" name="ips" placeholder="e.g. 203.0.113.7"></label>
<label class="f"><span>Expires after (days, 0 = never)</span><input type="number" name="expires" value="90" min="0" max="3650"></label>
<label class="f"><span>Calls per minute</span><input type="number" name="rate" value="60" min="1" max="600"></label>
<button class="button button-primary">Create key</button></form>
<h2>Recent activity</h2><table class="widefat striped"><thead><tr><th>Time</th><th>Connection</th><th>Tool or event</th><th>Result</th></tr></thead><tbody>{activity_or_empty}</tbody></table></div>"#,
        url = esc_html(&url),
        rows_or_empty = if rows.is_empty() { "<tr><td colspan=\"6\">No connections yet.</td></tr>".to_string() } else { rows },
        activity_or_empty = if activity.is_empty() { "<tr><td colspan=\"4\">Nothing yet.</td></tr>".to_string() } else { activity },
    );
    crate::ai::admin::wrap(s, "Connections", "ai/connections", &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirects() {
        assert!(redirect_ok("https://claude.ai/api/mcp/auth_callback"));
        assert!(redirect_ok("http://localhost:6274/callback"));
        assert!(redirect_ok("http://127.0.0.1:33418/cb"));
        assert!(!redirect_ok("http://evil.example/cb"));
        assert!(!redirect_ok("javascript:alert(1)"));
        assert!(!redirect_ok("https://a.example/cb#frag"));
        assert!(!redirect_ok("https://claude.ai@evil.example/cb"));
        assert!(!redirect_ok("https://claude.ai:x@evil.example/cb"));
        assert!(!redirect_ok("http://localhost@evil.example/cb"));
        assert!(!redirect_ok("ftp://example.com/cb"));
        assert_eq!(redirect_host("https://claude.ai/api/cb"), "claude.ai");
        assert_eq!(redirect_host("http://127.0.0.1:33418/cb"), "127.0.0.1:33418");
    }
}

#[cfg(test)]
mod parity_tests {
    /// Agents and MCP share tools::all(); only the chat-only ones are held back from MCP.
    #[test]
    fn mcp_offers_every_agent_tool() {
        let names: Vec<&str> = crate::ai::tools::all().iter().map(|t| t.name).collect();
        for c in super::CHAT_ONLY {
            assert!(names.contains(c), "{c} is listed as chat-only but isn't a tool");
        }
        for must in [
            "propose_content_update",
            "list_redirects",
            "propose_redirect",
            "list_media",
            "screenshot_preview",
            "get_settings",
            "propose_settings",
            "get_theme_options",
            "propose_theme_options",
            "list_menus",
            "propose_menu",
            "list_terms",
            "propose_term",
            "list_comments",
            "propose_comment_moderation",
            "time_request",
            "get_plugin_scopes",
            "propose_plugin_scope",
            "search_directory",
            "propose_directory_install",
            "propose_directory_publish",
            "report_package_issue",
            "start_upstream_merge",
            "take_listing_screenshot",
            "upstream_diff",
            "propose_contribution",
        ] {
            assert!(names.contains(&must), "{must} missing");
        }
    }
}
