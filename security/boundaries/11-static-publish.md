# 11 Static export and publishing → public files on someone else's host
Trust: page content, slugs, redirects and uploads are attacker-shaped (authors, plugins, imports); the Git remote and its responses are untrusted; only the admin who saves the settings is trusted.
Files: `src/export.rs`, `src/publish.rs`, `src/gitpush.rs`, `src/admin/publish_screen.rs`, `export_base` in `src/app.rs`.
Invariants (must hold; a failing one is a finding)
- Export renders as a signed-out visitor: no drafts, private, scheduled or password-protected posts; only files the exported pages use, fetched through `media::serve_static`'s rules (never a folder copy).
- Anything the live site protects per request stays out: uploaded SVGs (no sandbox CSP on the host), password posts. `_headers` carries the uploads CSP for hosts that read it.
- Every written path is plain segments inside the export folder: no `..`, `.`, drive or `:`, backslash, NUL, Windows device names, trailing dot or space. Host files (`_headers`, `_redirects`, `CNAME`, `.nojekyll`, `404.html`, `robots.txt`, `sitemap*.xml`) can't be replaced by a slug or redirect; a taken path is skipped, never fails the export.
- Live address rewritten to the public one at a host boundary only (no `example.com.evil`).
- Remote: https only, public host (no IP, localhost, dotless name, userinfo, query); requests through `util::public_http_with` (SSRF guard). Token encrypted, a `secret_option` (plugins and agents can't read it), never in a page, log or error (`clean`); a new repository address clears it.
- Admin screen: `manage_options` and nonce `rp-static-publish` on every action.
- One publish at a time (compare-and-set lock in `{options}`); writes during the export don't signal a change (`pagecache::quietly`), so auto-publish can't loop.
Attacks: slug or redirect named like a host file or `/C:/…`, private attachment linked from a public page, SVG with script, token sent to a changed or internal remote, remote reply forcing huge reads, auto-publish loop from a plugin writing on every view, CSRF on Publish or Remove.
Test: `export_is_public_only_and_hostable`, `public_address_is_checked`, `settings_lock_and_secrecy`, `screen_is_for_admins_and_hides_the_token`, `gitpush` tests (`pushes_are_accepted_by_git`).
