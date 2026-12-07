//! RustPress plugin SDK for Rust → WebAssembly.
//!
//! ```ignore
//! use wp_plugin::{plugin, Plugin, Request};
//!
//! struct Hello;
//! impl Plugin for Hello {
//!     fn register(&self, p: &mut wp_plugin::Registration) {
//!         p.filter("the_title", 10);
//!         p.shortcode("hello");
//!     }
//!     fn handle(&self, req: &Request) -> wp_plugin::Reply {
//!         match (req.kind.as_str(), req.hook.as_str()) {
//!             ("filter", "the_title") => wp_plugin::Reply::result(format!("✦ {}", req.arg_str(0))),
//!             ("shortcode", "hello") => wp_plugin::Reply::result("<b>Hello from Rust</b>"),
//!             _ => wp_plugin::Reply::none(),
//!         }
//!     }
//! }
//! plugin!(Hello);
//! ```
//!
//! Build with `cargo build --release --target wasm32-unknown-unknown` and copy the `.wasm`
//! into the plugin folder next to a `plugin.json` with `"runtime": "wasm"`.
//!
//! Everything the JavaScript and PHP SDKs register is on [`Registration`] (block types, meta
//! boxes, assets, admin and settings pages, public pages, AI tools, dashboard widgets, rewrite
//! rules…); calls come to [`Plugin::handle`] by `kind` (`filter`, `action`, `shortcode`, `block`,
//! `rest`, `page`, `admin_page`, `ai_tool`, `meta_box`, `dashboard_widget`, `activate`…), and
//! [`host`] reaches every host operation, with typed helpers for the common ones.

use serde::{Deserialize, Serialize};
pub use serde_json::{self, json, Value};

#[derive(Debug, Deserialize, Default)]
pub struct Request {
    pub kind: String,
    #[serde(default)]
    pub hook: String,
    #[serde(default)]
    pub args: Vec<Value>,
    #[serde(default)]
    pub context: Value,
    /// The priority of the handler being called, when the plugin registered the hook at several
    /// priorities (the core calls once per priority); None for other calls.
    #[serde(default)]
    pub priority: Option<i32>,
}

impl Request {
    pub fn arg(&self, i: usize) -> &Value {
        self.args.get(i).unwrap_or(&Value::Null)
    }
    pub fn arg_str(&self, i: usize) -> String {
        match self.arg(i) {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        }
    }
    /// The visitor's request id (for nonces, cookies and redirects); empty outside a request.
    pub fn request_id(&self) -> String {
        self.context["request"]["id"].as_str().unwrap_or("").to_string()
    }
    /// The signed-in user's id (0 for visitors).
    pub fn user_id(&self) -> i64 {
        self.context["user"]["id"].as_i64().unwrap_or(0)
    }
    /// A query variable of this request (rewrite rules, `?name=`).
    pub fn query_var(&self, name: &str) -> Option<String> {
        self.context["query"]["vars"][name].as_str().map(String::from)
    }
    /// Shortcode attribute (`args[0]` is the attribute map).
    pub fn attr(&self, name: &str) -> Option<String> {
        self.arg(0).get(name).and_then(|v| v.as_str()).map(String::from)
    }
}

