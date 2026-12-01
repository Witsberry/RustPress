## What's new in 0.1.10

**Pages with plugins are much faster.** The shop we measured served its home page in 869 ms with 863
database queries. It now takes about 33 ms with about 80 queries, and the HTML is the same. Plugins
don't need to change.
- **Sandboxed JavaScript plugins** keep loaded copies ready (up to 4 each, renewed after 100 calls)
  and load them ahead of time, so a call costs about a fifth of what it did. A copy that already
  has the request's details isn't sent them again.
- **Each call's time limit is wall-clock time, not work done.** Heavy but honest work is no longer
  cut short, and an endless loop still stops.
- **Each object's meta is loaded once per request.** Post lists load their posts' meta, featured
  images and terms together, and term lookups are remembered.
- **Lists of links cost one plugin call, not one per link.** That covers `post_link`, `term_link`
  and friends.
- **PHP, Python and Node plugins call the core over one kept-open connection.** They share the
  request's cache with the page, and the SDKs keep each object's meta for the rest of a call.
  40 meta reads in PHP went from about 40 ms to 6 ms.
- **The first page after a restart is about three times faster.**

**Fixed: a plugin's callbacks could run more than once.** When a plugin added two callbacks to
one hook, each ran twice. Callbacks now run once each, in priority order with other plugins'
callbacks.

**Addresses**
- Plugin content types and taxonomies keep the address base the plugin asked for, such as
  `/product/…` ([#5](https://github.com/Witsberry/RustPress/issues/5)). The owner can change it
  under **Settings › Permalinks**, and old addresses redirect.
- Plugins can move a group of addresses without a call per link, with
  `rp.addLinkRewrite('/old/', '/new/')`. Links are rewritten, the new addresses answer, and the
  old ones redirect.
- `?product=slug` and other plugin query variables open the item.
- On Settings › Permalinks, choosing a structure fills in Custom, so you can adjust it from there.

**Agents and MCP apps**
- **time_request** measures a page or route. It reports the time, the queries and the plugin
  calls, names the busiest plugins, and warns when a page makes many of them.
- **get_plugin_scopes and propose_plugin_scope** show and change where each plugin runs, so you
  can ask an agent whether a plugin is needed on a page.
- **Building plugins:**
  - Agents pick a plugin language the server can run.
  - When another language would be clearly better, they ask you to install it, and offer the
    alternative if you'd rather not.
  - They aim for the fewest plugin calls and queries, and time what they build.
  - `check_project` flags queries in loops, a filter called per link, and plugins without AI tools.
- `site_overview` lists the languages installed on the server.
- The Plugins screen warns about plugins that start a program on every call.
- Chat: one open question at a time, with a bar at the bottom for what's waiting on you. Claude
  Code and Gemini CLI agents search the web with their own tool.

**Plugins**
- **`request().post`:** plugins get a submitted form's fields (or its JSON body) on their own
  pages, routes, admin pages and AJAX calls. Sign-in passwords and the core's own forms are never
  passed to them.
- **Secure random numbers in the sandbox:** `crypto.getRandomValues`, `wp.randomBytes()` and
  `wp.randomToken()` ([#3](https://github.com/Witsberry/RustPress/issues/3)).
- **Theme previews** give plugins the previewed page's path and query variables
  ([#4](https://github.com/Witsberry/RustPress/issues/4)).
- **Python SDK:** calls to the core work again. The SDK's `http()` hid the module it needed.
- **Server-Timing** shows database, plugin and app time. `RP_LOG_PLUGIN_CALLS=1` logs every plugin
  call with its cost.

**Security**
A review of all the speed work found and fixed these:
- Address maps that could send pages into an endless redirect.
- A request's cache that could outlive the request.
- A cached read that could miss a write made at the same moment.
- Work a sandboxed plugin left unfinished that could run during the next visitor's call.
- A plugin whose copies couldn't be kept was reloaded in a loop.
- The Python SDK could repeat a call that had timed out.

0.1.9 brought agent and MCP tools for settings, menus, terms and comments, faster long chats, and
code checks in the file editors. See the
[0.1.9 release](https://github.com/Witsberry/RustPress/releases/tag/v0.1.9).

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
