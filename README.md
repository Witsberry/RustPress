# RustPress — fast, AI-native publishing in Rust

A publishing core written in Rust: posts and pages, a template hierarchy, hooks (actions and
filters), roles and capabilities, a REST API and admin screens — with a plugin system that
accepts plugins in **any language** (WebAssembly, PHP, JavaScript, Python, or any HTTP service),
and **AI agents built into the admin** that build themes, plugins and content behind approvals.

The database layout is WordPress's own, so an existing WordPress database can be used as-is.

## Quick start

Download `rp` for Linux, macOS or Windows from the
[Releases page](https://github.com/Witsberry/RustPress/releases). It's one self-contained
program: no Rust, PHP, web server or database server needed.

```sh
./rp serve --root mysite          # then open http://127.0.0.1:8080/rp-admin/install
```

The setup wizard asks for a database (SQLite needs no setup; MySQL, MariaDB, PostgreSQL or an
existing WordPress database) and your administrator account.

**Putting a site online** (systemd, HTTPS with Caddy or nginx, Docker, Windows and macOS
services, email, backups, several sites, security): see **[HOSTING.md](HOSTING.md)**.

**Updating:** *Dashboard › Updates* in the admin, or `rp update` on the server. The download is
verified against the release checksums, and running sites switch to the new version on the same
socket: no request is refused or dropped.

### Building from source

```sh
cargo build --release                       # target/release/rp
cargo build --profile dist                  # smaller shipping build (LTO, stripped)
cargo zigbuild --profile dist --target x86_64-unknown-linux-musl   # static Linux build
```

`cargo zigbuild` comes from `pip install cargo-zigbuild`. Tagging a commit `v*` builds every
platform on GitHub Actions (`.github/workflows/release.yml`). `npm run build` compiles the
server and exports a static demo site to `dist/`.

### Commands

| command | what it does |
|---------|--------------|
| `rp serve [--listen ADDR] [--safe-mode]` | run the site (front end, `/rp-admin/`, `/rp-login`, `/rp-json/`) |
| `rp update [--check]` / `rp version` | install the latest release; running servers switch over without downtime |
| `rp install --url … --title … --user … --password … --email …` | the five-minute install, from the shell |
| `rp export DIR` | write the public site as static HTML (needs pretty permalinks) |
| `rp demo DIR` | build a throwaway demo site and export it |
| `rp plugin list \| activate \| deactivate \| export \| install FILE.zip` | manage plugins |
| `rp theme list \| activate \| build \| export \| install FILE.zip [--convert]` | manage themes (`build` compiles Tailwind) |
| `rp backup [FILE]` | every theme and plugin in one zip |
| `rp cleanup [--dry-run]` | clear stale AI workspace files, old rollback copies, trash and logs (also runs daily) |
| `rp import FILE.xml` / `rp export-content [FILE.xml]` | WordPress export files (WXR) in and out |
| `rp media regenerate` | rebuild image sizes |
| `rp cron list \| run` | scheduled events (the server runs them by itself) |
| `rp option get NAME \| set NAME VALUE` | read or change a setting |
| `rp user create LOGIN EMAIL PASSWORD [ROLE]` | add a user |
| `rp mcp --user ID [--abilities site,content,code,deploy]` | the site's AI tools as an MCP server (stdio) |

The site folder (`--root`, `$RP_ROOT`, or the current folder) holds `rp-config.toml` (created
on first run with fresh secret keys), `rp-content/` (themes, plugins, uploads, AI workspace) and
`sdk/`. Sites made before the rename keep working: `rp-config.toml` is still read, and the
`content_dir` it names is used.

### Addresses

| what | URL |
|------|-----|
| admin | `/rp-admin/` — clean screen names: `/rp-admin/themes`, `/rp-admin/posts`, `/rp-admin/settings/reading`, `/rp-admin/ai` … |
| log in | `/rp-login` |
| REST API | `/rp-json/` (`wp/v2` routes keep their standard shapes; `/wp-json/` also answers, for existing API clients) |
| files | `/rp-content/…` (`/wp-content/…` links in old content still resolve) |
| sitemap, comments, cron | `/sitemap.xml`, `/rp-comments`, `/rp-cron` |

Old `/wp-admin/*.php` and `/wp-login.php` links redirect to the new addresses.

## Databases

Chosen in the setup wizard, or set `database_url` in `rp-config.toml` (or `$RP_DATABASE_URL`):

| database | `database_url` |
|----------|----------------|
| SQLite (default) | `sqlite://rp-content/database.sqlite` |
| MySQL | `mysql://user:password@127.0.0.1:3306/wordpress` |
| MariaDB | `mariadb://user:password@127.0.0.1:3306/wordpress` |
| PostgreSQL | `postgres://user:password@127.0.0.1:5432/wordpress` |

On MySQL/MariaDB the tables are WordPress's own (`wp_posts`, `wp_options`…, DATETIME columns,
utf8mb4), so **an existing WordPress database can be used directly**: WordPress password hashes
(`$wp$` bcrypt, phpass and md5) verify, PHP-serialized roles and options are read, and structured
values are written back in PHP's serialized format so PHP WordPress keeps reading the database too.
`table_prefix` in `rp-config.toml` matches `$table_prefix`.

