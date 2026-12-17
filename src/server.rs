//! HTTP server and front controller: every request goes through `dispatch`, which plays the
//! part of the front end, /rp-login, /rp-admin, /rp-json and the web server's static files.

use crate::app::{set_ctx, App, AppRef, RequestCtx, REQUEST_COOKIES, SESSION_TOKEN};
use crate::http::{Req, Resp};
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::response::Response;
use std::collections::HashMap;
use std::net::SocketAddr;

const MAX_BODY: usize = 256 << 20;
const MAX_ANON_BODY: usize = 8 << 20;

/// Route one request. Runs on a worker thread; everything inside is synchronous.
pub fn dispatch(app: &App, mut req: Req) -> Resp {
    // Read-only mode: changes, sign-in and the admin get a notice; nobody is signed in.
    if let Some(r) = crate::readonly::gate(app, &mut req) {
        return r;
    }
    crate::themes::forget_list();
    crate::reqcache::begin();
    crate::assets::reset();
    let _visitor = crate::visitor::begin(&req);
    crate::hooks::reset_request_init();
    crate::plugins::scope::begin_request(&req.path);
    let started = std::time::Instant::now();
    let _ = crate::db::take_stats();
    let _ = crate::plugins::take_call_stats();
    let _ = crate::plugins::take_call_breakdown();
    let (uid, token) = if app.is_installed() && !app.read_only() { app.validate_cookie(&req).unwrap_or((0, String::new())) } else { (0, String::new()) };
    set_ctx(RequestCtx { user_id: uid, is_admin: req.path.starts_with(crate::routes::ADMIN), export: false, export_base: String::new(), plugin: None, safe: false });
    if uid > 0 && req.cookie(crate::safe_mode::COOKIE).is_some_and(|v| v == "1") && app.current_user_can("manage_options") {
        crate::app::set_ctx(RequestCtx { safe: true, ..crate::app::ctx() });
    }
    SESSION_TOKEN.with(|t| *t.borrow_mut() = token);
    REQUEST_COOKIES.with(|c| *c.borrow_mut() = req.cookies().clone());

    let path = req.path.clone();
    let resp = if let Some(to) = legacy_redirect(&req) {
        Resp::redirect(&to).with_status(301)
    } else if path.starts_with("/rp-content/") || path.starts_with("/wp-content/") {
        crate::media::serve_static_part(app, &path, plain_range(&req)).map(|r| conditional(&req, r)).unwrap_or_else(|| Resp::text(404, "Not found"))
    } else if !app.is_installed() {
        if path == "/rp-admin/install" {
            crate::admin::install_page(app, &req)
        } else {
            Resp::redirect("/rp-admin/install")
        }
    } else if path == crate::logs::BROWSER_PATH {
        crate::logs::browser(app, &req)
    } else if path == "/rp-json" || path.starts_with("/rp-json/") || path == "/wp-json" || path.starts_with("/wp-json/") || req.get.has("rest_route") {
        crate::rest::handle(app, &req)
    } else if path == crate::routes::LOGIN {
        crate::login::handle(app, &req)
    } else if req.header("service-worker") == "script" && path != crate::pwa::SW_PATH {
        // Service workers: only the core's (pwa.rs). A plugin's or theme's could sit between the
        // signed-in owner and every page (the admin too) on this site.
        Resp::text(403, "Service workers aren't allowed on this site.")
    } else if (path == crate::routes::ADMIN || path.starts_with("/rp-admin/")) && !admin_request_allowed(app, &req, uid) {
        Resp::text(403, "This admin address only opens as a page, or from the admin's own scripts.").header("Cache-Control", "no-store")
    } else if path == crate::routes::ADMIN || path.starts_with("/rp-admin/") {
        with_admin_key(app, uid, crate::admin::handle(app, &req))
    } else if path == crate::routes::CRON || path == "/wp-cron.php" {
        match crate::cron::run_due_throttled(app) {
            Some(n) => Resp::text(200, &format!("{n} event(s) run")).header("Cache-Control", "no-store"),
            None => Resp::text(200, "Ran recently.").header("Cache-Control", "no-store"),
        }
    } else if path == crate::ai::connections::ENDPOINT {
        crate::ai::connections::mcp_endpoint(app, &req)
    } else if path == "/.well-known/oauth-protected-resource" || path.starts_with("/.well-known/oauth-protected-resource/") {
        crate::ai::connections::protected_resource(app)
    } else if path == "/.well-known/oauth-authorization-server" || path.starts_with("/.well-known/oauth-authorization-server/") {
        crate::ai::connections::authorization_server(app)
    } else if path == "/rp-oauth/register" {
        crate::ai::connections::register(app, &req)
    } else if path == "/rp-oauth/authorize" {
        crate::ai::connections::authorize(app, &req)
    } else if path == "/rp-oauth/token" {
        crate::ai::connections::token(app, &req)
    } else if path == "/rp-csrf" {
        crate::csrf::issue(app, &req)
    } else if path == "/xmlrpc.php" {
        Resp::text(405, "XML-RPC is not supported; use the REST API at /rp-json/.")
    } else {
        // Public addresses plugins registered (a sitemap, a feed, a webhook receiver…) come first.
        // Headless mode: pages live on the front end; this server keeps the admin and the API.
        if let Some(r) = crate::plugins::serve_page(app, &req) {
            r
        } else if let Some(r) = crate::headless::redirect_for(app, &req) {
            r
        } else {
            crate::pagecache::serve(app, &req, || crate::minify::html_response(app, crate::frontend::handle(app, &req)))
        }
    };
    // API errors follow from what callers send; pages tell whether a change broke the site.
    if !path.starts_with("/rp-json") && !path.starts_with("/wp-json") && !app.read_only() {
        crate::ai::changes::record_status(app, resp.status);
    }
    // Pages rendered with an unapproved workspace theme run in a sandbox (an opaque origin): their
    // scripts can't use the administrator's session, read the admin's pages or approve changes.
    let resp = if crate::themes::preview_project(app).is_some() && !path.starts_with(crate::routes::ADMIN) && !path.starts_with("/rp-json") && !path.starts_with("/wp-json") {
        // And they load only from this site and the agents' allowed hosts (AI › Browser), so a theme
        // an agent wrote can't send what it put in the page to another site when the owner opens it.
        let mut src: Vec<String> = vec!["'self'".into()];
        src.extend(crate::ai::browser::site_origins(app));
        src.extend(crate::ai::browser::allowed_hosts(app).iter().map(|h| format!("https://{h}")));
        let src = src.join(" ");
        let site: String = std::iter::once("'self'".to_string()).chain(crate::ai::browser::site_origins(app)).collect::<Vec<_>>().join(" ");
        // No allow-popups (window.open to another site with data in the address).
        let csp = format!("sandbox allow-scripts allow-forms allow-modals; default-src {src}; script-src {src} 'unsafe-inline' 'unsafe-eval'; style-src {src} 'unsafe-inline'; img-src {src} data: blob:; font-src {src} data:; media-src {src} blob:; connect-src {site}; form-action {site}; frame-src {src}; worker-src {site} blob:; base-uri 'self'");
        // CSP can't stop a page navigating itself (`location = "https://elsewhere/?d=…"`, a meta
        // refresh, a link) and browsers dropped `navigate-to`. A first script cancels navigations
        // to other sites through the Navigation API (Chrome/Edge, Firefox 147+, Safari 26+);
        // older browsers still allow them, so a preview is safe to open only for a theme whose
        // code was reviewed. DNS prefetch to data-bearing names is switched off.
        let mut resp = resp;
        let html =
            resp.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.starts_with("text/html")) && !resp.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-encoding"));
        if html {
            let ok = serde_json::to_string(&crate::ai::browser::site_origins(app)).unwrap_or_else(|_| "[]".into());
            let guard = format!("<script>(function(){{var ok={ok};ok.push(location.protocol+'//'+location.host);if(window.navigation)navigation.addEventListener('navigate',function(e){{var o='';try{{o=new URL(e.destination.url).origin}}catch(_){{}}if(ok.indexOf(o)<0&&e.cancelable)e.preventDefault()}})}})()</script>");
            let at = resp.body.windows(5).position(|w| w.eq_ignore_ascii_case(b"<head")).and_then(|i| resp.body[i..].iter().position(|&b| b == b'>').map(|j| i + j + 1)).unwrap_or(0);
            resp.body.splice(at..at, guard.into_bytes());
        }
        resp.header("Content-Security-Policy", &csp).header("Cache-Control", "no-store").header("X-DNS-Prefetch-Control", "off")
    } else {
        resp
    };
    // Security headers on everything; admin and login pages can't be framed by other sites
    // (clickjacking). HSTS is left to the HTTPS proxy, which knows the site is HTTPS-only.
    let present: Vec<String> = resp.headers.iter().map(|(k, _)| k.to_ascii_lowercase()).collect();
    let has = |name: &str| present.iter().any(|k| k == name);
    let framed_off = path.starts_with(crate::routes::ADMIN) || path == crate::routes::LOGIN;
    let mut resp = resp;
    if !has("x-content-type-options") {
        resp = resp.header("X-Content-Type-Options", "nosniff");
    }
    if !has("referrer-policy") {
        resp = resp.header("Referrer-Policy", "strict-origin-when-cross-origin");
    }
    if framed_off && !has("cross-origin-opener-policy") {
        // A public page that opens the admin in a window gets no handle on it.
        resp = resp.header("Cross-Origin-Opener-Policy", "same-origin-allow-popups");
    }
    if framed_off && !has("x-frame-options") {
        resp = resp.header("X-Frame-Options", "SAMEORIGIN");
        if !has("content-security-policy") {
            resp = resp.header("Content-Security-Policy", "frame-ancestors 'self'");
        }
    }
    // How long the page took and how much of it was the database, for administrators (or with
    // debug on): browsers show it under DevTools › Network › Timing.
    // Not for a plugin's host call: nobody reads it there, and the check costs a query per call.
    let host_call = crate::app::ctx().plugin.is_some();
    let resp = if !host_call && (app.cfg.debug || (current_user_id_now() > 0 && app.current_user_can("manage_options"))) {
        let (n, db) = crate::db::take_stats();
        let (pn, pt) = crate::plugins::take_call_stats();
        resp.header(
            "Server-Timing",
            &format!(
                "db;desc=\"{n} queries\";dur={:.1}, plugins;desc=\"{pn} plugin calls\";dur={:.1}, app;dur={:.1}",
                db.as_secs_f64() * 1000.0,
                pt.as_secs_f64() * 1000.0,
                started.elapsed().as_secs_f64() * 1000.0
            ),
        )
    } else {
        resp
    };
    set_ctx(RequestCtx::default());
    // shutdown: the response is ready (plugins tidy up; output is ignored).
    if app.hooks.has("shutdown") {
        let _ = crate::hooks::do_action(app, "shutdown", &[serde_json::json!(path)]);
    }
    fire_purged(app);
    // A redirect a plugin asked for (wp_redirect) replaces the page.
    let mut resp = match crate::visitor::take_redirect() {
        Some((url, status)) => crate::http::Resp::new(status, "text/plain; charset=UTF-8", Vec::new()).header("Location", &url).header("Cache-Control", "no-store"),
        None => resp,
    };
    // Cookies plugins set (rp_<plugin>__…) go out with the response.
    for c in crate::visitor::end() {
        resp.headers.push(("Set-Cookie".into(), c));
    }
    crate::reqcache::end();
    crate::plugins::scope::end_request();
    resp
}

