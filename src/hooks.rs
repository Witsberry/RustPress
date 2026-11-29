//! The Plugin API: actions and filters (plugin.php / class-wp-hook.php).
//!
//! Callbacks are either native Rust closures (core behaviour, like default-filters.php) or
//! plugin callbacks, which are forwarded to a WASM module, an HTTP service or a process.
//! Values travel as JSON so every language sees the same data.

use crate::app::App;
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub type NativeFn = Arc<dyn Fn(&App, &[Value]) -> Value + Send + Sync>;

#[derive(Clone)]
pub enum Callback {
    Native(NativeFn),
    /// Handled by the plugin with this slug.
    Plugin(String),
}

#[derive(Clone)]
pub struct Handler {
    pub id: u64,
    pub priority: i32,
    pub accepted_args: usize,
    pub callback: Callback,
    /// "core" or the plugin slug that registered it.
    pub source: String,
    /// A readable name for the admin's hook inspector.
    pub label: String,
}

#[derive(Default)]
pub struct Hooks {
    table: RwLock<HashMap<String, Vec<Handler>>>,
    counts: Mutex<HashMap<String, u64>>,
    seq: AtomicU64,
}

/// Whether a hook is being run as a filter or as an action.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HookKind {
    Filter,
    Action,
}

impl HookKind {
    pub fn as_str(self) -> &'static str {
        match self {
            HookKind::Filter => "filter",
            HookKind::Action => "action",
        }
    }
}

impl Hooks {
    /// add_filter() / add_action(); returns the handler id for removal.
    pub fn add(&self, hook: &str, priority: i32, accepted_args: usize, callback: Callback, source: &str, label: &str) -> u64 {
        let id = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let mut t = self.table.write();
        let list = t.entry(hook.to_string()).or_default();
        list.push(Handler { id, priority, accepted_args: accepted_args.max(1), callback, source: source.into(), label: label.into() });
        // Stable sort keeps insertion order inside one priority, as WordPress does.
        list.sort_by_key(|h| h.priority);
        id
    }

    pub fn add_native<F>(&self, hook: &str, priority: i32, label: &str, f: F) -> u64
    where
        F: Fn(&App, &[Value]) -> Value + Send + Sync + 'static,
    {
        self.add(hook, priority, 99, Callback::Native(Arc::new(f)), "core", label)
    }

    pub fn remove(&self, hook: &str, id: u64) -> bool {
        let mut t = self.table.write();
        if let Some(list) = t.get_mut(hook) {
            let before = list.len();
            list.retain(|h| h.id != id);
            return list.len() != before;
        }
        false
    }

    /// Remove every handler a plugin registered (on deactivation).
    pub fn remove_source(&self, source: &str) {
        let mut t = self.table.write();
        for list in t.values_mut() {
            list.retain(|h| h.source != source);
        }
    }

    pub fn has(&self, hook: &str) -> bool {
        self.table.read().get(hook).map(|l| !l.is_empty()).unwrap_or(false)
    }

    pub fn did_action(&self, hook: &str) -> u64 {
        *self.counts.lock().get(hook).unwrap_or(&0)
    }

    pub fn snapshot(&self) -> Vec<(String, Vec<Handler>)> {
        let mut v: Vec<_> = self.table.read().iter().map(|(k, l)| (k.clone(), l.clone())).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    fn handlers(&self, hook: &str) -> Vec<Handler> {
        let t = self.table.read();
        let mut out = t.get(hook).cloned().unwrap_or_default();
        if let Some(all) = t.get("all") {
            out.extend(all.iter().cloned());
            out.sort_by_key(|h| h.priority);
        }
        out
    }
}

/// apply_filters(): run `value` through every callback on `hook`.
pub fn apply_filters(app: &App, hook: &str, value: Value, extra: &[Value]) -> Value {
    let handlers = app.hooks.handlers(hook);
    if handlers.is_empty() {
        return value;
    }
    let mut value = value;
    let safe = crate::safe_mode::active();
    for h in handlers {
        if safe && matches!(h.callback, Callback::Plugin(_)) {
            continue;
        }
        let mut args = Vec::with_capacity(1 + extra.len());
        args.push(value.clone());
        args.extend(extra.iter().take(h.accepted_args.saturating_sub(1)).cloned());
        let out = match &h.callback {
            Callback::Native(f) => f(app, &args),
            Callback::Plugin(slug) => match app.plugins.call_hook(app, slug, HookKind::Filter, hook, &args) {
                Ok(reply) => reply.result.unwrap_or(Value::Null),
                Err(e) => {
                    app.log(&format!("plugin {slug} failed on filter {hook}: {e}"));
                    value.clone()
                }
            },
        };
        // A plugin answering null leaves the value as it was (fault tolerance).
        if !(out.is_null() && matches!(h.callback, Callback::Plugin(_))) {
            value = out;
        }
    }
    value
}

/// Filter a string value.
pub fn filter_str(app: &App, hook: &str, value: &str, extra: &[Value]) -> String {
    match apply_filters(app, hook, Value::String(value.to_string()), extra) {
        Value::String(s) => s,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub fn filter_bool(app: &App, hook: &str, value: bool, extra: &[Value]) -> bool {
    match apply_filters(app, hook, Value::Bool(value), extra) {
        Value::Bool(b) => b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        Value::String(s) => !s.is_empty() && s != "0",
        _ => false,
    }
}

/// do_action(): run every callback on `hook`. Returns the HTML they printed, which callers
/// echo where the action fires (wp_head, wp_footer, admin_notices...).
pub fn do_action(app: &App, hook: &str, args: &[Value]) -> String {
    *app.hooks.counts.lock().entry(hook.to_string()).or_insert(0) += 1;
    let handlers = app.hooks.handlers(hook);
    let mut output = String::new();
    let safe = crate::safe_mode::active();
    for h in handlers {
        if safe && matches!(h.callback, Callback::Plugin(_)) {
            continue;
        }
        let args: Vec<Value> = args.iter().take(h.accepted_args).cloned().collect();
        match &h.callback {
            Callback::Native(f) => {
                if let Value::String(s) = f(app, &args) {
                    output.push_str(&s);
                }
            }
            Callback::Plugin(slug) => match app.plugins.call_hook(app, slug, HookKind::Action, hook, &args) {
                Ok(reply) => {
                    if let Some(o) = reply.output {
                        output.push_str(&o);
                    }
                }
                Err(e) => app.log(&format!("plugin {slug} failed on action {hook}: {e}")),
            },
        }
    }
    output
}

/// Run only the plugin callbacks of an action. Used once the server is listening: at boot,
/// plugins run `init` before they can call back into the site, so they get it again then.
pub fn do_action_plugins(app: &App, hook: &str, args: &[Value]) {
    for h in app.hooks.handlers(hook) {
        if let Callback::Plugin(slug) = &h.callback {
            let args: Vec<Value> = args.iter().take(h.accepted_args).cloned().collect();
            if let Err(e) = app.plugins.call_hook(app, slug, HookKind::Action, hook, &args) {
                app.log(&format!("plugin {slug} failed on {hook}: {e}"));
            }
        }
    }
}
