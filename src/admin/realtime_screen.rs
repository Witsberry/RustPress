//! Settings › Realtime: apps for the built-in WebSocket server (realtime.rs).

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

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
                Ok(a) => notice("success", &format!("App <b>{}</b> created. Copy the secret now: it isn't shown again.<br>App id <code>{}</code> · key <code>{}</code> · secret <code>{}</code>", esc_html(&a.name), esc_html(&a.id), esc_html(&a.key), esc_html(&a.secret))),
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
<details><summary>Connect</summary><pre style="white-space:pre-wrap;background:#f6f7f7;padding:10px;border-radius:6px">// Browser (pusher-js 8)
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
<p>Now: {conns} connection(s), {chans} channel(s). Behind a proxy, pass WebSocket upgrades through (HOSTING.md › Realtime).</p>
{cards}
<form method="post" class="postbox" style="padding:12px 16px;max-width:900px">{nonce}<input type="hidden" name="do" value="create"><h2 style="margin-top:0">New app</h2>
<p><label>Name<br><input type="text" name="name" class="regular-text" placeholder="Mobile app" required></label></p>
<p><label>Allowed origins (one per line; empty allows any site)<br><textarea name="origins" rows="2" class="large-text code" placeholder="https://app.example.com"></textarea></label></p>
<p><label><input type="checkbox" name="client_events" value="1"> Allow client events</label></p>
<p><button class="button button-primary">Create app</button></p></form></div>"#,
        ws = esc_html(&ws),
        conns = st["connections"],
        chans = st["channels"],
    );
    page(s, "Realtime", "options-realtime.php", &body)
}
