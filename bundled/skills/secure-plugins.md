---
name: secure-plugins
description: Writing safe RustPress plugins in any language: escaping, sanitising, nonces, capabilities, REST permissions, plugin permissions, secrets, network, files. Load before writing or reviewing plugin code.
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
- Forms and actions need a nonce. If the SDK lacks one, use a random token stored in your own option, compared with
  `hash_equals` (PHP) or a constant-time compare, regenerated per form.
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

## Review checklist
1. check_project shows no errors or high findings.
2. Every output escaped, every input validated, every state change behind a capability (and a nonce for forms).
3. Every REST route has a deliberate permission check.
4. Permissions are the minimum; network and file access justified.
5. No secrets, no dynamic code, no leaks (memory-safety skill).
