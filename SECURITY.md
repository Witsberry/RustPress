# Security

This file explains how RustPress protects a site and what each protection rests on. Every claim
points to the code that enforces it and, where there is one, the test that checks it. It also
says plainly where protection ends. If a claim below is wrong, that is a bug: please report it.

## Reporting a vulnerability

Use GitHub's private reporting: **Security › Report a vulnerability** on
[Witsberry/RustPress](https://github.com/Witsberry/RustPress/security/advisories/new). Please
don't open a public issue. Include the version (`rp version`), the setup (VPS, Docker, FastCGI,
Node.js host) and the steps. We confirm within 3 working days and publish an advisory with the fix.

## How this is checked

- **Tests on every push** (`.github/workflows/ci.yml`): the whole suite, including the security
  tests named below.
- **Property tests** (`src/proptests.rs`): instead of a few hand-picked examples, thousands of
  random and hostile inputs per run. Each test states a rule that must hold for all of them:
  sanitized HTML never keeps scripts or event handlers, escaped text never holds markup, archive
  paths never leave their folder, private addresses are always refused, stored PHP values never
  crash the reader. CI runs 2,000 cases per rule. This is property testing inside `cargo test`,
  not coverage-guided fuzzing.
- **Dependency advisories**: `cargo audit` against the RustSec database on every push and weekly;
  Dependabot opens update pull requests.
- **Boundary audits**: each boundary below was reviewed by reading the code paths end to end and
  trying the attacks listed. Findings were fixed with a test where one could be written (see the
  git log for "Security:" commits).
- **Not yet done**: an independent penetration test, coverage-guided fuzzing, reproducible builds.

## Boundaries

### Signing in and sessions

| Protection | Where |
|---|---|
| Session cookie: HttpOnly, SameSite=Lax, Secure on https; random 43-character token, only its SHA-256 stored; MAC checked in constant time | `src/auth.rs` |
| New session on every sign-in; signing out deletes it; a password change ends every other session | `src/login.rs`, `src/users.rs` (`set_password`) |
| Password reset keys: ~119 bits, stored bcrypt-hashed, 24 hours, single use; reset requests rate limited | `src/login.rs` |
| Guessing: limits per address, per account from one address, and per account overall. An address that signed in before isn't held back by the account-wide limit, so guessing can't lock the owner out | `src/throttle.rs`, tests `blocks_after_repeated_failures`, `guessing_from_many_addresses_cant_lock_the_owner_out` |
| Client address: `X-Forwarded-For` only from trusted proxies (loopback by default), rightmost hop | `src/server.rs`, `src/config.rs` |
| Every admin form and action checks a nonce tied to the user and session; plugin admin calls pass an Origin/Fetch-metadata check | `src/admin/`, `src/csrf.rs` |
| Signing out needs a nonce (a confirmation page otherwise); afterwards it goes only to an address on this site (`redirect_to`, the `logout_redirect` filter). Plugins sign a visitor out only with the `users` permission, and only that request's visitor | `src/login.rs` (`logout`), `src/visitor.rs` (`logout_op`) |
| The login form refuses posts from other sites (Fetch metadata, then Origin, then Referer), so no login CSRF | `src/login.rs` (`same_site`), test `login_form_refuses_other_sites` |
| Login and lost-password answer the same, in the same time, whether or not an account exists | `src/users.rs` (`authenticate`), `src/login.rs` (`send_reset`) |
| Changing your own email or password needs the current password, on the profile screen and over REST | `src/admin/screens.rs` (`profile`), `src/rest/people.rs` (`update_user`) |
| Application passwords only over https, or on this computer (localhost, `.localhost`, `.test`) | `src/rest/mod.rs` (`secure_enough`), test `app_passwords_only_local_without_https` |
| App sign-in (`/rp-json/rp/v1/token`): same guessing limits as the login form; https only. Access tokens HMAC-signed, 1 hour, checked against a live session; refresh tokens 60 days, only their SHA-256 stored, replaced on every use, and a reused one ends the session (60-second grace for retries). A password change signs out every app; users see and end app sessions on their profile. Plugins can't use these routes | `src/apptokens.rs`, test `token_parts` |

### Who may do what

