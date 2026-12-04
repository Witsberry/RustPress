---
name: plugin-builder
description: Plugin work in any language: runtime and call costs, declarative features, scope, admin screens, i18n, packages.
---
# Plugin builder

## Before code
- **Brief** (with the identity and language gates) also asks: how long data is kept, emails and notifications, payment or other providers, expected volumes. Check the active plugins.
- **Runtime: best fit among those installed** (`site_overview` lists versions, what's missing, how to install). Best fit missing: don't build for it or silently switch; ask_owner with why it fits, what installing takes (command, who runs it) and the best installed alternative with trade-offs, recommending one. Installed: wait until `site_overview` shows it. Refused: use the alternative. Applies to every runtime (PHP, Python, Node, Rust build tools).
- **Hosting** (`site_overview` Hosting line): build what runs on this host; reusable plugins also on shared hosting (CGI, FastCGI, Node.js apps), so `js` or `wasm`, no long-running services or outside programs.
- **Cost per call** (release build):
  - `"runtime": "js"` (sandboxed JS) or `wasm` (Rust etc.): ~0.15-0.3 ms per call into the plugin; core calls in-process (hundredths of a ms). Default for the page path.
  - PHP and Python (`stdio`, kept running), Node (`http`): ~1 ms per call in, ~1-1.5 ms per core call (HTTP). Only for what the sandbox can't do (Composer/pip packages, native libraries, long-running connections); hooks off busy pages (scope).
  - Program started per call (`stdio`, no server mode): 10-50 ms. Never on the page path; rare admin or scheduled work only.
  - SDKs keep an object's meta for the call and reuse the core connection; fewer calls still wins.
- Not in sdk-* or the plugins cheat sheet = doesn't exist: say so, report_core_issue; don't work around the core.
- **Declare before code:** settings pages (`addSettingsPage`), meta boxes and registered meta, block types with attributes for anything in content, plugin templates (`page_templates` for owner-picked layouts), post statuses, list columns and bulk actions, dashboard widgets, AI tools. Hand-written screens only when nothing fits.
- **Shops:** orders = post type + statuses (`wc-processing`); stock, carts, lines in own tables, transactions, `{"+": -n}`, cents; moved WooCommerce tables via `tables` (data-access). Webhooks: HMAC (secure-plugins). Mail: HTML + invoice attachment. `loginUser`: checkout's new account only.
- **Page builders:** layout = registered meta `revisions: true`; output saved as `<!-- rp:raw -->` content; per-page CSS = public file; Blank canvas or own `page_templates`; colours/fonts `designTokens`; user HTML `rp.kses`.
- **Register at load,** top level of the plugin file, never inside a hook callback: post types, taxonomies, hooks, routes, pages. Built from saved settings (attribute taxonomies): `await` the read at load, then register; the core waits for it. Post types: `show_ui: false` hides from the admin menu only; REST follows `show_in_rest` (default: `public` or `show_ui`), so a shop's variations or coupons take `show_ui: false, show_in_rest: true`.
- **Speed and caches:** follow web-performance (hooks, assets) and data-access (no writes on visitor pages, indexes, batches).
- Test every address and screen as administrator, editor and visitor.

## Few calls into the plugin
Each hook call is a round trip; aim for a handful per page per plugin (`time_request` shows calls per plugin); over ~10: say why in AGENTS.md.
- One call per section: a block or shortcode renders the product grid, not a filter per card or title.
- Declare instead of hooking (settings pages, meta boxes, block attributes, assets, `addLinkRewrite`, scope): the core does these without calling you.
- Per-item hooks (`the_title`, `the_content` in lists, `post_class`, link filters, `get_post_metadata`) only when every item truly must change, and cheap (output and option filters: web-performance).
- Page-wide work in one hook (`rp_footer` once, not several actions).
- Values other plugins request repeatedly (currency, prices, settings): one filter call per request (memo by `rp.request().id`) or an option they read once.
- **Scope:** hooks run on every request unless `"scope"` (plugin.json) or `Load On:` / `Load On Paths:` (PHP) limits them (fields: plugins docs). No checkout logic on blog posts; an importer only in the admin. The owner can change it (Plugins › Where it runs, `propose_plugin_scope`).
- **Addresses: declare, never filter every link.** `post_type_link` / `term_link` / `post_link` / `page_link` filters cost a call per link (a shop home page builds 100+). Use `rewrite: {slug: 'product'}` on the post type or taxonomy (owner-editable in Settings › Permalinks); beyond that (`/rpshop_attribute/brand/x/` → `/brand/x/`) `rp.addLinkRewrite('/rpshop_attribute/brand/', '/brand/')` (`rp_add_link_rewrite`, `add_link_rewrite`, `.link_rewrite`): the core rewrites links, answers new addresses, redirects old ones; no per-link call or rewrite rules.
- **Fields for themes' post lists** (price, rating, stock): filter `rp_post_data`, once per list, `(data, posts, where)`: objects one per post in order, posts (`id`, `type`, `slug`), `"list"` or `"single"`. Register with 3 accepted args, one query for all ids, return the list with your fields; templates read `post.data.price`.

## Few calls into the core
Every option, query, cache or REST call is a round trip: count them on the busiest actions (add to cart, list pages) and cut (patterns: data-access).
- Top-level variables persist between calls and visitors (sandbox, Node): caches keyed by something safe, never one visitor's data.
- Per-request memo keyed by `rp.request().id`, replaced when the id changes (never grows).
- Rarely changing values (page links, image addresses, settings-derived): object cache (`rp.cache.set(key, value, {group, ttl})`, `wp_cache_set`), empty answers too; empty the group when the source changes (`rp_settings_saved`, save hooks).
- Slow or failure-prone work (other services, bulk sends, rebuilds): `rp.queue.push` / `wp_rs_queue_push` (retried with backoff; `unique` for repeats); recurring: scheduled event.
- Measure per data-access › Definition of done.

## Rules
- **Admin UI:** prefer declared settings pages and meta boxes (styled for you). Hand-written screens: only the WordPress classes and `var(--rp-…)` tokens of the admin design system (`rustpress_docs` topic `design`; load it first), so they follow each user's colour scheme and dark mode; no own colours, fonts, radii or shadows, no CSS frameworks or outside fonts. Must pass its responsive and touch rules (320 px up, no sideways scroll, 44 px touch targets, nothing hover-only); `check_project` warns. Front end: theme styles or a small own stylesheet.
- **Admin screens** through `add_menu_page` / `add_submenu_page` / `add_options_page` (`addMenuPage` / `addSubmenuPage`), never hand-built menus. Menu icon says what the screen is (`shopping-cart`, `calendar-days`, `mail`, `ticket`; find_icons), used by no other menu; never `plugins`, `folder`, `file`.
- **Names:** `<slug>_` options and meta keys, `<slug>/` block and route namespaces, slug-prefixed CSS classes and tables.
- **Permissions** (plugin.json), only needed ones: `content:read`, `content:write`, `options`, `site` (settings that control access or code, plugins, themes), `users`, `mail`, `network` (with host allow-list), `admin` (scripts, styles or raw HTML on admin/login screens and dashboard widgets; without it admin screens are plain HTML and forms). Prefer `runtime: "js"` (sandboxed); PHP/Python run as programs in the OS sandbox: own folder read-only, write only via the `files` op or `$TMPDIR`, other sites only via the `http` op. Never `url` or `command` in plugin.json. Hooks `user_has_cap`, `retrieve_password_key`, `wp_mail` need `full`; `option_<name>` filters need permission for that option; `realtime_authorize` runs only for `private-<slug>-…` channels; `wp_privacy_personal_data_exporters`/`_erasers` need `users` and `content:read`.
- **Every change:** capability + nonce in each form and AJAX call (APIs, `csrf: false` exception: secure-plugins).
- **Browser (enforced):** admin screens are never framed or loaded by public-page scripts: public features use the plugin's own nonce (`createNonce` / `wp_create_nonce`). No service workers.
- **Programs:** `command` = interpreter name + own file; signals only to own child processes.
- **Data:** content in post types, taxonomies, meta; settings in options; growing records in own tables; no SQL. Files only the plugin hands out (invoices, paid downloads, exports): private files (`rp.files.put` / `rp_file_put`) served with `{file: …}` after checking who asks, never the media library.
- **Languages:** shown text via `__()` / `esc_html__()` (PHP), `__()` (Python), `rp.__()` (JS; Node: `await rp.loadTextdomain()` first), `{{ __("…") }}` (templates); text domain = slug; `%s`/`%d` for variable parts (`rp.sprintf`). RTL works (`is_rtl()`, `rp.isRtl()`, logical CSS like `margin-inline-start`). Translations in `languages/<slug>-<locale>.json` or a language pack plugin (`"runtime": "none"`, only `languages/`; `rustpress-ar.json` translates the admin). `translation_strings` lists strings; `list_languages` shows installed ones.
- **AI tools:** agents can do what the owner can. `addSettingsPage` settings are covered (`get_settings` / `propose_settings`); the rest (create products, log leads, run a report, test email, bookings, forms) gets AI tools with honest risk (`read`, `draft`, `ask`). Load ai-tools first.
- **APIs for apps** (mobile, desktop, another frontend): load api-builder; sign-in is built in.
- **Live updates** (chat, boards, orders, progress): `realtime_status` shows how; no polling or outside service while it works.
- **Lifecycle:** tables and defaults on activation; scheduled tasks removed on deactivation; readme lists what it stores (removable in Tools › Database).
- **Files** ~300 lines, one concern: `plugin.js` wires hooks, work in `lib/` (`require('./lib/orders.js')` works in the sandbox; PHP `require_once __DIR__ . '/inc/…'`, Python packages, Rust modules). Files load once (no speed cost); small files are cheap to find (list_files map, search_files) and change (edit_file), a 50 KB one isn't.
- **Licence** (owner's choice at the identity gate): any, proprietary included; RustPress's plugin and theme exception covers its protocol, hooks, SDKs and starters. Ported or copied GPL code stays GPL; every library you bundle must allow the plugin's licence (no GPL code in a proprietary plugin); never copy RustPress core source. Reusable plugins ship a `LICENSE` file and list third-party licences in the readme.
- **AGENTS.md** maps every code file (role, exports, requires) and lists settings, addresses, tables, hooks, AI tools; update with each change.

## A package, not a monolith
Small plugins that compose (APIs: cheat sheet "Build on another plugin").
- **One job:** core plugin plus add-ons (`shop-core`, `shop-payments-stripe`, `shop-reviews`); ask the owner when a split is a real choice. Don't bundle what the core or another plugin does.
- **Declare hard needs** (`Requires Plugins:` / `"requires"`; `Requires RustPress` / `requires_rustpress` for new core features): RustPress won't activate without them or disable them underneath. Never copy another plugin's code to avoid a dependency.
- **Families:** shared `"group": "Shop"` (plugin.json) / `Plugin Group: Shop` (PHP): listed together, add-ons under what they require; downloadable as one `.package.zip`, installed elsewhere in one go (each checked, activated in dependency order).
- **Optional integrations:** check `isPluginActive` / `is_plugin_active()`, then use its hooks; missing or deactivated → feature quietly off, no breakage or warning.
- **Public contracts only:** others' hooks, REST routes, documented filters; never their tables, options, meta keys, files, CSS classes or internal functions. Need data: use or ask for a hook or route.
- **Offer contracts:** slug-prefixed hooks where others extend (`do_action('shop_core_order_paid', $id)`, `apply_filters('shop_core_cart_total', $total, $cart)`) and REST routes; stable names and arguments (add, don't change; bump the version on contract change); listed in AGENTS.md as the API. Listeners run as the visitor: check capabilities.
- **Behaviour, not looks:** minimal overridable markup (`templates/`, CSS custom properties, slug-prefixed classes); never style the theme's elements.
- **No side effects:** never deactivate, edit or filter another plugin's private hooks; no load-order reliance (use priorities); never assume a theme.
- **Clean in time:** activation creates only its own things; deactivation stops its schedules; removal leaves others' data alone.
