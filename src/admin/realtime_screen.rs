//! Settings › Realtime: apps for the built-in WebSocket server (realtime.rs).

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

/// What sits in front of RustPress, as far as we can tell: (key, label, why we think so).
fn detect(s: &Screen) -> Vec<(&'static str, &'static str, String)> {
    let h = |k: &str| s.req.header(k).to_ascii_lowercase();
    let mut out: Vec<(&'static str, &'static str, String)> = Vec::new();
    fn push(out: &mut Vec<(&'static str, &'static str, String)>, k: &'static str, l: &'static str, why: String) {
        if !out.iter().any(|(x, _, _)| *x == k) {
            out.push((k, l, why));
        }
    }
    macro_rules! add {
        ($k:expr, $l:expr, $why:expr) => {
            push(&mut out, $k, $l, $why)
        };
    }
    if crate::cgi::is_cgi() {
        add!("cgi", "CGI / FastCGI (shared hosting)", "RustPress runs as a CGI or FastCGI program here".into());
    }
    if !h("cf-ray").is_empty() {
        add!("cloudflare", "Cloudflare", "requests carry a CF-Ray header".into());
    }
    let via = h("via");
    let server_hint = format!("{via} {}", h("x-forwarded-server"));
    for (needle, k, l) in [
        ("caddy", "caddy", "Caddy"),
        ("nginx", "nginx", "nginx"),
        ("apache", "apache", "Apache"),
        ("litespeed", "litespeed", "LiteSpeed"),
        ("traefik", "traefik", "Traefik"),
        ("haproxy", "haproxy", "HAProxy"),
    ] {
        if server_hint.contains(needle) {
            add!(k, l, format!("the proxy names itself in its headers ({})", server_hint.trim()));
        }
    }
    if !h("x-forwarded-server").is_empty() {
        add!("apache", "Apache", "requests carry X-Forwarded-Server, which Apache's mod_proxy adds".into());
    }
    // Web servers running on this machine (Linux): a strong hint which one proxies to us.
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten().take(5000) {
            let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) else { continue };
            let c = comm.trim();
            let hit = match c {
                "nginx" => Some(("nginx", "nginx")),
                "caddy" => Some(("caddy", "Caddy")),
                "apache2" | "httpd" => Some(("apache", "Apache")),
                "litespeed" | "lshttpd" | "openlitespeed" => Some(("litespeed", "LiteSpeed")),
                "traefik" => Some(("traefik", "Traefik")),
                "haproxy" => Some(("haproxy", "HAProxy")),
                _ => None,
            };
            if let Some((k, l)) = hit {
                add!(k, l, format!("a {c} process is running on this server"));
            }
        }
    }
    if h("x-forwarded-for").is_empty() && h("cf-ray").is_empty() && !crate::cgi::is_cgi() {
        // This page reached RustPress itself; a web server found above may serve the public site.
        out.insert(0, ("direct", "No proxy for this page", "you opened the admin at RustPress's own address; if visitors use a domain through a web server, set that one up too".into()));
    } else if out.is_empty() && !h("x-forwarded-for").is_empty() {
        add!("unknown", "A reverse proxy", "requests carry X-Forwarded-For, but the proxy doesn't say which it is".into());
    }
    out
}

