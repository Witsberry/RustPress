//! The Plugin API: actions and filters (plugin.php / class-wp-hook.php).
//!
//! Callbacks are either native Rust closures (core behaviour, like default-filters.php) or
//! plugin callbacks, which are forwarded to a WASM module, an HTTP service or a process.
//! Values travel as JSON so every language sees the same data.

use crate::app::App;
use parking_lot::RwLock;
use serde_json::Value;
use std::collections::HashMap;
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
    /// Whether any `option_{name}` filter is registered: reading a setting (a hundred times a
    /// page) skips the lookup when none is.
    option_filters: std::sync::atomic::AtomicBool,
}

/// The lifecycle actions only the core fires: a plugin "firing" one would run every other plugin's
/// start-up again (and each of those, theirs), so they never travel between plugins.
pub fn core_fired(hook: &str) -> bool {
    matches!(
        hook,
        "muplugins_loaded"
            | "plugins_loaded"
            | "after_setup_theme"
            | "setup_theme"
            | "init"
            | "wp_loaded"
            | "admin_init"
            | "admin_menu"
            | "network_admin_menu"
            | "rest_api_init"
            | "widgets_init"
            | "wp_dashboard_setup"
            | "parse_request"
            | "wp"
            | "template_redirect"
            | "shutdown"
            | "activated_plugin"
            | "deactivated_plugin"
            | "switch_theme"
            | "wp_head"
            | "wp_footer"
            | "admin_head"
            | "admin_footer"
            | "wp_enqueue_scripts"
            | "admin_enqueue_scripts"
            | "login_enqueue_scripts"
            | "rp_cron"
    ) || hook.starts_with("activate_")
        || hook.starts_with("deactivate_")
}

/// Whether a hook is being run as a filter or as an action.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HookKind {
    Filter,
    Action,
    /// A filter over many values in one call (`args[0]` is a list of argument lists).
    FilterBatch,
}

impl HookKind {
    pub fn as_str(self) -> &'static str {
        match self {
            HookKind::Filter => "filter",
            HookKind::Action => "action",
            HookKind::FilterBatch => "filter_batch",
        }
    }
}

impl Hooks {
    /// Whether the core itself handles this hook (its callbacks do real work: webhooks, AI tasks…).
    pub fn has_core(&self, hook: &str) -> bool {
        self.table.read().get(hook).is_some_and(|l| l.iter().any(|h| h.source == "core"))
    }

