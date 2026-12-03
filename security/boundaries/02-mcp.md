# 02 MCP → tool permissions
Trust: outside clients hold a connection token; external MCP servers we call are untrusted.
Files: `src/ai/mcp.rs`, `connections.rs` (modes read/draft/full, `OUTBOUND`, `handle_unscoped`), `rest.rs`, `mcp_client.rs`.
Invariants (must hold; a failing one is a finding)
- Same tool registry as agents minus chat-only tools; connection mode filters tools on every route (`/mcp` and the REST MCP route alike).
- Outbound tools (`fetch_url`, `save_media_from_url`) only on full access.
- A connection acts as its user; revoking it stops the next call.
- External MCP tools are fingerprinted; a changed description or schema goes back to "ask" (rug pull).
- Tokens: compared in constant time, never logged, scoped.
Attacks: a read connection reaching a write through another route; tool poisoning in an external server's descriptions; confused deputy (our token sent to an outside server); OAuth redirect or audience mix-ups.
Test: one read-mode token against every tool name over both routes; change an external tool's description and refresh.
