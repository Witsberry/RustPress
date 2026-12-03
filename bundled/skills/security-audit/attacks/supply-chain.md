# Dependencies, builds, downloads (CWE-494, 829, 1104, 1395)
Look for
- Scripts or styles loaded from outside CDNs without pinning (Subresource Integrity) or a local copy.
- Code downloaded and run at install or run time; self-updates outside the core's update mechanism.
- Bundled libraries with known vulnerabilities or abandoned; vendored code changed without note.
- Build steps that run code (npm lifecycle scripts, Python setup, Rust `build.rs`, Composer scripts).
- License files missing for bundled code.
Core defends: Rust plugin builds in a sandbox without `build.rs`; core updates signed (Ed25519) and checked.
Prove: list every external URL in the project (search_files `https://`); check versions of bundled libraries; read install and activation hooks for downloads.
Severity: remote code run: critical; unpinned third-party script on admin pages: high.
