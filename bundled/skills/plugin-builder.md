---
name: plugin-builder
description: How to build RustPress plugins the right way, in any language: ask first, declare instead of hand-writing, least permissions, nonces and CSRF, portable data, no leaks, cleanup, docs, and small composable packages (declared requirements, hooks between plugins, no reaching into others). Load before creating or changing any plugin.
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
   your assumptions. **Identity (before create_project):** only for this site, or reusable on other
   sites? Then name, slug, author, author URL, description, licence. A reusable plugin never carries
   this site's name; offer to brainstorm 3–5 names. Suggest defaults from memory, let them choose.
2. **Pick the runtime: best for the job, among what this server has.** `site_overview` lists the
   plugin runtimes installed here (versions, what's missing, how to install it). Choose the best fit
   for the job; if that one isn't installed, don't build for it and don't silently switch: tell the
   owner (ask_owner) why it's the best fit, what installing takes (the command, who runs it), and
   the best installed alternative with its trade-offs, recommending one. Install it: wait until
   `site_overview` shows it. Refused: build with the alternative. The same for every runtime and
   language (PHP, Python, Node, Rust's build tools).
   Speed, measured on a release build: Each call into the plugin and each call it
   makes back into the core cost, measured on a release build:
   - `"runtime": "js"` (sandboxed JavaScript) or `wasm` (Rust and others): ~0.15–0.3 ms per call
     into the plugin, core calls in-process (a few hundredths of a ms). The default for anything
     on the page path.
   - PHP and Python services (`stdio`, kept running), Node services (`http`): ~1 ms per call into
     the plugin and ~1–1.5 ms per core call (HTTP to the core). Use them only for what the sandbox
     can't do (a Composer or pip package, native libraries, long-running connections), and keep
     their hooks off busy pages (scope).
   - A program started per call (`stdio` without a server mode): 10–50 ms per call. Never on the
     page path; only for rare admin or scheduled work.
   The SDKs keep an object's meta for the rest of a call and reuse their connection to the core,
   but the fewer calls the better in every runtime.
3. **Read the SDK** for the language (rustpress_docs sdk-js / sdk-php / sdk-python / sdk-rust) and
   the plugins cheat sheet. If something isn't there, it doesn't exist: say so and use
   report_core_issue rather than working around the core.
4. **Declare before you write code.** Use what the core draws and checks: settings pages
   (`addSettingsPage`), meta boxes and registered meta for fields, block types with attributes for
   anything placed in content, plugin templates for your content types, dashboard widgets, AI tools.
   Hand-written screens only when nothing declarative fits.
5. **Build, then check:** check_project, test every address and screen as an administrator, an
   editor and a visitor, then propose_install.

## Rules
- **Screens on every device:** admin pages and front-end output work at 360 px and up: no
  horizontal scroll, 44 px touch targets, tables that become cards or scroll inside their box. When
  one layout can't do it without compromise, render a variant per size.
- **Styled controls only:** admin screens use the admin classes (`button`, `button-primary`,
  `button-link-delete`, `regular-text`, `large-text`, `widefat`); front-end output uses the active
  theme's styles or the plugin's own small stylesheet. Never a bare browser-default button or input.
- **Menu icon:** a specific Lucide icon that says what the screen is (find_icons; `shopping-cart`,
  `calendar-days`, `mail`, `ticket`), not `plugins`, `folder` or `file`, and not one another menu uses.
- **Fast, and measured:** after the plugin is installed, call `time_request` on every page and
  REST route it adds (and on a normal page, to see its cost there). Aim for under 200 ms and a
  handful of queries, uncached. Slower: find the cause (a query per item, a missing index, work on
  every request, outside calls without a timeout or cache), fix it, propose the update and time it
  again. Report the numbers to the owner.
- **Fewest plugin calls for the same result.** Every hook the core calls into the plugin is a
  round trip; aim for a handful per page per plugin (`time_request` shows calls per plugin), and
  design for it from the start:
  - one call renders a whole section: a block or shortcode that outputs the product grid, not a
    filter per card or per title;
  - declare instead of hooking: settings pages, meta boxes, block attributes, assets, address
    maps (`addLinkRewrite`), scope; the core does these without calling the plugin;
  - no hooks that fire per item (`the_title`, `post_class`, link filters, `get_post_metadata`)
    unless the feature truly needs every item changed;
  - one hook per page for page-wide work (`wp_footer` once, not several actions for one feature);
  - don't make other plugins call you per item: a value they ask for repeatedly (currency, prices,
    settings) goes in one filter call per request (memo by `rp.request().id`) or in an option they
    read once.
  If a plugin needs more than ~10 calls on a page, say why in AGENTS.md.
- **Declare where it runs.** A plugin's filters and actions run on every request unless it says
  otherwise: set `"scope"` in plugin.json (`areas`: front/admin/rest, `paths` like `/shop/*`,
  `exclude_paths`, `post_types`, `pages`: home, single, archive…; PHP: `Load On:` / `Load On Paths:`
  headers). A shop's checkout logic doesn't belong on blog posts; an importer only in the admin.
  Shortcodes, blocks, REST routes and admin pages work wherever they're used regardless. The owner
  can change it (Plugins › Where it runs, or ask an agent: `propose_plugin_scope`).
- **Addresses: declare them, never filter every link.** A filter on `post_type_link`, `term_link`,
  `post_link` or `page_link` is a plugin call for every link on every page (a shop home page builds
  100+). Instead: `rewrite: {slug: 'product'}` on the post type or taxonomy (the owner can change
  it under Settings › Permalinks), and for anything more (`/rpshop_attribute/brand/x/` →
  `/brand/x/`) `rp.addLinkRewrite('/rpshop_attribute/brand/', '/brand/')` (`rp_add_link_rewrite`,
  `add_link_rewrite`, `.link_rewrite`): the core rewrites the links, answers the new addresses and
  redirects the old ones, with no call per link and no rewrite rules.
- **Data for themes' post lists** (a price, a rating, stock): the `rp_post_data` filter, called once
  per list with `(data, posts, where)`: a list of objects (one per post, in order), the posts
  (`id`, `type`, `slug`) and `"list"` or `"single"`. Register it with 3 accepted arguments, load
  what you need for all the ids in one query, and return the list with your fields added; templates
  read them as `post.data.price`. Never a filter per post for this.
- **Hooks that run per item** (link filters, `the_title`, `the_content` in lists, `post_class`):
  keep them rare and cheap, or use a declarative feature; each is a plugin call per item.
- **Globals are shared.** A plugin's top-level variables live on between calls and visitors (in
  the sandbox and under Node): fine for caches keyed by something safe, never for one visitor's
  data. Per-request memos key by `rp.request().id`.
