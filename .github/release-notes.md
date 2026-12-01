## What's new in 0.1.9

**Agents and MCP apps can run the site day to day.** New tools read and propose changes to:
- settings: general, writing, reading, discussion and media, plus every plugin settings page
  made with `addSettingsPage`;
- theme options;
- menus and menu locations;
- categories, tags and other taxonomies;
- comment moderation (approve, hold, spam, trash).

Every change is a proposal you approve, checked like the admin screen checks it, and can be
rolled back. The site address, admin email, registration, roles, permalinks and secret-looking
plugin fields stay yours alone.

**Plugins built by agents come with AI tools.** `check_project` flags a plugin with screens,
content types, routes or tables but no AI tool, so the site's agents and MCP apps can use what
it does. A settings page needs no tool: agents use it through `get_settings` and
`propose_settings`.

**Long chats stay fast.**
- A chat opens at its latest turns, scrolled to the bottom, like ChatGPT. "Load earlier messages"
  brings older turns in above, without moving what you're reading.
- Each chat is stored as a folder of small files: a header, the model's messages, and the
  transcript in append-only chunks. Writing a reply or adding a step no longer rewrites the whole
  chat, and opening or refreshing one reads only what it shows. Older chats convert by themselves
  the first time they change.
- The chat list, the AI menu badge and the changes count no longer re-read every chat and change
  on each admin page.
- Large tool results from earlier turns are shortened when sent to the model (the chat keeps
  them in full), on top of the existing compaction of long chats, to save tokens.

**File editors check your code as you type.** PHP, JavaScript, JSON, Python and theme templates
are checked shortly after each change: the error shows in the status bar with its line marked, and
Save waits until it's fixed. The code area now scrolls (long files were cut off), and its
scrollbars match the dark editor.

**The toolbar no longer covers your site.** Signed-in users' toolbar sits above the page. Headers
a theme pins to the top move below it, and themes can use
`top: var(--wp-admin--admin-bar--height, 0px)`.

**Fixes**
- Theme Options: Save could stay on "Saving…" forever and store nothing, when a hidden field
  held an address like `/cart` ([#2](https://github.com/Witsberry/RustPress/issues/2)).
  Addresses like that are accepted now, a save that fails says so, and it gives up after 30
  seconds with a message.
- AI › Changes: approve, reject and roll back update the page in place, without reloading.
  Changes that can't be undone (running a plugin's or an outside service's tool) no longer show
  a Roll back button.
- `rp serve` picks up plugins turned on or off from the command line (`rp plugin activate`)
  within seconds, without a restart.

0.1.8 made `rp update` switch every site and report each one, and fixed several security issues.
See the [0.1.8 release](https://github.com/Witsberry/RustPress/releases/tag/v0.1.8).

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