/// Admin pages hold the signed-in owner's nonces (the keys to every admin action and the API).
/// A plugin's or theme's script on a public page runs on the same site with the owner's cookie, so
/// it could load an admin page in the background, read them and act as the owner. Browsers say
/// how each request was made (Sec-Fetch-*, which scripts can't set): an admin page is answered as a
/// page the owner opened (top level, not in a frame), as the admin's static files, or to scripts
/// that carry the admin's own key (X-RP-Admin, added by the admin page's scripts only). Admin
/// pages also cut the link to a public page that opens them (Cross-Origin-Opener-Policy).
/// admin-ajax keeps its own rules: every core action there needs an admin nonce, and plugins'
/// public pages use it. Browsers without these headers (old ones) are let through.
fn admin_request_allowed(app: &App, req: &Req, uid: i64) -> bool {
    if uid == 0 || matches!(req.path.as_str(), "/rp-admin/ajax" | "/rp-admin/admin-ajax.php" | "/rp-admin/css-rtl" | "/rp-admin/css/core-blocks.css") || req.path.starts_with("/rp-admin/js/") {
        return true;
    }
    let mode = req.header("sec-fetch-mode");
    let dest = req.header("sec-fetch-dest");
    if mode.is_empty() {
        return true;
    }
    if mode == "navigate" {
        // A page (or a download), never inside a frame.
        return matches!(dest, "document" | "empty" | "");
    }
    if req.method == "GET" && matches!(dest, "script" | "style" | "image" | "font" | "audio" | "video" | "track" | "manifest") {
        // Loaded by a tag: the page can't read it (and nosniff stops HTML posing as a script).
        return true;
    }
    let token = crate::app::session_token();
    let key = req.header("x-rp-admin");
    let rest = if !req.header("x-rp-nonce").is_empty() { req.header("x-rp-nonce") } else { req.header("x-wp-nonce") };
    (!key.is_empty() && app.verify_nonce(key, ADMIN_CONTEXT, uid, &token)) || (!rest.is_empty() && app.verify_nonce(rest, "wp_rest", uid, &token))
}

