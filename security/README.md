# Security playbook (RustPress core)
For anyone, human or agent, changing or auditing the core. Policy and the user-facing model: [SECURITY.md](../SECURITY.md). Plugin and theme audits: the `security-audit` skill (`bundled/skills/security-audit/`).

## Rules
- Rust removes memory-safety bugs only. It does nothing against authorization bugs, SSRF, XSS, CSRF, SQL injection, path traversal, logic flaws, confused deputies, prompt injection, MCP abuse, supply-chain attacks or escapes from a sandbox. Never write "safe because Rust".
- Audit one boundary per pass, not the whole repository. Load only the files below that the change touches.
- A finding is proven (test, request, tool output) or labelled unproven. Every fix gets a regression test and a line in [ledger.md](ledger.md).
- Before auditing a boundary, read its ledger lines: don't re-find fixed bugs, check they stay fixed.

## Changed this? Read that
| Code | Boundary file |
|---|---|
| `src/ai/tools.rs`, `site_tools.rs`, `agent.rs`, `memory.rs`, `skills.rs` | [01-agent-tools](boundaries/01-agent-tools.md) |
| `src/ai/mcp.rs`, `connections.rs`, `rest.rs`, `mcp_client.rs` | [02-mcp](boundaries/02-mcp.md) |
| `src/ai/workspace.rs`, `attachments.rs`, `wasm_build.rs`, `check.rs` | [03-workspace](boundaries/03-workspace.md) |
| `src/plugins/*`, `src/nodeapp.rs`, `src/hooks.rs`, `bundled/sdk/*`, `js-runtime/` | [04-plugin-sandbox](boundaries/04-plugin-sandbox.md) |
| `src/ai/browser.rs`, `browser_proxy.rs`, `shots.rs`, `src/http.rs` | [05-browser-network](boundaries/05-browser-network.md) |
| `src/plugins/installer.rs`, `deps.rs`, `src/themes.rs`, `src/admin/packages.rs` | [06-install-supply-chain](boundaries/06-install-supply-chain.md) |
| `src/wpdb.rs`, `wxr.rs`, `importer.rs`, `shortcodes.rs`, `blocks.rs`, `src/rest/*` | [07-wp-legacy-data](boundaries/07-wp-legacy-data.md) |
| `src/ai/changes.rs`, `src/ai/admin.rs`, `ask_owner`, approvals | [08-approval-flow](boundaries/08-approval-flow.md) |
| `src/cgi.rs`, `src/server.rs`, `src/config.rs`, `src/hostcheck.rs` | [09-cgi-hosting](boundaries/09-cgi-hosting.md) |
| `src/update.rs`, handover in `server.rs` | [10-update](boundaries/10-update.md) |
| `src/export.rs`, `publish.rs`, `gitpush.rs`, `src/admin/publish_screen.rs` | [11-static-publish](boundaries/11-static-publish.md) |
| `src/auth.rs`, `login.rs`, `apptokens.rs`, `csrf.rs`, `users.rs`, `password.rs` | generic classes below, `auth-tokens` + `csrf-cors` |

Generic weakness classes (same files the plugin skill uses, core defences listed in each): `bundled/skills/security-audit/attacks/*.md`.

## Coverage cross-check
OWASP API Top 10 (2023) and CWE Top 25, mapped to where they are covered:
- API1 BOLA, API3 property-level, API5 function-level (CWE-862/863/639/915): `attacks/access-control.md`, boundaries 01, 02, 07.
- API2 broken authentication (CWE-287/307/384): `attacks/auth-tokens.md`, 02.
- API4 resource consumption (CWE-400/770): `attacks/abuse-dos.md`, 09.
- API6 sensitive business flows: `attacks/logic-races.md`, 08.
- API7 SSRF (CWE-918): `attacks/ssrf-outbound.md`, 04, 05.
- API8 misconfiguration, API9 inventory: 09 (headers, exposed files, debug), routes list in `src/routes.rs`.
- API10 unsafe consumption of APIs: 02 (external MCP), 05, 10.
- CWE-79 XSS, 89 SQLi, 352 CSRF, 22 traversal, 77/78/94 injection, 434 uploads, 502 deserialization, 200 disclosure: matching `attacks/*.md`, 03, 06, 07.

## Report
`ID · title · severity · confidence (confirmed/likely/possible) · CWE · boundary` then `file:line · who · steps · impact · proof · fix · regression test`. Then chains, what holds, what couldn't be checked.
