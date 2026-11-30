---
name: plugin-builder
description: How to build RustPress plugins the right way, in any language: ask first, declare instead of hand-writing, least permissions, nonces and CSRF, portable data, no leaks, cleanup, docs. Load before creating or changing any plugin.
---
# Plugin builder

## Order of work
1. **Requirements, from the owner (never decided by you).** site_overview, list_endpoints (addresses
   in use), db_schema (tables and sizes) and the active plugins first. Then ask_owner with one brief
   (`questions`, recommended options where sensible) for everything the request leaves open: the
   problem and goal, who uses it (visitors, customers, editors, administrators) and what each may do,
   the data it stores and for how long, screens and settings, emails and notifications, payment or
   other providers, volumes to expect, and what "done" looks like. Write a short spec (scope and
   out of scope, features, data, roles, integrations, acceptance criteria) and ask the owner to
   confirm it before writing code. Only when the owner says to decide yourself: choose, and list
   your assumptions.
2. **Read the SDK** for the language (rustpress_docs sdk-js / sdk-php / sdk-python / sdk-rust) and
   the plugins cheat sheet. If something isn't there, it doesn't exist: say so and use
   report_core_issue rather than working around the core.
3. **Declare before you write code.** Use what the core draws and checks: settings pages
   (`addSettingsPage`), meta boxes and registered meta for fields, block types with attributes for
   anything placed in content, plugin templates for your content types, dashboard widgets, AI tools.
   Hand-written screens only when nothing declarative fits.
4. **Build, then check:** check_project, test every address and screen as an administrator, an
   editor and a visitor, then propose_install.

## Rules
- **Names:** everything is the plugin's own: `<slug>_` options and meta keys, `<slug>/` block and
  route namespaces, CSS classes, tables. RustPress naming (`rp`), never `wp`/`wordpress`.
- **Permissions:** declare only what the plugin needs in plugin.json (`content:read`,
  `content:write`, `options`, `users`, `mail`, `network` with an allow-list of hosts).
- **Every change is protected:** a capability check, and a nonce in every form and AJAX call
  (`createNonce` / `verifyNonce`, `wp_nonce_field` / `check_admin_referer`, `check_ajax_referer`).
  The core also refuses cross-site requests (419); exempt an address (`csrf: false`) only for a
  provider that posts back through the visitor's browser, and verify its signature yourself.
- **Data:** content in post types, taxonomies and meta; settings in options; growing records in
  plugin tables; never SQL (the same code must run on SQLite, MySQL and PostgreSQL). One query per
  list (WP_Query / queryPosts with meta_query and tax_query), never one per item. Load data-access.
- **Output:** escape everything (`esc`, `esc_html`, `esc_attr`, `esc_url`); return only the fields a
  visitor may see; per-visitor pages are not cacheable.
- **Speed:** nothing slow on page views; heavy work in scheduled tasks; scripts only where used
  (`where`), `defer`, no frameworks for small widgets.
- **Accessibility:** plugin UI follows the accessibility skill (labels, keyboard, focus, contrast).
- **Translations:** user-facing strings through `__()` / `esc_html__()` in PHP.
- **Lifecycle:** create tables and defaults on activation; remove scheduled tasks on deactivation;
  say in the readme what the plugin stores (the core can remove it from Tools › Database).
- **AI:** when the plugin manages something an owner might ask an agent to do (products, bookings,
  forms), register AI tools with honest risk levels (`read`, `draft`, `ask`).
- **Docs:** AGENTS.md lists settings, addresses, tables, hooks and AI tools.