/// Every admin page gets, before any other script, the admin's key and a wrapper that adds it to
/// the page's own requests to admin addresses (fetch and XMLHttpRequest: the core's scripts and
/// plugins' admin scripts alike). Public pages never get it.
fn with_admin_key(app: &App, uid: i64, mut resp: Resp) -> Resp {
    let html = resp.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.starts_with("text/html"));
    if uid == 0 || !html {
        return resp;
    }
    let Some(at) = resp.body.windows(6).position(|w| w.eq_ignore_ascii_case(b"<head>")).map(|i| i + 6) else { return resp };
    let key = app.create_nonce(ADMIN_CONTEXT, uid, &crate::app::session_token());
    let script = format!(
        r#"<script>(function(){{var K={key},L=location;function mine(u){{try{{var x=new URL(u,L.href);return x.origin===L.origin&&/^\/(rp|wp)-admin(\/|$)/.test(x.pathname)}}catch(e){{return false}}}}
var F=window.fetch;if(F)window.fetch=function(i,o){{var u=i&&typeof i==='object'&&'url' in i?i.url:String(i);if(mine(u)){{o=Object.assign({{}},o);var h=new Headers(o.headers||(i instanceof Request?i.headers:void 0));h.set('X-RP-Admin',K);o.headers=h}}return F.call(this,i,o)}};
var X=XMLHttpRequest.prototype,O=X.open,S=X.send;X.open=function(m,u){{this.__rpA=mine(u);return O.apply(this,arguments)}};X.send=function(){{if(this.__rpA)try{{this.setRequestHeader('X-RP-Admin',K)}}catch(e){{}}return S.apply(this,arguments)}};}})();</script>"#,
        key = serde_json::to_string(&key).unwrap_or_default()
    );
    resp.body.splice(at..at, script.into_bytes());
    resp
}

/// The nonce action of the admin's own key (X-RP-Admin).
pub const ADMIN_CONTEXT: &str = "rp_admin_context";

fn current_user_id_now() -> i64 {
    crate::app::current_user_id()
}

/// The private host-API port answers plugin host calls only: anything else (the site, the admin,
/// logins) is 404, and forwarded-address headers are dropped, so other local users can't use it
/// to reach the site around the front web server or its limits.
async fn host_only(state: State<AppRef>, info: ConnectInfo<SocketAddr>, request: Request) -> Response {
    let path = request.uri().path().to_string();
    let host_call = request.method() == axum::http::Method::POST
        && (path == format!("{}/rp/v1/host", crate::routes::REST) || path == "/wp-json/rp/v1/host")
        && request.headers().get("authorization").and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("Bearer ") && v.contains(':'));
    // A remote plugin's vendor confirming an install (answers only with a proof keyed by the
    // install's secret).
    let install_proof = request.method() == axum::http::Method::GET && path.starts_with(&format!("{}/rp/v1/remote-install/", crate::routes::REST));
    if !host_call && !install_proof {
        return axum::response::IntoResponse::into_response((axum::http::StatusCode::NOT_FOUND, "Not found"));
    }
    let (mut parts, body) = request.into_parts();
    for h in ["x-forwarded-for", "x-forwarded-proto", "x-forwarded-host", "x-real-ip", "forwarded", "cookie"] {
        parts.headers.remove(h);
    }
    handler(state, info, Request::from_parts(parts, body)).await
}

/// The request's headers by lowercase name (repeats joined). HTTP/2 and HTTP/3 send the host as
/// the `:authority` pseudo-header (in the URI), not a Host header: it becomes `host`, so links,
/// redirects and the page cache's key see the same host as over HTTP/1.1.
fn request_headers(parts: &axum::http::request::Parts) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    for (k, v) in parts.headers.iter() {
        if let Ok(v) = v.to_str() {
            headers
                .entry(k.as_str().to_ascii_lowercase())
                .and_modify(|e: &mut String| {
                    e.push_str(if k == "cookie" { "; " } else { ", " });
                    e.push_str(v)
                })
                .or_insert_with(|| v.to_string());
        }
    }
    if !headers.contains_key("host") {
        if let Some(a) = parts.uri.authority() {
            // Without any user:password@ part.
            headers.insert("host".into(), a.as_str().rsplit('@').next().unwrap_or("").to_string());
        }
    }
    headers
}

async fn handler(State(app): State<AppRef>, ConnectInfo(addr): ConnectInfo<SocketAddr>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    // Large bodies (uploads, imports) only for requests whose login or credentials check out
    // (checked before reading, not just present), a few at a time; others get a small limit.
    // Bodies must arrive in time: a client trickling bytes can't hold a connection for ever.
    let header = |n: &str| parts.headers.get_all(n).iter().filter_map(|v| v.to_str().ok()).collect::<Vec<_>>().join("; ");
    let (cookie, authorization) = (header("cookie"), header("authorization"));
    let claims = !authorization.is_empty() || cookie.contains(crate::auth::LOGGED_IN_COOKIE);
    let length = parts.headers.get("content-length").and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    let wants_large = claims && length.is_none_or(|l| l > MAX_ANON_BODY) && parts.method != axum::http::Method::GET;
    // The visitor's address (through a trusted proxy), so failures count against them, not the proxy.
    let peer_ip = client_ip(&app, &parts.headers, addr).to_string();
    let large = wants_large && {
        let a = app.clone();
        tokio::task::spawn_blocking(move || a.credentials_valid(&cookie, &authorization, &peer_ip)).await.unwrap_or(false)
    };
    static LARGE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let _permit = if large { LARGE.acquire().await.ok() } else { None };
    let (limit, wait) = if large { (MAX_BODY, std::time::Duration::from_secs(900)) } else { (MAX_ANON_BODY, std::time::Duration::from_secs(60)) };
    let bytes: Vec<u8> = match tokio::time::timeout(wait, axum::body::to_bytes(body, limit)).await {
        Ok(Ok(b)) => b.into(),
        Ok(Err(_)) => return to_axum(Resp::text(413, "Request too large")),
        Err(_) => return to_axum(Resp::text(408, "Request timeout")),
    };
    let mut headers = request_headers(&parts);
    let pq = parts.uri.path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| "/".into());
    let method = parts.method.as_str().to_string();
    // Behind a trusted reverse proxy (`trusted_proxies`, default this machine), the visitor is the
    // address the proxy added last to X-Forwarded-For. From anyone else the header is ignored.
    let peer = addr.ip().to_canonical();
    let trusted = crate::util::ip_trusted(&app.cfg.trusted_proxies, peer);
    drop_untrusted_forwarding(&mut headers, trusted);
    let forwarded = trusted.then(|| headers.get("x-forwarded-for").and_then(|v| v.rsplit(',').next()).map(|v| v.trim().to_string())).flatten();
    let remote = forwarded.filter(|v| v.parse::<std::net::IpAddr>().is_ok()).unwrap_or_else(|| addr.ip().to_string());
    let resp = tokio::task::spawn_blocking(move || {
        // Set only around an agent's in-process call; never carried into a request from outside.
        crate::rest::AS_USER.with(|a| a.set(None));
        let req = Req::new(&method, &pq, headers, bytes, &remote);
        let head = req.method == "HEAD";
        let mut r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dispatch(&app, req))).unwrap_or_else(|_| Resp::text(500, "Internal error"));
        if head {
            // The size the GET would send (players and download managers ask with HEAD).
            if !r.headers.iter().any(|(h, _)| h.eq_ignore_ascii_case("content-length")) {
                r.headers.push(("Content-Length".into(), r.body.len().to_string()));
            }
            r.body.clear();
        }
        r
    })
    .await
    .unwrap_or_else(|_| Resp::text(500, "Internal error"));
    to_axum(resp)
}

