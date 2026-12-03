# 03 AI workspace → filesystem boundary
Trust: paths and file contents come from the model.
Files: `src/ai/workspace.rs`, `attachments.rs`, `wasm_build.rs`, `check.rs`; trash and `move_file`.
Invariants (must hold; a failing one is a finding)
- Writes only under `rp-content/ai-workspace/<project>/`: no `..`, absolute, hidden or linked paths; types and sizes limited.
- Nothing in the workspace runs or is served until approved (08); WordPress imports are read-only.
- Builds (Rust to wasm) run sandboxed, without `build.rs` or network beyond what the build needs.
- Attachments stored outside the web root and served only to their chat's owner.
Attacks: symlink or hard link planted then followed; `..` through Unicode or encoded forms; race between check and write (TOCTOU); a crafted file name rendered in admin (XSS); zip import slip.
Test: `workspace.rs` path tests with `../`, `%2e`, `/abs`, `.git/x`, a symlink created out of band; open an attachment as another user.
