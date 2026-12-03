# 06 Plugin/theme installation → supply chain
Trust: uploaded zips and files are untrusted; the installed result runs with the permissions shown.
Files: `src/plugins/installer.rs`, `deps.rs`, `src/themes.rs`, `src/admin/packages.rs`, `src/ai/changes.rs` (frozen install copies).
Invariants (must hold; a failing one is a finding)
- Unpacked to staging first; entries with `..`, absolute paths or links refused; size and count limits (zip bombs).
- What the owner approved is exactly what gets installed (frozen copy, no swap after the diff).
- Permissions shown before activation; new permissions on update need approval.
- Dependencies pinned; no network fetch or code run at install.
Attacks: zip slip, symlink entries, case or Unicode collisions overwriting another plugin, a theme carrying executable code, update changing permissions silently, TOCTOU between approval and install.
Test: installer tests with crafted zips; approve then modify workspace then apply.
