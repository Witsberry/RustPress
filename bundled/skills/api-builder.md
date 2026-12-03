---
name: api-builder
description: REST APIs for mobile and outside apps: app sign-in, routes, ownership, errors, rate limits, testing. Load before building an API.
---
# API builder
Security rules (permissions, validation, nonces): secure-plugins. Storage, caching, transactions: data-access. This adds what apps need.

## Sign-in: built in, never your own
- `POST /rp-json/rp/v1/token` `{username, password}` (email works; plus any field a second-factor plugin asks for, e.g. `code`) → `access_token` (1 h), `refresh_token` (60 days, new one on every use), `user`.
- Calls: `Authorization: Bearer <access_token>`; runs as that user (`currentUserCan`, `get_current_user_id`), no nonce. 401 `rest_token_expired`: `POST /token/refresh` `{refresh_token}`, keep the new pair. Sign out: `POST /token/revoke`. Devices: `GET /token/sessions`, `DELETE /token/sessions/<id>`.
- A second factor or sign-in policy: the `authenticate` filter (same as the login form); a refusal comes back as 401 `rest_authenticate_refused` with the plugin's message.
- Never a login route, password check, token table or JWT library in a plugin. Server-to-server: application passwords.

## Routes
- `<slug>/v1` namespace, nouns (`/orders`, `/orders/{id}`); add fields, never rename or remove; breaking change: `v2` beside `v1`.
- Ownership in the handler: another user's item answers 404. User, prices and totals from the session and your records, never from the request.
- Errors: `{code, message, data: {status}}`; 400 input, 401 signed out, 403 not allowed, 404 missing or not theirs, 409 conflict, 429 limited.
- Lists: `page`/`per_page` (max 100) or a cursor, a total; only fields the app shows.
- Payments and orders: an `Idempotency-Key` header the plugin stores per user for 24 h, so a retried request doesn't charge twice.
- Sensitive or costly routes (codes, sign-up, checkout): `rp.rateLimit('otp:' + user, 5, 600)` (`rp_rate_limit`, `rate_limit`) before the work; not allowed: 429 with `Retry-After`.
- Live data (order status, chat, positions): `realtime_status`, then a `private-` channel; no polling loops.

## Test every route
`call_route`: GET as visitor, the target role and admin (401 signed out, another user's item 404, success shape); writes to your plugin's routes as a visitor (400 bad input, 429 limit). Signed-in writes: list them for the owner to test. Document routes (method, path, fields, errors) in AGENTS.md.