#[derive(Debug, Serialize, Default)]
pub struct Reply {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Reply {
    pub fn result(v: impl Into<Value>) -> Reply {
        Reply { result: Some(v.into()), ..Default::default() }
    }
    pub fn output(html: impl Into<String>) -> Reply {
        Reply { output: Some(html.into()), ..Default::default() }
    }
    pub fn error(msg: impl Into<String>) -> Reply {
        Reply { error: Some(msg.into()), ..Default::default() }
    }
    /// Leave the value unchanged.
    pub fn none() -> Reply {
        Reply::default()
    }
    /// A REST response.
    pub fn rest(status: u16, data: Value) -> Reply {
        Reply::result(json!({"status": status, "data": data}))
    }
}

/// What the plugin registers (the answer to `describe`).
#[derive(Default, Serialize)]
pub struct Registration {
    filters: Vec<Value>,
    actions: Vec<Value>,
    shortcodes: Vec<String>,
    blocks: Vec<String>,
    block_types: Vec<Value>,
    routes: Vec<Value>,
    post_types: Vec<Value>,
    post_statuses: Vec<Value>,
    page_templates: Vec<Value>,
    taxonomies: Vec<Value>,
    admin_pages: Vec<Value>,
    pages: Vec<Value>,
    ai_tools: Vec<Value>,
    meta_boxes: Vec<Value>,
    meta: Vec<Value>,
    assets: Vec<Value>,
    dashboard_widgets: Vec<Value>,
    rewrite_rules: Vec<Value>,
    link_rewrites: Vec<Value>,
    query_vars: Vec<String>,
    endpoints: Vec<Value>,
    csrf_except_ajax: Vec<String>,
}

/// Places for [`Registration::endpoint`], as WordPress's EP_* masks.
pub const EP_NONE: u32 = 0;
pub const EP_PERMALINK: u32 = 1;
pub const EP_ATTACHMENT: u32 = 2;
pub const EP_DATE: u32 = 4;
pub const EP_YEAR: u32 = 8;
pub const EP_MONTH: u32 = 16;
pub const EP_DAY: u32 = 32;
pub const EP_ROOT: u32 = 64;
pub const EP_COMMENTS: u32 = 128;
pub const EP_SEARCH: u32 = 256;
pub const EP_CATEGORIES: u32 = 512;
pub const EP_TAGS: u32 = 1024;
pub const EP_AUTHORS: u32 = 2048;
pub const EP_PAGES: u32 = 4096;
pub const EP_ALL_ARCHIVES: u32 = 3644;
pub const EP_ALL: u32 = 8191;

impl Registration {
    pub fn filter(&mut self, hook: &str, priority: i32) -> &mut Self {
        self.filters.push(json!({"hook": hook, "priority": priority, "accepted_args": 99}));
        self
    }
    pub fn action(&mut self, hook: &str, priority: i32) -> &mut Self {
        self.actions.push(json!({"hook": hook, "priority": priority, "accepted_args": 99}));
        self
    }
    pub fn shortcode(&mut self, tag: &str) -> &mut Self {
        self.shortcodes.push(tag.into());
        self
    }
    pub fn block(&mut self, name: &str) -> &mut Self {
        self.blocks.push(name.into());
        self
    }
    /// A block offered in the editor with a settings form and live preview, e.g.
    /// `json!({"name": "shop/card", "title": "Card", "attributes": {"title": {"type": "string"}}})`;
    /// it is rendered by the plugin's `block` call like any block.
    pub fn block_type(&mut self, definition: Value) -> &mut Self {
        self.block_types.push(definition);
        self
    }
    pub fn route(&mut self, namespace: &str, route: &str, methods: &[&str]) -> &mut Self {
        self.routes.push(json!({"namespace": namespace, "route": route, "methods": methods}));
        self
    }
    pub fn post_type(&mut self, definition: Value) -> &mut Self {
        self.post_types.push(definition);
        self
    }
    /// A status for your types (never public): `json!({"name": "wc-processing", "label": "Processing", "post_types": ["shop_order"]})`.
    pub fn post_status(&mut self, definition: Value) -> &mut Self {
        self.post_statuses.push(definition);
        self
    }
    /// A template in the editor's Template list: `json!({"file": "landing.html", "label": "Landing page", "post_types": ["page"]})`.
    pub fn page_template(&mut self, definition: Value) -> &mut Self {
        self.page_templates.push(definition);
        self
    }
    pub fn taxonomy(&mut self, definition: Value) -> &mut Self {
        self.taxonomies.push(definition);
        self
    }
    pub fn admin_page(&mut self, slug: &str, title: &str) -> &mut Self {
        self.admin_pages.push(json!({"slug": slug, "title": title}));
        self
    }
    /// An admin page with every option: `json!({"slug", "title", "menu_title", "capability",
    /// "parent": "options-general.php" | "edit.php?post_type=product" | "<slug>" | "none",
    /// "top_level": true, "icon", "position", "fullscreen": true, "submenu_title"})`.
    pub fn admin_page_with(&mut self, definition: Value) -> &mut Self {
        self.admin_pages.push(definition);
        self
    }
    /// A settings screen the core draws, checks and saves: `sections` =
    /// `[{"id", "title", "fields": [{"key": "<plugin>_x", "label", "type"…}]}]`.
    pub fn settings_page(&mut self, slug: &str, title: &str, parent: &str, sections: Value) -> &mut Self {
        self.admin_pages.push(json!({"slug": slug, "title": title, "parent": parent, "capability": "manage_options", "sections": sections}));
        self
    }
    /// A public address at the site root (`/feed.json`, `/webhooks/stripe`); `csrf: false` accepts
    /// posts from other sites carrying the visitor's cookies.
    pub fn page(&mut self, path: &str, methods: &[&str], csrf: bool) -> &mut Self {
        self.pages.push(json!({"path": path, "methods": methods, "csrf": csrf}));
        self
    }
    /// A tool for the site's AI agents: `json!({"name", "description", "input_schema", "risk": "read"|"draft"|"ask", "ability"})`.
    pub fn ai_tool(&mut self, definition: Value) -> &mut Self {
        self.ai_tools.push(definition);
        self
    }
    /// A box of fields on the editor (or user profiles / term screens with `"object"`).
    pub fn meta_box(&mut self, definition: Value) -> &mut Self {
        self.meta_boxes.push(definition);
        self
    }
    /// Typed post meta (and whether the REST API shows it).
    pub fn meta(&mut self, definition: Value) -> &mut Self {
        self.meta.push(definition);
        self
    }
    /// A script or style: `json!({"handle", "src": "assets/app.js", "type": "script"|"style", "where": ["front"|"admin"|"login"|"editor"], "deps", "strategy": "defer"})`.
    pub fn asset(&mut self, definition: Value) -> &mut Self {
        self.assets.push(definition);
        self
    }
    pub fn dashboard_widget(&mut self, id: &str, title: &str, capability: &str) -> &mut Self {
        self.dashboard_widgets.push(json!({"id": id, "title": title, "capability": capability}));
        self
    }
    /// A dashboard widget with a position: `context` "normal" (left column) or "side", `priority`
    /// "high", "core", "default" or "low". Users can still hide or move it.
    pub fn dashboard_widget_at(&mut self, id: &str, title: &str, capability: &str, context: &str, priority: &str) -> &mut Self {
        self.dashboard_widgets.push(json!({"id": id, "title": title, "capability": capability, "context": context, "priority": priority}));
        self
    }
    /// `rewrite_rule("^events/([0-9]{4})/?$", "index.php?post_type=event&event_year=$matches[1]", true)`.
    pub fn rewrite_rule(&mut self, regex: &str, query: &str, top: bool) -> &mut Self {
        self.rewrite_rules.push(json!({"regex": regex, "query": query, "after": if top { "top" } else { "bottom" }}));
        self
    }
    /// `link_rewrite("/rpshop_attribute/brand/", "/brand/")`: links and addresses move without a
    /// filter call per link (the core rewrites links, answers the new addresses, redirects the old).
    pub fn link_rewrite(&mut self, from: &str, to: &str) -> &mut Self {
        self.link_rewrites.push(json!({"from": from, "to": to}));
        self
    }
    pub fn query_var(&mut self, name: &str) -> &mut Self {
        self.query_vars.push(name.into());
        self
    }
    /// `/my-account/orders/` and `/my-account/orders/5/`: `endpoint("orders", EP_ROOT | EP_PAGES)`;
    /// the query var "orders" is "" on the tab, "5" with a value, and missing elsewhere.
    pub fn endpoint(&mut self, name: &str, places: u32) -> &mut Self {
        self.endpoints.push(json!({"name": name, "query_var": name, "places": places}));
        self
    }
    pub fn csrf_except_ajax(&mut self, action: &str) -> &mut Self {
        self.csrf_except_ajax.push(action.into());
        self
    }
}

pub trait Plugin {
    fn register(&self, r: &mut Registration);
    fn handle(&self, req: &Request) -> Reply;
}

// ------------------------------------------------------------------ host calls

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "wp")]
extern "C" {
    fn host_call(ptr: i32, len: i32) -> i64;
    fn log(ptr: i32, len: i32);
}

