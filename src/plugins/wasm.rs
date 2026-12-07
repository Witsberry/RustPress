//! WebAssembly plugins, run in-process by wasmtime.
//!
//! ABI (any language that compiles to a core wasm module can implement it):
//!
//! Guest exports
//!   memory                          – linear memory
//!   wp_alloc(len: i32) -> i32       – reserve `len` bytes, return the pointer
//!   wp_call(ptr: i32, len: i32) -> i64
//!                                   – handle one JSON request at ptr/len and return the reply's
//!                                     location packed as (ptr << 32) | len
//! Host imports (module "wp")
//!   host_call(ptr: i32, len: i32) -> i64
//!                                   – run a JSON host operation (get_option, update_option,
//!                                     apply_filters, do_action, rest, log); the reply is written
//!                                     into guest memory through wp_alloc and returned packed
//!   log(ptr: i32, len: i32)         – write a line to the site log
//!
//! Each call gets a fresh instance (no state leaks between requests) and a fuel budget, so a
//! runaway plugin is stopped instead of hanging the site.
//!
//! JavaScript plugins (`"runtime": "js"`) run the same way: the embedded QuickJS module
//! (`bundled/js-runtime.wasm`, built from `js-runtime/`) gets the plugin's source through
//! `wp_init(ptr, len)` before each call. It needs a handful of WASI functions (clock, random,
//! stdout); they are provided here with no file, network or environment access.

use crate::app::App;
use std::path::Path;
use wasmtime::{Caller, Config, Engine, Extern, Linker, Module, Store};

/// A call's time budget, in ticks of the engine's clock (TICK). Wall-clock time, not counted
/// instructions: counting every instruction (fuel) slowed all plugin code, and cut off heavy but
/// legitimate work long before the configured plugin time limit.
const TICK: std::time::Duration = std::time::Duration::from_millis(10);
static BUDGET_TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);

/// The plugin time limit (`plugin_timeout_secs`) applied to sandboxed calls.
pub fn set_time_limit(secs: u64) {
    let ticks = (secs.max(1) * 1000 / TICK.as_millis() as u64).max(10);
    BUDGET_TICKS.store(ticks, std::sync::atomic::Ordering::Relaxed);
}

fn budget() -> u64 {
    BUDGET_TICKS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The most a call's file transfers can add to its time limit, whatever their number.
const MAX_TRANSFER_WAIT: std::time::Duration = std::time::Duration::from_secs(1800);

/// Host operations whose time isn't charged to the plugin: streaming an uploaded file (to S3, R2)
/// or hashing one. Everything else (nested hooks, REST, ordinary requests) counts, so a loop of
/// calls into the core can't run past the limit.
fn transfer_op(op: &serde_json::Value) -> bool {
    match op["op"].as_str() {
        Some("http") => op["body_upload"].is_string(),
        Some("hash") => op["upload"].is_string(),
        _ => false,
    }
}

/// What is left of a call's budget (in ticks) once its file transfers (at most
/// MAX_TRANSFER_WAIT in all) are taken out of the time it has taken; None when it is used up.
fn ticks_left(elapsed: std::time::Duration, waited: std::time::Duration, budget: u64) -> Option<u64> {
    let used = (elapsed.saturating_sub(waited.min(MAX_TRANSFER_WAIT)).as_millis() / TICK.as_millis()) as u64;
    budget.checked_sub(used).filter(|left| *left > 0)
}

/// Where compiled modules are kept between starts (`rp-content/cache/wasm`).
static CACHE_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_cache_dir(dir: std::path::PathBuf) {
    let _ = CACHE_DIR.set(dir);
}

/// Compile a module, or load the copy compiled earlier (compiling QuickJS takes a few hundred
/// milliseconds; loading the cached machine code a millisecond or two). Text (WAT) isn't cached.
fn compile_cached(engine: &Engine, bytes: &[u8]) -> Result<Module, String> {
    let Some(dir) = CACHE_DIR.get().filter(|_| bytes.starts_with(b"\0asm")) else {
        return Module::new(engine, bytes).map_err(|e| e.to_string());
    };
    use sha2::Digest;
    let key = hex::encode(sha2::Sha256::digest(bytes));
    let path = dir.join(format!("{}-{}.cwasm", &key[..32], env!("CARGO_PKG_VERSION")));
    if path.is_file() {
        // SAFETY: only this program writes this folder (0700), from modules it compiled itself;
        // the name is the source's hash, and wasmtime refuses files from another version or
        // configuration (we then compile again).
        if let Ok(m) = unsafe { Module::deserialize_file(engine, &path) } {
            return Ok(m);
        }
    }
    let m = Module::new(engine, bytes).map_err(|e| e.to_string())?;
    if std::fs::create_dir_all(dir).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        if let Ok(data) = m.serialize() {
            let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
            if std::fs::write(&tmp, data).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
    Ok(m)
}

fn compile_pool_ok() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        if crate::threads::headroom().is_some_and(|n| n < 64) {
            return false;
        }
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 4);
        rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("rp-wasm-compile-{i}")).build_global().is_ok()
    })
}

