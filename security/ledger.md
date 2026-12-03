# Findings ledger
One line per fixed finding: date · boundary or class · what · fix commit · regression test. Newest first. Check these still hold when touching the area.

- 2026-12 · 01 · call_route writes reached core/other routes via `?rest_route=`, odd paths, or a namespace another plugin owns (regression of the earlier fix) · this commit · `plain_write_path`, registry ownership; test `call_route_write_paths`
- 2026-12 · 01 · agent-made media (title/alt chosen by the model) listed publicly at once: exfiltration channel · this commit · `media::AGENT_MADE` hidden until used by a published post
- 2026-12 · 01 · plugin AI tool with ability `site` and a writing risk reached read-only agents; plugin tool names could start `mcp__` · this commit
- 2026-12 · 02 · external MCP fingerprint ignored the input schema (rug pull via schema) · this commit · v2 fingerprint over title, description, schema, read-only hint
- 2026-12 · 02 · read/draft connections could run outside MCP tools set to run at once (writes on third-party services) · this commit · `mcp__` tools only on full connections; unknown mode defaults to read
- 2026-12 · 02 · OAuth sign-in page could sit on a sibling host of a shared domain (x.vercel.app) · this commit · authorization_endpoint on the issuer's host
- 2026-12 · 08 · approving applied over live data changed since the proposal (stale diff); publish showed only a title · this commit · `base` fingerprint re-checked on approve; publish diff shows content
- 2026-12 · 08 · invisible/bidi characters unmarked in diffs (Trojan Source) · this commit · `util::show_hidden`, check_project high finding
- 2026-12 · 08 · visitors could trigger auto-rollback with REST 5xx · this commit · only page errors count, health check confirms
- 2026-12 · 08 · approve checked manage_options only · this commit · capability per change kind
- 2026-12 · 08 · protocol-relative links in chat (`//host`) shown without host · this commit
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

Known open: theme preview of a pending install shows the workspace copy, not the frozen payload (install itself is checked against the payload). Accepted, documented in SECURITY.md: no header timeout under bare `rp serve` (proxy covers it); Landlock network rules port-only; system prompt in argv for the Claude Code provider.
