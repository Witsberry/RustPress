# 04 Plugin runtime → sandbox boundary
Trust: plugin code is untrusted beyond its declared permissions.
Files: `src/plugins/mod.rs`, `process.rs`, `sandbox.rs` (Landlock, seccomp), `permissions.rs`, `scope.rs`, `wasm.rs`, `files.rs`, `nodeapp.rs`, `js-runtime/`.
Invariants (must hold; a failing one is a finding)
- Host calls check the plugin's permissions every time (options, content, users, network, realtime).
- Plugin `http`: only with `network`, host parsed as the client parses it (no userinfo, backslash), private addresses refused after DNS and redirects, size and time caps.
- Process plugins: files only in their folder, data, temp, SDK, uploads (read); never `rp-config.toml`, other plugins or home folders. Landlock network rules are port-based only (documented).
- Memory, CPU time and call timeouts; a crashing plugin trips its breaker, not the site.
- Plugin tokens signed under their own label; can't be replayed as user sessions.
Attacks: permission bypass via a REST call with the plugin token; reading another plugin's data; escaping Landlock via an unrestricted syscall or a path the interpreter opens; SSRF via DNS rebinding; signing oracle across labels.
Test: `runtime_tests.rs`; a test plugin that tries each forbidden path and host.