/// Run a host operation: get_option, update_option, delete_option, rest, apply_filters, do_action, log.
pub fn host(op: Value) -> Value {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        let s = op.to_string();
        let packed = host_call(s.as_ptr() as i32, s.len() as i32);
        let (ptr, len) = ((packed >> 32) as usize, (packed & 0xffff_ffff) as usize);
        let bytes = std::slice::from_raw_parts(ptr as *const u8, len);
        return serde_json::from_slice(bytes).unwrap_or(Value::Null);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = op;
        Value::Null
    }
}

/// Fire a hook for every other package (other plugins, the core): your plugin's public extension
/// points, prefixed with your slug. Your own handling of it happens in your code, as usual.
/// `do_action("myshop_order_paid", vec![json!(order_id)])` returns what listeners printed.
pub fn do_action(hook: &str, args: Vec<Value>) -> String {
    host(json!({"op": "do_action", "hook": hook, "args": args}))["output"].as_str().unwrap_or("").to_string()
}

/// Filter a value through every other package's callbacks:
/// `let total = apply_filters("myshop_cart_total", json!(subtotal), vec![cart]);`
pub fn apply_filters(hook: &str, value: Value, args: Vec<Value>) -> Value {
    let r = host(json!({"op": "apply_filters", "hook": hook, "value": value.clone(), "args": args}));
    match r.get("value") {
        Some(v) if !v.is_null() => v.clone(),
        _ => value,
    }
}

