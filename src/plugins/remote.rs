//! Remote plugins: a vendor's service answers the plugin's calls (`"runtime": "http"` with a
//! `"url"`), so its code never reaches the site (premium plugins, Shopify-style apps, any
//! language). What the core adds around the plain HTTP runtime:
//!
//! - Install: each activation makes a new install (id + secret) and sends it to the vendor
//!   (`"kind": "install"`), with the site, the granted permissions and where to call back. The
//!   vendor may refuse (no licence): activation fails with its message. Deactivation tells the
//!   vendor (`"uninstall"`) and forgets the install, so its secret and host token stop working.
//! - Signed calls: every call carries `X-RP-Install`, `X-RP-Timestamp`, `X-RP-Nonce` (new for
//!   each call) and `X-RP-Signature` (`v1=` + hex HMAC-SHA256 of `"<timestamp>.<nonce>.<body>"`
//!   with the install's secret). Vendors reject unsigned, wrongly signed, stale (over 5 minutes)
//!   or replayed (nonce seen before) calls: nobody else can pose as the site or forge its users.
//!   Two identical calls in one request (the same filter twice) differ by their nonce.
//! - Call back: the request's `context.api` names the site's public REST address and a host
//!   token tied to this install (also usable outside a call: a nightly sync).
//! - Outages: page-rendering calls wait at most RENDER_TIMEOUT; an unreachable vendor is skipped
//!   for DOWN_FOR (filters keep their value, pages render), and the plugin's registrations are
//!   kept from its last answer, so a site restart during an outage still knows its blocks,
//!   routes and pages.

use crate::app::App;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// The installs of remote plugins: `{slug: {"id", "secret"}}`. Never readable by plugins.
pub const INSTALLS: &str = "rp_remote_installs";

/// How long a page waits for a vendor's answer to a filter, action, shortcode or block.
pub const RENDER_TIMEOUT: Duration = Duration::from_secs(3);

/// How long an unreachable vendor is skipped before trying again.
const DOWN_FOR: Duration = Duration::from_secs(30);

static DOWN: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, Instant>>> = std::sync::LazyLock::new(Default::default);

pub fn is_remote(m: &super::Manifest) -> bool {
    m.url.as_deref().is_some_and(|u| !u.trim().is_empty())
}

/// May the core call this address? Public https addresses; http and private ones only for a
/// developer's own service (RP_PLUGIN_LOCAL_URLS=1).
pub fn local_urls() -> bool {
    cfg!(test) || crate::config::env("RP_PLUGIN_LOCAL_URLS", "WP_RS_PLUGIN_LOCAL_URLS").is_some_and(|v| v == "1")
}

pub fn check_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") || (local_urls() && url.starts_with("http://")) {
        Ok(())
    } else {
        Err("The plugin's `url` must be an https address.".into())
    }
}

/// The agent for calls to vendors: public addresses only (no SSRF into this server's network),
/// no redirects (a signed body goes only where the manifest says).
pub fn agent(timeout: Duration) -> ureq::Agent {
    if local_urls() {
        crate::util::http_config().timeout_global(Some(timeout)).max_redirects(0).build().new_agent()
    } else {
        crate::util::public_http_with(timeout.as_secs().max(1), 0)
    }
}