/// Whether this process may reserve address space the way wasmtime does by default (several
/// instances of 4 GiB each, never touched).
fn large_reservations_ok() -> bool {
    #[cfg(unix)]
    {
        let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut l) } == 0 && l.rlim_cur != libc::RLIM_INFINITY {
            return false;
        }
        // Limits not shown as rlimits (CloudLinux LVE): try 32 GiB of reserved, inaccessible space.
        let len: usize = 32 << 30;
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0) };
        if p == libc::MAP_FAILED {
            return false;
        }
        unsafe { libc::munmap(p, len) };
        true
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn engine() -> Engine {
    let mut c = Config::new();
    c.epoch_interruption(true);
    // Compiling uses rayon's global pool, which by default starts a thread per CPU and panics
    // when it can't (shared hosts cap an account's threads: "The global thread pool has not been
    // initialized"). Start a small pool ourselves; if even that can't start, compile on the
    // calling thread.
    if !compile_pool_ok() {
        c.parallel_compilation(false);
    }
    // By default each instance reserves 4 GiB of address space; hosts that cap virtual memory
    // (CloudLinux LVE, RLIMIT_AS) refuse that. There, memories grow in place with bounds checks.
    if !large_reservations_ok() {
        c.memory_reservation(0).memory_guard_size(64 << 10).memory_reservation_for_growth(1 << 20).memory_may_move(true);
    }
    let engine = Engine::new(&c).expect("wasmtime engine");
    // The clock every call's deadline is measured in.
    let ticker = engine.weak();
    std::thread::Builder::new()
        .name("rp-wasm-clock".into())
        .spawn(move || loop {
            std::thread::sleep(TICK);
            match ticker.upgrade() {
                Some(e) => e.increment_epoch(),
                None => break,
            }
        })
        .ok();
    engine
}

pub struct WasmPlugin {
    engine: Engine,
    module: Module,
    /// JavaScript source handed to the QuickJS module when an instance starts.
    js_source: Option<String>,
    /// Warm JavaScript instances (SDK and plugin code already loaded), reused for a few calls.
    warm: parking_lot::Mutex<Vec<Warm>>,
}

/// A started instance: its store, entry points and how often it has been used.
struct Warm {
    /// A hash of the context this copy received last (sent again only when it changes).
    last_ctx: u64,
    store: Store<HostState>,
    alloc: wasmtime::TypedFunc<i32, i32>,
    call: wasmtime::TypedFunc<(i32, i32), i64>,
    memory: wasmtime::Memory,
    calls: u32,
}

/// Warm JavaScript instances kept per plugin, the calls one may serve, and the memory after
/// which it is dropped: short-lived, so a plugin's globals never live long or grow far.
const WARM_KEPT: usize = 4;
const WARM_CALLS: u32 = 100;
const WARM_MEMORY: usize = 32 << 20;
/// Copies kept loaded ahead of calls (started in the background), so no visitor waits for one.
pub const WARM_READY: usize = 2;

/// QuickJS compiled to WebAssembly, for `"runtime": "js"` plugins.
const JS_RUNTIME: &[u8] = include_bytes!("../../bundled/js-runtime.wasm");
/// The compiled QuickJS module (compiling takes a moment, so it's done once per engine).
static JS_MODULE: parking_lot::Mutex<Option<(Engine, Module)>> = parking_lot::Mutex::new(None);

/// The most memory one instance may use (warm instances are dropped long before this).
const MEMORY_LIMIT: usize = 64 << 20;
/// Elements per table: a grow by billions would take the server's memory, not trap.
const TABLE_LIMIT: usize = 100_000;

struct HostState {
    limits: wasmtime::StoreLimits,
    /// Address of the App for the duration of one call (see SAFETY note in `call`).
    app: usize,
    slug: String,
    /// When the current call started, and how long it has spent on file transfers since (an
    /// upload to S3): that time, up to MAX_TRANSFER_WAIT, isn't charged to the plugin.
    started: std::time::Instant,
    waited: std::time::Duration,
}

