# Findings ledger
One line per fixed finding: date · boundary or class · what · fix commit · regression test. Newest first. Check these still hold when touching the area.

- 2026-12 · 04 · plugins without permissions could listen on user_has_cap (become admin), retrieve_password_key / wp_mail (read reset links), option_* (read secrets, change default_role) (critical) · this commit · `permissions::hook_allowed` at register and call; test `sensitive_hooks_need_permissions`
- 2026-12 · 04 · login_redirect filter result not re-checked (open redirect) · this commit · `safe_redirect` after the filter
- 2026-12 · 09 · plain CGI: `Proxy:` header as HTTP_PROXY passed to agent CLIs (httpoxy, API key via attacker proxy) · this commit · `agent.rs` skips HTTP_PROXY under GATEWAY_INTERFACE
- 2026-12 · auth · post password form produced signatures accepted elsewhere (critical, 0.1.15–0.1.17) · 9f84cfe · per-label HMAC (`postpass_sig`)
- 2026-12 · 09/abuse · large bodies accepted before credentials verified · 59acf11 · `credentials_valid`, 4 at a time, read timeouts (CGI too)
- 2026-12 · 07/disclosure · search over password-protected text; LIKE wildcards unescaped; contributor count oracle · 59acf11
- 2026-12 · 07/disclosure · comments visible beyond their post's visibility; search by email · 59acf11 · `public_only`
- 2026-12 · auth · own email/password change via REST without current password · 59acf11
- 2026-12 · 04 · plugin http host allow-list bypass via userinfo and backslash · 59acf11 · parsed with `url::Url`
- 2026-12 · 01 · `call_route` could write to core and other plugins' routes · 9f84cfe, 59acf11 · `.rp-built-here` check
- 2026-12 · 01 · `AS_USER` not restored after a panic · 9f84cfe · `ThreadState`
- 2026-12 · 02 · `fetch_url`/`save_media_from_url` on non-full connections; REST MCP route skipped tool rules · 59acf11 · `handle_unscoped`
- 2026-12 · 02 · external MCP tool changed silently (rug pull) · 59acf11 · fingerprint back to ask
- 2026-12 · 01 · Claude Code prompt could be read as flags · 59acf11 · after `--`
- 2026-12 · auth · app sign-in skipped `authenticate` filter; session race; stale token on refresh · 9f84cfe
- 2026-12 · webhooks · outside requests not through the public-address client · 59acf11
- 2026-11 · auth · login CSRF; account enumeration by answer and timing; app passwords over http · 296b58b

Known open (accepted, documented in SECURITY.md): no header timeout under bare `rp serve` (proxy covers it); Landlock network rules port-only; system prompt in argv for the Claude Code provider.
