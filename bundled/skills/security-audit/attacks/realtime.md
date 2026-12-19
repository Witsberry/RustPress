# Realtime channels (CWE-285, 1385, 770)
Look for
- Personal or private data published on public channels (`<slug>-…`): anyone who knows the name subscribes.
- `private-` / `presence-` channels without a `realtime_authorize` filter that checks the user may see that object (order owner, board member).
- Channel names built from guessable ids carrying private data.
- Messages trusted from clients; large or frequent publishes per request.
Core defends: private and presence channels need a signed auth from a signed-in user; per-address connection limits; 10 KB messages; client events (`client-…`) only on apps that allow them, and only on private/presence channels.
Prove: subscribe as a visitor (browse a page with the client, or `RPRealtime(key).subscribe(...)`) to channels of another user's object; publish from a route as another user.
Severity: other users' live data: high; noisy channels: low.
