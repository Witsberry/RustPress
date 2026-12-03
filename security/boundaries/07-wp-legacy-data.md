# 07 WordPress compatibility → untrusted legacy data
Trust: imported WXR, serialized PHP, shortcodes, block markup and `$wpdb` SQL from plugins are untrusted.
Files: `src/wpdb.rs` (SQL checked on the syntax tree), `wxr.rs`, `importer.rs`, `shortcodes.rs`, `blocks.rs`, `src/rest/*`, `src/admin/import_export.rs`.
Invariants (must hold; a failing one is a finding)
- `$wpdb` SQL: one statement, parsed, tables limited to allowed ones, no DDL or file functions.
- PHP serialized data parsed into data only, never objects with behaviour; size and depth limits.
- Imported content goes through kses unless the importing user has `unfiltered_html`; imported authors don't gain roles.
- REST mirrors WordPress permission checks (status, password, author).
Attacks: SQL through comments or stacked queries in `$wpdb`, XXE or billion laughs in WXR, deep nesting, stored XSS via imported content, shortcode attributes into HTML, REST field leaks (email, password-protected content, counts).
Test: `proptests.rs`; WXR with entities; REST as visitor vs admin field by field.
