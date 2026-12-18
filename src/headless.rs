//! Headless mode: another front end (Next.js, Astro, a mobile app…) shows the site and RustPress
//! serves the admin and the REST API.
//!
//! * **Allowed origins (CORS):** browsers on the listed front-end origins may call the REST API
//!   (exact origins, never `*`, never with cookies). Server-side front ends need no CORS.
//! * **Headless mode:** the built-in theme front end is off. The site address (`home`) becomes the
//!   front end's address, so permalinks, sitemaps and "View" links point there, and requests for
//!   pages on this server are redirected to the same path on the front end. Media stays here.
//! * **Webhooks:** content, menu, comment and settings changes are POSTed to each webhook URL as
//!   JSON, batched for a second, signed with `X-RP-Signature: sha256=HMAC(secret, timestamp + "." +
//!   body)` and `X-RP-Timestamp`, retried 3 times, failures logged.
//! * **Previews:** "Preview" on a draft opens `<front end><preview path>?id=&type=&token=`; the
//!   token lets `GET /rp-json/wp/v2/<type>/<id>?preview_token=…` return that one draft for 10
//!   minutes, nothing else.

use crate::app::App;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const OPTION: &str = "rp_headless";
const PREVIEW_SECS: i64 = 600;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Webhook {
    pub url: String,
    pub secret: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub enabled: bool,
    /// The front end's address, e.g. https://www.example.com
    #[serde(default)]
    pub frontend_url: String,
    /// Browser origins allowed to call the REST API.
    #[serde(default)]
    pub origins: Vec<String>,
    #[serde(default)]
    pub webhooks: Vec<Webhook>,
    /// Path on the front end that shows a draft (gets ?id=&type=&token=).
    #[serde(default)]
    pub preview_path: String,
    /// The site address before headless mode, restored when it's turned off.
    #[serde(default)]
    pub previous_home: String,
}

pub fn settings(app: &App) -> Settings {
    serde_json::from_value(app.opt_json(OPTION)).unwrap_or_default()
}

pub fn save(app: &App, s: &Settings) {
    app.update_option_json(OPTION, &serde_json::to_value(s).unwrap_or_default());
}

/// `scheme://host[:port]` of a URL, lower-cased; None if it isn't http(s).
pub fn origin_of(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    if host.is_empty() || host.contains('@') {
        return None;
    }
    Some(format!("{scheme}://{host}"))
}

// ------------------------------------------------------------------ CORS

/// CORS headers for a REST response when the request comes from an allowed origin.
pub fn cors_headers(app: &App, origin: &str) -> Vec<(String, String)> {
    if origin.is_empty() {
        return vec![];
    }
    let s = settings(app);
    let Some(o) = origin_of(origin) else { return vec![] };
    if !s.origins.iter().filter_map(|x| origin_of(x)).any(|x| x == o) {
        return vec![];
    }
    vec![
        ("Access-Control-Allow-Origin".into(), o),
        ("Vary".into(), "Origin".into()),
        ("Access-Control-Allow-Methods".into(), "GET, POST, PUT, PATCH, DELETE, OPTIONS".into()),
        ("Access-Control-Allow-Headers".into(), "Authorization, Content-Type, X-RP-Nonce, X-WP-Nonce".into()),
        ("Access-Control-Max-Age".into(), "600".into()),
    ]
}

// ------------------------------------------------------------------ headless mode

/// Turn headless mode on or off. On: the site address becomes the front end's (links point
/// there); off: the previous address comes back.
pub fn set_enabled(app: &App, s: &mut Settings, on: bool) -> Result<(), String> {
    if on {
        let fe = origin_of(&s.frontend_url).ok_or("Enter the front end's address (https://…) first.")?;
        let path = s.frontend_url.trim().trim_end_matches('/').strip_prefix(&fe).unwrap_or("").to_string();
        if !s.enabled {
            s.previous_home = app.opt("home");
        }
        s.enabled = true;
        // Not a move: content keeps its links here (search_replace).
        crate::search_replace::quietly(|| app.update_option("home", &format!("{fe}{path}")));
    } else if s.enabled {
        s.enabled = false;
        let back = if s.previous_home.is_empty() { app.opt("siteurl") } else { s.previous_home.clone() };
        crate::search_replace::quietly(|| app.update_option("home", &back));
    }
    save(app, s);
    Ok(())
}

