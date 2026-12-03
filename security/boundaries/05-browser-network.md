# 05 Browser agent → network boundary
Trust: pages the agent opens may be hostile; Chrome is a big attack surface.
Files: `src/ai/browser.rs`, `browser_proxy.rs`, `shots.rs`; `src/http.rs` (public-address client).
Invariants (must hold; a failing one is a finding)
- Chrome is driven over a pipe, no debugging port.
- Every request goes through the proxy: own host, or allow-listed hosts on 80/443 whose every address is public; the proxy connects to the address it checked (no rebinding).
- The agent browses as a visitor, never signed in; no cookies of the owner.
- Page text returned to the model is untrusted data (01).
Attacks: reaching 127.0.0.1, metadata (169.254.169.254), LAN through redirects, WebSockets, workers, IPv6 forms, `0.0.0.0`; DNS rebinding; a page making the agent call write tools.
Test: proxy unit tests with each address form; a page that redirects to localhost.
