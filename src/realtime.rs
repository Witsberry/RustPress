//! Realtime: a built-in WebSocket server that speaks the Pusher Channels protocol (version 7),
//! so `pusher-js`, Laravel Echo and Pusher server libraries work against your own site.
//!
//! * **Apps** (Settings › Realtime): each has a key (public, used by browsers), a secret (server
//!   side only) and optional allowed origins. The admin uses a built-in app, `rp-admin`, whose
//!   secret is derived from the site's secret key.
//! * **Connect**: `wss://site/rp-ws/app/<key>?protocol=7` (pusher-js: `wsPath: '/rp-ws'`).
//! * **Channels**: `public` names, `private-…` and `presence-…` (signed with the app secret by
//!   your auth endpoint; RustPress users can use `POST /rp-json/rp/v1/realtime/auth?app=<key>`).
//!   Client events (`client-…`) only on apps that allow them, and only on private/presence
//!   channels.
//! * **Publish**: `POST /rp-ws/apps/<app_id>/events` signed like Pusher's HTTP API
//!   (`auth_key`, `auth_timestamp`, `auth_version`, `body_md5`, `auth_signature`); from plugins
//!   with the `realtime_publish` host operation; from the core with `publish()`.
//!
//! One process holds the connections (`rp serve`); clients reconnect on their own after an
//! update or restart. Limits: 10 KB a message, 100 channels a connection, 200 connections per
//! address.

use crate::app::{App, AppRef};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::{broadcast, mpsc};

pub const ADMIN_KEY: &str = "rp-admin";
const MAX_MESSAGE: usize = 10 * 1024;
const MAX_CHANNELS: usize = 100;
const MAX_PER_IP: usize = 200;
const ACTIVITY_TIMEOUT: u64 = 120;
/// Channels across the whole server, and subscribe requests a connection may make per minute.
const MAX_CHANNELS_TOTAL: usize = 50_000;
const MAX_SUBSCRIBES_PER_MIN: u32 = 120;
/// Connections across the whole server, and channel subscriptions from one address (all its
/// connections together): one address can't take the whole server's channels.
const MAX_CONNECTIONS: usize = 20_000;
const MAX_SUBS_PER_IP: usize = 2_000;

/// A message on a channel, already encoded as the Pusher JSON frame. `except` is a socket that
/// sent it (client events don't echo back).
#[derive(Clone)]
struct Frame {
    text: Arc<str>,
    except: Option<Arc<str>>,
}

#[derive(Default)]
struct Hub {
    channels: HashMap<String, broadcast::Sender<Frame>>,
    /// presence channel → socket id → (user_id, user_info)
    presence: HashMap<String, HashMap<String, (String, Value)>>,
    per_ip: HashMap<IpAddr, usize>,
    /// Subscriptions held by each address's connections.
    subs_per_ip: HashMap<IpAddr, usize>,
    connections: usize,
}

/// An IPv6 address as its /64 (the block one visitor usually holds); IPv4 as it is.
fn address_group(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let s = v6.segments();
                IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
            }
        },
        v4 => v4,
    }
}

/// Count one subscription for this address (false: over its budget), or give `n` back.
fn take_sub(ip: IpAddr) -> bool {
    let mut h = HUB.lock().unwrap();
    let n = h.subs_per_ip.entry(ip).or_insert(0);
    if *n >= MAX_SUBS_PER_IP {
        return false;
    }
    *n += 1;
    true
}

fn give_subs(ip: IpAddr, count: usize) {
    if count == 0 {
        return;
    }
    let mut h = HUB.lock().unwrap();
    if let Some(n) = h.subs_per_ip.get_mut(&ip) {
        *n = n.saturating_sub(count);
        if *n == 0 {
            h.subs_per_ip.remove(&ip);
        }
    }
}

static HUB: LazyLock<Mutex<Hub>> = LazyLock::new(Default::default);
static NEXT: AtomicU64 = AtomicU64::new(1);
/// Set when the server stops or hands over to a new version: open sockets close (graceful
/// shutdown waits for every connection, and a socket never ends by itself).
static CLOSING: LazyLock<tokio::sync::watch::Sender<bool>> = LazyLock::new(|| tokio::sync::watch::channel(false).0);

