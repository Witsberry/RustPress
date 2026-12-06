# Access control (CWE-862, 863, 639, 269, 915)
Look for
- Routes, admin-ajax actions, forms, AI tools, shortcodes with side effects: each checks capability inside the handler (not only the menu), then **ownership** of the object (order 42 belongs to this user).
- IDs, slugs, file names, option keys, user ids taken from the request: change them to another user's (IDOR/BOLA).
- `permission_callback` returning true on routes that read or change private data.
- Mass assignment: a request field written straight to user, role, status, price, author or meta.
- Role or capability changes, user creation, password or email changes for others.
- Private post types (orders, entries) without `capability_type`: any author edits them. `map_meta_cap` / `user_has_cap` filters that grant more than they should.
- Hooks other plugins fire with data: treated as input, capability checked (listeners run as the visitor).
Core defends: capabilities and roles, REST status filtering, plugin permissions (`site`, `users`, `content:*`).
Prove: call_route GET as visitor, a low role (subscriber, customer) and admin on each route; another user's id must give 404. Read each write handler for the check order: auth, capability, ownership, then work.
Severity: other users' data or privileged action as a visitor: critical/high; as a low role: high/medium.