    /// add_filter() / add_action(). Plugins' handlers are removed together (`remove_source`).
    pub fn add(&self, hook: &str, priority: i32, accepted_args: usize, callback: Callback, source: &str, label: &str) {
        let mut t = self.table.write();
        let list = t.entry(hook.to_string()).or_default();
        list.push(Handler { priority, accepted_args: accepted_args.max(1), callback, source: source.into(), label: label.into() });
        // Stable sort keeps insertion order inside one priority, as WordPress does.
        list.sort_by_key(|h| h.priority);
        if hook.starts_with("option_") {
            self.option_filters.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Whether `option_{name}` may have a filter (false: it has none).
    pub fn may_filter_options(&self) -> bool {
        self.option_filters.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn add_native<F>(&self, hook: &str, priority: i32, label: &str, f: F)
    where
        F: Fn(&App, &[Value]) -> Value + Send + Sync + 'static,
    {
        self.add(hook, priority, 99, Callback::Native(Arc::new(f)), "core", label)
    }

    /// Remove every handler a plugin registered (on deactivation).
    pub fn remove_source(&self, source: &str) {
        let mut t = self.table.write();
        for list in t.values_mut() {
            list.retain(|h| h.source != source);
        }
        let any = t.iter().any(|(k, l)| k.starts_with("option_") && !l.is_empty());
        self.option_filters.store(any, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn has(&self, hook: &str) -> bool {
        self.table.read().get(hook).map(|l| !l.is_empty()).unwrap_or(false)
    }

    pub fn snapshot(&self) -> Vec<(String, Vec<Handler>)> {
        let mut v: Vec<_> = self.table.read().iter().map(|(k, l)| (k.clone(), l.clone())).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// Hooks someone besides `slug` listens to (lifecycle hooks only the core fires left out) (other plugins, the core's own callbacks): where a
    /// plugin's own do_action / apply_filters must also reach the rest of the site.
    /// The hooks a plugin listens to (filters and actions), sorted.
    pub fn hooks_of(&self, slug: &str) -> Vec<String> {
        let t = self.table.read();
        let mut out: Vec<String> = t.iter().filter(|(_, hs)| hs.iter().any(|h| h.source == slug)).map(|(k, _)| k.clone()).collect();
        out.sort();
        out
    }

    pub fn listened_by_others(&self, slug: &str) -> Vec<String> {
        let t = self.table.read();
        let mut out: Vec<String> =
            t.iter().filter(|(k, hs)| k.as_str() != "all" && !core_fired(k) && hs.iter().any(|h| !matches!(&h.callback, Callback::Plugin(s) if s == slug))).map(|(k, _)| k.clone()).collect();
        out.sort();
        out
    }

    pub fn handlers(&self, hook: &str) -> Vec<Handler> {
        let t = self.table.read();
        let mut out = t.get(hook).cloned().unwrap_or_default();
        if let Some(all) = t.get("all") {
            // A plugin already called at this priority for the hook itself isn't called again
            // for `all` (it would run its callbacks there twice).
            let called: std::collections::HashSet<(String, i32)> = out.iter().filter_map(|h| matches!(&h.callback, Callback::Plugin(_)).then(|| (h.source.clone(), h.priority))).collect();
            out.extend(all.iter().filter(|h| !(matches!(&h.callback, Callback::Plugin(_)) && called.contains(&(h.source.clone(), h.priority)))).cloned());
            out.sort_by_key(|h| h.priority);
        }
        out
    }
}

/// apply_filters(): run `value` through every callback on `hook`.
pub fn apply_filters(app: &App, hook: &str, value: Value, extra: &[Value]) -> Value {
    apply_filters_except(app, hook, value, extra, None)
}

/// apply_filters() without one plugin's callbacks: a plugin firing a hook other packages listen to
/// runs its own callbacks itself and asks the site for everyone else's.
pub fn apply_filters_except(app: &App, hook: &str, value: Value, extra: &[Value], skip: Option<&str>) -> Value {
    filters_inner(app, hook, value, extra, skip, false).unwrap_or_else(|(_, _, v)| v)
}

/// Hooks whose answer decides who gets in or what they may do. A plugin callback on one of them
/// that fails (an error, a time-out, a plugin that isn't running) must refuse: callers use
/// `apply_filters_strict` and turn a failure into "no", never into "the check was skipped".
pub fn security_hook(hook: &str) -> bool {
    matches!(
        hook,
        "authenticate"
            | "wp_authenticate_user"
            | "user_has_cap"
            | "map_meta_cap"
            | "rest_authentication_errors"
            | "check_password"
            | "determine_current_user"
            | "realtime_authorize"
            | "registration_errors"
            | "wp_handle_upload_prefilter"
    )
}

/// Whether a security hook has anything to check: a listener, or an active plugin guarding it
/// that isn't running (then the strict filter refuses). Use instead of `has` for these hooks.
pub fn checks(app: &App, hook: &str) -> bool {
    app.hooks.has(hook) || crate::plugins::health::missing_guard(app, hook).is_some()
}

/// What a visitor is told when a security check failed (the details are in the site log).
pub const SECURITY_CHECK_FAILED: &str = "A security check of this site didn't answer, so this was refused. Try again in a minute; if it keeps happening, tell the site's owner.";

/// The value after a plugin's filter failed: as it was, or emptied when the plugin declared the
/// filter fail-closed (a paywall's `the_content`: nothing rather than the whole text).
fn after_failure(app: &App, slug: &str, hook: &str, value: &Value) -> Value {
    if app.plugins.fails_closed(slug, hook) {
        closed(value)
    } else {
        value.clone()
    }
}

fn closed(v: &Value) -> Value {
    match v {
        Value::String(_) => Value::String(String::new()),
        Value::Bool(_) => Value::Bool(false),
        Value::Array(_) => Value::Array(Vec::new()),
        Value::Object(_) => Value::Object(serde_json::Map::new()),
        _ => Value::Null,
    }
}

/// apply_filters() that stops at the first plugin callback that fails: Err((plugin, error)).
/// For `security_hook`s, so a broken, stopped or overloaded security plugin refuses instead of
/// being skipped.
pub fn apply_filters_strict(app: &App, hook: &str, value: Value, extra: &[Value]) -> Result<Value, (String, String)> {
    // An active plugin that checks this but didn't load: refuse rather than skip its check.
    if let Some(slug) = crate::plugins::health::missing_guard(app, hook) {
        app.log(&format!("plugin {slug} checks {hook} but isn't running: refused"));
        return Err((slug, "the plugin isn't running".into()));
    }
    filters_inner(app, hook, value, extra, None, true).map_err(|(slug, e, _)| {
        app.log(&format!("plugin {slug} failed on {hook}, a security check: refused ({e})"));
        (slug, e)
    })
}

/// Err((plugin, error, value so far)): with `strict`, the first plugin callback that failed.
fn filters_inner(app: &App, hook: &str, value: Value, extra: &[Value], skip: Option<&str>, strict: bool) -> Result<Value, (String, String, Value)> {
    // A plugin that must answer this filter (fail-closed) is on but didn't start: emptied, not
    // passed on unfiltered. (Security hooks refuse before this, in apply_filters_strict.)
    if !strict && crate::plugins::health::missing_guard(app, hook).is_some() {
        return Ok(closed(&value));
    }
    let mut handlers = app.hooks.handlers(hook);
    if let Some(skip) = skip {
        handlers.retain(|h| !matches!(&h.callback, Callback::Plugin(s) if s == skip));
    }
    if handlers.is_empty() {
        return Ok(value);
    }
    let mut value = value;
    let safe = crate::safe_mode::active();
    for h in handlers {
        if safe && matches!(h.callback, Callback::Plugin(_)) {
            continue;
        }
        // A plugin's filters run only where its scope says (Plugins › Where it runs).
        if let Callback::Plugin(slug) = &h.callback {
            if !crate::plugins::scope::allows(app, slug) {
                continue;
            }
            if !crate::plugins::hook_permitted(app, slug, hook, extra) {
                continue;
            }
        }
        let mut args = Vec::with_capacity(1 + extra.len());
        args.push(value.clone());
        args.extend(extra.iter().take(h.accepted_args.saturating_sub(1)).cloned());
        if let Callback::Plugin(slug) = &h.callback {
            crate::plugins::redact_hook_args(app, slug, hook, &mut args);
        }
        let out = match &h.callback {
            Callback::Native(f) => f(app, &args),
            Callback::Plugin(slug) => match app.plugins.call_hook_at(app, slug, HookKind::Filter, hook, h.priority, &args) {
                Ok(reply) => reply.result.unwrap_or(Value::Null),
                Err(e) if strict => return Err((slug.clone(), e, value)),
                Err(e) => {
                    app.log(&format!("plugin {slug} failed on filter {hook}: {e}"));
                    after_failure(app, slug, hook, &value)
                }
            },
        };
        // A plugin answering null leaves the value as it was (fault tolerance).
        if !(out.is_null() && matches!(h.callback, Callback::Plugin(_))) {
            value = out;
        }
    }
    Ok(value)
}

fn same_kind(a: &Value, b: &Value) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b) || (a.is_number() && b.is_number())
}

/// apply_filters() for many values at once (the links of a list of posts): each plugin handler is
/// called once for all of them (`filter_batch`), core handlers per value. A plugin that can't
/// answer a batch (an older SDK, or a Rust plugin) is called per value, as before.
pub fn apply_filters_batch(app: &App, hook: &str, items: Vec<(Value, Vec<Value>)>) -> Vec<Value> {
    if crate::plugins::health::missing_guard(app, hook).is_some() {
        return items.iter().map(|(v, _)| closed(v)).collect();
    }
    let handlers = app.hooks.handlers(hook);
    let mut values: Vec<Value> = items.iter().map(|(v, _)| v.clone()).collect();
    if handlers.is_empty() || items.is_empty() {
        return values;
    }
    let safe = crate::safe_mode::active();
    for h in handlers {
        let args_for = |i: usize, v: &Value| -> Vec<Value> {
            let mut a = Vec::with_capacity(1 + items[i].1.len());
            a.push(v.clone());
            a.extend(items[i].1.iter().take(h.accepted_args.saturating_sub(1)).cloned());
            a
        };
        match &h.callback {
            Callback::Native(f) => {
                for i in 0..values.len() {
                    let out = f(app, &args_for(i, &values[i]));
                    values[i] = out;
                }
            }
            Callback::Plugin(slug) => {
                if safe || !crate::plugins::scope::allows(app, slug) || !crate::plugins::hook_permitted(app, slug, hook, &[]) {
                    continue;
                }
                let batch: Vec<Value> = (0..values.len()).map(|i| Value::Array(args_for(i, &values[i]))).collect();
                let outs = if crate::plugins::batch_supported(slug) {
                    match app.plugins.call_hook_at(app, slug, HookKind::FilterBatch, hook, h.priority, &[Value::Array(batch)]) {
                        // One value per input, each of the same kind (a link stays a string).
                        Ok(reply) => reply.result.and_then(|r| r.as_array().cloned()).filter(|r| r.len() == values.len() && r.iter().zip(&values).all(|(o, v)| o.is_null() || same_kind(o, v))),
                        // Failed or timed out: the values stay as they are (emptied for a
                        // fail-closed filter), not one more call each.
                        Err(_) => {
                            if app.plugins.fails_closed(slug, hook) {
                                values.iter_mut().for_each(|v| *v = closed(v));
                            }
                            continue;
                        }
                    }
                } else {
                    None
                };
                match outs {
                    Some(outs) => {
                        for (i, out) in outs.into_iter().enumerate() {
                            if !out.is_null() {
                                values[i] = out;
                            }
                        }
                    }
                    None => {
                        crate::plugins::batch_unsupported(slug);
                        for i in 0..values.len() {
                            match app.plugins.call_hook_at(app, slug, HookKind::Filter, hook, h.priority, &args_for(i, &values[i])) {
                                Ok(reply) => {
                                    if let Some(v) = reply.result.filter(|v| !v.is_null()) {
                                        values[i] = v;
                                    }
                                }
                                Err(e) => {
                                    app.log(&format!("plugin {slug} failed on filter {hook}: {e}"));
                                    values[i] = after_failure(app, slug, hook, &values[i]);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    values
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
    let v = if security_hook(hook) {
        // A security check that failed answers "no" (user_has_cap: the capability is denied).
        match apply_filters_strict(app, hook, Value::Bool(value), extra) {
            Ok(v) => v,
            Err(_) => return false,
        }
    } else {
        apply_filters(app, hook, Value::Bool(value), extra)
    };
    match v {
        Value::Bool(b) => b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        Value::String(s) => !s.is_empty() && s != "0",
        _ => false,
    }
}

/// do_action(): run every callback on `hook`. Returns the HTML they printed, which callers
/// echo where the action fires (wp_head, wp_footer, admin_notices...).
pub fn do_action(app: &App, hook: &str, args: &[Value]) -> String {
    do_action_except(app, hook, args, None)
}

/// do_action() without one plugin's callbacks (see apply_filters_except).
pub fn do_action_except(app: &App, hook: &str, args: &[Value], skip: Option<&str>) -> String {
    do_action_inner(app, hook, args, skip, &mut Vec::new())
}

/// do_action() that also says which plugins failed: (plugin, error). Scheduled events use it to
/// retry just the part that failed.
pub fn do_action_reporting(app: &App, hook: &str, args: &[Value]) -> Vec<(String, String)> {
    let mut failed = Vec::new();
    do_action_inner(app, hook, args, None, &mut failed);
    failed
}

fn do_action_inner(app: &App, hook: &str, args: &[Value], skip: Option<&str>, failed: &mut Vec<(String, String)>) -> String {
    let mut handlers = app.hooks.handlers(hook);
    if let Some(skip) = skip {
        handlers.retain(|h| !matches!(&h.callback, Callback::Plugin(s) if s == skip));
    }
    let mut output = String::new();
    let safe = crate::safe_mode::active();
    for h in handlers {
        if safe && matches!(h.callback, Callback::Plugin(_)) {
            continue;
        }
        if let Callback::Plugin(slug) = &h.callback {
            if !crate::plugins::scope::allows(app, slug) {
                continue;
            }
            if !crate::plugins::hook_permitted(app, slug, hook, args) {
                continue;
            }
        }
        let mut args: Vec<Value> = args.iter().take(h.accepted_args).cloned().collect();
        if let Callback::Plugin(slug) = &h.callback {
            crate::plugins::redact_hook_args(app, slug, hook, &mut args);
        }
        match &h.callback {
            Callback::Native(f) => {
                if let Value::String(s) = f(app, &args) {
                    output.push_str(&s);
                }
            }
            Callback::Plugin(slug) => match app.plugins.call_hook_at(app, slug, HookKind::Action, hook, h.priority, &args) {
                Ok(reply) => {
                    if let Some(o) = reply.output {
                        output.push_str(&o);
                    }
                }
                Err(e) => {
                    app.log(&format!("plugin {slug} failed on action {hook}: {e}"));
                    failed.push((slug.clone(), e));
                }
            },
        }
    }
    output
}

/// Run only the core's own (native) callbacks of an action: at boot, before plugins can call back
/// into the site (they get `init` on every request instead).
pub fn do_action_native(app: &App, hook: &str, args: &[Value]) {
    for h in app.hooks.handlers(hook) {
        if let Callback::Native(f) = &h.callback {
            let args: Vec<Value> = args.iter().take(h.accepted_args).cloned().collect();
            let _ = f(app, &args);
        }
    }
}

/// Run only the plugin callbacks of an action. Used once the server is listening: at boot,
/// plugins run `init` before they can call back into the site, so they get it again then.
pub fn do_action_plugins(app: &App, hook: &str, args: &[Value]) {
    for h in app.hooks.handlers(hook) {
        if let Callback::Plugin(slug) = &h.callback {
            if !crate::plugins::hook_permitted(app, slug, hook, args) {
                continue;
            }
            let mut args: Vec<Value> = args.iter().take(h.accepted_args).cloned().collect();
            crate::plugins::redact_hook_args(app, slug, hook, &mut args);
            if let Err(e) = app.plugins.call_hook_at(app, slug, HookKind::Action, hook, h.priority, &args) {
                app.log(&format!("plugin {slug} failed on {hook}: {e}"));
            }
        }
    }
}

thread_local! {
    static REQUEST_INIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A new request: init hasn't run for it yet.
pub fn reset_request_init() {
    REQUEST_INIT.with(|f| f.set(false));
}

/// WordPress runs `init` and `wp_loaded` on every request (and `admin_init` in the admin);
/// plugins handle forms and redirects there. Once per request, and only when the page is built
/// (a page served from the page cache skips it, as with WordPress page caches).
pub fn request_init(app: &App, admin: bool) {
    if REQUEST_INIT.with(|f| f.replace(true)) {
        return;
    }
    for hook in ["init", "wp_loaded"] {
        if app.hooks.has(hook) {
            let _ = do_action(app, hook, &[]);
        }
    }
    if admin && app.hooks.has("admin_init") {
        let _ = do_action(app, "admin_init", &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings skip the `option_{name}` lookup only while no such filter exists: one added is
    /// applied at once, and removing it (a plugin turned off) goes back to the stored value.
    #[test]
    fn option_filters_follow_registration() {
        let app = crate::testsite::site("hooks-option-filter");
        let stored = app.opt("blogname");
        app.hooks.add("option_blogname", 10, 1, Callback::Native(Arc::new(|_, _| Value::String("Filtered".into()))), "zz-opt", "t");
        assert!(app.hooks.may_filter_options());
        assert_eq!(app.opt("blogname"), "Filtered");
        app.hooks.remove_source("zz-opt");
        assert_eq!(app.opt("blogname"), stored);
    }
}
