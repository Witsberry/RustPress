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
/// Pages kept ready on install (before a visitor opens them): JSON list of paths.
pub const LIST_PATH: &str = "/rp-offline.json";
/// Extra paths the owner keeps offline, one per line.
pub const PATHS_OPTION: &str = "rp_pwa_offline";
const MAX_LIST: usize = 60;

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

/// `/rp-sw.js`. Its text changes with the RustPress version, the app settings and the active theme, so browsers pick up
/// a new one (and drop the old caches) after either changes.
pub fn script(app: &App) -> Resp {
    let body = if enabled(app) {
        let version =
            crate::util::sha256_hex(format!("{}|{}|{}|{}|{}|{}", crate::app::VERSION, color(app), app.blogname(), app.opt("stylesheet"), app.opt("template"), app.opt(PATHS_OPTION)).as_bytes());
        SW_JS.replace("__VERSION__", &version[..12]).replace("__OFFLINE__", OFFLINE_PATH).replace("__LIST__", LIST_PATH)
    } else {
        SW_OFF_JS.to_string()
    };
    Resp::new(200, "application/javascript; charset=UTF-8", body.into_bytes()).header("Cache-Control", "no-cache").header("Service-Worker-Allowed", "/")
}

/// Paths the worker may keep: on this site, not the admin, login, API, realtime or worker.
pub fn keepable_path(p: &str) -> bool {
    p.starts_with('/')
        && !p.starts_with("//")
        && p.len() <= 300
        && !p.contains(['\\', '#', ' ', '\n', '\r'])
        && !["/rp-admin", "/wp-admin", "/rp-login", "/wp-login.php", "/rp-json", "/wp-json", "/rp-ws", "/rp-cron", "/wp-cron.php", "/rp-sw.js", "/mcp", "/rp-offline.json"]
            .iter()
            .any(|s| p == *s || p.starts_with(&format!("{s}/")) || p.starts_with(&format!("{s}?")))
        && !p.contains("preview=")
}

/// `/rp-offline.json`: the home page, the newest posts, published pages, the owner's own paths
/// and what plugins add (filter `rp_offline_urls`, a list of paths). Only public content.
pub fn list(app: &App) -> Resp {
    if !enabled(app) {
        return Resp::json(200, &serde_json::json!([]));
    }
    // Paths keep the site's folder (a site at /blog lists /blog/about/).
    let home = app.home_url("/");
    let origin: String = match home.find("://").and_then(|i| home[i + 3..].find('/').map(|j| i + 3 + j)) {
        Some(e) => home[..e].to_string(),
        None => home.trim_end_matches('/').to_string(),
    };
    let path_of = |url: &str| url.strip_prefix(origin.as_str()).filter(|p| p.is_empty() || p.starts_with('/')).map(|p| if p.is_empty() { "/".to_string() } else { p.to_string() });
    let home_path = path_of(&home).unwrap_or_else(|| "/".into());
    let mut out: Vec<String> = vec![home_path];
    let q = |t: &str, n: i64, order: &str| crate::posts::PostQuery {
        post_type: vec![t.into()],
        per_page: n,
        orderby: order.into(),
        order: if order == "date" { "DESC".into() } else { "ASC".into() },
        no_total: true,
        ..Default::default()
    };
    let (pages, _) = app.query_posts(&q("page", 20, "menu_order"));
    let (posts, _) = app.query_posts(&q("post", 10, "date"));
    for p in pages.iter().chain(posts.iter()).filter(|p| p.password.is_empty()) {
        out.extend(path_of(&app.permalink(p)));
    }
    out.extend(app.opt(PATHS_OPTION).lines().map(|l| l.trim().to_string()));
    let added = crate::hooks::apply_filters(app, "rp_offline_urls", serde_json::json!([]), &[]);
    out.extend(added.as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(|s| path_of(s).unwrap_or_else(|| s.to_string())));
    let mut seen = std::collections::HashSet::new();
    let out: Vec<String> = out.into_iter().filter(|p| keepable_path(p) && seen.insert(p.clone())).take(MAX_LIST).collect();
    Resp::json(200, &serde_json::json!(out)).header("Cache-Control", "public, max-age=300")
}