/// Close every open socket with Pusher's "reconnect" code (4200): clients come back to the
/// new process once it listens.
pub fn close_all() {
    CLOSING.send_replace(true);
}

fn key_of(app_key: &str, channel: &str) -> String {
    format!("{app_key}\u{0}{channel}")
}

fn sender(k: &str) -> Option<broadcast::Sender<Frame>> {
    let mut h = HUB.lock().unwrap();
    if !h.channels.contains_key(k) && h.channels.len() >= MAX_CHANNELS_TOTAL {
        h.channels.retain(|_, tx| tx.receiver_count() > 0);
        if h.channels.len() >= MAX_CHANNELS_TOTAL {
            return None;
        }
    }
    Some(h.channels.entry(k.to_string()).or_insert_with(|| broadcast::channel(64).0).clone())
}

/// Drop one channel if nobody listens to it any more.
fn prune_one(k: &str) {
    let mut h = HUB.lock().unwrap();
    if h.channels.get(k).is_some_and(|tx| tx.receiver_count() == 0) {
        h.channels.remove(k);
    }
}

fn frame(event: &str, channel: Option<&str>, data: &Value) -> String {
    // Pusher sends `data` as a JSON-encoded string.
    let data = match data {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let mut f = json!({"event": event, "data": data});
    if let Some(c) = channel {
        f["channel"] = json!(c);
    }
    f.to_string()
}

/// Send an event to everyone subscribed to `channel` of the app with `app_key`. Returns how many
/// connections it reached (0 when nobody listens).
pub fn publish(app_key: &str, channel: &str, event: &str, data: &Value) -> usize {
    let k = key_of(app_key, channel);
    let tx = { HUB.lock().unwrap().channels.get(&k).cloned() };
    match tx {
        Some(tx) => tx.send(Frame { text: frame(event, Some(channel), data).into(), except: None }).unwrap_or(0),
        None => 0,
    }
}

/// Tell one signed-in user's open admin tabs about something (a notification, a badge count).
pub fn to_user(user: i64, event: &str, data: &Value) -> usize {
    publish(ADMIN_KEY, &format!("private-rp-user-{user}"), event, data)
}

pub fn valid_channel(c: &str) -> bool {
    !c.is_empty() && c.len() <= 164 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-=@,.;".contains(&b))
}

// ------------------------------------------------------------------ apps

#[derive(Clone)]
pub struct RtApp {
    pub id: String,
    pub name: String,
    pub key: String,
    pub secret: String,
    pub origins: Vec<String>,
    pub client_events: bool,
}

fn admin_app(app: &App) -> RtApp {
    RtApp { id: "admin".into(), name: "Admin".into(), key: ADMIN_KEY.into(), secret: crate::util::hmac_hex(&app.cfg.secret_key, "rp-realtime-admin"), origins: vec![], client_events: false }
}

pub fn apps(app: &App) -> Vec<RtApp> {
    serde_json::from_str::<Value>(&app.opt("rp_realtime_apps"))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|a| RtApp {
            id: a["id"].as_str().unwrap_or("").into(),
            name: a["name"].as_str().unwrap_or("").into(),
            key: a["key"].as_str().unwrap_or("").into(),
            secret: a["secret"].as_str().unwrap_or("").into(),
            origins: a["origins"].as_array().map(|o| o.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            client_events: a["client_events"].as_bool().unwrap_or(false),
        })
        .filter(|a| !a.key.is_empty() && !a.secret.is_empty())
        .collect()
}

fn save_apps(app: &App, list: &[RtApp]) {
    let v: Vec<Value> = list.iter().map(|a| json!({"id": a.id, "name": a.name, "key": a.key, "secret": a.secret, "origins": a.origins, "client_events": a.client_events})).collect();
    app.update_option("rp_realtime_apps", &Value::Array(v).to_string());
}

pub fn find_by_key(app: &App, key: &str) -> Option<RtApp> {
    if key == ADMIN_KEY {
        return Some(admin_app(app));
    }
    apps(app).into_iter().find(|a| a.key == key)
}

pub fn find_by_id(app: &App, id: &str) -> Option<RtApp> {
    apps(app).into_iter().find(|a| a.id == id)
}

/// A new app; returns it with its secret (shown once).
pub fn create_app(app: &App, name: &str, origins: &[String], client_events: bool) -> Result<RtApp, String> {
    let mut list = apps(app);
    if list.len() >= 20 {
        return Err("At most 20 realtime apps.".into());
    }
    let name: String = name.trim().chars().take(80).collect();
    let a = RtApp {
        id: loop {
            let id: String = crate::util::random_token(24).bytes().filter(|b| b.is_ascii_digit()).take(9).map(|b| b as char).collect();
            if id.len() >= 6 && !id.starts_with('0') && !list.iter().any(|x| x.id == id) {
                break id;
            }
        },
        name: if name.is_empty() { "App".into() } else { name },
        key: crate::util::random_token(20).to_ascii_lowercase(),
        secret: crate::util::random_token(32),
        origins: clean_origins(origins),
        client_events,
    };
    list.push(a.clone());
    save_apps(app, &list);
    Ok(a)
}

pub fn clean_origins(o: &[String]) -> Vec<String> {
    o.iter()
        .map(|x| x.trim().trim_end_matches('/').to_string())
        .filter(|x| x.split_once("://").is_some_and(|(scheme, host)| (scheme == "https" || scheme == "http") && !host.is_empty() && !host.contains('/')))
        .take(20)
        .collect()
}

pub fn update_app(app: &App, id: &str, name: &str, origins: &[String], client_events: bool, new_secret: bool) -> Result<RtApp, String> {
    let mut list = apps(app);
    let a = list.iter_mut().find(|a| a.id == id).ok_or("No such app.")?;
    if !name.trim().is_empty() {
        a.name = name.trim().chars().take(80).collect();
    }
    a.origins = clean_origins(origins);
    a.client_events = client_events;
    if new_secret {
        a.secret = crate::util::random_token(32);
    }
    let out = a.clone();
    save_apps(app, &list);
    Ok(out)
}

pub fn delete_app(app: &App, id: &str) {
    let list: Vec<RtApp> = apps(app).into_iter().filter(|a| a.id != id).collect();
    save_apps(app, &list);
}

// ------------------------------------------------------------------ signatures

pub fn sign(secret: &str, text: &str) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac key");
    m.update(text.as_bytes());
    m.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// The `auth` value a client sends to join a private or presence channel.
pub fn channel_auth(a: &RtApp, socket_id: &str, channel: &str, channel_data: Option<&str>) -> String {
    let text = match channel_data {
        Some(d) => format!("{socket_id}:{channel}:{d}"),
        None => format!("{socket_id}:{channel}"),
    };
    format!("{}:{}", a.key, sign(&a.secret, &text))
}

fn eq_ct(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Is a Pusher-style signed HTTP request genuine? `query` is the raw query string.
pub fn verify_http(a: &RtApp, method: &str, path: &str, query: &str, body: &[u8]) -> Result<(), String> {
    let mut params: Vec<(String, String)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (crate::util::url_decode(k), crate::util::url_decode(v))
        })
        .collect();
    let get = |k: &str| params.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let sig = get("auth_signature");
    if get("auth_key") != a.key || sig.is_empty() {
        return Err("Unknown auth_key or missing signature.".into());
    }
    let ts: i64 = get("auth_timestamp").parse().unwrap_or(0);
    if (chrono::Utc::now().timestamp() - ts).abs() > 600 {
        return Err("auth_timestamp is more than 10 minutes off.".into());
    }
    if !body.is_empty() {
        use md5::Digest;
        let md5: String = md5::Md5::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        if get("body_md5") != md5 {
            return Err("body_md5 doesn't match the body.".into());
        }
    }
    params.retain(|(k, _)| k != "auth_signature");
    params.sort();
    let q = params.iter().map(|(k, v)| format!("{}={}", k.to_ascii_lowercase(), v)).collect::<Vec<_>>().join("&");
    let want = sign(&a.secret, &format!("{method}\n{path}\n{q}"));
    if eq_ct(&want, &sig) {
        Ok(())
    } else {
        Err("Invalid signature.".into())
    }
}

