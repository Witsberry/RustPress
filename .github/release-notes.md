## What's new in 0.1.6

**Agents can see the pages they build.** A new `screenshot_preview` tool renders a theme you're
building in a headless browser and hands the agent the actual image, so it can judge layout,
spacing, colour and overflow — and catch visual problems — instead of working from the HTML
alone. It checks desktop and mobile widths before proposing a theme. Needs Chromium or Google
Chrome on the server (or `RP_CHROME`); with no browser it falls back to the page's text and says
so. Over MCP, the screenshot comes back as an image your client can view.

**Lighter on tokens.** Screenshots are large and go stale the moment a page changes, so only the
two most recent are kept in what's sent to the model; older ones become a one-line note and the
agent re-shoots if it needs a fresh look. The stored conversation keeps everything.

**Releases build faster.** Both macOS binaries are now built on a single Apple-silicon runner
(it cross-compiles the Intel one), so a release no longer waits on two scarce macOS machines.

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
