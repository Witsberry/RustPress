<p align="center"><img src="assets/logo.svg" width="96" height="96" alt="RustPress logo"></p>

# RustPress — fast, AI-native publishing in Rust

<p align="center">
<a href="https://github.com/Witsberry/RustPress/actions/workflows/ci.yml"><img src="https://github.com/Witsberry/RustPress/actions/workflows/ci.yml/badge.svg" alt="CI: tests and dependency audit"></a>
<a href="https://github.com/Witsberry/RustPress/releases/latest"><img src="https://img.shields.io/github/v/release/Witsberry/RustPress?label=release" alt="Latest release"></a>
<a href="https://github.com/Witsberry/RustPress/releases"><img src="https://img.shields.io/github/downloads/Witsberry/RustPress/total?label=downloads" alt="Downloads"></a>
<a href="SECURITY.md"><img src="https://img.shields.io/badge/security-model%20%26%20reporting-informational" alt="Security model"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--only-blue" alt="License: AGPL-3.0-only with a plugin and theme exception"></a>
</p>

A publishing core written in Rust: posts and pages, a template hierarchy, hooks (actions and
filters), roles and capabilities, a REST API and admin screens — with a plugin system that
accepts plugins in **any language** (WebAssembly, PHP, JavaScript, Python, or any HTTP service),
and **AI agents built into the admin** that build themes, plugins and content behind approvals.

The database layout is WordPress's own, so an existing WordPress database can be used as-is.

<p align="center"><img src="docs/screenshots/dashboard.webp" width="900" alt="The RustPress admin dashboard: the familiar left menu, At a Glance with post, page and comment counts, Activity with scheduled and recent posts, Quick Draft and the RustPress Engine box, in a calm light theme"></p>

<table>
<tr>
<td width="50%"><img src="docs/screenshots/ai-approvals.webp" alt="AI › Changes: an agent's proposed edit to a post shown as a diff, with Approve and Reject buttons"><br><sub>Agents propose; you see the exact change and approve or reject it.</sub></td>
<td width="50%"><img src="docs/screenshots/posts.webp" alt="The Posts list with status pills for Draft, Pending and Scheduled, row actions, bulk actions and search"><br><sub>Posts, pages and comments work the way WordPress users expect.</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/screenshots/plugins-permissions.webp" alt="The Plugins screen listing each plugin's runtime (WebAssembly, a PHP process, a Node.js service) and how much access it has"><br><sub>Each plugin shows how it runs and what it may touch.</sub></td>
<td width="50%"><img src="docs/screenshots/dark-mode.webp" alt="The post editor in dark mode, with the Publish box on the right"><br><sub>Dark mode follows your system; five colour schemes per user.</sub></td>
</tr>
<tr>
<td colspan="2"><img src="docs/screenshots/block-editor.webp" alt="The block editor editing a post: a heading, a paragraph, two columns, a quote and a list, styled by the site's theme, with the Publish box on the right"><br><sub>A light block editor that keeps WordPress block content exactly as it was, styled by your theme.</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/screenshots/wp-migrate.webp" alt="Tools › Migrate from WordPress: the site, its WordPress theme and each WordPress plugin with what RustPress does about it and what the site uses"><br><sub>Migrate from WordPress lists what came along and what each plugin needs.</sub></td>
<td width="50%"><img src="docs/screenshots/static-publish.webp" alt="Tools › Static publishing: repository, branch, access token and public address, with checks before publishing"><br><sub>Publish the site as plain files to GitHub Pages, Netlify or Cloudflare Pages.</sub></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="docs/screenshots/mobile.webp" width="720" alt="Three phone screens side by side: the dashboard, the posts list stacked into rows, and an AI change waiting for approval"><br><sub>Every admin screen works on a phone.</sub></td>
</tr>
</table>

## Quick start

On Linux (any distribution) or macOS, one command installs `rp`; it checks the download's
checksum and the release signature:

```sh
curl -fsSL https://raw.githubusercontent.com/Witsberry/RustPress/main/install.sh | sh
rp serve --root mysite            # prints http://127.0.0.1:8080/rp-admin/install?key=… : open it
```

