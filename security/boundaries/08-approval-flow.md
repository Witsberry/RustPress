# 08 Admin approval → AI proposal → application
Trust: the proposal is written by the model; the approver is a human who must see what will happen.
Files: `src/ai/changes.rs`, `src/ai/admin.rs`, `ask_owner`, `src/ai/schedule.rs`.
Invariants (must hold; a failing one is a finding)
- The diff shown is exactly what applies (frozen copy); changing the source after the proposal invalidates it.
- Approving needs the capability for the change itself, a nonce and a same-site request.
- Apply snapshots first; every change can be rolled back.
- Proposal text is escaped; links to other hosts show their host.
- An agent can't approve its own or another agent's change; scheduled runs can't approve.
Attacks: approve-by-CSRF; misleading summary vs real diff; swapping content between approval and apply; clickjacking the approve button; XSS in the proposal view; a lower role approving a change needing admin.
Test: apply after editing the workspace; approve as editor a plugin install; cross-site POST to approve.