/// What a proxy says about the visitor (HTTPS, the host asked for, their address) counts only
/// from a trusted proxy (`trusted_proxies`; the Node.js launcher's Unix socket reads as this
/// machine). From anyone else it is dropped, so a visitor can't claim HTTPS (Secure cookies,
/// app passwords) or another host (links in emails, redirects).
fn drop_untrusted_forwarding(headers: &mut HashMap<String, String>, trusted: bool) {
    if !trusted {
        for h in ["x-forwarded-for", "x-forwarded-proto", "x-forwarded-host", "x-forwarded-port", "x-forwarded-ssl", "x-real-ip", "forwarded"] {
            headers.remove(h);
        }
    }
}

/// RP_PROXY_SECRET (set by the Node.js app launcher, server.js): RustPress only answers requests
/// that carry it in `x-rp-proxy`, so another account on a shared host that connects to the private
/// port directly can neither use the site around the launcher nor fake its visitor address.
async fn proxy_gate(mut request: Request, next: axum::middleware::Next) -> Response {
    static SECRET: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let secret = SECRET.get_or_init(|| std::env::var("RP_PROXY_SECRET").ok().filter(|s| s.len() >= 16));
    if let Some(secret) = secret {
        let given = request.headers().get("x-rp-proxy").map(|v| v.as_bytes().to_vec()).unwrap_or_default();
        if !crate::util::ct_eq(&given, secret.as_bytes()) {
            return axum::response::IntoResponse::into_response((axum::http::StatusCode::FORBIDDEN, "Forbidden"));
        }
    }
    request.headers_mut().remove("x-rp-proxy");
    next.run(request).await
}

/// The visitor's address (the last X-Forwarded-For hop when the peer is a trusted proxy).
fn client_ip(app: &AppRef, headers: &axum::http::HeaderMap, addr: SocketAddr) -> std::net::IpAddr {
    let peer = addr.ip().to_canonical();
    if crate::util::ip_trusted(&app.cfg.trusted_proxies, peer) {
        if let Some(ip) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next()).and_then(|v| v.trim().parse().ok()) {
            return ip;
        }
    }
    peer
}

/// `GET /rp-ws/client.js`: the browser client for the realtime server (no outside script).
async fn rt_client() -> Response {
    use axum::response::IntoResponse;
    ([(axum::http::header::CONTENT_TYPE, "application/javascript; charset=utf-8"), (axum::http::header::CACHE_CONTROL, "public, max-age=3600")], include_str!("min/realtime-client.js")).into_response()
}

/// `GET /rp-ws/app/<key>`: a realtime WebSocket (realtime.rs).
async fn ws_route(
    State(app): State<AppRef>,
    axum::extract::Path(key): axum::extract::Path<String>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> Response {
    let origin = headers.get("origin").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let ip = client_ip(&app, &headers, addr);
    crate::realtime::upgrade(app, key, origin, ip, ws).await
}

async fn rt_publish_root(state: State<AppRef>, path: axum::extract::Path<String>, info: ConnectInfo<SocketAddr>, request: Request) -> Response {
    let app = state.0.clone();
    let id = path.0.clone();
    let known = tokio::task::spawn_blocking(move || crate::realtime::find_by_id(&app, &id).is_some()).await.unwrap_or(false);
    if known {
        rt_publish_route(state, path, request).await
    } else {
        handler(state, info, request).await
    }
}

/// `POST /rp-ws/apps/<id>/events`: publish, signed like Pusher's HTTP API.
async fn rt_publish_route(State(app): State<AppRef>, axum::extract::Path(id): axum::extract::Path<String>, request: Request) -> Response {
    if app.read_only() {
        return to_axum(crate::readonly::notice(true));
    }
    let (parts, body) = request.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 64 * 1024).await else { return to_axum(Resp::text(413, "Request too large")) };
    let path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or("").to_string();
    let r = tokio::task::spawn_blocking(move || {
        let Some(a) = crate::realtime::find_by_id(&app, &id) else { return Resp::json(404, &serde_json::json!({"error": "Unknown app id"})) };
        if let Err(e) = crate::realtime::verify_http(&a, "POST", &path, &query, &bytes) {
            return Resp::json(401, &serde_json::json!({"error": e}));
        }
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        match crate::realtime::publish_api(&a, &body) {
            Ok(v) => Resp::json(200, &v),
            Err(e) => Resp::json(400, &serde_json::json!({"error": e})),
        }
    })
    .await
    .unwrap_or_else(|_| Resp::text(500, "Internal error"));
    to_axum(r)
}

fn to_axum(r: Resp) -> Response {
    use axum::http::{HeaderName, HeaderValue};
    let mut b = Response::builder().status(r.status);
    for (k, v) in &r.headers {
        // A Location with non-ASCII characters is sent percent-encoded; any other header that
        // isn't valid is left out (and logged) rather than losing the whole response.
        let v = if k.eq_ignore_ascii_case("location") { crate::http::encode_location(v) } else { v.clone() };
        match (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(&v)) {
            (Ok(name), Ok(value)) => b = b.header(name, value),
            _ => crate::logs::warning("server", &format!("Left out a response header that isn't valid: {}", k.chars().filter(|c| c.is_ascii_graphic()).take(64).collect::<String>())),
        }
    }
    let status = r.status;
    b.body(Body::from(r.body)).unwrap_or_else(|_| {
        crate::logs::warning("server", &format!("Response with status {status} could not be built"));
        let mut resp = Response::new(Body::from("Internal error"));
        *resp.status_mut() = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
        resp
    })
}

/// Bind `listen`. When the address came from the config (not `--listen`) and its port is taken,
/// try the next 20 ports on the same host.
async fn bind(listen: &str, explicit: bool) -> std::io::Result<tokio::net::TcpListener> {
    // Right after a restart the old process may still be letting go of the port.
    let tries = if std::env::var_os(RESTARTED).is_some() { 30 } else { 1 };
    let mut err = None;
    for i in 0..tries {
        match tokio::net::TcpListener::bind(listen).await {
            Ok(l) => return Ok(l),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && i + 1 < tries => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            Err(e) => err = Some(e),
        }
    }
    let err = err.unwrap_or_else(|| std::io::Error::other("could not bind"));
    let in_use = err.kind() == std::io::ErrorKind::AddrInUse;
    let parsed = listen.rsplit_once(':').and_then(|(h, p)| p.parse::<u16>().ok().map(|p| (h.to_string(), p)));
    match parsed {
        Some((host, port)) if in_use && !explicit => {
            for p in port.saturating_add(1)..=port.saturating_add(20) {
                if let Ok(l) = tokio::net::TcpListener::bind(format!("{host}:{p}")).await {
                    eprintln!("Port {port} is in use; using {p} instead.");
                    return Ok(l);
                }
            }
            Err(std::io::Error::new(err.kind(), format!("ports {port}-{} are all in use; pick one with --listen", port.saturating_add(20))))
        }
        _ if in_use => Err(std::io::Error::new(err.kind(), format!("{listen} is already in use; stop the other server or pick another address with --listen"))),
        _ => Err(err),
    }
}

const RESTARTED: &str = "RP_RESTARTED";
/// The listening socket handed over by the previous process (Unix).
const LISTEN_FD: &str = "RP_LISTEN_FD";