/// `/rp-offline`: what the app shows for a page it hasn't kept, without a connection.
pub fn offline_page(app: &App) -> Resp {
    let name = crate::util::esc_html(&app.blogname());
    let icon = crate::siteicon::url(app, 192).map(|u| format!("<img src=\"{}\" width=\"96\" height=\"96\" alt=\"\">", crate::util::esc_attr(&u))).unwrap_or_default();
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>Offline · {name}</title><style>body{{margin:0;min-height:100vh;display:grid;place-items:center;font:16px/1.5 system-ui,sans-serif;background:{c};color:#1d2327;text-align:center;padding:24px;box-sizing:border-box}}button{{font:inherit;padding:10px 18px;border-radius:8px;border:1px solid #8c8f94;background:#fff;cursor:pointer}}</style></head><body><main>{icon}<h1 style=\"font-size:22px\">You're offline</h1><p>{name} can't be reached right now. Pages you opened before still work.</p><button onclick=\"location.reload()\">Try again</button><ul id=\"kept\" style=\"list-style:none;padding:0;margin-top:24px;text-align:left\"></ul></main><script>caches.keys().then(function(k){{return Promise.all(k.filter(function(n){{return n.indexOf('rp-app-')===0}}).map(function(n){{return caches.open(n).then(function(c){{return c.keys()}})}}))}}).then(function(all){{var ul=document.getElementById('kept'),seen={{}};[].concat.apply([],all).forEach(function(r){{var u=new URL(r.url);var key=u.pathname+u.search;if(u.origin!==location.origin||u.pathname==='{off}'||u.pathname==='/rp-refreshed'||seen[key]||/\\.(css|js|png|jpe?g|webp|svg|gif|ico|woff2?|json)$/i.test(u.pathname))return;seen[key]=1;var a=document.createElement('a');a.href=key;var label=key;try{{label=decodeURIComponent(key)}}catch(e){{}}a.textContent=label;var li=document.createElement('li');li.appendChild(a);ul.appendChild(li)}});if(ul.children.length){{var h=document.createElement('p');h.textContent='Available offline:';ul.parentNode.insertBefore(h,ul)}}}}).catch(function(){{}});</script></body></html>",
        c = crate::util::esc_attr(&color(app)),
        off = OFFLINE_PATH,
    );
    Resp::new(200, "text/html; charset=UTF-8", html.into_bytes()).header("Cache-Control", "no-cache")
}

/// The service worker. Only GET requests to this site, never the admin, login, API, realtime,
/// previews or anything the server marks private or no-store; pages from the network first (the
/// kept copy only without a connection), the site's files from the copy while it refreshes.
const SW_JS: &str = r#"'use strict';
const CACHE = 'rp-app-__VERSION__';
const OFFLINE = '__OFFLINE__';
const LIST = '__LIST__';
const MAX_ITEMS = 300;
const REFRESH = 'rp-refreshed';
const SKIP = /^\/(rp-admin|wp-admin|rp-login|wp-login\.php|rp-json|wp-json|rp-ws|rp-cron|wp-cron\.php|rp-sw\.js|rp-offline\.json|mcp)(\/|$|\?)/;
function keepable(res) {
  if (!res || !res.ok || res.type !== 'basic') return false;
  const cc = (res.headers.get('cache-control') || '').toLowerCase();
  return !/no-store|private/.test(cc);
}
// Oldest entries go first once the copy holds more than MAX_ITEMS (the offline page stays).
function trim(c) {
  return c.keys().then((keys) => {
    const extra = keys.filter((k) => new URL(k.url).pathname !== OFFLINE).slice(0, Math.max(0, keys.length - MAX_ITEMS));
    return Promise.all(extra.map((k) => c.delete(k)));
  });
}
// The site's chosen pages, fetched as a signed-out visitor sees them; failures are skipped.
function prefetch() {
  return caches.open(CACHE).then((c) => fetch(LIST, { credentials: 'omit', cache: 'no-cache' }).then((r) => r.ok ? r.json() : []).then((paths) =>
    {
      // Three at a time, so a visitor's first visit is a trickle, not a burst on the server.
      const queue = (Array.isArray(paths) ? paths : []).slice(0, 60).filter((p) => typeof p === 'string' && p.startsWith('/') && !p.startsWith('//') && !SKIP.test(p));
      const next = () => { if (!queue.length) return null; const p = queue.shift(); return fetch(p, { credentials: 'omit' }).then((res) => keepable(res) && !res.redirected ? c.put(p, res) : null).catch(() => null).then(next); };
      return new Promise((r) => setTimeout(r, 3000)).then(() => Promise.all([next(), next(), next()]));
    }
  ).then(() => c.put(REFRESH, new Response(String(Date.now())))).then(() => trim(c))).catch(() => {});
}
self.addEventListener('install', (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.add(new Request(OFFLINE, { cache: 'reload' }))).then(() => self.skipWaiting()));
});
self.addEventListener('activate', (e) => {
  e.waitUntil(caches.keys().then((keys) => Promise.all(keys.filter((k) => k.startsWith('rp-app-') && k !== CACHE).map((k) => caches.delete(k))))
    .then(() => self.registration.navigationPreload && self.registration.navigationPreload.enable().catch(() => {}))
    .then(() => self.clients.claim()).then(() => { prefetch(); }));
});
// Refresh the chosen pages at most once a day, after a page loads online.
function maybeRefresh() {
  caches.open(CACHE).then((c) => c.match(REFRESH)).then((r) => r ? r.text() : '0').then((t) => { if (Date.now() - Number(t) > 86400000) prefetch(); }).catch(() => {});
}
self.addEventListener('fetch', (e) => {
  const req = e.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== location.origin || SKIP.test(url.pathname) || url.searchParams.has('preview') || url.searchParams.has('rp_preview')) return;
  if (req.mode === 'navigate') {
    e.respondWith(Promise.resolve(e.preloadResponse).then((pre) => pre || fetch(req)).then((res) => {
      if (keepable(res)) { const copy = res.clone(); e.waitUntil(caches.open(CACHE).then((c) => c.put(req, copy).then(() => trim(c)))); }
      maybeRefresh();
      return res;
    }).catch(() => caches.match(req, { ignoreVary: true }).then((hit) => hit || caches.match(OFFLINE))));
    return;
  }
  if (['style', 'script', 'font', 'image'].includes(req.destination)) {
    e.respondWith(caches.open(CACHE).then((c) => c.match(req).then((hit) => {
      const fresh = fetch(req).then((res) => { if (keepable(res)) c.put(req, res.clone()).then(() => trim(c)); return res; });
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
    /// The offline list holds public paths only: no admin, API, worker, previews or other sites.
    #[test]
    fn offline_list_is_public_paths() {
        for ok in ["/", "/about/", "/2026/01/hello/", "/shop?cat=1"] {
            assert!(super::keepable_path(ok), "{ok}");
        }
        for bad in ["//evil.com/x", "https://evil.com/", "/rp-admin/", "/wp-json/wp/v2/users", "/rp-login", "/rp-sw.js", "/rp-offline.json", "/x?preview=true", "/a b", "rel"] {
            assert!(!super::keepable_path(bad), "{bad}");
        }
        let app = crate::testsite::site("pwa-list");
        app.update_option(super::OPTION, "1");
        app.update_option(super::PATHS_OPTION, "/menu\n/rp-admin/\n//evil");
        let body = String::from_utf8(super::list(&app).body).unwrap();
        let paths: Vec<String> = serde_json::from_str(&body).unwrap();
        assert!(paths.contains(&"/".to_string()) && paths.contains(&"/menu".to_string()), "{body}");
        assert!(paths.iter().all(|p| super::keepable_path(p)), "{body}");
        app.update_option(super::OPTION, "0");
        assert_eq!(String::from_utf8(super::list(&app).body).unwrap(), "[]");
    }

    #[test]
    fn colors() {
        assert!(super::valid_color("#1a2B3c"));
        assert!(!super::valid_color("red") && !super::valid_color("#12345") && !super::valid_color("#12345g"));
    }
}
