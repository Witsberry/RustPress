---
name: secure-plugins
description: Writing and reviewing safe RustPress plugins and themes in any language: OWASP Top 10 and remote code execution, escaping, sanitising, nonces, capabilities, REST permissions, plugin permissions, secrets, network, files. Load before writing or reviewing any plugin or theme code.
---
# Secure plugin development

## Golden rules
- Sanitise input early, escape output late, check permission (and a nonce for forms) on every state change.
- Declare the fewest permissions (`Permissions:` header or `"permissions"` in plugin.json); never ask for `site` or
  `users` without a concrete need, and say why in AGENTS.md.
- Prefer the sandboxed JavaScript runtime (`"runtime": "js"`): no files, network or processes, by design.
- Never write code to slip past check_project (string-building function names, encoded payloads, splitting
  patterns). A finding is fixed by removing the cause.

## Output (XSS)
- PHP: text `esc_html()`, attributes `esc_attr()`, URLs `esc_url()`, trusted rich text `wp_kses_post()`.
- JavaScript SDK (sandbox and Node): `wp.esc(value)` for any text or attribute you put in HTML.
- Browser scripts: never `innerHTML`/`insertAdjacentHTML` with data; use `textContent` and DOM APIs. JSON for a page
  goes in a `data-` attribute, escaped.
- Templates: never `|safe` on visitor-controlled values (search terms, comment fields, query strings).

## Input
- PHP `$_GET`/`$_POST`: `sanitize_text_field`, `absint`, `sanitize_key`, `sanitize_email`, `esc_url_raw`.
- JavaScript/Python: coerce and validate every field (`Number()` with range checks, allow-lists for enums,
  length limits, `typeof` checks); never pass input into dynamic code, file paths, SQL or HTML unescaped.
- Validate against allowed values (allow-lists), limit lengths, check types before use.

## State changes (CSRF) and capabilities
- The core refuses requests that change something (POST, PUT, PATCH, DELETE) to your public
  addresses, admin-ajax actions and REST routes when they come from another site with the visitor's
  cookies (419 Page Expired, like Laravel). Your own forms and `fetch` calls pass without extra work.
  That's the floor, not the whole job: every form and action still carries a nonce you check
  (`wp_nonce_field` + `check_admin_referer`, `check_ajax_referer`, `rp.createNonce` /
  `rp.verifyNonce`, `create_nonce` / `verify_nonce`), and never change anything on GET.
- Turn the check off only for an address that must accept posts from another site through the
  visitor's browser (a payment page posting back): `rp_register_page( $path, $cb, array( 'POST' ),
  array( 'csrf' => false ) )`, `registerPage(path, cb, ['POST'], {csrf: false})`, `'csrf' => false` on
  a REST route, `rp_csrf_except_ajax( $action )`. Then verify the request yourself (the gateway's
  signature). Webhooks from other servers carry no cookies and need no exception.
- API clients authenticate with application passwords (Authorization header, no cookies); browsers
  on the site use the login cookie plus the REST nonce. Never accept a password or token in a URL.
- Check the capability (`manage_options` for settings) inside the handler, not only in the menu.

## REST routes
- Every route has a permission check: PHP `permission_callback`, JS SDK
  `registerRestRoute(ns, route, { methods, permission_callback: (req) => …, callback })`. Public read-only routes
  say so explicitly and return only public data.
- Validate every argument; return errors with a status (`wp.response(data, 400)` / `WP_Error`).

## Never
- `eval`, `new Function`, `assert` with strings, `create_function`, shell (`exec`, `system`, backticks,
  `child_process`, `subprocess`, `os.system`), `unserialize`/`pickle` on input, `include` of user paths, SQL built
  from strings.
- Secrets in code or logs. Store API keys in options; mask them in the UI; never echo them back.
- Network calls on page load. If one is needed (Node/Python/PHP only): HTTPS, timeout 5 s or less, cache the result,
  and the owner's consent first (ask_owner).

## Files
- Only inside the plugin's own folder or uploads; validate extensions and sizes; never trust client file names;
  never build paths from input without stripping `..` and separators.
- Anything not every visitor may have (invoices, paid downloads, exports, customer documents) goes in the
  plugin's private files (`rp_file_put`, `rp.files.put`), never the media library (its addresses are public).
  Hand one out with `{file: …}` only after checking the visitor may have it (signed in, owns the order, the
  download hasn't expired); never pick the file from a path in the request: look it up from your own records.
- A hook another plugin fired (`context.fired_by` is set) carries that plugin's data: validate it like input.

## OWASP Top 10, as it applies here (check every item; any hit is a blocker)
- **Remote code execution (first, always):** no eval/new Function/assert/create_function/preg_replace /e, no
  function names or include paths from input (`call_user_func($_GET…)`), no shell, no unserialize/pickle of input,
  no writing files with executable extensions (.php, .phtml, .phar, .js run by Node, .py) from input, no template
  strings built from input and then rendered.
- **A01 Broken access control:** every admin action and REST route checks a capability (and a nonce for forms);
  check ownership too (can user A edit user B's item by changing an ID?); no open redirects (allow-list redirect
  targets); files and data of other users and plugins stay out of reach.
- **A02 Cryptographic failures:** tokens from a secure source (`random_bytes`, `crypto.getRandomValues`
  or `rp.randomToken()` in JavaScript, including the sandbox,
  `secrets`), never `rand`/`mt_rand`/`uniqid`/`Math.random`; passwords only through the site's hashing, never md5/sha1;
  compare secrets in constant time; HTTPS for every outside call.
- **A03 Injection:** SQL only with placeholders; HTML escaped for its context (text, attribute, URL, JS); no shell;
  XML without external entities (no LIBXML_NOENT/DTDLOAD); headers without newlines from input; LDAP/regex built from
  input escaped.
- **A04 Insecure design:** least privilege (fewest permissions), safe defaults (off until configured), limits on
  everything a visitor can trigger (sizes, counts, rates), no secrets in the browser.
- **A05 Misconfiguration:** no debug output or stack traces to visitors, no `Access-Control-Allow-Origin: *` on
  private data, no directory of uploads that runs code, no default passwords.
- **A06 Vulnerable components:** no copied libraries with known holes; prefer the SDK; pin versions; nothing loaded
  from outside CDNs without integrity hashes.
- **A07 Authentication:** use the site's login and capabilities, never your own password checks; rate-limit
  anything that guesses (codes, tokens); no account enumeration in messages.
- **A08 Integrity:** never run or load code or data whose source isn't verified (no remote script includes,
  no unsigned updates, no deserialising untrusted data).
- **A09 Logging:** log failures without secrets (no passwords, tokens, keys or personal data in logs); use
  wp.log/error_log so problems show in Tools › Logs.
- **A10 SSRF:** no fetching addresses taken from input; when a plugin must fetch, allow-list scheme (https) and
  hosts, block private/loopback addresses, set timeouts and size limits.

## Review checklist
1. check_project shows no errors or high findings (it flags many OWASP patterns, but not all: read the code too).
2. Go through the OWASP list above, remote code execution first, for every file.
3. Every output escaped, every input validated, every state change behind a capability (and a nonce for forms).
4. Every REST route has a deliberate permission check.
5. Permissions are the minimum; network and file access justified.
6. No secrets, no dynamic code, no leaks (memory-safety skill).