All four were tested with the same 76 end-to-end checks (SQLite, MySQL 8.0, MariaDB 11.8,
PostgreSQL 16), plus a two-way test against a database installed by PHP WordPress.

## What's included

* **Content**: posts, pages (hierarchical), attachments, revisions (25 kept), sticky posts,
  password-protected and private posts, scheduled posts (published on time), trash and restore,
  custom fields, custom post types and taxonomies (from plugins).
* **Taxonomies**: categories (hierarchical), tags, custom taxonomies; counts; term links.
* **Comments**: threaded, moderation rules (manual approval, previously-approved authors,
  registration required, closing old posts), spam/trash, comment feeds.
* **Users**: the five roles with WordPress's capabilities and meta-capability mapping, profiles,
  application passwords, server-side login sessions, nonces, password reset, registration.
* **Front end**: pretty permalinks (all WordPress structure tags) and plain links, archives by
  category, tag, author, date and post type, search, pagination, RSS 2 feeds, XML sitemaps,
  robots.txt, `the_content` pipeline (blocks → texturize → autop → shortcodes).
* **Blocks and shortcodes**: block-comment parsing with dynamic blocks (`core/latest-posts`,
  `core/categories`, `core/search`…), shortcodes `[gallery]`, `[caption]`, `[audio]`, `[video]`,
  plus any registered by plugins.
* **Menus and widgets**: Appearance › Menus (pages, posts, categories, tags and custom links,
  nested items, theme locations) and Appearance › Widgets (block widgets: search, recent posts,
  recent comments, archives, categories, tag cloud, text, HTML). Stored exactly like WordPress
  (`nav_menu` terms and `nav_menu_item` posts; `sidebars_widgets` and `widget_block`).
* **Themes**: `style.css` header, Jinja-style HTML templates, the template hierarchy, child
  themes. Bundled: *Twenty Rust* and its dark child theme.
* **Admin** (`/rp-admin/`): dashboard, posts/pages lists with bulk actions, a block editor
  (paragraph, heading, list, quote, image, code, shortcode, HTML, plus a code editor), media
  library and uploads, comments moderation, categories/tags, users, profile and application
  passwords, themes, plugins, all settings screens, Site Health with a hooks inspector, and
  pages added by plugins. Interactions run on Alpine.js (bundled, no CDN) talking to
  `/rp-admin/ajax`: uploads with progress bars and drag and drop, plugin installs with
  progress, activating plugins, moderating comments, trashing posts (with undo), Quick Draft and
  adding categories without reloading. Every screen still works with JavaScript off. Plugins can
  add their own `wp_ajax_{action}` / `wp_ajax_nopriv_{action}` handlers.