/// Asks the server to hand over to a fresh copy of the program (setup wizard, admin update).
static HANDOVER: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// This process is `rp serve` (not a command such as `rp cron run`, nor CGI).
static SERVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn serving() -> bool {
    SERVING.load(std::sync::atomic::Ordering::SeqCst)
}

/// Restart the server in place (same program, same arguments) without refusing any request:
/// used when the setup wizard changes the database and after an update from the admin.
pub fn restart_soon() {
    match crate::ai::app_ref() {
        Some(app) => restart_app(&app),
        None => restart_after_bump(),
    }
}

/// The same for this site: its state stamp always moves, so FastCGI processes (and other
/// processes of the site) see it, finish their requests and start anew (CGI starts fresh
/// every request anyway).
pub fn restart_app(app: &crate::app::App) {
    crate::cgi::bump_state(app);
    restart_after_bump();
}

fn restart_after_bump() {
    if crate::cgi::is_cgi() || !serving() {
        return;
    }
    #[cfg(unix)]
    {
        let _ = std::thread::spawn(|| {
            // Let the current response go out first.
            std::thread::sleep(std::time::Duration::from_millis(300));
            HANDOVER.notify_one();
        });
    }
    #[cfg(not(unix))]
    {
        let Some(app) = crate::ai::app_ref() else { return };
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            app.plugins.stop_all();
            let mut cmd = std::process::Command::new(crate::update::current_exe());
            cmd.args(std::env::args_os().skip(1)).env(RESTARTED, "1");
            if let Err(e) = cmd.spawn() {
                eprintln!("Could not restart: {e}. Start the server again.");
            }
            std::process::exit(0);
        });
    }
}

/// The socket a previous process handed over, if any.
#[cfg(unix)]
fn inherited_listener() -> Option<tokio::net::TcpListener> {
    use std::os::fd::FromRawFd;
    let fd: i32 = std::env::var(LISTEN_FD).ok()?.parse().ok()?;
    std::env::remove_var(LISTEN_FD);
    // SAFETY: the fd was passed on purpose by the previous process and is not used elsewhere.
    let std_listener = unsafe { std::net::TcpListener::from_raw_fd(fd) };
    std_listener.set_nonblocking(true).ok()?;
    tokio::net::TcpListener::from_std(std_listener).ok()
}

#[cfg(not(unix))]
fn inherited_listener() -> Option<tokio::net::TcpListener> {
    None
}

/// Wait for a reason to stop. Returns true for a handover (update or restart), false to quit.
async fn stop_signal() -> bool {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("signal handler");
        let mut usr2 = signal(SignalKind::user_defined2()).expect("signal handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => false,
            _ = term.recv() => false,
            _ = usr2.recv() => true,
            _ = HANDOVER.notified() => true,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        false
    }
}

/// For processes that run plugin code without serving the site themselves (the command line, CGI
/// and FastCGI): answer the plugins' host calls on a private loopback port, so they reach this
/// process directly instead of going out through the site's public address. If the port can't be
/// opened, plugins fall back to the public address (their tokens are valid in every process).
pub fn start_local_host_api(app: AppRef) {
    let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else { return };
    let Ok(addr) = listener.local_addr() else { return };
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    crate::app::set_local_api(addr);
    std::thread::Builder::new()
        .name("rp-host-api".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() else { return };
            rt.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
                let router = axum::Router::new().fallback(host_only).with_state(app);
                let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await;
            });
        })
        .ok();
}

/// A Unix socket listener whose connections read as from this machine (127.0.0.1): what a
/// launcher on the same account (server.js) connects through. Some shared hosts refuse local TCP
/// between processes; a socket file in the site's private folder needs no port at all.
#[cfg(unix)]
struct UnixListener(tokio::net::UnixListener);

#[cfg(unix)]
impl axum::serve::Listener for UnixListener {
    type Io = tokio::net::UnixStream;
    type Addr = SocketAddr;
    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.0.accept().await {
                Ok((stream, _)) => return (stream, SocketAddr::from(([127, 0, 0, 1], 0))),
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
            }
        }
    }
    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        Ok(SocketAddr::from(([127, 0, 0, 1], 0)))
    }
}

/// `rp serve --listen unix:/path/to.sock`: the site on a Unix socket only this account can open
/// (the Node.js app's launcher). Updates hand the socket to the new program like `serve` does.
#[cfg(unix)]
async fn serve_unix(app: AppRef, router: axum::Router, path: &std::path::Path) -> std::io::Result<()> {
    use axum::serve::ListenerExt;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::PermissionsExt;
    let inherited = std::env::var(LISTEN_FD).ok().and_then(|f| f.parse::<i32>().ok());
    std::env::remove_var(LISTEN_FD);
    let resumed = inherited.is_some();
    let listener = match inherited {
        Some(fd) => {
            // SAFETY: the fd was passed on purpose by the previous process and is not used elsewhere.
            let l = unsafe { std::os::unix::net::UnixListener::from_raw_fd(fd) };
            l.set_nonblocking(true)?;
            tokio::net::UnixListener::from_std(l)?
        }
        None => {
            // A socket left by an earlier run: remove it (only a socket, never another file).
            if std::fs::symlink_metadata(path).is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type())) {
                let _ = std::fs::remove_file(path);
            }
            let l = tokio::net::UnixListener::bind(path)?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            l
        }
    };
    let raw_fd = listener.as_raw_fd();
    crate::update::set_switch_wait(&app.cfg.root, "");
    if !app.is_installed() {
        let key = crate::admin::setup_key(&app);
        eprintln!("Not installed yet: open /rp-admin/install?key={key} on the site to set it up (setup key: {key}).");
    }
    eprintln!("{} {} {} unix:{}", crate::app::PRODUCT, crate::app::VERSION, if resumed { "took over" } else { "listening on" }, path.display());
    eprintln!("Database: {}", app.db.description);
    for slug in app.plugins.active_list_slugs() {
        app.plugins.keep_warm(&slug);
    }
    follow_plugin_changes(&app);
    let pid_file = crate::update::pid_file(&app.cfg.root);
    let _ = std::fs::write(&pid_file, std::process::id().to_string());
    SERVING.store(true, std::sync::atomic::Ordering::SeqCst);
    let keep_fd = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(-1));
    let keep = keep_fd.clone();
    let shutdown_app = app.clone();
    let listener = UnixListener(listener).tap_io(|_| {});
    let r = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            if stop_signal().await {
                if let Some(fd) = prepare_handover(&shutdown_app, raw_fd).await {
                    keep.store(fd, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
            }
            crate::realtime::close_all();
            eprintln!("Stopping…");
            shutdown_app.plugins.stop_all();
        })
        .await;
    let fd = keep_fd.load(std::sync::atomic::Ordering::SeqCst);
    if fd >= 0 {
        // The new program keeps the same socket file and process (the launcher sees no change).
        exec_handover(&app, fd);
    }
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(&pid_file);
    r
}

/// Plugins turned on or off by another process (`rp plugin activate` on the server): follow.
fn follow_plugin_changes(app: &AppRef) {
    let app = app.clone();
    tokio::spawn(async move {
        let mut seen = crate::cgi::state_time(&app);
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let now = crate::cgi::state_time(&app);
            if now != seen {
                seen = now;
                let a = app.clone();
                let _ = tokio::task::spawn_blocking(move || a.plugins.sync_active(&a)).await;
            }
        }
    });
}