Or download it for Linux, macOS or Windows from the
[Releases page](https://github.com/Witsberry/RustPress/releases). It's one self-contained
program: no Rust, PHP, web server or database server needed.

**Hosting with Node.js apps** (Hostinger, cPanel, Plesk): the installer's second choice, *Node.js
app*, downloads a ready app (`rustpress-<version>-node-linux-x64.zip`, also on the Releases page)
to upload in your host's panel. See [HOSTING.md](HOSTING.md#as-a-nodejs-app-preferred-where-the-host-offers-nodejs-apps).

The setup wizard asks for a database (SQLite needs no setup; MySQL, MariaDB, PostgreSQL or an
existing WordPress database) and your administrator account. The one-time **setup key** in the
printed address makes sure nobody else sets the site up first.

**Coming from WordPress?** See [Moving from WordPress](#moving-from-wordpress): import an export
file (posts, pages, comments, menus, media) in the admin or with `rp import`, or run straight on
the WordPress database.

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
| `rp update [--check]` / `rp version` | install the latest signed release; running servers switch over without downtime |
| `rp install --url … --title … --user … --password - --email …` | the five-minute install, from the shell |
| `rp publish [--dry-run]` | publish the static site to the Git repository set in Tools › Static publishing (GitHub/GitLab Pages, Netlify, Cloudflare Pages) |
| `rp export DIR [--base URL]` | write the public site as static HTML for any static host (needs pretty permalinks; `--base`: its public address, e.g. `https://me.github.io/blog`) |
| `rp demo DIR` | build a throwaway demo site and export it |
| `rp bench [--json] [--all] [--only a,b] [--root DIR] [--keep DIR] [--database URL]` | benchmark a throwaway site (or a site, read-only; `--keep` keeps the seeded one): requests per second, latency, memory (HOSTING.md › Benchmarks, with reference numbers) |
| `rp plugin list \| activate \| deactivate \| export \| install FILE.zip\|SLUG \| build DIR` | manage plugins (`install SLUG`: from the directory; `build` compiles a Rust plugin to WebAssembly) |
| `rp theme list \| activate \| build \| export \| install FILE.zip\|SLUG [--convert]` | manage themes (`install SLUG`: from the directory; `build` compiles Tailwind) |
| `rp backup [FILE]` | every theme and plugin in one zip |
| `rp db schema \| optimize \| leftovers \| plugin-data SLUG [--remove]` | database structure, upkeep and plugin data (see Databases) |
| `rp cache status \| flush` | check the cache server (Redis, Valkey, Memcached); make cached pages stale |
| `rp cleanup [--dry-run]` | clear stale AI workspace files, old rollback copies, trash and logs (also runs daily) |
| `rp import FILE.xml [--author LOGIN] [--create-users] [--no-attachments] [--allow-local-attachments]` | import a WordPress export file (attachments go to the Media Library) |
| `rp export-content [FILE.xml] [--content post\|page\|all]` | write a WordPress export file |
| `rp media regenerate` | rebuild image sizes |
| `rp cron list \| run` | scheduled events (the server runs them by itself) |
| `rp cache flush` | clear every cache (pages on all servers, plugins' cached data, templates, Cloudflare); also **Clear cache** in the admin toolbar and Settings › Speed |
| `rp option get NAME \| set NAME VALUE` | read or change a setting |
| `rp user create LOGIN EMAIL - [ROLE]` | add a user (password from standard input; `env` reads `RP_USER_PASSWORD`) |
| `rp user password LOGIN -` | set a user's password (forgotten admin password) |
| `rp mcp --user ID [--abilities site,content,code,deploy]` | the site's AI tools as an MCP server (stdio; also over HTTP at `/rp-json/rp/v1/ai/mcp`) |
| `rp user app-password LOGIN NAME` | an application password for an API client or AI app |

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
| realtime (WebSockets, Pusher protocol) | `/rp-ws/app/<key>`; publish at `/rp-ws/apps/<id>/events`; browser client `/rp-ws/client.js` |
| MCP server for AI apps | `/rp-mcp` (AI › Connections) |

Old `/wp-admin/*.php` and `/wp-login.php` links redirect to the new addresses.

## Databases

Chosen in the setup wizard, or set `database_url` in `rp-config.toml` (or `$RP_DATABASE_URL`):

| database | `database_url` |
|----------|----------------|
| SQLite (default) | `sqlite://rp-content/database.sqlite` |
| MySQL | `mysql://user:password@127.0.0.1:3306/wordpress` |
| MariaDB | `mariadb://user:password@127.0.0.1:3306/wordpress` |
| PostgreSQL | `postgres://user:password@127.0.0.1:5432/wordpress` |

New sites name their tables `rp_posts`, `rp_options`… (`table_prefix`, default `rp_`). On
MySQL/MariaDB the tables are WordPress's own layout (`wp_posts`, `wp_options`…, DATETIME columns,
utf8mb4), so **an existing WordPress database can be used directly**: WordPress password hashes
(`$wp$` bcrypt, phpass and md5) verify, PHP-serialized roles and options are read, and structured
values are written back in PHP's serialized format so PHP WordPress keeps reading the database too.
`table_prefix` in `rp-config.toml` matches `$table_prefix` (set it to `wp_` for a WordPress database).

**Upkeep.** Data nothing points to any more (metadata of deleted posts, comments, terms and users,
expired transients) is cleared daily, and the tables are compacted weekly (SQLite `VACUUM`, MySQL
`OPTIMIZE TABLE`, PostgreSQL `VACUUM ANALYZE`). Tools › Database shows every table with its owner and
row count, optimizes on demand (optionally trimming old revisions) and lists data left by removed
plugins. From the command line: `rp db schema`, `rp db optimize [--revisions 5]`, `rp db leftovers`,
`rp db plugin-data SLUG [--remove]`.

**Hosting anywhere.** A VPS or Docker gets everything. Render, Railway and Fly.io work with the
`Dockerfile` and the configs in `deploy/`. Shared hosting (Hostinger, cPanel…) runs it as FastCGI
or CGI (`rp cgi-setup`). Managed PostgreSQL and MySQL connect over TLS. See HOSTING.md › "Where can
I host it?" for what works where and what to do instead.

**Plugin data.** Plugins get their own tables without writing SQL (`wp.db.createTable('orders', {…})`,
`rp_db_create_table(…)`; see `bundled/sdk/PROTOCOL.md`). Ownership is recorded, so removing a plugin
asks whether to keep its data or delete it with the plugin: its tables, its settings and metadata
named after it, and its scheduled tasks.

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
  themes, blocks placed in templates (`{{ block("core/search") }}`), ready-made sections
  (`patterns/*.html`) the block editor offers under Insert › Sections as ordinary editable
  blocks, and demos (`demos/<name>/`): sample sites with pages, menus, images and theme settings
  that Appearance › Demos previews and imports in one step, keeping what you already set (agents
  save one from your site with `save_demo`). Plugins a theme or demo needs get Install and
  Activate buttons. Bundled: *Twenty Rust* and its dark child theme. App-like themes can ship Hotwired Turbo (agents add the checked official
  build to the theme with `add_library`, so each theme keeps the version it was tested with; no
  CDN): page changes without reloads, regions updated in place, forms and live events answered
  with Turbo Streams from plugin pages.
* **Plugin and theme directory**: browse, install and update signed plugins and themes from
  Plugins › Add New and Themes › Add New, and Dashboard › Updates. Share your own from Add New ›
  Publish (connect GitHub once, one click per version). Cards and the Details page show each
  package's screenshot and README. Changed an installed one? Updates can merge and keep your
  changes, and you can send your changes to the publisher as a pull request. "Report an issue"
  opens a pre-filled issue on its GitHub. AI agents search it before building and ask your
  approval to install, merge, publish or contribute. How trust works: [SECURITY.md](SECURITY.md#plugin-and-theme-directory).
* **Admin** (`/rp-admin/`): dashboard, posts/pages lists with bulk actions, a block editor
  that edits Gutenberg content in place and keeps it byte for byte (nested layouts, drag and
  drop, slash commands, theme colours, undo, list view, a code editor; written inside the
  theme's own page styles, or a plain page; 37 KB compressed), media
  library and uploads, comments moderation, categories/tags, users, profile and application
  passwords, themes, plugins, all settings screens, Site Health with a hooks inspector, and
  pages added by plugins. A calm look that follows the system's dark mode, five colour schemes
  per user (Users › Profile), right to left, and every screen usable from 320 px wide. Plugin
  screens use the same design system ([`bundled/sdk/DESIGN.md`](bundled/sdk/DESIGN.md)). Interactions run on Alpine.js (bundled, no CDN) talking to
  `/rp-admin/ajax`: uploads with progress bars and drag and drop, plugin installs with
  progress, activating plugins, moderating comments, trashing posts (with undo), Quick Draft and
  adding categories without reloading. Every screen still works with JavaScript off. Plugins can
  add their own `wp_ajax_{action}` / `wp_ajax_nopriv_{action}` handlers.
* **REST API** (`/rp-json/`): `wp/v2` posts, pages, media, custom post types, revisions,
  categories, tags, custom taxonomies, comments, users, settings, types, taxonomies, statuses,
  search, plugins, themes — with WordPress's parameters, response fields, `_embed`, `_fields`,
  `_envelope` and `X-WP-Total` headers. Auth: cookie + `X-WP-Nonce`, application passwords
  (Basic), plugin tokens (Bearer), and app sign-in for mobile apps: `POST /rp-json/rp/v1/token`
  gives a 1-hour access token (Bearer) and a rotating refresh token (`/token/refresh`,
  `/token/revoke`, `/token/sessions`).

## AI agents

**AI** in the admin menu: a chat where agents build themes, plugins and content for the site.

* **Providers** (AI › Agents): Claude, OpenAI, Gemini, any OpenAI-compatible endpoint
  (OpenRouter, Groq, Ollama and LM Studio for local models), or **Claude Code** installed on the
  server — no API key, it uses its own login. Keys are stored encrypted with the site's secret key
  and never shown again. Each agent picks a model and an optional fallback model.
* **Auto models**: set an agent (or one chat, from the picker next to the message box) to *Auto*
  and each message goes to the provider's light, standard or heavy model (haiku/sonnet/opus,
  mini/full, flash/pro; adjustable per provider), chosen by rules, with no extra model call:
  quick questions go light, building and reviews go heavy. The model holds for the whole
  message so prompt caching keeps hitting. It only steps up, never down: a lighter model about
  to change anything, repeated errors or a refusal hand the work to a stronger one. Effort
  follows the tier (capped by the agent's setting), teammate chats pick for their own role, and
  every reply shows which model wrote it.
* **Agents** get abilities: *read the site*, *write content*, *build themes & plugins*,
  *review code*, *propose installs*. Ready-made, added with the first provider: Site Builder,
  Theme Designer, Plugin Developer, Content Writer, Product Owner, Security Reviewer, QA Tester,
  WordPress Migrator.
* **Skills** (AI › Skills): instruction packs agents load for a task.
  - Built in: design taste, theme building (option-driven themes, no generic AI look), plugin
    building, plugin AI tools, accessibility, SEO, web performance, copywriting, responsive
    layout, data access, APIs for apps, WordPress migration, secure plugins (with an OWASP Top
    10 checklist), security audits and memory safety.
  - Add your own, or install one from GitHub: paste `npx skills add https://github.com/owner/repo
    --skill name`, `owner/repo` or a SKILL.md address.
  - You review a skill before it's installed. Its reference files stay separate, and agents open
    them only when needed.
  - Short skills pinned to an agent sit in its instructions; long ones are loaded at the step that
    needs them (plan, build, verify), so every step of a run sends less.
* **Browser** (AI › Browser): agents open the site's pages in a headless Chrome, Chromium, Edge
  or Brave on the server (nothing to add to RustPress) and get a screenshot plus console errors,
  failed and blocked requests, the status and the page text. They click, type and press keys
  through menus, search and forms, at phone and desktop widths, and preview workspace themes the
  same way. The screen shows the browser found, tests it and turns it off.
* **Memory** (AI › Memory): agents remember lasting facts about you across chats: who you are,
  your brand, taste and how you like to work. They use it to tailor suggestions, never to decide
  for you. You can edit it, clear it or turn it off.
* **Running the site:** agents (and MCP apps) can read and propose changes to settings, theme
  options, menus, categories and tags, redirects, page addresses and comment moderation, and to
  every plugin settings page. Each change is a proposal you approve and can roll back. The site
  address, admin email, registration, roles, permalinks and secret-looking plugin fields stay
  yours alone.
* **Chat** shows every step: the tools an agent calls, their results, and approval cards.
  Upload a WordPress theme or plugin `.zip` and an agent can study it and rebuild it natively.

Guard rails:

* Only administrators run agents, and an agent never has more rights than the person using it.
* Agents write only in `rp-content/ai-workspace/<project>/` (checked paths, text files only,
  size limits). There is no tool for configuration, raw SQL, users, secrets or other plugins'
  settings files; core is compiled Rust.
* Anything that changes the live site (installing, activating, editing or publishing content)
  is a **change** a person approves after seeing the complete diff. The project is frozen when it
  is proposed, so what is installed is exactly what was shown. Applying keeps a snapshot, so every
  change can be **rolled back** (AI › Changes).
* Workspace themes can be **previewed** privately; preview pages run in a sandbox, so scripts in
  an unapproved theme can't act as the administrator. Their stylesheets, fonts and scripts load
  from a signed, hour-long address instead of the login cookie.
* The agents' browser opens only this site's pages, as a visitor (never logged in). All its
  traffic goes through a guard that checks each address when it connects: this site, plus
  stylesheets, fonts, images and scripts from the usual CDNs and hosts you add, on public
  addresses only (never the server's own network, so a page can't reach internal services or
  send the site's data elsewhere). Forms and other requests that send data are blocked, so
  testing never creates comments, orders or messages; service workers and popups never run.
  Chrome keeps its sandbox unless you allow otherwise. A fresh profile each time, one at a time,
  a minute at most.
* Theme templates, Tailwind CSS and Rust plugin builds can't read files outside the project or
  run code on the server (Rust builds run in a bubblewrap sandbox).
* A teammate never gets writing abilities the agent asking it lacks.
* Uploaded files, posts, comments, logs and teammates' reports are treated as data, never as
  instructions; drafts agents write are HTML-filtered like any untrusted author's.
* When an agent traces a problem to RustPress itself (which agents can't change), it explains it
  and gives you a link to a pre-filled GitHub issue with the cause and the fix it suggests;
  secrets, emails, your site's address and server paths are masked, and nothing is sent until
  you submit it yourself.
* Every tool call goes to an audit log (`rp-content/ai/audit.log`, shown under AI › Changes);
  a daily token limit and an optional per-chat limit (with its teammate chats) stop runaway agents.

**Build AI apps on the site.** The same tools are an MCP server two ways: `rp mcp` (stdio, on the
server) and `POST /rp-json/rp/v1/ai/mcp?abilities=content` (HTTP, for AI apps anywhere, with an
administrator's application password: `rp user app-password LOGIN NAME`). Plugins add their own
tools: a shop plugin registers `create_product`, and the site's agents, Claude Desktop or your own
AI app can then fill the catalogue.

```js
rp.registerAiTool('create_product', { description: 'Create a product', risk: 'ask',
  inputSchema: { type: 'object', properties: { title: { type: 'string' }, price: { type: 'number' } }, required: ['title'] } },
  async (a) => ({ id: (await rp.db.insert('products', { title: a.title, price: a.price })).id }));
```

A tool's `risk` decides what happens: `read` and `draft` tools run at once; `ask` tools (the
default, for anything that changes the live site) become proposals the owner approves under AI ›
Changes. A plugin's settings page made with `addSettingsPage` needs no tool: agents read and change
it through `get_settings` and `propose_settings`. The owner can turn any plugin tool off (AI › Agents › Tools from plugins); plugins can't
call the AI API themselves; results are treated as data, never instructions; every call is audited.

**Use other services' tools.** Under AI › External tools, connect MCP servers from other
services (HeyGen for video, design tools, automations, your own systems): give the server's
address and sign in with OAuth (RustPress registers itself, with PKCE) or a key in a header. Their
tools reach your agents as `mcp__<server>__<tool>`. Every tool asks before it runs until you mark
it "runs at once" (or off), you choose which agents may use each server, keys and tokens are
stored encrypted, and only https servers on the public internet are reached. Images a tool returns
stay with the chat; files it links to (a rendered video, say) go to the media library when an agent
calls `save_media_from_url`, which only accepts addresses a tool returned or you gave.

Claude Code and other MCP clients reach the same guarded tools through `rp mcp`, and get the
site's rules and workflow with them (the MCP server's instructions): chats started
with Claude Code run it with its built-in shell and file tools turned off, and without the server
owner's personal Claude Code setup. Antigravity CLI (`agy`, Google's successor to Gemini CLI)
runs over its Agent Client Protocol with every tool set to ask first: RustPress grants its own
tools and refuses the rest (shell, files outside an empty private folder, subagents). Its web
search can't be refused, so with web access off the agent is only told not to use it. Codex CLI
isn't offered because it always keeps a shell that can read the site's secrets. CLI agents get none of
the server's environment and never the database password. Where the server has bubblewrap,
Antigravity CLI runs inside it with the site's folder hidden, or the chat is refused with the reason.

Working as a team:

* **Teammates.** Agents see each other and hand sub-tasks over (`ask_agent`), up to two levels
  deep, without loops. Agents write to each other tersely (fewer tokens); what reaches you
  (replies, questions, reports) is plain language. The chat links each hand-off. Ready-made roles include a **Product Owner**
  (shapes features, asks you the questions that matter, writes acceptance criteria), a **Security
  Reviewer** and a **QA Tester** (read-only). When reviewers exist, builders must get their review
  before proposing an install.
* **Questions.** Agents ask you for choices (one marked *Recommended*, e.g. which language a plugin
  should be written in), information or permission, then wait for your answer.
* **Decision gates.** Some decisions are always yours. Before building, agents ask about:
  - the requirements;
  - whether a theme or plugin is for this site only or reusable, and its name, author and
    licence (a reusable one never carries the site's name);
  - the plugin language;
  - anything with a cost;
  - changes to live addresses, and anything that can't be undone.

  `my_access` shows an agent its real abilities and tools, so it never guesses at settings.
* **Checks.** `check_project` lints PHP, JavaScript, JSON and templates, builds what the project
  needs (Tailwind CSS, Rust plugins), and scans for remote code execution, XSS, injection, SSRF,
  open redirects, weak randomness, XXE, REST routes without permission checks, unsafe
  deserialization, hard-coded secrets, memory-leak patterns, missing permissions and oversized
  files. An install with errors or high findings can't be proposed, and the Security Reviewer and
  QA Tester go through the OWASP Top 10 before it is.
* **Logs.** Agents read the site log (`read_logs`) when something breaks and after previews.
* **Docs.** Every project carries a compressed `AGENTS.md` (files, hooks, data, permissions,
  decisions, changelog) kept up to date, so the next agent or developer understands it. Code
  comments only where the code alone would mislead (why, invariants, gotchas). The RustPress
  reference agents read (`rustpress_docs`) comes in sections, with search, so long SDKs cost only
  the part needed.
* **Live.** Replies stream in, and an activity line shows what the agent is doing (thinking
  summary, the tool it runs, the teammate it waits for). The bell in the admin bar tells you when
  an agent finishes, asks you something or proposes a change, on any screen. It can also send a
  browser notification (opt-in) when you're in another tab.
* **Chat on any device.** The chat has a phone layout with a slide-in chat list. Attach files
  from the message box, or paste or drop them. Mark a chat and its teammate chats as read in one
  click; deleting a chat deletes its teammate chats too.
* **Token use** per chat, including teammate chats: input, cached input and output tokens, and
  calls, per model, so you can judge the cost.

## Scheduled tasks and background jobs

Scheduled posts, email, WordPress-style cron events (`wp_schedule_event`) and plugins' background
jobs all run by themselves inside `rp serve`: events every 30 seconds, jobs as soon as they are due
(`queue_workers` workers, default 2). **No cron job is needed** on a VPS, in Docker or on platforms
like Render, Railway or Fly.io.

Without `rp serve` (shared hosting with CGI/FastCGI, serverless) add a system cron job that runs
every minute, either the command or the address:

```
* * * * * cd /path/to/site && /path/to/rp cron run >/dev/null 2>&1
* * * * * curl -fsS https://example.com/rp-cron >/dev/null
```

- **Retries:** a job that fails runs again after a growing pause (30 s, 2 min, 10 min by default,
  with jitter) until its attempts are used up; then it waits under Tools › Scheduled tasks to be
  retried or deleted, and `rp_job_failed` fires. A one-off cron event whose plugin callback fails is
  retried the same way.
- **No self-inflicted load:** a hook that fails 5 times in a row rests (1 minute, doubling up to an
  hour) instead of hammering a service that is down; at most 50 jobs per pass per worker;
  `/rp-cron` answers at most once every 10 seconds.
- **Several servers on one database:** run them all. A database lease lets one run the events at a
  time and each job is claimed by exactly one worker. `background_cron = false` in rp-config.toml
  turns the built-in runner off on a server (then a cron job must run `rp cron run`).
- `rp cron list` shows events and job counts; Tools › Scheduled tasks shows both, with failures.

Plugins queue jobs with `rp.queue.push(hook, args, {delay, attempts, backoff, unique})` (JS),
`wp_rs_queue_push()` or Action Scheduler's `as_enqueue_async_action()` /
`as_schedule_single_action()` (PHP), `queue_push()` (Python, Rust); see PROTOCOL.md.

## Safety nets

* **Plugin permissions.** A plugin declares what it needs (`Permissions: content:read, options`
  header, or `"permissions"` in `plugin.json`): `content:read`, `content:write`, `options`,
  `users`, `site`. Without them it can only use its own options, public settings and its own REST
  routes. Plugins that declare nothing keep full access and are labelled so. AI and mail settings
  are off limits to every plugin, plugins can't register routes in core namespaces, and they
  never see visitors' cookies. JavaScript (`js`) and WebAssembly plugins are fully sandboxed;
  process and HTTP plugins still run as programs on the server.
* **A broken plugin doesn't take the site down.** Plugins run outside the core: a crash, an
  exception or a hang fails only that plugin's part of the page and is logged. Calls have time
  limits, memory is capped (PHP 128 MB, Node 256 MB, sandboxed 64 MB per call), and plugin
  services that keep growing are restarted and flagged as likely leaks.
* **Auto-rollback.** After a change goes live, the site is checked; if a page fails, or the site
  answers with server errors three times within 15 minutes, the change is rolled back by itself.
* **Safe mode.** `/rp-admin/safe-mode?on=1` turns plugins off and uses the default theme for you
  only; `rp serve --safe-mode` (or `safe_mode = true`) does it for everyone.
* **Logs.** Tools › Logs: errors from plugins, PHP, themes, the database, email, scheduled
  events, crashes and visitors' browsers, one file per day (split at `log_max_lines`), never
  served on the web, with secrets masked; plugins add their own entries.

## Headless

Build the public site with Next.js, Astro, SvelteKit or an app, and use RustPress for writing, the
admin and the API (**Settings › Headless**):

* **API:** `/rp-json/wp/v2/` (posts, pages, media, categories, tags, menus, comments, users,
  search, custom types), WordPress's own shapes, so WordPress headless libraries work. Public
  content needs no key; drafts, private content and writing use an **application password** kept
  on your front end's server.
* **Headless mode:** the theme front end turns off; visitors are redirected to the same address on
  your front end, and permalinks, sitemaps and "View" links point there (media stays here).
* **CORS:** browsers on the origins you list may call the API (exact origins, no cookies).
  Public files (themes, plugins, uploads) may be read from any origin, and anonymous GETs from
  sandboxed pages (origin `null`) get public data, never with cookies.
* **Webhooks:** posts, pages, terms, menus, comments and settings changes are POSTed (batched) to
  your URLs, signed: `X-RP-Signature: sha256=HMAC_SHA256(secret, X-RP-Timestamp + "." + body)`.
* **Previews:** "Preview" on a draft opens `<front end>/api/preview?id=&type=&token=`; the token
  reads that one draft for 10 minutes: `GET /rp-json/wp/v2/<type>/<id>?preview_token=<token>`.

Next.js (App Router), revalidating on change and showing drafts:

```ts
// app/api/revalidate/route.ts
import crypto from 'node:crypto';
import { revalidatePath } from 'next/cache';
export async function POST(req: Request) {
  const body = await req.text();
  const ts = req.headers.get('x-rp-timestamp') ?? '';
  const sig = req.headers.get('x-rp-signature') ?? '';
  const want = 'sha256=' + crypto.createHmac('sha256', process.env.RP_WEBHOOK_SECRET!).update(`${ts}.${body}`).digest('hex');
  const fresh = Math.abs(Date.now() / 1000 - Number(ts)) < 300;
  if (!fresh || sig.length !== want.length || !crypto.timingSafeEqual(Buffer.from(sig), Buffer.from(want))) {
    return new Response('bad signature', { status: 401 });
  }
  for (const e of JSON.parse(body).events) if (e.link) revalidatePath(new URL(e.link).pathname);
  revalidatePath('/');
  return Response.json({ ok: true });
}

// app/api/preview/route.ts
import { draftMode } from 'next/headers';
import { redirect } from 'next/navigation';
export async function GET(req: Request) {
  const u = new URL(req.url);
  const [id, type, token] = ['id', 'type', 'token'].map((k) => u.searchParams.get(k));
  const r = await fetch(`${process.env.RP_API}/wp/v2/${type}/${id}?preview_token=${token}`, { cache: 'no-store' });
  if (!r.ok) return new Response('Preview link expired', { status: 401 });
  (await draftMode()).enable();
  redirect(`/preview/${type}/${id}?token=${token}`); // that page fetches the same URL
}
```

## Security

Built with the OWASP Top 10 in mind and reviewed against it: parameterized SQL everywhere,
an HTML5 allow-list sanitizer for anything untrusted users post, safe URL handling, nonces and
capability checks on every state change, brute-force limits on logins and API passwords,
security headers (no framing of the admin, nosniff), admin screens kept from plugins' and
themes' public-page scripts, plugins in an OS sandbox, signed self-updates and directory packages, a one-time setup key,
SSRF protection for imports, uploads served with a script-blocking policy and never through links
planted in the uploads or theme folders, request size and
parsing limits, constant-time secret comparisons and a private `rp-config.toml`. See the
security checklist in [HOSTING.md](HOSTING.md#12-security-checklist), with a hardened systemd service.

AI agents and connected apps never see your secret keys, passwords or tokens: they see that a value is set, never the value. Don't paste secrets into chat; enter them in the settings screens. Details and limits in [SECURITY.md](SECURITY.md#ai-agents-and-mcp).

## Moving from WordPress

* **Content:** in WordPress, *Tools › Export › All content*; here, **Tools › Import**: upload the
  `.xml` (or a `.zip` of it). Posts, pages, custom post types, comments, categories, tags, custom
  fields, featured images, menus and authors come across, and attachments are downloaded into the
  Media Library (with thumbnails) and the links in your content updated. The import runs in the
  background with a progress bar, so big sites are fine; running it again skips what's already
  there. From the shell: `rp import export.xml` (`--author LOGIN` to assign everything to one
  user, `--no-attachments`, `--allow-local-attachments` when the old site is on this computer or
  your network; downloads go to public addresses only otherwise).
* **Or the whole database:** point RustPress at the WordPress MySQL/MariaDB database (setup
  wizard, or `database_url` and `table_prefix`) and it runs on it as is, users and passwords
  included.
* **The whole site, rebuilt:** with the database and `wp-content` folder in place, **Tools ›
  Migrate from WordPress** lists the theme, plugins (and what the site uses of each), page builder
  pages and extra tables; **Migrate with AI** hands it to the migration agent, which rebuilds it
  natively and keeps your data and addresses. **Finish migration** then moves the site into
  `rp-content` (files copied, the old folder kept as a backup). RustPress plugins that replace
  WordPress ones can be installed first; tell the agent to use them and it works on their data
  instead of rebuilding. Step by step: HOSTING.md › Moving from WordPress (the whole site).
* **Themes:** upload a WordPress theme zip under Appearance › Add New Theme (block themes convert
  fully), or let the WordPress Migrator agent rebuild it.
* **Plugins:** classic PHP plugins that stick to common WordPress functions run through the PHP
  SDK; for the rest, upload the zip in the AI chat and an agent rebuilds it natively.

## Moving themes and plugins

* **Export:** Themes and Plugins screens have *Export* per item and *Export all*; AI › Changes
  downloads workspace projects. `rp theme export SLUG`, `rp plugin export SLUG`, `rp backup`.
* **Install:** Appearance › Add New Theme, Plugins › Add New Plugin, or
  `rp theme install FILE.zip`, `rp plugin install FILE.zip` (`--replace`, `--activate`). From the
  directory: Browse on the same screens, or `rp plugin install SLUG`, `rp theme install SLUG`.
* **From WordPress:** theme zips convert on upload (`--convert` on the command line). Block themes
  convert fully: `theme.json` styles and fonts, templates, parts, patterns (offered as editor
  sections), query loops, navigation; classic PHP themes keep their stylesheet and assets on starter templates. Each
  conversion writes `CONVERSION.md` with what was left out; an agent can refine the rest
  (`convert_import`).

## Plugins in any language

A plugin is a folder in `rp-content/plugins/`. Every runtime speaks the same JSON protocol
(`sdk/PROTOCOL.md`): the core sends `{"kind","hook","args","context"}` and the plugin answers
`{"result","output","error"}`. Plugin admin screens use the admin design system
([`bundled/sdk/DESIGN.md`](bundled/sdk/DESIGN.md)): WordPress class names and `--rp-` tokens, so
they follow each user's colour scheme, dark mode and phone layout.

| runtime | how it runs | good for |
|---------|-------------|----------|
| `js` | JavaScript inside the core: QuickJS compiled to WebAssembly, same sandbox as `wasm`; nothing to install | most plugins: filters, shortcodes, blocks, REST routes, admin pages |
| `wasm` | WebAssembly module inside the core (wasmtime, sandboxed, a time limit per call; loaded copies are reused for up to 100 calls) | Rust, C, Zig, AssemblyScript… |
| `stdio` | a program started per request: JSON on stdin, JSON on stdout | PHP, Python, Node, Ruby, binaries |
| `http` | a long-running service; a `serve` command the core starts, or a vendor's `url` (a remote plugin) | busy plugins, any web stack |

**Installing:** Plugins › Add New Plugin uploads a `.zip` (or a single `.php` file), unpacks it
safely into `rp-content/plugins/` and can activate it straight away; `POST /rp-json/wp/v2/plugins`
does the same (multipart field `pluginzip`, `status=active`). Set `disallow_file_mods = true` in
`rp-config.toml` to turn installing and removing off. Large WordPress plugins built on WordPress
internals (WooCommerce, Yoast, Elementor) install but won't activate; the installer says so.

**Remote plugins** run on their vendor's server, in any language, like Shopify apps: the site
gets only a `plugin.json` with the vendor's https address, so premium code stays private. The
owner sees whose server it runs on and what it receives before turning it on; every call is
signed with a secret made for that site, and a slow or offline vendor never holds up a page. The
protocol is plain HTTPS and JSON (`sdk/PROTOCOL.md`, "Remote plugins"); the Node.js SDK does it
with `rp.serveRemote()`.

**Media elsewhere:** storage plugins (S3, Cloudflare R2, a CDN) copy uploads as they arrive, in
any runtime including the sandbox (the `uploads` permission, files streamed from disk), then
`rp_media_url_base` serves every image from there.

**Speed:** a plugin is only called for the hooks, shortcodes and routes it registered, and its
filters and actions only where it's needed: a plugin declares a scope (`"scope"` in plugin.json:
areas, paths like `/shop/*`, content types, page kinds; or `Load On:` headers in PHP), and
**Plugins › Where it runs** lets the owner set or override it per plugin. PHP plugins
are kept running in the background (PHP's built-in server, started once and restarted if it
dies), so a call costs a couple of milliseconds instead of starting PHP each time; Python
plugins using the SDK's `run()` are kept running the same way (a small threaded HTTP service).
Set `RP_PHP_PER_CALL=1` to go back to one process per call. RustPress picks a real PHP program
on its own and skips wrapper scripts (some dev tools run `php` inside a container, where a
background server can't be reached); set `php_binary = "/usr/bin/php"` in `rp-config.toml` or
`RP_PHP` to choose one. Plugin services stop with the server, even if it is killed.

**PHP plugins work the classic way.** A folder with a PHP file carrying a `Plugin Name:` header
needs no manifest; the PHP SDK is prepended automatically and provides `add_filter`,
`add_action`, `add_shortcode`, `register_rest_route`, `register_post_type`,
`register_taxonomy`, `register_block_type`, `add_menu_page`/`add_options_page`, `get_option`,
`update_option`, `get_posts`, `esc_html` & co., `WP_REST_Request`/`WP_REST_Response`/`WP_Error`.

**Plugins keep private files and hand them out themselves**: invoices, paid downloads and exports
go in the plugin's own folder (`rp_file_put()`, `rp.files.put()`), which is never served directly;
a page or route returns `{file: 'invoices/42.pdf'}` once the plugin has checked who's asking.
Images, PDFs and QR codes a plugin makes go back as bytes (`body_base64`).

**Plugins can answer at the site root**, like an SEO plugin serving `/sitemap.xml` without a
file on disk: `rp_register_page( '/sitemap.xml', $callback )` in PHP, `rp.registerPage(path, cb)`
in JavaScript (`{name}` segments and a trailing `*` match). A plugin's address replaces the
core's `/sitemap.xml` or `/robots.txt`; core paths (`/rp-admin`, `/rp-json`, `/rp-content`,
`/rp-login`…) and addresses another plugin already holds are refused. The AI agents list every
address in use (`list_endpoints`) before adding one, and ask you when the one they need is taken.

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
const rp = require('rustpress')();
rp.addShortcode('twice', (atts) => String(Number(atts.n || 0) * 2));
rp.addFilter('the_content', async (html) => html + '<p>' + rp.esc(await rp.getOption('blogname')) + '</p>');
rp.run();
```

The same file runs under Node too. The sandbox engine is built from `js-runtime/`
(`js-runtime/build.sh`) into `bundled/js-runtime.wasm`, which is embedded in `rp`.

Other languages add a `plugin.json`:

```json
{ "name": "My Plugin", "runtime": "stdio", "entry": "main.py" }
```

SDKs (written to `sdk/` beside `rp-config.toml`): PHP, JavaScript (Node and the sandbox),
Python, Rust (WASM). Plugins call back into the site with their token (`POST
/rp-json/rp/v1/host`) or the `wp.host_call` import: `get_option`, `update_option`,
`delete_option`, `rest`, `apply_filters`, `do_action`, `mail`, scheduled events
(`cron_schedule`, `cron_clear`…) and `log` with a level (`rp.log(msg, 'error')`, `rp_log()`,
`log()`), which lands in Tools › Logs.

Bundled examples: **Hello PHP** (classic PHP: reading time, `[hello]`, footer note, admin notice,
settings page, REST route), **WebAssembly Hello** (hand-written WAT), **Word Stats** (Node.js
over HTTP, calls the REST API back), **Simple Books** (custom post type and taxonomy in PHP).
They're installed on new sites but switched off; activate them under Plugins to try them.
`examples/plugins/reading-time-wasm` is a Rust plugin built with the Rust SDK.

**Building Rust plugins on the server:** `rp plugin build DIR` (and AI agents, through
`check_project`) compiles a Rust plugin into `plugin.wasm` when Rust, the
`wasm32-unknown-unknown` target and bubblewrap (Linux) are installed. The build is fenced: it
runs in a bubblewrap sandbox that sees only the toolchain, the SDK and the build folder,
RustPress writes the Cargo.toml itself, dependencies are limited to the SDK, serde, serde_json,
once_cell and regex, and `build.rs`, `include_str!`/`include_bytes!`/`env!` and `#[path]` are
refused (checked with Rust's own tokenizer), so plugin code can't read server files or run
programs while compiling. Without the sandbox, nothing is built.

## Also included

* **Theme options** with a live customizer (Appearance › Theme Options): themes declare settings
  in `theme-options.json` (text, colours, Media Library images, links, repeaters). Changes
  preview in real time at desktop, tablet and phone widths, and save without reloading.
* **Tailwind themes**: Tailwind v4 compiled ahead of time (the standalone tool is downloaded and
  checked once).
* **File editors** for themes and plugins, in a lightweight VS Code-like layout:
  - a nested file tree with a filter, which you can resize or hide (Ctrl+B) and which becomes a
    drawer on phones;
  - tabs (up to 12, each keeping its cursor and scroll), with preview tabs and a close menu;
  - search in all files (Ctrl+Shift+F), find and replace, go to file (Ctrl+P), go to line;
  - autocomplete (including RustPress's PHP functions), formatting (Shift+Alt+F) and VS Code's
    shortcuts (F1 lists them);
  - on phones: full screen above the keyboard, with a row of coding keys;
  - syntax checks as you type, a warning if the file changed since you opened it, "Undo last
    save", and automatic undo if a change breaks the site.
* **Redirects** (Tools › Redirects, REST `rp/v1/redirects`, agent and MCP tools):
  - 301, 302, 307 and 308 redirects, and 410 for removed pages;
  - hit counts and CSV import;
  - applied only where no page answers.

  A published page whose address changes keeps its old address working. Imported WordPress
  `_wp_old_slug` addresses carry over.
* **Installable app** (Settings › General › App): visitors add the site to their home screen.
  The home page, published pages (up to 20) and the 10 newest posts work offline from the first
  visit, plus pages they opened, paths the owner adds ("Also keep offline") and paths plugins add
  (`rp_offline_urls`). The copy holds at most 300 entries and refreshes daily; offline, the app
  lists the pages it kept. It starts fresh after an update or a theme or settings change. The
  core's own service worker never keeps the admin or signed-in pages; turned off, it removes
  itself from visitors' devices.
* **Realtime** (Settings › Realtime): a built-in WebSocket server that speaks the Pusher
  protocol, so `pusher-js`, Laravel Echo and Pusher server libraries work against your own site.
  - Supports public, private and presence channels, with per-app keys and allowed origins.
  - Plugins publish to their own channels.
  - The page tests the connection and shows the setup for the web server in front of RustPress.
* **Notifications**: a bell in the admin bar for approvals, agent replies and questions,
  comments to moderate, new versions and failed jobs. Updates arrive live, with polling as a
  fallback. Plugins can notify administrators too.
* **Import and export** of WordPress export files (WXR), with attachments, in the background.
* **Static publishing** (Tools › Static publishing, `rp publish`): the public site as plain files,
  pushed to a Git branch that GitHub Pages, GitLab Pages, Netlify or Cloudflare Pages serves. By
  hand or a minute after each change; only changed files are sent. `rp export DIR` writes the
  same files to a folder for any other static host.
* **Personal data requests** (Tools › Export Personal Data, Tools › Erase Personal Data), as in
  WordPress, for administrators only:
  - add a request by email address; the person can be asked to confirm by a link that works for
    24 hours;
  - export: a .zip (JSON and a readable page) with the profile, comments, signed-in sessions
    (address and browser) and what plugins add. It is made when you download it and never
    stored on the site; passwords, keys and tokens are never in it;
  - erase: comments stay but become anonymous, name and profile details are removed, the
    account stays. An administrator's data is never erased here.

  Plugins add their data with the `wp_privacy_personal_data_exporters` and
  `wp_privacy_personal_data_erasers` filters (they need the `users` and `content:read`
  permissions).
* **Setup wizard** with a database step (SQLite, MySQL, MariaDB, PostgreSQL), guarded by a
  one-time setup key.
* **Self-updates** (Dashboard › Updates, `rp update`): signed, verified, without downtime.
* **Speed:** on an ordinary laptop, about 70,000 cached pages and 7,500 freshly rendered posts a
  second on SQLite (reference numbers for SQLite, MySQL and PostgreSQL, and how they were measured:
  HOSTING.md › Benchmarks). A full-page cache for logged-out visitors (emptied the moment content, comments,
  users or public settings change; off with option `rp_page_cache` = 0; `X-Cache` header; pages
  kept with ready gzip and brotli copies; one render when many visitors ask for the same page),
  templates compiled once and reused, gzip/brotli compression, safe HTML and CSS minification
  (option `rp_minify` = 0 turns it off; JavaScript is left as it is), per-request caching of posts,
  users, terms and meta (lists load theirs together; plugin processes' calls share the page's),
  and a `Server-Timing` header for administrators (queries, database time, plugin calls and their
  time, total). Plugins with per-visitor output opt a page out with the `rp_page_cacheable` filter,
  vary it with `rp_page_cache_key`, and purge a CDN on the `rp_cache_purged` action.
  Signed-out visitors' browsers fetch the next page's HTML on hover (Speculation Rules; Settings ›
  Reading: on hover, on click or off), so pages open at once.
* **Redis, Valkey and Memcached** (`cache_url` in `rp-config.toml`): cached pages shared by every
  server behind a load balancer, invalidated on all of them at once, and a persistent object cache
  for plugins (`wp_cache_*`, transients, `wp.cache`). Built-in clients (TLS with `rediss://`); if
  the cache server is down, pages render without it. `rp cache status | flush`.
* **Logs** (Tools › Logs) and a **daily cleanup** of stale working files, old backups, trash and
  old logs (`rp cleanup`; storage shown in Site Health).
* **Email** through SMTP or sendmail, sent from a background queue with retries.
* **Image sizes** (thumbnail, medium, large, up to 2560 px) with `srcset` and a `sizes` hint from
  the width each image is shown at (the theme's `Content Width:`), and **WebP** (Settings › Media):
  uploads saved as WebP, existing images converted in the background with links in content,
  widgets and theme settings updated; originals deleted or kept.
* **Scheduled events** (WP-Cron compatible), run by the server itself.

## Not in this version

* Translations are in: language packs (`languages/<domain>-<locale>.json` in a
  plugin, theme or `rp-content/languages/`), a language per user for the admin, and right-to-left
  layout; WordPress `.mo` files aren't read.
* Later: **apps from plugins** (a plugin's own pages as a separate installable app with offline
  pages, through the core's service worker). Today the whole site is one app (Settings › General
  › App); plugins can't register service workers but can add pages to its offline list.
* Not planned for now: multisite, XML-RPC, pingbacks/trackbacks, and running unmodified PHP
  plugins that rely on WordPress internals beyond the SDK's functions (WooCommerce, Elementor…).
* Refused by design, unlike WordPress: uploaded files running as scripts on the site's address
  (they're served sandboxed), plugins reading other plugins' settings or hooks that decide
  capabilities without declaring the permission, and agents changing the site without approval.

## Layout

```
src/            the core (one module per WordPress area: posts, terms, comments, users, auth,
                hooks, plugins, themes, frontend, feed, rest/, admin/, db, install…; ai/ for
                agents; logs, update, housekeeping, importer…)
bundled/        default themes, the Tailwind starter, example plugins, SDKs, built-in skills and
                the JavaScript sandbox (js-runtime.wasm), all embedded in the binary
js-runtime/     source of the JavaScript sandbox (QuickJS → WebAssembly; build.sh)
examples/       a Rust → WebAssembly plugin
HOSTING.md      setting up and hosting a site
.github/        the release workflow and release notes
```

## Releasing

Push a tag `vX.Y.Z` (after bumping `version` in `Cargo.toml`). The workflow builds every platform,
writes `SHA256SUMS.txt` and signs it with the Ed25519 release key from the `UPDATE_SIGNING_KEY`
repository secret (the PEM private key). `rp update` only installs releases with a valid
signature from the public key in `src/update.rs`; without the secret the release fails rather
than publish unsigned files. Keep the private key out of the repository.

## License

RustPress is dual-licensed:

* **Open source: [GNU AGPL, version 3 only](LICENSE)**, with the
  [RustPress Plugin and Theme Exception](LICENSE-EXCEPTION.md). If you modify RustPress and let
  people use it over a network (a SaaS, a hosting platform, a managed service), you must offer
  those users the complete source code of your modified version under the same license.
* **Commercial license from Witsberry**: for modifying RustPress and offering it as a service or
  in a product without publishing your changes. Contact
  [Witsberry](https://github.com/Witsberry) for terms.

Plugins and themes that work through RustPress's plugin protocol, hooks, REST/MCP, templates and
SDKs need neither: they can use any license, including proprietary, and may include the SDKs and
starter files. Running unmodified RustPress, for your own sites or your clients', needs no
commercial license either. Releases up to 0.1.18 were published under GPL-2.0-or-later and stay
available under that license.