/// Run `hook` later in a background worker, with retries (return an error from it to fail it;
/// it runs again after a growing pause). `opts`: `{"delay", "attempts", "backoff": [secs…],
/// "timeout", "unique", "queue"}`. Returns the job id.
pub fn queue_push(hook: &str, args: Vec<Value>, opts: Value) -> Result<i64, String> {
    let mut op = json!({"op": "queue_push", "hook": hook, "args": args});
    if let (Some(o), Some(extra)) = (op.as_object_mut(), opts.as_object()) {
        for (k, v) in extra {
            if !matches!(k.as_str(), "op" | "hook" | "args") {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    let r = host(op);
    match r["id"].as_i64() {
        Some(id) => Ok(id),
        None => Err(r["error"].as_str().unwrap_or("the job wasn't queued").to_string()),
    }
}

/// Cancel a waiting job by id (or 0 and a unique key); returns how many.
pub fn queue_cancel(id: i64, unique: &str) -> u64 {
    host(json!({"op": "queue_cancel", "id": id, "unique": unique}))["cancelled"].as_u64().unwrap_or(0)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (for bytes in host calls and `body_base64` replies).
pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut buf, mut bits) = (0u32, 0);
    for b in s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=') {
        buf = buf << 6 | B64.iter().position(|x| *x == b)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

/// Keep a private file (rp-content/plugin-files/<slug>/, never served directly). Hand it to a
/// visitor from a page or route after your own checks: reply with
/// `json!({"file": "invoices/42.pdf", "download_name": "Invoice 42.pdf"})` (`"inline": true` shows it).
pub fn file_put(path: &str, data: &[u8]) -> Result<u64, String> {
    let r = host(json!({"op": "file_put", "path": path, "data_base64": base64_encode(data)}));
    match r["size"].as_u64() {
        Some(n) => Ok(n),
        None => Err(r["error"].as_str().unwrap_or("the file wasn't saved").to_string()),
    }
}

/// Your `templates/<name>` as HTML (shortcodes, block renders, routes): the theme overrides it
/// with `templates/plugins/<your-slug>/<name>`. The template sees `context` plus site, theme_url (.html only). Lists: one call, loop in the template.
pub fn render_template(name: &str, context: Value) -> Result<String, String> {
    let r = host(json!({"op": "render_template", "name": name, "context": context}));
    match r["html"].as_str() {
        Some(h) => Ok(h.to_string()),
        None => Err(r["error"].as_str().unwrap_or("the template could not be rendered").to_string()),
    }
}

/// A private file's bytes (up to 10 MB).
pub fn file_get(path: &str) -> Result<Vec<u8>, String> {
    let r = host(json!({"op": "file_get", "path": path, "base64": true}));
    match r["data_base64"].as_str() {
        Some(b) => base64_decode(b).ok_or_else(|| "bad data".to_string()),
        None => Err(r["error"].as_str().unwrap_or("no such file").to_string()),
    }
}

pub fn file_delete(path: &str) -> bool {
    host(json!({"op": "file_delete", "path": path}))["deleted"].as_bool().unwrap_or(false)
}

/// Realtime: send an event to browsers on one of the plugin's own channels (`<slug>-…`,
/// `private-<slug>-…`, `presence-<slug>-…`) of a realtime app (Settings › Realtime; "" = the first).
pub fn realtime_publish(channel: &str, event: &str, data: Value, app_id: &str) -> Result<(), String> {
    let r = host(json!({"op": "realtime_publish", "app": app_id, "channel": channel, "event": event, "data": data}));
    match r["error"].as_str() {
        Some(e) => Err(e.to_string()),
        None => Ok(()),
    }
}

/// A notification in the admin bell for administrators; `group` replaces an earlier one.
pub fn notify_admins(title: &str, body: &str, url: &str, group: Option<&str>) -> bool {
    let mut op = json!({"op": "notify", "title": title, "body": body, "url": url});
    if let Some(g) = group {
        op["group"] = json!(g);
    }
    host(op)["error"].is_null()
}

pub fn file_exists(path: &str) -> bool {
    host(json!({"op": "file_exists", "path": path}))["value"].as_bool().unwrap_or(false)
}

/// `[{path, size, modified}]` under `prefix`.
pub fn file_list(prefix: &str) -> Vec<Value> {
    host(json!({"op": "file_list", "prefix": prefix}))["files"].as_array().cloned().unwrap_or_default()
}

/// For optional integrations: is another plugin running? (Check, never assume; `requires` in
/// plugin.json is for hard needs.) Reads the request's context.
pub fn is_plugin_active(req: &Request, slug: &str) -> bool {
    let slug = slug.to_ascii_lowercase();
    req.context["active_plugins"].as_array().is_some_and(|a| a.iter().any(|s| s.as_str() == Some(slug.as_str())))
}

/// The installed version of another plugin, if it is installed.
pub fn plugin_version(slug: &str) -> Option<String> {
    let r = host(json!({"op": "plugin_active", "slug": slug}));
    (r["installed"] == true).then(|| r["version"].as_str().unwrap_or("").to_string())
}

pub fn get_option(name: &str) -> Option<String> {
    host(json!({"op": "get_option", "name": name}))["value"].as_str().map(String::from)
}

pub fn update_option(name: &str, value: impl Into<Value>) -> bool {
    host(json!({"op": "update_option", "name": name, "value": value.into()}))["ok"] == true
}

pub fn delete_option(name: &str) -> bool {
    host(json!({"op": "delete_option", "name": name}))["ok"] == true
}

/// Post, user, term or comment meta: `kind` is "post", "user", "term" or "comment".
pub fn get_meta(kind: &str, id: i64, key: &str) -> Value {
    host(json!({"op": format!("get_{kind}_meta"), format!("{kind}_id"): id, "key": key}))["value"].clone()
}

pub fn update_meta(kind: &str, id: i64, key: &str, value: impl Into<Value>) -> Value {
    host(json!({"op": format!("update_{kind}_meta"), format!("{kind}_id"): id, "key": key, "value": value.into()}))
}

pub fn delete_meta(kind: &str, id: i64, key: &str) -> Value {
    host(json!({"op": format!("delete_{kind}_meta"), format!("{kind}_id"): id, "key": key}))
}

/// Every value of a key (a key can hold several, as in WordPress).
pub fn get_meta_all(kind: &str, id: i64, key: &str) -> Vec<Value> {
    host(json!({"op": format!("get_{kind}_meta"), format!("{kind}_id"): id, "key": key, "all": true}))["value"].as_array().cloned().unwrap_or_default()
}

/// add_post_meta: another value for the key; `unique`: only when the key has none (false if it
/// has, so "process this order once" checks work).
pub fn add_meta(kind: &str, id: i64, key: &str, value: impl Into<Value>, unique: bool) -> bool {
    host(json!({"op": format!("add_{kind}_meta"), format!("{kind}_id"): id, "key": key, "value": value.into(), "unique": unique}))["ok"] == true
}

/// Changes only the rows holding `prev` (update_post_meta's $prev_value).
pub fn update_meta_where(kind: &str, id: i64, key: &str, value: impl Into<Value>, prev: impl Into<Value>) -> Value {
    host(json!({"op": format!("update_{kind}_meta"), format!("{kind}_id"): id, "key": key, "value": value.into(), "prev": prev.into()}))
}

/// Deletes only the rows holding `value` (delete_post_meta's $meta_value).
pub fn delete_meta_value(kind: &str, id: i64, key: &str, value: impl Into<Value>) -> Value {
    host(json!({"op": format!("delete_{kind}_meta"), format!("{kind}_id"): id, "key": key, "value": value.into()}))
}

/// WP_Query: `query_posts(json!({"post_type": "product", "meta_query": [...], "posts_per_page": 12}), &["shop_price"])`
/// → `{"posts": [...], "found_posts", "max_num_pages"}`.
pub fn query_posts(args: Value, meta_keys: &[&str]) -> Value {
    host(json!({"op": "query_posts", "args": args, "meta_keys": meta_keys}))
}

/// A sign-out link for this visitor, then on to `redirect_to` on this site (wp_logout_url).
pub fn logout_url(req: &Request, redirect_to: &str) -> Result<String, String> {
    let r = host(json!({"op": "logout_url", "request": req.request_id(), "redirect_to": redirect_to}));
    match r["url"].as_str() {
        Some(url) => Ok(url.to_string()),
        None => Err(r["error"].as_str().unwrap_or("no sign-out link").to_string()),
    }
}

/// Sign the visitor out ("users" permission), in your own form handler after your nonce check.
pub fn logout_user(req: &Request) -> Result<(), String> {
    let r = host(json!({"op": "logout_user", "request": req.request_id()}));
    if r["ok"] == true {
        return Ok(());
    }
    Err(r["error"].as_str().unwrap_or("the visitor wasn't signed out").to_string())
}

/// A nonce for this plugin's form or AJAX call (namespaced to the plugin).
pub fn create_nonce(req: &Request, action: &str) -> String {
    host(json!({"op": "nonce_create", "request": req.request_id(), "action": action}))["nonce"].as_str().unwrap_or("").to_string()
}

pub fn verify_nonce(req: &Request, nonce: &str, action: &str) -> bool {
    host(json!({"op": "nonce_verify", "request": req.request_id(), "action": action, "nonce": nonce}))["valid"] == true
}

/// Send the visitor elsewhere when this request ends (`safe`: only this site).
pub fn redirect(req: &Request, url: &str, status: u16, safe: bool) -> bool {
    host(json!({"op": "redirect", "request": req.request_id(), "url": url, "status": status, "safe": safe}))["ok"] == true
}

/// A cookie for this visitor, stored as `rp_<plugin>__<name>` (max_age seconds; 0 session, -1 delete).
pub fn set_cookie(req: &Request, name: &str, value: &str, max_age: i64) -> Value {
    host(json!({"op": "set_cookie", "request": req.request_id(), "name": name, "value": value, "max_age": max_age}))
}

pub fn current_user_can(req: &Request, cap: &str, object_id: i64) -> bool {
    host(json!({"op": "user_can", "user_id": req.user_id(), "cap": cap, "object_id": object_id}))["value"] == true
}

/// Call another website (needs the network permission): → `{"status", "headers", "body", "json"}`.
pub fn http(method: &str, url: &str, headers: Value, body: Value) -> Value {
    host(json!({"op": "http", "method": method, "url": url, "headers": headers, "body": body, "timeout": 15}))
}

/// What [`http_binary`] sends.
pub enum HttpBody<'a> {
    None,
    Bytes(&'a [u8]),
    /// A file from the uploads folder ("2026/12/photo.jpg"), streamed from disk by the core (the
    /// "uploads" permission; up to 120 s): storage plugins (S3, R2) send originals this way.
    Upload(&'a str),
}

/// An HTTP call with binary data both ways: → (status, headers, body bytes).
pub fn http_binary(method: &str, url: &str, headers: Value, body: HttpBody, timeout: u64) -> Result<(u16, Value, Vec<u8>), String> {
    let mut op = json!({"op": "http", "method": method, "url": url, "headers": headers, "timeout": timeout, "response_base64": true});
    match body {
        HttpBody::None => {}
        HttpBody::Bytes(b) => op["body_base64"] = json!(base64_encode(b)),
        HttpBody::Upload(f) => op["body_upload"] = json!(f),
    }
    let r = host(op);
    if let Some(e) = r["error"].as_str() {
        return Err(e.to_string());
    }
    let body = base64_decode(r["body_base64"].as_str().unwrap_or("")).ok_or("bad answer")?;
    Ok((r["status"].as_u64().unwrap_or(0) as u16, r["headers"].clone(), body))
}

// ------------------------------------------------------------------ uploads (storage plugins)

/// An uploaded file's bytes (the "uploads" permission), by the relative path add_attachment lists;
/// up to 10 MB (send larger ones with [`http_binary`] and [`HttpBody::Upload`]).
pub fn upload_get(file: &str) -> Result<Vec<u8>, String> {
    let r = host(json!({"op": "upload_get", "file": file}));
    if let Some(e) = r["error"].as_str() {
        return Err(e.to_string());
    }
    base64_decode(r["data_base64"].as_str().unwrap_or("")).ok_or_else(|| "bad answer".to_string())
}

/// `{size, mime, modified}` of an uploaded file, or None (missing, or no "uploads" permission).
pub fn upload_info(file: &str) -> Option<Value> {
    let r = host(json!({"op": "upload_info", "file": file}));
    r["error"].is_null().then_some(r)
}

/// A media library image (JPEG/PNG) saved as WebP ("content:write"): links in posts and post
/// meta follow, the old files are deleted unless `keep_original`. `quality` 1-100 (None: the
/// owner's Settings › Media). → `{converted, file, url, saved, posts_updated}` or `{converted: false, reason}`.
pub fn convert_image(id: i64, quality: Option<f32>, keep_original: Option<bool>) -> Result<Value, String> {
    let mut op = json!({"op": "image_convert", "id": id, "format": "webp"});
    if let Some(q) = quality {
        op["quality"] = json!(q);
    }
    if let Some(k) = keep_original {
        op["keep_original"] = json!(k);
    }
    let r = host(op);
    match r["error"].as_str() {
        Some(e) => Err(e.to_string()),
        None => Ok(r),
    }
}

// ------------------------------------------------------------------ crypto (WebAssembly has none)

/// Random bytes from the server's secure generator (at most 65536).
pub fn random_bytes(n: usize) -> Vec<u8> {
    let hex = host(json!({"op": "random_bytes", "n": n}));
    let s = hex.as_str().unwrap_or("");
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect()
}

/// SHA-256 or SHA-512 (`alg`) of bytes, as hex.
pub fn hash(alg: &str, data: &[u8]) -> Result<String, String> {
    value(host(json!({"op": "hash", "alg": alg, "data_base64": base64_encode(data)})))
}

/// The hash of an uploaded file, as hex (an S3 payload hash; the "uploads" permission).
pub fn hash_upload(alg: &str, file: &str) -> Result<String, String> {
    value(host(json!({"op": "hash", "alg": alg, "upload": file})))
}

/// HMAC-SHA256 or HMAC-SHA512 (`alg`) of bytes with a key, as hex (webhook signatures).
pub fn hmac(alg: &str, key: &[u8], data: &[u8]) -> Result<String, String> {
    value(host(json!({"op": "hmac", "alg": alg, "key": base64_encode(key), "key_encoding": "base64", "data_base64": base64_encode(data)})))
}

/// Compare two secrets in constant time.
pub fn safe_equal(a: &str, b: &str) -> bool {
    host(json!({"op": "equal", "a": a, "b": b}))["value"] == true
}

fn value(r: Value) -> Result<String, String> {
    match (r["value"].as_str(), r["error"].as_str()) {
        (Some(v), _) => Ok(v.to_string()),
        (_, Some(e)) => Err(e.to_string()),
        _ => Err("no answer".into()),
    }
}

// ------------------------------------------------------------------ scheduled events (wp-cron)

/// Run the action `hook` every `recurrence` (hourly, twicedaily, daily, weekly) from `timestamp`.
pub fn schedule_event(timestamp: i64, recurrence: &str, hook: &str, args: Vec<Value>) -> bool {
    host(json!({"op": "cron_schedule", "timestamp": timestamp, "recurrence": recurrence, "hook": hook, "args": args}))["ok"] == true
}

/// Run the action `hook` once at `timestamp`.
pub fn schedule_single_event(timestamp: i64, hook: &str, args: Vec<Value>) -> bool {
    host(json!({"op": "cron_schedule", "timestamp": timestamp, "hook": hook, "args": args}))["ok"] == true
}

/// When `hook` (with these args) runs next, if scheduled.
pub fn next_scheduled(hook: &str, args: Vec<Value>) -> Option<i64> {
    host(json!({"op": "cron_next", "hook": hook, "args": args}))["value"].as_i64()
}

/// Remove one scheduled run.
pub fn unschedule_event(timestamp: i64, hook: &str, args: Vec<Value>) -> bool {
    host(json!({"op": "cron_unschedule", "timestamp": timestamp, "hook": hook, "args": args}))["ok"] == true
}

/// Remove every run of `hook` (with these args, or all with None): → how many.
pub fn clear_scheduled_hook(hook: &str, args: Option<Vec<Value>>) -> u64 {
    host(json!({"op": "cron_clear", "hook": hook, "args": args}))["value"].as_u64().unwrap_or(0)
}

/// The recurrences [`schedule_event`] accepts: `{name: {interval, display}}`.
pub fn get_schedules() -> Value {
    host(json!({"op": "cron_schedules"}))["value"].clone()
}

// ------------------------------------------------------------------ roles and capabilities

pub fn add_role(role: &str, name: &str, capabilities: &[&str]) -> Value {
    host(json!({"op": "add_role", "role": role, "name": name, "capabilities": capabilities}))
}

pub fn remove_role(role: &str) -> Value {
    host(json!({"op": "remove_role", "role": role}))
}

pub fn add_cap(role: &str, cap: &str) -> Value {
    host(json!({"op": "add_cap", "role": role, "cap": cap}))
}

pub fn remove_cap(role: &str, cap: &str) -> Value {
    host(json!({"op": "remove_cap", "role": role, "cap": cap}))
}

pub fn get_role(role: &str) -> Option<Value> {
    let v = host(json!({"op": "get_role", "role": role}))["value"].clone();
    (!v.is_null()).then_some(v)
}

pub fn get_roles() -> Value {
    host(json!({"op": "get_roles"}))["value"].clone()
}

pub fn set_user_role(user_id: i64, role: &str) -> Value {
    host(json!({"op": "set_user_role", "user_id": user_id, "role": role}))
}

/// Sign a user in for this visitor (a magic link, a social login): needs the "users" permission.
pub fn login_user(req: &Request, user_id: i64, remember: bool) -> Result<(), String> {
    let r = host(json!({"op": "login_user", "request": req.request_id(), "user_id": user_id, "remember": remember}));
    r["error"].as_str().map_or(Ok(()), |e| Err(e.to_string()))
}

// ------------------------------------------------------------------ content and site helpers

/// The core's HTML sanitizer: `mode` "post" (post content), "form" or "title".
pub fn kses(html: &str, mode: &str) -> String {
    let r = host(json!({"op": "kses", "html": html, "mode": mode}));
    r["value"].as_str().or(r["html"].as_str()).unwrap_or("").to_string()
}

/// A post's revisions (newest first).
pub fn revisions(post_id: i64) -> Result<Value, String> {
    let r = host(json!({"op": "revisions", "id": post_id}));
    r["error"].as_str().map_or(Ok(r["revisions"].clone()), |e| Err(e.to_string()))
}

/// Put a revision back as the post: → the post's id.
pub fn restore_revision(revision_id: i64) -> Result<i64, String> {
    let r = host(json!({"op": "restore_revision", "id": revision_id}));
    r["error"].as_str().map_or(Ok(r["post_id"].as_i64().unwrap_or(0)), |e| Err(e.to_string()))
}

/// The site's design tokens (colours, fonts, spacing) from the active theme.
pub fn design_tokens() -> Value {
    host(json!({"op": "design_tokens"}))
}

/// The plugin's translations for this request's language (its own text domain unless named):
/// `{locale, rtl, messages: {English: translation}}`.
pub fn translations(domain: &str) -> Value {
    host(json!({"op": "translations", "domain": domain}))
}

/// Ask the core to read the plugin's registrations again (after it changed what it registers).
pub fn refresh_registrations() -> Value {
    host(json!({"op": "refresh_registrations"}))
}

/// Write to the site log (Tools › Logs) under the plugin's name: "error", "warning" or "info".
pub fn log_message(message: &str, level: &str) {
    host(json!({"op": "log", "message": message, "level": level}));
}

// ------------------------------------------------------------------ files, cache, tables

/// A public file (generated CSS, fonts, images): → its address, which changes with the content.
pub fn public_file_put(path: &str, data: &[u8]) -> Result<String, String> {
    let r = host(json!({"op": "public_file_put", "path": path, "data_base64": base64_encode(data)}));
    r["error"].as_str().map_or(Ok(r["url"].as_str().unwrap_or("").to_string()), |e| Err(e.to_string()))
}

pub fn public_file_url(path: &str) -> Option<String> {
    let r = host(json!({"op": "public_file_url", "path": path}));
    (r["exists"] == true).then(|| r["url"].as_str().unwrap_or("").to_string())
}

pub fn public_file_delete(path: &str) -> bool {
    host(json!({"op": "public_file_delete", "path": path}))["deleted"] == true
}

pub fn cache_delete(key: &str, group: &str) -> Value {
    host(json!({"op": "cache_delete", "key": key, "group": group}))
}

pub fn cache_incr(key: &str, group: &str, by: i64) -> Option<i64> {
    host(json!({"op": "cache_incr", "key": key, "group": group, "by": by}))["value"].as_i64()
}

pub fn cache_flush_group(group: &str) -> Value {
    host(json!({"op": "cache_flush_group", "group": group}))
}

/// The plugin's own table: `columns` like `{"status": "text", "total": "int"}` (as in PROTOCOL.md).
pub fn db_create_table(table: &str, columns: Value, indexes: Value) -> Value {
    host(json!({"op": "db_create_table", "table": table, "columns": columns, "indexes": indexes}))
}

pub fn db_drop_table(table: &str) -> Value {
    host(json!({"op": "db_drop_table", "table": table}))
}

pub fn db_insert(table: &str, row: Value) -> Value {
    host(json!({"op": "db_insert", "table": table, "row": row}))
}

pub fn db_update(table: &str, filter: Value, set: Value) -> Value {
    host(json!({"op": "db_update", "table": table, "where": filter, "set": set}))
}

pub fn db_delete(table: &str, filter: Value) -> Value {
    host(json!({"op": "db_delete", "table": table, "where": filter}))
}

pub fn db_count(table: &str, filter: Value) -> Value {
    host(json!({"op": "db_count", "table": table, "where": filter}))
}

/// Rows matching `filter`; `opts` may set order_by, order, limit, offset.
pub fn db_select(table: &str, filter: Value, opts: Value) -> Value {
    let mut op = json!({"op": "db_select", "table": table, "where": filter});
    for (k, v) in opts.as_object().into_iter().flatten() {
        op[k] = v.clone();
    }
    host(op)
}

/// All or nothing: a list of db_insert / db_update / db_delete operations (PROTOCOL.md).
pub fn db_transaction(ops: Value) -> Value {
    host(json!({"op": "db_transaction", "ops": ops}))
}

/// The plugin's own tables: `db("db_insert", json!({"table": "orders", "row": {"status": "paid"}}))`; ops are
/// db_create_table, db_insert, db_update, db_delete, db_count, db_select (as in PROTOCOL.md).
pub fn db(op: &str, mut args: Value) -> Value {
    args["op"] = json!(op);
    host(args)
}

pub fn cache_get(key: &str, group: &str) -> Option<Value> {
    let r = host(json!({"op": "cache_get", "key": key, "group": group}));
    (r["found"] == true).then(|| r["value"].clone())
}

pub fn cache_set(key: &str, group: &str, value: Value, ttl: u64) -> Value {
    host(json!({"op": "cache_set", "key": key, "group": group, "value": value, "ttl": ttl}))
}

/// One more use of `key` in a window of `window` seconds: `{allowed, remaining, retry_after}`.
pub fn rate_limit(key: &str, max: i64, window: u64) -> Value {
    host(json!({"op": "rate_limit", "key": key, "max": max, "window": window}))
}

pub fn send_mail(to: &str, subject: &str, message: &str) -> bool {
    host(json!({"op": "mail", "to": to, "subject": subject, "message": message}))["ok"] == true
}

/// An email with copies (an order copy for the shop owner): at most 20 addresses in all.
pub fn send_mail_with_copies(to: &str, subject: &str, message: &str, cc: &[&str], bcc: &[&str]) -> bool {
    host(json!({"op": "mail", "to": to, "subject": subject, "message": message, "cc": cc.join(","), "bcc": bcc.join(",")}))["ok"] == true
}

pub fn rest(method: &str, path: &str, body: Value) -> Value {
    host(json!({"op": "rest", "method": method, "path": path, "body": body}))["data"].clone()
}

pub fn log_line(msg: &str) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        log(msg.as_ptr() as i32, msg.len() as i32)
    }
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{msg}");
}

// ------------------------------------------------------------------ ABI glue

#[doc(hidden)]
pub fn __alloc(len: i32) -> i32 {
    let mut v = Vec::<u8>::with_capacity(len.max(0) as usize);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p as i32
}

#[doc(hidden)]
pub fn __call<P: Plugin>(plugin: &P, ptr: i32, len: i32) -> i64 {
    let input = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
    let reply = match serde_json::from_slice::<Request>(input) {
        Ok(req) if req.kind == "describe" => {
            let mut r = Registration::default();
            plugin.register(&mut r);
            let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
            // This SDK answers filter_batch (below), so the core sends one call per list.
            v["filter_batch"] = Value::Bool(true);
            Reply::result(v)
        }
        Ok(req) if req.kind == "filter_batch" => filter_batch(plugin, req),
        Ok(req) => plugin.handle(&req),
        Err(e) => Reply::error(format!("bad request: {e}")),
    };
    let out = serde_json::to_vec(&reply).unwrap_or_default().into_boxed_slice();
    let len = out.len();
    let ptr = Box::into_raw(out) as *mut u8 as usize;
    ((ptr as i64) << 32) | len as i64
}

/// The same filter over many values in one call (the links of a list): `args[0]` is a list of
/// argument lists. Each one goes to the plugin's `handle` as an ordinary `filter` call.
fn filter_batch<P: Plugin>(plugin: &P, req: Request) -> Reply {
    let lists = match req.args.into_iter().next() {
        Some(Value::Array(lists)) => lists,
        _ => Vec::new(),
    };
    let mut out = Vec::with_capacity(lists.len());
    for args in lists {
        let args = match args {
            Value::Array(a) => a,
            other => vec![other],
        };
        let one = Request { kind: "filter".into(), hook: req.hook.clone(), args, context: req.context.clone(), priority: req.priority };
        let reply = plugin.handle(&one);
        if let Some(e) = reply.error {
            return Reply::error(e);
        }
        out.push(reply.result.unwrap_or(Value::Null));
    }
    Reply::result(out)
}

/// Export `wp_alloc` and `wp_call` for a type implementing [`Plugin`].
#[macro_export]
macro_rules! plugin {
    ($t:expr) => {
        #[no_mangle]
        pub extern "C" fn wp_alloc(len: i32) -> i32 {
            $crate::__alloc(len)
        }
        #[no_mangle]
        pub extern "C" fn wp_call(ptr: i32, len: i32) -> i64 {
            $crate::__call(&$t, ptr, len)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    struct T;
    impl Plugin for T {
        fn register(&self, r: &mut Registration) {
            r.filter("the_title", 10).shortcode("x");
        }
        fn handle(&self, req: &Request) -> Reply {
            Reply::result(format!("[{}]", req.arg_str(0)))
        }
    }
    #[test]
    fn describe_and_filter() {
        let r = Registration::default();
        assert!(serde_json::to_value(r).unwrap().get("filters").is_some());
        let req: Request = serde_json::from_str(r#"{"kind":"filter","hook":"the_title","args":["Hi"]}"#).unwrap();
        assert_eq!(T.handle(&req).result.unwrap(), json!("[Hi]"));
    }
    #[test]
    fn filter_batch_calls_handle_per_value() {
        let req: Request = serde_json::from_str(r#"{"kind":"filter_batch","hook":"the_title","args":[[["a", 1], ["b", 2]]]}"#).unwrap();
        assert_eq!(filter_batch(&T, req).result.unwrap(), json!(["[a]", "[b]"]));
    }
}

#[cfg(test)]
mod base64_tests {
    #[test]
    fn round_trips() {
        for (raw, enc) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(super::base64_encode(raw.as_bytes()), enc);
            assert_eq!(super::base64_decode(enc).unwrap(), raw.as_bytes());
        }
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(super::base64_decode(&super::base64_encode(&bytes)).unwrap(), bytes);
    }
}
