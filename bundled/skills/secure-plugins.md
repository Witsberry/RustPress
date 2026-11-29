---
name: secure-plugins
description: Writing safe RustPress plugins — escaping, sanitising, nonces, capabilities, permissions, secrets, network. Load before writing or reviewing plugin code.
---
# Secure plugin development

## Golden rules
- Sanitise input early, escape output late, check permission and nonce on every state change.
- Declare the fewest `Permissions:`; never request `site`/`users` without a concrete need.

## Output (XSS)
- HTML text: `esc_html()`; attributes: `esc_attr()`; URLs: `esc_url()`; rich text you trust: `wp_kses_post()`.
- JS: never `innerHTML` with data; use `textContent`/DOM APIs. JSON into pages via `json_encode` in a `data-` attribute, escaped.

## Input
- `$_GET/$_POST` → `sanitize_text_field`, `absint`, `sanitize_key`, `sanitize_email`, `esc_url_raw`; validate against allowed values (whitelists).
- Type-check (`is_string`, arrays) before use; limit lengths.

## State changes (CSRF)
- Forms and actions need a nonce. If the SDK lacks one, use a random token stored in your own option, compared with `hash_equals`, regenerated per form.
- Check capability (`manage_options` for settings) inside the handler, not only in the menu.

## Never
- `eval`, `assert` with strings, `create_function`, shell (`exec`, `system`, backticks), `unserialize` on input, `include` of user paths, SQL built from strings.
- Secrets in code. Store API keys in options; mask in UI.
- Network calls on page load; if needed: HTTPS, timeout ≤ 5s, cache result, owner consent (ask_owner).

## REST routes
- `permission_callback` that checks capability; validate every argument; return `WP_Error` with status.

## Files
- Only inside the plugin folder or uploads; validate extensions; never trust client file names.