/// An update or restart: keep serving while agent runs and an import finish (at most 10
/// minutes), then keep a copy of the listening socket for the new program (new connections wait
/// in the kernel's queue meanwhile) and give in-flight requests 30 seconds. None if it can't.
#[cfg(unix)]
async fn prepare_handover(app: &AppRef, raw_fd: i32) -> Option<i32> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    let mut told = false;
    while (crate::ai::agent::running_count() > 0 || crate::importer::running()) && std::time::Instant::now() < deadline {
        let why = format!("waiting for {} AI agent run(s){} to finish (at most 10 minutes)", crate::ai::agent::running_count(), if crate::importer::running() { " and an import" } else { "" });
        if !told {
            eprintln!("Switching over once {} agent run(s){} finish…", crate::ai::agent::running_count(), if crate::importer::running() { " and the running import" } else { "" });
            told = true;
        }
        // `rp update` and the Updates screen show why the switch hasn't happened yet.
        crate::update::set_switch_wait(&app.cfg.root, &why);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let fd = unsafe { libc::dup(raw_fd) };
    if fd < 0 {
        return None;
    }
    crate::update::set_switch_wait(&app.cfg.root, "switching now");
    crate::realtime::close_all();
    eprintln!("Handing over to the new version…");
    let a = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(30));
        exec_handover(&a, fd);
    });
    Some(fd)
}

/// One byte range "bytes=a-b" or "bytes=a-" on a GET without validators (If-None-Match,
/// If-Modified-Since, If-Range), which serve_static can read alone; anything else is answered by
/// `conditional` from the whole file.
fn plain_range(req: &Req) -> Option<(u64, Option<u64>)> {
    if req.method != "GET" || ["if-none-match", "if-modified-since", "if-range"].iter().any(|h| !req.header(h).is_empty()) {
        return None;
    }
    let spec = req.header("range").trim().strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    let start = a.trim().parse::<u64>().ok()?;
    let end = if b.trim().is_empty() { None } else { Some(b.trim().parse::<u64>().ok()?) };
    (end.is_none_or(|e| e >= start) && !spec.contains(',')).then_some((start, end))
}

/// A file response for this request: 304 when the browser's copy is current (If-None-Match,
/// else If-Modified-Since), 206 for one byte range (video and audio seeking, resumed downloads),
/// 416 for a range outside the file. Needs the ETag / Last-Modified set by media::serve_static.
pub fn conditional(req: &Req, mut r: Resp) -> Resp {
    if r.status != 200 {
        return r;
    }
    let get = |r: &Resp, k: &str| r.headers.iter().find(|(h, _)| h.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone());
    let etag = get(&r, "etag");
    let modified = get(&r, "last-modified");
    let weak = |t: &str| t.trim().trim_start_matches("W/").to_string();
    let inm = req.header("if-none-match");
    let fresh = if !inm.is_empty() {
        etag.as_deref().is_some_and(|e| inm.split(',').any(|t| t.trim() == "*" || weak(t) == weak(e)))
    } else {
        let ims = req.header("if-modified-since");
        !ims.is_empty() && modified.as_deref().is_some_and(|m| m == ims.trim())
    };
    if fresh {
        r.status = 304;
        r.body.clear();
        r.headers.retain(|(h, _)| ["cache-control", "etag", "last-modified", "vary", "access-control-allow-origin"].contains(&h.to_ascii_lowercase().as_str()));
        return r;
    }
    let range = req.header("range").trim();
    let if_range = req.header("if-range").trim();
    let range_ok = if_range.is_empty() || etag.as_deref() == Some(if_range) || modified.as_deref() == Some(if_range);
    if let Some(spec) = range.strip_prefix("bytes=").filter(|s| !s.contains(',') && range_ok) {
        let len = r.body.len() as u64;
        let (a, b) = spec.split_once('-').unwrap_or(("", ""));
        let span = match (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok()) {
            (Some(start), end) if start < len => Some((start, end.unwrap_or(len - 1).min(len - 1))),
            // "bytes=-500": the last 500 bytes.
            (None, Some(n)) if n > 0 && len > 0 => Some((len.saturating_sub(n), len - 1)),
            _ => None,
        };
        match span {
            Some((start, end)) if start <= end => {
                r.body = r.body[start as usize..=end as usize].to_vec();
                r.status = 206;
                r.headers.push(("Content-Range".into(), format!("bytes {start}-{end}/{len}")));
            }
            _ => {
                r.status = 416;
                r.body.clear();
                r.headers.push(("Content-Range".into(), format!("bytes */{len}")));
            }
        }
    }
    r
}

pub async fn serve(app: AppRef, listen: &str, explicit: bool) -> std::io::Result<()> {
    // Plugins' host calls get their own port and threads: a page waiting on a plugin can't use
    // up the threads the plugin needs to call back (set first, so it is the address plugins get).
    start_local_host_api(app.clone());
    let router = router(app.clone());
    #[cfg(unix)]
    if let Some(path) = listen.strip_prefix("unix:") {
        return serve_unix(app, router, std::path::Path::new(path)).await;
    }
    serve_router(app, router, listen, explicit).await
}

/// The site's routes and layers.
fn router(app: AppRef) -> axum::Router {
    // gzip/brotli for clients that accept it (HTML, CSS, JS, JSON, SVG…; not already-compressed
    // images or archives). Responses that already carry Content-Encoding (cached pages, which
    // keep their own gzip and brotli copies) are sent as they are.
    axum::Router::new()
        .route("/rp-ws/app/{key}", axum::routing::get(ws_route))
        .route("/rp-ws/client.js", axum::routing::get(rt_client))
        .route("/rp-ws/apps/{id}/events", axum::routing::post(rt_publish_route))
        // Pusher server libraries without a path option post here; only for a realtime app's id,
        // anything else is the site as usual.
        .route("/apps/{id}/events", axum::routing::post(rt_publish_root))
        .fallback(handler)
        .with_state(app)
        .layer(axum::middleware::from_fn(proxy_gate))
        // Not partial responses (their byte ranges are of the file as stored), video or audio.
        .layer(tower_http::compression::CompressionLayer::new().compress_when({
            use tower_http::compression::Predicate as _;
            tower_http::compression::predicate::DefaultPredicate::new()
                .and(tower_http::compression::predicate::NotForContentType::const_new("video/"))
                .and(tower_http::compression::predicate::NotForContentType::const_new("audio/"))
                .and(|status: axum::http::StatusCode, _: axum::http::Version, _: &axum::http::HeaderMap, _: &axum::http::Extensions| status != axum::http::StatusCode::PARTIAL_CONTENT)
        }))
}