impl WasmPlugin {
    pub fn load(engine: &Engine, path: &Path) -> Result<WasmPlugin, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        // `.wat` text is accepted too (handy for tiny plugins and tests).
        let module = compile_cached(engine, &bytes).map_err(|e| format!("invalid WebAssembly module: {e}"))?;
        for export in ["memory", "wp_alloc", "wp_call"] {
            if module.get_export(export).is_none() {
                return Err(format!("WebAssembly plugin must export `{export}`"));
            }
        }
        Ok(WasmPlugin { engine: engine.clone(), module, js_source: None, warm: Default::default() })
    }

    /// A JavaScript plugin: its source runs inside the embedded QuickJS module.
    pub fn load_js(engine: &Engine, path: &Path) -> Result<WasmPlugin, String> {
        let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let root = path.parent().ok_or("plugin entry has no folder")?;
        let source = bundle(root, path.file_name().map(|n| n.to_string_lossy().to_string()).as_deref().unwrap_or("plugin.js"), source)?;
        let module = {
            let mut cached = JS_MODULE.lock();
            match cached.as_ref().filter(|(e, _)| Engine::same(e, engine)) {
                Some((_, m)) => m.clone(),
                None => {
                    let m = compile_cached(engine, JS_RUNTIME).map_err(|e| format!("JavaScript runtime: {e}"))?;
                    *cached = Some((engine.clone(), m.clone()));
                    m
                }
            }
        };
        Ok(WasmPlugin { engine: engine.clone(), module, js_source: Some(source), warm: Default::default() })
    }

    /// Start an instance: its host functions and, for JavaScript, the plugin's code.
    fn start(&self, app: &App, slug: &str) -> Result<Warm, String> {
        let limits = wasmtime::StoreLimitsBuilder::new().memory_size(MEMORY_LIMIT).instances(4).tables(16).table_elements(TABLE_LIMIT).build();
        let mut store = Store::new(&self.engine, HostState { limits, app: app as *const App as usize, slug: slug.to_string(), started: std::time::Instant::now(), waited: Default::default() });
        store.limiter(|s| &mut s.limits);
        // File transfers (an upload to S3 through `http`) don't count against the time limit:
        // when the clock runs out, a call that spent part of it on them gets that part back.
        store.epoch_deadline_callback(|s| {
            let d = s.data();
            Ok(match ticks_left(d.started.elapsed(), d.waited, budget()) {
                Some(left) => wasmtime::UpdateDeadline::Continue(left),
                None => wasmtime::UpdateDeadline::Interrupt,
            })
        });
        store.set_epoch_deadline(budget());
        let mut linker: Linker<HostState> = Linker::new(&self.engine);
        linker
            .func_wrap("wp", "host_call", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> wasmtime::Result<i64> {
                let input = read_guest(&mut caller, ptr, len)?;
                let op: serde_json::Value = serde_json::from_slice(&input).unwrap_or(serde_json::Value::Null);
                let app = unsafe { &*(caller.data().app as *const App) };
                let slug = caller.data().slug.clone();
                let asked = std::time::Instant::now();
                let reply = crate::plugins::host_op(app, &slug, &op).to_string();
                if transfer_op(&op) {
                    caller.data_mut().waited += asked.elapsed();
                }
                write_guest(&mut caller, reply.as_bytes())
            })
            .map_err(|e| e.to_string())?;
        linker
            .func_wrap("wp", "log", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> wasmtime::Result<()> {
                // One log line is at most 8 KB.
                let input = read_guest(&mut caller, ptr, len.clamp(0, 8192))?;
                let app = unsafe { &*(caller.data().app as *const App) };
                app.log(&format!("[{}] {}", caller.data().slug, String::from_utf8_lossy(&input)));
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        add_wasi_stubs(&mut linker).map_err(|e| e.to_string())?;
        let instance = linker.instantiate(&mut store, &self.module).map_err(|e| format!("instantiate: {e}"))?;
        let alloc = instance.get_typed_func::<i32, i32>(&mut store, "wp_alloc").map_err(|e| e.to_string())?;
        let call = instance.get_typed_func::<(i32, i32), i64>(&mut store, "wp_call").map_err(|e| e.to_string())?;
        let memory = instance.get_memory(&mut store, "memory").ok_or("no memory export")?;
        if let Some(src) = &self.js_source {
            let init = instance.get_typed_func::<(i32, i32), ()>(&mut store, "wp_init").map_err(|e| e.to_string())?;
            let p = alloc.call(&mut store, src.len() as i32).map_err(|e| format!("wp_alloc: {e}"))?;
            memory.write(&mut store, p as usize, src.as_bytes()).map_err(|e| e.to_string())?;
            init.call(&mut store, (p, src.len() as i32)).map_err(|e| trap_message(&e))?;
        }
        Ok(Warm { last_ctx: 0, store, alloc, call, memory, calls: 0 })
    }

    pub fn call(&self, app: &App, slug: &str, request: &str) -> Result<String, String> {
        // JavaScript: a warm instance when there is one (the SDK and plugin code are loaded once).
        // Other WebAssembly plugins start fresh each call, as before.
        let reuse = self.js_source.is_some();
        let mut w = match reuse.then(|| self.warm.lock().pop()).flatten() {
            Some(w) => w,
            None => self.start(app, slug)?,
        };
        // SAFETY: the pointer is only dereferenced inside host functions, which run during
        // `wp_call` below, while `app` is borrowed by this function.
        let out = Self::invoke(&mut w, app, slug, request);
        if reuse {
            let _ = self.give_back(w, &out);
        }
        out
    }

    /// A call whose request is `base` (a JSON object without its closing brace) plus the context:
    /// a JavaScript copy that received this exact context last time gets `"context_same": true`
    /// instead of it (the SDK keeps the one it has). Other modules always get it.
    pub fn call_with_context(&self, app: &App, slug: &str, base: &str, ctx: &str) -> Result<String, String> {
        if self.js_source.is_none() {
            return self.call(app, slug, &format!("{base},\"context\":{ctx}}}"));
        }
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            ctx.hash(&mut h);
            h.finish() | 1
        };
        let mut w = match self.warm.lock().pop() {
            Some(w) => w,
            None => self.start(app, slug)?,
        };
        let request = if w.last_ctx == hash { format!("{base},\"context_same\":true}}") } else { format!("{base},\"context\":{ctx}}}") };
        let out = Self::invoke(&mut w, app, slug, &request);
        w.last_ctx = if out.is_ok() { hash } else { 0 };
        let _ = self.give_back(w, &out);
        out
    }

    fn invoke(w: &mut Warm, app: &App, slug: &str, request: &str) -> Result<String, String> {
        w.store.data_mut().app = app as *const App as usize;
        w.store.data_mut().slug = slug.to_string();
        w.store.data_mut().started = std::time::Instant::now();
        w.store.data_mut().waited = Default::default();
        w.store.set_epoch_deadline(budget());
        let bytes = request.as_bytes();
        let ptr = w.alloc.call(&mut w.store, bytes.len() as i32).map_err(|e| format!("wp_alloc: {e}"))?;
        w.memory.write(&mut w.store, ptr as usize, bytes).map_err(|e| e.to_string())?;
        let packed = w.call.call(&mut w.store, (ptr, bytes.len() as i32)).map_err(|e| trap_message(&e))?;
        let (rptr, rlen) = ((packed >> 32) as u32 as usize, (packed & 0xffff_ffff) as u32 as usize);
        let mut out = vec![0u8; rlen];
        w.memory.read(&w.store, rptr, &mut out).map_err(|e| format!("reply out of bounds: {e}"))?;
        String::from_utf8(out).map_err(|e| e.to_string())
    }

    /// Back to the pool only after a clean call, while young and small; anything odd starts over.
    /// Whether the copy was kept (or wasn't needed: the pool is full).
    fn give_back(&self, mut w: Warm, out: &Result<String, String>) -> bool {
        w.calls += 1;
        let clean = out.as_ref().is_ok_and(|s| !s.trim_start().starts_with("{\"error\""));
        if clean && w.calls < WARM_CALLS && w.memory.data_size(&w.store) < WARM_MEMORY {
            w.store.data_mut().app = 0;
            let mut pool = self.warm.lock();
            if pool.len() < WARM_KEPT {
                pool.push(w);
            }
            return true;
        }
        false
    }

    /// Loaded copies waiting for calls (JavaScript plugins only).
    /// Drop the loaded copies: the next call loads the plugin's code afresh.
    pub fn drop_copies(&self) {
        self.warm.lock().clear();
    }

    pub fn ready_copies(&self) -> Option<usize> {
        self.js_source.is_some().then(|| self.warm.lock().len())
    }

    /// Start one copy and run the plugin's code (a `describe` call) so it is ready for a visitor.
    pub fn prewarm(&self, app: &App, slug: &str) -> Result<(), String> {
        if self.js_source.is_none() {
            return Ok(());
        }
        let mut w = self.start(app, slug)?;
        let out = Self::invoke(&mut w, app, slug, r#"{"kind":"describe","hook":"","args":[],"context":{}}"#);
        out.as_ref().map_err(|e| e.clone())?;
        if !self.give_back(w, &out) {
            return Err(format!("the loaded copy can't be reused (it answered with an error, or uses {} MB or more)", WARM_MEMORY >> 20));
        }
        Ok(())
    }
}

/// A JavaScript syntax check in the sandbox's own engine, so it works without Node: the source
/// is parsed as a function body and never run. The error and its line (0: unknown), or None when
/// it parses.
pub fn check_js_syntax(source: &str) -> Option<(usize, String)> {
    // A `#!/usr/bin/env node` first line is fine for Node, not inside a function: blanked (the
    // line count stays the same).
    let unshebanged;
    let source = if source.starts_with("#!") {
        unshebanged = format!("//{}", &source[2..]);
        unshebanged.as_str()
    } else {
        source
    };
    static ENGINE: std::sync::LazyLock<Engine> = std::sync::LazyLock::new(engine);
    let run = || -> Result<String, String> {
        // Its own copy: the plugins' kept module (JS_MODULE) stays theirs.
        static MODULE: parking_lot::Mutex<Option<Module>> = parking_lot::Mutex::new(None);
        let module = {
            let mut cached = MODULE.lock();
            match cached.as_ref() {
                Some(m) => m.clone(),
                None => {
                    let m = compile_cached(&ENGINE, JS_RUNTIME).map_err(|e| format!("JavaScript runtime: {e}"))?;
                    *cached = Some(m.clone());
                    m
                }
            }
        };
        let limits = wasmtime::StoreLimitsBuilder::new().memory_size(MEMORY_LIMIT).instances(4).tables(16).table_elements(TABLE_LIMIT).build();
        let mut store = Store::new(&*ENGINE, HostState { limits, app: 0, slug: String::new(), started: std::time::Instant::now(), waited: Default::default() });
        store.limiter(|s| &mut s.limits);
        store.set_epoch_deadline(budget());
        let mut linker: Linker<HostState> = Linker::new(&ENGINE);
        // Nothing runs, so the plugin's host functions are never reached.
        linker.func_wrap("wp", "host_call", |_: Caller<'_, HostState>, _: i32, _: i32| -> i64 { 0 }).map_err(|e| e.to_string())?;
        linker.func_wrap("wp", "log", |_: Caller<'_, HostState>, _: i32, _: i32| {}).map_err(|e| e.to_string())?;
        add_wasi_stubs(&mut linker).map_err(|e| e.to_string())?;
        let instance = linker.instantiate(&mut store, &module).map_err(|e| format!("instantiate: {e}"))?;
        let alloc = instance.get_typed_func::<i32, i32>(&mut store, "wp_alloc").map_err(|e| e.to_string())?;
        let check = instance.get_typed_func::<(i32, i32), i64>(&mut store, "wp_check").map_err(|e| e.to_string())?;
        let memory = instance.get_memory(&mut store, "memory").ok_or("no memory export")?;
        let p = alloc.call(&mut store, source.len() as i32).map_err(|e| format!("wp_alloc: {e}"))?;
        memory.write(&mut store, p as usize, source.as_bytes()).map_err(|e| e.to_string())?;
        let packed = check.call(&mut store, (p, source.len() as i32)).map_err(|e| trap_message(&e))?;
        let (rptr, rlen) = ((packed >> 32) as u32 as usize, (packed & 0xffff_ffff) as u32 as usize);
        let mut out = vec![0u8; rlen];
        memory.read(&store, rptr, &mut out).map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    };
    match run() {
        Ok(msg) if msg.is_empty() => None,
        Ok(msg) => {
            let text = msg.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
            // The stack names `<input>:LINE:COL`, counted in the Function wrapper (two lines
            // before the body).
            let line = msg.find("<input>:").and_then(|i| msg[i + 8..].split(':').next()?.trim().parse::<usize>().ok()).map(|l| l.saturating_sub(2)).unwrap_or(0);
            let lines = source.lines().count();
            if line > lines {
                Some((lines, format!("SyntaxError at the end of the file ({text}): a block, bracket, string or comment isn't closed")))
            } else {
                Some((line, format!("SyntaxError: {text}")))
            }
        }
        // The check itself couldn't run: say nothing rather than report a false error.
        Err(_) => None,
    }
}

/// A sandboxed plugin split into files (`require('./lib/orders.js')`): its own `.js` and `.json`
/// files go into one script with a small CommonJS loader, so `require` of a relative path works
/// as in Node. Done once when the plugin loads; calls cost the same. A plugin that requires
/// nothing of its own runs exactly as written.
/// The files a sandboxed plugin's entry reaches through relative `require()`, paths relative to
/// the plugin folder; and requires that point at no file (path, from, line).
pub struct Reach {
    pub files: Vec<(String, String)>,
    pub missing: Vec<(String, String, usize)>,
}

/// `from` (a file) + `p` (`./x`, `../y/z`) → a plugin path, if it stays inside the plugin.
fn join_rel(from: &str, p: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

pub fn reachable(root: &Path, entry: &str, entry_source: String) -> Result<Reach, String> {
    static REQ: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"require\(\s*['"](\.\.?/[^'"]+)['"]\s*\)"#).unwrap());
    if entry.split('/').any(|s| s == ".." || s.is_empty()) || entry.starts_with('/') {
        return Err(format!("The plugin's entry “{entry}” must be a file inside the plugin folder."));
    }
    let mut files: Vec<(String, String)> = Vec::new();
    let mut missing = Vec::new();
    let mut queue = vec![(entry.to_string(), entry_source)];
    let mut total = 0usize;
    while let Some((rel, text)) = queue.pop() {
        if files.iter().any(|(f, _)| *f == rel) {
            continue;
        }
        total += text.len();
        if files.len() >= 500 || total > 8 << 20 {
            return Err("The plugin's JavaScript is too big for the sandbox (at most 500 files, 8 MB).".into());
        }
        if rel.ends_with(".js") || rel.ends_with(".mjs") || rel.ends_with(".cjs") {
            for (i, line) in text.lines().enumerate() {
                for c in REQ.captures_iter(line) {
                    let Some(base) = join_rel(&rel, &c[1]) else {
                        missing.push((c[1].to_string(), rel.clone(), i + 1));
                        continue;
                    };
                    let found = [base.clone(), format!("{base}.js"), format!("{base}.json"), format!("{base}/index.js")].into_iter().find(|cand| {
                        let p = root.join(cand);
                        !cand.is_empty() && p.is_file() && std::fs::symlink_metadata(&p).is_ok_and(|m| !m.file_type().is_symlink())
                    });
                    match found {
                        Some(f) if !files.iter().any(|(x, _)| *x == f) && !queue.iter().any(|(x, _)| *x == f) => {
                            let t = std::fs::read_to_string(root.join(&f)).map_err(|e| format!("{f}: {e}"))?;
                            queue.push((f, t));
                        }
                        Some(_) => {}
                        None => missing.push((c[1].to_string(), rel.clone(), i + 1)),
                    }
                }
            }
        }
        files.push((rel, text));
    }
    files.sort();
    Ok(Reach { files, missing })
}

pub fn bundle(root: &Path, entry: &str, source: String) -> Result<String, String> {
    static RELATIVE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"require\(\s*['"]\.\.?/"#).unwrap());
    if !RELATIVE.is_match(&source) {
        return Ok(source);
    }
    let files = reachable(root, entry, source)?.files;
    let main = entry.to_string();
    let mut out = String::from("(function () {\nconst __files = {\n");
    for (rel, text) in &files {
        let key = serde_json::to_string(rel).unwrap_or_default();
        if rel.ends_with(".json") {
            let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("{rel}: {e}"))?;
            out.push_str(&format!("{key}: function (module) {{ module.exports = {v}; }},\n"));
        } else {
            out.push_str(&format!("{key}: function (module, exports, require) {{\n{text}\n}},\n"));
        }
    }
    out.push_str(
        r#"};
const __cache = {};
const __sdk = globalThis.require;
function __norm(parts) { const out = []; for (const p of parts) { if (p === '' || p === '.') continue; if (p === '..') out.pop(); else out.push(p); } return out.join('/'); }
function __resolve(from, p) {
  const n = __norm(from.split('/').slice(0, -1).concat(p.split('/')));
  for (const c of [n, n + '.js', n + '.json', n + '/index.js']) if (Object.prototype.hasOwnProperty.call(__files, c)) return c;
  return null;
}
function __load(name) {
  if (__cache[name]) return __cache[name].exports;
  const m = { exports: {} };
  __cache[name] = m;
  __files[name](m, m.exports, (p) => __require(name, p));
  return m.exports;
}
function __require(from, p) {
  p = String(p);
  if (p.startsWith('./') || p.startsWith('../')) {
    const n = __resolve(from, p);
    if (n === null) throw new Error('require(' + JSON.stringify(p) + ') in ' + from + ': no such file in the plugin');
    return __load(n);
  }
  return __sdk(p);
}
"#,
    );
    out.push_str(&format!("__load({});\n}})();\n", serde_json::to_string(&main).unwrap_or_default()));
    Ok(out)
}

fn read_guest(caller: &mut Caller<'_, HostState>, ptr: i32, len: i32) -> wasmtime::Result<Vec<u8>> {
    let mem = match caller.get_export("memory") {
        Some(Extern::Memory(m)) => m,
        _ => return Err(wasmtime::Error::msg("guest has no memory")),
    };
    // Check the range against the guest's memory before allocating (len can claim 2 GiB).
    let (start, len) = (ptr as u32 as usize, len.max(0) as usize);
    if start.checked_add(len).is_none_or(|end| end > mem.data_size(&*caller)) {
        return Err(wasmtime::Error::msg("out of bounds memory access"));
    }
    let mut buf = vec![0u8; len];
    mem.read(&*caller, start, &mut buf)?;
    Ok(buf)
}

fn write_guest(caller: &mut Caller<'_, HostState>, data: &[u8]) -> wasmtime::Result<i64> {
    let alloc = match caller.get_export("wp_alloc") {
        Some(Extern::Func(f)) => f.typed::<i32, i32>(&*caller)?,
        _ => return Err(wasmtime::Error::msg("guest has no wp_alloc")),
    };
    let ptr = alloc.call(&mut *caller, data.len() as i32)?;
    let mem = match caller.get_export("memory") {
        Some(Extern::Memory(m)) => m,
        _ => return Err(wasmtime::Error::msg("guest has no memory")),
    };
    mem.write(&mut *caller, ptr as usize, data)?;
    Ok(((ptr as u32 as i64) << 32) | data.len() as i64)
}

/// The few WASI functions the QuickJS module imports. No files, network or environment: the
/// clock and random numbers work, stdout/stderr go to the site log (capped), the rest fail.
fn add_wasi_stubs(linker: &mut Linker<HostState>) -> wasmtime::Result<()> {
    const W: &str = "wasi_snapshot_preview1";
    const EBADF: i32 = 8;
    fn memory(caller: &mut Caller<'_, HostState>) -> wasmtime::Result<wasmtime::Memory> {
        match caller.get_export("memory") {
            Some(Extern::Memory(m)) => Ok(m),
            _ => Err(wasmtime::Error::msg("guest has no memory")),
        }
    }
    linker.func_wrap(W, "random_get", |mut c: Caller<'_, HostState>, buf: i32, len: i32| -> wasmtime::Result<i32> {
        // Check against the guest's memory before allocating anything on the host.
        let size = memory(&mut c)?.data_size(&c) as u64;
        if len < 0 || buf < 0 || buf as u64 + len as u64 > size {
            return Ok(28); // EINVAL
        }
        let mut bytes = vec![0u8; len as usize];
        rand::Rng::fill(&mut rand::thread_rng(), &mut bytes[..]);
        memory(&mut c)?.write(&mut c, buf as usize, &bytes)?;
        Ok(0)
    })?;
    linker.func_wrap(W, "clock_time_get", |mut c: Caller<'_, HostState>, _id: i32, _precision: i64, out: i32| -> wasmtime::Result<i32> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
        memory(&mut c)?.write(&mut c, out as usize, &nanos.to_le_bytes())?;
        Ok(0)
    })?;
    linker.func_wrap(W, "environ_sizes_get", |mut c: Caller<'_, HostState>, count: i32, size: i32| -> wasmtime::Result<i32> {
        let m = memory(&mut c)?;
        m.write(&mut c, count as usize, &0u32.to_le_bytes())?;
        m.write(&mut c, size as usize, &0u32.to_le_bytes())?;
        Ok(0)
    })?;
    linker.func_wrap(W, "environ_get", |_: Caller<'_, HostState>, _: i32, _: i32| -> i32 { 0 })?;
    linker.func_wrap(W, "fd_close", |_: Caller<'_, HostState>, _: i32| -> i32 { EBADF })?;
    linker.func_wrap(W, "fd_fdstat_get", |_: Caller<'_, HostState>, _: i32, _: i32| -> i32 { EBADF })?;
    linker.func_wrap(W, "fd_seek", |_: Caller<'_, HostState>, _: i32, _: i64, _: i32, _: i32| -> i32 { EBADF })?;
    linker.func_wrap(W, "fd_write", |mut c: Caller<'_, HostState>, fd: i32, iovs: i32, n: i32, written: i32| -> wasmtime::Result<i32> {
        if fd != 1 && fd != 2 {
            return Ok(EBADF);
        }
        let m = memory(&mut c)?;
        let mut text = Vec::new();
        let mut total = 0u32;
        for i in 0..n.clamp(0, 64) {
            let mut iov = [0u8; 8];
            m.read(&c, (iovs + i * 8) as usize, &mut iov)?;
            let (ptr, len) = (u32::from_le_bytes(iov[..4].try_into().unwrap()), u32::from_le_bytes(iov[4..].try_into().unwrap()));
            if text.len() < 4096 {
                let mut buf = vec![0u8; (len as usize).min(4096 - text.len())];
                m.read(&c, ptr as usize, &mut buf)?;
                text.extend_from_slice(&buf);
            }
            total = total.saturating_add(len);
        }
        m.write(&mut c, written as usize, &total.to_le_bytes())?;
        let line = String::from_utf8_lossy(&text).trim().to_string();
        if !line.is_empty() {
            let app = unsafe { &*(c.data().app as *const App) };
            app.log(&format!("[{}] {line}", c.data().slug));
        }
        Ok(0)
    })?;
    linker.func_wrap(W, "proc_exit", |_: Caller<'_, HostState>, code: i32| -> wasmtime::Result<()> { Err(wasmtime::Error::msg(format!("the plugin exited ({code})"))) })?;
    Ok(())
}

/// One readable line for a stopped call (instead of a wasm backtrace).
fn trap_message(e: &wasmtime::Error) -> String {
    match e.downcast_ref::<wasmtime::Trap>() {
        Some(wasmtime::Trap::OutOfFuel | wasmtime::Trap::Interrupt) => "stopped: the call took too long (it used up its time budget; look for an endless loop)".into(),
        Some(wasmtime::Trap::UnreachableCodeReached) => "stopped: the plugin crashed or ran out of memory (64 MB per call)".into(),
        Some(t) => format!("stopped: {t}"),
        None => format!("stopped: {}", e.root_cause().to_string().lines().next().unwrap_or("error")),
    }
}

#[cfg(test)]
mod load_tests {
    use super::*;

    /// A fresh copy (none warm yet): what the plugin registers after an awaited read at load is
    /// in its first describe.
    #[test]
    fn first_describe_has_registrations_made_after_an_await() {
        let app = crate::testsite::site("wasm-late-register");
        let dir = std::env::temp_dir().join(format!("rp-late-register-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = dir.join("plugin.js");
        std::fs::write(
            &entry,
            "const wp = require('rustpress')();\n\
             (async () => {\n\
               for (const name of ['blogname', 'blogdescription', 'siteurl', 'home', 'admin_email']) await wp.getOption(name);\n\
               wp.registerTaxonomy('pa_color', ['product']); wp.registerPostType('late_type', {});\n\
               wp.addFilter('late_filter', (v) => v); wp.registerRestRoute('late/v1', '/x', { callback: () => 1 });\n\
             })();\n\
             wp.run();",
        )
        .unwrap();
        let p = WasmPlugin::load_js(&engine(), &entry).unwrap();
        let mut w = p.start(&app, "late-register").unwrap();
        let out = WasmPlugin::invoke(&mut w, &app, "late-register", r#"{"kind":"describe","hook":"","args":[],"context":{}}"#).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["result"]["taxonomies"][0]["name"], "pa_color", "{out}");
        assert_eq!(v["result"]["post_types"][0]["name"], "late_type", "{out}");
        assert_eq!(v["result"]["filters"][0]["hook"], "late_filter", "{out}");
        assert_eq!(v["result"]["routes"][0]["namespace"], "late/v1", "{out}");
    }

    /// A call that spent 50 s uploading a file and ran 2 s keeps going; one that ran its whole
    /// budget is stopped, and transfers never add more than MAX_TRANSFER_WAIT. Only file
    /// transfers count as waits: nested hooks and other core calls are charged to the plugin.
    #[test]
    fn file_transfers_dont_count_against_the_time_limit() {
        let s = std::time::Duration::from_secs;
        let budget = 1000; // 10 s
        assert_eq!(ticks_left(s(52), s(50), budget), Some(800));
        assert_eq!(ticks_left(s(10), s(0), budget), None, "an endless loop is still stopped");
        assert_eq!(ticks_left(s(70), s(55), budget), None);
        assert_eq!(ticks_left(s(3), s(5), budget), Some(1000), "never more than the budget");
        assert_eq!(ticks_left(s(1811), s(5000), budget), None, "transfers add 30 minutes at most");
        let op = |v: serde_json::Value| transfer_op(&v);
        assert!(op(serde_json::json!({"op": "http", "body_upload": "2026/12/a.jpg"})));
        assert!(op(serde_json::json!({"op": "hash", "upload": "2026/12/a.jpg"})));
        assert!(!op(serde_json::json!({"op": "http", "url": "https://x"})));
        assert!(!op(serde_json::json!({"op": "do_action", "hook": "x", "include_self": true})));
        assert!(!op(serde_json::json!({"op": "apply_filters", "hook": "x"})));
    }

    #[test]
    fn syntax_checked_without_running() {
        assert_eq!(check_js_syntax("const wp = require('rustpress')();\nwp.run();\n"), None);
        // Never run: an endless loop parses fine and returns at once.
        assert_eq!(check_js_syntax("while (true) {}"), None);
        assert_eq!(check_js_syntax("#!/usr/bin/env node\nwp.run();\n"), None, "a shebang line is fine");
        assert_eq!(check_js_syntax("#!/usr/bin/env node\nlet = ;\n").map(|(l, _)| l), Some(2), "line numbers kept");
        // The closing brace sits inside a line comment: the block never ends.
        let (line, e) = check_js_syntax("function f() {\n  // a comment }\n  return 1;\n").expect("unterminated block");
        assert!(e.contains("end of the file") && line == 3, "{line} {e}");
        let (line, e) = check_js_syntax("const ok = 1;\nconst a = ;\n").unwrap();
        assert!(line == 2 && e.starts_with("SyntaxError"), "{line} {e}");
    }
}