/// The host a remote plugin runs on, for the owner to see.
pub fn host_of(m: &super::Manifest) -> Option<String> {
    let url = m.url.as_deref()?.trim();
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("");
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The install of an active (or activating) remote plugin: (id, secret).
pub fn install_of(app: &App, slug: &str) -> Option<(String, String)> {
    let all = app.opt_json(INSTALLS);
    let i = all.get(slug)?;
    Some((i["id"].as_str()?.to_string(), i["secret"].as_str()?.to_string()))
}

/// The address the install was made with (its vendor's `url` then).
pub fn installed_url(app: &App, slug: &str) -> Option<String> {
    app.opt_json(INSTALLS).get(slug)?["url"].as_str().map(String::from)
}

fn save(app: &App, slug: &str, install: Option<(&str, &str, &str)>) {
    let mut all = app.opt_json(INSTALLS);
    if !all.is_object() {
        all = json!({});
    }
    match install {
        Some((id, secret, url)) => all[slug] = json!({"id": id, "secret": secret, "url": url}),
        None => {
            all.as_object_mut().map(|m| m.remove(slug));
        }
    }
    app.update_option_json(INSTALLS, &all);
}

/// The site's answer to `GET rp/v1/remote-install/<id>`: proof, keyed with the install's
/// secret, that the install is this site's, for this plugin at this address. A vendor checks it
/// (with its own slug and address) before accepting an install, so nobody can make one in a
/// site's name: not a stranger, and not another vendor passing on its own install (a licensed
/// site's, to get its features for free).
pub fn proof(app: &App, id: &str) -> Option<String> {
    let all = app.opt_json(INSTALLS);
    let (slug, i) = all.as_object()?.iter().find(|(_, i)| i["id"].as_str().is_some_and(|x| crate::util::ct_eq(x.as_bytes(), id.as_bytes())))?;
    Some(proof_for(i["secret"].as_str()?, id, slug, i["url"].as_str().unwrap_or("")))
}

pub fn proof_for(secret: &str, id: &str, slug: &str, url: &str) -> String {
    crate::util::hmac_hex(secret, &format!("rp-install-proof.{id}.{slug}.{url}"))
}

pub fn signature(secret: &str, timestamp: u64, nonce: &str, body: &str) -> String {
    format!("v1={}", crate::util::hmac_hex(secret, &format!("{timestamp}.{nonce}.{body}")))
}

/// The headers that sign one call to a remote plugin.
pub fn signed_headers(app: &App, slug: &str, body: &str) -> Vec<(&'static str, String)> {
    let Some((id, secret)) = install_of(app, slug) else { return Vec::new() };
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut n = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut n);
    let nonce = hex::encode(n);
    let sig = signature(&secret, ts, &nonce, body);
    vec![("X-RP-Install", id), ("X-RP-Timestamp", ts.to_string()), ("X-RP-Nonce", nonce), ("X-RP-Signature", sig)]
}

/// Where a remote plugin calls back: the site's public REST address.
pub fn api_base(app: &App, slug: &str) -> String {
    #[cfg(test)]
    if let Some(local) = TEST_LOCAL_API.lock().contains(slug).then(|| app.plugin_api_base()) {
        return local;
    }
    let _ = slug;
    app.rest_url("/")
}

/// Test sites don't listen on their public address: these plugins call back on the local one.
#[cfg(test)]
pub static TEST_LOCAL_API: parking_lot::Mutex<std::collections::BTreeSet<String>> = parking_lot::Mutex::new(std::collections::BTreeSet::new());

/// Is the vendor being skipped after failing to answer?
pub fn is_down(slug: &str) -> bool {
    DOWN.lock().get(slug).is_some_and(|t| t.elapsed() < DOWN_FOR)
}

pub fn mark_down(slug: &str) {
    DOWN.lock().insert(slug.to_string(), Instant::now());
    SLOW.lock().remove(slug);
}

pub fn mark_up(slug: &str) {
    DOWN.lock().remove(slug);
    SLOW.lock().remove(slug);
}

/// Slow answers in a row before a vendor is skipped: one slow moment (a cold start, a blip)
/// doesn't take its filters off every page for DOWN_FOR.
const SLOW_IN_A_ROW: u32 = 3;

static SLOW: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, u32>>> = std::sync::LazyLock::new(Default::default);

/// A page waited too long for this vendor; the third time in a row it is skipped for a while.
pub fn mark_slow(slug: &str) {
    let n = {
        let mut slow = SLOW.lock();
        let n = slow.entry(slug.to_string()).or_insert(0);
        *n += 1;
        *n
    };
    if n >= SLOW_IN_A_ROW {
        mark_down(slug);
    }
}

fn post(app: &App, slug: &str, url: &str, body: &str) -> Result<Value, String> {
    // The vendor's own refusal (402 with {"error": "No licence for this site."}) is read, not dropped.
    let mut req = agent(Duration::from_secs(15)).post(url).config().http_status_as_error(false).build().header("Content-Type", "application/json");
    for (k, v) in signed_headers(app, slug, body) {
        req = req.header(k, v);
    }
    let mut resp = req.send(body).map_err(|e| format!("{} didn't answer: {e}", host_of_url(url)))?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    let v: Value = serde_json::from_str(text.trim()).unwrap_or(Value::Null);
    if let Some(e) = v["error"].as_str().filter(|e| !e.is_empty()) {
        return Err(e.chars().take(300).collect());
    }
    if !(200..300).contains(&status) {
        return Err(format!("{} answered {status}.", host_of_url(url)));
    }
    Ok(v)
}

fn host_of_url(url: &str) -> String {
    host_of(&super::Manifest { url: Some(url.to_string()), ..Default::default() }).unwrap_or_else(|| "The plugin's service".into())
}

