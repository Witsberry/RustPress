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

/// Route one request. Runs on a worker thread; everything inside is synchronous.
pub fn dispatch(app: &App, req: Req) -> Resp {
    let (uid, token) = if app.is_installed() { app.validate_cookie(&req).unwrap_or((0, String::new())) } else { (0, String::new()) };
    set_ctx(RequestCtx { user_id: uid, is_admin: req.path.starts_with(crate::routes::ADMIN), export: false, plugin: None, safe: false });
    if uid > 0 && req.cookie(crate::safe_mode::COOKIE).is_some_and(|v| v == "1") && app.current_user_can("manage_options") {
        crate::app::set_ctx(RequestCtx { safe: true, ..crate::app::ctx() });
    }
    SESSION_TOKEN.with(|t| *t.borrow_mut() = token);
    REQUEST_COOKIES.with(|c| *c.borrow_mut() = req.cookies().clone());

    let path = req.path.clone();
    let resp = if let Some(to) = legacy_redirect(&req) {
        Resp::redirect(&to).with_status(301)
    } else if path.starts_with("/rp-content/") || path.starts_with("/wp-content/") {
        crate::media::serve_static(app, &path).unwrap_or_else(|| Resp::text(404, "Not found"))
    } else if !app.is_installed() {
        if path == "/rp-admin/install" {
            crate::admin::install_page(app, &req)
        } else {
            Resp::redirect("/rp-admin/install")
        }
    } else if path == "/rp-json" || path.starts_with("/rp-json/") || path == "/wp-json" || path.starts_with("/wp-json/") || req.get.has("rest_route") {
        crate::rest::handle(app, &req)
    } else if path == crate::routes::LOGIN {
        crate::login::handle(app, &req)
    } else if path == crate::routes::ADMIN || path.starts_with("/rp-admin/") {
        crate::admin::handle(app, &req)
    } else if path == crate::routes::CRON || path == "/wp-cron.php" {
        let n = crate::cron::run_due(app);
        Resp::text(200, &format!("{n} event(s) run"))
    } else if path == "/xmlrpc.php" {
        Resp::text(405, "XML-RPC is not supported; use the REST API at /rp-json/.")
    } else {
        crate::frontend::handle(app, &req)
    };
    crate::ai::changes::record_status(app, resp.status);
    set_ctx(RequestCtx::default());
    resp.header("X-Powered-By", crate::app::PRODUCT)
}

async fn handler(State(app): State<AppRef>, ConnectInfo(addr): ConnectInfo<SocketAddr>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, MAX_BODY).await {
        Ok(b) => b.to_vec(),
        Err(_) => return to_axum(Resp::text(413, "Request too large")),
    };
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
    let pq = parts.uri.path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| "/".into());
    let method = parts.method.as_str().to_string();
    // Behind a reverse proxy on this machine (Caddy, nginx), the visitor is the address the proxy
    // added last to X-Forwarded-For. From anywhere else the header is ignored (it can be forged).
    let forwarded = addr.ip().is_loopback().then(|| headers.get("x-forwarded-for").and_then(|v| v.rsplit(',').next()).map(|v| v.trim().to_string())).flatten();
    let remote = forwarded.filter(|v| v.parse::<std::net::IpAddr>().is_ok()).unwrap_or_else(|| addr.ip().to_string());
    let resp = tokio::task::spawn_blocking(move || {
        let req = Req::new(&method, &pq, headers, bytes, &remote);
        let head = req.method == "HEAD";
        let mut r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dispatch(&app, req))).unwrap_or_else(|_| Resp::text(500, "Internal error"));
        if head {
            r.body.clear();
        }
        r
    })
    .await
    .unwrap_or_else(|_| Resp::text(500, "Internal error"));
    to_axum(resp)
}

fn to_axum(r: Resp) -> Response {
    let mut b = Response::builder().status(r.status);
    for (k, v) in &r.headers {
        b = b.header(k.as_str(), v.as_str());
    }
    b.body(Body::from(r.body)).unwrap_or_else(|_| Response::new(Body::from("bad response")))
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

/// Restart the server in place (same program, same arguments) after the response has gone out:
/// used when the setup wizard changes the database, which is opened once at start.
pub fn restart_soon() {
    let Some(app) = crate::ai::app_ref() else { return };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        app.plugins.stop_all();
        let exe = std::env::current_exe().unwrap_or_else(|_| "rp".into());
        let mut cmd = std::process::Command::new(exe);
        cmd.args(std::env::args_os().skip(1)).env(RESTARTED, "1");
        eprintln!("Restarting with the new database settings…");
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let e = cmd.exec();
            eprintln!("Could not restart: {e}. Start the server again.");
            std::process::exit(1);
        }
        #[cfg(not(unix))]
        {
            if let Err(e) = cmd.spawn() {
                eprintln!("Could not restart: {e}. Start the server again.");
            }
            std::process::exit(0);
        }
    });
}

pub async fn serve(app: AppRef, listen: &str, explicit: bool) -> std::io::Result<()> {
    let router = axum::Router::new().fallback(handler).with_state(app.clone());
    let listener = bind(listen, explicit).await?;
    let addr = listener.local_addr()?;
    if let Some(port) = listen.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok()).filter(|p| *p != addr.port()) {
        // A local site moved to another port: link to where it is actually served (not saved).
        crate::app::set_port_override(port, addr.port());
    }
    if !app.is_installed() {
        eprintln!("Not installed yet: open http://{addr}/rp-admin/install to set up the site.");
    }
    eprintln!("{} {} listening on http://{addr}", crate::app::PRODUCT, crate::app::VERSION);
    eprintln!("Database: {}", app.db.description);
    let shutdown_app = app.clone();
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            // Ctrl+C or a stop signal (systemd, docker, `kill`): stop plugin services first.
            #[cfg(unix)]
            {
                let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {},
                    _ = term.recv() => {},
                }
            }
            #[cfg(not(unix))]
            let _ = tokio::signal::ctrl_c().await;
            eprintln!("Stopping…");
            shutdown_app.plugins.stop_all();
        })
        .await
}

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
        return Some(format!("{}/{}", crate::routes::ADMIN, crate::routes::clean_admin(&format!("{screen}{q}"))));
    }
    if p == "/wp-sitemap.xml" {
        return Some(crate::routes::SITEMAP.into());
    }
    if let Some(rest) = p.strip_prefix("/wp-sitemap-") {
        return Some(format!("{}{rest}", crate::routes::SITEMAP_PREFIX));
    }
    None
}