/// In headless mode, a request for a page here is sent to the same address on the front end.
pub fn redirect_for(app: &App, req: &crate::http::Req) -> Option<crate::http::Resp> {
    let s = settings(app);
    if !s.enabled || !(req.method == "GET" || req.method == "HEAD") {
        return None;
    }
    let home = app.opt("home");
    let target_origin = origin_of(&home)?;
    // Already on the front end's host (same server for both): nothing to do.
    let here = format!("{}://{}", if req.header("x-forwarded-proto") == "https" { "https" } else { "http" }, req.header("host").to_ascii_lowercase());
    if here == target_origin {
        return None;
    }
    Some(crate::http::Resp::redirect(&format!("{}{}", home.trim_end_matches('/'), req.full_path())).with_status(301))
}

// ------------------------------------------------------------------ previews

/// A token that lets the front end read one draft for 10 minutes.
pub fn preview_token(app: &App, post_id: i64) -> String {
    let exp = chrono::Utc::now().timestamp() + PREVIEW_SECS;
    let payload = format!("{post_id}.{exp}");
    format!("{payload}.{}", crate::util::hmac_hex(&app.cfg.secret_key, &format!("preview|{payload}")))
}

pub fn preview_token_ok(app: &App, post_id: i64, token: &str) -> bool {
    let mut p = token.splitn(3, '.');
    let (Some(id), Some(exp), Some(mac)) = (p.next(), p.next(), p.next()) else { return false };
    if id.parse::<i64>().ok() != Some(post_id) || exp.parse::<i64>().map_or(true, |e| e < chrono::Utc::now().timestamp()) {
        return false;
    }
    crate::util::ct_eq(crate::util::hmac_hex(&app.cfg.secret_key, &format!("preview|{id}.{exp}")).as_bytes(), mac.as_bytes())
}

/// Where "Preview" goes for a draft: the front end's preview page in headless mode.
pub fn preview_url(app: &App, p: &crate::posts::Post) -> Option<String> {
    let s = settings(app);
    if !s.enabled {
        return None;
    }
    let base = app.opt("home");
    let path = if s.preview_path.trim().is_empty() { "/api/preview".to_string() } else { s.preview_path.trim().to_string() };
    let rest_base = app.post_type(&p.post_type).map(|t| t.rest_base).unwrap_or_else(|| p.post_type.clone());
    Some(format!("{}{}?id={}&type={}&token={}", base.trim_end_matches('/'), path, p.id, crate::util::url_encode(&rest_base), preview_token(app, p.id)))
}

// ------------------------------------------------------------------ webhooks

struct Pending {
    events: Vec<Value>,
    first: Option<std::time::Instant>,
}

static PENDING: parking_lot::Mutex<Pending> = parking_lot::Mutex::new(Pending { events: Vec::new(), first: None });

/// Queue an event for the webhooks (sent in a batch about a second later).
pub fn event(app: &App, kind: &str, data: Value) {
    if settings(app).webhooks.is_empty() {
        return;
    }
    let mut p = PENDING.lock();
    if p.events.len() >= 500 {
        return; // a burst (an import): the front end gets the first 500 and a full refresh hint
    }
    let mut e = json!({"event": kind, "at": chrono::Utc::now().to_rfc3339()});
    if let (Some(o), Value::Object(d)) = (e.as_object_mut(), data) {
        o.extend(d);
    }
    p.events.push(e);
    p.first.get_or_insert_with(std::time::Instant::now);
}