| Protection | Where |
|---|---|
| WordPress roles and capabilities with per-object checks (own vs others' posts, status) | `src/users.rs` (`map_meta_cap`) |
| REST checks the post type's own capabilities (`edit_products` for a `product` type), per object | `src/rest/content.rs` |
| Role changes need `promote_users`; nobody changes their own role; the role must exist | `src/rest/people.rs`, `src/admin/screens.rs` |
| Sticky needs `edit_others_*`; attaching an upload to a post needs the right to edit that post | `src/rest/content.rs`, `src/admin/editor.rs`, `src/admin/ajax.rs` |
| REST over cookies needs a nonce; application passwords work for the REST API only | `src/rest/mod.rs` |

### Files that come in

| Protection | Where |
|---|---|
| Zip paths: only plain components (no `..`, absolute or drive paths); links stored as plain files; unpacked into a fresh folder and moved into place | `src/archive.rs` (`clean_path`), `src/plugins/installer.rs`, property test `archive_paths_stay_inside` |
| Zip bombs: the bytes actually read count, not the sizes an archive claims; at most 20,000 files | `src/archive.rs`, `src/plugins/installer.rs`, `src/ai/workspace.rs`, test `real_size_counts_not_the_claimed_one` |
| Uploads: extension allow-list; php, html and js never, even if a plugin allows them or uploads with its own token; SVG only for users allowed any file type | `src/media.rs` (`never_type`), test `plugin_claims_stay_within_its_own_names` |
| Uploaded files are served with `nosniff` and a CSP without scripts; documents (html, svg, xml) also `sandbox` and no forms | `src/media.rs` |
| Images: size checked from the header and decoder limits (no decompression bombs); at most two large images decoded at once; WebP conversion and file deletion only inside the uploads folder (relative paths, no `..`: old absolute paths are refused) | `src/media.rs`, `src/webp.rs`, `src/ai/attachments.rs` |
| WordPress import: no DTDs or entity expansion (no XXE, no billion laughs); nesting limited to 64 levels | `src/importer.rs` |
| Theme demos: data from the theme, never code. Media only plain files by uploads path (no links, SVG or code); only five reading settings (title, tagline, posts per page, date and time formats); content and widgets filtered as in a WordPress import (raw HTML only for people allowed it); needs `edit_theme_options` and `import`; size and count limits. Installing a plugin a theme or demo needs: `install_plugins` (or `install_themes`) checked where every Install button posts | `src/demos.rs`, `src/importer.rs`, `src/admin/directory_screen.rs`, tests `folders_are_checked`, `plugin_install_buttons_need_install_plugins` |
| Static files: decoded once, then `..`, null bytes and hidden folders refused; opened folder by folder from the content root without following links, so a link planted in uploads or a theme serves nothing outside it; config, database and code files never served | `src/media.rs` |

### Requests RustPress makes for others (SSRF)

Addresses that someone else chose (imports, `fetch_url`, plugin `http` calls, webhooks) go
through `util::public_http`. The address is checked inside the resolver, so the address checked
is the one connected to, for every redirect too: DNS rebinding can't slip through. Refused:
loopback, private, link-local (cloud metadata), CGNAT, benchmarking, reserved, multicast,
IPv4-mapped, IPv4-compatible, NAT64 and 6to4 forms of those, unique-local and link-local IPv6.
Property test `private_addresses_refused`.

Static publishing (Tools › Static publishing) sends a Git access token, so its repository
address must be `https://` with a host name (no IP, `localhost`, user or token in the address),
it goes through the same resolver, and redirects aren't followed (a 3xx can't hand the token to
another host). The token is stored encrypted, travels only in the `Authorization` header, and is
kept out of the log, error text and the working folder (`rp-content/static-publish/`, never
served). Only what a signed-out visitor sees is published, and only the files those pages use.

### Updates

The Ed25519 public key is built into the program (`src/update.rs`). The checksum list must pass
its signature before anything is downloaded; the download must match its SHA-256; the file name
must carry the release's version (an old signed build can't pose as a new one); older versions
are refused; the new program must start and report the right version before it replaces the
running one.

### Plugin and theme directory

`src/directory.rs`, `src/directory_publish.rs`.