* **REST API** (`/rp-json/`): `wp/v2` posts, pages, media, custom post types, revisions,
  categories, tags, custom taxonomies, comments, users, settings, types, taxonomies, statuses,
  search, plugins, themes — with WordPress's parameters, response fields, `_embed`, `_fields`,
  `_envelope` and `X-WP-Total` headers. Auth: cookie + `X-WP-Nonce`, application passwords
  (Basic), plugin tokens (Bearer).

## AI agents

**AI** in the admin menu: a chat where agents build themes, plugins and content for the site.

* **Providers** (AI › Agents): Claude, OpenAI, Gemini, any OpenAI-compatible endpoint
  (OpenRouter, Groq, Ollama and LM Studio for local models), or **Claude Code** installed on the
  server — no API key, it uses its own login. Keys are stored encrypted with the site's secret key
  and never shown again. Each agent picks a model and an optional fallback model.
* **Agents** get abilities: *read the site*, *write content*, *build themes & plugins*,
  *propose installs*. Ready-made: Site Builder, Theme Designer, Plugin Developer, Content
  Writer, WordPress Migrator.
* **Chat** shows every step: the tools an agent calls, their results, and approval cards.
  Upload a WordPress theme or plugin `.zip` and an agent can study it and rebuild it natively.

Guard rails:

* Only administrators run agents, and an agent never has more rights than the person using it.
* Agents write only in `rp-content/ai-workspace/<project>/` (checked paths, text files only,
  size limits). There is no tool for configuration, raw SQL, users, secrets or other plugins'
  files; core is compiled Rust.
* Anything that changes the live site — installing, activating, editing or publishing content —
  is a **change** a person approves after seeing the diff. Applying keeps a snapshot, so every
  change can be **rolled back** (AI › Changes).
* Workspace themes can be **previewed** privately (only administrators see the preview).
* Uploaded files, posts and comments are treated as data, never as instructions.
* Every tool call goes to an audit log (`rp-content/ai/audit.log`, shown under AI › Changes);
  a daily token limit stops runaway agents.

Claude Code and other MCP clients reach the same guarded tools through `rp mcp`: chats started
with Claude Code run it with its built-in shell and file tools turned off, and without the server
owner's personal Claude Code setup. Gemini CLI works the same way (no built-in tools, our
settings forced over any user or folder settings), but Google has replaced it with Antigravity CLI
and it now only serves paid API keys: use the Gemini API provider instead. Antigravity CLI isn't
offered yet because its built-in tools can't be switched off for a headless run. Codex CLI isn't
offered because it always keeps a shell that can read the site's secrets. CLI agents get none of
the server's environment.

Working as a team:

* **Teammates.** Agents see each other and hand sub-tasks over (`ask_agent`), up to two levels
  deep, without loops. The chat links each hand-off. Ready-made roles include a **Product Owner**
  (shapes features, asks you the questions that matter, writes acceptance criteria), a **Security
  Reviewer** and a **QA Tester** (read-only). When reviewers exist, builders must get their review
  before proposing an install.
* **Questions.** Agents ask you for choices (one marked *Recommended*, e.g. which language a plugin
  should be written in), information or permission, then wait for your answer.
* **Checks.** `check_project` lints PHP, JavaScript, JSON and templates and scans for XSS,
  injection, shell use, unsafe deserialization, hard-coded secrets, missing permissions and
  oversized files. An install with errors or high findings can't be proposed.
* **Docs.** Every project carries a compressed `AGENTS.md` (files, hooks, data, permissions,
  decisions, changelog) kept up to date, so the next agent or developer understands it.
* **Live.** Replies stream in; an activity line shows what the agent is doing (thinking summary,
  the tool it runs, the teammate it waits for). Browser notifications (opt-in) call you back when
  an agent needs you or finishes while you are on another tab.

## Safety nets

