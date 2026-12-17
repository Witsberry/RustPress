---
name: plugin-builder
description: Plugin work in any language: runtime and call costs, declarative features, scope, admin screens, i18n, packages.
---
# Plugin builder

## Before code
- Not in sdk-* or the plugins cheat sheet: it doesn't exist. Say so, report_core_issue; never work around the core.
- **Brief** (with the identity and language gates) also asks: data retention, emails and notifications, payment or other providers, expected volumes. Check active plugins.
- **Runtime: best fit among those installed** (`site_overview`: versions, what's missing, how to install). Best fit missing: never build for it or silently switch; ask_owner with why it fits, what installing takes (command, who runs it), the best installed alternative and trade-offs, one recommended. Installed: wait until `site_overview` shows it. Refused: use the alternative. Applies to every runtime (PHP, Python, Node, Rust build tools).
- **Hosting** (`site_overview` Hosting line): build what runs on this host. Reusable plugins must also run on shared hosting (CGI, FastCGI, Node.js apps): `js` or `wasm` (directory cards: Sandboxed; others: Full access to the server), no long-running services or outside programs.
- **Cost per call** (release build):
  - `"runtime": "js"` (sandboxed JS) or `wasm` (Rust etc.): ~0.15-0.3 ms per call in; core calls in-process (hundredths of a ms). Default for the page path.
  - PHP, Python (`stdio`, kept running), Node (`http`): ~1 ms per call in, ~1-1.5 ms per core call (HTTP). Only for what the sandbox can't do (Composer/pip packages, native libraries, long-running connections); hooks off busy pages (scope).
  - Program started per call (`stdio`, no server mode): 10-50 ms. Never on the page path; rare admin or scheduled work only.
  - SDKs keep an object's meta for the call and reuse the core connection; fewer calls still wins.
- **Declare before code:** settings pages (`addSettingsPage`), meta boxes and registered meta, block types with attributes for anything in content (full-width sections: `"supports": {"align": ["wide", "full"]}` in the block type, protocol › Blocks in the editor; the JS, PHP and Python helpers don't pass it yet), plugin templates (`page_templates` for owner-picked layouts), post statuses, list columns and bulk actions, dashboard widgets, AI tools. Hand-written screens only when nothing fits.
- **Shops:** orders = post type + statuses (`wc-processing`) with own capabilities (secure-plugins A01); stock, carts, lines in own tables; run-once, transactions, `{"+": -n}`, cents, moved WooCommerce `tables`: data-access. Account tabs (`/my-account/orders/`): rewrite endpoints (cheat sheet). Webhooks: HMAC (secure-plugins). Mail: HTML + invoice attachment; owner copy via `bcc`. `loginUser`: the checkout's new account only. Sign-out: `logoutUrl` / `wp_logout_url` (cheat sheet), never a bare `/rp-login?action=logout` (confirmation screen); own sign-out route: secure-plugins.
- **Page builders:** layout = registered meta `revisions: true`; output saved as `<!-- rp:raw -->` content; per-page CSS: `rp.files.putPublic` on save (hashed, cached), never per request; header/footer: one `rp_template_parts` call; Blank canvas or own `page_templates`; colours/fonts `designTokens`; user HTML `rp.kses`.
- **Register at load,** top level of the plugin file, never in a hook callback: post types, taxonomies, hooks, routes, pages. Built from saved settings (attribute taxonomies): `await` the read at load, then register; the core waits.
- **Type and taxonomy names:** lowercase `a-z0-9_-`, ≤20 (types) / ≤32 (taxonomies); never a core or another plugin's name (first plugin keeps it); `rest_base` never a core one (`users`, `categories`).
- **Post types:** `show_ui: false` hides only the admin menu (default true, even when not `public`); REST follows `show_in_rest` (unset: `public` or `show_ui`), so variations or coupons take `show_ui: false, show_in_rest: true`. Under the plugin's menu: `show_in_menu: '<menu slug>'`, never hand-added links. Shop archive: `has_archive: 'shop'` (false: none, address free for a page). Builder templates: `publicly_queryable: false, exclude_from_search: true`.
- **Taxonomies:** `show_ui: false` hides menu, column, editor box and term screen (unset: `public`); internal ones (product type, visibility): `public: false` (no archives, sitemap, menu or REST; the plugin's own calls still reach them).
- Speed and caches: web-performance (hooks, assets), data-access (no writes on visitor pages, indexes, batches).
- **Counting visits** (analytics, view counters): skip `context.query.is.preview` (`is_preview()`: editor canvas, Theme Options, signed-in previews); count in the browser (a beacon when the page is shown), never per request: pages are fetched ahead on hover, once, maybe never seen. Links that act (add to cart, sign out) carry a query string or class `no-prefetch`, or add their paths with `wp_speculation_rules_href_exclude_paths`.
- Test every address and screen as administrator, editor and visitor.
- Installed but a field, hook, route or page missing: check_project. `ignored when it last started` lines are plugin bugs, each names its fix (rename to `<slug>_…`, add a permission, rename the folder): apply it, don't report. report_core_issue only if no line explains it, a line contradicts sdk-*, or its fix fails.

## Few calls into the plugin
Each hook call is a round trip. Target a handful per page per plugin (`time_request` shows calls per plugin); over ~10: justify in AGENTS.md.
- One call per section: a block or shortcode renders the product grid, not a filter per card or title.
- Declare instead of hooking (settings pages, meta boxes, block attributes, assets, `addLinkRewrite`, scope): the core does these without calling you.
- Per-item hooks (`the_title`, `the_content` in lists, `post_class`, link filters, `get_post_metadata`) only when every item must change, and cheap (output and option filters: web-performance).
- Page-wide work in one hook (`rp_footer` once, not several actions).
- Values other plugins request repeatedly (currency, prices, settings): one filter call per request (memo by `rp.request().id`) or an option they read once.
- **Scope:** hooks run on every request unless `"scope"` (plugin.json) or `Load On:` / `Load On Paths:` (PHP) limits them (fields: plugins docs). No checkout logic on blog posts; an importer only in the admin. Owner can change it (Plugins › Where it runs, `propose_plugin_scope`).
- **Addresses: declare, never filter every link.** `post_type_link` / `term_link` / `post_link` / `page_link` filters cost a call per link (a shop home page builds 100+). Use `rewrite: {slug: 'product'}` on the post type or taxonomy (owner-editable in Settings › Permalinks). Beyond that (`/rpshop_attribute/brand/x/` to `/brand/x/`): `rp.addLinkRewrite('/rpshop_attribute/brand/', '/brand/')` (`rp_add_link_rewrite`, `add_link_rewrite`, `.link_rewrite`); the core rewrites links, answers new addresses, redirects old ones; no per-link call or rewrite rules.
- **Fields for themes' post lists** (price, rating, stock): filter `rp_post_data`, once per list, args `(data, posts, where)`: objects one per post in order; posts (`id`, `type`, `slug`); `"list"` or `"single"`. Register with 3 accepted args, one query for all ids, return the list with your fields; templates read `post.data.price`.

## Few calls into the core
Every option, query, cache or REST call is a round trip: count them on the busiest actions (add to cart, list pages) and cut (data-access › Few calls into the core). One `renderTemplate` per section; loop inside the template.

## Rules
- **Admin UI:** prefer declared settings pages and meta boxes (styled for you). Hand-written screens: only the WordPress classes and `var(--rp-…)` tokens of the admin design system (`rustpress_docs` topic `design`; load it first), so they follow each user's colour scheme and dark mode. No own colours, fonts, radii, shadows, CSS frameworks or outside fonts. Must pass its responsive and touch rules (320 px up, no sideways scroll, 44 px touch targets, nothing hover-only); `check_project` warns. Front end: theme styles or a small own stylesheet.
- **Admin screens** via `add_menu_page` / `add_submenu_page` / `add_options_page` (`addMenuPage` / `addSubmenuPage`), never hand-built menus. Menu icon names the screen (`shopping-cart`, `calendar-days`, `mail`, `ticket`; find_icons), used by no other menu; never `plugins`, `folder`, `file`.
- **Like an existing plugin X** ("make an Elementor", "same as Contact Form 7"): X not in list_imports, installed files or read_wp_source: ask_owner to attach X's .zip in this chat (up to 20 MB; nothing in it runs). Study it (list_imports, read_import_file): features used, data names (options, meta, tables, hooks, shortcodes). Rebuild natively, never copy its code (licence).
- **Drop-in for plugin X** (reads/writes X's settings, meta, hooks): `"takes_over": ["x"]` in plugin.json, not the `options` permission.
- **File names:** no code in files named `config.*`, `key(s).*`, `token(s).*`, or with `secret`, `credential`, `password`, `api-key`, `private-key` in the name: private (you never see them; installs keep the installed copy, so their code never changes). Exception: password/key/token code named for a form about them (`lost-password.php`, `api-key-field.js`); never `secret`/`credential`. Secrets go in settings.
- **Names:** `<slug>_` options, hooks and meta keys (dashes as `_`; `rp-<word>` slugs only where RustPress has no `rp_<word>_…`), `<slug>/` block and route namespaces, slug-prefixed CSS classes and tables.
- **Permissions** (plugin.json), only needed ones: `content:read`, `content:write`, `options`, `site` (settings that control access or code, plugins, themes), `users`, `mail`, `network` (with host allow-list), `uploads` (read uploaded files: storage plugins; send them with `http` `body_upload`), `admin` (scripts, styles or raw HTML on admin/login screens and dashboard widgets; without it admin screens are plain HTML and forms). PHP/Python run as programs in the OS sandbox: own folder read-only, write only via the `files` op or `$TMPDIR`, other sites only via the `http` op. Never `url` or `command` in plugin.json (`url` = a remote plugin on an outside vendor's server: vendors make those, the owner turns them on in Plugins after seeing what they share; agents can't). Hooks `user_has_cap`, `map_meta_cap`, `retrieve_password_key`, `wp_mail` need `full`; `option_<name>` filters need permission for that option; `realtime_authorize` runs only for `private-<slug>-…` channels; `wp_privacy_personal_data_exporters`/`_erasers` need `users` and `content:read`.
- **Every change:** capability + nonce in each form and AJAX call (APIs, `csrf: false` exception: secure-plugins).
- **Browser (enforced):** admin screens are never framed or loaded by public-page scripts; public features use the plugin's own nonce (`createNonce` / `wp_create_nonce`). No service workers; pages to keep offline in the site's app: `rp_offline_urls` filter (protocol › Offline app hooks).
- **Programs:** `command` = interpreter name + own file; signals only to own child processes.
- **Data:** where it goes: data-access › Storage. Files only the plugin hands out: private files (secure-plugins).
- **Languages:** shown text via `__()` / `esc_html__()` (PHP), `__()` (Python), `rp.__()` (JS; Node: `await rp.loadTextdomain()` first), `{{ __("…") }}` (templates); text domain = slug; `%s`/`%d` for variable parts (`rp.sprintf`). RTL must work (`is_rtl()`, `rp.isRtl()`, logical CSS like `margin-inline-start`). Translations in `languages/<slug>-<locale>.json` or a language pack plugin (`"runtime": "none"`, only `languages/`; `rustpress-ar.json` translates the admin). `translation_strings` lists strings; `list_languages` shows installed ones.
- **AI tools** (load ai-tools first): agents can do what the owner can; every owner action beyond `addSettingsPage` settings (create products, log leads, run a report, test email, bookings, forms) gets an AI tool.
- **APIs for apps** (mobile, desktop, another frontend): load api-builder; sign-in is built in.
- **Live updates** (chat, boards, orders, progress): `realtime_status` shows how; no polling or outside service while it works.
- **Lifecycle:** tables and defaults on activation; scheduled tasks removed on deactivation; readme lists what it stores (removable in Tools › Database).
- **Files** ~300 lines, one concern: `plugin.js` wires hooks, work in `lib/` (`require('./lib/orders.js')` works in the sandbox; PHP `require_once __DIR__ . '/inc/…'`, Python packages, Rust modules). Files load once (no speed cost); small files are cheap to find (list_files, search_files) and edit (edit_file); a 50 KB one isn't.
- **PHP pluggables** (`wp_mail`, `wp_logout`, nonces, `wp_redirect`, `get_userdata`…): own versions allowed (guarded or not), as in WordPress; one the plugin declares exists only after its main file ran: call it from hooks.
- **Licence** (owner's choice at the identity gate): any, proprietary included; RustPress's plugin and theme exception covers its protocol, hooks, SDKs and starters. Ported or copied GPL code stays GPL; every bundled library must allow the plugin's licence (no GPL code in a proprietary plugin); never copy RustPress core source. Reusable plugins ship a `LICENSE` file and list third-party licences in the readme.
- **AGENTS.md** maps every code file (role, exports, requires) and lists settings, addresses, tables, hooks, AI tools; update with each change.

## A package, not a monolith
Small plugins that compose (APIs: cheat sheet "Building on other plugins").
- **One job:** core plugin plus add-ons (`shop-core`, `shop-payments-stripe`, `shop-reviews`); ask the owner when a split is a real choice. Don't bundle what the core or another plugin does.
- **Declare hard needs** (`Requires Plugins:` / `"requires"`; `Requires RustPress` / `requires_rustpress` for new core features): RustPress won't activate without them or disable them underneath. Never copy another plugin's code to avoid a dependency.
- **Families:** shared `"group": "Shop"` (plugin.json) / `Plugin Group: Shop` (PHP): listed together, add-ons under what they require; downloadable as one `.package.zip`, installed elsewhere in one go (each checked, activated in dependency order).
- **Optional integrations:** check `isPluginActive` / `is_plugin_active()`, then use its hooks; missing or deactivated: feature quietly off, no breakage or warning.
- **Public contracts only:** others' hooks, REST routes, documented filters; never their tables, options, meta keys, files, CSS classes or internal functions. Need data: use or ask for a hook or route.
- **Offer contracts:** slug-prefixed hooks where others extend (`do_action('shop_core_order_paid', $id)`, `apply_filters('shop_core_cart_total', $total, $cart)`) and REST routes; stable names and arguments (add, don't change; bump the version on contract change); listed in AGENTS.md as the API. Listeners run as the visitor: check capabilities.
- **Behaviour, not looks:** minimal overridable markup (CSS custom properties, slug-prefixed classes, `templates/`); never style the theme's elements. Markup from code (shortcode, block, route, cart, checkout, account): `rp.renderTemplate(name, ctx)` / `rp_render_template()` / `render_template()`, never HTML strings; themes override any file or part (`{% include "plugins/<slug>/templates/parts/x.html" %}`) with `templates/plugins/<slug>/<file>`. `.html` only; sees `ctx` + `site`, `theme_url`; escaped (`|safe`: sanitized HTML only); `__()` uses your text domain.
- **No side effects:** never deactivate, edit or filter another plugin's private hooks; no load-order reliance (use priorities); never assume a theme.
- **Clean in time:** activation creates only its own things; deactivation stops its schedules; removal leaves others' data alone.

## Deliver
- `README.md` for site owners: what it does, setup, usage, settings, FAQ. Directory cards and Details show it.
- After install: take_listing_screenshot (project, path of a page showing it working); look at it, retake if empty; propose_install again so it ships.

## Publishing (owner wants it in the directory)
- Published: everything except hidden files and folders, `node_modules/`, `target/`, secrets and keys, databases, dumps, logs, `wp-config*`. Never need a left-out file at run time.
- Each update: raise the version first (same version, other files: refused).
- From the site: propose_directory_publish. From GitHub Actions (owner's choice): rustpress_docs protocol › The directory; the signing key never goes in the repo or chat (owner adds it as a secret).