- **The list** (`index.json`) must be signed by the directory's Ed25519 key, built into the
  program (`RP_DIRECTORY_KEY` for a company's own directory). An unsigned or wrongly signed list
  is ignored. A list older than one already seen is refused, so an old signed list can't hide
  updates or bring back removed versions. The cached copy is checked again on every read.
- **Each download** must match the SHA-256 in the list, hold one folder named after its slug and
  be signed by the publisher key in the list. Downloads from the public directory go through the
  SSRF resolver above and must be `https://`.
- **The publisher key is pinned on install:** an update must be signed by the same key, so even a
  compromised directory can't push someone else's code to a site. Uploading a theme by hand or
  deleting it forgets its pin.
- **Size limits:** an oversized entry is dropped, the list is capped at 16 MB, a package at 200 MB,
  a screenshot at 1 MB (WebP only), a README at 64 KB. Names and descriptions are one line, so
  they can't fake another entry or label.
- **Withdrawn packages:** the signed list can mark a package withdrawn (malicious, security,
  policy, abandoned). Sites stop offering, installing, updating and merging it (a merge already
  under way is dropped), warn their admins until it is removed, and turn a malicious one off once
  (plugin deactivated without running its code again, or the default theme for a theme in use);
  turning it back on is the admin's choice. Older sites, which don't know the mark, can't install
  it either: a withdrawn listing needs a newer RustPress. Sites on any hosting act on it, CGI and
  the PHP bridge included. Only the directory key can mark one, so
  at worst a stolen directory key can switch plugins off, never put code on a site. Reports go to
  the directory repository: an issue, or GitHub's private reporting for malicious code.
- **Screenshots and READMEs** must match the SHA-256 in the signed list. READMEs are shown as
  escaped Markdown (only `https://` links), never as HTML.
- **Publishing** sends what the package needs to run, `vendor/` included. Left on the site and
  listed for the owner: hidden files and folders, `node_modules/`, `target/`, keys and secrets
  (`.env*`, `rp-config.toml`, `.rp-setup-key`, `rp-signing-key*`, `*.pem`, `*.pk8`, `*.key`,
  `*.p12`, `*.pfx`, `*.keystore`, `id_rsa`, `id_ed25519`), databases, dumps, logs, backups,
  `wp-config*`, and non-code files named `*secret*` or `*credential*`. An approved publish is refused if the files changed since, and a version already
  published with other files is refused. A GitHub repository the site didn't create gets only the
  release, never a new file tree. Packages that ship with RustPress can't be published. The GitHub
  token is stored encrypted, sent only to GitHub (the release upload host is checked) and never
  logged. The publisher key and directory settings (`rp_directory*`) are secret to plugins.
- **Sending changes back** (a pull request to the publisher) sends only the changed files that
  publishing would send; the owner approves the exact diff, and a different diff at send time is
  refused.
- **Agents** only propose: installs show the publisher, access and permissions, publishes show
  the exact file list, and an install is refused if the listing changed since it was proposed.
  Issue links they prepare mask secrets, emails, the site address and server paths, and send
  nothing: the owner reviews and submits them on GitHub.

### Plugins

How far a plugin is contained depends on its runtime. **Only WebAssembly is a sandbox in the
strict sense; treat PHP, Python, Node.js and command plugins as trusted code that RustPress
contains where the system allows.**

| Runtime | Contained by | Not contained |
|---|---|---|
| WebAssembly (Rust, JS) | No files, network or environment (WASI stubs only); 64 MB memory; a time limit per call; every host call checks the plugin's declared permissions (`src/plugins/wasm.rs`, `src/plugins/mod.rs`) | A plugin that declares no permissions may use every host call; time spent sending or hashing an uploaded file isn't counted (up to 30 minutes per call) |
| PHP, Python, Node.js, command | Linux 5.13+: Landlock (reads system folders, its own folder and uploads; writes only its temp and data folders; no config, other plugins or home), seccomp (no UDP, raw or unix sockets, ptrace, namespaces, mounts, io_uring, `truncate` by path, signals to the server, `setsid`/`setpgid`); cleared environment; timeouts that kill the whole process group. Without Landlock and seccomp, plugin programs don't start unless the owner allows it (`src/plugins/sandbox.rs`, test `contains_files_and_sockets`) | Same user as the server, no namespaces. Outgoing TCP limited only on Linux 6.7+ (Landlock ABI 4), and then by port only: the server's port on any host. Hard memory and CPU limits only with delegated cgroups. PHP's `disable_functions` and `open_basedir` are not a security boundary |
| HTTP services | Bound to 127.0.0.1; SDK services check a per-plugin token | Any local user can connect; a custom service that skips the SDK accepts anyone |
| Remote (vendor's server, `url`) | Nothing runs here. Turned on only after the owner sees the vendor and what it receives; https only, no redirects; every call signed with a secret made for this site (HMAC, timestamp, nonce); its host token works only for its install and permissions, and ends when it's turned off; page calls wait at most 3 s (`src/plugins/remote.rs`) | Everything the plugin's hooks receive (content, visitor details, form fields) goes to the vendor |

Across runtimes: plugins never reach users, user meta, options or password hashes through SQL
(`src/wpdb.rs` allows only listed statements on plugin tables, values bound as parameters);
secret options (AI keys, mail, CDN, static publishing) are refused even with full permissions; a plugin's own
options, post meta, hooks and cron events are those named after its slug (declaring a key with
`register_meta` or a meta box doesn't make it its own), and a plugin whose slug extends an
installed one's (`stripe-secret` beside `stripe`) can't be installed or turned on, except an
add-on that comes in one package with the plugin it extends and requires it (test
`a_longer_slug_owns_its_names`). Hooks that hand over every option change or whole posts need
`options` or `content:read`; secret options are never sent and post passwords only to plugins
with full access (test `sensitive_hooks_need_permissions`). A plugin's private files are opened
one folder at a time without following links, so its programs can't swap in a link to reach the
site's files (Unix; test `links_in_plugin_files_are_refused`). REST namespaces and public
addresses: not in another plugin's namespace, and never a catch-all of the whole site. An update
to an active plugin can't add permissions, add hosts to `network` or leave the WebAssembly
sandbox without being deactivated first.

A plugin that prints scripts on public pages (`wp_head`, `wp_footer`, enqueued assets, block
output) runs them in the visitor's browser, so for a signed-in visitor, including an
administrator, they act with that person's rights on the site. Only install plugins whose
front-end scripts you trust; the `admin` permission covers admin and login screens only.

**Security checks fail closed.** When a plugin's callback on a hook that decides who gets in or
what they may do (`authenticate`, `user_has_cap`, `rest_authentication_errors`,
`registration_errors`, `wp_handle_upload_prefilter`, `realtime_authorize`) errors, times out or
its service isn't running, the answer is no: sign-in, sign-up and the upload are refused, the
capability is denied, the API request gets a 503. It is never skipped (test
`security_hooks_fail_closed`). If a broken security plugin locks you out, turn it off with
`rp plugin deactivate SLUG` or start in safe mode.

**Crash loops.** A plugin whose program or module fails to start 3 times within 10 minutes is
turned off; the Plugins screen says why and it can be turned on again. Starts that failed for
want of memory, processes or time don't count (a flood could cause them), hooks failing for
visitors never count (a visitor could make a security plugin fail on purpose), and a plugin on
one of the hooks above is never turned off this way (its checks keep refusing instead). Counted
in memory by long-running servers only, not under plain CGI. Background jobs that keep failing
rest 1, 5, 30, then 60 minutes, with a notice on the Plugins screen; hooks run for visitors
never rest.

**Signed plugins (optional).** A plugin can carry `rp-signature.json`: an Ed25519 signature over
the SHA-256 and path of every other file of the plugin (sorted, so file order doesn't matter).
The signature is checked on the unpacked files, the ones that are then moved into place; a
changed, added or missing file fails it. The first signed install pins the publisher's key;
updates must be signed by the same key, and a signed plugin can't be replaced by an unsigned or
differently signed copy (remove it first, which forgets the key). Unsigned plugins install and
update as before; this is trust on first use, not a list of trusted publishers. A zip that holds
the same file twice is refused. Signatures are checked at install only: editing installed files
(plugin editor, agents) isn't detected.

When the owner turns sandboxing off (`rp_plugins_unsandboxed`), a plugin program can read
`rp-config.toml`, which holds the secret key and database password: that is full control of
the site.

### AI agents and MCP

| Protection | Where |
|---|---|
| Only administrators (`manage_options`) use agents and MCP; tokens for other users are refused | `src/ai/tools.rs`, `src/ai/mcp.rs`, `src/ai/connections.rs` |
| Changes to the live site are proposals the owner approves; unknown and external tools default to asking; approvals show the exact arguments or full diff; installs use a frozen, hashed copy; approvals run one at a time; every change can be rolled back | `src/ai/changes.rs` |
| MCP tokens stored hashed, compared in constant time, with expiry, revocation, IP allow-lists, rate limits and per-connection tool lists; OAuth with PKCE, single-use codes, rotating refresh tokens | `src/ai/connections.rs` |
| Agents build in a workspace with no hidden files, `..` or links; Rust plugins are compiled inside bubblewrap with an allow-listed set of crates | `src/ai/workspace.rs`, `src/ai/wasm_build.rs` |
| The agents' browser goes through a proxy that refuses private addresses, GET/HEAD only, other sites only for static files | `src/ai/browser.rs`, `src/ai/browser_proxy.rs` |
| Command-line agents (Claude Code, Antigravity CLI) run with RustPress's tools only and none of the server's environment beyond their own vendor's sign-in variables. Claude Code: built-in tools off. Antigravity CLI: every tool asks first and only RustPress's tools are granted, by tool name (test `acp_allows_only_our_tools`) | `src/ai/agent.rs` |
| Page, comment and web content reaches the model marked as untrusted data; picked answer options and other agents' messages don't count as the owner's words | `src/ai/tools.rs`, `src/ai/agent.rs` |
| Secrets stay hidden from agents and MCP apps: settings and theme options whose name or value looks secret show as "(set, hidden)"; logs, plugin tool results and `call_route` answers are masked (named secrets such as `client_secret=`, Authorization headers, private key blocks, passwords in addresses, Stripe/AWS/Slack/GitHub/GitLab/SendGrid/Google keys and JWTs); imports never show settings or credentials files; RustPress's own keys (AI providers, mail, CDN, static publishing) are never readable by plugins or agents | `src/logs.rs` (`redact`), `src/ai/site_tools.rs`, `src/ai/tools.rs`, `src/plugins/permissions.rs` |
| Command-line agents never get the database password: when it comes from `RP_DATABASE_URL`, their MCP server reads it from an owner-only file outside the CLI's folder, removed when the run ends. Where bubblewrap is installed (in a root-owned system folder, NixOS's store included), Antigravity CLI runs only confined: when the sandbox can't be built or the CLI doesn't start in it, the chat is refused with the reason, never run bare; only without bubblewrap does it run unconfined, and AI › Agents warns. Confined, it sees only system programs and libraries, certificates and name lookup (not the rest of `/etc`, `/run`, `/var` or the session bus), its interpreter and the interpreter's lib folder read-only (not the rest of its prefix: no `etc/npmrc`, no other global packages, only the CLI's own), an empty home with its own folders read-only (it can't add settings, MCP servers or extensions there), its working folders as throwaway copies, its sign-in file (the only thing written back), the chat's folder and a read-only socket to its MCP server, which runs in the site's own process. The site's folder and content folder are covered with empty ones, linked folders and sites under `/usr/local` included; a site that is a system folder is refused | `src/ai/agent.rs`, `src/ai/mcp.rs` |

Known limits:

- **What agents see of secrets.** AI agents and connected apps never see your secret keys, passwords or tokens: they see that a value is set, never the value. Don't paste secrets into chat; enter them in the settings screens. Not hidden: text you paste or attach in a chat (the agent reads it as you wrote it), keys hard-coded in a plugin's or theme's own code (agents can read code), and anything a plugin you approved with the `options` permission (or full access) reads from other plugins' settings and puts in its own output. Hiding works by names and by the shapes of known keys, so an unusual secret stored under a plain name in a long free-text field can slip through.
- Where bubblewrap isn't available (or the host forbids it), Antigravity CLI can't be fully
  confined: its own shell and file reads inside its folder may not ask first, and a shell started
  there can read whatever the site's account can, the site's files included. AI › Agents says so;
  use Claude Code (no built-in tools) or an API key on such a server. In the sandbox Antigravity
  CLI has no session bus, so a sign-in kept in a desktop keyring (rather than its file under
  `~/.gemini`) shows as "not signed in".
- **Prompt injection is contained, not prevented.** An injected instruction can make an agent
  propose something harmful; the owner's approval is the safeguard. Read diffs before approving.
- `fetch_url` reads addresses that the owner gave or that appeared in earlier results. A page
  written by an attacker can list addresses for an agent to pick from, which leaks a little
  information per fetch. Turn web access off for agents that handle private data. Outside AI
  apps (connections) have no such record, so `fetch_url` and `save_media_from_url` are only on
  full-access connections.
- Outside MCP servers: a tool whose description or inputs change on refresh goes back to
  "ask", whatever the owner had set.
- Saving media from a URL or a generated image publishes the file at once. The upload rules still
  apply, but it doesn't wait for approval.
- A content change is applied as proposed: edits a person made to that post between the proposal
  and the approval are replaced.
- Antigravity CLI's own web search can't be refused; with web access off the agent is only told
  not to use it.