async fn serve_router(app: AppRef, router: axum::Router, listen: &str, explicit: bool) -> std::io::Result<()> {
    let handed_over = inherited_listener();
    let resumed = handed_over.is_some();
    let listener = match handed_over {
        Some(l) => l,
        None => bind(listen, explicit).await?,
    };
    let addr = listener.local_addr()?;
    crate::app::set_local_api(addr);
    crate::app::set_served_at(addr);
    crate::update::set_switch_wait(&app.cfg.root, "");
    if let Some(port) = listen.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok()).filter(|p| *p != addr.port()) {
        // A local site moved to another port: link to where it is actually served (not saved).
        crate::app::set_port_override(port, addr.port());
    }
    if !app.is_installed() {
        let key = crate::admin::setup_key(&app);
        eprintln!("Not installed yet: open http://{addr}/rp-admin/install?key={key} to set up the site (setup key: {key}).");
    }
    eprintln!("{} {} {} http://{addr}", crate::app::PRODUCT, crate::app::VERSION, if resumed { "took over" } else { "listening on" });
    eprintln!("Database: {}", app.db.description);
    // Every JavaScript plugin's copies loaded now, not by the first visitor.
    for slug in app.plugins.active_list_slugs() {
        app.plugins.keep_warm(&slug);
    }
    follow_plugin_changes(&app);
    let pid_file = crate::update::pid_file(&app.cfg.root);
    let _ = std::fs::write(&pid_file, std::process::id().to_string());
    SERVING.store(true, std::sync::atomic::Ordering::SeqCst);
    #[cfg(unix)]
    let raw_fd = {
        use std::os::fd::AsRawFd;
        listener.as_raw_fd()
    };
    let keep_fd = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(-1));
    let keep = keep_fd.clone();
    let shutdown_app = app.clone();
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            let handover = stop_signal().await;
            #[cfg(unix)]
            if handover {
                if let Some(fd) = prepare_handover(&shutdown_app, raw_fd).await {
                    keep.store(fd, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
            }
            let _ = handover;
            crate::realtime::close_all();
            eprintln!("Stopping…");
            shutdown_app.plugins.stop_all();
        })
        .await?;
    let fd = keep_fd.load(std::sync::atomic::Ordering::SeqCst);
    if fd >= 0 {
        exec_handover(&app, fd);
    }
    let _ = std::fs::remove_file(&pid_file);
    Ok(())
}

/// Replace this process with the program on disk (same arguments), passing the listening
/// socket along. Only returns if that fails.
#[cfg(unix)]
fn exec_handover(app: &App, fd: i32) {
    use std::os::unix::process::CommandExt;
    app.plugins.stop_all();
    let err = std::process::Command::new(crate::update::current_exe()).args(std::env::args_os().skip(1)).env(LISTEN_FD, fd.to_string()).env(RESTARTED, "1").exec();
    eprintln!("Could not start the new version: {err}. Start the server again.");
    std::process::exit(1);
}

#[cfg(not(unix))]
fn exec_handover(_app: &App, _fd: i32) {}

/// Old WordPress-style addresses (bookmarks, links in content) → the RustPress ones.
fn legacy_redirect(req: &crate::http::Req) -> Option<String> {
    if req.method != "GET" && req.method != "HEAD" {
        return None;
    }
    let q = if req.query.is_empty() { String::new() } else { format!("?{}", req.query) };
    let p = req.path.as_str();
    if p == "/wp-login.php" {
        return Some(format!("{}{q}", crate::routes::LOGIN));
    }
    if p == "/wp-admin" || p == "/wp-admin/" {
        return Some(format!("{}/", crate::routes::ADMIN));
    }
    if let Some(rest) = p.strip_prefix("/wp-admin/") {
        return Some(format!("{}/{}", crate::routes::ADMIN, crate::routes::clean_admin(&format!("{rest}{q}"))));
    }
    if let Some(rest) = p.strip_prefix("/rp-admin/").filter(|r| r.ends_with(".php")) {
        let (screen, _) = crate::routes::admin_screen(rest);
        let to = format!("{}/{}", crate::routes::ADMIN, crate::routes::clean_admin(&format!("{screen}{q}")));
        // A screen without a clean address is served where it is (never a redirect to itself).
        return (to != format!("{p}{q}")).then_some(to);
    }
    if p == "/wp-sitemap.xml" {
        return Some(crate::routes::SITEMAP.into());
    }
    if let Some(rest) = p.strip_prefix("/wp-sitemap-") {
        return Some(format!("{}{rest}", crate::routes::SITEMAP_PREFIX));
    }
    None
}

/// Pages went stale during this request or task: tell plugins once (a CDN purge, for example).
pub fn fire_purged(app: &App) {
    if crate::pagecache::PURGED.swap(false, std::sync::atomic::Ordering::Relaxed) {
        crate::cdn::purged(app);
        crate::publish::changed(app);
        if app.hooks.has("rp_cache_purged") {
            let _ = crate::hooks::do_action(app, "rp_cache_purged", &[]);
        }
    }
}

#[cfg(test)]
mod conditional_tests {
    use super::conditional;
    use crate::http::{Req, Resp};

    fn file() -> Resp {
        Resp::new(200, "video/mp4", (0..=255u8).collect::<Vec<u8>>()).header("ETag", "\"abc\"").header("Last-Modified", "Wed, 02 Dec 2026 20:53:41 GMT")
    }
    fn req(h: &[(&str, &str)]) -> Req {
        Req::new("GET", "/rp-content/uploads/a.mp4", h.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), vec![], "127.0.0.1")
    }
    fn range(r: &Resp) -> Option<String> {
        r.headers.iter().find(|(h, _)| h == "Content-Range").map(|(_, v)| v.clone())
    }

    #[test]
    fn revalidation_and_ranges() {
        assert_eq!(conditional(&req(&[]), file()).status, 200);
        let r = conditional(&req(&[("if-none-match", "W/\"abc\", \"x\"")]), file());
        assert!(r.status == 304 && r.body.is_empty());
        assert_eq!(conditional(&req(&[("if-none-match", "\"old\"")]), file()).status, 200);
        assert_eq!(conditional(&req(&[("if-modified-since", "Wed, 02 Dec 2026 20:53:41 GMT")]), file()).status, 304);
        let r = conditional(&req(&[("range", "bytes=10-19")]), file());
        assert_eq!((r.status, r.body.clone(), range(&r)), (206, (10..20u8).collect(), Some("bytes 10-19/256".into())));
        let r = conditional(&req(&[("range", "bytes=-6")]), file());
        assert_eq!((r.status, r.body.len()), (206, 6));
        assert_eq!(conditional(&req(&[("range", "bytes=250-")]), file()).body.len(), 6);
        assert_eq!(conditional(&req(&[("range", "bytes=300-")]), file()).status, 416);
        // A changed file (If-Range no longer matches) is sent whole; several ranges too.
        assert_eq!(conditional(&req(&[("range", "bytes=0-1"), ("if-range", "\"old\"")]), file()).status, 200);
        assert_eq!(conditional(&req(&[("range", "bytes=0-1,5-6")]), file()).status, 200);
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;

    #[test]
    fn forwarding_headers_only_from_trusted_proxies() {
        let mk =
            || -> HashMap<String, String> { ["x-forwarded-proto", "x-forwarded-host", "x-forwarded-for", "forwarded", "x-real-ip", "host"].iter().map(|h| (h.to_string(), "v".to_string())).collect() };
        let mut h = mk();
        drop_untrusted_forwarding(&mut h, false);
        assert_eq!(h.keys().collect::<Vec<_>>(), vec!["host"]);
        let mut h = mk();
        drop_untrusted_forwarding(&mut h, true);
        assert_eq!(h.len(), 6);
        // The Node.js launcher's Unix socket reads as 127.0.0.1, which the default list trusts.
        let defaults = vec!["127.0.0.1".to_string(), "::1".to_string()];
        assert!(crate::util::ip_trusted(&defaults, std::net::IpAddr::from([127, 0, 0, 1])));
        assert!(!crate::util::ip_trusted(&defaults, std::net::IpAddr::from([203, 0, 113, 9])));
    }

    #[test]
    fn http2_authority_is_the_host() {
        let parts = |r: axum::http::Request<()>| r.into_parts().0;
        // HTTP/2: no Host header, the host is in the URI.
        let h = request_headers(&parts(axum::http::Request::builder().version(axum::http::Version::HTTP_2).uri("https://u:p@site.test:8443/p?x=1").body(()).unwrap()));
        assert_eq!(h.get("host").map(String::as_str), Some("site.test:8443"));
        // HTTP/1.1: the Host header as sent; repeated headers joined.
        let h = request_headers(&parts(axum::http::Request::builder().uri("/p").header("Host", "a.test").header("Accept", "a").header("Accept", "b").body(()).unwrap()));
        assert_eq!((h.get("host").map(String::as_str), h.get("accept").map(String::as_str)), (Some("a.test"), Some("a, b")));
        // Neither: no host made up.
        assert!(request_headers(&parts(axum::http::Request::builder().uri("/p").body(()).unwrap())).get("host").is_none());
    }

    #[test]
    fn bad_header_does_not_lose_the_response() {
        let r = Resp::text(404, "gone").header("X-Bad", "a\u{1}b").header("Location", "/日本");
        let a = to_axum(r);
        assert_eq!(a.status(), 404);
        assert!(a.headers().get("x-bad").is_none());
        assert_eq!(a.headers().get("location").unwrap(), "/%E6%97%A5%E6%9C%AC");
    }
}