/// The context of an install or uninstall message.
fn context(app: &App, slug: &str) -> Value {
    json!({
        "plugin": slug,
        "plugin_url": installed_url(app, slug).unwrap_or_default(),
        "site": {"name": app.blogname(), "home": app.home_url("/"), "url": app.site_url("/"), "language": crate::i18n::lang_attr(&crate::i18n::current(app))},
        "api": {"base": api_base(app, slug), "token": super::host_token(app, slug)},
        "version": crate::app::VERSION,
    })
}

/// A new install for a remote plugin being turned on, sent to its vendor. On refusal (no
/// licence, unreachable) nothing is kept and the plugin stays off.
pub fn install(app: &App, info: &super::PluginInfo) -> Result<(), String> {
    let url = info.manifest.url.clone().unwrap_or_default();
    check_url(&url)?;
    if !super::permissions::has(&info.manifest.permissions, "network") {
        return Err("A plugin served from an address (`url`) needs the “network” permission.".into());
    }
    let id = crate::util::random_token(24);
    let secret = crate::util::random_token(48);
    save(app, &info.slug, Some((&id, &secret, &url)));
    let body = json!({
        "kind": "install",
        "args": [{"id": id, "secret": secret, "permissions": info.manifest.permissions, "network": info.manifest.network}],
        "context": context(app, &info.slug),
    })
    .to_string();
    // Only a plugin's own answer counts: a web page or an empty 200 (a wrong address) doesn't.
    post(app, &info.slug, &url, &body)
        .and_then(|v| if v.get("result").is_some() { Ok(()) } else { Err(format!("{} didn't answer as a RustPress plugin (expected {{\"result\": true}}).", host_of_url(&url))) })
        .inspect_err(|_| save(app, &info.slug, None))
}

/// Tell the vendor the plugin was turned off and forget the install (its secret and host token
/// stop working). The vendor being unreachable doesn't keep the plugin on.
/// End a plugin's install (turned off, turned off for failing, removed): the vendor it was
/// installed with is told (even if plugin.json now names another, or the folder is gone) and
/// the secret is forgotten.
pub fn uninstall(app: &App, slug: &str) {
    if install_of(app, slug).is_none() {
        return;
    }
    if let Some(url) = installed_url(app, slug) {
        let body = json!({"kind": "uninstall", "args": [], "context": context(app, slug)}).to_string();
        if let Err(e) = post(app, slug, &url, &body) {
            app.log(&format!("plugin {slug}: the vendor wasn't told it was turned off: {e}"));
        }
    }
    save(app, slug, None);
    mark_up(slug);
}

/// Why a remote plugin wasn't turned on without the owner's consent.
pub fn needs_consent(m: &super::Manifest) -> String {
    let host = host_of(m).unwrap_or_default();
    format!("This plugin runs on {host}. Turn it on from the Plugins screen, which shows what it shares with {host}.")
}

/// A remote plugin that is off: what turning it on shares with whom, for the owner to approve
/// first (None for other plugins).
pub fn consent(app: &App, slug: &str) -> Option<(String, String)> {
    let p = app.plugins.find(app, slug)?;
    if !is_remote(&p.manifest) || app.plugins.is_active(slug) {
        return None;
    }
    Some((host_of(&p.manifest).unwrap_or_default(), super::permissions::label(&p.manifest.permissions)))
}