/// Setup for each kind of front server. `{up}` is where `rp serve` listens.
fn guides(up: &str, host: &str) -> Vec<(&'static str, &'static str, String)> {
    vec![
        ("direct", "No proxy", "Nothing to do: browsers reach RustPress directly, WebSockets included. For HTTPS, put Caddy or nginx in front (HOSTING.md).".into()),
        ("caddy", "Caddy", format!("Nothing to add: <code>reverse_proxy</code> passes WebSockets through.<pre>{host} {{\n    reverse_proxy {up}\n}}</pre>Then <code>sudo systemctl reload caddy</code>.")),
        ("nginx", "nginx", format!("Add this inside your site's <code>server {{ … }}</code> block (before <code>location /</code>), then <code>sudo nginx -t &amp;&amp; sudo systemctl reload nginx</code>:<pre>location /rp-ws/ {{\n    proxy_pass http://{up};\n    proxy_http_version 1.1;\n    proxy_set_header Upgrade $http_upgrade;\n    proxy_set_header Connection \"upgrade\";\n    proxy_set_header Host $host;\n    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n    proxy_read_timeout 3600s;\n}}</pre>")),
        ("apache", "Apache", format!("Turn on the proxy modules: <code>sudo a2enmod proxy proxy_http proxy_wstunnel</code>. Then, in your site's <code>&lt;VirtualHost&gt;</code>, above your other <code>ProxyPass</code> lines:<pre>ProxyPass        /rp-ws/ ws://{up}/rp-ws/\nProxyPassReverse /rp-ws/ ws://{up}/rp-ws/</pre>Then <code>sudo systemctl reload apache2</code> (<code>httpd</code> on Red Hat systems). Apache 2.4.47 and newer can instead use <code>ProxyPass / http://{up}/ upgrade=websocket</code>.")),
        ("litespeed", "LiteSpeed / OpenLiteSpeed", format!("In the WebAdmin console: Virtual Hosts › your site › Context › Add, type <b>Proxy</b>, URI <code>/rp-ws/</code>, Web Server pointing at <code>{up}</code>. LiteSpeed passes WebSocket upgrades on proxy contexts. Restart LiteSpeed gracefully.")),
        ("traefik", "Traefik", "Nothing to add: Traefik routes WebSockets on the same router as the site.".into()),
        ("haproxy", "HAProxy", "WebSockets work through the normal HTTP backend. Raise the idle timeout so connections stay open: <pre>timeout tunnel 1h</pre> in the <code>defaults</code> or the backend.".into()),
        ("cloudflare", "Cloudflare", "WebSockets are on by default (Network › WebSockets). Your origin server still needs the setup for its own web server, listed here.".into()),
        ("cgi", "CGI / FastCGI (shared hosting)", "A CGI program can't hold a connection open, so there is no WebSocket here. The admin checks for updates every 20 seconds instead. For live updates, run <code>rp serve</code> (a VPS, Docker or a platform that runs programs) behind your web server.".into()),
        ("unknown", "Another proxy or a hosting panel", format!("The proxy must forward WebSocket upgrades for <code>/rp-ws/</code> to <code>{up}</code>: pass the <code>Upgrade</code> and <code>Connection</code> headers, use HTTP/1.1 to the backend, and allow idle connections of an hour. In panels (cPanel, Plesk, CyberPanel) look for a WebSocket or proxy setting for the domain.")),
    ]
}

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    let lines = |t: &str| t.split(['\n', ',', ' ']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>();
    if s.req.is_post() {
        if !s.check("rp-realtime") {
            return expired(app);
        }
        let p = &s.req.post;
        msg = match p.str("do").as_str() {
            "create" => match crate::realtime::create_app(app, &p.str("name"), &lines(&p.str("origins")), p.has("client_events")) {
                Ok(a) => notice(
                    "success",
                    &format!(
                        "App <b>{}</b> created. Copy the secret now: it isn't shown again.<br>App id <code>{}</code> · key <code>{}</code> · secret <code>{}</code>",
                        esc_html(&a.name),
                        esc_html(&a.id),
                        esc_html(&a.key),
                        esc_html(&a.secret)
                    ),
                ),
                Err(e) => notice("error", &esc_html(&e)),
            },
            "update" => match crate::realtime::update_app(app, &p.str("id"), &p.str("name"), &lines(&p.str("origins")), p.has("client_events"), p.has("new_secret")) {
                Ok(a) if p.has("new_secret") => notice("success", &format!("Saved. New secret (copy it now): <code>{}</code>. The old one stops working at once.", esc_html(&a.secret))),
                Ok(_) => notice("success", "Saved."),
                Err(e) => notice("error", &esc_html(&e)),
            },
            "delete" => {
                crate::realtime::delete_app(app, &p.str("id"));
                notice("success", "App deleted. Its connections close the next time they reconnect.")
            }
            _ => String::new(),
        };
    }
    let nonce = s.nonce_field("rp-realtime");
    let st = crate::realtime::stats();
    let ws = app.home_url("/rp-ws").replacen("http", "ws", 1);
    let host = app.home_url("/").split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("").to_string();
    let https = app.home_url("/").starts_with("https://");
    let cards: String = crate::realtime::apps(app)
        .iter()
        .map(|a| {
            format!(
                r#"<form method="post" class="postbox" style="padding:12px 16px;max-width:900px">{nonce}<input type="hidden" name="id" value="{id}">
<div style="display:flex;justify-content:space-between;gap:8px;flex-wrap:wrap;align-items:center"><h2 style="margin:0">{name}</h2><span>App id <code>{id}</code> · key <code>{key}</code></span></div>
<p><label>Name<br><input type="text" name="name" class="regular-text" value="{name_attr}"></label></p>
<p><label>Allowed origins (one per line; empty allows any site)<br><textarea name="origins" rows="2" class="large-text code" placeholder="https://app.example.com">{origins}</textarea></label></p>
<p><label><input type="checkbox" name="client_events" value="1"{ce}> Allow client events (client-… on private and presence channels)</label> &nbsp; <label><input type="checkbox" name="new_secret" value="1"> Make a new secret</label></p>
<p><button class="button button-primary" name="do" value="update">Save</button> <button class="button button-link-delete" name="do" value="delete" onclick="return confirm('Delete this app? Clients using its key stop connecting.')">Delete</button></p>
<details><summary>Connect</summary><pre style="white-space:pre-wrap;background:var(--rp-surface-2);padding:10px;border-radius:6px">// Browser (pusher-js 8)
const pusher = new Pusher('{key}', {{
  wsHost: '{host_only}', wsPort: {port}, wssPort: {port}, forceTLS: {tls},
  wsPath: '/rp-ws', enabledTransports: ['ws', 'wss'], cluster: 'rp',
  // private-/presence- channels: your server signs them with the secret
  channelAuthorization: {{ endpoint: '/your-auth-endpoint' }},
}});
pusher.subscribe('orders').bind('created', d =&gt; console.log(d));

// Server (any Pusher library: host + path)
// pusher-php-server: new Pusher\Pusher('{key}', SECRET, '{id}', ['host' =&gt; '{host_only}', 'port' =&gt; {port}, 'scheme' =&gt; '{scheme}', 'path' =&gt; '/rp-ws'])
// HTTP: POST {base}/rp-ws/apps/{id}/events  (Pusher-signed)</pre></details></form>"#,
                id = esc_attr(&a.id),
                key = esc_html(&a.key),
                name = esc_html(&a.name),
                name_attr = esc_attr(&a.name),
                origins = esc_html(&a.origins.join("\n")),
                ce = if a.client_events { " checked" } else { "" },
                host_only = esc_html(host.split(':').next().unwrap_or("")),
                port = host.split(':').nth(1).unwrap_or(if https { "443" } else { "80" }),
                tls = https,
                scheme = if https { "https" } else { "http" },
                base = esc_html(app.home_url("").trim_end_matches('/')),
            )
        })
        .collect();
    let body = format!(
        r#"<div class="wrap"><h1>Realtime</h1><hr class="wp-header-end">{msg}
<p class="description" style="max-width:820px">Your own realtime server, built in: browsers and apps connect over WebSockets at <code>{ws}</code> and receive events the moment your server, a plugin or RustPress sends them. It speaks the Pusher Channels protocol, so <code>pusher-js</code>, Laravel Echo and Pusher server libraries work as they are. The admin already uses it for live notifications and badges.</p>
<p>Now: {conns} connection(s), {chans} channel(s).</p>
{setup}
{cards}
<form method="post" class="postbox" style="padding:12px 16px;max-width:900px">{nonce}<input type="hidden" name="do" value="create"><h2 style="margin-top:0">New app</h2>
<p><label>Name<br><input type="text" name="name" class="regular-text" placeholder="Mobile app" required></label></p>
<p><label>Allowed origins (one per line; empty allows any site)<br><textarea name="origins" rows="2" class="large-text code" placeholder="https://app.example.com"></textarea></label></p>
<p><label><input type="checkbox" name="client_events" value="1"> Allow client events</label></p>
<p><button class="button button-primary">Create app</button></p></form></div>"#,
        ws = esc_html(&ws),
        setup = setup_html(s),
        conns = st["connections"],
        chans = st["channels"],
    );
    page(s, "Realtime", "options-realtime.php", &body)
}

