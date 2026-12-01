## What's new in 0.1.11

**Languages and right-to-left.**
- Settings › General has a **Site Language**, and each user can pick their own admin language in
  their profile.
- **Arabic, Hebrew, Persian, Urdu** and other right-to-left languages flip the admin, sign-in and
  site layout:
  - the admin's own styles and plugins' and themes' stylesheets are mirrored (a plugin's own
    `-rtl.css` is used when it has one);
  - themes get `site.dir`, `is_rtl` and their `rtl.css`;
  - the default theme and the Tailwind starter use direction-neutral CSS.
- **Language packs:** any plugin or theme can ship `languages/<domain>-<locale>.json`.
  - Domain `rustpress` translates the admin.
  - A plugin's or theme's slug translates its own text: `__()` in templates and in the JS, PHP and
    Python SDKs.
  - A pack can be a plugin with no code (`"runtime": "none"`).
- **Agents** can list languages, find the text still to translate (including admin text people saw
  untranslated) and write packs.

**Database transactions for plugins.** `db.transaction([...])` runs several writes on a plugin's
tables as one unit: all are saved or none.
- **Guards:** each update can say how many rows it must change, which gives safe stock and booking
  checks.
- **Linked rows:** `"$0.id"` links rows created together, such as an order and its items.
- **Tested on SQLite, PostgreSQL and MySQL:** eight buyers at once for the last item, and exactly
  one gets it.

**Plugin packages.**
- **Install:** a `.package.zip` installs several plugins together. Each is checked first, and if
  one step fails nothing changes. Active plugins are updated in place: their settings and data
  stay, and they come back on in dependency order.
- **Download:** the Plugins screen can download ticked plugins as one package.
- **Grouping:** related plugins are listed together, add-ons under the plugin they need. A
  `group` name in plugin.json does the same for plugins that don't require each other.

**Agents change installed themes and plugins safely.**
- **They start from a copy of what's installed**, made automatically. Edits you make to the
  installed code come into their copy. Files changed on both sides are flagged until merged
  (`compare_installed`, `take_installed_file`).
- **Settings, credentials, data files and dependencies never reach the agent's copy**, and are
  kept when it's installed.
- **AI › Workspace** lists the agents' projects, with Delete, Start over from installed and Clear
  workspace.

**Plugins can be split into files.** Sandboxed JavaScript plugins can `require('./lib/orders.js')`
and JSON files; only what the entry uses is loaded, so calls cost the same. Agents keep files
small and mapped in `AGENTS.md`, read long files in parts, and Claude Code agents get much larger
tool results (the old 50 KB ceiling is gone).

**Themes**
- **Archive templates** get the term, taxonomy, post type or author as data
  ([#6](https://github.com/Witsberry/RustPress/issues/6)).
- **Plugin data in lists:** plugins add fields to listed posts (`post.data.price`) through
  `rp_post_data`, with one call for the whole list.
- **Templates** can use `|urlencode` and the other standard Jinja filters.

**Faster pages** ([#7](https://github.com/Witsberry/RustPress/issues/7))
- **Theme options:** the posts, pages and images they point at load in one query.
- **Post lists:** their categories, tags and other terms load in one query.
- **Sidebar:** the built-in sidebar is only built when the theme shows it.
- **Result:** on a shop theme, a privacy page went from 21 to 14 queries and a brand archive from
  48 to 33.

**Agents are held to faster, safer data work:**
- no query or plugin call per item;
- bounded loops, and nothing quadratic over growing data;
- transactions for writes that must agree.

**Fixes**
- Chat: a reply no longer shows twice while the chat is open.
- A plugin's filter and action on the same hook no longer run its callbacks twice.

**Security.** Independent reviews of all this work found and fixed:
- agents could read another plugin's credential and data files through workspace copies;
- an install could lose a plugin's settings if a step failed;
- the admin translator could have rewritten text being edited, or fragments returned by plugin
  AJAX calls;
- a plugin's language pack could relabel the admin.

0.1.10 made pages with plugins much faster. See the
[0.1.10 release](https://github.com/Witsberry/RustPress/releases/tag/v0.1.10).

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
