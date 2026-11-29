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

/// Identifiers that read files or settings while compiling. They are refused wherever they
/// appear as code (also behind `use … as …`, raw identifiers or macro arguments), not only as
/// `name!(…)`, so renaming or passing them through a macro doesn't get around the rule.
const BANNED: &[&str] = &["include", "include_str", "include_bytes", "env", "option_env"];

/// Problems in Rust source: banned identifiers, and `path` inside any attribute (`#[path]`,
/// `#[cfg_attr(…, path = …)]`). Comments and string/char literals are skipped by a small lexer.
fn scan_rust(text: &str) -> Option<(usize, String)> {
    let b: Vec<char> = text.chars().collect();
    let (mut i, mut line) = (0usize, 1usize);
    // Attribute nesting: Some(depth) while inside #[ … ] / #![ … ].
    let mut attr: Option<usize> = None;
    let ident_start = |c: char| c == '_' || c.is_alphabetic();
    let ident_char = |c: char| c == '_' || c.is_alphanumeric();
    while i < b.len() {
        let c = b[i];
        match c {
            '\n' => {
                line += 1;
                i += 1;
            }
            '/' if b.get(i + 1) == Some(&'/') => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
            '/' if b.get(i + 1) == Some(&'*') => {
                let mut depth = 0;
                while i < b.len() {
                    if b[i] == '/' && b.get(i + 1) == Some(&'*') {
                        depth += 1;
                        i += 2;
                    } else if b[i] == '*' && b.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        if b[i] == '\n' {
                            line += 1;
                        }
                        i += 1;
                    }
                }
            }
            '"' => {
                i += 1;
                while i < b.len() && b[i] != '"' {
                    if b[i] == '\\' {
                        i += 1;
                    }
                    if b.get(i) == Some(&'\n') {
                        line += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            '\'' => {
                // A char literal ('a', '\n', '\u{..}') or a lifetime ('a).
                if b.get(i + 1) == Some(&'\\') {
                    i += 2;
                    while i < b.len() && b[i] != '\'' {
                        i += 1;
                    }
                    i += 1;
                } else if b.get(i + 2) == Some(&'\'') {
                    i += 3;
                } else {
                    i += 1;
                }
            }
            '#' if attr.is_none() && (b.get(i + 1) == Some(&'[') || (b.get(i + 1) == Some(&'!') && b.get(i + 2) == Some(&'['))) => {
                i += if b[i + 1] == '!' { 3 } else { 2 };
                attr = Some(1);
            }
            '[' if attr.is_some() => {
                attr = attr.map(|d| d + 1);
                i += 1;
            }
            ']' if attr.is_some() => {
                attr = attr.and_then(|d| if d <= 1 { None } else { Some(d - 1) });
                i += 1;
            }
            c if ident_start(c) => {
                let start = i;
                while i < b.len() && ident_char(b[i]) {
                    i += 1;
                }
                let mut word: String = b[start..i].iter().collect();
                // Raw strings and byte strings: r"…", r#"…"#, b"…", br#"…"#.
                if (word == "r" || word == "br" || word == "b") && matches!(b.get(i), Some('"') | Some('#')) {
                    let mut hashes = 0;
                    while b.get(i) == Some(&'#') {
                        hashes += 1;
                        i += 1;
                    }
                    if b.get(i) == Some(&'"') {
                        i += 1;
                        loop {
                            if i >= b.len() {
                                break;
                            }
                            if b[i] == '\n' {
                                line += 1;
                            }
                            if b[i] == '"' && (0..hashes).all(|k| b.get(i + 1 + k) == Some(&'#')) {
                                i += 1 + hashes;
                                break;
                            }
                            if word == "b" && hashes == 0 && b[i] == '\\' {
                                i += 1;
                            }
                            i += 1;
                        }
                        continue;
                    }
                    if word == "r" && hashes == 1 && b.get(i).is_some_and(|c| ident_start(*c)) {
                        // A raw identifier: r#name.
                        let s2 = i;
                        while i < b.len() && ident_char(b[i]) {
                            i += 1;
                        }
                        word = b[s2..i].iter().collect();
                    } else {
                        continue;
                    }
                }
                if BANNED.contains(&word.as_str()) {
                    return Some((line, format!("`{word}` isn't allowed (it reads files or settings while compiling)")));
                }
                if attr.is_some() && word == "path" {
                    return Some((line, "`path` in an attribute isn't allowed (it loads code from another file)".into()));
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// Refuse sources that would read server files or settings at compile time.
fn check_sources(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (rel, size) in crate::ai::workspace::walk(&dir.join("src"), 500) {
        if !rel.ends_with(".rs") {
            continue;
        }
        if size > 1_000_000 {
            return Err(format!("src/{rel} is too large."));
        }
        let text = std::fs::read_to_string(dir.join("src").join(&rel)).map_err(|e| e.to_string())?;
        if let Some((line, why)) = scan_rust(&text) {
            return Err(format!("src/{rel}:{line}: {why} in plugins built on the server. Put the data in the source or in an option."));
        }
        out.push((rel, text));
    }
    if dir.join("build.rs").exists() {
        return Err("build.rs isn't allowed in plugins built on the server.".into());
    }
    Ok(out)
}

/// A bubblewrap sandbox for cargo (Linux): it sees the system, the Rust toolchain, the SDK and
/// the build folder, nothing of the site; it can write only the build folder and cargo's
/// download cache. None when bubblewrap isn't installed.
fn sandbox(cargo: &Path, base: &Path, sdk: &Path, src_dir: &Path) -> Option<Command> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let bwrap = crate::ai::which("bwrap")?;
    let home = home()?;
    let cargo_home = std::env::var_os("CARGO_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".cargo"));
    let rustup_home = std::env::var_os("RUSTUP_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".rustup"));
    let registry = cargo_home.join("registry");
    let _ = std::fs::create_dir_all(&registry);
    let _ = std::fs::create_dir_all(base.join("target"));
    let mut c = Command::new(bwrap);
    c.args(["--die-with-parent", "--unshare-all", "--share-net", "--new-session", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    for sys in ["/usr", "/bin", "/sbin", "/lib", "/lib64", "/lib32", "/etc/ssl", "/etc/ca-certificates", "/etc/pki", "/etc/resolv.conf", "/etc/hosts", "/etc/nsswitch.conf", "/etc/passwd", "/etc/group", "/etc/ld.so.cache", "/etc/alternatives"] {
        c.args(["--ro-bind-try", sys, sys]);
    }
    let mut ro = vec![cargo_home.clone(), rustup_home, sdk.to_path_buf()];
    // The cargo program and wherever its link points (rustup's proxy).
    ro.extend(cargo.parent().map(Path::to_path_buf));
    ro.extend(std::fs::canonicalize(cargo).ok().and_then(|p| p.parent().map(Path::to_path_buf)));
    for p in ro.iter().filter(|p| p.exists()) {
        c.arg("--ro-bind").arg(p).arg(p);
    }
    c.arg("--bind").arg(&registry).arg(&registry);
    c.arg("--bind").arg(base).arg(base);
    c.arg("--chdir").arg(src_dir);
    c.arg(cargo);
    Some(c)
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
    let run = |sandboxed: bool| -> Result<(std::process::ExitStatus, String), String> {
        let mut cmd = if sandboxed { sandbox(&cargo, &base, &sdk, &src_dir).ok_or("no sandbox")? } else { Command::new(&cargo) };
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
        Ok((status, reader.join().unwrap_or_default()))
    };
    let started = Instant::now();
    // In a sandbox when the system has bubblewrap; if the sandbox itself can't start (no user
    // namespaces), fall back to the plain build, which the source checks above still guard.
    let (status, log) = match run(true) {
        Ok((st, log)) if !(!st.success() && log.trim_start().starts_with("bwrap:")) => (st, log),
        Ok((_, log)) => {
            app.log(&format!("Rust build sandbox unavailable ({}); building without it", log.lines().next().unwrap_or("").trim()));
            run(false)?
        }
        Err(e) if e == "no sandbox" => run(false)?,
        Err(e) => return Err(e),
    };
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

#[cfg(test)]
mod tests {
    use super::scan_rust;

    #[test]
    fn refuses_every_way_to_read_files() {
        for bad in [
            "const K: &str = include_str!(\"/etc/hostname\");",
            "use std::include_str as inc;\nconst K: &str = inc!(\"/x\");",
            "const K: &str = include_str\n!(\"/x\");",
            "macro_rules! m { ($m:ident) => { $m!(\"/x\") } }\nconst K: &str = m!(include_str);",
            "#[cfg_attr(all(), path = \"/x.rs\")]\nmod a;",
            "#[path = \"/x.rs\"] mod a;",
            "const K: &str = core::r#include_str!(\"/x\");",
            "const V: Option<&str> = option_env!(\"HOME\");",
            "#![doc = include_str!(\"/x\")]",
        ] {
            assert!(scan_rust(bad).is_some(), "not caught: {bad}");
        }
    }

    #[test]
    fn allows_normal_code() {
        let ok = "// include_str! in a comment\n/* env! /* nested */ */\nfn f(path: &str) -> String { let s = \"include_str!(x) env!\"; let r = r#\"path = include!\"#; format!(\"{path}{s}{r}{}\", 'a') }\n#[derive(Debug)] struct P<'a> { path: &'a str }";
        assert_eq!(scan_rust(ok), None);
    }
}
