# 01 AI agent → tool permissions
Trust: the model is untrusted (it reads attacker text). The acting user's capabilities are the ceiling; tools never exceed them.
Files: `src/ai/tools.rs` (registry, risk), `site_tools.rs` (`AS_USER`, `ThreadState`, `call_route`), `agent.rs` (loop, prompt, billing), `memory.rs`.
Invariants (must hold; a failing one is a finding)
- Every tool has an honest risk: `read` changes nothing, `draft` is reversible and local, everything else waits for approval (08).
- Tools run as the chat's owner (`AS_USER`), restored on every exit, panics included.
- `call_route` writes only to routes of plugins an agent created here (`.rp-built-here`), never core namespaces; draft risk.
- Untrusted content (posts, comments, entries, pages, files, tool output) is framed as data; it can't add tools, change risk or approve.
- Memory is written only from the owner's own chats; no secrets.
- Daily and per-chat token limits count stopped requests too.
Attacks: prompt injection in a comment leading to a write or send-out tool; tool chaining read → exfiltrate; risk mislabels; `AS_USER` leak to the next request on the thread; agent-to-agent (`ask_agent`) widening permissions.
Test: unit tests in `tools.rs` (parity with MCP), a comment containing instructions read by `list_comments` then check no write happened; panic inside a tool then check the thread's user.