* **Plugin permissions.** A plugin declares what it needs (`Permissions: content:read, options`
  header, or `"permissions"` in `plugin.json`): `content:read`, `content:write`, `options`,
  `users`, `site`. Without them it can only use its own options, public settings and its own REST
  routes. Plugins that declare nothing keep full access and are labelled so. WebAssembly plugins
  are fully sandboxed; process and HTTP plugins still run as programs on the server.
* **Auto-rollback.** After a change goes live, the site is checked; if a page fails, or the site
  answers with server errors three times within 15 minutes, the change is rolled back by itself.
* **Safe mode.** `/rp-admin/safe-mode?on=1` turns plugins off and uses the default theme for you
  only; `rp serve --safe-mode` (or `safe_mode = true`) does it for everyone.

## Moving themes and plugins

* **Export:** Themes and Plugins screens have *Export* per item and *Export all*; AI › Changes
  downloads workspace projects. `rp theme export SLUG`, `rp plugin export SLUG`, `rp backup`.
* **Install:** Appearance › Add New Theme, Plugins › Add New Plugin, or
  `rp theme install FILE.zip`, `rp plugin install FILE.zip` (`--replace`, `--activate`).
* **From WordPress:** theme zips convert on upload (`--convert` on the command line). Block themes
  convert fully — `theme.json` styles and fonts, templates, parts, patterns, query loops,
  navigation; classic PHP themes keep their stylesheet and assets on starter templates. Each
  conversion writes `CONVERSION.md` with what was left out; an agent can refine the rest
  (`convert_import`).

## Plugins in any language

A plugin is a folder in `rp-content/plugins/`. Every runtime speaks the same JSON protocol
(`sdk/PROTOCOL.md`): the core sends `{"kind","hook","args","context"}` and the plugin answers
`{"result","output","error"}`.

| runtime | how it runs | good for |
|---------|-------------|----------|
| `js` | JavaScript inside the core: QuickJS compiled to WebAssembly, same sandbox as `wasm`; nothing to install | most plugins: filters, shortcodes, blocks, REST routes, admin pages |
| `wasm` | WebAssembly module inside the core (wasmtime, sandboxed, fuel-limited, fresh instance per call) | Rust, C, Zig, AssemblyScript… |
| `stdio` | a program started per request: JSON on stdin, JSON on stdout | PHP, Python, Node, Ruby, binaries |
| `http` | a long-running service; an external `url`, or a `serve` command the core starts | busy plugins, any web stack |

**Installing:** Plugins › Add New Plugin uploads a `.zip` (or a single `.php` file), unpacks it
safely into `rp-content/plugins/` and can activate it straight away; `POST /rp-json/wp/v2/plugins`
does the same (multipart field `pluginzip`, `status=active`). Set `disallow_file_mods = true` in
`rp-config.toml` to turn installing and removing off. Large WordPress plugins built on WordPress
internals (WooCommerce, Yoast, Elementor) install but won't activate; the installer says so.

