## What's new in 0.1.4

**Plugins can do what WordPress plugins do.** Custom fields and meta boxes, roles and
capabilities, rewrite rules, admin menus and settings pages, editor blocks with their own
editing UI, templates for custom content types, scripts and styles, nonces and CSRF protection,
WP_Query with meta and taxonomy queries, `$wpdb` and `dbDelta` for ported plugins, calls to other
websites, dashboard and sidebar widgets — in all four SDKs (JavaScript, PHP, Python, Rust).

**Plugins build on each other.** A plugin or theme declares what it needs
(`Requires Plugins: shop-core (>=1.2)`, `Requires RustPress: 0.1.4`); it isn't turned on until
that's there, and what it needs can't be removed from under it. Plugins extend each other
through hooks, as in WordPress, with rules on who may fire what.

**Background jobs.** Work that is slow or may fail (calling a payment service, sending in bulk)
runs in background workers with retries, growing pauses, and a breaker that rests a failing
job. Several servers can share one database without running a job twice. WooCommerce's Action
Scheduler functions work. Tools › Scheduled tasks shows failed jobs to retry or delete.

**Private files for plugins** — invoices, paid downloads, exports — handed to visitors only after
the plugin's own checks, and images or PDFs a plugin makes sent as they are.

**The media library dialog** wherever an image or file is chosen: upload with progress, search,
filter, and edit alt text.

**Dashboard widgets** can be hidden and arranged by each user. **Clear cache** is in the admin
toolbar and Settings › Speed.

**AI agents** can use tools from other services through MCP (HeyGen, design and automation
tools, your own systems), each call approved by you unless you allow it to run at once. AI apps
connect to your site with scoped keys or OAuth (AI › Connections). Agents can read the web when
you allow it, use attached files, draw icons and images, and gather requirements before building.

**Built-in SEO**: descriptions, link previews, JSON-LD, robots.txt, `llms.txt` and Markdown
versions of pages, plus a site icon made in every size from one image.

**Agents know all of it.** The SDK references, the plugin protocol and the skills agents load
(plugin-builder, secure-plugins) cover everything above.

**Security.** This release went through two security reviews; every finding is fixed (plugin SQL,
CSRF, OAuth, hooks between plugins, job queue, file serving and more).

## Download

| system | file |
|--------|------|
| Linux, Intel/AMD (any distribution) | `rustpress-…-linux-x64.tar.gz` |
| Linux, ARM (Raspberry Pi 4/5, Graviton) | `rustpress-…-linux-arm64.tar.gz` |
| macOS, Apple Silicon | `rustpress-…-macos-arm64.tar.gz` |
| macOS, Intel | `rustpress-…-macos-x64.tar.gz` |
| Windows 10/11, Server | `rustpress-…-windows-x64.zip` |

`SHA256SUMS.txt` has the checksums.

## Get started

Unpack, then run:

```sh
./rp serve --root mysite          # Windows: rp.exe serve --root mysite
```

Open <http://127.0.0.1:8080/rp-admin/install> and follow the wizard: choose a database
(SQLite needs no setup; MySQL, MariaDB, PostgreSQL or an existing WordPress database also
work), then create your administrator account.

Nothing else to install: no Rust, PHP, web server or database server. Shared hosting, Docker
and cloud platforms: see HOSTING.md › "Where can I host it?". On macOS, allow the
unsigned program once with `xattr -d com.apple.quarantine ./rp`.

## Updating

From 0.1.1 on: **Dashboard › Updates** in the admin, or `rp update` on the server. Running sites
switch to the new version without dropping a request. Earlier versions: replace the `rp` program
and restart once.

To put a site online (systemd service, HTTPS with Caddy or nginx, Docker, Windows and macOS
services, email, backups, updates), follow
[HOSTING.md](https://github.com/Witsberry/RustPress/blob/main/HOSTING.md), which is also
inside every download.