#[cfg(test)]
mod slow_tests {
    /// One or two slow answers don't take a vendor off pages; three in a row do, and a quick
    /// answer starts the count again.
    #[test]
    fn three_slow_answers_in_a_row_skip_a_vendor() {
        let slug = "zz-slow-vendor";
        super::mark_up(slug);
        super::mark_slow(slug);
        super::mark_slow(slug);
        assert!(!super::is_down(slug));
        super::mark_up(slug);
        super::mark_slow(slug);
        super::mark_slow(slug);
        assert!(!super::is_down(slug), "the count starts again after a quick answer");
        super::mark_slow(slug);
        assert!(super::is_down(slug));
        super::mark_up(slug);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_cover_time_and_body() {
        let a = signature("s3cret", 1_800_000_000, "n1", "{\"kind\":\"filter\"}");
        assert!(a.starts_with("v1=") && a.len() == 67);
        assert_ne!(a, signature("s3cret", 1_800_000_001, "n1", "{\"kind\":\"filter\"}"));
        assert_ne!(a, signature("s3cret", 1_800_000_000, "n2", "{\"kind\":\"filter\"}"), "identical calls differ by nonce");
        assert_ne!(a, signature("s3cret", 1_800_000_000, "n1", "{\"kind\":\"action\"}"));
        assert_ne!(a, signature("other", 1_800_000_000, "n1", "{\"kind\":\"filter\"}"));
    }

    #[test]
    fn hosts_and_addresses() {
        let m = |u: &str| super::super::Manifest { url: Some(u.into()), ..Default::default() };
        assert_eq!(host_of(&m("https://Pricing.Acme.com/rp/hook?x=1")).as_deref(), Some("pricing.acme.com"));
        assert_eq!(host_of(&m("https://user@acme.com:8443/")).as_deref(), Some("acme.com:8443"));
        assert!(check_url("https://acme.com/").is_ok());
        assert!(check_url("ftp://acme.com/").is_err());
    }

    #[test]
    fn outages_are_skipped_for_a_while() {
        assert!(!is_down("zz-remote-down"));
        mark_down("zz-remote-down");
        assert!(is_down("zz-remote-down"));
        mark_up("zz-remote-down");
        assert!(!is_down("zz-remote-down"));
    }

    /// A vendor's service, as a test: answers install, describe, the_title, deactivate and
    /// uninstall, checks every call's signature, and can stop answering or refuse installs.
    struct Vendor {
        port: u16,
        seen: std::sync::Arc<parking_lot::Mutex<Vec<Value>>>,
        down: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    fn vendor(refuse: bool) -> Vendor {
        use std::io::{BufRead, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<Value>::new()));
        let down = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (seen2, down2) = (seen.clone(), down.clone());
        std::thread::spawn(move || {
            let mut secret = String::new();
            for conn in l.incoming() {
                let Ok(mut conn) = conn else { continue };
                if down2.load(std::sync::atomic::Ordering::SeqCst) {
                    drop(conn);
                    continue;
                }
                let mut r = std::io::BufReader::new(conn.try_clone().unwrap());
                let mut headers = std::collections::HashMap::new();
                let mut line = String::new();
                let _ = r.read_line(&mut line);
                loop {
                    line.clear();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                let mut body = vec![0; len];
                let _ = r.read_exact(&mut body);
                let body = String::from_utf8_lossy(&body).to_string();
                let req: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let kind = req["kind"].as_str().unwrap_or("").to_string();
                if kind == "install" {
                    secret = req["args"][0]["secret"].as_str().unwrap_or("").to_string();
                }
                let ts: u64 = headers.get("x-rp-timestamp").and_then(|v| v.parse().ok()).unwrap_or(0);
                let signed = !secret.is_empty()
                    && headers.get("x-rp-signature").map(String::as_str) == Some(signature(&secret, ts, headers.get("x-rp-nonce").map(String::as_str).unwrap_or(""), &body).as_str());
                seen2.lock().push(json!({"kind": kind, "signed": signed, "token_header": headers.get("x-wp-rs-token"), "install": headers.get("x-rp-install"), "req": req}));
                let (status, reply) = match kind.as_str() {
                    _ if !signed => (401, json!({"error": "bad signature"})),
                    "install" if refuse => (402, json!({"error": "No licence for this site."})),
                    "describe" => (200, json!({"result": {"filters": [{"hook": "the_title", "priority": 10, "accepted_args": 1}]}})),
                    "filter" => (200, json!({"result": format!("★ {}", req["args"][0].as_str().unwrap_or(""))})),
                    _ => (200, json!({"result": null})),
                };
                let text = reply.to_string();
                let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
            }
        });
        Vendor { port, seen, down }
    }

    fn remote_plugin(app: &App, slug: &str, port: u16) {
        let dir = app.cfg.plugins_dir().join(slug);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), json!({"name": "Acme Titles", "runtime": "http", "url": format!("http://127.0.0.1:{port}/hook"), "permissions": ["network"]}).to_string()).unwrap();
    }