/// Through the whole server (routes, layers, compression) over a real socket.
#[cfg(test)]
pub(crate) mod e2e {
    use std::io::{Read, Write};

    /// The site served on a free local port, on its own runtime (keep the runtime while testing).
    pub(crate) fn start(app: crate::app::AppRef) -> (std::net::SocketAddr, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let addr = listener.local_addr().unwrap();
        let router = super::router(app);
        rt.spawn(async move { axum::serve(listener, router.into_make_service_with_connect_info::<std::net::SocketAddr>()).await });
        (addr, rt)
    }

    /// One request (HTTP/1.1, connection closed after): status line, headers (lowercase names),
    /// body as sent (chunked transfer undone, content encoding kept).
    pub(crate) fn request(addr: std::net::SocketAddr, method: &str, path: &str, headers: &[(&str, &str)]) -> (String, Vec<(String, String)>, Vec<u8>) {
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        let mut out = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
        for (k, v) in headers {
            out.push_str(&format!("{k}: {v}\r\n"));
        }
        out.push_str("\r\n");
        s.write_all(out.as_bytes()).unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        let mut lines = head.split("\r\n");
        let status = lines.next().unwrap().to_string();
        let hs: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
        let mut body = raw[split + 4..].to_vec();
        if hs.iter().any(|(k, v)| k == "transfer-encoding" && v.contains("chunked")) {
            let (mut plain, mut rest) = (Vec::new(), &body[..]);
            while let Some(eol) = rest.windows(2).position(|w| w == b"\r\n") {
                let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..eol]).split(';').next().unwrap().trim(), 16).unwrap();
                if n == 0 {
                    break;
                }
                plain.extend_from_slice(&rest[eol + 2..eol + 2 + n]);
                rest = &rest[eol + 4 + n..];
            }
            body = plain;
        }
        (status, hs, body)
    }

    pub(crate) fn all<'a>(hs: &'a [(String, String)], name: &str) -> Vec<&'a str> {
        hs.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str()).collect()
    }

    /// Cached pages go out in the encoding the visitor takes, compressed once (the compression
    /// layer leaves them alone), with Vary, and HEAD gives the size the GET sends.
    #[test]
    fn cached_pages_are_compressed_once() {
        let app = crate::testsite::site("e2e-encoding");
        let (addr, _rt) = start(app);
        let send = |method: &str, enc: &str| request(addr, method, "/", &[("Host", "encoding.test"), ("Accept-Encoding", enc)]);
        let hit = |method: &str, enc: &str| {
            // Asked again until it comes from the cache (other tests may empty it meanwhile).
            (0..200).map(|_| send(method, enc)).find(|r| all(&r.1, "x-cache") == ["HIT"]).expect("served from the cache")
        };
        let text = |enc: &str, body: &[u8]| {
            let mut out = Vec::new();
            match enc {
                "br" => brotli::Decompressor::new(body, 4096).read_to_end(&mut out).unwrap(),
                "gzip" => flate2::read::GzDecoder::new(body).read_to_end(&mut out).unwrap(),
                _ => {
                    out = body.to_vec();
                    0
                }
            };
            String::from_utf8(out).unwrap().to_ascii_lowercase()
        };
        let mut br_len = 0;
        for enc in ["br", "gzip"] {
            let (status, hs, body) = hit("GET", enc);
            assert!(status.contains(" 200"), "{status}");
            assert_eq!(all(&hs, "content-encoding"), [enc]);
            assert!(all(&hs, "vary").iter().any(|v| v.to_ascii_lowercase().contains("accept-encoding")));
            assert_eq!(all(&hs, "content-length"), [body.len().to_string().as_str()]);
            assert!(text(enc, &body).contains("<html"), "decoded once");
            if enc == "br" {
                br_len = body.len();
            }
        }
        let (_, hs, body) = hit("GET", "br;q=0, gzip;q=0");
        assert!(all(&hs, "content-encoding").is_empty());
        assert!(text("", &body).contains("<html"));
        let (_, hs, body) = hit("HEAD", "br");
        assert!(body.is_empty());
        assert_eq!(all(&hs, "content-encoding"), ["br"]);
        assert_eq!(all(&hs, "content-length"), [br_len.to_string().as_str()]);
    }

    mod pagecache {
        /// Hit latency through the whole server: `cargo test pagecache::bench -- --ignored --nocapture`.
        #[test]
        #[ignore]
        fn bench_e2e() {
            let app = crate::testsite::site("pagecache-bench-e2e");
            let (addr, _rt) = super::start(app);
            for enc in ["br", "gzip", "identity"] {
                let h = [("Host", "bench-e2e.local"), ("Accept-Encoding", enc)];
                let (_, hs, body) = super::request(addr, "GET", "/", &h);
                let mut times = Vec::new();
                for _ in 0..2000 {
                    let t = std::time::Instant::now();
                    std::hint::black_box(super::request(addr, "GET", "/", &h));
                    times.push(t.elapsed().as_micros() as u64);
                }
                times.sort();
                println!(
                    "BENCH e2e accept={enc} sent={}B encoding={:?} x-cache={:?} p50={}us p99={}us",
                    body.len(),
                    super::all(&hs, "content-encoding"),
                    super::all(&hs, "x-cache"),
                    times[times.len() / 2],
                    times[times.len() * 99 / 100]
                );
            }
        }
    }
}