/// Is the socket reachable from this browser, and if not, what to add to the web server in
/// front: the detected one opened, the others one click away.
fn setup_html(s: &Screen) -> String {
    let app = s.app;
    let found = detect(s);
    let listen = app.cfg.listen.replace("0.0.0.0", "127.0.0.1").replace("[::]", "[::1]");
    let up = crate::app::served_at().unwrap_or(if listen.is_empty() { "127.0.0.1:8080".to_string() } else { listen });
    let host = app.home_url("/").split("://").nth(1).unwrap_or("example.com").split('/').next().unwrap_or("example.com").split(':').next().unwrap_or("example.com").to_string();
    let detected: String = if found.is_empty() {
        "We couldn't tell which web server is in front of RustPress.".into()
    } else {
        format!("Detected: {}", found.iter().map(|(_, l, why)| format!("<b>{}</b> <span style=\"color:var(--rp-text-muted)\">({})</span>", esc_html(l), esc_html(why))).collect::<Vec<_>>().join(", "))
    };
    let guides: String = guides(&up, &host)
        .iter()
        .map(|(k, l, html)| {
            format!(
                "<details data-k=\"{k}\"{} style=\"margin:6px 0\"><summary style=\"cursor:pointer;font-weight:600\">{}{}</summary><div style=\"padding:6px 0 0 14px\">{}</div></details>",
                if found.iter().any(|(x, _, _)| x == k) { " open" } else { "" },
                esc_html(l),
                if found.iter().any(|(x, _, _)| x == k) {
                    " <span class=\"chip\" style=\"background:var(--rp-success-tint);border:1px solid var(--rp-success-border);border-radius:999px;padding:0 8px;font-size:11px;font-weight:400\">detected</span>"
                } else {
                    ""
                },
                html.replace("<pre>", "<pre style=\"background:#1d2327;color:#e8e8e8;padding:10px;border-radius:6px;overflow:auto\">")
            )
        })
        .collect();
    format!(
        r#"<div class="postbox" style="padding:12px 16px;max-width:900px"><h2 style="margin-top:0">Connection check</h2>
<p id="rp-ws-check" role="status" style="font-weight:600">Testing a live connection from this browser…</p>
<p>{detected}</p>
<p class="description">If the check fails, add the setup for your web server below, reload it, and refresh this page. Until then the admin still works; it checks for updates every 20 seconds instead of instantly.</p>
{guides}</div>
<script>(function(){{var el=document.getElementById('rp-ws-check');var url=(window.rpAdmin&&rpAdmin.ws)||'';if(!url||!window.WebSocket){{el.textContent='✗ Live connections aren\'t available here (no WebSocket in this setup).';el.style.color='#b32d2e';return;}}
var done=false,ws;try{{ws=new WebSocket(url.replace(/^http/,'ws')+'?protocol=7&client=rp-check');}}catch(e){{el.textContent='✗ The browser could not open a WebSocket: '+e.message;el.style.color='#b32d2e';return;}}
var t=setTimeout(function(){{if(!done){{done=true;el.textContent='✗ No answer from the realtime server within 8 seconds. Your web server is probably not passing WebSocket upgrades for /rp-ws/: see the setup below.';el.style.color='#b32d2e';try{{ws.close();}}catch(_){{}}}}}},8000);
ws.onmessage=function(m){{if(done)return;try{{var f=JSON.parse(m.data);if(f.event==='pusher:connection_established'){{done=true;clearTimeout(t);el.textContent='✓ Working: this browser reached the realtime server at the address you are using now.';el.style.color='#00632b';ws.close();}}}}catch(_){{}}}};
ws.onerror=function(){{if(done)return;done=true;clearTimeout(t);el.textContent='✗ The connection was refused or closed. Your web server is probably not passing WebSocket upgrades for /rp-ws/: see the setup below.';el.style.color='#b32d2e';}};}})();</script>"#
    )
}