    #[test]
    fn remote_plugins_install_sign_fall_back_and_uninstall() {
        let app = crate::testsite::site("remote-plugin");
        let v = vendor(false);
        remote_plugin(&app, "zz-acme", v.port);
        // The owner is asked first: it runs elsewhere.
        let (host, _) = consent(&app, "zz-acme").expect("asks before turning on");
        assert_eq!(host, format!("127.0.0.1:{}", v.port));
        let e = app.plugins.activate(&app, "zz-acme").unwrap_err();
        assert!(e.contains("Plugins screen") && v.seen.lock().is_empty(), "not without the owner's consent: {e}");
        app.plugins.activate_consented(&app, "zz-acme").unwrap();
        assert!(consent(&app, "zz-acme").is_none(), "on: nothing to ask");
        let (id, secret) = install_of(&app, "zz-acme").expect("an install");
        {
            let seen = v.seen.lock();
            let install = &seen[0];
            assert_eq!(install["kind"], "install");
            assert_eq!(install["req"]["args"][0]["id"], id.as_str());
            assert_eq!(install["req"]["args"][0]["secret"], secret.as_str());
            assert_eq!(install["req"]["context"]["api"]["base"], json!(app.rest_url("/")), "calls back to the public address");
            assert!(seen.iter().all(|c| c["signed"] == true && c["install"] == json!(id) && c["token_header"].is_null()), "every call signed, no token header: {seen:?}");
        }
        // The site confirms the install to its vendor (and nobody else's).
        let (status, data, _) = crate::rest::internal_request(&app, "GET", &format!("/rp/v1/remote-install/{id}"), Value::Null);
        let url = installed_url(&app, "zz-acme").unwrap();
        assert_eq!(v.seen.lock()[0]["req"]["context"]["plugin_url"], json!(url), "the install names the address it was sent to");
        assert_eq!((status, data.clone()), (200, json!({"proof": proof_for(&secret, &id, "zz-acme", &url)})));
        // Bound to this plugin at this address: another vendor handed this install can't pass it
        // off as one of its own plugins.
        assert_ne!(data["proof"], json!(proof_for(&secret, &id, "other-plugin", &url)));
        assert_ne!(data["proof"], json!(proof_for(&secret, &id, "zz-acme", "https://other.example/hook")));
        assert_eq!(crate::rest::internal_request(&app, "GET", "/rp/v1/remote-install/forged123", Value::Null).0, 404);
        // Its filter runs; its host token works and is tied to the install.
        assert_eq!(crate::hooks::apply_filters(&app, "the_title", json!("Hi"), &[]), json!("★ Hi"));
        let token = super::super::host_token(&app, "zz-acme");
        assert_eq!(app.plugins.slug_for_token(&app, &token).as_deref(), Some("zz-acme"));
        // The vendor stops answering: pages keep their titles and stop waiting for it.
        v.down.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(crate::hooks::apply_filters(&app, "the_title", json!("Hi"), &[]), json!("Hi"));
        assert!(is_down("zz-acme"));
        let t = Instant::now();
        assert_eq!(crate::hooks::apply_filters(&app, "the_title", json!("Hi"), &[]), json!("Hi"));
        assert!(t.elapsed() < Duration::from_millis(500), "skipped while down");
        // Off: the vendor is told (when it answers again) and the install's token stops working.
        v.down.store(false, std::sync::atomic::Ordering::SeqCst);
        app.plugins.deactivate(&app, "zz-acme");
        assert!(install_of(&app, "zz-acme").is_none());
        assert!(v.seen.lock().iter().any(|c| c["kind"] == "uninstall" && c["signed"] == true));
        assert!(app.plugins.slug_for_token(&app, &token).is_none());
        // A plugin can't read the installs' secrets.
        assert!(!super::super::permissions::option_allowed(&None, "zz-acme", INSTALLS, false));
    }

    #[test]
    fn a_vendor_can_refuse_an_install() {
        let app = crate::testsite::site("remote-refused");
        let v = vendor(true);
        remote_plugin(&app, "zz-nolicence", v.port);
        let e = app.plugins.activate_consented(&app, "zz-nolicence").unwrap_err();
        assert!(e.contains("No licence for this site."), "{e}");
        assert!(install_of(&app, "zz-nolicence").is_none());
        assert!(!app.plugins.is_active("zz-nolicence"));
    }

    #[test]
    fn installs_are_taken_back_and_new_vendors_approved_again() {
        let app = crate::testsite::site("remote-undo");
        let v = vendor(false);
        // No "network": refused before the vendor hears anything.
        let dir = app.cfg.plugins_dir().join("zz-nonet");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), json!({"name": "No net", "runtime": "http", "url": format!("http://127.0.0.1:{}/", v.port), "permissions": []}).to_string()).unwrap();
        assert!(app.plugins.activate_consented(&app, "zz-nonet").unwrap_err().contains("network"));
        assert!(v.seen.lock().is_empty() && install_of(&app, "zz-nonet").is_none());
        // An update that points it at another vendor: off until the owner approves that one.
        remote_plugin(&app, "zz-moved", v.port);
        app.plugins.activate_consented(&app, "zz-moved").unwrap();
        let other = vendor(false);
        remote_plugin(&app, "zz-moved", other.port);
        let e = app.plugins.reload(&app, "zz-moved").unwrap_err();
        assert!(e.contains("address changed"), "{e}");
        assert!(install_of(&app, "zz-moved").is_none());
        assert!(v.seen.lock().iter().any(|c| c["kind"] == "uninstall"), "the old vendor is told");
        assert!(other.seen.lock().is_empty(), "the new one hears nothing yet");
    }
}
