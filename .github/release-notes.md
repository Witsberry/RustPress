## What's new in 0.1.12

**Shared hosting, the easy way: a Node.js app.** Hosts with Node.js apps (Hostinger Business and
Cloud, cPanel's "Setup Node.js App", Plesk) can now run RustPress at full speed, with AI agents,
realtime and plugins kept running.
- **Download and upload:** `rustpress-0.1.12-node-linux-x64.zip` (ARM: `-node-linux-arm64.zip`)
  holds `server.js`, `package.json` and RustPress. Upload it as a Node.js app (framework Express,
  entry `server.js`) and open the site. The site's data lives in `~/rustpress-site`, so a newer
  zip keeps it.
- **Or the installer:** `install.sh` now asks *Standard* or *Node.js app*.
- **Or build it:** `rp node-setup --dir app` (or `--portable`).
- Safe on shared servers: a random private port, a per-start secret RustPress requires (other
  accounts get 403), one RustPress per site however many copies the host starts, and RustPress
  stops with its launcher.
- **Threads follow the host's process limit**, which fixes "can't spawn worker thread" on shared
  hosts. `rp serve --port 3000` sets the port.
- **PHP-only hosts:** `rp cgi-setup --php` runs RustPress through a small PHP bridge.

**Installable app (PWA).** Settings › General › App: visitors add the site to their home screen,
and pages they opened work offline. The core's own service worker never keeps the admin or
signed-in pages; turned off, it removes itself from visitors' devices.

**Plugins in an OS sandbox.** PHP, Python and Node plugins run with Landlock, seccomp and (with
systemd `Delegate=yes`) cgroups: their own folder only, no other plugins' files or the site's
settings, no network except through the core, no signals to the server, capped memory, processes
and CPU. Site Health shows what this server enforces. Plugins also lost several ways to gain
rights they weren't given, and admin addresses are clean (no `.php`).

**The admin is kept from public-page scripts.** A plugin's or theme's script on a public page
can no longer load admin pages to act as a signed-in owner: admin addresses answer only real
page visits and the admin's own scripts. Service workers other than the core's are refused, and
comments from the public form are always HTML-filtered.

**AI agents**
- **A real browser** (AI › Browser): agents open pages, click and check their work, behind a
  network guard.
- **Code tools:** a project map, search with line numbers, and exact in-place edits.
- **Auto models:** light, standard or heavy per message, stepping up when the work needs it.
- **Prompt-injection defences:** a fetched page or file can't make an agent send site data
  elsewhere, and options the owner clicks no longer count as the owner's own words.
- Shorter instructions, skills loaded on demand.

**Faster API under load.** SQLite no longer serializes concurrent requests: REST reads went
from about 1,200 to 6,300 requests per second at 64 connections.

**Theme previews** load child themes' parent styles, fonts, module scripts and public REST
calls. The preview can't open pop-ups, and in current browsers it can't navigate to other sites.

**Security.** Two independent reviews of this release found and fixed: plugins started with the
site running outside the sandbox, a network-rule bypass through SCTP and MPTCP sockets, plugin
programs run unsandboxed while probing interpreters, shared PHP code caches between plugins, and
the issues above. All Linux builds are fully static (no glibc version needed).

## Download

| system | file |
|--------|------|
| Linux, Intel/AMD (any distribution) | `rustpress-…-linux-x64.tar.gz` |
| Linux, ARM (Raspberry Pi 4/5, Graviton) | `rustpress-…-linux-arm64.tar.gz` |
| macOS, Apple Silicon | `rustpress-…-macos-arm64.tar.gz` |
| macOS, Intel | `rustpress-…-macos-x64.tar.gz` |
| Windows 10/11, Server | `rustpress-…-windows-x64.zip` |
| Node.js app (Hostinger, cPanel, Plesk), Intel/AMD | `rustpress-…-node-linux-x64.zip` |
| Node.js app, ARM | `rustpress-…-node-linux-arm64.zip` |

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