- **Few host calls per request.** Every option, query, cache or REST call from the plugin is a
  round trip to the core. Count them for the busiest actions (add to cart, a list page) and cut:
  - one query for a list (`queryPosts` with meta and tax queries), never one call per item; ask
    for many media items, terms or options at once;
  - a memo for the current request, keyed by `rp.request().id` and replaced when the id changes
    (at most one request's data, so it never grows);
  - things that rarely change (page links, image addresses, settings-derived values) in the
    object cache (`wp.cache.set(key, value, {group, ttl})`, `wp_cache_set`), cached empty answers
    too, and the group emptied when its source changes (`rp_settings_saved`, save hooks).
- **Time POST and AJAX actions too.** `time_request` does GET only; for an add-to-cart or a form,
  the owner's browser shows the core's `Server-Timing` header (database queries and total time) on
  every response to an administrator (DevTools › Network › Timing). Ask the owner for those numbers
  or log your own timings, and say plainly what you did not measure.
- **AI tools:** agents should be able to do what the owner can do with the plugin. Settings made
  with `addSettingsPage` are covered already (`get_settings` / `propose_settings`). For the rest
  (create products, log leads, run a report, send a test email), add AI tools; load the ai-tools
  skill first (naming, risk, approval, testing them).
- **Plain text, no entities** in titles, labels and stored values (’ ' &, not &#39; &amp;).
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
  Files only the plugin hands out (invoices, paid downloads, exports) go in its private files
  (`rp.files.put` / `rp_file_put`), served from a page or route with `{file: …}` after checking
  who asks; never in the public media library.
- **Output:** escape everything (`esc`, `esc_html`, `esc_attr`, `esc_url`); return only the fields a
  visitor may see; per-visitor pages are not cacheable.
- **Speed:** nothing slow on page views; slow or failure-prone work (calling another service, sending
  in bulk, rebuilding) goes to a background job (`rp.queue.push` / `wp_rs_queue_push`, retried with
  backoff; `unique` for work requested repeatedly), recurring work to a scheduled event; scripts only where used
  (`where`), `defer`, no frameworks for small widgets.
- **Accessibility:** plugin UI follows the accessibility skill (labels, keyboard, focus, contrast).
- **Translations:** user-facing strings through `__()` / `esc_html__()` in PHP.
- **Lifecycle:** create tables and defaults on activation; remove scheduled tasks on deactivation;
  say in the readme what the plugin stores (the core can remove it from Tools › Database).
- **AI:** when the plugin manages something an owner might ask an agent to do (products, bookings,
  forms), register AI tools with honest risk levels (`read`, `draft`, `ask`).
- **Files:** small files, one concern each (about 300 lines): `plugin.js` wires hooks, the work
  lives in `lib/` (`require('./lib/orders.js')` works in the sandbox too; PHP `require_once
  __DIR__ . '/inc/…'`, Python packages, Rust modules). No speed cost: files load once. Small
  files are cheap to read and to rewrite with write_file; a 50 KB file is neither.
- **Languages:** every text the plugin shows goes through `__()` (PHP, Python), `wp.__()` (JS; under
  Node `await wp.loadTextdomain()` first) or `{{ __("…") }}` in its templates; the plugin's slug is
  its text domain, `%s`/`%d` mark the changing parts (`wp.sprintf`). Its admin screens and front
  end work right to left (`is_rtl()`, `wp.isRtl()`, logical CSS like `margin-inline-start`).
  Translations: `languages/<slug>-<locale>.json` in the plugin, or a separate language pack
  plugin (`"runtime": "none"`, only `languages/` files: `rustpress-ar.json` translates the admin).
  `translation_strings` lists what to translate; `list_languages` shows what's installed.
- **Docs:** AGENTS.md maps every code file (role, exports, what it requires) and lists settings,
  addresses, tables, hooks and AI tools. Update it with each change.

## A package, not a monolith
Plugins are small, focused and reusable; each does one job well and composes with others.
- **One job.** Split a large request into a core plugin and add-ons (`shop-core`, then
  `shop-payments-stripe`, `shop-reviews`) instead of one plugin that does everything. Ask the owner
  when a split is a real choice. No bundled copies of what another plugin or the core already does.
- **Hard needs are declared, not assumed.** If the plugin can't work without another one, say so:
  `Requires Plugins: shop-core (>=1.2)` in the PHP header, `"requires": ["shop-core (>=1.2)"]` in
  plugin.json, plus `Requires RustPress` / `requires_rustpress` when it uses something new. RustPress
  then refuses to activate it until they are there and refuses to turn them off under it. Never
  copy another plugin's code in to avoid the dependency.
- **A family ships as one package.** Plugins built to work together share a `"group": "Shop"` in
  plugin.json (or `Plugin Group: Shop` in the PHP header) so the Plugins screen lists them
  together, add-ons under what they require. The owner can download the family as one
  `.package.zip` and install it on another site in one go (each plugin checked, turned on in
  dependency order).
- **Optional integrations are checked, never assumed.** `isPluginActive('shop-core')` /
  `is_plugin_active()`, then listen to that plugin's hooks; when it isn't there, the feature quietly
  stays off. Nothing may break or warn because an optional plugin is missing or deactivated.
- **Talk through public contracts only.** Other packages' hooks, REST routes and documented
  filters: yes. Their tables, options, meta keys, files, CSS classes or internal functions: never
  (they change without notice). Need data from another plugin? Use or ask for a hook or route.
- **Offer your own contracts.** Fire slug-prefixed hooks at the points others will want to extend
  (`do_action('shop_core_order_paid', $id)`, `apply_filters('shop_core_cart_total', $total, $cart)`),
  expose REST routes for data, keep their names and arguments stable (add, don't change; bump the
  version when a contract changes) and list them in AGENTS.md as the plugin's API. You may fire
  only your own hooks, those of plugins you require, and shared ones nobody owns (`the_content`);
  RustPress refuses `init`, `save_post`, `rp_…` and other plugins' hooks. Listeners run as the
  visitor, never as an administrator, so check capabilities as usual; `context.fired_by` says which
  plugin fired a hook when it wasn't the core.
- **Behaviour, not looks.** Plugins provide data and features with minimal, overridable markup
  (templates in `templates/`, CSS custom properties, classes with the slug prefix) so any theme can
  restyle them; never style the theme's own elements.
- **No side effects on others.** Never deactivate, edit or filter another plugin's private hooks
  to change its internals; never rely on load order (use hook priorities); never assume a theme.
- **Clean boundaries in time too.** Activation creates only the plugin's own things; deactivation
  stops its schedules; removal leaves other packages' data alone.