**Speed:** a plugin is only called for the hooks, shortcodes and routes it registered. PHP plugins
are kept running in the background (PHP's built-in server, started once and restarted if it
dies), so a call costs a couple of milliseconds instead of starting PHP each time. Set
`RP_PHP_PER_CALL=1` to go back to one PHP process per call. RustPress picks a real PHP program
on its own and skips wrapper scripts (some dev tools run `php` inside a container, where a
background server can't be reached); set `php_binary = "/usr/bin/php"` in `rp-config.toml` or
`RP_PHP` to choose one. Plugin services stop with the server, even if it is killed.

**PHP plugins work the classic way.** A folder with a PHP file carrying a `Plugin Name:` header
needs no manifest; the PHP SDK is prepended automatically and provides `add_filter`,
`add_action`, `add_shortcode`, `register_rest_route`, `register_post_type`,
`register_taxonomy`, `register_block_type`, `add_menu_page`/`add_options_page`, `get_option`,
`update_option`, `get_posts`, `esc_html` & co., `WP_REST_Request`/`WP_REST_Response`/`WP_Error`.

```php
<?php
/**
 * Plugin Name: Thanks
 */
add_filter( 'the_content', function ( $content ) {
    return $content . '<p>Thanks for reading!</p>';
} );
```

A sandboxed JavaScript plugin needs nothing on the server (no Node):

```json
{ "name": "Twice", "runtime": "js", "entry": "plugin.js" }
```

```js
const wp = require('rustpress')();
wp.addShortcode('twice', (atts) => String(Number(atts.n || 0) * 2));
wp.addFilter('the_content', async (html) => html + '<p>' + wp.esc(await wp.getOption('blogname')) + '</p>');
wp.run();
```

The same file runs under Node too. The sandbox engine is built from `js-runtime/`
(`js-runtime/build.sh`) into `bundled/js-runtime.wasm`, which is embedded in `rp`.

Other languages add a `plugin.json`:

```json
{ "name": "My Plugin", "runtime": "stdio", "entry": "main.py" }
```

SDKs (written to `sdk/` beside `rp-config.toml`): PHP, JavaScript (Node), Python, Rust (WASM).
Plugins call back into the site with their token: `POST /rp-json/rp/v1/host` with
`get_option`, `update_option`, `rest`, `apply_filters`, `do_action` or `log`.

Bundled examples: **Hello PHP** (classic PHP: reading time, `[hello]`, footer note, admin notice,
settings page, REST route), **WebAssembly Hello** (hand-written WAT), **Word Stats** (Node.js
over HTTP, calls the REST API back), **Simple Books** (custom post type and taxonomy in PHP).
`examples/plugins/reading-time-wasm` is a Rust plugin built with the Rust SDK.

**Building Rust plugins on the server:** `rp plugin build DIR` (and AI agents, through
`check_project`) compiles a Rust plugin into `plugin.wasm` when Rust and the
`wasm32-unknown-unknown` target are installed. The build is fenced: RustPress writes the
Cargo.toml itself, dependencies are limited to the SDK, serde, serde_json, once_cell and regex,
and `build.rs`, `include_str!`/`include_bytes!`/`env!` and `#[path]` are refused, so plugin
code can't read server files or run programs while compiling.

## Also included

* **Theme options** with a live customizer (Appearance › Theme Options): themes declare settings
  in `theme-options.json` (text, colours, Media Library images, links, repeaters), and changes
  preview in real time before saving.
* **Tailwind themes**: Tailwind v4 compiled ahead of time (the standalone tool is downloaded and
  checked once).
* **File editors** for themes and plugins, with syntax checks and automatic undo if a change
  breaks the site.
* **Import and export** of WordPress export files (WXR), with attachments.
* **Email** through SMTP or sendmail, sent from a background queue with retries.
* **Image sizes** (thumbnail, medium, large…) with `srcset`.
* **Scheduled events** (WP-Cron compatible), run by the server itself.

## Not in this version

Multisite, the full Gutenberg editor (this one edits flat blocks and opens nested layouts in the
code editor), translations (English only), XML-RPC, pingbacks/trackbacks, and running unmodified
PHP plugins that rely on WordPress internals beyond the SDK's functions.

## Layout

```
src/            the core (one module per WordPress area: posts, terms, comments, users, auth,
                hooks, plugins, themes, frontend, feed, rest/, admin/, db, install…)
bundled/        default theme, example plugins and SDKs (embedded in the binary)
examples/       a Rust → WebAssembly plugin
```

## Releasing

Push a tag `vX.Y.Z` (after bumping `version` in `Cargo.toml`). The workflow builds every platform,
writes `SHA256SUMS.txt` and signs it with the Ed25519 release key from the `UPDATE_SIGNING_KEY`
repository secret (the PEM private key). `rp update` only installs releases with a valid
signature from the public key in `src/update.rs`; without the secret the release fails rather
than publish unsigned files. Keep the private key out of the repository.
