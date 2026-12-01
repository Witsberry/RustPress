## What's new in 0.1.8

**Updates reach every site, and tell you about each one.**
- `rp update` finds every site on the server running this program, switches each to the new
  version without downtime, and reports per site: switched, or still on the old version.
- If a site waits, it says why (usually AI agent runs finishing, at most 10 minutes). It also
  gives the exact command to restart it: `supervisorctl restart <program>` for supervisor, or
  `systemctl restart <unit>` for systemd.
- `sudo rp update --now` restarts supervisor- and systemd-managed sites at once.
- Running `rp update` when you're already up to date still moves sites left on the old version.
- Dashboard › Updates tells you when its site is behind the installed program, and has a
  **Switch to the new version now** button.

**Realtime connection check.** Settings › Realtime tests a live connection from your browser and
detects the web server in front of RustPress: nginx, Apache, Caddy, LiteSpeed, Traefik, HAProxy or
Cloudflare. It then shows the exact lines to add, with the address your server really listens on.

**Security fixes**
- Web addresses that could be decoded into a `javascript:` link once printed are refused,
  including menu items that were already saved.
- The realtime server limits how fast a connection can subscribe and how many channels can exist
  at once. It frees unused channels and connection slots promptly.
- Agent memory can be written only from a chat with you, at most 5 times per chat. Outside AI
  apps can't change it and can read it only on a full-access connection. Agents treat memories as
  facts about you, never as instructions.
- `rp update` trusts restart details only from root's or the site owner's processes.
- Plugins can't publish on another plugin's realtime channels.
- Redirect loops are caught regardless of letter case.
- Notifications reach every administrator on large sites.

Also in this release: the README covers 0.1.7's features, and the agent docs explain template
escaping.

0.1.7 added agents that ask before deciding, memory across chats, a built-in realtime server,
notifications, redirects and address changes, skills from GitHub, and a phone-friendly admin.
See the [0.1.7 release](https://github.com/Witsberry/RustPress/releases/tag/v0.1.7).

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
