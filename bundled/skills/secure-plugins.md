---
name: secure-plugins
description: Writing or reviewing plugin and theme code: OWASP Top 10, escaping, input, CSRF, REST, permissions, files.
---
# Secure plugins
Writing rules. Auditing finished code for exploitable weaknesses: security-audit.

## Permissions and runtime
- `Permissions:` header or `"permissions"` in plugin.json: `site` or `users` only for a concrete need, explained in AGENTS.md.
- Prefer sandboxed JS (`"runtime": "js"`): no files or processes; network only via the core's `http` with the `network` permission and host list.
- Filters that hide content (paywall, members-only `the_content`, `get_the_excerpt`): `"fail_closed": [hooks]` / `Fail Closed:` header, so a failure empties the text instead of showing it.

## Output (XSS)
- PHP `esc_html()` text, `esc_attr()` attributes, `esc_url()` URLs; JS SDK `rp.esc(value)`.
- User-typed HTML (builder text, form messages): `wp_kses_post()` / `rp.kses()` / `kses()` on save; never own regex.
- Browser scripts: `textContent` and DOM APIs, never `innerHTML`/`insertAdjacentHTML` with data; page JSON in an escaped `data-` attribute.
- Templates: never `|safe` on visitor-controlled values (search terms, comment fields, query strings).

## Input
- PHP: `sanitize_text_field`, `absint`, `sanitize_key`, `sanitize_email`, `esc_url_raw`. JS/Python: coerce and check every field (`Number()` + range, `typeof`, enum allow-lists, length limits).
- Never into dynamic code, file paths, SQL or HTML unescaped.
- Another plugin's hook data (`context.fired_by` set) is input.

## CSRF and capabilities
- The core returns 419 for cross-site POST/PUT/PATCH/DELETE with the visitor's cookies to your addresses, admin-ajax actions and REST routes; own forms and `fetch` pass. Still a nonce on every form and action (`wp_nonce_field` + `check_admin_referer`, `check_ajax_referer`, `rp.createNonce` / `rp.verifyNonce`, `create_nonce` / `verify_nonce`); nothing changes on GET.
- Opt out only for another site posting through the visitor's browser (payment return): `rp_register_page( $path, $cb, array( 'POST' ), array( 'csrf' => false ) )`, `registerPage(path, cb, ['POST'], {csrf: false})`, `'csrf' => false` on a REST route, `rp_csrf_except_ajax( $action )`; then verify the gateway's signature. Server-to-server webhooks need no exception.
- Webhooks: HMAC of the raw body (`rp.hmac`, `hash_hmac`), compare with `rp.safeEqual` / `hash_equals`, never `==`; reject stale timestamps; idempotent.
- `loginUser` / `wp_set_auth_cookie`: only the account this checkout created; never an id from input.
- `logoutUser` / `wp_logout` in an own route: your nonce check first (else any site signs customers out); redirect same-site only.
- Sign-in for apps used by people: core app sign-in (api-builder); servers: application passwords; site browsers: login cookie + REST nonce. Never a password or token in a URL.
- Capability (`manage_options` for settings) checked inside the handler, not only the menu.

## REST
- Every route has a deliberate `permission_callback` (JS `registerRestRoute` too); public read-only routes say so and return only public data.
- Validate every argument; errors with a status (`rp.response(data, 400)` in JS, `WP_Error` in PHP).

## Secrets, network, files
- API keys in options, masked in the UI, never echoed.
- No network calls on page load. When needed: HTTPS, timeout ≤ 5 s, cached, owner's consent (ask_owner) first.
- Files only in the plugin folder or uploads; validate extension and size; distrust client file names; strip `..` and separators from input in paths.
- Files not every visitor may have (invoices, paid downloads, exports, customer documents): private files (`rp_file_put`, `rp.files.put`), never the public media library. Serve `{file: …}` after checking the visitor may (signed in, owns the order, not expired), path chosen from your records, never from the request.

## OWASP Top 10 (every item; any hit blocks)
- **RCE first:** no `eval`, `new Function`, string `assert`, `create_function`, `preg_replace` /e; no function names or include paths from input (`call_user_func($_GET…)`); no shell (`exec`, `system`, backticks, `child_process`, `subprocess`, `os.system`); no `unserialize`/`pickle` of input; no files with executable extensions (.php, .phtml, .phar, .js run by Node, .py) written from input; no templates from input.
- **A01 Access control:** capability (+ nonce) on every action and route; ownership (can A edit B's item by changing an ID?); allow-listed redirects; others' data out of reach.
  - Types not for every author (orders, entries): `capability_type: '<type>'` (only administrators until roles get `edit_<type>s`…), `capabilities: {create_posts: 'do_not_allow'}` when only code creates them; taxonomies: `capabilities: {manage_terms, assign_terms}`.
  - `current_user_can('read_post', id)` on an unpublished post (draft, order status): its author and editors of the type only. A customer's own order: check your owner field.
- **A02 Crypto:** tokens from `random_bytes`, `crypto.getRandomValues` / `rp.randomToken()` (JS incl. sandbox), Python `secrets`; never `rand`/`mt_rand`/`uniqid`/`Math.random`. Passwords via the site's hashing, never md5/sha1. Constant-time comparison. HTTPS outside.
- **A03 Injection:** SQL placeholders only; HTML escaped per context (text, attribute, URL, JS); XML without external entities (no LIBXML_NOENT/DTDLOAD); no input newlines in headers; LDAP/regex from input escaped.
- **A04 Design:** off until configured; limits on all visitor-triggered work (sizes, counts, rates); no secrets in the browser.
- **A05 Config:** no debug output or stack traces to visitors; no `Access-Control-Allow-Origin: *` on private data; no upload directory that runs code; no default passwords.
- **A06 Components:** no libraries with known holes; prefer the SDK; pin versions; outside CDNs only with integrity hashes.
- **A07 Auth:** site login and capabilities, no own password checks; rate-limit guessable codes and tokens; no account enumeration.
- **A08 Integrity:** no unverified code or data (remote script includes, unsigned updates, untrusted deserialisation).
- **A09 Logging:** log failures via `rp.log`/`error_log` (Tools › Logs), without passwords, tokens, keys or personal data.
- **A10 SSRF:** never fetch addresses from input; allow-list https and hosts, block private/loopback addresses, timeouts and size limits.

## Review
check_project misses some patterns: after it, review with security-audit (its attack files say what to look for and how to prove it).