/// Publish from the HTTP API body: `{name, data, channel | channels, socket_id}`.
pub fn publish_api(a: &RtApp, body: &Value) -> Result<Value, String> {
    let name = body["name"].as_str().unwrap_or("");
    if name.is_empty() || name.len() > 200 {
        return Err("Give the event a name.".into());
    }
    let data = body["data"].clone();
    let text = match &data {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    if text.len() > MAX_MESSAGE {
        return Err("The event's data is larger than 10 KB.".into());
    }
    let mut chans: Vec<String> = body["channels"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()).unwrap_or_default();
    if let Some(c) = body["channel"].as_str() {
        chans.push(c.to_string());
    }
    if chans.is_empty() || chans.len() > 100 || !chans.iter().all(|c| valid_channel(c)) {
        return Err("Give 1 to 100 valid channel names.".into());
    }
    let except: Option<Arc<str>> = body["socket_id"].as_str().map(|s| s.into());
    for c in &chans {
        let k = key_of(&a.key, c);
        let tx = { HUB.lock().unwrap().channels.get(&k).cloned() };
        if let Some(tx) = tx {
            let _ = tx.send(Frame { text: frame(name, Some(c), &Value::String(text.clone())).into(), except: except.clone() });
        }
    }
    Ok(json!({}))
}

// ------------------------------------------------------------------ connections

/// `GET /rp-ws/app/<key>`: upgrade to a WebSocket.
pub async fn upgrade(app: AppRef, key: String, origin: String, ip: IpAddr, ws: WebSocketUpgrade) -> axum::response::Response {
    use axum::response::IntoResponse;
    let check = {
        let app = app.clone();
        let key = key.clone();
        let origin = origin.clone();
        tokio::task::spawn_blocking(move || {
            let a = find_by_key(&app, &key).ok_or(4001u16)?;
            let site = origin_of(&app.home_url("/"));
            let ok = if a.key == ADMIN_KEY { origin.is_empty() || origin == site || origin == origin_of(&app.admin_url("")) } else { a.origins.is_empty() || a.origins.iter().any(|o| o == &origin) };
            if ok {
                Ok(a)
            } else {
                Err(4009)
            }
        })
        .await
        .unwrap_or(Err(4000))
    };
    let ip = address_group(ip);
    {
        let mut h = HUB.lock().unwrap();
        if h.connections >= MAX_CONNECTIONS {
            return (axum::http::StatusCode::SERVICE_UNAVAILABLE, "The realtime server is full").into_response();
        }
        let n = h.per_ip.entry(ip).or_insert(0);
        if *n >= MAX_PER_IP {
            return (axum::http::StatusCode::TOO_MANY_REQUESTS, "Too many connections").into_response();
        }
        *n += 1;
        h.connections += 1;
    }
    // Freed when the connection ends, and also when the upgrade never happens (the client went
    // away first): the closure holding it is then simply dropped.
    let slot = IpSlot(ip);
    ws.max_message_size(MAX_MESSAGE * 2).on_upgrade(move |socket| async move {
        let _slot = slot;
        match check {
            Ok(a) => run(app, a, socket, ip).await,
            Err(code) => {
                let mut socket = socket;
                let msg = if code == 4001 {
                    "App key not found"
                } else if code == 4009 {
                    "Origin not allowed"
                } else {
                    "Error"
                };
                let _ = socket.send(Message::Text(frame("pusher:error", None, &json!({"code": code, "message": msg})).into())).await;
                let _ = socket.send(Message::Close(None)).await;
            }
        }
    })
}

struct IpSlot(IpAddr);

impl Drop for IpSlot {
    fn drop(&mut self) {
        let mut h = HUB.lock().unwrap();
        h.connections = h.connections.saturating_sub(1);
        if let Some(n) = h.per_ip.get_mut(&self.0) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                h.per_ip.remove(&self.0);
            }
        }
    }
}

