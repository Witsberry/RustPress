//! The site as an installable app (PWA, Settings › General › App): the web manifest says
//! "standalone", and the core's own service worker keeps visited public pages and their files for
//! reading offline, with an offline page for the rest.
//!
//! The service worker is the core's only: a fixed script (`/rp-sw.js`) that never handles the
//! admin, the login, the API, realtime or private pages. Plugins' and themes' service workers are
//! refused (server.rs): a site-wide worker sees every request of the signed-in owner. Turned off,
//! the script unregisters itself and clears its caches on the visitors' devices.

use crate::app::App;
use crate::http::Resp;

pub const OPTION: &str = "rp_pwa";
pub const COLOR_OPTION: &str = "rp_pwa_color";
pub const SW_PATH: &str = "/rp-sw.js";
pub const OFFLINE_PATH: &str = "/rp-offline";

pub fn enabled(app: &App) -> bool {
    app.opt(OPTION) == "1"
}

/// The app's colour (title bar, splash screen): a #rrggbb value, white when unset.
pub fn color(app: &App) -> String {
    let c = app.opt(COLOR_OPTION);
    if valid_color(&c) {
        c
    } else {
        "#ffffff".into()
    }
}

pub fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

/// For the head of public pages: the colour and the worker's registration.
pub fn head(app: &App) -> String {
    if !enabled(app) || crate::app::ctx().export {
        return String::new();
    }
    format!(
        "<meta name=\"theme-color\" content=\"{}\">\n<script>if('serviceWorker' in navigator)addEventListener('load',function(){{navigator.serviceWorker.register('{}',{{scope:'/'}}).catch(function(){{}})}});</script>\n",
        crate::util::esc_attr(&color(app)),
        SW_PATH
    )
}

/// `/rp-sw.js`. Its text changes with the RustPress version and the settings, so browsers pick up
/// a new one (and drop the old caches) after either changes.
pub fn script(app: &App) -> Resp {
    let body = if enabled(app) {
        let version = crate::util::sha256_hex(format!("{}|{}|{}", crate::app::VERSION, color(app), app.blogname()).as_bytes());
        SW_JS.replace("__VERSION__", &version[..12]).replace("__OFFLINE__", OFFLINE_PATH)
    } else {
        SW_OFF_JS.to_string()
    };
    Resp::new(200, "application/javascript; charset=UTF-8", body.into_bytes()).header("Cache-Control", "no-cache").header("Service-Worker-Allowed", "/")
}

/// `/rp-offline`: what the app shows for a page it hasn't kept, without a connection.
pub fn offline_page(app: &App) -> Resp {
    let name = crate::util::esc_html(&app.blogname());
    let icon = crate::siteicon::url(app, 192).map(|u| format!("<img src=\"{}\" width=\"96\" height=\"96\" alt=\"\">", crate::util::esc_attr(&u))).unwrap_or_default();
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>Offline · {name}</title><style>body{{margin:0;min-height:100vh;display:grid;place-items:center;font:16px/1.5 system-ui,sans-serif;background:{c};color:#1d2327;text-align:center;padding:24px;box-sizing:border-box}}button{{font:inherit;padding:10px 18px;border-radius:8px;border:1px solid #8c8f94;background:#fff;cursor:pointer}}</style></head><body><main>{icon}<h1 style=\"font-size:22px\">You're offline</h1><p>{name} can't be reached right now. Pages you opened before still work.</p><button onclick=\"location.reload()\">Try again</button></main></body></html>",
        c = crate::util::esc_attr(&color(app)),
    );
    Resp::new(200, "text/html; charset=UTF-8", html.into_bytes()).header("Cache-Control", "no-cache")
}

/// The service worker. Only GET requests to this site, never the admin, login, API, realtime,
/// previews or anything the server marks private or no-store; pages from the network first (the
/// kept copy only without a connection), the site's files from the copy while it refreshes.
const SW_JS: &str = r#"'use strict';
const CACHE = 'rp-app-__VERSION__';
const OFFLINE = '__OFFLINE__';
const SKIP = /^\/(rp-admin|wp-admin|rp-login|wp-login\.php|rp-json|wp-json|rp-ws|rp-cron|wp-cron\.php|rp-sw\.js|mcp)(\/|$|\?)/;
self.addEventListener('install', (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.add(new Request(OFFLINE, { cache: 'reload' }))).then(() => self.skipWaiting()));
});
self.addEventListener('activate', (e) => {
  e.waitUntil(caches.keys().then((keys) => Promise.all(keys.filter((k) => k.startsWith('rp-app-') && k !== CACHE).map((k) => caches.delete(k)))).then(() => self.clients.claim()));
});
function keepable(res) {
  if (!res || !res.ok || res.type !== 'basic') return false;
  const cc = (res.headers.get('cache-control') || '').toLowerCase();
  return !/no-store|private/.test(cc);
}
self.addEventListener('fetch', (e) => {
  const req = e.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== location.origin || SKIP.test(url.pathname) || url.searchParams.has('preview') || url.searchParams.has('rp_preview')) return;
  if (req.mode === 'navigate') {
    e.respondWith(fetch(req).then((res) => {
      if (keepable(res)) { const copy = res.clone(); caches.open(CACHE).then((c) => c.put(req, copy)); }
      return res;
    }).catch(() => caches.match(req).then((hit) => hit || caches.match(OFFLINE))));
    return;
  }
  if (['style', 'script', 'font', 'image'].includes(req.destination)) {
    e.respondWith(caches.open(CACHE).then((c) => c.match(req).then((hit) => {
      const fresh = fetch(req).then((res) => { if (keepable(res)) c.put(req, res.clone()); return res; });
      if (hit) { fresh.catch(() => {}); return hit; }
      return fresh;
    })));
  }
});
"#;

/// When the app is turned off: remove the worker and its copies from visitors' devices.
const SW_OFF_JS: &str = r#"'use strict';
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (e) => {
  e.waitUntil(caches.keys().then((keys) => Promise.all(keys.filter((k) => k.startsWith('rp-app-')).map((k) => caches.delete(k)))).then(() => self.registration.unregister()));
});
"#;

#[cfg(test)]
mod tests {
    #[test]
    fn colors() {
        assert!(super::valid_color("#1a2B3c"));
        assert!(!super::valid_color("red") && !super::valid_color("#12345") && !super::valid_color("#12345g"));
    }
}
