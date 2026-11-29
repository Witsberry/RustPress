//! Compile a Rust plugin project to WebAssembly on the server, so agents can build WASM plugins
//! without anyone running cargo by hand. `check_project` calls it for projects whose plugin.json
//! says `"runtime": "wasm"` and that have Rust sources.
//!
//! Compiling runs code on the server (build scripts, procedural macros) and macros can read files,
//! so the build is fenced:
//! * the Cargo.toml used is written here, not taken from the project: package settings, the
//!   RustPress SDK and only allow-listed crates.io dependencies (no git, path or build deps);
//! * only `src/**/*.rs` is copied into a clean build folder; `build.rs` is refused;
//! * sources may not use `include_str!`, `include_bytes!`, `include!`, `env!`, `option_env!` or
//!   `#[path]`, which would pull server files or settings into the plugin;
//! * cargo runs with a cleared environment and a time limit.
//! The resulting module is loaded once to check it has the exports plugins need.

use crate::app::App;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// crates.io dependencies a plugin may use (all widely used; their build code is trusted).
const ALLOWED: &[&str] = &["serde", "serde_json", "once_cell", "regex"];
const TARGET: &str = "wasm32-unknown-unknown";
const TIME_LIMIT: Duration = Duration::from_secs(600);

/// Whether this project is a Rust → WebAssembly plugin.
pub fn is_rust_wasm(dir: &Path) -> bool {
    let manifest: serde_json::Value = std::fs::read_to_string(dir.join("plugin.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    manifest["runtime"] == "wasm" && dir.join("Cargo.toml").is_file() && dir.join("src/lib.rs").is_file()
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// cargo, from PATH or rustup's usual place.
fn cargo() -> Option<PathBuf> {
    crate::ai::which("cargo").map(PathBuf::from).or_else(|| home().map(|h| h.join(".cargo/bin").join(if cfg!(windows) { "cargo.exe" } else { "cargo" })).filter(|p| p.is_file()))
}

const INSTALL_HELP: &str = "To build WebAssembly plugins on this server, install Rust for the user RustPress runs as (https://rustup.rs: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`) and the WebAssembly target (`rustup target add wasm32-unknown-unknown`). Or build the plugin elsewhere and upload plugin.wasm.";

/// The dependencies RustPress allows, taken from the project's Cargo.toml.
fn dependencies(manifest: &toml::Table) -> Result<toml::Table, String> {
    for forbidden in ["build-dependencies", "patch", "replace", "target"] {
        if manifest.contains_key(forbidden) {
            return Err(format!("Cargo.toml: [{forbidden}] isn't allowed in plugins built on the server."));
        }
    }
    if manifest.get("package").and_then(|p| p.get("build")).is_some() {
        return Err("Cargo.toml: a build script isn't allowed in plugins built on the server.".into());
    }
    let mut out = toml::Table::new();
    let deps = manifest.get("dependencies").and_then(|d| d.as_table()).cloned().unwrap_or_default();
    for (name, spec) in deps {
        if name == "wp-plugin" {
            continue; // the SDK; its path is set by the build
        }
        if !ALLOWED.contains(&name.as_str()) {
            return Err(format!("Dependency “{name}” isn't allowed for plugins built on the server. Allowed: the RustPress SDK (wp-plugin), {}.", ALLOWED.join(", ")));
        }
        match &spec {
            toml::Value::String(_) => {}
            toml::Value::Table(t) if t.keys().all(|k| ["version", "features", "default-features"].contains(&k.as_str())) && t.contains_key("version") => {}
            _ => return Err(format!("Dependency “{name}”: give a version (with optional features); git and path dependencies aren't allowed.")),
        }
        out.insert(name, spec);
    }
    Ok(out)
}

/// Refuse sources that would read server files or settings at compile time.
fn check_sources(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let re = regex::Regex::new(r"\b(include_str|include_bytes|include|env|option_env)\s*!|#\s*\[\s*path\s*=").unwrap();
    let mut out = Vec::new();
    for (rel, size) in crate::ai::workspace::walk(&dir.join("src"), 500) {
        if !rel.ends_with(".rs") {
            continue;
        }
        if size > 1_000_000 {
            return Err(format!("src/{rel} is too large."));
        }
        let text = std::fs::read_to_string(dir.join("src").join(&rel)).map_err(|e| e.to_string())?;
        if let Some((i, line)) = text.lines().enumerate().find(|(_, l)| re.is_match(l) && !l.trim_start().starts_with("//")) {
            return Err(format!("src/{rel}:{}: `{}` isn't allowed in plugins built on the server (it reads files or settings while compiling). Put the data in the source or in an option.", i + 1, line.trim()));
        }
        out.push((rel, text));
    }
    if dir.join("build.rs").exists() {
        return Err("build.rs isn't allowed in plugins built on the server.".into());
    }
    Ok(out)
}

/// Build the project; on success `plugin.wasm` is up to date in the project folder.
pub fn build(app: &App, dir: &Path) -> Result<String, String> {
    let cargo = cargo().ok_or_else(|| format!("Rust isn't installed on this server. {INSTALL_HELP}"))?;
    let text = std::fs::read_to_string(dir.join("Cargo.toml")).map_err(|e| format!("Cargo.toml: {e}"))?;
    let manifest: toml::Table = text.parse().map_err(|e| format!("Cargo.toml: {e}"))?;
    let deps = dependencies(&manifest)?;
    let sources = check_sources(dir)?;
    let project = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "plugin".into());
    let crate_name = format!("rp_plugin_{}", project.replace('-', "_"));

    let base = crate::ai::ai_dir(app).join("build");
    let src_dir = base.join("src").join(&project);
    let _ = std::fs::remove_dir_all(&src_dir);
    for (rel, text) in &sources {
        let p = src_dir.join("src").join(rel);
        std::fs::create_dir_all(p.parent().unwrap_or(&src_dir)).map_err(|e| e.to_string())?;
        std::fs::write(&p, text).map_err(|e| e.to_string())?;
    }
    let sdk = app.cfg.root.join("sdk/rust");
    if !sdk.join("Cargo.toml").is_file() {
        return Err("The Rust SDK is missing (sdk/rust); restart the server to restore it.".into());
    }
    let mut deps = deps;
    let mut sdk_dep = toml::Table::new();
    sdk_dep.insert("path".into(), toml::Value::String(sdk.to_string_lossy().to_string()));
    deps.insert("wp-plugin".into(), toml::Value::Table(sdk_dep));
    let cargo_toml = toml::toml! {
        [package]
        name = "plugin"
        version = "0.1.0"
        edition = "2021"
        publish = false

        [lib]
        crate-type = ["cdylib"]
        path = "src/lib.rs"

        [profile.release]
        opt-level = "s"
        lto = true
        codegen-units = 1
        panic = "abort"
        strip = true

        [workspace]
    };
    let mut cargo_toml = cargo_toml;
    if let Some(toml::Value::Table(p)) = cargo_toml.get_mut("package") {
        p.insert("name".into(), toml::Value::String(crate_name.clone()));
    }
    cargo_toml.insert("dependencies".into(), toml::Value::Table(deps));
    let cargo_toml = toml::to_string(&cargo_toml).map_err(|e| e.to_string())?;
    std::fs::write(src_dir.join("Cargo.toml"), cargo_toml).map_err(|e| e.to_string())?;
    // Reuse the lock file from the last successful build of this project, for repeatable builds.
    if let Ok(lock) = std::fs::read(dir.join("Cargo.lock")) {
        let _ = std::fs::write(src_dir.join("Cargo.lock"), lock);
    }

    let target_dir = base.join("target");
    let mut cmd = Command::new(&cargo);
    cmd.args(["build", "--release", "--target", TARGET, "--message-format", "short", "--manifest-path"])
        .arg(src_dir.join("Cargo.toml"))
        .current_dir(&src_dir)
        .env_clear()
        .env("CARGO_TARGET_DIR", &target_dir)
        .env("CARGO_TERM_COLOR", "never")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for k in ["PATH", "HOME", "USERPROFILE", "CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN", "SYSTEMROOT", "TEMP", "TMP", "TMPDIR"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let started = Instant::now();
    let mut child = cmd.spawn().map_err(|e| format!("Could not run cargo: {e}"))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            use std::io::Read;
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let status = loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            break st;
        }
        if started.elapsed() > TIME_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The build took longer than 10 minutes and was stopped.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let log = reader.join().unwrap_or_default();
    if !status.success() {
        if log.contains("wasm32-unknown-unknown") && (log.contains("may not be installed") || log.contains("can't find crate for `core`") || log.contains("target may not be installed")) {
            return Err(format!("The WebAssembly target isn't installed. Run `rustup target add wasm32-unknown-unknown` as the user RustPress runs as. {INSTALL_HELP}"));
        }
        // Compiler messages, paths shortened to the project's.
        let shown: Vec<String> = log
            .lines()
            .filter(|l| l.contains("error") || l.contains("warning: unused") || l.starts_with("  ") || l.contains("-->"))
            .map(|l| l.replace(&format!("{}/", src_dir.display()), ""))
            .take(60)
            .collect();
        return Err(format!("The Rust build failed:\n{}", if shown.is_empty() { log.chars().rev().take(3000).collect::<String>().chars().rev().collect() } else { shown.join("\n") }));
    }
    let wasm = target_dir.join(TARGET).join("release").join(format!("{crate_name}.wasm"));
    let bytes = std::fs::read(&wasm).map_err(|e| format!("The build produced no module: {e}"))?;
    let out = dir.join("plugin.wasm");
    std::fs::write(&out, &bytes).map_err(|e| e.to_string())?;
    if let Ok(lock) = std::fs::read(src_dir.join("Cargo.lock")) {
        let _ = std::fs::write(dir.join("Cargo.lock"), lock);
    }
    // Make sure the core can load it.
    crate::plugins::wasm::WasmPlugin::load(&crate::plugins::wasm::engine(), &out)?;
    // Point plugin.json at the module.
    let mp = dir.join("plugin.json");
    if let Ok(mut m) = std::fs::read_to_string(&mp).map_err(|_| ()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|_| ())) {
        if m["entry"] != "plugin.wasm" {
            m["entry"] = serde_json::json!("plugin.wasm");
            let _ = std::fs::write(&mp, serde_json::to_string_pretty(&m).unwrap_or_default());
        }
    }
    Ok(format!("Built plugin.wasm ({} KB) in {:.0}s.", bytes.len() / 1024, started.elapsed().as_secs_f32()))
}