fn origin_of(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("http", url));
    format!("{scheme}://{}", rest.split('/').next().unwrap_or(""))
}

async fn run(app: AppRef, a: RtApp, mut socket: WebSocket, ip: IpAddr) {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let socket_id: Arc<str> = format!("{}.{}", 1_000_000 + (std::process::id() as u64 % 1_000_000), n).into();
    let _ = socket.send(Message::Text(frame("pusher:connection_established", None, &json!({"socket_id": &*socket_id, "activity_timeout": ACTIVITY_TIMEOUT})).into())).await;
    let (out_tx, mut out_rx) = mpsc::channel::<Arc<str>>(512);
    // channel → forwarding task
    let mut subs: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
    let mut presence_in: Vec<String> = Vec::new();
    let idle = std::time::Duration::from_secs(ACTIVITY_TIMEOUT + 30);
    let mut window = std::time::Instant::now();
    let mut subscribes: u32 = 0;
    let mut closing = CLOSING.subscribe();
    loop {
        if *closing.borrow_and_update() {
            let _ = socket.send(Message::Close(Some(axum::extract::ws::CloseFrame { code: 4200, reason: "Server restarting".into() }))).await;
            break;
        }
        tokio::select! {
            _ = closing.changed() => continue,
            m = tokio::time::timeout(idle, socket.recv()) => {
                let Ok(Some(Ok(m))) = m else { break };
                match m {
                    Message::Text(t) => {
                        if t.len() > MAX_MESSAGE {
                            let _ = socket.send(Message::Text(frame("pusher:error", None, &json!({"code": 4301, "message": "Message too large"})).into())).await;
                            continue;
                        }
                        let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                        let event = v["event"].as_str().unwrap_or("");
                        // `data` may arrive as an object or as a JSON string.
                        let data = match &v["data"] { Value::String(s) => serde_json::from_str(s).unwrap_or(Value::String(s.clone())), d => d.clone() };
                        match event {
                            "pusher:ping" => { let _ = socket.send(Message::Text(frame("pusher:pong", None, &json!({})).into())).await; }
                            "pusher:subscribe" => {
                                let channel = data["channel"].as_str().unwrap_or("").to_string();
                                if window.elapsed() > std::time::Duration::from_secs(60) {
                                    window = std::time::Instant::now();
                                    subscribes = 0;
                                }
                                subscribes += 1;
                                if subscribes > MAX_SUBSCRIBES_PER_MIN {
                                    let _ = socket.send(Message::Text(frame("pusher:error", None, &json!({"code": 4301, "message": "Too many subscriptions; slow down"})).into())).await;
                                    break;
                                }
                                let reply = subscribe(&app, &a, &socket_id, &channel, &data, &mut subs, &mut presence_in, &out_tx, ip).await;
                                let _ = socket.send(Message::Text(reply.into())).await;
                            }
                            "pusher:unsubscribe" => {
                                let channel = data["channel"].as_str().unwrap_or("").to_string();
                                if let Some(h) = subs.remove(&channel) { h.abort(); let _ = h.await; give_subs(ip, 1); }
                                leave_presence(&a, &channel, &socket_id, &mut presence_in);
                                prune_one(&key_of(&a.key, &channel));
                            }
                            e if e.starts_with("client-") => {
                                let channel = v["channel"].as_str().unwrap_or("").to_string();
                                let allowed = a.client_events && subs.contains_key(&channel) && (channel.starts_with("private-") || channel.starts_with("presence-"));
                                if !allowed {
                                    let _ = socket.send(Message::Text(frame("pusher:error", None, &json!({"code": 4301, "message": "Client events are not enabled for this app or channel"})).into())).await;
                                    continue;
                                }
                                if let Some(tx) = HUB.lock().unwrap().channels.get(&key_of(&a.key, &channel)).cloned() {
                                    let _ = tx.send(Frame { text: frame(e, Some(&channel), &v["data"]).into(), except: Some(socket_id.clone()) });
                                }
                            }
                            _ => {}
                        }
                    }
                    Message::Ping(p) => { let _ = socket.send(Message::Pong(p)).await; }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            Some(text) = out_rx.recv() => {
                if socket.send(Message::Text(text.to_string().into())).await.is_err() { break; }
            }
        }
    }
    give_subs(ip, subs.len());
    for (_, h) in subs {
        h.abort();
        let _ = h.await;
    }
    for c in presence_in.clone() {
        leave_presence(&a, &c, &socket_id, &mut presence_in);
    }
    prune();
}

#[allow(clippy::too_many_arguments)]
async fn subscribe(
    app: &AppRef,
    a: &RtApp,
    socket_id: &Arc<str>,
    channel: &str,
    data: &Value,
    subs: &mut HashMap<String, tokio::task::JoinHandle<()>>,
    presence_in: &mut Vec<String>,
    out: &mpsc::Sender<Arc<str>>,
    ip: IpAddr,
) -> String {
    let err = |code: u16, msg: &str| frame("pusher:subscription_error", Some(channel), &json!({"type": "AuthError", "error": msg, "status": code}));
    if !valid_channel(channel) {
        return err(400, "Invalid channel name");
    }
    if subs.contains_key(channel) {
        return frame("pusher_internal:subscription_succeeded", Some(channel), &json!({}));
    }
    if subs.len() >= MAX_CHANNELS {
        return err(429, "Too many channels on one connection");
    }
    let private = channel.starts_with("private-");
    let presence = channel.starts_with("presence-");
    // The admin key only carries each signed-in user's private channel: no public channels
    // there for anyone to fill.
    if a.key == ADMIN_KEY && !private {
        return err(403, "The admin key has private channels only");
    }
    let channel_data = data["channel_data"].as_str().map(String::from);
    if private || presence {
        let auth = data["auth"].as_str().unwrap_or("");
        let want = channel_auth(a, socket_id, channel, if presence { channel_data.as_deref() } else { None });
        if !eq_ct(&want, auth) {
            return err(401, "Invalid signature");
        }
    }
    // The admin's own channels: only the signed-in user's (the signature above came from the
    // admin auth endpoint, which checks that).
    let _ = app;
    if !take_sub(ip) {
        return err(429, "Too many channels from this address");
    }
    let Some(tx) = sender(&key_of(&a.key, channel)) else {
        give_subs(ip, 1);
        return err(503, "The realtime server is at its channel limit");
    };
    let mut rx = tx.subscribe();
    let out = out.clone();
    let me = socket_id.clone();
    let h = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(f) => {
                    if f.except.as_deref() == Some(&*me) {
                        continue;
                    }
                    if out.send(f.text).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
    subs.insert(channel.to_string(), h);
    if presence {
        let cd: Value = channel_data.as_deref().and_then(|d| serde_json::from_str(d).ok()).unwrap_or(json!({}));
        let uid = match &cd["user_id"] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => socket_id.to_string(),
        };
        let info = cd["user_info"].clone();
        let (first, members) = {
            let mut h = HUB.lock().unwrap();
            let m = h.presence.entry(key_of(&a.key, channel)).or_default();
            let first = !m.values().any(|(u, _)| *u == uid);
            m.insert(socket_id.to_string(), (uid.clone(), info.clone()));
            let mut hash = serde_json::Map::new();
            for (u, i) in m.values() {
                hash.insert(u.clone(), i.clone());
            }
            (first, hash)
        };
        presence_in.push(channel.to_string());
        if first {
            let _ = tx.send(Frame { text: frame("pusher_internal:member_added", Some(channel), &json!({"user_id": uid, "user_info": info})).into(), except: Some(socket_id.clone()) });
        }
        let ids: Vec<&String> = members.keys().collect();
        return frame("pusher_internal:subscription_succeeded", Some(channel), &json!({"presence": {"ids": ids, "hash": members, "count": members.len()}}));
    }
    frame("pusher_internal:subscription_succeeded", Some(channel), &json!({}))
}

fn leave_presence(a: &RtApp, channel: &str, socket_id: &str, presence_in: &mut Vec<String>) {
    if !presence_in.iter().any(|c| c == channel) {
        return;
    }
    presence_in.retain(|c| c != channel);
    let k = key_of(&a.key, channel);
    let gone = {
        let mut h = HUB.lock().unwrap();
        let Some(m) = h.presence.get_mut(&k) else { return };
        let uid = m.remove(socket_id).map(|(u, _)| u);
        let still = uid.as_ref().is_some_and(|u| m.values().any(|(x, _)| x == u));
        if m.is_empty() {
            h.presence.remove(&k);
        }
        uid.filter(|_| !still)
    };
    if let Some(uid) = gone {
        publish(&a.key, channel, "pusher_internal:member_removed", &json!({"user_id": uid}));
    }
}

/// Drop channels nobody listens to any more (keeps the map bounded).
fn prune() {
    let mut h = HUB.lock().unwrap();
    h.channels.retain(|_, tx| tx.receiver_count() > 0);
}

pub fn stats() -> Value {
    let h = HUB.lock().unwrap();
    json!({"channels": h.channels.len(), "connections": h.per_ip.values().sum::<usize>()})
}

/// Auth for RustPress users (`POST /rp-json/rp/v1/realtime/auth?app=<key>`): the admin app's
/// own user channel, or what the `realtime_authorize` filter allows on an app.
pub fn authorize(app: &App, key: &str, socket_id: &str, channel: &str) -> Result<Value, String> {
    let uid = crate::app::current_user_id();
    if uid <= 0 {
        return Err("Sign in first.".into());
    }
    let a = find_by_key(app, key).ok_or("Unknown app.")?;
    if !valid_channel(channel) || !(channel.starts_with("private-") || channel.starts_with("presence-")) {
        return Err("Only private- and presence- channels need authorizing.".into());
    }
    let sid_ok = socket_id.split_once('.').is_some_and(|(x, y)| !x.is_empty() && !y.is_empty() && x.bytes().chain(y.bytes()).all(|b| b.is_ascii_digit()));
    if !sid_ok {
        return Err("Invalid socket_id.".into());
    }
    let own = channel == format!("private-rp-user-{uid}");
    let allowed = if a.key == ADMIN_KEY {
        own || (channel == "private-rp-admins" && app.current_user_can("manage_options"))
    } else {
        // Plugins decide who may join their apps' channels.
        // Any plugin failing here refuses (even after another said yes).
        crate::hooks::apply_filters_strict(app, "realtime_authorize", json!(false), &[json!(a.id), json!(channel), json!(uid)]).is_ok_and(|v| v == json!(true))
    };
    if !allowed {
        return Err("Not allowed on that channel.".into());
    }
    if channel.starts_with("presence-") {
        let u = app.get_user(uid).unwrap_or_default();
        let cd = json!({"user_id": uid.to_string(), "user_info": {"name": if u.display_name.is_empty() { u.login.clone() } else { u.display_name.clone() }}}).to_string();
        return Ok(json!({"auth": channel_auth(&a, socket_id, channel, Some(&cd)), "channel_data": cd}));
    }
    Ok(json!({"auth": channel_auth(&a, socket_id, channel, None)}))
}

#[cfg(test)]
mod tests {
    /// IPv6 counts per /64; one address's subscriptions have a budget, given back when closed.
    #[test]
    fn addresses_group_and_budget_subscriptions() {
        let a: std::net::IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let b: std::net::IpAddr = "2001:db8:1:2:bbbb::9".parse().unwrap();
        assert_eq!(super::address_group(a), super::address_group(b));
        let m: std::net::IpAddr = "::ffff:203.0.113.5".parse().unwrap();
        assert_eq!(super::address_group(m), "203.0.113.5".parse::<std::net::IpAddr>().unwrap());
        let ip: std::net::IpAddr = "198.51.100.77".parse().unwrap();
        for _ in 0..super::MAX_SUBS_PER_IP {
            assert!(super::take_sub(ip));
        }
        assert!(!super::take_sub(ip));
        super::give_subs(ip, super::MAX_SUBS_PER_IP);
        assert!(super::take_sub(ip));
        super::give_subs(ip, 1);
    }

    use super::*;

    /// Pusher's documented example: key 278d425bdf160c739803, secret 7ad3773142a6692b25b8,
    /// socket 1234.1234, channel private-foobar.
    #[test]
    fn pusher_auth_vector() {
        let a = RtApp { id: "1".into(), name: String::new(), key: "278d425bdf160c739803".into(), secret: "7ad3773142a6692b25b8".into(), origins: vec![], client_events: false };
        assert_eq!(channel_auth(&a, "1234.1234", "private-foobar", None), "278d425bdf160c739803:58df8b0c36d6982b82c3ecf6b4662e34fe8c25bba48f5369f135bf843651c3a4");
    }

    #[test]
    fn channels_and_frames() {
        assert!(valid_channel("private-rp-user-1"));
        assert!(!valid_channel("bad channel"));
        let f: Value = serde_json::from_str(&frame("x", Some("c"), &json!({"a": 1}))).unwrap();
        assert_eq!(f["data"], "{\"a\":1}");
    }
}
