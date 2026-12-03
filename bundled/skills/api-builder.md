---
name: api-builder
description: REST APIs for mobile and outside apps: app sign-in, routes, ownership, validation, rate limits, caching, testing. Load before building an API.
---
# API builder

## Sign-in: built in, never your own
- Apps sign in at `POST /rp-json/rp/v1/token` (`{username, password}`; email works) and get `access_token` (1 hour), `refresh_token` (60 days, rotates on every use), `user`.
- Every call: `Authorization: Bearer <access_token>`. 401 `rest_token_expired`: `POST /token/refresh` with `{refresh_token}`, keep the new pair. Sign out: `POST /token/revoke`. `GET /token/sessions`, `DELETE /token/sessions/<id>`: the user's devices.
- HTTPS only. A password change signs out every app; a reused refresh token ends that session. Users see and end sessions on their profile (Signed-in apps).
- Bearer requests run as that user: `currentUserCan`, `get_current_user_id` work as with cookies, and no nonce is needed. Never a login route, password check, token table or JWT library in a plugin. Sign-up, password reset: core routes or a plugin route that creates the user, then the app signs in.
- Server-to-server (another backend, not a person): application passwords.

## Routes
- `<slug>/v1` namespace, nouns (`/orders`, `/orders/{id}`), GET reads, POST creates, PUT/PATCH changes, DELETE removes. New fields: add, never rename or remove; breaking change: `v2` beside `v1`.
- `permission_callback` on every route: signed in, capability, then **ownership in the handler** (order 42 belongs to this user, else 404, not 403). Never trust a user id, role, price or total sent by the app: read the user from the session, prices and totals from your records.
- Validate every argument (type, range, length, allowed values); unknown fields ignored. One error shape: `{code, message, data: {status}}` (`WP_Error`, `rp.response({code, message}, 400)`); 400 bad input, 401 signed out, 403 not allowed, 404 not found or not theirs, 409 conflict, 429 too many.
- Lists: `page`/`per_page` (max 100) or a cursor, `X-WP-Total`; only the fields the app shows (no post content in lists).
- Money and stock changes in a transaction; an `Idempotency-Key` header (stored per user, 24 h) on payments and orders so a retried request doesn't charge twice.

## Fast and safe under load
- Rate limit sensitive and costly routes per user or address before the work: `rp.rateLimit('otp:' + user, 5, 600)` (`rp_rate_limit`, `rate_limit`); not allowed: 429 with `Retry-After`.
- Public reads: `rp.cache` with a TTL, flushed when the data changes; never per-user data under a shared key. Bulk work: scheduled jobs, not the request.
- Live data (order status, chat, driver position): `realtime_status`, then `rp.realtime.publish` to a `private-` channel the app subscribes to; no polling loops.

## Test every route
`call_route` each route as visitor, the target role and admin: signed-out 401, another user's item 404, bad input 400, limit 429, success shape. Fix, re-test, then document the routes (method, path, fields, errors) in AGENTS.md for the app developer.
