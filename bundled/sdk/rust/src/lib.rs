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
    taxonomies: Vec<Value>,
    admin_pages: Vec<Value>,
}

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
    pub fn taxonomy(&mut self, definition: Value) -> &mut Self {
        self.taxonomies.push(definition);
        self
    }
    pub fn admin_page(&mut self, slug: &str, title: &str) -> &mut Self {
        self.admin_pages.push(json!({"slug": slug, "title": title}));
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

pub fn get_option(name: &str) -> Option<String> {
    host(json!({"op": "get_option", "name": name}))["value"].as_str().map(String::from)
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
            Reply::result(serde_json::to_value(r).unwrap_or(Value::Null))
        }
        Ok(req) => plugin.handle(&req),
        Err(e) => Reply::error(format!("bad request: {e}")),
    };
    let out = serde_json::to_vec(&reply).unwrap_or_default().into_boxed_slice();
    let len = out.len();
    let ptr = Box::into_raw(out) as *mut u8 as usize;
    ((ptr as i64) << 32) | len as i64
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
}
