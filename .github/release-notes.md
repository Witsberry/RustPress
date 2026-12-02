## What's new in 0.1.13

**Node.js app fixes for Hostinger and similar hosts.**
- **Works where local ports are blocked:** server.js now talks to RustPress over a private Unix
  socket (mode 600, plus the per-start secret) instead of a local TCP port, which some shared
  hosts refuse between processes. This fixes sites stuck on "RustPress is starting".
- **The setup key is in the deploy log:** `npm install` prints `RustPress setup key: …` until the
  site is set up, and the app's log shows it too. `rp setup-key` prints it on demand.
- **Claude Code and Gemini CLI are found on these hosts:** a provider command may start with
  `~/`, the CLI gets a home folder when the host starts apps without one, and the Node.js app
  puts its own `node` and `~/.local/bin` on the PATH (Claude Code installed with npm is a `node`
  script). When a CLI can't start, the message says why: no such file, a missing interpreter, or a
  missing library.
- server.js doesn't get stuck on a stale launcher file, waits for RustPress instead of answering
  503 during start-up, and logs why RustPress didn't start (`rp-launcher.log` in the site folder).

- **JavaScript and WebAssembly plugins activate on thread-capped hosts:** compiling them no
  longer starts a thread per CPU (it crashed with "The global thread pool has not been
  initialized"), and hosts that cap virtual memory get plugin memories that grow in place.
- **Node.js plugins find `node`** when the host starts apps with a bare PATH (the Node.js app
  passes its own node; CloudLinux, cPanel and Plesk Node.js folders are searched too).
- **PHP plugins no longer stall** on hosts that refuse local TCP between programs: RustPress
  tests it once and runs them per call right away, instead of waiting about 20 seconds for a
  kept-running PHP server that can't be reached.
- **Site Health › This host** and `rp doctor` show what the host allows: thread and memory
  limits, local connections between programs, Node.js, PHP and Python, disk and outgoing HTTPS.
- **Updates from the admin work in the Node.js app** (Dashboard › Updates): RustPress hands its
  socket to the new version in the same process, after agent runs finish, without dropping a
  request.

To update a Node.js app from 0.1.12: upload `rustpress-0.1.13-node-linux-x64.zip` over the old
app and restart it (the site in `~/rustpress-site` is kept). From 0.1.13 on, Dashboard › Updates
is enough; upload a new zip only when its release notes say server.js changed.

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
