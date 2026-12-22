# RustPress plugin protocol

A plugin is a folder in `wp-content/plugins/`. It can be written in **any language**. The core
talks to every plugin with the same JSON messages; only the transport differs.

## Runtimes

| runtime | how it runs | good for |
|---------|-------------|----------|
| `js`    | JavaScript run inside the core: QuickJS compiled to WebAssembly, the same sandbox as `wasm`. Nothing to install | most plugins: filters, shortcodes, blocks, REST routes, admin pages |
| `stdio` | the core starts the program for each request, writes the request to stdin and reads one JSON reply from stdout | PHP, Python, Ruby, shell, compiled binaries; simple plugins |
| `http`  | a long-running service; the core POSTs the request to it. Either a `serve` command the core starts (with `{port}` / `$PORT`) and stops, or a vendor's `url` (Remote plugins, below) | busy plugins, any web stack; remote plugins whose code stays with the vendor |
| `wasm`  | a WebAssembly module run inside the core by wasmtime, sandboxed, with a time limit per call | fast, safe plugins in Rust, C, Zig, AssemblyScript, TinyGo… |

Where the host refuses local TCP, the core talks to SDK-based programs over their pipes instead of
ports (same requests and replies, host calls included): PHP plugins in a kept-running worker that
forks a fresh copy per call, Node.js services in `WP_RS_MODE=pipe` (the SDK's `wp.run()` handles
it; the plugin's own `console.log` goes to the site log). Nothing changes in plugin code.

An `http` service answers only requests whose `X-WP-RS-Token` header equals `$WP_RS_CALL_TOKEN`
(new each time the core starts it; unset: `$WP_RS_TOKEN`), compared in constant time; anything
else gets 403. The SDKs do this; a service written without one must too.

`stdio` and `http` (`serve`) programs run in the OS sandbox on Linux: they read their own folder,
the SDK, uploads and their interpreter; they write only their data folder (`plugin-files/<slug>`,
or the `files` host op) and `$TMPDIR` (also `$HOME`); TCP only to `WP_RS_API` (and a service's
own `$PORT`), no UDP or unix sockets: other sites through the `http` host op (`network`
permission). With cgroups: a memory cap, 128 processes, one CPU; without them, a process cap.
`command[0]` is an interpreter (`php`, `python3`, `node`) or a file in the plugin's folder.
Programs can't signal the server or processes outside their own group. Browser side: admin
screens are never framed or served to other pages' scripts, and only the core's service worker
is allowed (the whole site as one app: Settings › General › App; plugin apps aren't available yet;
add pages to its offline list with `rp_offline_urls`, see Hooks).

## Manifest: `plugin.json`

```json
{
  "name": "My Plugin",
  "version": "1.0.0",
  "description": "What it does.",
  "author": "You",
  "runtime": "stdio",
  "entry": "main.py"
}
```

* `stdio`: `entry` is run by extension (`.php` → php with the SDK prepended, `.js` → node,
  `.py` → python3, `.rb` → ruby, otherwise executed directly), or give `"command": [...]`.
* `http`: `"serve": ["node", "server.js"]` (a service the core starts and keeps running), or
  `"url": "https://plugins.example.com/hook"`: a remote plugin on its vendor's server (https,
  install handshake and signed calls: see Remote plugins).
* `wasm`: `"entry": "plugin.wasm"` (a `.wat` text module works too).
* `"scope"` (any runtime): where the plugin's filters and actions run, so other requests skip it:
  `{"areas": ["front", "admin", "rest"], "paths": ["/shop/*"], "exclude_paths": ["/shop/admin/*"],
  "post_types": ["product"], "pages": ["front_page", "home", "single", "page", "archive", "search", "404"]}`.
  Empty or missing: everywhere. PHP headers: `Load On: front, admin` and `Load On Paths: /shop/*, /cart`.
  Shortcodes, blocks, REST routes, admin pages and scheduled events aren't limited. The owner can
  change it under Plugins › Where it runs.
* `js`: `"entry": "plugin.js"`, written with the JavaScript SDK exactly like a Node plugin
  (`const rp = require('rustpress')(); … rp.run();`). In the sandbox the SDK and the plugin's
  own `.js` and `.json` files can be required (`require('./lib/orders.js')`, relative to the file,
  joined into one script when the plugin loads, so it costs nothing per call); no npm packages; `await rp.getOption()` and the other host calls work; there is no `fetch`, timers,
  files or `process`. The plugin's code runs once per loaded copy; a copy serves up to 100 calls
  (fewer after an error or when it grows past 32 MB), so top-level variables last briefly and are
  shared between visitors: caches only, never one visitor's data. Each call has a time budget,
  and a copy at most 64 MB of memory.

A folder with a classic PHP plugin file (a `Plugin Name:` header comment) needs no manifest.

### Filters that hide: `fail_closed`

```json
{"fail_closed": ["the_content", "get_the_excerpt"]}
```

PHP header: `Fail Closed: the_content, get_the_excerpt`. When the plugin's filter on one of these
hooks fails (an error, a timeout, a vendor down) or the plugin is on but not running, the value is
emptied (`""`, `false`, `[]`) instead of passed on unfiltered. For paywalls and members-only
content. Other filters keep their value on failure. Turning the plugin off removes it.

### What a plugin needs: `requires`

```json
{"requires": ["shop-core", "payments (>=1.2)"], "requires_rustpress": "0.1.4"}
```

PHP header comment (and a theme's `style.css`): `Requires Plugins: shop-core, payments (>=1.2)` and
`Requires RustPress: 0.1.4`. A package is not activated until every plugin it requires is
installed, active and at least the version given, and the site runs that RustPress. A required
plugin can't be deactivated or deleted while something active needs it (the Plugins screen says
which). Active plugins load requirements first; one whose requirement is gone doesn't load (its
row shows why) instead of failing half way. Updating a plugin reloads the active plugins that
require it, so none keeps running against its old code.

A minimum version is `(>=1.2)`, `>=1.2`, `(>=v2)` or `(>=1.2-beta)`; ranges and other operators
(`>=2, <3`, `<3`, `~1.2`) aren't supported, and a requirement RustPress can't read keeps the
package off (its row says how to write it). Requirements are checked again whenever plugins
load. Plugins that require each other can still be turned off one by one.

Declare only hard needs. Anything optional is an integration you check for: `isPluginActive(slug)`
/ `is_plugin_active()` and listen to the other plugin's hooks. Packages talk through hooks and
REST routes, never by reading each other's tables, options or files.

### Packaging and signing

A plugin installs from a `.zip`: one folder (its slug) with the plugin's files, or the files at
the top level. A `.package.zip` (or a zip with `package.json` `{"type": "rustpress-package"}`)
holds several plugin folders installed together. Paths with `..` or a root, links and the same
file twice are refused; at most 20,000 files and 512 MB unpacked.

Signing is optional. Make a key once and keep it private, then sign each release:

```sh
rp plugin keygen publisher.key            # Ed25519, PKCS#8 PEM, readable by you only
rp plugin sign publisher.key my-plugin.zip   # or a plugin folder, or a package zip
```

This writes `rp-signature.json` into the plugin's folder:
`{"format": "rustpress-plugin-signature-v1", "key": "<base64 public key>", "sig": "<base64>", "files": {...}}`.
The signature covers the text `rustpress-plugin-signature-v1\n` followed by one line
`<sha-256 hex> <path>\n` per file, sorted by path (`/` between folders), every file of the plugin
folder except `rp-signature.json` itself (hidden files included; `__MACOSX/` and `.DS_Store` are
left out, as installs drop them). `files` lists the same for error messages and isn't trusted.
Signing a zip signs what an install will unpack and writes the zip back; signing a folder means
the zip must hold exactly those files.