/// Hook into content changes (called once at start).
pub fn register(app: &crate::app::AppRef) {
    let post = |kind: &'static str| {
        move |app: &App, a: &[Value]| {
            let id = a.first().and_then(|v| v.as_i64()).unwrap_or(0);
            let mut d = json!({"id": id});
            if let Some(p) = app.get_post(id) {
                if ["revision", "auto-draft"].contains(&p.post_type.as_str()) || p.status == "auto-draft" {
                    return Value::Null;
                }
                d = json!({"id": id, "type": p.post_type, "status": p.status, "slug": p.name, "link": app.permalink(&p)});
            }
            event(app, kind, d);
            Value::Null
        }
    };
    app.hooks.add_native("save_post", 99, "webhooks", post("post.saved"));
    app.hooks.add_native("trashed_post", 99, "webhooks", post("post.trashed"));
    app.hooks.add_native("deleted_post", 99, "webhooks", post("post.deleted"));
    let term = |kind: &'static str| {
        move |app: &App, a: &[Value]| {
            event(app, kind, json!({"id": a.first().cloned().unwrap_or(Value::Null), "taxonomy": a.get(2).or(a.get(1)).cloned().unwrap_or(Value::Null)}));
            Value::Null
        }
    };
    app.hooks.add_native("created_term", 99, "webhooks", term("term.saved"));
    app.hooks.add_native("edited_term", 99, "webhooks", term("term.saved"));
    app.hooks.add_native("delete_term", 99, "webhooks", term("term.deleted"));
    app.hooks.add_native("wp_update_nav_menu", 99, "webhooks", |app, a| {
        event(app, "menu.saved", json!({"id": a.first().cloned().unwrap_or(Value::Null)}));
        Value::Null
    });
    for hook in ["comment_post", "edit_comment", "wp_set_comment_status", "deleted_comment"] {
        app.hooks.add_native(hook, 99, "webhooks", |app, a| {
            let id = a.first().and_then(|v| v.as_i64()).unwrap_or(0);
            let post = app.get_comment(id).map(|c| c.post_id).unwrap_or(0);
            event(app, "comment.changed", json!({"id": id, "post": post}));
            Value::Null
        });
    }
    let appref = app.clone();
    std::thread::Builder::new()
        .name("rp-webhooks".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let batch = {
                let mut p = PENDING.lock();
                if p.first.is_some_and(|t| t.elapsed().as_millis() >= 1000) {
                    p.first = None;
                    std::mem::take(&mut p.events)
                } else {
                    Vec::new()
                }
            };
            if !batch.is_empty() {
                deliver(&appref, batch);
            }
        })
        .ok();
}

/// Settings that change what front ends show.
pub fn option_changed(app: &App, name: &str) {
    let watched = [
        "blogname",
        "blogdescription",
        "show_on_front",
        "page_on_front",
        "page_for_posts",
        "permalink_structure",
        "sidebars_widgets",
        "nav_menu_locations",
        "date_format",
        "time_format",
        "posts_per_page",
    ];
    if watched.contains(&name) || name.starts_with("theme_mods_") || name.starts_with("widget_") {
        event(app, "settings.changed", json!({"option": name}));
    }
}

fn deliver(app: &App, events: Vec<Value>) {
    let body = json!({"site": app.site_url("/"), "events": events}).to_string();
    for hook in settings(app).webhooks {
        if hook.url.trim().is_empty() {
            continue;
        }
        let ts = chrono::Utc::now().timestamp().to_string();
        let sig = crate::util::hmac_hex(&hook.secret, &format!("{ts}.{body}"));
        let delivery = crate::util::random_token(16);
        // Never to this server's network or cloud metadata (as every outside request).
        let agent = crate::util::public_http_with(10, 0);
        let mut ok = false;
        let mut last = String::new();
        for (attempt, wait) in [0u64, 10, 60].iter().enumerate() {
            if *wait > 0 {
                std::thread::sleep(std::time::Duration::from_secs(*wait));
            }
            match agent
                .post(hook.url.trim())
                .header("Content-Type", "application/json")
                .header("User-Agent", &format!("RustPress/{}", crate::app::VERSION))
                .header("X-RP-Event", "batch")
                .header("X-RP-Delivery", &delivery)
                .header("X-RP-Timestamp", &ts)
                .header("X-RP-Signature", &format!("sha256={sig}"))
                .send(&body)
            {
                Ok(_) => {
                    ok = true;
                    break;
                }
                Err(e) => last = format!("attempt {}: {e}", attempt + 1),
            }
        }
        if !ok {
            crate::logs::write(crate::logs::Level::Error, "webhooks", &format!("delivery to {} failed ({last})", origin_of(&hook.url).unwrap_or_default()));
        }
    }
}

/// Send a test event to every webhook now (Settings › Headless).
pub fn test(app: &App) {
    deliver(app, vec![json!({"event": "ping", "at": chrono::Utc::now().to_rfc3339()})]);
}

#[cfg(test)]
mod tests {
    #[test]
    fn origins() {
        assert_eq!(super::origin_of("https://WWW.Example.com/blog?x").as_deref(), Some("https://www.example.com"));
        assert_eq!(super::origin_of("http://localhost:3000").as_deref(), Some("http://localhost:3000"));
        assert!(super::origin_of("javascript:alert(1)").is_none());
        assert!(super::origin_of("https://user@evil.com").is_none());
    }
}
