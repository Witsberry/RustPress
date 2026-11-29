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

use crate::app::App;
use std::path::Path;
use wasmtime::{Caller, Config, Engine, Extern, Linker, Module, Store};

const FUEL_PER_CALL: u64 = 2_000_000_000;

pub fn engine() -> Engine {
    let mut c = Config::new();
    c.consume_fuel(true);
    Engine::new(&c).expect("wasmtime engine")
}

pub struct WasmPlugin {
    engine: Engine,
    module: Module,
}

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
        let module = Module::new(engine, &bytes).map_err(|e| format!("invalid WebAssembly module: {e}"))?;
        for export in ["memory", "wp_alloc", "wp_call"] {
            if module.get_export(export).is_none() {
                return Err(format!("WebAssembly plugin must export `{export}`"));
            }
        }
        Ok(WasmPlugin { engine: engine.clone(), module })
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
        let instance = linker.instantiate(&mut store, &self.module).map_err(|e| format!("instantiate: {e}"))?;
        let alloc = instance.get_typed_func::<i32, i32>(&mut store, "wp_alloc").map_err(|e| e.to_string())?;
        let call = instance.get_typed_func::<(i32, i32), i64>(&mut store, "wp_call").map_err(|e| e.to_string())?;
        let memory = instance.get_memory(&mut store, "memory").ok_or("no memory export")?;
        let bytes = request.as_bytes();
        let ptr = alloc.call(&mut store, bytes.len() as i32).map_err(|e| format!("wp_alloc: {e}"))?;
        memory.write(&mut store, ptr as usize, bytes).map_err(|e| e.to_string())?;
        let packed = call.call(&mut store, (ptr, bytes.len() as i32)).map_err(|e| format!("wp_call trapped: {e}"))?;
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