Installs show "Signed by key `xxxx xxxx xxxx xxxx`" (the first 8 bytes of the key's SHA-256) or
"Unsigned". The first signed install pins the key. After that an update must be signed by the
same key: another key, or no signature, is refused. Unsigned plugins update unsigned; an
unsigned plugin that gets a signed update is pinned from then on. Removing the plugin forgets
the key. To move to a new key, publish a release that the owner installs after removing the old
one.

### The directory: list a plugin or theme

Sites browse, install and update from Plugins › Add New and Themes › Add New, and Dashboard ›
Updates (`rp plugin install SLUG`, `rp theme install SLUG` too). Code stays in the publisher's
GitHub repository; github.com/Witsberry/rustpress-directory holds one entry file per package.

**From the dashboard** (Plugins or Themes › Add New › Publish, administrators): connect GitHub
once with a token that has only `public_repo` (stored encrypted, sent only to GitHub); the site
makes a publisher key (download its backup: without it you can't update what you published).
Publish works on an installed plugin in its own folder, or a theme. It signs the package, pushes
its files to `github.com/<you>/<slug>`, releases `v<version>` with `<slug>.zip`, and the first
time opens the entry pull request. Raise the version and press Publish again for each update:
the same version with other files is refused (the same files again change nothing). A repository
you made yourself gets the release only, never a new file tree. Agents ask with
`propose_directory_publish`; the owner approves the exact file list.

Everything the package needs to run is published, `vendor/` and data files it ships included.
Left out, and listed on the Publish screen: hidden files and folders, `node_modules/`, `target/`,
secrets (`.env*`, `rp-config.toml`, `.rp-setup-key`, `rp-signing-key*`, `*.pem`, `*.pk8`, `*.key`,
`*.p12`, `*.pfx`, `*.keystore`, `id_rsa`, `id_ed25519`), `*.sqlite`, `*.sqlite3`, `*.db`, `*.log`,
`*.sql`, `*.bak`, `*.dump`, `wp-config*`, and other non-code files named `*secret*` or
`*credential*` (code files keep any name). A package must not need a left-out file to run.

**Listing page:** `screenshot` and `screenshots/1` … `screenshots/8` (`.webp`, `.png`, `.jpg`;
8 MB at most each, 1200x900 is best) are shown on directory cards (the first) and as a gallery on
the Details page. `icon` (`.svg`, `.png`, `.jpg` or `.webp`, square is best) is the icon on cards
and the Details page; without one, cards show the name's first letter. The directory build makes
every picture WebP (icon cropped square, 256x256; screenshots at most 1200x900), so any size works;
an SVG is drawn, never served. `README.md` (64 KB at most) is the Details page: write it for site
owners (what it does, setup, usage, settings, FAQ). Its images that name one of those screenshots
(`![Settings](screenshots/2.webp)`) are shown; other images stay links.
It is also the repository's page on GitHub: say "RustPress plugin" (or theme) in the title or
first sentence so people searching find it, and link the first mention to
https://rustpress.witsberry.com for readers new to RustPress. `CHANGELOG.md` (`## 1.2.0` then the changes) gives
each published version's commit message and release notes. The listing's
learn-more link is `Plugin URI` / `Theme URI` (plugin.json `plugin_uri`), else `Author URI`
(`author_uri`), else the GitHub repository.

**From GitHub Actions** (the directory README): `rp plugin keygen rp-signing-key.pk8`, the key as
a repository secret, the directory's `templates/release.yml` in `.github/workflows/` (a release
tagged `v1.2.0` gets a signed `<slug>.zip`), then a pull request adding
`entries/plugins/<slug>.json` (or `themes/`):
`{"type": "plugin", "slug": "my-plugin", "repo": "you/my-plugin", "key": "<public key>"}`.

The first listing is reviewed; later releases need nothing there and reach sites within two
hours (the list is rebuilt hourly, sites keep it for an hour). An older version is ignored. Sites
check the signed list, the download's SHA-256 and your key, which they pin on install: only your
key can update your package. Cards show the trust level (Official, Reviewed, Community) and the
access: Sandboxed (`js`, `wasm`) or Full access to the server (PHP, Python, Node, services).
Prefer the sandboxed runtimes.

**After install:** sites keep an untouched copy of what they installed. When an owner changed
files, an update offers "Merge update (keeps your changes)" or "Update and overwrite", and the
owner can send the changes back to you as a pull request on your repository. "Report an issue"
opens a pre-filled issue there: keep Issues on.

**Reports and withdrawal:** anyone can report a listing from its Details page (a pre-filled issue
on the directory repository, or private security reporting for malicious code). The directory's
maintainers can withdraw a package: `"withdrawn": "malicious" | "security" | "policy" |
"abandoned"` and a one-line `"withdrawn_note"` in its entry. It stays in the list, marked, and is
no longer offered, installed or updated. Sites that have it warn their admins (a notification and
a notice on every admin page until it is removed); a malicious one is also turned off once (the
plugin deactivated, or the default theme switched on). Fix the problem, publish a new version and
ask in the directory repository for the withdrawal to be lifted.

### When a plugin fails

A failing filter leaves the value as it was, except on hooks that decide who gets in or what
they may do (`authenticate`, `user_has_cap`, `rest_authentication_errors`,
`registration_errors`, `wp_handle_upload_prefilter`, `realtime_authorize`): there an error or
time-out refuses. Background jobs that fail 5 times in a row rest (1, 5, 30, then 60 minutes)
and the Plugins screen shows the hook and last error. A plugin whose program or module fails to
start 3 times within 10 minutes is turned off, with the reason on the Plugins screen (not one on
those security hooks: its checks keep refusing). Errors your hooks return to visitors never turn
a plugin off.

## Request

```json
{"kind": "filter", "hook": "the_content", "args": ["<p>Hello</p>", 12],
 "context": {"plugin": "my-plugin", "site": {"name": "…", "home": "…", "url": "…"},
             "user": {"id": 1, "roles": ["administrator"]}, "is_admin": false,
             "api": {"base": "http://site/rp-json/", "token": "…"}, "version": "0.1.0",
             "active_plugins": ["my-plugin", "shop-core"], "hooks_elsewhere": ["shop_core_order_paid"]}}
```

`active_plugins`: the plugins running now. `hooks_elsewhere`: hooks another plugin or the core
listens to (the SDKs use it to send a hook the plugin fires to them, without a call for hooks
nobody else hears).

`kind` is always the first key.

Themes' posts get plugin data through `rp_post_data`: one filter call per list, value a list of
objects (one per post, in order), extra arguments the posts (`[{id, type, slug}]`) and `"list"` or
`"single"`. Return the list with fields added; templates read `post.data.<field>`.

Filters and actions also carry `"priority"`: the core sends one call per priority a plugin
registered on a hook, and the plugin runs only its callbacks at that priority (so each runs once,
in order with other plugins'). A sandboxed copy that already has this request's context gets
`"context_same": true` in place of `context`.

| kind | hook | args | reply `result` / `output` |
|------|------|------|---------------------------|
| `describe` | – | – | `result`: what the plugin registers (below) |
| `activate` / `deactivate` | – | – | anything |
| `filter` | hook name | `[value, ...extra]` | `result`: the filtered value (`null` keeps it unchanged) |
| `filter_batch` | hook name | `[[[value, ...extra], [value, ...extra], …]]` (`args[0]` is the list) | `result`: one filtered value per entry, in order (`null` keeps one). Sent only to plugins whose describe says `"filter_batch": true` (every bundled SDK does); others get one `filter` per value |
| `action` | hook name | `[...args]` | `output`: HTML to print where the action fires (`wp_head`, `wp_footer`, `admin_notices`, …) |
| `shortcode` | tag | `[attributes, content or null, tag]` | `result`: replacement HTML |
| `block` | block name | `[attributes, inner HTML, name]` | `result`: rendered HTML |
| `rest` | – | `[{method, route, params, body, headers}]` | `result`: `{status, data, headers}` |
| `admin_page` | page slug | `[{method, get, post}]` | `output`: page HTML |
| `page` | registered path | `[{method, path, params, body, headers}]` | `result`: HTML, or `{status, body, headers}` |

## Reply

```json
{"result": "<p>Hello</p><p>Thanks!</p>", "output": null, "error": null}
```

A non-empty `error` is logged and the hook continues as if the plugin returned nothing.

## Scripts and styles

Describe `"assets": [{"handle", "src", "type": "script"|"style", "deps": [], "version", "in_footer":
true, "strategy": "defer"|"async"|"", "module": false, "media": "all", "where": ["front"|"admin"|"login"|"editor"],
"inline_before": [], "inline_after": []}]`: added on every page of those places (within the plugin's
scope). Any reply may also carry `"assets"`: added to the page being built (what `wp_enqueue_script`
inside `wp_enqueue_scripts`, `admin_enqueue_scripts` (argument: the screen) or `login_enqueue_scripts`
produces). `src` is a file in a sub-folder of the plugin (`js/app.js`, `assets/app.css`), an address on
this site, or an http(s) address. RustPress prints each handle once, dependencies first: styles and
head scripts in the head, other scripts before `</body>`. Files in the plugin (and theme) are linked by
content-hashed names (`app.3fa9c1d2e0.js`, cached for a year and renamed when the file changes), so
`version` doesn't need bumping; external addresses keep `?ver=`. Inline code for a handle is
printed with it (`</script>` escaped). Browser files (js, css, images, fonts, media) in a plugin's
sub-folders are served at `/rp-content/plugins/<slug>/…`; its main and server files are not.

## Blocks in the editor

Describe `"block_types": [{"name": "shop/card", "title": "Product card", "description", "category",
"icon": "image", "keywords": [], "post_types": [], "preview": true, "attributes": {…}}]` (names
`namespace/name`, lower-case, not `core/`). `attributes` is WordPress's map — `{"heading": {"type":
"string", "default": "Sale"}, "count": {"type": "integer", "minimum": 1}, "size": {"type": "string",
"enum": ["s", "m"]}, "dark": {"type": "boolean"}, "items": {"type": "array"}}`, with an optional
`"control"` (text, textarea, html, number, url, email, date, time, datetime, color, checkbox, select,
radio, image, file, post, user) and `"label"`, `"description"` — or a list of fields like meta boxes.
The editor offers the block under "From plugins" in its inserter, shows your render on the canvas
(a frame that runs no scripts) and the attributes as a settings form in the Block panel, and saves `<!-- wp:shop/card {"heading":"…"} /-->`
(only values that differ from the default). Every page view renders it with `{"kind": "block",
"hook": "shop/card", "args": [attributes, inner_html, name]}`; `attributes` holds only declared keys
(plus `className`, `align`, `anchor`), typed, with defaults, and values that don't fit (an unknown
choice, a bad colour, a `javascript:` link) replaced by the default. Escape them in the HTML anyway.
Width: `"supports": {"align": ["wide", "full"]}` (or `true` for both) adds a Width control; the
saved `align` puts `alignwide` or `alignfull` on your render's first element (WordPress's
classes; the theme styles them). The Rust SDK's `block_type` passes it; the JS, PHP and Python
helpers don't yet. The plain canvas uses the theme's `theme.json`
`settings.layout.contentSize` and `wideSize`.
Theme templates can place it too, `{{ block("shop/card", heading="…") }}`: the same call, with
attributes checked strictly (an unknown key or a value that doesn't fit is a template error).

Editor-only scripts: assets with `"where": ["editor"]`, or enqueued inside `enqueue_block_editor_assets`.
They run before the editor starts; `rpBlocks.registerEdit(name, (el, ctx) => {…})` replaces the
settings form with your own UI in `el`: `ctx.attributes` (a copy), `ctx.setAttributes({…})` (saves and
refreshes the preview), `ctx.name`, `ctx.postId`, `ctx.images` (the media library's images),
`await ctx.chooseMedia({type: 'image'})` (the media dialog). Array
and object attributes (a slider's slides, a builder's layout) are edited this way.

The editor keeps Gutenberg content as it is: blocks it doesn't change are saved byte for byte, so
posts made in WordPress, and blocks it has no settings for, survive. Editor scripts and browser
agents can read and change the post as block markup: `rpEditor.value()`, `rpEditor.blocks()`
(`[{name, attributes, html, innerBlocks}]`), `rpEditor.setValue(markup)`, `rpEditor.insert(markup, index?)`,
`rpEditor.save()`.

## Rewrite rules and query variables

Describe `"rewrite_rules": [{"regex": "^events/([0-9]{4})/?$", "query": "index.php?post_type=event&event_year=$matches[1]", "after": "top"|"bottom"}]`
and `"query_vars": ["event_year"]`. Top rules are tried before the core's addresses, bottom ones only
when nothing else matched; core addresses (rp-admin, rp-json, rp-content, rp-login) can't be
rewritten. Core arguments in the query (p, page_id, pagename, name + post_type, post_type, cat,
category_name, tag, s, paged, author, m) choose what is shown; the plugin's variables appear in
`context.query.vars` (also from the query string, `?event_year=2026`). A rule that sets only the
plugin's variables shows the home view: pick a template with the `template_include` filter (a
template name that doesn't exist falls back to the core's choice).

Endpoints: `"endpoints": [{"name": "orders", "places": 4160}]` (WordPress's EP_* mask: EP_ROOT 64,
EP_PAGES 4096, EP_PERMALINK 1, EP_CATEGORIES 512…; 0: pages). Any address of those places followed
by `/orders/` or `/orders/<value>/` shows that address with the query variable `orders` (or
`query_var`) set to `""` or the value, under every permalink structure. A variable that is set but
empty is `""`, not the default, in every SDK: pass a default (`null`, `None`, `false`) to tell the
tab from other pages. JS `rp.addRewriteEndpoint('orders', rp.EP_ROOT |
rp.EP_PAGES)`, PHP `add_rewrite_endpoint( 'orders', EP_ROOT | EP_PAGES )`, Python
`add_rewrite_endpoint("orders", EP_ROOT | EP_PAGES)`, Rust `reg.endpoint("orders", EP_ROOT | EP_PAGES)`.

## Templates for your content types

A plugin that registers a content type or taxonomy can ship its pages as templates in
`templates/` (MiniJinja, the same context as theme templates): `single-<type>.html`,
`single-<type>-<slug>.html`, `archive-<type>.html`, `taxonomy-<taxonomy>.html`,
`taxonomy-<taxonomy>-<term>.html`. They are used when the active theme has no file of that name
(a theme overrides a plugin's template by shipping the same file). Plugins only provide templates
for types and taxonomies they registered; partials live in their own folder and are included as
`{% include "plugins/<slug>/templates/parts/card.html" %}`. Wrap the page in the theme's layout:

```html
{% extends layout %}
{% block main %}<article class="shop-product"><h1>{{ post.title }}</h1>{{ post.content|safe }}</article>{% endblock %}
```

`layout` is the theme's `parts/base.html`, or a plain accessible core layout for themes without
one. Add data with the `template_context` filter (the context and the template name), and switch to
another of your templates with `template_include`.

Markup printed from code (a shortcode, a block render, a route, an account section) uses the same
folder: `{"op": "render_template", "name": "checkout/form.html", "context": {...}}` returns
`{"html"}` (or `{"error"}`), as WooCommerce's `wc_get_template_html()`. Only `.html` templates. The
template sees only the given context plus `site`, `theme_url`, `theme_uri` and `year` (no request
data), HTML-escaped as page templates; mark HTML you sanitized with `|safe`. `{{ __("Cart") }}` in a
plugin's template looks in the plugin's text domain (its slug) first, then the theme's and the core's.
Render a list with one call and loop (or `{% include %}` a row part) inside the template: each call
costs a host round trip and a lookup (~50 µs), so 50 rows as 50 calls add ~3 ms, as one call ~0.1 ms. SDKs:
`rp.renderTemplate(name, context)`, `rp_render_template( $name, $context )`, `render_template()`.

Themes override any plugin template, whole pages and parts alike, with
`templates/plugins/<slug>/<file>` (child theme first, then parent): every load of
`plugins/<slug>/templates/<file>` (render_template, page templates, `{% include %}`, `{% extends %}`)
takes the theme's copy when there is one. The plugin must ship the file (the theme's copy replaces
it, never adds a new name), and an override can't include the original it replaces. The
`rp_plugin_template` filter (the `plugins/<slug>/templates/<name>` path, slug, name) may hand a
render to the template of an active plugin that requires this one (a child plugin).

Templates the owner picks per post (a page builder's canvas or full-width layout, a landing page):
`"page_templates": [{"file": "landing.html", "label": "Landing page", "post_types": ["page", "post"]}]`
(SDKs: `rp.registerPageTemplate(file, {label, postTypes})`, `rp_register_page_template( $file, $label, $post_types )`,
`register_page_template(file, label=, post_types=)`, `.page_template(json!(…))`). `file` is a name inside
your `templates/` folder; no `post_types`: pages. The editor's Template list offers them (non-hierarchical
types get a Template box), and `_wp_page_template` stores `plugins/<slug>/templates/<file>`. Only declared
templates of active plugins for that type are used; any other stored value falls back to the theme.

The core's blank canvas, `rp/canvas.html`, is offered for every type with a Template list: the theme's
styles and `wp_head`/`wp_footer`, no header, footer or sidebar. Extend it for a page you draw whole:
`{% extends "rp/canvas.html" %}{% block main %}…{% endblock %}` (its default `main` prints the content).

Header and footer builders: filter `rp_template_parts` (`{}`, template name) once per page and return
`{"header": "<header>…</header>", "footer": "<footer>…</footer>"}` (either may be left out). Themes print
`parts.header` / `parts.footer` in place of their own (bundled themes and the core layout do:
`{% if parts.header %}{{ parts.header|safe }}{% else %}…{% endif %}`); `wp_footer` prints either way.

Finished HTML (a builder's saved output): start `post_content` with `<!-- rp:raw -->` and `the_content`
adds no paragraphs (`wpautop`) or curly quotes (`wptexturize`); shortcodes, blocks and image tags still
run. Costs nothing per post (WordPress builders' `remove_filter('the_content', 'wpautop')` would have to
run for every post).

Theme colours and fonts for builders' pickers: `{"op": "design_tokens"}` (no permission) returns
`{"theme", "colors": [{"name": "--accent", "value": "#b7410e", "css": "var(--accent)"}], "fonts": [...],
"variables": {...}}`: the `:root` custom properties of the theme's style.css (parent, then child), Tailwind
`@theme`, and the owner's Theme Options colours (`--opt-…`). Store the `css` value so pages follow a theme
change. SDKs: `rp.designTokens()`, `rp_design_tokens()`, `design_tokens()`.

## Custom fields (meta boxes)

Describe `"meta_boxes": [{"id", "title", "post_types": ["product"], "context": "normal"|"side",
"fields": [...], "render": false, "keys": [], "capability": ""}]` and `"meta": [{"post_type", "key",
"type", "default", "show_in_rest"}]`.

* **Declared fields** (`render: false`): RustPress draws them on the post editor, checks every
  value and saves it as post meta under `key`. Field: `{"key", "label", "type", "description",
  "placeholder", "default", "required", "options", "min", "max", "step", "post_type", "fields"}`.
  Types: `text`, `textarea`, `html` (filtered like an author's HTML), `number`, `url`, `email`,
  `date`, `time`, `datetime`, `color` (#rrggbb), `checkbox` ("1" or ""), `select` / `radio`
  (`options`: `["s", "m"]`, `[{"value", "label"}]` or `{"s": "Small"}`), `image` / `file` (a media ID), `post` (an ID
  of `post_type`), `user` (a user ID), `repeater` (rows of `fields`, saved as a JSON list). A
  wrong value stops the save and tells the editor what to fix. Fields are registered meta too
  (shown in the REST API unless the key starts with `_`; `show_in_rest` overrides).
* **Drawn boxes** (`render: true`): RustPress asks `{"kind": "meta_box", "hook": "<id>", "args":
  [post]}` for the HTML (filtered: form controls allowed, no scripts or event handlers). On save,
  `save_post` handlers see the submitted form in `context.request.post` (`$_POST` in PHP) and
  write with `update_post_meta`.
* **Registered meta**: a type (`string`, `integer`, `number`, `boolean`, `array`, `object`), a
  default, and `show_in_rest` (also for keys starting with `_`). The REST API returns typed values
  and refuses values of the wrong type. `"revisions": true` (PHP `revisions_enabled`, JS
  `{revisions: true}`) keeps the key with each revision (a builder's layout, up to 4 MB): a save that
  changes only it still starts a revision, `/wp/v2/<type>/<id>/revisions` shows it (with
  `show_in_rest`), and restoring brings it back. Ops: `{"op": "revisions", "id": <post>}` (newest
  first; `content:read`), `{"op": "restore_revision", "id": <revision>}` (`content:write`; fires
  `wp_restore_post_revision`). SDKs: `rp.revisions` / `rp.restoreRevision`, `wp_get_post_revisions` /
  `wp_restore_post_revision`, `post_revisions` / `restore_revision`. Only saves through the editor,
  REST or `wp_insert_post` start revisions, not single `update_post_meta` calls.

Boxes may also target user profiles (`"object": "user"`) or terms (`"object": "term", "taxonomies":
["category"]`): their fields appear on the profile and term edit screens and are saved as user or term
meta. The profile screens fire `show_user_profile` / `edit_user_profile` (print fields) and
`personal_options_update` / `edit_user_profile_update` (save; the form is in `context.request.post` /
`$_POST`); term screens fire `{taxonomy}_edit_form_fields` and `edited_{taxonomy}`.

User, term and comment meta: `get_user_meta` / `update_user_meta` / `delete_user_meta` (`user_id`,
`key`, `value`), the same for `term` (`term_id`) and `comment` (`comment_id`). Keys named after the
plugin need no permission (for users: the signed-in user's own account); others need `users` /
`content:read` / `content:write`. Roles, capabilities, user level, sessions, passwords and the core's
`rp_`/`wp_` keys are never readable or writable.

Host operations: `{"op": "get_post_meta", "post_id", "key"}` (empty key: all), `update_post_meta`
(`value`), `delete_post_meta`, `add_post_meta` (`value`, `unique`: only when the key has none,
else ok false). A key can hold several values, as in WordPress: `"all": true` on get answers every
value (a list; no key: a map of lists), `prev` on update and `value` on delete touch only rows
holding that value. The same for `user`, `term` and `comment` meta. Keys named after the plugin (`<slug>_…`,
`_<slug>_…`), need no permission; others, even ones it declared, need `content:read` / `content:write`. Keys starting
with `_wp_` / `_rp_` belong to the core. A signed-in user must be allowed to edit the post.
SDKs: `rp.addMetaBox(id, {title, postTypes, context, fields, keys}, render?)`,
`rp.registerMeta(type, key, {type, showInRest, objectType})`, `rp.getPostMeta(id, key, single = true) /
updatePostMeta(id, key, value, prevValue?) / addPostMeta(id, key, value, unique?) / deletePostMeta(id, key, value?)`;
PHP `rp_register_meta_box`, `add_meta_box`, `register_post_meta`, `get_post_meta`, `update_post_meta`,
`delete_post_meta`, `add_post_meta` (WordPress's arguments); Python `add_meta_box`, `register_meta(...,
object_type=)`, `get_post_meta(id, key, single=True)`, `update_post_meta(..., prev_value=)`,
`add_post_meta(..., unique=)`, `delete_post_meta(..., value=)`; Rust `get_meta`, `get_meta_all`, `update_meta`,
`update_meta_where`, `add_meta`, `delete_meta`, `delete_meta_value`. The same for user, term and comment meta
(`getUserMeta`, `add_term_meta`…). Registered meta is typed and in the REST API for posts and comments:
`register_meta( 'comment', 'shop_rating', array( 'type' => 'integer', 'show_in_rest' => true,
'object_subtype' => 'review' ) )`, JS `registerMeta(null, 'shop_rating', {objectType: 'comment', type:
'integer', showInRest: true})`, Python `object_type="comment"`. Comment meta in REST: only the plugin's own
`<slug>_…` keys unless it has `content:read`; the first plugin to register a key owns it. User and term
meta registered works but isn't typed or in the REST API.

Comments REST (`/wp/v2/comments`), as in WordPress: lists show `type=comment` (with the empty type of
older databases) unless asked (`type=review`, `type=review,comment`, `type=pings`, `type=any`; another
type than `comment` needs a plugin call or `edit_posts`); PHP `get_comments()` asks for every type unless
given `type`. Visitors see only comments on published, viewable posts. Create and update take `type` (a plain name,
≤20 characters; other than `comment` only from plugins' `rest` calls and users who may edit the post, so
a visitor can't post a review the plugin didn't check) and `meta` (registered `show_in_rest` keys, as
their type, saved before `comment_post` fires; other keys are left out; null deletes; same rights as
`type`). The comment form's type comes from `preprocess_comment` (return `type: 'review'`). `meta` in answers
holds those keys (`[]` when none is registered). `_fields=id,type,meta.shop_rating` (or `_fields[]=`) picks
fields, nested with dots, in HTTP requests and plugins' `rest` calls alike.

## The visitor's request and cookies

`context.request` during a visitor's request: `{"id", "method", "path", "get": {…}, "cookies": {…},
"ip", "user_agent", "referer", "https", "post"}`. `cookies` holds only the plugin's own cookies,
named `rp_<slug>__<name>` in the browser and `<name>` here; the login cookie and other plugins'
cookies are never shown. `post` is what the request submitted: form fields as an object
(`name[]` gives a list, otherwise the last value wins) or a JSON body as it is, for a plugin
page, an AJAX action or any hook during a POST; null for GET. While a post is saved in the
editor it is that form. In scheduled tasks and the command line there is no request (only
`post`, null).

`{"op": "set_cookie", "request": "<context.request.id>", "name", "value", "max_age": seconds (0 =
until the browser closes, -1 = delete), "path": "/", "http_only": true, "same_site": "Lax"}` sets
`rp_<slug>__<name>` on the response (Secure on https; values up to 3,500 characters: keep data on
the server and an id in the cookie). Pages for visitors carrying `rp_` cookies are never shared by
the page cache or the Cloudflare rule, and a page that sets one isn't cached.

`{"op": "query_posts", "args": {WP_Query arguments}, "meta_keys": [], "fields": "ids"|"",
"content": false}` → `{"posts": [{id, type, status, slug, title, excerpt, date, modified, author,
parent, menu_order, url, featured_media, protected, content?, meta?}], "found_posts",
"max_num_pages"}`. Arguments: post_type (or "any"), post_status, posts_per_page (at most 1000),
paged, offset, p, name, post_parent, post_parent__in / __not_in, post_name__in, author ("1,2,-3"),
author__in / __not_in, s, post__in, post__not_in, post_mime_type, has_password, menu_order, cat
("1,-3"), category_name, category__in / __not_in / __and, tag, tag_id, tag__in / __not_in / __and,
tag_slug__in / __and, year, monthnum, day, m, date_query (year, month, day, hour, minute, second,
week / w, dayofweek, dayofweek_iso, dayofyear with compare, after, before as `2026`, `2026-01`, `2026-01-31` or {year, month, day}, inclusive, column post_date / post_modified (_gmt), relation,
nested), meta_key / meta_value / meta_compare, meta_query (nested `relation` AND/OR; a clause
without value checks the key exists; named clauses (`'price' => array( 'key' => '_price' )`) can be
ordered by; compare =, !=, >, >=,
<, <=, LIKE, NOT LIKE, IN, NOT IN, BETWEEN, NOT BETWEEN, EXISTS, NOT EXISTS; type CHAR, NUMERIC,
DECIMAL, DATE…), tax_query (taxonomy, field term_id/slug/name/term_taxonomy_id, terms, operator
IN/NOT IN/AND/EXISTS/NOT EXISTS, include_children), orderby (date, modified, title, menu_order,
id, name, author, parent, type, comment_count, rand, meta_value, meta_value_num, post__in, a named
meta clause; several: "menu_order title" or {"price": "ASC", "title": "DESC"}), order. An orderby
or date_query that can't be read is an error, never a silently different list. Published content of public types
needs no permission; other statuses, non-public types and private (`_`) meta keys other than the
plugin's own `_<slug>_…` need `content:read`.

`{"op": "wpdb", "sql": "<one statement>"}` → `{"columns", "rows" (strings), "rows_affected",
"insert_id"}` runs SQL from ported WordPress code (the PHP SDK's `$wpdb` and `dbDelta`). The core
parses it (MySQL syntax) and allows: CREATE TABLE for the plugin's own tables (`{prefix}name`;
an auto-increment key must be `id`; types become plugin-table types; running it again adds new
columns, like dbDelta), SELECT/INSERT/UPDATE/DELETE on its own tables, SELECT on posts, postmeta,
terms, term_taxonomy, term_relationships, termmeta, comments and commentmeta with `content:read`.
Never users, usermeta, options, post_password or commenters' emails and IPs (`*` leaves them out).
Functions: COUNT, SUM, AVG, MIN, MAX, LOWER, UPPER, COALESCE/IFNULL, ABS, ROUND, LENGTH,
CHAR_LENGTH, CONCAT, NOW/CURDATE (filled in). Every string value is bound as a parameter;
quoted numbers for numeric columns become numbers; `LIMIT a, b` and `DELETE … LIMIT` are
rewritten for each database.

`{"op": "redirect", "request", "url", "status": 302, "safe": false}` sends the visitor elsewhere
when the request ends (any http(s) address, e.g. a payment page; `safe: true` only this site).

Nonces for the plugin's forms and AJAX: `{"op": "nonce_create", "request", "action"}` →
`{"nonce"}`, `{"op": "nonce_verify", "request", "action", "nonce"}` → `{"valid": bool}`. They
are made for the request's user and session, last 12–24 hours, and are namespaced to the plugin:
they never match the core's or another plugin's. admin-ajax passes `_wpnonce` / `_ajax_nonce`
through to `wp_ajax_*` handlers for checking.

CSRF: requests that change something (POST, PUT, PATCH, DELETE) to a plugin's public address,
admin-ajax action or REST route, and to the comment form, are refused with 419 when they carry
cookies and the browser doesn't show they came from this site (`Sec-Fetch-Site: same-origin`, or
an `Origin`/`Referer` with this host), unless they carry a valid token (`X-CSRF-Token` header or
`_rp_csrf` field, from `GET /rp-csrf`, matching its signed `csrftoken` cookie). Requests without
cookies (webhooks, application passwords) pass. Exceptions: `"csrf": false` on a page or route,
`"csrf_except_ajax": ["action"]` (only actions the plugin answers), and Settings › General ›
"Accept posts from other sites".

`init` and `wp_loaded` (and `admin_init` in the admin) run on every request, as in WordPress,
except for pages served from the page cache.

## Roles and capabilities

Host operations (need the `users` permission): `{"op": "add_role", "role", "name", "capabilities":
["read", …]}`, `remove_role` (only roles this plugin added; never the core's), `add_cap` /
`remove_cap` (`role`, `cap`; the administrator role only gains), `set_user_role` (`user_id`, `role`;
never to or from administrator), `get_role`, `get_roles`, `user_can` (`user_id`, `cap`,
`object_id`: the core's check with ownership and custom types). Granting site-wide capabilities
(manage_options, edit_users, install_plugins, unfiltered_html…) also needs `site`.

Content type and taxonomy names are WordPress keys: lowercase `a-z`, `0-9`, `_`, `-`, at most 20
characters for types and 32 for taxonomies. A name belongs to the first plugin that registers it
until that plugin is deleted; core names, another plugin's names and a `rest_base` the core or
another type uses are ignored with a note on the Plugins screen.

A post type with `"capability_type": "book"` uses edit_books, edit_others_books,
edit_published_books, publish_books, delete_books… for its items and screens; administrators have
them all, other roles get them with `add_cap`. `"capabilities": {"create_posts": "do_not_allow",
"edit_posts": "manage_shop"}` replaces single ones (`create_posts`, the Add New button, defaults to
the edit capability). `map_meta_cap` (`($caps, $cap, $user_id, $args)` → the caps required) and
`user_has_cap` need `full`. `user_has_cap` gets `(allowed, user_id, cap, object_id, {caps, allcaps})`
and answers yes or no; PHP callbacks get WordPress's `($allcaps, $caps, $args, $user)`.

## Public addresses

A plugin can answer at the site root: `"pages": [{"path": "/sitemap.xml", "methods": ["GET"]}]` in
describe (SDKs: `rp.registerPage(path, cb)`, `rp_register_page( $path, $cb )`). `{name}` matches one
path segment and a trailing `*` the rest. Plugin addresses come before the theme's pages, so
`/sitemap.xml` or `/robots.txt` replace the core's. Core paths (`/rp-admin`, `/rp-json`,
`/rp-content`, `/rp-login`, `/rp-cron`, `/rp-comments`, `/rp-log`, `/wp-*`) can't be taken, and an
address already taken by another plugin is refused (both logged), and so is one whose first part
isn't fixed (`/*`, `/{slug}`), which would answer for the whole site. The plugin gets the request
without the site's login cookies or credentials; it may set its own cookies, not RustPress's.
Addresses moved without a call per link: `"link_rewrites": [{"from": "/rpshop_attribute/brand/",
"to": "/brand/"}]` in describe (`rp.addLinkRewrite(from, to)`, `rp_add_link_rewrite()`,
`add_link_rewrite()`, `.link_rewrite()`). Links the core builds that start with `from` start with
`to`; addresses under `to` that nothing else answers are served as under `from`; addresses under
`from` redirect (301) to `to`. Both are `/…/` paths; the core's own addresses can't be mapped, and a
`to` another plugin uses is refused (logged). A post type's or taxonomy's simple base is
`rewrite: {slug}` (changeable under Settings › Permalinks).

The callback's argument: `{"method", "path", "params": {query string, form fields and {name}
parts}, "post": {submitted fields, as in context.request.post}, "body": "<raw text>",
"headers": {…}}`.

## Describe

```json
{"filters": [{"hook": "the_content", "priority": 10, "accepted_args": 1}],
 "actions": [{"hook": "wp_footer", "priority": 10, "accepted_args": 1}],
 "shortcodes": ["hello"], "blocks": ["acme/notice"], "block_types": [{"name": "acme/card", "title": "Card", "attributes": {}}],
 "routes": [{"namespace": "acme/v1", "route": "/items/{id}", "methods": ["GET"]}],
 "post_types": [{"name": "book", "label": "Books", "public": true, "supports": ["title", "editor"]}],
 "taxonomies": [{"name": "genre", "label": "Genres", "object_types": ["book"], "hierarchical": true}],
 "admin_pages": [{"slug": "acme", "title": "Acme Settings", "capability": "manage_options"}],
 "ai_tools": [{"name": "create_product", "description": "Create a product", "risk": "ask", "ability": "content",
               "input_schema": {"type": "object", "properties": {"title": {"type": "string"}}, "required": ["title"]}}]}
```

Post types take WordPress's `show_ui` (in the admin menu; default true) and `show_in_rest` (REST
routes and `/wp/v2/types`; unset: when `public` or `show_ui`). A type kept out of the menu, such as
a shop's variations or coupons, can still have REST routes with `"show_ui": false, "show_in_rest": true`.
Who may read or change its posts is checked per request either way.
They also take `has_archive` (`true`, `false`, or the archive's own address such as `"shop"`; unset:
an archive at the type's base), `publicly_queryable` (pages for visitors; unset: `public`),
`exclude_from_search` (unset: when not public), `"rewrite": false` and `"query_var": false`,
`show_in_menu` (`false`: no menu of its own; a parent such as `"edit.php"` or the plugin's menu slug:
listed under it) and `menu_position`.
Taxonomies take `show_ui` (its menu entry and the editor's box) and `publicly_queryable` (term
archives; both unset: follow `public`), `show_in_rest` (unset: when `public` or `show_ui`),
`"rewrite": false` (no `/base/term/`) and `"query_var": false` (no `?taxonomy=term`). An internal
taxonomy, such as a shop's product type, takes `"public": false`: no archives, menu or REST route.
Taxonomies take WordPress's `capabilities` too: `{"manage_terms": "manage_product_terms",
"edit_terms": …, "delete_terms": …, "assign_terms": "edit_products"}` (unset: manage_categories, and
edit_posts to assign); administrators get them, other roles need them added.
A plugin's own calls (its SDK, its token) still reach its types and taxonomies with `show_in_rest` off.
A plugin's taxonomy can name core types in `object_types` (names: Roles and capabilities).
A drop-in for another plugin lists it in `"takes_over": ["elementor"]` (PHP header `Takes Over:`):
it then owns that plugin's settings, metadata, hooks (`elementor_…`, `_elementor_…`,
`elementor/…`) and REST namespace as if named after it, with no `options` permission. Only while
that plugin is inactive, one plugin per name, never a name RustPress or WordPress uses. The owner
sees it at install; "Remove plugin data" keeps the taken-over data.
A narrower name inside another plugin's takeover can't be taken (a plugin taking `woocommerce_api`
would get WooCommerce's API keys) unless that plugin hands it out: `"hands_out": ["woocommerce_stripe"]`
(PHP header `Hands Out:`) in the drop-in that takes over `woocommerce` lets one add-on take over
`woocommerce_stripe`, which then owns `woocommerce_stripe_settings` (the longer name wins its names,
in any case and with `-` or `_`, its REST namespace too). An add-on hands out from its own slice the same
way (`woocommerce_stripe_connect`): the nearest owner decides. An update that stops handing out a name an
active plugin took over is refused until that plugin is deactivated.
A top-level page's `submenu_title` names its menu's first sub-item (`Shop` › `Orders`); unset: the
menu title. JS `submenuTitle`, Python `submenu_title=`, PHP `add_submenu_page( 'shop', $t, 'Orders', $cap, 'shop' )`
(a submenu page with the menu's own slug, as in WordPress; works in every SDK).

Post statuses: `"post_statuses": [{"name": "wc-processing", "label": "Processing", "post_types": ["shop_order"],
"show_in_admin_all_list": true, "show_in_admin_status_list": true}]` (SDKs: `rp.registerPostStatus(name, {label, postTypes, showInAdminAllList, showInAdminStatusList})`,
`register_post_status( $name, $args )`, `register_post_status(name, label=, post_types=)`). Names: at most 20
characters (a-z, 0-9, _, -), starting with the plugin's name (`shop_`, `shop-`) or `wc-` (shops moved from
WooCommerce); core statuses and another plugin's are refused (logged). No `post_types`: the types the same plugin registers. Never
public: posts in them are seen only by people who may edit them, as drafts (`public: true` leaves a note
on the Plugins screen). The admin list gets a view per
status, the editor keeps the status on Update and offers the others, and `/wp/v2/statuses` lists them.

Registrations built from settings (attribute taxonomies the owner adds): after saving the setting,
`{"op": "refresh_registrations"}` (`rp.refreshRegistrations()`, `rp_refresh_registrations()`,
`refresh_registrations()`) makes the core load the plugin's code again after the current call and swap
in what it registers now (a plugin program is restarted). At most once every 10 seconds per plugin:
asks inside that window are joined into one refresh when it passes.

Register post types, taxonomies, hooks and routes while the plugin loads. In the JavaScript
sandbox, work started at load that awaits host calls (reading a setting, then registering
attribute taxonomies from it) finishes before the core reads the registrations.

`ai_tools` are offered to the site's AI agents and MCP clients as `<slug_with_underscores>__<name>`
(names: a-z, 0-9, _). `risk`: `read` (looks only) and `draft` (drafts or plugin data, nothing live)
run at once; `ask` (the default) becomes a proposal and runs when the owner approves. `ability`:
`content` (default) or `site`. The call is `{"kind": "ai_tool", "hook": "<name>", "args": [input, {"user", "agent"}]}`;
reply with `result` (a string or JSON). Validate the input like any request, and return only what
the agent needs (results go to an AI model). SDKs: `rp.registerAiTool(name, {description,
inputSchema, risk, ability}, cb)`, `rp_register_ai_tool( $name, $args, $cb )`.

Plugin REST routes are served at `/rp-json/<namespace><route>`; admin pages at
`/rp-admin/page?page=<slug>`. A namespace named after another installed plugin (`shop/v1` for
"shop"), or one another plugin already serves, is refused (logged); one named after the plugin
itself is always its own.

Admin pages: `{"slug", "title", "menu_title", "capability", "parent", "top_level", "icon", "position",
"fullscreen"}`. `top_level: true` makes a menu of its own (at `position`: 2 Dashboard, 5 Posts, 10
Media, 20 Pages, 25 Comments, 60 Appearance, 65 Plugins, 70 Users, 75 Tools, 80 Settings; default
after Settings), with itself as the first item. `parent` puts the page under a core menu
(clean admin addresses: `settings`, `tools`, `themes`, `users`, `media`, `posts`,
`posts?post_type=product`; the old `options-general.php`-style names still work), under another page's slug, or nowhere (`"none"`: reached
by its address, e.g. from a row link). Empty: under Plugins. `fullscreen: true` renders the page as
the whole window, without the admin menu and toolbar (page builders); it still gets the admin's
styles, `rpAdmin` {ajaxUrl, restRoot, restNonce, dashboard} and the plugin's admin assets.
Admin pages use the admin design system ([DESIGN.md](DESIGN.md)): WordPress class names and
`var(--rp-…)` tokens, so they follow the user's colour scheme, dark mode and phone layout.

Settings screens the core draws: an admin page with `"sections": [{"id", "title", "fields": [...]}]`
(and optional `"description"`) is drawn, checked and saved by the core: each field (types as in meta
boxes) is an option named by its `key` (the plugin's own `<slug>_…` options, or any with the
`options` permission). No `admin_page` call is made; after a save the `rp_settings_saved` action
gets the page slug and the saved values.

WordPress-style registration in hooks works: the PHP SDK runs a plugin's `plugins_loaded`,
`after_setup_theme` and `init` callbacks before every call (and `admin_menu`, `rest_api_init`,
`widgets_init` while describing and before the calls that need them), like WordPress runs them
before anything else. Keep them quick and free of side effects that shouldn't repeat.

Pluggable functions (`wp_mail`, `wp_logout`, `wp_clear_auth_cookie`, `wp_set_auth_cookie`, nonces and
referer checks, `wp_redirect`, `wp_safe_redirect`, `wp_validate_redirect`, `wp_generate_password`,
`wp_rand`, `get_userdata`, `get_user_by`, `wp_get_current_user`, `is_user_logged_in`): a plugin may define
its own, guarded by `function_exists` or not, as in WordPress. The core reads the plugin's PHP files when
it starts the process; the ones they declare as functions (not methods) are defined after the main file
has run or when it requires `wp-includes/pluggable.php` (call those from hooks), the rest right away.

Dashboard widgets: describe `"dashboard_widgets": [{"id", "title", "capability": "read", "context":
"normal" | "side", "priority": "high" | "core" | "default" | "low"}]` (where it starts: its column, and
higher priority first). The dashboard asks `{"kind": "dashboard_widget", "hook": "<id>", "args":
[{"id", "title"}]}` for each one the user may see and shows the output in a box (empty output: not
shown to this user). Every user can hide any box (Screen Options) and move it up, down or to the
other column (arrow buttons or drag and drop); a hidden plugin widget isn't asked for at all.
Sidebar widgets are blocks: the widget screen offers every plugin block type.

Choosing media in admin pages: every admin screen has the media library dialog (upload with drag
and drop and progress, the library with search and type filter, alt text and title editing).
`const m = await rpMedia.open({type: 'image' | '', title, button})` resolves to `{id, url, thumb,
title, alt, mime, filename, width, height, isImage}` or `null` (closed). WordPress code works too:
`wp.media({title, button: {text}, library: {type: 'image'}}).on('select', …).open()` and
`frame.state().get('selection').first().toJSON()`. Meta box and settings fields of type `image` or
`file` use it by themselves (they store the attachment id). In a block's own editor UI,
`ctx.chooseMedia({type: 'image'})`.

Row links on the content lists: filter `post_row_actions` (`page_row_actions` for hierarchical types)
gets `{edit, trash, view}` (HTML links) and the post `{ID, post_type, post_title, post_status,
post_name, post_author}`; return the object with links added or removed. Added links are cleaned
(no scripts or event handlers).

Content list columns, bulk actions and filters (as in WordPress, at most one call each per screen):
- `manage_<type>_posts_columns` gets `{cb, title, author, <taxonomies>, comments, date}`: add your
  keys (`price: 'Price'`) or drop author, comments, date or a taxonomy; the title stays.
- `manage_<type>_posts_custom_column` is a filter called in one batch for every row and column:
  `(value '', column, post_id)`, return the cell's HTML (cleaned). Prime your data for the page.
- `bulk_actions-edit-<type>` gets `{publish, draft, trash}` labels: add yours or drop the core's.
  `handle_bulk_actions-edit-<type>` gets `('', action, ids)` (only posts of the type the user may
  edit, at most 500) and returns the notice text.
- `restrict_manage_posts` gets `('', post_type, 'top')` and returns filter controls (form controls
  only). The list filters by a taxonomy of the type (`?product_cat=shoes`) and by registered meta
  (`meta_key`, `meta_value`); other fields are ignored.

## Calling the core

On the front end, `context.query` describes the page being rendered: `url`, `is` (home,
front_page, single, page, singular, archive, search, 404, paged, preview: the block editor's
canvas, Theme Options or a signed-in preview, not a visit, so analytics and view counters skip it), `title`, `template`,
`status`, `post` (id, type, slug, title, url, excerpt, date, modified, author, categories,
tags, featured_image), `archive` (title, description), `search` and `paged`. It is null in the
admin and in REST calls.

Pages are fetched ahead on hover for visitors who aren't signed in (Settings › Reading). Links
with a query string, `download`, `target="_blank"`, `rel="nofollow"` or inside `.no-prefetch` are
skipped; filter `wp_speculation_rules_href_exclude_paths` (a list of paths such as `/cart/*`) adds
more. A GET must never change data anyway.
Count visits in the browser (a beacon when the page is shown), not per request: a prefetched page
is requested once, maybe never seen, and the real visit sends no new request.

A plugin REST route may answer with a non-JSON body: return the body as a string and set
`headers: {"Content-Type": "application/xml"}` (or text/plain, text/csv…).

`POST {api.base}rp/v1/host` with `Authorization: Bearer {api.token}` and one operation:

* `{"op": "get_option", "name": "blogname"}` → `{"value": "…"}`
* `{"op": "update_option", "name": "x", "value": "y"}`
  Option names and meta keys: printable ASCII, no leading or trailing spaces (MySQL matches names ignoring case and trailing spaces, so other spellings are refused).
* `{"op": "delete_option", "name": "x"}`
* `{"op": "rest", "method": "GET", "path": "/wp/v2/posts?per_page=3", "body": null}` → `{"status", "data"}`
* `{"op": "apply_filters", "hook": "…", "value": …, "args": []}` / `{"op": "do_action", …}`
* `{"op": "log", "message": "…", "level": "error|warning|info"}`: writes to the site log (Tools › Logs,
  `rp-content/logs/`) as `plugin:<slug>`; agents read it with read_logs. SDKs: `rp.log(msg, level)`
  (JavaScript), `rp_log( $msg, $level )` (PHP), `log(msg, level)` (Python). PHP errors and anything a
  plugin service prints to stderr are collected there too.

* Object cache (Redis/Valkey/Memcached when the site has one, else the server's memory; keys are
  per plugin and group; JSON values up to 1 MB; `ttl` seconds, fractions round up, 0 or over 30 days = 30 days).
  The memory cache (`rp serve` without a cache server) belongs to the server process: its web
  requests, the site's own agents and MCP over HTTP share it; a separate `rp mcp` over stdio and
  `rp` commands don't see it. State an AI tool must read back belongs in an option or the plugin's
  own table, or set up Redis/Valkey/Memcached (Settings › Speed). Calls:
  `{"op": "cache_get", "group": "g", "key": "k"}` → `{"found", "value"}`,
  `{"op": "cache_set", "group", "key", "value", "ttl"}`, `{"op": "cache_delete", "group", "key"}`,
  `{"op": "cache_incr", "group", "key", "by": 1}` → `{"value"}`, `{"op": "cache_flush_group", "group"}`.
  SDKs: `wp_cache_get/set/add/replace/delete/incr/decr/flush_group`, `get/set/delete_transient`
  (PHP), `rp.cache.get/set/delete/incr/flushGroup` (JavaScript; `set` returns true when stored,
  false when not, and logs the reason when the host refuses the value).
* Rate limit: `{"op": "rate_limit", "key": "checkout:42", "max": 5, "window": 60}` →
  `{"allowed", "count", "remaining", "retry_after"}`: one more use of the key in a fixed window
  (seconds), atomic on every cache backend; allows when the cache server is down. SDKs:
  `rp.rateLimit(key, max, window)`, `rp_rate_limit()`, `rate_limit()` (Python and Rust).
* `{"op": "http", "method": "POST", "url": "https://api.example.com/…", "headers": {}, "body": "…" or
  JSON, "timeout": 15}` → `{"status", "headers", "body", "json"}`: calls another website. Needs the
  `network` permission; `"network": ["api.stripe.com", "*.paypal.com"]` in plugin.json (PHP header
  `Network:`) limits it to those hosts. Only public addresses (never this server, private or
  cloud-metadata addresses, also after redirects); at most 15 s and a 5 MB answer. Binary data:
  `"body_base64"` (bytes to send, up to 25 MB), `"body_upload": "2026/12/photo.jpg"` (a file from
  the uploads folder, streamed from disk with its `Content-Length`; the `uploads` permission;
  `timeout` 120 s by default, up to 1800), `"response_base64": true` (the answer comes back as
  `body_base64`, up to 25 MB; larger is an error, never cut short). Time spent sending an upload (and hashing one) doesn't count
  against a sandboxed plugin's time limit, up to 30 minutes per call; every other host call does. SDKs: `rp.http(method, url, {headers, body, bodyBase64,
  bodyUpload, responseBase64})`, `wp_remote_get/post/request` and `rp_http($method, $url, $args)`
  (PHP), `http(method, url, body=…, body_upload=…, response_binary=True)` (Python, bytes in and
  out), `http`/`http_binary` (Rust).
* Uploaded files (the `uploads` permission, read only): `{"op": "upload_get", "file":
  "2026/12/photo.jpg"}` → `{"data_base64", "size", "mime"}` (up to 10 MB); `{"op": "upload_info",
  "file"}` → `{"size", "mime", "modified"}`. Paths are relative to the uploads folder, as
  `add_attachment` lists them; nothing outside it. SDKs: `rp.uploads.get/info`,
  `rp_upload_get/info()` (PHP), `upload_get/info()` (Python and Rust).
* Image to WebP (`content:write`): `{"op": "image_convert", "id": 42, "format": "webp", "quality":
  82, "keep_original": false}` saves a JPEG or PNG attachment and its sizes as lossy WebP, points
  the attachment and every link in posts and post meta (builder data, serialized or JSON) at the
  new files, fires `rp_attachment_files_changed`, then deletes the old files (the original stays,
  as `original_image`, with `keep_original`). Left out: the owner's Settings › Media choices.
  → `{"converted": true, "file", "url", "saved", "posts_updated"}`, or `{"converted": false,
  "reason"}` when WebP wouldn't be smaller. Settings › Media can convert new uploads and all
  existing images itself; a plugin needs this only for its own rules. SDKs: `rp.convertImage(id,
  {quality, keepOriginal})`, `rp_convert_image($id, $args)` (PHP), `convert_image(id, quality,
  keep_original)` (Python and Rust).
* Plugin tables (no SQL; the plugin only reaches its own tables, named `{prefix}p_{slug}_{table}`):
  * `{"op": "db_create_table", "table": "orders", "columns": {"status": "string", "total": "float"}, "indexes": ["status", ["status", "total"]]}`
    creates the table, or adds columns declared since (a column's type can't change). Types: `int`,
    `float`, `bool`, `string` (≤ 191 characters), `text`, `datetime`, `json`; `id` is added as the key.
    Only int, float, bool, string and datetime columns can be indexed. At most 32 tables and 64 columns.
  * `{"op": "db_insert", "table": "orders", "row": {…}}` → `{"id"}`
  * `{"op": "db_select", "table": "orders", "where": {…}, "order_by": "id", "order": "desc", "limit": 100, "offset": 0}` → `{"rows"}` (limit ≤ 1000)
  * `{"op": "db_count", "table": "orders", "where": {…}}` → `{"value"}`
  * `{"op": "db_update", "table": "orders", "where": {…}, "set": {…}}` → `{"updated"}`. A number column
    can be added to in the same statement: `"set": {"qty": {"+": -2}}` (also `"-"`), so two buyers never
    both read the old value; guard with the `where` (`"qty": {">=": 2}`) and check `updated`.
  * `{"op": "db_delete", "table": "orders", "where": {…}}` → `{"deleted"}`
  * `{"op": "db_drop_table", "table": "orders"}`

  `where` is `{"column": value}` (null matches NULL) or `{"column": {"<op>": value}}` with `=`, `!=`,
  `<`, `<=`, `>`, `>=`, `like`, `in` (a list); conditions are ANDed. Update and delete need a `where`.
  Writes empty the page cache unless `"affects_pages": false` (counters, logs). Errors come back as
  `{"error": "…"}`. SDKs: `rp.db.createTable / insert / select / count / update / delete / dropTable`
  (JavaScript), `rp_db_create_table / rp_db_insert / rp_db_select / rp_db_count / rp_db_update /
  rp_db_delete / rp_db_drop_table` (PHP).

  * `{"op": "db_transaction", "ops": [{"op": "db_insert", "table": "orders", "row": {…}}, {"op": "db_update",
    "table": "stock", "set": {"qty": {"+": -1}}, "where": {"sku": "a", "qty": {">=": 1}}, "expect": 1},
    {"op": "db_insert", "table": "items", "row": {"order_id": "$0.id"}}]}` → `{"results": [...]}`: 1 to 100
    operations (insert, update, delete, select, count), all saved or none. `expect` is the rows an update
    or delete must change (a number or `{"min": n}`), else everything is rolled back (`{"error",
    "failed_op"}`); `"$N.id"` is the id the N-th operation inserted. SDKs: `rp.db.transaction(ops)`,
    `rp_db_transaction( $ops )`, `db.transaction(ops)`.

  Tables a moved site already has (WooCommerce's `wc_orders`, `wc_order_addresses`): list them in
  plugin.json `"tables": ["wc_orders", "wc_order_*"]` (PHP header `Tables:`; without the site prefix,
  a trailing `*` matches the rest) and ask for the `tables` permission; `$wpdb` SQL and the `db_*`
  operations (`rp.db.select('wc_orders', {status: 'wc-processing'})`) then work on them with their own
  columns (numbers as numbers, the rest as text; `id` is written like any column, never dropped). Never core tables (or their helper tables), private ones (users, options) or
  another plugin's; the owner sees the list when installing, and an update that adds one asks again.

  On a site without them, `CREATE TABLE` (`$wpdb`, dbDelta) or `db_create_table` for a listed name
  makes the table itself (`{prefix}wc_orders`), so the same code works on new and moved sites. Columns
  are typed for every database: whole numbers BIGINT, `DECIMAL(p,s)` as declared, `VARCHAR` up to 191
  else TEXT, dates as text. The auto-increment key, `PRIMARY KEY`, `UNIQUE` and plain keys and plain
  number or text `DEFAULT`s are kept; `NOT NULL` only on key columns. Running it again adds columns
  declared since and never changes or drops one; keys are added only to tables the plugin made. An own
  table an earlier version made in its place is moved to the name, rows and all. An existing named table
  is used over an own table of the same name, unless another plugin made it. Tables made this way count
  toward the 32, go with Remove plugin data and `db_drop_table`; a table the site already had never
  does. Keys: at most 16 columns and 3072 bytes (4 a character). Full table name: at most 63 characters.

  Money: keep amounts as whole cents in `int` columns (`float` rounds); format them when shown.
  `$wpdb` SQL on the plugin's tables also has `DATE()`, `YEAR()`, `MONTH()` and `DAY()` on every
  database (sales by day: `SELECT DATE(at) d, SUM(total) FROM … GROUP BY DATE(at)`).

* Public files (a page builder's generated CSS, self-hosted fonts, images): `{"op": "public_file_put",
  "path": "css/post-7.css", "data" | "data_base64"}` → `{"url"}`, `public_file_url`, `public_file_delete`.
  Only css, woff, woff2, ttf, otf, png, jpg, gif, webp and avif (never scripts, pages or SVG), at most
  10 MB each, inside the plugin's file quota. Served as static files at
  `/rp-content/plugin-public/<slug>/…` with `nosniff`; the URL changes with the content (CSS gets a
  hashed name cached for a year), so enqueue the returned URL. SDKs: `rp.files.putPublic(path, data)`,
  `rp_public_file_put()`, `public_file_put()`.
* Private files (invoices, digital downloads, exports, generated images), in the plugin's own
  folder `rp-content/plugin-files/<slug>/`, which is never served directly:
  `{"op": "file_put", "path": "invoices/42.pdf", "data": "…" | "data_base64": "…"}` → `{"size"}`,
  `{"op": "file_get", "path", "base64": true}` → `{"data" | "data_base64", "size"}` (up to 10 MB),
  `{"op": "file_delete", "path"}`, `{"op": "file_exists", "path"}` → `{"value"}`,
  `{"op": "file_list", "prefix"}` → `{"files": [{path, size, modified}]}`. Paths are letters,
  digits, `.`, `-` and `_` with `/` between folders; 50 MB a file, 2 GB a plugin
  (`plugin_files_quota_mb`). SDKs: `rp.files.put/get/delete/exists/list` (JavaScript),
  `rp_file_put/get/delete/exists/list` (PHP), `file_put/get/delete/exists/list` (Python and Rust).

  To hand a file to a visitor, after your own checks (bought it? signed in?), a plugin page or
  REST route answers `{"file": "invoices/42.pdf", "download_name": "Invoice 42.pdf"}`
  (`"inline": true` shows images, PDFs, audio and video in the browser; stored HTML, XML, SVG and
  scripts are always downloads). Bytes the plugin made (a QR code, a chart, a PDF) go back as
  `{"body_base64": "…", "headers": {"Content-Type": "image/png"}}`. REST routes send files up to
  50 MB; pages up to 512 MB.

* Realtime (the site's WebSocket server, Pusher protocol, Settings › Realtime):
  `{"op": "realtime_publish", "app": "<app id or empty for the first>", "channel": "<slug>-orders",
  "event": "created", "data": {…}}` → `{"ok": true, "app", "key"}`. Only the plugin's own channels:
  `<slug>-…`, `private-<slug>-…`, `presence-<slug>-…`. 10 KB a message. Browsers subscribe with
  the site's own client, `/rp-ws/client.js` (`RPRealtime(key).subscribe(channel, (event, data) => …)`,
  reconnects by itself), or with `pusher-js` (`wsPath: '/rp-ws'`, the app's key). Private and presence channels need a signature
  from the app secret; signed-in users can get one from
  `POST /rp-json/rp/v1/realtime/auth?app=<key>` (`socket_id`, `channel_name`) when the
  `realtime_authorize` filter `(false, app_id, channel, user_id)` returns true. SDKs:
  `rp.realtime.publish(channel, event, data, appId)` (JavaScript), `rp_realtime_publish()` (PHP),
  `realtime_publish()` (Python and Rust).
* Secure random bytes: `{"op": "random_bytes", "n": 32}` → 64 hex characters from the server's
  operating system (at most 65536 bytes a call; no permission needed). Sandboxed JavaScript gets
  `crypto.getRandomValues` and `crypto.randomUUID` built on it, and the JavaScript SDK has
  `rp.randomBytes(n)` (hex) and `rp.randomToken(n)` (URL-safe). PHP has `random_bytes()`, Python
  `secrets`, and Rust plugins `getrandom` (WASI `random_get`).
* Email (the `mail` permission): `{"op": "mail", "to": "a@x.com,b@y.com", "cc", "bcc", "subject", "message", "html",
  "reply_to", "attachments": ["invoices/7.pdf"]}` → `{"ok"}`. Queued and sent in the background with
  retries (1, 5, 30 minutes, 2 hours), through Settings › Email. `html` adds an HTML part (the text part
  is made from it when `message` is empty); attachments are the plugin's private files (at most 10,
  10 MB each, 20 MB together), checked when queued and read when sent. At most 20 recipients (to, cc and bcc together). SDKs:
  `rp.sendMail(to, subject, text, replyTo, {html, cc, bcc, attachments})`, `wp_mail()` (a `Content-Type: text/html`
  header or the `wp_mail_content_type` filter sends HTML; `Cc:` and `Bcc:` headers; attachments as paths in
  the private files), `send_mail(..., html=, attachments=, cc=, bcc=)`; Rust `send_mail`,
  `send_mail_with_copies(to, subject, text, &cc, &bcc)`.
* Sign a customer in (the `users` permission): `{"op": "login_user", "request", "user_id", "remember": false}`
  during a visitor's request (after checkout made their account). Only accounts that can't change the
  site (customers, members): never authors, editors or administrators. A fresh session, one per request;
  `wp_login` fires. SDKs: `rp.loginUser(id, {remember})`, `wp_set_auth_cookie( $id, $remember )`, `login_user(id)`.
* Sign-out link (no permission needed): `{"op": "logout_url", "request", "redirect_to"}` → `{"url"}`: signed for
  this visitor, so the core doesn't ask "Do you really want to log out?"; then on to `redirect_to` when it is on
  this site (else the sign-in page; the `logout_redirect` filter can change it). SDKs: `rp.logoutUrl(to)`,
  `wp_logout_url( $to )`, `logout_url(to)` (Rust `logout_url(&req, to)`); templates `{{ wp_logout_url("/my-account/") }}`.
* Sign out (the `users` permission): `{"op": "logout_user", "request"}` in your own form handler, after your
  nonce check: ends this visitor's session and clears the cookie; `wp_logout` fires. SDKs: `rp.logoutUser()`,
  `wp_logout()`, `logout_user()` (Rust `logout_user(&req)`).
* HTML sanitizer (no permission needed): `{"op": "kses", "html", "mode": "post" | "form" | "title"}` →
  `{"value"}`: the core's cleaner, the one post content goes through (no scripts, event handlers,
  `javascript:` links, frames or SVG). Plugin output on the front end isn't cleaned by the core, so a
  plugin that shows HTML typed by users without `unfiltered_html` (a builder's text and HTML widgets,
  form answers) runs it through this first. SDKs: `await rp.kses(html)`, `wp_kses_post()` / `wp_kses()`
  (PHP), `kses(html)` (Python).
* Webhook signatures (no permission needed): `{"op": "hmac", "alg": "sha256"|"sha512", "key", "key_encoding":
  "utf8"|"hex"|"base64", "data", "output": "hex"|"base64"}` → `{"value"}`; `{"op": "hash", "alg", "data",
  "output"}`; `{"op": "equal", "a", "b"}` → `{"value": bool}`, compared in constant time (use it for
  signatures, never `===`). Binary data: `"data_base64"` instead of `"data"` (hash and hmac);
  `{"op": "hash", "upload": "2026/12/photo.jpg"}` hashes an uploaded file (the `uploads`
  permission; an S3 `x-amz-content-sha256`). `{"op": "random_bytes", "n"}` → hex. SDKs:
  `await rp.hmac('sha256', secret, rawBody)`, `rp.hash` (`{base64, upload}`), `rp.safeEqual`
  (JavaScript); `hash`, `hash_upload`, `hmac`, `safe_equal`, `random_bytes` (Rust); PHP and Python
  use their own (`hash_hmac`, `hashlib`). Verify against the raw body (`req.body`), and reject old
  timestamps.
* Admin notifications (the bell): `{"op": "notify", "title", "body", "url", "group"}` notifies the
  site's administrators. The same `group` replaces the earlier one. SDKs: `rp.notifyAdmins()`,
  `rp_notify_admins()`, `notify_admins()`.

  When the plugin is removed, the owner can delete its data with it: its tables, options and
  metadata named after it (`<slug>_…`, `_<slug>_…`), its scheduled tasks and its private files. Name your options,
  meta keys and cron hooks with the slug so they're found.

* **Background jobs** (work that shouldn't slow a page: syncing an order, sending to an API,
  rebuilding an index). `{"op": "queue_push", "hook": "myslug_sync_order", "args": [42], "delay": 0,
  "attempts": 3, "backoff": [30, 120, 600], "timeout": 120, "unique": "order-42", "queue": "sync"}`
  → `{"id"}`; `{"op": "queue_cancel", "id"}` (or `"unique"`) → `{"cancelled"}`. A worker calls the
  plugin's action `hook` with `args` (register it with addAction / add_action). Throw (or reply
  `{"error"}`) to fail it: it runs again after the next backoff step (the last one repeats, plus up to
  20% jitter) until `attempts` are used, then it is kept as failed (Tools › Scheduled tasks: retry or
  delete) and the `rp_job_failed` action fires with `{id, plugin, hook, args, attempts, error}`.
  `unique` keeps one waiting job per key (pushing again returns the same id). A hook failing 5 times
  in a row rests from a minute up to an hour. Each job is claimed by one worker even with several
  servers; arguments are limited to 64 KB (pass ids, not data); at most 10,000 waiting jobs per
  plugin. SDKs: `await rp.queue.push(hook, args, {delay, attempts, backoff, unique})` /
  `rp.queue.cancel({id | unique})` (JS); `wp_rs_queue_push( $hook, $args, $opts )`,
  `wp_rs_queue_cancel()` and Action Scheduler's `as_enqueue_async_action()`,
  `as_schedule_single_action()`, `as_unschedule_action()` (PHP); `queue_push()` / `queue_cancel()`
  (Python, Rust).

The token is also accepted by every REST route (`Authorization: Bearer …`), acting as the site's
first administrator. WASM plugins use the `wp.host_call` import for the same operations.

## Hooks

Filters (change and return a value) and actions (do something, may print HTML), with WordPress's
names and arguments where they exist.

**Between packages.** A plugin's public extension points are hooks it fires, named with its slug
(`shop_core_order_paid`, `shop_core_cart_total`). Firing one runs the plugin's own callbacks and
then every other package's, as in WordPress:

| SDK | fire an action | filter a value | is another plugin there? |
|-----|----------------|----------------|--------------------------|
| PHP | `do_action( 'shop_core_order_paid', $id )` | `apply_filters( 'shop_core_cart_total', $t, $cart )` | `is_plugin_active( 'shop-core' )`, `wp_rs_plugin_version()` |
| JS | `await rp.doAction('shop_core_order_paid', id)` | `await rp.applyFilters('shop_core_cart_total', t, cart)` | `rp.isPluginActive('shop-core')`, `await rp.pluginVersion()` |
| Python | `do_action("shop_core_order_paid", id)` | `apply_filters("shop_core_cart_total", t, cart)` | `is_plugin_active("shop-core")`, `plugin_version()` |
| Rust | `do_action("shop_core_order_paid", vec![json!(id)])` | `apply_filters("shop_core_cart_total", json!(t), vec![cart])` | `is_plugin_active(&req, "shop-core")`, `plugin_version()` |

Host calls: `{"op": "do_action" | "apply_filters", "hook", "args", "value", "request"}` run every
other package's callbacks (`"include_self": true` adds the caller's); `{"op": "plugin_active",
"slug"}` → `{"active", "installed", "version"}`. The SDKs pass `request` (the visitor's request
id) for you: listeners run as that visitor, never as an administrator, and see the plugin that
fired the hook in `context.fired_by`.

Which hooks a plugin may fire: its own (named with its slug), those of plugins it lists in
`requires`, and shared WordPress-style hooks no plugin owns (`the_content`, …). Never the lifecycle actions only the core fires
(`init`, `plugins_loaded`, `admin_menu`, `rest_api_init`, `wp_head`, `template_redirect`, …),
hooks starting with `rp_`, actions the core itself handles (`save_post`, …), or scheduled
events' hooks. A plugin with 16 such calls already running (plugins calling each other in a loop)
is stopped. Document every hook you fire in AGENTS.md: it is your plugin's API.

* **Request:** `plugins_loaded`, `init`, `wp_loaded`, `parse_request`, `wp`, `template_redirect`,
  `template_include`, `template_context`, `wp_headers` (filter: extra HTTP headers, no cookies),
  `shutdown`.
* **Queries and links:** `pre_get_posts` (filter: the main query, e.g. `per_page`, `post_type`,
  `orderby`), `the_post`, `post_link`, `page_link`, `post_type_link`, `term_link`, `author_link`.
* **Output:** `wp_head`, `wp_body_open`, `wp_footer`, `the_content`, `the_title`, `the_excerpt`,
  `get_the_excerpt`, `excerpt_length`, `excerpt_more`, `body_class`, `document_title`,
  `pre_get_document_title`, `render_block`, `dynamic_sidebar`, `show_sidebar`, `wp_nav_menu_objects`,
  `comment_text`, `robots_txt`, `wp_sitemaps_enabled`, `wp_sitemaps_urls`, `the_content_feed`,
  `rss2_item`.
* **Posts and data:** `wp_insert_post_data`, `transition_post_status`, `save_post`, `save_post_{type}`,
  `wp_insert_post`, `post_updated`, `trashed_post`, `untrashed_post`, `before_delete_post`,
  `deleted_post`, `updated_post_meta`, `deleted_post_meta`, `set_object_terms`, `created_term`,
  `created_{taxonomy}`, `edited_term`, `delete_term`.
* **Comments:** `preprocess_comment` (filter: change or refuse with `{"error"}`), `comment_form`
  (fields), `pre_comment_approved`, `pre_comment_content`, `comment_post`, `wp_insert_comment`,
  `edit_comment`, `wp_set_comment_status`, `deleted_comment`, `comments_open`.
* **Users and login:** `authenticate` (filter after the password is right: return `{"error"}` to
  refuse, e.g. a second factor; gets the other form fields, never the password), `login_form`,
  `login_message`, `login_head`, `wp_login`, `wp_login_failed`, `wp_logout`, `login_redirect`,
  `register_form`, `registration_errors`, `user_register`, `profile_update`, `delete_user`,
  `user_has_cap`, `retrieve_password_key`, `after_password_reset`.
* **Media:** `wp_handle_upload_prefilter` (refuse or rename), `upload_mimes` (allow more types,
  never ones that run as code), `wp_generate_attachment_metadata`, `add_attachment`,
  `delete_attachment`, `wp_get_attachment_url`.
* **Settings:** `pre_update_option_{name}`, `update_option_{name}`, `option_{name}`,
  `added_option`, `updated_option`, `deleted_option`.
* **REST:** `rest_api_init`, `rest_prepare_{type}`, `rest_insert_{type}`,
  `rest_authentication_errors` (deny only: return a reason string), `rest_allow_anonymous_comments`.
* **Admin:** `admin_init`, `admin_head`, `admin_footer`, `admin_notices`, `admin_bar_menu`
  (filter: `[{"title", "href"}]` toolbar links), `wp_dashboard_setup`.
  Output on admin and login screens (`admin_head`, `admin_footer`, `admin_notices`, `login_*`,
  `admin_enqueue_scripts` and the scripts/styles it queues) needs the `admin` permission; without
  it those hooks aren't called and the plugin's admin pages and dashboard widgets are cleaned to
  plain HTML and forms (no scripts).
* **Hooks that need permissions** (not called otherwise; a warning is logged): `user_has_cap`,
  `map_meta_cap`, `retrieve_password_key` and `wp_mail` need `full`; `option_<name>`, `pre_option_<name>`,
  `pre_update_option_<name>` and `update_option_<name>` need what changing that option needs (own
  options: nothing; site options: `site`; others: `options`; AI, mail and other secret options:
  never); `realtime_authorize` is called only for the plugin's own channels (`private-<slug>-…`);
  `added_option`, `updated_option` and `deleted_option` need `options` (never for secret options);
  hooks that get a whole post (`save_post`, `save_post_{type}`, `wp_insert_post`, `post_updated`,
  `transition_post_status`, `{status}_{type}`) need `content:read`, and the post's `password` is
  blank unless the plugin has `full`; `wp_dashboard_setup` needs `admin`;
  `wp_privacy_personal_data_exporters` and `wp_privacy_personal_data_erasers` need `users` and
  `content:read`, and only the core fires them.
* **Personal data** (Tools › Export / Erase Personal Data): `wp_privacy_personal_data_exporters`
  is a filter called with `[]` and the email address; return the list with your items added,
  each `{"group_id", "group_label", "item_id", "data": [{"name", "value"}]}`.
  `wp_privacy_personal_data_erasers` is called with
  `{"items_removed": 0, "items_retained": 0, "messages": []}` and the email address: erase your
  own data for that address and return the object with your counts added. Neither is called for
  an administrator's address on erasure. `user_request_action_confirmed` (request id) fires when
  the person confirms.
* **Other:** `wp_mail`, `wp_mail_from`, `wp_mail_from_name`, `wp_mail_failed`, `cron_schedules`,
  `activated_plugin`, `deactivated_plugin`, `switch_theme`, `upgrader_process_complete`,
  `import_end`, `rp_page_cacheable`.

On purpose, plugins can't replace or rewrite other routes' API responses (`rest_pre_dispatch`,
`rest_post_dispatch`): that would let one plugin change what the admin sees, approvals included.
Plugins add their own routes instead.

## SEO hooks

The core prints a description, robots rules, Open Graph and Twitter tags and one JSON-LD `@graph`
per page (Settings › SEO). Filters: `rp_schema_graph` (the graph's node list and the query; add your
`Product`, `Event`, `FAQPage`… nodes, linking `isPartOf`/`mainEntityOfPage` to `<url>#webpage` and
`publisher` to `<home>#organization`), `rp_seo_output` (return false to print none of it, for an SEO
plugin), `rp_llms_txt` (the /llms.txt text), `rp_ai_readable` (bool, post id, post type: may `/slug.md` be served; keep members-only content out), `rp_llms_posts` (ids, post type: which pages llms.txt and llms-full.txt list), `robots_txt` (the robots.txt text). Per-page overrides
live in `_rp_seo_title`, `_rp_seo_description`, `_rp_seo_noindex` (core-only meta).

## Page cache hooks

`rp_page_cacheable` (filter, bool, path): false keeps a page out of the cache. `rp_page_cache_key`
(filter, key, path): vary the cache, e.g. append a currency or language the page depends on. The key
is `<scheme>://<host>|<path>?<query>` with the host in lower case (since 0.1.20; it was
`<host>|<path>?<query>`): append to it, never parse or rebuild it.
`rp_page_cache_ttl` (filter, seconds, path). `rp_cache_purged` (action, no arguments): cached pages
just went stale; purge a CDN here. It fires once per request or background run, after the response.

## Offline app hooks

When the site is an installable app (Settings › General › App), `rp_offline_urls` (filter, a list)
adds pages visitors get offline from their first visit: return the list with your same-site paths
added (`"/menu/"`; a full address on this site works too). Public pages only: admin, login, API
and preview addresses are dropped. The whole list (home, pages, newest posts, the owner's paths,
plugins') is capped at 60 paths. Visitors' copies refresh daily.

## Media storage plugins (S3, R2, a CDN)

A plugin can keep media somewhere else. Remote storage mirrors the uploads folder's relative
paths (`2026/11/photo.jpg`, `2026/11/photo-300x200.jpg`).

* `add_attachment` (action) gets `[id, files]` after an upload and its sizes are made: `files` is
  `{"id", "uploads_dir", "uploads_url", "mime_type", "files": [{"file": "2026/11/photo.jpg", "path":
  "/srv/site/rp-content/uploads/2026/11/photo.jpg"}, …]}`. Copy each file.
* `delete_attachment` (action) gets the same `[id, files]` before the files are deleted. Remove
  the copies.
* `rp_attachment_files_changed` (action) gets `[id, {"old": [...], "new": [...]}]` (lists of
  `{"file", "path"}`) when an image's files are replaced (converted to WebP): copy the new ones,
  remove the old ones. The old local files are deleted right after.
* `rp_media_url_base` (option): once every file is copied, set it to the remote address (e.g.
  `https://media.example.com/uploads`). The core then addresses all uploads there: attachment and
  size URLs, srcset, and links already inside posts, with no plugin call per page. Clear it to
  serve from this server again. Local files can be deleted after the switch. Setting it needs
  the `site` permission.
* For existing media: list attachments with `rest` (`GET /wp/v2/media?per_page=100&page=N`), copy
  their files, working in batches from a queued job or scheduled event, then set
  `rp_media_url_base`.
* Any runtime works, sandboxed js and wasm too (so a storage plugin runs on shared hosting): ask
  for `network` (with the bucket's hosts in `network`, e.g. `*.r2.cloudflarestorage.com`) and
  `uploads`. Send each file with `http` and `"body_upload": file` (streamed by the core, never
  through the plugin's memory), sign with `hash` (`"upload": file`) and `hmac` (AWS SigV4). Copy
  from a queued job (`queue_push`), not inside the upload request: a big file takes a while. PHP,
  Node and Python plugins can also read `RP_UPLOADS_DIR` directly. Keep the access keys in the
  plugin's own options.

## Remote plugins (any language, over HTTPS)

The plugin's code runs on the vendor's server, never on the site (premium plugins, SaaS
integrations). Any language that can answer HTTPS POSTs with JSON works; no SDK needed.

The site gets only a manifest:

```json
{"name": "Acme Pricing", "version": "1.0.0", "runtime": "http",
 "url": "https://plugins.acme.com/hook", "permissions": ["network", "content:read"]}
```

`url` must be https (plain http and private addresses only with `RP_PLUGIN_LOCAL_URLS=1`, for
development); the `network` permission is required. Before it turns on, the owner sees a screen
naming the vendor's host and what it receives: what the permissions allow, and for each page it
works on the address, form fields sent to it, the signed-in user's id and roles, the visitor's IP and browser. Agents
can't turn remote plugins on.

Every message is one POST to `url` with a JSON body (the Request above) and these headers:

| header | value |
|---|---|
| `X-RP-Install` | the install's id |
| `X-RP-Timestamp` | Unix seconds when sent |
| `X-RP-Nonce` | random, new for every call (32 hex characters) |
| `X-RP-Signature` | `v1=` + lowercase hex HMAC-SHA256 of `<timestamp>.<nonce>.<raw body>`, keyed with the install's secret |

**Check every message:** reject (401) when the timestamp is more than 300 s from now, the
signature doesn't match (constant-time compare), or the install's nonce was already seen in the
last 300 s. Identical calls (the same filter twice in one page) have different nonces.

**Install** (when the owner turns it on): `{"kind": "install", "args": [{"id", "secret",
"permissions", "network"}], "context": {"plugin", "plugin_url", "site": {"name", "home", "url", "language"},
"api": {"base", "token"}, "version"}}`, signed with that new `secret` (check it against
`args[0].secret` and that `args[0].id` equals `X-RP-Install`). Before storing it, confirm the install with the site it names: `api.base` must be on the
same https origin as `site.home` or `site.url`, and `GET {api.base}rp/v1/remote-install/{id}`
must answer `{"proof"}` equal to lowercase hex HMAC-SHA256 of
`rp-install-proof.{id}.{plugin}.{plugin_url}` keyed with `secret`, where `plugin_url` is your
plugin's `url` exactly (refuse any other) and `plugin` your slug (anyone can send an install signed
with a secret of their own; only the real site can prove it, and only for the plugin and address
it was made for, so another vendor can't pass its install off as one of yours). Store id → secret, site, api, and use these stored values for every later call, not
the ones in a call's `context`. Reply `{"result": true}`; to refuse (no licence) reply any status with `{"error": "No licence for
this site."}`: the owner sees the message and the plugin stays off.

**Calls**: `describe`, `filter`, `action`, `shortcode`, `rest`, `admin_page`… exactly as for local
plugins (Request, Reply, Describe above), signed with the stored secret.

**Uninstall** (turned off): `{"kind": "uninstall"}`. Forget the install: its secret and token stop
working on the site. Turning it on again makes a new install.

**Calling the site**: `POST {api.base}rp/v1/host` with `Authorization: Bearer {api.token}` and a
host operation as the body (Calling the core), during a call (use that call's
`context.api`) or later (a sync: the stored one). The token has the plugin's permissions only.

**Outages**: page-rendering calls (`filter`, `filter_batch`, `action`, `shortcode`, `block` while a page renders, outside
the admin) wait at most 3 s; others the site's plugin time limit. A vendor that doesn't answer,
or takes over 1.5 s on three page calls in a row, is skipped for 30 s (filters keep their value,
or are emptied if declared in `fail_closed`; pages render and aren't cached). Registrations are kept from the last
`describe`, so a site restarting during an outage keeps its routes, blocks and pages.

Minimal check (Python, for illustration):

```python
import hmac, hashlib, time
def verified(headers, body: bytes, secret: str) -> bool:
    ts = int(headers.get("X-RP-Timestamp", "0"))
    nonce = headers.get("X-RP-Nonce", "")
    msg = f"{ts}.{nonce}.".encode() + body
    want = "v1=" + hmac.new(secret.encode(), msg, hashlib.sha256).hexdigest()
    # Also refuse a nonce already seen in the last 300 s (keep them per install).
    return nonce != "" and abs(time.time() - ts) <= 300 and hmac.compare_digest(want, headers.get("X-RP-Signature", ""))
```

The Node.js SDK does all of this: `rp.serveRemote({url, port, onInstall})` (`url`: your plugin's `url`) or
`app.post('/hook', rp.remoteHandler(o))` in Express; `rp.install()` names the site being answered;
`rp.asSite(id, fn)` calls a site outside a call.

## WebAssembly ABI

Exports: `memory`, `wp_alloc(len: i32) -> i32`, `wp_call(ptr: i32, len: i32) -> i64` (returns
`ptr << 32 | len` of the reply). Imports from module `wp`: `host_call(ptr, len) -> i64`,
`log(ptr, len)`. See `sdk/rust` for a ready-made Rust crate (`cargo build --target wasm32-unknown-unknown`).
