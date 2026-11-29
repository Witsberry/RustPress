## What's new in 0.1.1

**Host it almost anywhere**
- Shared hosting (Hostinger, cPanel, Plesk…): `rp cgi` runs under Apache, LiteSpeed, nginx or
  Caddy as FastCGI (fast, one process for many requests) or CGI; `rp cgi-setup` writes the
  `.htaccess` and start scripts. A cron job runs `rp cron run`.
- Docker image and ready configs for Render, Railway, Fly.io and DigitalOcean App Platform;
  `PORT`, `RP_SECRET_KEY`, `RP_TRUSTED_PROXIES` from the environment.
- Managed PostgreSQL and MySQL over TLS (`sslmode=require`, `verify-full`).
- Redis, Valkey and Memcached caching (`cache_url`): pages shared between servers, an object
  cache for plugins.

**Updates without downtime:** Dashboard › Updates or `rp update`, signed releases.

**Plugins**
- Public addresses at the site root (`/sitemap.xml`), their own database tables (no SQL), the
  object cache, and tools for AI agents and MCP clients.
- MCP over HTTP for AI apps (`/rp-json/rp/v1/ai/mcp`, application passwords).
- Python plugins keep running between calls, like PHP; tuned OPcache and `php_options`.
- Removing a plugin offers to delete its data; Tools › Database shows every table and its
  owner, and cleans and compacts the database weekly.

**Admin**
- The RustPress logo, a show/hide button and strength meter on password fields (weak passwords
  are refused), a redesigned Appearance › Menus with drag and drop, and the menu now marks the
  right section on every screen.
- AI agents read the database structure, list every address the site answers, and prepare a
  GitHub issue for you when the core is at fault.

**Fixes:** expired transients weren't cleaned up on MySQL; Tools › Database didn't open; the
example plugins are no longer switched on for new sites.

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
