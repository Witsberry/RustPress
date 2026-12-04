//! QuickJS inside WebAssembly, speaking the RustPress plugin ABI (see sdk/PROTOCOL.md):
//! exports `memory`, `wp_alloc`, `wp_init(ptr, len)` (the plugin's JavaScript) and
//! `wp_call(ptr, len) -> ptr << 32 | len`; imports `wp.host_call` and `wp.log`.
//!
//! The JavaScript runtime (memory-limited) is set up once per WebAssembly instance: the SDK and
//! the plugin's code run on the first call, later calls only run the request. The host reuses an
//! instance for a limited number of calls (and drops it after any error), with a fuel limit per
//! call, so a plugin's globals live like a Node plugin's: briefly, never per visitor.

use rquickjs::{Context, Ctx, Function, Promise, Runtime, Value};
use std::cell::RefCell;

#[link(wasm_import_module = "wp")]
extern "C" {
    fn host_call(ptr: i32, len: i32) -> i64;
    fn log(ptr: i32, len: i32);
}

/// The JS SDK, shared with Node plugins.
const SDK: &str = include_str!("../../bundled/sdk/js/wp-plugin.js");
const MEMORY_LIMIT: usize = 48 << 20;

thread_local! {
    static SOURCE: RefCell<String> = const { RefCell::new(String::new()) };
    /// The runtime and context, once the SDK and the plugin's code have run.
    static READY: RefCell<Option<(Runtime, Context)>> = const { RefCell::new(None) };
}

#[no_mangle]
pub extern "C" fn wp_alloc(len: i32) -> i32 {
    let mut v = Vec::<u8>::with_capacity(len.max(0) as usize);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p as i32
}

unsafe fn take(ptr: i32, len: i32) -> String {
    let bytes = Vec::from_raw_parts(ptr as *mut u8, len as usize, len as usize);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn give(s: String) -> i64 {
    let mut b = s.into_bytes().into_boxed_slice();
    let (p, l) = (b.as_mut_ptr() as i64, b.len() as i64);
    std::mem::forget(b);
    (p << 32) | l
}

#[no_mangle]
pub extern "C" fn wp_init(ptr: i32, len: i32) {
    let src = unsafe { take(ptr, len) };
    SOURCE.with(|s| *s.borrow_mut() = src);
}

fn host(op: String) -> String {
    let b = op.into_bytes();
    let r = unsafe { host_call(b.as_ptr() as i32, b.len() as i32) };
    let (p, l) = ((r >> 32) as i32, (r & 0xffff_ffff) as i32);
    if l <= 0 {
        return "null".into();
    }
    unsafe { take(p, l) }
}

fn host_log(msg: String) {
    unsafe { log(msg.as_ptr() as i32, msg.len() as i32) }
}

fn error_reply(e: impl std::fmt::Display) -> String {
    let msg = e.to_string().replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    format!("{{\"error\":\"{msg}\"}}")
}

fn exception(ctx: &Ctx, e: rquickjs::Error) -> String {
    if let rquickjs::Error::Exception = e {
        let v = ctx.catch();
        if let Some(ex) = v.as_exception() {
            return format!("{}\n{}", ex.message().unwrap_or_default(), ex.stack().unwrap_or_default());
        }
        return format!("{v:?}");
    }
    e.to_string()
}

#[no_mangle]
pub extern "C" fn wp_call(ptr: i32, len: i32) -> i64 {
    let request = unsafe { take(ptr, len) };
    give(run(&request).unwrap_or_else(error_reply))
}

/// Syntax check without running anything: the source is parsed as a function body and never
/// called. Returns "" when it parses, else the error with its line.
#[no_mangle]
pub extern "C" fn wp_check(ptr: i32, len: i32) -> i64 {
    let source = unsafe { take(ptr, len) };
    give(check(source).err().unwrap_or_default())
}

fn check(source: String) -> Result<(), String> {
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(MEMORY_LIMIT);
    rt.set_max_stack_size(512 * 1024);
    let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
    ctx.with(|ctx| {
        ctx.globals().set("__rp_source", source).map_err(|e| e.to_string())?;
        ctx.eval::<(), _>("new Function('require', 'module', 'exports', __rp_source);").map_err(|e| exception(&ctx, e))
    })
}

/// The runtime with the SDK and the plugin's code loaded (done on the first call).
fn ready() -> Result<(Runtime, Context), String> {
    if let Some(r) = READY.with(|r| r.borrow().clone()) {
        return Ok(r);
    }
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(MEMORY_LIMIT);
    rt.set_max_stack_size(512 * 1024);
    let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
    let source = SOURCE.with(|s| s.borrow().clone());
    ctx.with(|ctx| -> Result<(), String> {
        let g = ctx.globals();
        g.set("__rp_host", Function::new(ctx.clone(), host).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        g.set("__rp_log", Function::new(ctx.clone(), host_log).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        // The SDK as a CommonJS module; require() only knows the SDK.
        let prelude = format!(
            "(function(){{ const module = {{ exports: {{}} }}; (function(module, exports){{ {SDK}\n }})(module, module.exports);\n\
             const factory = module.exports;\n\
             globalThis.require = function (p) {{ if (String(p).endsWith('wp-plugin.js') || p === 'rustpress') return factory; throw new Error('require(' + JSON.stringify(p) + ') is not available in the sandbox; only the RustPress SDK is.'); }};\n\
             globalThis.process = {{ env: {{}} }};\n\
             globalThis.console = {{ log: (...a) => __rp_log(a.map(String).join(' ')), error: (...a) => __rp_log(a.map(String).join(' ')), warn: (...a) => __rp_log(a.map(String).join(' ')) }};\n\
             }})();"
        );
        ctx.eval::<(), _>(prelude).map_err(|e| exception(&ctx, e))?;
        ctx.eval::<(), _>(source).map_err(|e| exception(&ctx, e))?;
        Ok(())
    })?;
    // Load-time work the plugin awaited (reading a setting, then registering taxonomies or post
    // types from it) finishes before the core asks what the plugin registered.
    for _ in 0..100_000 {
        if !rt.is_job_pending() {
            break;
        }
        let _ = rt.execute_pending_job();
    }
    READY.with(|r| *r.borrow_mut() = Some((rt.clone(), ctx.clone())));
    Ok((rt, ctx))
}

fn run(request: &str) -> Result<String, String> {
    let (rt, ctx) = ready()?;
    let out = ctx.with(|ctx| {
        let g = ctx.globals();
        let handle: Value = g.get("__rp_handle").map_err(|e| e.to_string())?;
        let Some(handle) = handle.as_function() else {
            return Err("The plugin never called wp.run().".into());
        };
        let promise: Promise = handle.call((request.to_string(),)).map_err(|e| exception(&ctx, e))?;
        // Host calls are synchronous, so the promise settles once the job queue is drained.
        let value: Value = promise.finish().map_err(|e| exception(&ctx, e))?;
        let json = ctx.json_stringify(value).map_err(|e| exception(&ctx, e))?;
        Ok(json.and_then(|s| s.to_string().ok()).unwrap_or_else(|| "{}".into()))
    });
    // Work the plugin didn't wait for (a `.then` it never awaited) runs now, while this call's
    // visitor is still current: left queued, it would run inside the next visitor's call. The
    // call's time limit still applies, and a copy stopped by it is never reused.
    for _ in 0..100_000 {
        if !rt.is_job_pending() {
            break;
        }
        let _ = rt.execute_pending_job(); // a job that throws is used up like any other
    }
    out
}
