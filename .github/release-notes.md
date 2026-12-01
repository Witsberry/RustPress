## What's new in 0.1.7

**Agents ask before they decide.** Before building a theme or plugin, agents ask whether it is
for this site only or reusable on other sites, and what its name, author and licence should be.
They no longer invent a name from your site or sign everything "RustPress AI". The same goes for
plugin languages, costs, changing live addresses and anything that can't be undone.

**Agents remember you.** What you tell them about yourself, your brand, your taste and how you
like to work carries over to new chats. They use it to suggest options that fit you, never to
skip asking. You can see, edit or switch off memory under AI › Memory.

**Your own realtime server, built in.** `rp serve` now includes a WebSocket server that speaks
the Pusher protocol, so `pusher-js`, Laravel Echo and Pusher server libraries work with your site
as they are. Create apps under Settings › Realtime. Plugins can push to their own channels.
Settings › Realtime tests the connection from your browser, detects the web server in front
(nginx, Apache, Caddy, LiteSpeed, Traefik, HAProxy, Cloudflare) and shows the exact lines to add,
with your server's address filled in.

**Notifications.** A bell in the admin bar tells you when something needs you, even while you're on
another screen:
- a change waiting for approval;
- an agent finished, stopped or has a question;
- a comment to moderate;
- a new version;
- a failed background job.

Counts and badges update live.

**Change page addresses, with redirects.**
- Agents and MCP clients can change a page's address. The old address keeps working with a
  301 redirect.
- New Tools › Redirects screen: add, edit, delete and import redirects, with hit counts.
- Addresses made from titles with apostrophes now come out clean: "Men's Perfume" becomes
  `mens-perfume`, not `men-39-s-perfume`.

**Text shows as text.** Titles, site names, theme options, page titles, share previews and
structured data no longer show HTML entities such as `&#39;` or `&amp;amp;`.

**Admin improvements**
- **Menus:** hover a menu group to see its screens, like WordPress. On touch screens the first tap
  opens it.
- **Chat:**
  - On phones, a slide-in list of chats and a message box that stays on screen.
  - Attach files from the message box, or paste and drop them, with thumbnails.
  - The Changes button sparkles when approvals are waiting.
  - "Mark all read" covers teammate chats, and deleting a chat also deletes the teammate chats
    it started.
- **Token use:** input, cached and output tokens per model, including teammate chats, so you can
  judge cost.
- **File editors:** a VS Code-style file tree that you can filter, resize and hide (Ctrl+B). On
  phones it opens as a drawer.
- **Theme Options:**
  - saves without reloading;
  - previews at real desktop, tablet and phone widths;
  - shows the preview without the admin toolbar.
- **Menu icons:** plugin menus can use any Lucide icon, and WordPress dashicons are mapped to one.

**Install skills from GitHub.**
- Under AI › Skills, paste an `npx skills add https://github.com/owner/repo --skill name` command,
  `owner/repo`, or a folder link.
- If a repository has several skills, you pick one. You review it before it's installed.
- The skill's reference files are installed with it, and agents open them only when the skill
  points to one.

**Plugin tools and agents.**
- Agents running through Claude Code could be refused a tool from a plugin installed during the
  chat before you were asked. That no longer happens.
- Agents can check their real access (`my_access`), and a new skill explains how plugin AI tools
  are added, named and approved.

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
