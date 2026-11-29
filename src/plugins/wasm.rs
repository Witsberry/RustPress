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

const FUEL_PER_CALL: u64 = 2_000_000_000;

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

pub fn engine() -> Engine {
    let mut c = Config::new();
    c.consume_fuel(true);
    Engine::new(&c).expect("wasmtime engine")
}

pub struct WasmPlugin {
    engine: Engine,
    module: Module,
    /// JavaScript source handed to the QuickJS module before each call.
    js_source: Option<String>,
}

/// QuickJS compiled to WebAssembly, for `"runtime": "js"` plugins.
const JS_RUNTIME: &[u8] = include_bytes!("../../bundled/js-runtime.wasm");
/// The compiled QuickJS module (compiling takes a moment, so it's done once per engine).
static JS_MODULE: parking_lot::Mutex<Option<(Engine, Module)>> = parking_lot::Mutex::new(None);

/// The most memory one call may use (a fresh instance per call, so nothing builds up between calls).
const MEMORY_LIMIT: usize = 64 << 20;

struct HostState {
    limits: wasmtime::StoreLimits,
    /// Address of the App for the duration of one call (see SAFETY note in `call`).
    app: usize,
    slug: String,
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
        Ok(WasmPlugin { engine: engine.clone(), module, js_source: None })
    }

    /// A JavaScript plugin: its source runs inside the embedded QuickJS module.
    pub fn load_js(engine: &Engine, path: &Path) -> Result<WasmPlugin, String> {
        let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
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
        Ok(WasmPlugin { engine: engine.clone(), module, js_source: Some(source) })
    }

    pub fn call(&self, app: &App, slug: &str, request: &str) -> Result<String, String> {
        // SAFETY: the pointer is only dereferenced inside host functions, which run during
        // `wp_call` below, while `app` is borrowed by this function.
        let limits = wasmtime::StoreLimitsBuilder::new().memory_size(MEMORY_LIMIT).instances(4).tables(16).build();
        let mut store = Store::new(&self.engine, HostState { limits, app: app as *const App as usize, slug: slug.to_string() });
        store.limiter(|s| &mut s.limits);
        store.set_fuel(FUEL_PER_CALL).map_err(|e| e.to_string())?;
        let mut linker: Linker<HostState> = Linker::new(&self.engine);
        linker
            .func_wrap("wp", "host_call", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> wasmtime::Result<i64> {
                let input = read_guest(&mut caller, ptr, len)?;
                let op: serde_json::Value = serde_json::from_slice(&input).unwrap_or(serde_json::Value::Null);
                let app = unsafe { &*(caller.data().app as *const App) };
                let slug = caller.data().slug.clone();
                let reply = crate::plugins::host_op(app, &slug, &op).to_string();
                write_guest(&mut caller, reply.as_bytes())
            })
            .map_err(|e| e.to_string())?;
        linker
            .func_wrap("wp", "log", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> wasmtime::Result<()> {
                let input = read_guest(&mut caller, ptr, len)?;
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
        let bytes = request.as_bytes();
        let ptr = alloc.call(&mut store, bytes.len() as i32).map_err(|e| format!("wp_alloc: {e}"))?;
        memory.write(&mut store, ptr as usize, bytes).map_err(|e| e.to_string())?;
        let packed = call.call(&mut store, (ptr, bytes.len() as i32)).map_err(|e| trap_message(&e))?;
        let (rptr, rlen) = ((packed >> 32) as u32 as usize, (packed & 0xffff_ffff) as u32 as usize);
        let mut out = vec![0u8; rlen];
        memory.read(&store, rptr, &mut out).map_err(|e| format!("reply out of bounds: {e}"))?;
        String::from_utf8(out).map_err(|e| e.to_string())
    }
}

fn read_guest(caller: &mut Caller<'_, HostState>, ptr: i32, len: i32) -> wasmtime::Result<Vec<u8>> {
    let mem = match caller.get_export("memory") {
        Some(Extern::Memory(m)) => m,
        _ => return Err(wasmtime::Error::msg("guest has no memory")),
    };
    let mut buf = vec![0u8; len.max(0) as usize];
    mem.read(&*caller, ptr as usize, &mut buf)?;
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
        Some(wasmtime::Trap::OutOfFuel) => "stopped: the call took too long (it used up its time budget; look for an endless loop)".into(),
        Some(wasmtime::Trap::UnreachableCodeReached) => "stopped: the plugin crashed or ran out of memory (64 MB per call)".into(),
        Some(t) => format!("stopped: {t}"),
        None => format!("stopped: {}", e.root_cause().to_string().lines().next().unwrap_or("error")),
    }
}
