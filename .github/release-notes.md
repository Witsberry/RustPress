## What's new in 0.1.40

### Fixes

- Plugin AI tools now see the same object cache as the plugin's web routes when an agent runs on Claude Code, Gemini CLI or Antigravity. Those agents used to get their tools from a separate `rp mcp` process with its own in-memory cache, so a value a webhook stored with `rp.cache.set` looked missing to the plugin's AI tool. Their tools now run inside the site's own process (Linux and macOS). On Windows, and for an outside agent that starts `rp mcp` itself, the in-memory cache is still separate: keep state a tool must read in an option or the plugin's own table, or set up Redis/Valkey/Memcached. (#57)
- Plugin cache: a `ttl` over 30 days keeps the value for 30 days (the most the cache holds), as before; a test now covers it. A ttl with a fraction (`3600.0` from Python, a computed `1.5`) is rounded up instead of becoming 30 days. In JavaScript, `rp.cache.set` returns `true` when the value is stored and `false` when not, and a value the site refuses (over 1 MB, a bad key) writes the reason to the plugin's log instead of failing silently. (#56)

## What's new in 0.1.39

### Fixes

- Theme demos: link theme options (a footer or button link to a page, file or category) now point at the imported page there, not at a page id from the site the demo was saved on; a link to something the demo doesn't include is cleared rather than left pointing elsewhere. Demos saved before need saving again with `save_demo`. (#53)
- Theme demos: importing a demo again after its theme was updated brings in the new version. Pages, posts and menu items the demo made that you haven't changed, and whose demo version changed, are updated in place; a changed image comes in new and the old one is removed once nothing uses it (a featured image, any field, a link, content, the logo). What you changed stays yours, including a password, author or closed comments. (#54)
- Plugins: a drop-in can hand out narrower names inside its takeover to add-ons, with no change to RustPress per plugin: `"hands_out": ["woocommerce_stripe"]` in the plugin that takes over `woocommerce` (PHP header `Hands Out:`) lets an add-on take over `woocommerce_stripe` and own `woocommerce_stripe_settings`, its hooks, fields and REST routes, in any spelling. An add-on hands out from its own slice the same way. A slice nobody handed out (`woocommerce_api`) still can't be taken, and an update that stops handing out a name an active add-on uses waits until that add-on is turned off. (#55)

## What's new in 0.1.38

### Speed

- Pages with many images: each image in a post's content used to cost about three database lookups every time the page was shown (its record, its sizes, the post it belongs to). They're now looked up together, so a page needs the same few lookups whether it shows one image or fifty. (#50)

### Agents

- Skills, prompts and tool descriptions checked against the code: wrong claims fixed (the site logo's fields, block `supports` in the SDKs, per-item hooks that don't exist, `$0.id` counting from 0, the realtime client), one set of browse widths everywhere (390, 1280 and 1920 px), theme options before the templates that use them, and the theme installed before its demos are made.
- Agents ask their security and QA teammates last, after screenshots and demos, so a late file change no longer voids the review the install needs.
- QA Tester agents set up on 0.1.0 to 0.1.11 and never edited now get the current instructions; Plugin Developer agents get the responsive-layout skill.

### Fixes

- Plugins and Themes screens: a new version in the directory now shows under the plugin or theme with Update now (or, when you changed its files, a link to keep your changes). The directory is checked twice a day in the background, so you see it without opening Add New first.
- A plugin or theme uploaded or built on the site that is the same package as a directory listing (same name and author) but wasn't installed from there no longer sits unupdatable: its row, Dashboard › Updates and its directory card say so, name the publisher and key, and the card can replace it with the signed copy (its files are replaced; settings and data stay; updates then come from that publisher). A different package that only shares the folder name, or one signed by another publisher, is never offered.
- `save_demo`: a demo it saved no longer fails `check_project` with media "not in media/": the check now looks for files where `save_demo` puts them (`media/<year>/<month>/`), as the import does. (#52)
- `save_demo`: product variations now come along with the products they belong to when both are listed in `types`. Other types that aren't public are refused with a clear message, so a form plugin's entries never ship in a theme, even when they hang under an exported page. (#51)
- Themes screen: "Report an issue" is a small link at the foot of each theme card, as on the Plugins screen, not a button beside Activate.
- Agent chat: a link followed by a comma, full stop or closing bracket no longer takes that character into the link (it led to a page that doesn't exist).

## What's new in 0.1.37

### New

**Theme demos: make your site look like the theme's screenshot.** A theme can ship sample sites in `demos/<name>/`: a WordPress export (`content.xml`), its images in `media/`, a picture, and `demo.json` naming the front page, posts page, menus, theme options, widgets and a few settings (site title, tagline, posts per page, date and time formats). Appearance › Demos shows them as cards when the active theme or its parent has any (for people who can change theme options and import). Preview import lists what it adds and each setting it would change, with the value now and in the demo. Your own choices stay: a setting is only filled in if you haven't set it, unless you tick the box to replace it. Importing again adds nothing twice and keeps your edits. When you switch demos, you can first remove the previous demo's content: it goes to the trash, and pages you changed (text, categories, fields, comments) and images still in use stay. A demo gets its own menus, so yours are never mixed with it. Each imported demo also has "Remove its content". The import runs in the request, so it works on every host, within limits: 12 demos per theme, and per demo 500 items, 150 media files, 60 MB, and an 8 MB `content.xml`. Shop items and other plugin content come along when the plugin stores them as posts, terms and custom fields; plugins' own tables don't. AI agents save a demo from the site with the new `save_demo` tool (published content only; no authors, comments, passwords or private fields), take its picture, and `check_project` reports demo problems.

**Install required plugins from the theme.** Theme cards that list Requires Plugins, and demo previews, now show the right button for each missing plugin: Install and activate (or Update) from the directory, Activate, or Upload it. Installing needs the right to install plugins.

**Roomy pages by default.** The starter theme, and themes agents build from it, now use the screen width up to 100rem on every device, with side margins that grow with the screen. Only running text keeps a comfortable reading width. Agents check pages at 390, 1280 and 1920 px wide.

**Links follow the site when its address changes.** Moving to a new domain, or from `http://` to `https://`, left images and links saved in posts, builder layouts, menus, widgets and theme settings pointing at the old address. Now, after a move, Settings › General offers to count those links and update them all in one go. From the shell, `rp search-replace OLD NEW [--dry-run]` does the same, and works for any text too. Given two addresses, it also catches the `http://`, `https://` and `//host` forms, and the escaped forms builders and share links store. It only matches whole addresses (`old.com` is never changed inside `old.com.au`), and running it twice never doubles a link. PHP-serialized settings stay readable, and a value it can't read safely is left as it is and listed. It works in small batches, so the site stays responsive, and a post edited while it runs is never put back. The site's own address settings, keys and plugins' own tables aren't touched. Back up the database first.

**Ready-made sections from your theme.** A theme can ship designed sections (a hero, a feature grid, pricing) as `patterns/<name>.html`: a short header with a Title, Keywords, Category and Description, then block markup. The block editor's insert menu lists them under Sections, and search finds them by any of those words. Picking one inserts ordinary blocks you edit like any other, saved through the same filtering as anything typed in. A child theme's sections show with its parent's; a file of the same name replaces the parent's. `check_project` reports sections the editor leaves out and template code in them, and AI agents now put a theme's reusable sections there instead of telling you to paste them. Converting a WordPress block theme writes its patterns as sections; patterns hidden from the inserter, meant for templates, or with PHP that couldn't be translated are left out and listed in `CONVERSION.md`.

### Fixes

- WordPress import: links to the smaller sizes of a large image (one WordPress saved as `-scaled`) now point at the imported copy, and menu items whose target isn't in the file are left out instead of pointing at unrelated content.
- WordPress import: image, cover, file, video and audio blocks now get the imported media's new ID in their own settings too (`{"id":12}`), not only in the image's class, so the editor opens the right image.
- Plugins that list a WooCommerce-style table (`wc_orders`) in plugin.json `"tables"` now make that table themselves on a new site, in the format they declare (#49). Before, their dbDelta or `CREATE TABLE` quietly made a private copy instead, and on a moved shop that empty copy hid the real orders from the plugin. An empty copy made by an earlier version is moved to the real name with its rows, unless the site already has the table, which is then used. Running it again only adds new columns, never changes or drops one. Tables a plugin makes this way count toward its 32 and are removed with its data; a table the site already had never is.

### Security

- WASM plugins: the sandbox engine (Wasmtime) is updated to 51.0.2, which fixes three reported bugs where a plugin's code could crash the server or, with a compiler RustPress doesn't use, corrupt its memory (RUSTSEC-2026-0691, 0692, 0693).

## What's new in 0.1.36

### New

**Light or dark admin, your choice.** Users › Profile › Appearance: Match system (as before), Light or Dark. Each user picks their own; plugin screens built with the admin's tokens follow it.

**Download counts and trends in the directory.** Plugins › Add New › Details shows how often a plugin or theme was downloaded, how many in the last 7 days, and a bar per day for the last 30. The directory reads the counts from GitHub once a day (one request per package) and keeps a month of history in its list, at no cost. The directory build no longer downloads an unchanged release every two hours to check it: GitHub counted each of those as a download, which inflated every count by about 12 a day.

**Report a plugin or theme, and withdrawn packages.** Each directory Details page has "Report it to the directory" (a pre-filled issue you check and submit on GitHub) and "report privately" for malicious code or a security problem. When the directory withdraws a package, sites stop offering, installing and updating it, notify their admins, and show a warning on every admin page until it is removed. A package withdrawn as malicious is also turned off once: the plugin is deactivated, or the default theme replaces a theme in use. You can turn it back on if you trust it.

**Recommended, Popular, Trending and Latest.** Plugins › Add New and Themes › Add New can be ordered by what's recommended (official, then reviewed, most downloaded first), all-time downloads, downloads this week, or the newest release. The order stays when you search.

**Published plugins and themes are easier to find and credit.**
- Commits pushed when you publish carry your GitHub account's address (`<id>+<login>@users.noreply.github.com`), so GitHub shows you as the author and counts them as your contributions. The address is saved when you connect GitHub; accounts connected before get it on the next publish.
- Each publish's commit message and GitHub release notes come from that version's section of `CHANGELOG.md` (`## 1.2.0` and the changes) instead of only the name and version.
- A new repository gets a description that says "RustPress plugin" or "RustPress theme", the topics `rustpress` and `rustpress-plugin` (or `rustpress-theme`), and the package's own page as its website.
- The directory listing's learn-more link is the package's `Plugin URI` / `Theme URI`, else its `Author URI`, else the GitHub repository. The approval screen shows which one is used.
- AI agents write READMEs that say "RustPress plugin" or "RustPress theme" in the title or first sentence, link RustPress to rustpress.witsberry.com for readers who don't know it, and keep a `CHANGELOG.md`. Before the first publish they ask for your author name and homepage, and show the defaults. `check_project` points out a README that doesn't say what it is near the top.
- READMEs written by agents carry download-count and latest-release badges for GitHub. Plugins › Add New › Details leaves badges out (the dashboard shows no outside images).

## What's new in 0.1.35

### Fixes

- File editor: selected code is clearly highlighted (it was a faint grey, so selecting looked broken). On a Mac, Ctrl+X and Ctrl+C cut and copy like ⌘X and ⌘C; with nothing selected, Ctrl+X cuts the whole line, as in VS Code.
- After publishing a plugin or theme, the repository link in the message no longer includes the closing bracket (it led to a 404).

### Updates

- Libraries updated: rand 0.10, resvg 0.51 (SVG drawing: icons, site icons and generated images), md-5 0.11, bcrypt 0.19, ureq 3.6.

## What's new in 0.1.34

### New

**Icons and screenshot galleries in the directory (#42).** A plugin or theme can ship an icon (`icon.svg`, `.png`, `.jpg` or `.webp`). Plugins › Add New, Themes › Add New and the Details page show it instead of the first letter of the name, so packages from the same publisher are easy to tell apart. Up to eight screenshots (`screenshot` and `screenshots/2` … `screenshots/8`) show as a gallery on the Details page: arrows, swipe, arrow keys and thumbnails. Any size works: the directory makes the icon a 256x256 square and screenshots at most 1200x900, all WebP. A README can show the screenshots with `![Settings](screenshots/2.webp)`. AI agents take the extra screenshots, put them in the README, and draw an icon, or use the logo you attach to the chat.

**A code editor for themes and plugins.** Appearance › Theme File Editor and Plugins › Plugin File Editor now work like a small VS Code:
- **Tabs.** A single click opens a file in a preview tab; editing it or double-clicking keeps it open. At most 12 files stay open, and a file with unsaved changes is never closed for you. Each file keeps its cursor and scroll position, and the open tabs come back after a reload. Right-click a tab to close others, close saved files and more; drag tabs to reorder them.
- **Search.** Search in all files (Ctrl+Shift+F) with match case, whole word, regular expressions and a files filter. Find and replace in the open file (Ctrl+F, Ctrl+H). Go to file (Ctrl+P) and go to line (Ctrl+G).
- **Autocomplete, format and checks.** Suggestions come up as you type, including RustPress's PHP functions and template tags. Shift+Alt+F formats JSON and CSS and trims trailing spaces elsewhere; format on save can be turned on. PHP, JavaScript, Python, JSON and theme templates are checked as you type.
- **Saving.** Ctrl+S saves. If the file changed on disk since you opened it, you're asked before it's overwritten. A save that would break the site is undone, and "Undo last save" brings back the version before it.
- **VS Code's shortcuts.** For example: Ctrl+D (next match), Alt+↑/↓ (move line), Ctrl+/ (comment), Alt+click (another cursor). Press F1 for the full list.
- **Phones and tablets.** The editor opens full screen above the keyboard, with a row of coding keys (Tab, brackets, quotes, arrows, undo) and a ⋯ menu for everything that needs a shortcut on a computer.

**Smaller admin downloads.** The admin's scripts and styles ship minified, about a third smaller (the block editor goes from 143 KB to 98 KB).

### Fixes

- A cut-short PHP-serialized value in the database (an option or meta from WordPress that was truncated) no longer crashes the request that reads it; it is read as plain text (#41).

## What's new in 0.1.33

### New

**Plugins and themes from the RustPress directory.** Plugins › Add New and Themes › Add New now open on Browse: search, see what each one may do, read its README and screenshot, and install with one click. Dashboard › Updates lists new versions (`rp plugin install NAME` and `rp theme install NAME` work too). Cards say whether a plugin is Official, Reviewed or Community, and whether it is sandboxed or has full access to the server. To share your own, open Add New › Publish: connect GitHub once, then press Publish for each version. RustPress signs it, puts it in a repository on your GitHub account, makes the release and, the first time, asks for the listing. Everything the package needs goes out, `vendor/` included; hidden files, keys, `.env` files, databases and logs stay private. Each update needs a new version number. GitHub Actions works too, and each new version reaches sites within two hours. Sites check the signed list, the download's checksum and the publisher's key, which they remember, so even a compromised directory couldn't push an update signed by someone else. AI agents look in the directory before building something new and can ask to install or publish; you approve each request after seeing who made it and what it may do, or which files go public. A company can run its own directory (`RP_DIRECTORY_URL`, `RP_DIRECTORY_KEY`; `rp directory build … --assets DIR` adds screenshots and READMEs); `RP_DIRECTORY=off` hides it.

**Change a directory plugin and still get updates.** RustPress keeps the version you installed, so it knows which files you changed. When an update comes, choose "Merge update (keeps your changes)": an AI agent applies the publisher's changes and keeps yours, and you approve the result. "Update and overwrite" replaces your changes. Under Publish › "Changes to others' plugins", send your changes to the publisher as a pull request on their GitHub (you see the full diff first; agents can ask with `propose_contribution`).

**Report an issue.** Installed plugins and themes with a known GitHub repository get a "Report an issue" link that opens a pre-filled issue. AI agents that find a bug in someone else's plugin prepare the same link for you, with secrets, emails and your site address removed; nothing is sent until you submit it.

**Screenshots and READMEs.** Appearance › Themes shows a theme's `screenshot.webp` (or WordPress's `screenshot.png`/`.jpg`). AI agents take a 1200x900 screenshot of what they build and write a README.md for it.

**Offline app, better.** With Settings › General › App on, the home page, published pages and the 10 newest posts work offline from the first visit, not only pages already opened. Add more under "Also keep offline"; plugins can add pages with the `rp_offline_urls` filter. Each visitor's copy holds up to 300 entries, refreshes daily, and starts fresh after an update or a theme or settings change. The offline page lists the pages that are available.

**Wide and full-width plugin blocks (#31).** A plugin block type can declare `"supports": {"align": ["wide", "full"]}`: the editor shows a Width control, and the block gets WordPress's `alignwide` or `alignfull` class. The editor's plain canvas uses the theme's content and wide widths from `theme.json`.

### Security

- Email: lettre updated to 0.11.26 (header and SMTP command injection fixes).

### Fixes

- The SQL parser behind plugin SQL is updated to sqlparser 0.64 (#35).
- An AI change that failed the health check and then couldn't be rolled back now says so, instead of reporting a rollback that didn't happen.
- Reviewing a Rust plugin no longer marks other reviews out of date: rebuilding it (`plugin.wasm`, `Cargo.lock`) doesn't count as an edit.
- Twenty Rust and themes like it no longer fail with an error page (500) when the widget area was emptied in Appearance › Widgets (or came empty from a WordPress import), or when a plugin turns the sidebar on for pages: the theme shows its own sidebar (#40).
- Media on other storage (an S3, R2 or CDN plugin): the site icon's sizes, which RustPress makes itself, are served from the site again instead of the media address, where no plugin had copied them and they returned 404 (#34).

## What's new in 0.1.32

### Security

- A page rendered while a plugin didn't answer (a remote plugin's vendor down or slow, a plugin that crashed) is no longer kept in the page cache. Before, a remote plugin's filter that hides content (a paywall, members-only text) could be skipped for one render and the unfiltered page then served to everyone until the cache expired.
- Images in posts get their sizes (`srcset`) only when the visitor may see the image, as in galleries: an image attached to a private post no longer gives away its files' addresses through another post.
- Remote plugins: a site's install proof now covers the plugin and the vendor address it was made for, so a vendor can't pass a site's install for its own plugin off as one for another vendor's. Vendors check `rp-install-proof.{id}.{plugin}.{plugin_url}` (the install now sends `plugin_url`); the Node.js SDK needs `url` in `rp.serveRemote({url, …})` to accept installs.
- Plugins that hide content (a paywall, members-only text) can declare those filters fail-closed: `"fail_closed": ["the_content"]` in `plugin.json` or `Fail Closed: the_content` in a PHP header. When such a filter fails, times out, or its plugin is on but not running, the text is emptied instead of shown unfiltered.
- Windows: a plugin service's port is checked once it listens, as on Linux: if another account's program took the port first, the plugin doesn't start, so calls (with visitors' data and the plugin's key) never reach that program.

### Fixes

- Convert existing images to WebP, made safer:
  - WordPress images over 2560 px (`photo-scaled.jpg`, sizes named `photo-1024x683.jpg`): links to their sizes now follow too. Before, those links were left pointing at deleted files.
  - A file another attachment also uses (Polylang and WPML media translations share one) is kept.
  - Links written with the media address (Settings › Media › media elsewhere) follow too.
  - Settings that hold a PHP object (a WordPress theme's header image) are left as they are instead of being rewritten as an array.
  - A photo turned upright from its camera orientation stores its real width and height.
- A remote plugin's vendor is skipped for 30 seconds after three slow page answers in a row, not after one: a single cold start no longer takes its filters off every page.
- `add_library` refuses a project that doesn't exist, writes like any file, and says when it puts back an edited copy.
- Plugins with a `url` in `plugin.json`: since 0.1.30 a `url` means a remote plugin on its vendor's server (https, install handshake, signed calls; PROTOCOL.md › Remote plugins). A service on this server that used `url` before now needs `"serve": [...]` instead, so the core starts it.
- Select and radio fields in meta boxes and plugin settings pages accept their options as a `{value: label}` map too (`options: {s: 'Small', m: 'Medium'}`), in the order written, besides `['s', 'm']` and `[{value, label}]` lists (#33). When a plugin registers something in a shape the core can't read, the error now names the field (`meta_boxes[0].fields[0].options`) and is written to the site log.

## What's new in 0.1.31

### New

**Images load at the size they're shown, like Next.js.** Uploads now also get 1536, 2048 and 2560 px versions, so a wide or sharp screen loads one of those instead of the original (often 4000–6000 px and several MB); each size is made from the next bigger one, so big uploads stay quick. Images in posts and pages ask for the width they're really shown at: their width, the size picked in the editor, or at most the theme's content column (`Content Width:` and `Wide Width:` in a theme's `style.css`; full-width blocks the whole screen). Agents building themes now give every template image `srcset`, a `sizes` for its slot, width and height, lazy loading below the fold and high priority for the main image. Older images get the new sizes with `rp media regenerate`.

### Fixes

- PHP plugins on Windows no longer refuse a capability check when their filter reads the user (`user_has_cap` with `$user->user_login`), or time out when any filter calls back into the site and runs the same plugin again. PHP's built-in server answers one request at a time on Windows, so the nested call waited behind the first; each PHP plugin now keeps four copies of its service there and a call goes to an idle one.

## What's new in 0.1.30

### New

**Remote plugins: the code stays with the vendor.** A plugin can now run on its vendor's server, in any language, like a Shopify app: the site gets only a `plugin.json` with the vendor's https address. Premium plugins keep their code private, and the vendor can refuse sites without a licence. Before it turns on, the owner sees whose server it runs on and what it receives. Every call is signed with a secret made for that site, so nobody else can pose as the site. The vendor can call the site back with only the permissions granted. A slow vendor never holds up a page: page calls wait at most 3 seconds, an unreachable vendor is skipped for 30 seconds, and the plugin keeps its routes and blocks through an outage. Turning it off tells the vendor and ends its access. The protocol is plain HTTPS and JSON (sdk/PROTOCOL.md, "Remote plugins"); the Node.js SDK handles it with `rp.serveRemote()`.

**Images as WebP, built in.** Settings › Media › WebP saves uploaded JPEG and PNG images as WebP, sizes included: typically a quarter to a half smaller, same look (quality 82 by default, adjustable). An image whose WebP wouldn't be smaller is kept as it is, and photos are turned upright first. The original is deleted unless the owner keeps it. "Convert existing images" does the whole media library in the background: links in posts, excerpts and page builder data move to the new files, then the old files are deleted. Plugins can convert one image with the new `image_convert` operation (`rp.convertImage(id)`, `content:write`), and storage plugins hear about replaced files through `rp_attachment_files_changed`.

**Storage plugins can run anywhere, sandboxed ones included (#32).** A plugin that copies media to S3, Cloudflare R2 or a CDN can now be written in JavaScript or Rust (WebAssembly), so it also runs on shared hosting. A new `uploads` permission lets it read the uploads folder (read only, nothing outside it). Its `http` calls can send a file straight from disk (`body_upload`, streamed with its length, up to 30 minutes), send and receive binary data as base64, and `hash` takes binary data or an uploaded file for S3 signatures.

**Big uploads don't run out the clock.** Time a JavaScript or WebAssembly plugin spends sending an uploaded file (or hashing one) no longer counts against its time limit, up to 30 minutes per call, so copying a large video to S3 isn't stopped halfway. Everything else still counts.

**Every SDK can do what the core offers.** The Rust SDK gains roles and capabilities, scheduled events, `kses`, revisions, translations, design tokens, signing users in, public files, cache, typed table helpers and crypto (hashes, HMAC, random bytes: WebAssembly has none of its own). JavaScript and Python gain `unscheduleEvent`/`getSchedules`; Python gains public file addresses. Rust plugins answer a whole admin list's filters in one call, like the others. Tests now fail when the core gains an operation or a kind of registration an SDK lacks.

### Fixes

- PHP plugins start on Windows without turning off the folder limit (#26). PHP read only the first folder in the list of folders a plugin may open (`;` starts a comment in PHP settings), so loading the SDK failed with "open_basedir restriction in effect"; `php_options = ["-d", "open_basedir="]` is no longer needed, and should be removed: it lets every PHP plugin read the whole disk.
- PHP plugins that use curl or sockets start on Windows. Windows writes names like `SystemRoot` and `Path` in mixed case, and plugin programs lost them, so PHP stopped with "Unable to start curl module".
- A sign-out link fetched ahead (the browser's Speculation Rules, or Turbo's hover prefetch) no longer signs anyone out: only a real click does.
- The Node.js SDK keeps each request's user, context and caches apart when a service answers several requests at once. Before, a second request arriving while the first waited on the core could make the first act for the wrong user.

- PHP plugins can read every constant WordPress defines while it boots: `WP_CONTENT_DIR`, `WP_PLUGIN_DIR`, `WP_CONTENT_URL`, `WP_LANG_DIR`, `TEMPLATEPATH`, the cookie names, `WP_DEBUG`, `WEEK_IN_SECONDS` and the rest, with the site's real folders and addresses (#26: The Newsletter Plugin stopped on "Undefined constant WP_CONTENT_DIR"). New in the PHP SDK too: `wp_mkdir_p`, `content_url`, `get_template_directory` and the other theme folder functions, `wp_normalize_path`, `path_join`, `get_temp_dir`, `wp_get_environment_type`, `is_multisite`, `wp_doing_cron`.
- When a PHP plugin stops on a WordPress function, constant or class the SDK doesn't have, the error names it and says what to do, instead of PHP's message alone.

### For developers

- **Hotwired Turbo for app-like themes.** The new `add_library` agent tool copies Turbo 8.0.23 (the official build, checked against npm and minified; MIT header kept) into a theme's own assets, so each theme keeps the version it was built and tested with and works wherever it's copied; no CDN. A new `turbo` agent skill covers Drive (page changes without reloads, a player or cart that keeps running), Frames (one region: filters, inline editing, lazy parts) and Streams (form answers and live updates from plugin pages, with 303/422 answers so forms still work without JavaScript). Agents ask the owner before using it; plain sites keep the core's prefetch and CSS view transitions. The comment form now answers 303 after a post.
- Agents can propose the WebP and "fetch pages ahead" settings.
- The PHP SDK is now one file per subject in `sdk/php/rp/` (hooks, posts, users, db, formatting…), loaded in order by `sdk/php/wp-plugin.php`. Plugins still get it the same way; nothing to change.

## What's new in 0.1.29

### Security

- serde_json updated to 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650): deeply nested JSON from a request could overflow the stack while being parsed.

### New

**Site conversions build pages the owner can edit.** Agents rebuilding a Next.js, React, Vue, static or other site now put each page's content into the page as blocks, editable in the block editor, with section designs coming from the theme's CSS. Theme options hold only what is site-wide or repeats across pages. Site-specific images go to the media library; images that are part of a reusable theme's design stay in the theme. Agents also aim for 100 in every PageSpeed Insights category, layout shift and agentic browsing included.

**Pages open at once.** Visitors' browsers now fetch a page when the pointer rests on its link (Speculation Rules, as in WordPress 6.8), so the click feels instant. Only the page's HTML, only for visitors who aren't signed in and have no cookies from the site (their pages come from the page cache), and never admin, sign-in, REST, feed or file addresses, links with a query string, new-tab or `nofollow` links. Settings › Reading turns it to "On click" or off. Visit counters should count in the browser, not per request. Plugins can exclude paths with `wp_speculation_rules_href_exclude_paths`. Themes can add page transitions with CSS view transitions.

**Agents read uploaded code in parts.** `list_import_files` now gives a map of the upload (each file's lines and what it defines), the new `search_import_files` finds lines, and `read_import_file` reads long files in parts. Converting a large site sends far fewer tokens. The map outlines Laravel routes and Blade views (layouts, sections, includes, components) and Vue, Svelte and Astro files too.

**Self-hosted Google Fonts.** The new `add_font` agent tool saves a Google Fonts family into the theme as WOFF2 files and returns the `@font-face` rules and the preload tag. Visitors' browsers never contact Google.

### Fixes

- Agents can read TypeScript, JSX, Vue, Svelte and Astro files in uploaded sites; before, `.tsx` and similar files were taken for binary files, so agents asked for `.txt` copies. They can also be attached in the agent chat now.
- Agents' prompt cache lasts an hour instead of five minutes on Anthropic's API, so a pause (a teammate's review, a build, the owner's answer) no longer sends the whole conversation again at full price.
- The review step before `propose_install` no longer loops: a reviewer's preview rebuilding `assets/build.css` no longer counts as a change to the project (#29).
- PHP plugins start on Windows again (#26). The site folder was handed to PHP as `\\?\C:\…`, a path form PHP can't open, so every call failed with "Failed opening required … wp-plugin.php". Core now spells real paths the ordinary way (`C:\…`) everywhere.
- On Windows, PHP plugin services take a port below the range Windows gives outgoing connections and Hyper-V, WSL and Docker reserve, and a failed start tries two fresh ports instead of one ("Failed to listen on 127.0.0.1:… (reason: ?)").

## What's new in 0.1.28

### Security

- Cron events no longer run as the owner of a scheduled AI task that ran just before them in the same pass. Other plugins' cron hooks and the site's background work could act as that administrator. Each event now runs as nobody.
- Comment meta a plugin registers shows in the REST API only for its own `<slug>_…` keys, unless it has the `content:read` permission, and listing comment types other than `comment` needs a plugin call or a user who can edit posts.

### New

**Plugins can render templates from code, and themes can override them.** Shortcodes, block renders, routes and account sections no longer have to build their markup as HTML strings that themes can only restyle with CSS. A plugin renders its own `templates/<name>` with `rp.renderTemplate(name, context)` (JavaScript), `rp_render_template()` (PHP) or `render_template()` (Python and Rust), as WooCommerce's `wc_get_template_html()`. A theme overrides any plugin template, a whole page or a single part, with `templates/plugins/<plugin-slug>/<file>`; the child theme's copy comes first, then the parent's. This works for includes and extends inside plugin templates too. The template sees only the context it is given, plus `site`, `theme_url`, `theme_uri` and `year`, escaped as page templates; `__()` looks in the plugin's own text domain first. The `rp_plugin_template` filter lets a child plugin (one that requires the plugin) swap in its own template. (#27)

**Reviews and other comment types through the comments REST API.** Plugins such as a shop's product reviews can now create comments with a `type` (`review`) and read them back with `?type=review`. As in WordPress, lists show ordinary comments unless another type is asked for, or `type=any` (other types need a plugin call or a user who can edit posts); PHP's `get_comments()` still returns every type. Only users who may edit the post can set a type other than `comment`, so visitors can't post a review the plugin didn't check. Comment meta registered with `register_meta( 'comment', … )` and `show_in_rest` (JS `registerMeta` with `objectType: 'comment'`) now comes out typed in `meta` and can be written there; a plugin shows only its own keys there unless it may read content. `_fields`, including nested parts such as `meta.rating`, now also works in plugins' own REST calls. (#28)

**The block editor's sidebar stays in view.** On wide screens the settings column sticks below the toolbar while the page scrolls and scrolls on its own, so a block selected far down the page shows its settings without scrolling back up.

### Fixes

- Comments REST lists no longer show comments on post types visitors can't view.
- A job run straight away (no worker, as in the command line) no longer signs out the request that queued it, and no longer sees its cookies, session or form: a second REST call after posting a comment still acts as the same user.

## What's new in 0.1.27

### Security

**Content types' own capabilities work from PHP plugins too.** `register_post_type( 'shop_coupon', array( 'capability_type' => 'shop_coupon' ) )` lost its capability type in the PHP SDK, so authors could create and publish coupons. It's kept now, and WordPress's `capabilities` (such as `'create_posts' => 'do_not_allow'`, which also hides Add New) works in every SDK.

**A plugin's check that a visitor may read a post now refuses unpublished ones.** `current_user_can('read_post', $id)` was true for any signed-in account on a draft, a pending post or a plugin's own status such as a shop's orders, so a plugin that relied on it could show one customer another's order. As in WordPress, such posts are now readable only by their author and people who may edit them. RustPress's own pages didn't rely on this check.

**Plugins can't take over core content types.** A plugin that registered its own `post`, `page` or `category`, or a type another plugin owns, replaced it, and with this release's `capabilities` could have let any signed-in account edit and publish every post. Such a registration is now ignored with a note on the Plugins screen. Editors also can't search a type with its own capabilities, such as a shop's orders, through the REST API anymore.

**A full security review of the whole code base.** Fixed:
- Plugins can't register content types or taxonomies whose names only look like core ones (`CATEGORY`), which on MySQL reached the core categories.
- A plugin's type name stays its own while the plugin is off. A drop-in replacement (`takes_over`) can use its original's names (they stay the original's), and names of a plugin whose folder was removed are free again. Names are compared ignoring case, as MySQL does.
- A type whose REST address would replace a core one, such as `/wp/v2/users`, is still registered but kept out of the REST API, with a note on the Plugins screen.
- Plugin services get a new port and a new call secret each time they start, so a program that grabbed the port after a crash gets nothing it can use. On Linux, a port held by another account's program isn't used. A malformed token no longer stops a JavaScript service. Plugins using the bundled SDKs need no change; a service that checks the `X-WP-RS-Token` header itself must compare it with `WP_RS_CALL_TOKEN` (falling back to `WP_RS_TOKEN`), as PROTOCOL.md says.
- Failed sign-ins count against the account whatever spelling is typed, its email included. An account over its limit gets the usual wrong-password answer, so the limit can't tell which email belongs to which account.
- Imported comments are filtered like imported posts.
- The media list's total no longer counts files visitors can't see, including files on a plugin's non-public content such as form entries.
- Editors no longer read or edit comments on content they can't edit, such as a shop's order notes: in the REST API, the Comments screen, bulk actions and the AI comment tools.
- The terms screen checks the taxonomy's add and delete capabilities.
- Visitors can't search sign-in names.
- Tailwind builds can't read files outside the theme, and the Tailwind program is a pinned version checked against a built-in fingerprint. Brace globs such as `./{parts,templates}/**/*.html` work when every path they name is inside the theme.
- A form can send at most 10,000 fields.
- On Apache (CGI), uploaded SVG, HTML and XML files are served through RustPress with its safety headers, and the uploads folder sends `nosniff` and a no-scripts policy. **Existing CGI sites: run `rp cgi-setup` again** to update `.htaccess`.
- REST id lists (`include`, `exclude`) take at most 1,000 ids, and GET requests ignore a body.
- A comment held for moderation no longer empties the page cache, so a flood of comments can't keep the site uncached.
- Realtime: IPv6 visitors are counted per /64 network, the server takes at most 20,000 connections and one address at most 2,000 channel subscriptions, and the admin key carries only private channels.
- Git push errors never show part of the token.
- The Node.js host file no longer takes a visitor's own `X-Forwarded-Proto` or `X-Forwarded-Host` as the proxy's.

### Fixes

**PHP plugins start on Windows.** Activating a PHP plugin could fail with "opcache.file_cache must be a full path of an accessible directory" when the site folder was given as a relative path (`--root site`) or its path had characters outside Windows' code page. The site folder is now always used as a full path, and when PHP can't use the path for its compiled-code cache, plugins run without that cache instead of failing (#26).

**Steadier on MySQL and PostgreSQL.** MySQL connections that the server closed while idle are replaced instead of failing a request. Both databases use a pool of 32 connections. Sites with uppercase letters in their table prefix are found on PostgreSQL. MySQL tables still in the old 3-byte `utf8` are converted to `utf8mb4`, so emoji save; tables in another character set get a warning. Date archives, term lists, user lists and sticky posts use indexed queries instead of reading everything. "Process this order once" (`add_post_meta( …, true )`) can't run twice when two requests arrive together. A site no longer hangs when a plugin registers something while a page is listing content types.

**WP_Query takes WordPress's arguments as PHP does.** Numbers as strings (`'posts_per_page' => '10'`, `'paged' => '2'`) work, `year`, `monthnum` or `day` of 0 mean "any", `w`, `hour`, `minute` and `second` work, and `meta_key` with `orderby => meta_value` finds only posts that have the key. `untrash_post` only restores posts that are in the trash. Clearing a post's tags through the REST API no longer needs permission to assign them. Searching users and terms on SQLite ignores case in every language (`émile` finds `Émile`), as on MySQL and PostgreSQL.

**Lighter on big files and CGI.** Video seeking and resumed downloads of files over 1 MB read only the part asked for, not the whole file. Under CGI, the page cache writes pages to disk only for addresses made of WordPress's own query arguments (`?p=12`, `?cat=3`), so made-up query strings can't fill the disk.

**Faster admin pages with PHP plugins.** A PHP plugin's `user_has_cap` callback no longer looks the user up on every check, which made admin pages many times slower. The user's details load only if the callback reads them.

**WordPress-style capability and meta code works.** `map_meta_cap` filters now apply, and PHP `user_has_cap` callbacks get WordPress's `$allcaps, $caps, $args, $user` (a callback that returned `$allcaps` used to deny everything). Meta keys can hold several values: `add_post_meta( $id, $key, $value, true )` adds only when the key is empty, so "process this order once" checks work, and `get_post_meta( $id, $key )` returns every value; `$prev_value` and deleting one value work too. The same for user, term and comment meta, and in JavaScript (`rp.addPostMeta`, `rp.getPostMeta(id, key, false)`), Python (`add_post_meta`, `single=False`) and Rust (`add_meta`, `get_meta_all`). Rust plugins can declare endpoints (`reg.endpoint`) and send copies (`send_mail_with_copies`).

**Account tabs and other endpoints work.** `add_rewrite_endpoint( 'orders', EP_ROOT | EP_PAGES )` (JavaScript `rp.addRewriteEndpoint`, Python `add_rewrite_endpoint`) now works on the places it names, posts and the home page included, under every permalink structure. `get_query_var( 'orders', false )` is `''` on `/my-account/orders/` instead of `false`, so a shop can tell its Orders tab is open.

**Pages of hierarchical content types open.** A child item of a content type like docs or courses linked to `/docs/install/` and got a "not found" page. It now links to `/docs/guide/install/`, which opens. An address with extra parts after an item's name (`/product/shoe/anything/`) is now a "not found" page instead of the item. A plugin asking WordPress-style for media without naming a status now finds it.

**More WordPress queries work as written.** WP_Query in plugins now understands `date_query`, `author__in` / `author__not_in`, `post_parent__in`, `post_name__in`, `category__not_in`, `tag__not_in`, `cat` with several or excluded categories, `year` / `monthnum` / `day`, `post_mime_type` and more. `orderby` can be a list (`'menu_order title'`, `array( 'price' => 'ASC', 'title' => 'DESC' )`) or a named meta clause, so a shop sorted by price no longer comes back sorted by date. An `orderby` or `date_query` it can't read is now an error instead of quietly giving a different list.

**Content types choose their menu.** `show_in_menu => false` keeps a type out of the admin menu, a parent such as `'edit.php?post_type=product'` or the plugin's own menu slug lists it there, and `menu_position` places its menu. A plugin's post status with `show_in_admin_status_list => false` gets no view above the admin list.

**Smaller REST and meta fixes.** `/wp/v2/posts?include=…&orderby=include` keeps the order the ids were given. PHP `register_meta( 'user', … )` and `register_term_meta` no longer stop a plugin.

**Taxonomies have their own capabilities.** As in WordPress, `register_taxonomy( 'product_cat', 'product', array( 'capabilities' => array( 'manage_terms' => 'manage_product_terms', 'assign_terms' => 'edit_products' ) ) )` decides who manages a shop's categories and who may put products in them, in the admin and the REST API; a shop manager role no longer needs `manage_categories`. Taxonomies that don't say keep the current rules.

**More dates in queries.** `date_query` also reads `week`, `dayofweek`, `dayofweek_iso` and `dayofyear` (an events calendar's "every Tuesday"), the same on SQLite, MySQL and PostgreSQL, with weeks counted from the site's first day of the week, as WordPress counts them.

**Email copies are sent.** `wp_mail` with `Cc:` or `Bcc:` headers (an order copy for the shop owner) now sends them; JavaScript and Python plugins pass `cc` and `bcc`.

**Content types follow WordPress's visibility settings.** A plugin's content type with `has_archive` set to an address (a shop's `"shop"`) gets its archive there; with `has_archive: false` it gets none, and the address is free for a page. `publicly_queryable: false` (a page builder's templates) means visitors can't open its posts by any address, and they're left out of the sitemap. `exclude_from_search` keeps a type out of the site's search. A type that doesn't say anything keeps its archive, as before.

**Internal taxonomies stay internal.** A taxonomy a plugin registers for its own bookkeeping, such as a shop's product type or visibility (`public`, `publicly_queryable`, `rewrite` or `query_var` off), no longer gets term archives that visitors and search engines can open, and isn't listed in the sitemap. One registered with `show_in_rest` off is no longer listed in `/wp/v2/taxonomies`, has no REST route of its own, and can't be used to filter posts in the REST API, as in WordPress. The plugin itself still reaches them.

## What's new in 0.1.26

### New

**Recreate any site from its files.** Attach a zip of a static HTML site, a Next.js or React app, a Laravel or other PHP app, and the AI agents recognise what it is and rebuild it natively: pages and text become RustPress pages, the layout becomes a theme with the same styles, images go to the media library or the theme, forms and logins become plugins, and old addresses get redirects. Nothing in the zip is run, and hidden files such as `.env` are left out. A zip over 20 MB gets a tip to leave out `node_modules`, `vendor` and build folders.

**Plugins and themes can sign customers out and keep them on the site.** A store's "Sign out" link no longer shows the core's "Do you really want to log out?" screen or ends on the sign-in page. Plugins get a signed link with `rp.logoutUrl()` (JavaScript), `wp_logout_url()` (PHP) or `logout_url()` (Python and Rust), and can sign the visitor out in their own form handler with `rp.logoutUser()` / `wp_logout()` / `logout_user()`. Themes use `{{ wp_logout_url("/my-account/") }}`. After signing out, RustPress goes to `redirect_to` when it's on the same site, as WordPress does.

**PHP plugins can replace WordPress's pluggable functions.** A ported plugin that defines its own `wp_mail()`, `wp_logout()` or another pluggable function no longer fails with "Cannot redeclare": as in WordPress, the plugin's own version is used and RustPress's fills in the rest.

## What's new in 0.1.25

### New

**Plugins can name their menu's first item.** A plugin menu such as "Shop" can label its first item "Orders" instead of repeating "Shop": `submenuTitle` in JavaScript, `submenu_title` in Python, or WordPress's own way, a submenu page with the menu's own slug, in all three.

### Fixes

**The block editor shows pages as the site does.** A theme that chooses a page's layout from what's in it (a full-width landing page instead of the usual article column) got the usual layout in the editor, because the editor's canvas was built without the page's content. Now it's built with it, so the canvas has the same layout, styles and width as the live page. Full-screen sections (`min-height: 100vh`) are as tall as your screen, as on the site, instead of stretching the canvas, and follow the window when it's resized.

**You can see when Theme styles is on.** The toolbar's toggles (Theme styles, the preview widths, List view) now show their on state in the accent colour.

**Code in files named like credentials is flagged.** Files named `config`, `secrets`, `keys`, `tokens` and the like stay private: agents never see them and installs keep the installed copy. When such a file holds code, the agent is now told plainly that this code can't change and that it should move it into a file with another name, and `check_project` reports it, instead of an update silently running the old code. Code for a form about passwords or keys, such as `lost-password.php` or `api-key-field.js`, is no longer mistaken for one; anything named `secret` or `credential` stays private.

**Add-ons reload when what they're built on is updated.** Updating or turning on a plugin now also reloads the active plugins that require it, so an add-on (say a payment method for a shop) doesn't keep running against the shop's old code, and one that was waiting for it starts.

## What's new in 0.1.24

### Security

**Plugins named after WordPress's post hooks get no extra access.** A plugin whose folder was called `save`, `publish`, `post` or `rest` counted as owning hooks like `save_post` and `rest_api_init`, so it saw whole posts without asking for permission. Hooks RustPress fires or guards now belong to no plugin.

**Removing a plugin's data no longer removes users' roles.** "Remove plugin data" picked settings by name, so a plugin whose name matched the database table prefix (plugin `shop`, prefix `shop_`) took the site's roles and every user's role with it. Those are now always kept.

### Fixes

**Hidden taxonomies stay out of the admin menu.** A taxonomy set not to show in the admin (`show_ui` off, as WordPress uses it) still appeared in the sidebar under its post type. It now follows the setting: in the menu, the post list's columns and the post editor's boxes, and its own screen is closed as in WordPress, and like WordPress a taxonomy with no setting follows whether it's public. PHP plugins' `register_taxonomy()` now passes `show_ui` on.

**Image links aren't switched to `/rp-content/` before a migration finishes.** While a WordPress site was being migrated, importing its content rewrote every image address to `/rp-content/uploads/…` even though the files still lived in `wp-content`. Addresses now follow the site's real content folder, so during a migration they keep pointing at `/wp-content/…` until the move actually happens. (Both forms have always been served, so images kept loading; the content itself is no longer changed early. Media moved to other storage is found under either address.)

**Plugins say what was ignored and how to fix it.** When RustPress refuses part of a plugin (a settings field, a hook, a public address), the Plugins screen now lists it under the plugin with the fix, such as "name it shop_blogname, or add the options permission". The AI agents see the same list in their project check and fix the plugin themselves instead of filing a RustPress bug report.

**Drop-in replacements for other plugins.** A plugin built to replace another one (say an Elementor-compatible page builder) can declare `"takes_over": ["elementor"]`. It then works with that plugin's settings, data and hooks without asking for access to every plugin's settings. You see what it takes over when you install it. It only runs while the original plugin is off, and removing it leaves the original's data in place.

**Plugins named `rp-…` can keep their own settings.** A plugin such as `rp-shop` couldn't save settings named after it (`rp_shop_currency`): every `rp_` name was treated as RustPress's own. It now owns `rp_shop_…` settings and hooks like any plugin. Names RustPress itself uses stay off limits, so a plugin called `rp-media` still can't touch `rp_media_url_base`.

## What's new in 0.1.23

### Security

**Plugin sandbox engine updated.** WebAssembly plugins run on wasmtime, updated from 51.0.0 to 51.0.1 for 13 security fixes. Among them: a plugin could crash the server or corrupt its memory through certain component and resource calls, a plugin's run-time limit (fuel) could be stretched far past what was set, and bulk memory copies lacked Spectre protection. Update if your site runs WebAssembly plugins from authors you don't fully trust.

**Plugins can't reach protected settings by spelling them differently.** On MySQL, a plugin allowed to change settings could change protected ones (who may register, the default role, user roles, mail delivery) by writing the name in capitals or with a trailing space, because MySQL treats those as the same name. It could also read another plugin's private post data the same way. Names a plugin sends are now refused unless they are plain, and protected names are recognised in any spelling.

**Static export publishes only what visitors may see.** `rp export` copied every upload and every installed theme into the export folder, so files attached to private or draft posts could end up on a public static host. It now copies only the files the exported pages use, and leaves out password-protected posts and uploaded SVG files (static hosts can't serve them sandboxed the way the live site does).

**Plugin workers stop when the plugin restarts or is turned off.** A plugin program could leave workers running when it exited; they survived turning the plugin off and let it start more processes each time it restarted.

**Smaller fixes.** On MySQL, a custom field named like a protected one with a look-alike character or a trailing space (`＿thumbnail_id`, `_edit_lock `) in the editor's Custom Fields box could change that protected value; such names are now refused, as the REST API already did. Queued AI chat messages keep only real attachments, and a queued or scheduled turn doesn't start once its owner is no longer an administrator. Latest posts, latest comments and tag cloud blocks show at most 100 items, so a preview can't load every post.

### New

**A new block editor.** Posts and pages open in a light, fast block editor that edits WordPress block content in place, styled by your theme. Content made in Gutenberg comes back exactly as it was: blocks you don't touch are saved byte for byte, and changed blocks are saved the way WordPress saves them, so you can move between the two. Nested layouts (groups, columns, covers, quotes, nested lists) are edited on the page instead of in code. The editing area uses your theme's real page around the content (its stylesheets, fonts, colours and the boxes the content sits in), so a post looks while you write the way it looks on the site; the *Theme styles* button switches to a plain page and back. Theme code never runs in the editor.

**Two people on one post.** When someone else has a post open, the editor says who ("Sam is editing this now"), as WordPress does, using the same `_edit_lock` record. Only one of two people opening a post at the same moment gets it, and a post left open in a background tab keeps it, letting go after an hour without typing or clicking. If someone saved after you opened the post (even in the same second), your save still goes through, their version is kept in Revisions, and the editor tells you so you can check nothing of theirs is missing.

<img src="https://raw.githubusercontent.com/Witsberry/RustPress/v0.1.23/docs/screenshots/block-editor.webp" width="800" alt="The block editor editing a post, styled by the site's theme">

- Drag blocks by their handle or in the list view, into columns and groups; drop images from your computer to upload them.
- Type `/` to pick a block, `#`, `-`, `1.` or `>` and a space for headings, lists and quotes, `---` for a separator; Enter and Backspace split and join blocks as in a word processor.
- A "+" between blocks and an inserter with search; recently used blocks first.
- A Block panel for each block: heading level, alignment, width, your theme's colours, font size, padding, links, image alt text, cover overlay, columns, anchor and CSS classes, and the raw attributes.
- Undo and redo, list view, a word count, full screen, the code editor, keyboard shortcuts for everything, and a warning before leaving with unsaved changes.
- Widgets such as Latest Posts, Categories and Navigation, and plugin blocks, show on the canvas as they will on the site.
- 37 KB compressed, no frameworks, and only loaded on the edit screen.

AI agents keep writing block markup; their drafts open in the editor like any other content.

**A better AI chat screen.** The chat fills the window on phones and computers: the title bar and message box stay put and only the messages scroll. The model switcher is a small pill above the message box, header buttons are compact icons on phones, and the chat list no longer covers the chat when the screen opens.

**Write while the agent works.** Messages sent while an agent is busy wait in a queue above the message box and go in order when it finishes. Each one can be sent now (the agent stops and takes it at once; Ctrl+Enter does the same), taken back to edit, or removed. A stopped run, or one that ends with a question for you, holds the queue until you send.

**Static publishing.** Tools › Static publishing pushes the public site, as plain files, to a branch of a Git repository served by GitHub Pages, GitLab Pages, Codeberg Pages, Netlify or Cloudflare Pages. You keep writing in RustPress, even on your own computer; visitors get the static copy. Publish with a button, after every change (a minute later, once per burst), or with `rp publish`. Only changed files are sent, the access token is stored encrypted and never leaves the request header, and the screen lists what a static copy can't do on your site (comments, search, forms). Git doesn't need to be installed. HOSTING.md › Static publishing walks through making the repository and the access token, step by step, for GitHub Pages, Cloudflare Pages, Netlify, GitLab and Codeberg; on GitLab, RustPress adds the `.gitlab-ci.yml` GitLab Pages needs.

<img src="https://raw.githubusercontent.com/Witsberry/RustPress/v0.1.23/docs/screenshots/static-publish.webp" width="800" alt="Tools › Static publishing">

**Blocks in theme templates.** Themes can place a block anywhere in a template, `{{ block("shop/card", title="Hi") }}`, and it renders exactly as it does in a post: core's dynamic blocks (archives, categories, latest posts, navigation, search) and plugin blocks. Attributes are checked against the block's declared types, so a misspelt or wrong value is a clear template error instead of a silent default. `{% call block(...) %}…{% endcall %}` passes inner HTML, and `block_exists("shop/card")` lets a theme use an optional plugin's block only when it's there.

### Improved

- **Moving a whole WordPress site, step by step.** HOSTING.md › Moving from WordPress (the whole site) now walks through it in order: back up and work on a copy, install, copy `wp-content`, find the database details in `wp-config.php`, connect, log in with your WordPress password, migrate, finish and switch the domain. RustPress plugins that replace WordPress ones can be installed first: tell the migration agent to use them and it works on their data instead of rebuilding them. The setup wizard has a *WordPress content folder* field (under *Moving a WordPress site?*), filled in when a `wp-content` folder is in the site folder.

  <img src="https://raw.githubusercontent.com/Witsberry/RustPress/v0.1.23/docs/screenshots/wp-migrate.webp" width="800" alt="Tools › Migrate from WordPress">

- **JavaScript, Python and Rust plugins can use a moved site's tables.** Tables a plugin lists and is allowed to use (WooCommerce's `wc_orders`, for example) now work with `rp.db.select`, `count`, `insert`, `update`, `delete` and transactions, not only with PHP's `$wpdb`. Same rules: never core, private or other sites' tables. ([#20](https://github.com/Witsberry/RustPress/issues/20))
- **Static export for any static host.** `rp export DIR --base https://me.github.io/blog` writes links for the address the site will live at, a custom domain or a subpath, with absolute sitemap and canonical addresses. It now includes the child sitemaps, a feed static hosts serve, `_redirects` from your redirects (plus pages that forward the old addresses on hosts without redirects), `.nojekyll`, `CNAME` for a custom domain, and each post's Markdown copy.
- **Faster plugin database calls.** Each `rp.db.*` call on a plugin's own table no longer re-reads the list of plugin tables: about 1 µs instead of 48 µs before the query runs.
- **Ready-made agents can be added back.** AI › Agents lists the ready-made agents you removed, to add one at a time or all at once.
- **Plugins keep working next to rootless containers.** On servers that also run rootless podman or docker (a database in a container, for example), plugin programs could fail to start with "Cannot fork": the plugin process limit now counts the containers the way the kernel does.
- **Analytics skip the editor.** The block editor's theme canvas, Theme Options and signed-in previews are marked as previews for plugins (`is_preview()` in PHP, `context.query.is.preview`), so view counters and analytics plugins can leave them out.
- **Dark mode everywhere.** Code boxes, badges and notes on the AI, Logs, Realtime and theme options screens no longer stay light in dark mode.

- **Setup wizard on a moved site.** When the database you connect still names another address, the wizard says so and shows the two commands to point it at the one you are using, instead of sending you to sign in on the old site.
- **Show-password button centred.** On the login screen the eye button sat below the middle of the password field; it's centred again, and the field keeps the same width as the others.
## What's new in 0.1.22

### Security

**Moved shop tables stay within the site.** A plugin allowed to use existing tables could also reach the tables of another site sharing the same database under a longer prefix (shared hosting, multisite), including its users. Those are now refused.

**Plugin scripts stay off sensitive screens.** Plugins' admin scripts no longer load on the Plugins, code editor, Users and Profile screens, so a plugin's script can't approve its own update or change someone's role.

**Plugins clean HTML with the core's sanitizer.** The PHP SDK's `wp_kses_post` was a short pattern that let some script tricks through (`<svg/onload=…>`, `javascript:` links); it now uses the core's sanitizer, the one post content goes through, and JavaScript and Python plugins get it too (`rp.kses`, `kses`). Page builders and form plugins use it on HTML typed by users who may not post scripts.

### New

**Plugin post statuses.** Plugins can add statuses for their own types, such as an order's Processing or On hold (`registerPostStatus`, `register_post_status`), including WooCommerce's `wc-` names so moved shops keep their orders. Posts in them are never public; the admin list has a view for each, and the editor keeps the status when you update.

**Columns, bulk actions and filters on content lists.** Plugins can add columns to a content list (price, stock), drop the author, comments or date, offer their own bulk actions (Mark completed) and add filter dropdowns, with WordPress's hooks and column names (PHP plugins can print cells and dropdowns as they do in WordPress, and `manage_edit-<type>_columns` works too). Cells come from one call per page, and everything a plugin draws is cleaned. Clicking a category or tag in a list now filters by it.

**Webhook signatures in sandboxed plugins.** JavaScript plugins can check payment providers' signed webhooks: HMAC with SHA-256 or SHA-512, hashes, and a constant-time compare (`rp.hmac`, `rp.hash`, `rp.safeEqual`).

**Plugin tables for shops.** A number in a plugin's table can be added to in the same statement (`{"qty": {"+": -1}}`), so stock can't be sold twice without a read first. Plugin SQL can group by `DATE()`, `YEAR()`, `MONTH()` and `DAY()` on every database, and transactions are now documented for plugin authors.

**Moved shops keep their order tables.** A plugin can work with SQL on tables the site already has, such as WooCommerce's `wc_orders`, when it lists them and has the new "tables" permission. Core tables, private ones and other plugins' tables stay out of reach.

**Email with HTML and attachments.** Plugins can send HTML email with a plain-text part, and attach their own private files such as invoices. Queued mail now lives in the background job queue instead of one stored list, so a mail server outage with many waiting messages no longer slows the site; waiting messages are stored encrypted, because they can hold password-reset links. Messages queued by an older version move over on their own.

**Customers signed in after checkout.** A plugin with the users permission can sign a visitor in to the customer account it just created (`rp.loginUser`, `wp_set_auth_cookie`). Staff accounts can never be signed in this way.

**Registrations that follow settings.** A plugin that builds taxonomies or post types from its settings (a shop's attributes) can ask the core to load its registrations again after the owner saves them, without being turned off and on.

**Public files for plugins.** Plugins can publish generated stylesheets, self-hosted fonts and images (`rp.files.putPublic`), served as static files with a content hash in the address, so a page builder's per-page CSS is cached for a year and costs no plugin call. Scripts, pages and SVG can't be published this way.

**Page builder layouts.** Plugins can offer templates in the editor's Template list for any content type (a landing page, a full-width layout), and every site gets a Blank canvas template with no header, footer or sidebar for pages drawn entirely by a builder. A header and footer builder can replace the theme's header and footer with one call per page; the bundled themes support it.

**Undo for page builders.** A plugin can keep its own data, such as a builder's layout, with each revision of a page: changing only the layout saves a revision, and restoring one brings the layout back with the text. Builder HTML that starts with `<!-- rp:raw -->` is shown as saved, without added paragraphs or curly quotes, and builders can offer the active theme's colours and fonts in their pickers.

### Fixed

**Plugin numbers past the limit.** On SQLite, adding to a whole number in a plugin table past its 64-bit limit quietly turned it into a decimal; it is now an error, as on MySQL and PostgreSQL. Dates read as text from PostgreSQL no longer follow the server's date format setting. On CGI hosting, queued email is sent by a separate process after the response, so a message can't go out twice.

**Post types hidden from the admin menu.** A plugin's post type with `show_ui: false` (a shop's variations or coupons) was left out of the REST API. Post types now take `show_in_rest` (unset, it stays on for types that are public or in the menu, as before), and a type kept out of the menu can still have its REST routes. A type with `show_in_rest: false` is no longer listed in `/wp/v2/types`.

**Registrations after a read at load.** A sandboxed JavaScript plugin that read a setting while loading and then registered taxonomies, post types, hooks or routes from it could lose them: the core asked what the plugin registered before that work finished. It now finishes first.

**Syntax errors in JavaScript found without Node.** check_project only checked JavaScript syntax when Node was installed, so a block left open (for example its closing brace inside a `//` comment) wasn't reported. Scripts are now parsed by the sandbox's own engine when Node isn't there (nothing is run), and the error comes with its line.

## What's new in 0.1.21

### Security

**Kept answers stay small and fresh.** Kept search results and counts are filed under a short fingerprint of the query, so a request with thousands of ids can't make the server hold its whole text. A post or comment added on its own, or saved in a transaction, marks pages and kept answers stale once more after the database has it, so nothing built from the old rows in between is served.

### New

**Ready-made agents on setup.** The first AI provider you add on a site now brings every ready-made agent with it, so the team is there without adding each one. This happens once per site: agents you delete don't come back, and sites that already have agents get none added.

**Agents set search and sharing.** AI agents and outside MCP clients can now set a page's search title, description, noindex and featured (share) image when they draft or propose a change, and see them in read_content. The site-wide description, default share image and X account are in the settings tool. Changes to published pages still wait for the owner's approval and can be rolled back.

**Agents build for speed.** The agents' skills now say plainly how to keep the site fast: no database writes on visitors' page views (they empty the page cache), only the hooks a plugin needs, core search instead of scanning posts, indexes and limits on plugin tables, one batch instead of a query per item, and scripts only on the pages that use them. The Theme Designer now has the web performance skill too.

### Faster

**Permission checks.** The roles are read once per change instead of on every permission check (on a WordPress database they are a large stored PHP array), and each user's capabilities once per request. Admin screens and the REST API do far less work: the dashboard serves about 3.5 times as many requests.

**Dashboard and listings.** The dashboard's counts are kept until content changes, and its short lists no longer count rows they don't show. Listing totals (page numbers, the REST API's `X-WP-Total`) are kept per query until content changes.

**Admin screens, author pages, not-found pages.** On SQLite the posts list in the admin goes straight to the newest posts instead of sorting all of them (10,000 posts: about 85 ms a page before, under 6 ms now), a page found by its address no longer walks every top-level post, the check for scheduled posts reads only scheduled ones, and an author's post count, the comment counts and comment list totals are kept until content changes. Author pages, the not-found page and the admin's comments and users screens serve 3 to 15 times as many requests. Site Health measures the host (it starts small helper programs) at most every 10 minutes, with a link to check again: it opened in about 2 seconds, now at once.

**Categories and tags.** On SQLite, loading the categories and tags of a list of posts starts from those posts instead of from every tag on the site, and a category or tag page finds its term through the slug index. Links to posts work out only the parts the permalink structure uses (no category or author lookup for `/%postname%/`), the Latest Posts widget no longer counts every post or loads tags it doesn't show, and terms found in a list are remembered for the rest of the request at little cost. Search, single posts, archives and the REST API's post list use 15 to 23% less processor time, and far less on sites with thousands of tags.

**SQLite statements compiled once.** A query whose plan looked at the values given to it (`LIMIT ?`, a search, any query once `rp db optimize` gathered statistics) was compiled again on every use; on a rendered page that was about a fifth of the processor time. Plans no longer depend on those values, so each query is compiled once per connection. Rendered pages and REST lists use 15 to 36% less processor time.

**Sidebars.** A visitor's sidebar (latest posts, comments, categories, archives) is the same on every page, so it is kept until content or settings change (at most a minute). A sidebar that runs plugin code, which could depend on the page or the visitor, is still rendered every time, and signed-in users or visitors with a RustPress cookie (such as a protected post's password) always get theirs fresh.

**Text and JSON.** Curly quotes and dashes are worked out in one pass, and text with none to change is copied as it is. REST API answers are sent compact, as WordPress sends them (no spaces or line breaks), so they are smaller and quicker to write and parse. The REST API's post list uses about 30% less processor time.

**Search.** On SQLite, searches go through a trigram index of post titles, excerpts and content (filled in the background on existing sites in short steps, kept in step automatically; it takes about three times the space of the posts' text, and `rp option set rp_search_index 0` removes it). A search now reads only the posts that can contain its words, with exactly the same results as before. Over HTTP on a 10,000-post site, distinct searches went from about 170 to about 3,400 a second. Search results are no longer kept in the page cache, so a flood of one-off searches can't push the site's pages out of it.

**MySQL comments.** A post's comments (its page, the REST API's `?post=`) go through the post index on MySQL; MySQL picked the approved/date index instead and read about half of all comments on the site for each post. The REST comment list for a post went from about 130 to about 4,300 requests a second on a 10,000-comment site.

**Comments on big MySQL sites.** The recent comments widget and the comments feed read the newest comments first instead of joining and sorting every comment of every post: about 0.9 seconds down to under 1 ms at 200,000 comments.

**Starts.** The database layout is applied once per change instead of on every start, so CGI requests (each one a start) no longer run about 20 index statements, which on PostgreSQL waited for any open write. SQLite, MySQL and PostgreSQL now have the same indexes.

**MySQL connections.** Database connections go back to the pool as they are instead of being reset after every query (a reset was an extra round trip and threw away the connection's prepared statements). Single posts and the dashboard on MySQL serve 25 to 40% more requests. `reset_connection=true` in the database address keeps the old behaviour.

**PostgreSQL statements.** Each connection keeps its queries prepared instead of preparing them again on every call (one round trip less per query). Category pages serve about 55% more requests, single posts with comments about 55% more and uncached posts about 15% more. The admin comments list has an index in date order: the query went from about 9 ms to under 2 ms on 10,000 comments.

**Memory allocator.** Every build now uses mimalloc (before: only the static Linux build), and it takes memory from the system as it's used. Pages are 10 to 35% faster than with the system allocator, and peak memory stays about the same (about 75 MB in `rp bench`; before, the static Linux build reached about 175 MB).

## What's new in 0.1.20 (never released on its own: part of 0.1.21)

### Security

**Agents never see your secrets.** AI agents and connected apps never see your secret keys, passwords or tokens: they see that a value is set, never the value. Don't paste secrets into chat; enter them in the settings screens. Settings and theme options are now hidden when their value looks like a key, not only their name, and "public" or "site" only keeps a key visible when it comes right before it (`publishable_key`, reCAPTCHA's `site_key`). Logs, plugin tool results and `call_route` answers mask far more: `client_secret=`, `refresh_token`, `stripeSecretKey`, `"auth_token":`, Authorization, Cookie and Set-Cookie headers, private key blocks, `define('…_KEY', …)`, passwords in addresses, and Stripe, AWS, Slack, GitHub, GitLab, SendGrid and JWT tokens. Uploaded imports never list or copy settings and credentials files (`wp-config.php`, `.env`, `.sql`, keys). Approving a plugin that may read any setting now shows that on its own line.

**Command-line agents, confined.** Command-line agents no longer receive the database password. Antigravity CLI runs in bubblewrap where the server has it: it sees only system programs and libraries, an empty home and its own chat folder, with the site's folder hidden and its settings, MCP servers and extensions read-only, so nothing can be planted for the next run. When the sandbox can't be built or the CLI doesn't start in it, the chat is refused with the reason on AI › Agents, never run unconfined; only on a server without bubblewrap does it run unconfined, with a warning.

**WordPress data stays data.** In a migration, agents never see the settings of payment, mail, newsletter and backup plugins, credentials in theme options panels, or core and other plugins' settings that a theme's code points at; secret values show as "(set, hidden)". A pipe planted in a theme or plugin folder no longer hangs the inventory. Theme names in the "Rebuild this feature" prompt are quoted as data, and the redirect import plan shows how many redirects go to other sites and which ones. Converting WordPress SEO and redirect data needs the ability to propose installs, not just to read the site.

**Static files never follow links.** A link planted in the uploads or a theme folder can no longer serve files from outside it. Data marked as untrusted for agents can't fake its closing marker in any case or spacing.

### New

**Moving from WordPress, the whole site.** Point RustPress at the WordPress database and `wp-content` folder, then open **Tools › Migrate from WordPress**: it lists the site's name, address, permalinks and menus, the active theme and its Customizer settings, every plugin (active in WordPress, files present, how RustPress covers it, the tables, settings, shortcodes and content types it uses), page builder pages (Elementor with its global colours, fonts and theme-builder templates, Divi, WPBakery, Beaver Builder, Bricks, Oxygen and the builders inside themes such as Avada, Enfold, Flatsome and BeTheme) with the widget types each site really uses, what themes carry inside them (content types, shortcodes, options panels, required plugins, each with a Rebuild button), mu-plugins, drop-ins, multisite subsites and every extra table with its row count. About 75 popular plugins and 23 themes are recognised. **Migrate with AI** hands it all to the migration agent, which recommends rebuilding only what the site uses, keeps every address and reads the old plugin data where it is; nothing is dropped or changed without your approval. New agent tools (also over MCP): `wp_inventory`, `read_field_definitions` (ACF, JetEngine, Meta Box, Pods, Toolset and CPT UI), `read_wp_source` (says when code is encoded or obfuscated instead of showing it), `read_builder_data`, `elementor_kit`, `propose_wp_conversion` (SEO titles, descriptions and noindex from Yoast, Rank Math, All in One SEO, SEOPress and The SEO Framework, and redirects from Redirection, Rank Math, Yoast Premium, Safe Redirect Manager and old slugs, with the plugin data kept) and `finish_migration`. **Finish migration** then moves the site into `rp-content`: it installs the new themes and plugins there, copies (never moves) the uploads in the background, copies a SQLite database safely, switches `content_dir` and restarts; the old folder stays as a backup. It resumes after a restart, works under FastCGI and from `rp cron run`, and lists files it couldn't read instead of stopping. WordPress PHP themes show "Convert or migrate first" instead of Activate, and WordPress themes and plugins carry a badge on the Themes and Plugins screens.

**A calmer admin.** A new look with the same places and words as before: quiet warm neutrals, hairline borders, one accent for actions and the current item, status pills (Draft, Pending, Scheduled), notices with an icon and plain words, and visible focus everywhere. Delete and trash stay red text links, away from the main button. It follows the system's dark mode, works right to left and respects reduced motion. **Your colour:** Users › Profile › Admin Color Scheme: Rust (default), Teal, Ocean, Plum or Graphite; only the accent changes, with readable contrast in light and dark mode. **Phones and tablets:** every admin screen works from 320 px wide with no sideways scrolling: list tables stack into rows, settings put labels above fields, fields use 16 px text so phones don't zoom, and on touch screens buttons and links are 44 px and nothing needs hover. The toolbar logo opens About RustPress, Documentation and Witsberry; the footer links the documentation and shows the version.

**A design system for plugins.** `bundled/sdk/DESIGN.md` lists the admin's `--rp-` tokens (colours, type, spacing, radius, motion) and the WordPress class names to use, with responsive and touch rules. Plugin screens built on them follow each user's scheme and dark mode. `check_project` warns when a plugin's admin styles use raw colours, their own fonts, radii or shadows, outside stylesheets, fixed widths over 320 px or `nowrap` text.

**A hardened systemd service.** HOSTING.md has a second service file with systemd's protections (read-only system, private /tmp, no new privileges, limited address families, no capabilities) that keeps self-update, uploads, the bubblewrap sandboxes and per-plugin cgroup limits working, and says which settings would break them. The database address goes in a root-only `EnvironmentFile`.

**`rp bench`.** A benchmark you can reproduce: it builds a throwaway site (10,000 posts, 50,000 comments) and reports requests per second, p50/p95/p99 latency and peak memory for the cached front page, a rendered post, a deep archive page, search, the REST API and the signed-in Dashboard. `--json` for scripts, `--root` for an existing site (read-only). See HOSTING.md › Benchmarks.

**Tested on every database.** Every change now runs the whole test suite on SQLite, MySQL 8.0, MariaDB 11 and PostgreSQL 16.

**Agents follow a security review of their own.** Builder agents now check their own work against the attack classes of the security audit before proposing an install, also when no Security Reviewer is on the team. Ready-made agents whose skills you never changed get the new list.

### Faster

**Faster pages that skip the page cache** (signed-in users, previews, the REST API). The sidebar's recent comments and the page menu no longer count rows they never show, the recent-comments list reads only the comments it shows instead of every published post, and the REST posts list counts revisions for the whole page in one query instead of loading every revision of every post. Page views look for scheduled posts that are due at most once every 10 seconds per site (shared between processes through the cache), instead of on every view, so a scheduled post can go live up to 10 seconds late; cron still checks every time.

**Cached pages.** The page cache keeps a gzip and a brotli copy of each text page from 1 KB to 2 MB, made the first time a visitor asks for it, so a cached page is no longer compressed again for every visitor. Visitors get the copy their browser asks for, with `Vary: Accept-Encoding`. The copies count toward the 64 MB limit; bigger pages, such as large sitemaps, are kept as they are. On plain CGI responses are gzipped as before. When many visitors ask for the same page while it isn't cached yet, it is rendered once and the others wait for it (up to 4 seconds). Cached pages are now kept apart by http and https, and HTTP/2 requests use the right host.

**Monthly archives.** The archives list in the sidebar and the Archives block is counted once per content change instead of on every page (about 4 ms a page at 10,000 posts on SQLite, more on bigger sites).

**Single posts on SQLite.** A new index on a post's approved comments: loading them no longer walks every comment on the site. At 10,000 posts and 50,000 comments a single post now serves about 990 requests a second instead of 40 (median 8 ms instead of 199 ms). Added on start; nothing to run.

**Search.** On SQLite a search no longer lowercases every post's text before matching (SQLite's LIKE already ignores case), about twice as fast. Each search's answer is kept until content changes, so a repeated search costs one small query: about 930 requests a second at 10,000 posts instead of 106.

### For plugin authors

The page cache key passed to `rp_page_cache_key` is now `scheme://host|/path?query` (it was `host|/path?query`). Append to it; don't parse or rebuild it.

## What's new in 0.1.19

**New license: AGPL-3.0-only with a plugin and theme exception.** RustPress itself, and changed versions of it offered over a network, stay open under the GNU AGPL v3. Plugins and themes that use RustPress's plugin protocol, hooks, REST/MCP, templates and SDKs may use any license, including proprietary (see `LICENSE-EXCEPTION.md`). A commercial license from Witsberry is available for modifying RustPress and offering it as a service without publishing the changes. Earlier releases remain available under GPL-2.0-or-later.

**Security fixes from the second boundary audit.** Theme CSS hidden in `node_modules/` or `target/` could make the Tailwind build run code on the server before anyone approved it; every CSS file is now checked, and the build runs in the bubblewrap sandbox where the server has it. Plugin SQL can no longer read post passwords or commenter emails through subqueries or join tricks, and a plugin without `content:read` can't list drafts by sending an empty status. Deeply nested blocks in a post no longer crash the server. Updating an active plugin from a package can't quietly widen its permissions. The agents' browser only reaches the site where it really runs. Term lists don't show the terms of drafts.

**Security fixes from the third audit (sign-in, shared hosting, updates).** On plain CGI hosting, the limits on wrong passwords were forgotten between requests, so passwords could be guessed without end; they now live in the shared cache, and IPv6 visitors are counted per network. Behind a proxy, failed sign-ins count against the visitor, not the proxy. Password-reset links no longer end up in visitor stats. Creating an application password asks for your password. Updating RustPress needs the `update_core` capability, and release names can't send control codes to your terminal. The database, logs, agent chats and cache are readable only by the site's own account on shared servers. `rp install` takes the password from standard input (`--password -`) or `RP_ADMIN_PASSWORD`, so it doesn't show in the process list.

**Security fixes from the full 50-phase audit.** Plugins: file operations no longer follow symbolic links out of the plugin folder, plugins can't start a new process group to escape the sandbox, can't read other plugins' meta or claim their REST namespace or slug, and hook arguments that carry secrets are hidden from plugins without the permission; output of a plugin's `wp_ajax_*` handler is served in a sandbox so it can't run scripts as the admin. Content: private post types, trashed and scheduled posts, drafts' media and author pages of people with no public posts stay hidden from visitors and the REST API; a post can't be made its own ancestor; galleries and featured images only show images the visitor may see. Comments: at most 5 a minute per network, replies must be on the same post, disallowed words go to trash and moderation words or too many links hold the comment, held comments are shown only to their author, and long threads no longer slow or crash a page. Templates escape HTML by default; form actions and inline styles from content can't smuggle `javascript:` or CSS tricks. Agents and MCP: skill descriptions are checked for hidden characters and shown in the change, agents can't pull content from outside addresses they weren't given, and read-only connections can't build. Theme builds only import Tailwind itself. Plugin SQL can't join its way to secret columns. Logs strip control codes, never contain mail bodies or one-time keys, and are capped per day. Searches, page numbers and shortcodes have limits so one request can't tie up the server. Registration never gives administrator, and imports never make authors administrators. Behind a proxy, forwarded headers are only believed from trusted proxies; redirects to non-ASCII addresses are encoded.

**Hardening options.** `disallow_unfiltered_html = true` in `rp-config.toml` stops everyone, administrators included, from posting raw HTML; `disallow_file_edit` now also takes the file-editing capabilities away, as in WordPress. Releases include a software bill of materials and signed build provenance.

**Read-only (shadow) mode.** `rp serve --read-only` (or `read_only = true`) shows a copy of, or the live, WordPress database without changing it or the uploads: the connection itself is read-only, sign-in, comments and forms are off, and changes get a 503 notice. See HOSTING.md › Read-only (shadow) mode.

**Personal data requests.** Tools › Export Personal Data and Tools › Erase Personal Data work as in WordPress: add a request by email, optionally ask the person to confirm by a link that works for 24 hours, then download their data as a .zip or erase it (comments made anonymous, profile details removed, the account kept; an administrator's data is never erased). Unlike WordPress, the export is never stored as a public file. Plugins add their own data with `wp_privacy_personal_data_exporters` and `wp_privacy_personal_data_erasers` (permissions `users` and `content:read`).

**Security fix: plugin checks fail closed.** When a security plugin's check errored or timed out (a second factor on sign-in, a capability filter, a REST gate, a sign-up captcha, an upload scanner), the check was skipped and the request went through. Now it is refused.

**Plugins that keep failing.** Background jobs that keep failing rest longer each time (1, 5, 30, then 60 minutes), and the Plugins screen shows which hook and the last error. A plugin that fails to start 3 times within 10 minutes is turned off, with the reason on the Plugins screen; turn it on again once fixed. Visitors can't cause this: hook errors never count, and security plugins are never turned off this way.

**Signed plugins.** `rp plugin keygen` and `rp plugin sign` add an optional signature to a plugin. Installs say "Signed by key …" or "Unsigned". Once a plugin is installed signed, updates must be signed by the same key; unsigned plugins work as before. See PROTOCOL.md.

**Found by fuzz tests.** A post written to slow down the block parser (an unclosed block comment before every block) took seconds to read, longer the bigger it was; it now takes milliseconds. A self-closing block at the nesting limit no longer goes one level past it.

**Android (Termux).** `install.sh` detects Termux and installs into `$PREFIX/bin`. See HOSTING.md.

**CLI.** `rp user create LOGIN EMAIL -` and `rp user password LOGIN -` read the password from standard input (or `env` for `RP_USER_PASSWORD`). Exports and backups are written readable only by the owner.

## What's new in 0.1.18

**Security fix: plugins and sensitive hooks.** A plugin that declared few or no permissions could still listen on hooks that decide capabilities, carry password-reset links or outgoing mail, or read and change any setting, and so take over the site. These hooks now need the matching permission (`full` for capabilities, reset links and mail; the setting's own rules for option filters), and realtime authorization reaches only a plugin's own channels.

**Security fixes from a boundary audit.** Agents: test calls can't reach core or other plugins' routes through `?rest_route=` or look-alike names; images agents make stay out of the public media list until a published post uses them. MCP: read-only and draft connections no longer run outside services' tools; a server that changes a tool's inputs gets it back as "ask". Approvals: a change is refused if what it edits changed since it was proposed; publishing shows the content; invisible and direction-changing characters are marked in diffs and flagged by checks; approving needs the capability for that change; visitors can no longer trigger an automatic rollback.

**Android (Termux).** A new `android-arm64` download runs on phones and tablets in Termux. The Linux ARM build stopped there with `unexpected e_type: 2`.

**Security fix: update soon.** The password form of protected posts could be misused to
create signatures the site trusts elsewhere. Signatures are now separated by purpose. Visitors
re-enter post passwords once.

**Faster APIs.** API clients signed in with an application password were held back by a
deliberately slow password check on every request: 75 → 4,800 requests a second. SQLite
queries are parsed once per connection instead of every time, and no longer share one global
lock: REST reads about 40% faster under load.

**Backends for mobile apps, no middleware server.** Apps sign in at `/rp-json/rp/v1/token` and
call the REST API, including plugin routes, with `Authorization: Bearer`. Short-lived access
tokens, rotating refresh tokens with reuse detection, the login form's guessing limits; a
password change signs every app out, and each user sees and ends their app sessions under
Profile › Signed-in apps.

**Security audits by agents.** Ask an agent (the Security Reviewer preset) to audit any plugin or theme: one you built, one installed (active or not), or a zip you uploaded. It reads the code without running it, checks only the kinds of attack the code could have (access control, injection, SSRF, uploads, backdoors and malware, and more), proves what it finds, and answers with a verdict: safe to use, use after fixes, or don't use. Then you choose: keep the report, or let it fix a copy for your approval.

**Security fix for CGI hosting.** Under plain CGI, a request header could set the proxy used by agent command-line tools (httpoxy). It is no longer passed on.

**Rate limits for plugins.** `rp.rateLimit(key, max, window)` (`rp_rate_limit`, `rate_limit`)
counts atomically on every cache backend, Redis, Valkey and Memcached included, so OTP, checkout
and other costly routes can answer 429.

**Agents build and test APIs.** New api-builder skill (sign-in, ownership checks, validation,
errors, paging, limits), and a `call_route` tool that calls a route as a visitor, a role or the
admin and shows status, body, time and queries.

**Agents use the built-in realtime server.** Asked for live updates, an agent offered polling or
an outside service: nothing told it the site has its own. New `realtime_status` tool says whether
it works on this host (yes on the Node.js launcher, no under CGI), which apps exist and how to use
it, and the site now serves its own browser client at `/rp-ws/client.js` (`RPRealtime(key)
.subscribe(channel, cb)`, reconnects by itself), so pages need no outside script.

**Long Claude chats no longer fail with "Invalid `signature` in `thinking` block".** Claude ties
its thinking to the exact conversation before it, and older turns here get trimmed to save
tokens. On Anthropic's API such blocks are now dropped instead of refusing the request.

## What's new in 0.1.17

**Agents pause when they stop making progress, not after a fixed 30 steps.** Only steps that
change nothing (reading, searching, checking) count toward the limit, so a long build that keeps
writing goes on, and one going round in circles still pauses. It pauses after 30 such steps in a
row, and after 120 steps in all for one message. A pause shows a **Keep going** button. The
per-agent "Max steps" setting is gone.

**Switching a chat from DeepSeek to Claude works.** DeepSeek's Claude-style API signs its own
thinking blocks, and Claude refused them ("Invalid `signature` in `thinking` block") once the
chat moved over. A reply's raw blocks now go back only to the service that wrote them.

**Moving a file lists what still points at the old place.** After `move_file`, the agent gets
every `require`/`import`/include path and manifest entry that named the old location, and
the moved file's own relative paths that no longer reach their targets, each with the
corrected path, so it fixes them in the same step.

## What's new in 0.1.16

**A chat can't get stuck on "tool_use ids were found without tool_result blocks".** When a run
was cut off between a tool call and its result (the server restarted, or a tool crashed), every
later message in that chat was refused by the provider. Such calls are now answered as
interrupted before each request, and a tool that crashes returns an error instead of ending the
run.

## What's new in 0.1.15

**Images and files load faster on repeat visits.** Uploads and theme files are served with
ETag and Last-Modified, so browsers and CDNs check back with a tiny 304 instead of downloading
again. Uploads are cached for a week, other files for an hour. Byte ranges are supported, so
videos seek and big downloads resume.

**Agents**
- **Stop works at once.** Pressing Stop ends a run even while the model is still answering (it
  used to wait for the reply, which could take minutes).
- **The chat says what a run is doing** before the model answers (choosing the model, loading
  tools, reading the conversation), instead of a bare "Starting…".
- **Files can't be lost in a reorganization.** New `move_file` moves or renames a file with its
  exact content, and deleted files are kept so `restore_file` can bring them back.

**Updates and plugins**
- **Updating from the admin no longer hangs.** An open admin tab kept the old version waiting
  for up to 30 seconds while new requests queued, so the page looked stuck until a reload.
  Live connections now close at once and reconnect to the new version.
- **A plugin that can't start says why.** "Permission denied" now names the cause: the plugin's
  folder, the program file, the host's rules, or the plugin sandbox.
- Dependencies updated: wasmtime 51, tower-http 0.7, tokio-postgres-rustls 0.14.

**Signing in, tightened**
- **Another site can't sign you in.** The login form refuses posts from other sites, which
  blocks login CSRF (being signed into an attacker's account without noticing).
- **Accounts can't be probed.** Login and lost-password give the same answer and take the same
  time whether or not an account exists.
- **Changing your own email or password asks for your current password.** A borrowed browser
  or a stolen session can't take the account over. Administrators editing other users aren't
  asked.
- **Application passwords need https,** as in WordPress. On this computer (localhost, `.localhost`,
  `.test`) they still work over http.

## What's new in 0.1.14

**Plugin programs work where local connections are refused** (Hostinger's Node.js hosting refuses
local TCP even inside one program).
- **PHP plugins are fast there:** a kept-running PHP worker forks a fresh copy for each call
  (nothing carries over between calls) and talks to RustPress over its pipes, host calls
  included. About 10 ms a call instead of starting PHP each time. Without `pcntl`, PHP runs per
  call, still over pipes.
- **Node.js service plugins run there:** services written with the SDK answer over their pipes,
  many calls at once.
- **Claude Code and Antigravity CLI are found** when the host sets HOME to the site's folder: the
  account's own home is searched too, and the CLI runs with it so it finds its sign-in.
- **Uploading the same plugin or theme twice** (a double click, or a retried slow request)
  counts as installed instead of "already exists".
- **Site Health › This host** shows the site's own cron address to add in the hosting panel.

**Antigravity CLI replaces Gemini CLI.** Google moved Gemini CLI to paid API keys; its successor
`agy` now works as an AI provider without an API key (AI › Agents finds it when it is installed
and signed in). It runs over its Agent Client Protocol with every tool asking first: RustPress
allows its own tools only and refuses the shell and files outside a private empty folder. Models:
`gemini-4-hydrogen-low`, `-medium`, `-high`, `-xhigh`, with auto mode picking among them.
Existing Gemini CLI providers keep working.

**AI › Agents shows both ways to connect a model** side by side: a command-line agent signed in
on the server (no API key; each one says Found, Added or Not found, with how to install it) or an
API key. Command-line agents are also found where npm puts them on Node.js hosts (nvm, cPanel's
`~/nodevenv`, Volta, Bun, pnpm, `~/.npm-global`), and start even when the server's PATH is bare.

**Security, checked and written down.** [SECURITY.md](https://github.com/Witsberry/RustPress/blob/main/SECURITY.md)
lists each protection with the code and test behind it, and where protection ends. An audit of
sign-in, uploads, plugins and AI agents led to fixes: zip bombs, a deeply nested import that
could crash the server, guessing that could lock the owner out, REST checks for custom post
types' own capabilities, a plugin reading a similarly named plugin's settings, sandboxed
uploaded documents, and more. Tests, property tests and `cargo audit` now run on every push;
its first run led to updated zip, XML and SQLite libraries (RustSec advisories, none reachable
the way RustPress used them, updated anyway).

**Cache servers found for you.** Settings › Speed lists the Redis, Valkey and Memcached servers
on this machine (their usual sockets, in the system or your home folder, and local ports) with
their version, or says when one is installed but not running; "Use this" fills in the address.
Cache servers can now be reached over a Unix socket (`redis+unix:///path/redis.sock`,
`memcached+unix:///path`): faster, and they work where local TCP is refused.

**Faster local databases.** PostgreSQL on the same machine is reached through its Unix socket
(falling back to TCP when its sign-in rules differ); MySQL and MariaDB already were.

To update: Dashboard › Updates. Node.js apps on 0.1.12 or older: upload the 0.1.14 Node.js zip once.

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
