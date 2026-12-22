---
name: data-access
description: Code that stores or reads data: visitor-page writes, storage, queries, per-item calls, transactions, timing, leaks.
---
# Data access

## Visitor pages only read
- A visitor's GET never writes content (posts, meta, terms, comments) or options: each write empties the page cache, sidebar cache and kept query answers site-wide.
- Counters, rate limits, "last seen": `rp.cache.incr` / `wp_cache_incr`, `rp.rateLimit` / `rp_rate_limit`, or the plugin's own table written with `{affectsPages: false}` (JS) / `$affects_pages = false` (PHP), which keeps the page cache.

## Storage
- Content: post types, taxonomies, meta. Settings: options. Growing records (orders, logs, votes, form entries): own tables (`db_create_table`); never a growing list in one option or meta value.
- Money: int cents, never float.
- Existing-format tables (WooCommerce `wc_orders`: a moved site's, or a format other tools read): `"tables"` + `tables` permission, then `rp.db.*` / `db_*` (JS, Python, Rust) or `$wpdb` (PHP); never copy. Their CREATE TABLE / dbDelta / `db_create_table` on activation makes `{prefix}wc_orders` as declared on a new site and adds new columns on a moved one (limits: PROTOCOL.md). Anything else: own tables. Theme demos carry post types, terms and meta (names without `_`, except shop fields like `_price`, `_sku`), never own tables: keep content a demo shows (products) there.
- Test with realistic volumes (thousands of rows), not three.

## Portable: SQLite, MySQL, PostgreSQL
- Sites may switch databases. No SQL: `db_create_table`, `db_select` (`where`/`order`/`limit`), `db_insert`, `db_update`, `db_delete`, `db_count` (`rp_db_*` PHP, `rp.db.*` JS); content via WP_Query args (`meta_query`, `tax_query`, `date_query` (also `dayofweek`, `week`), `orderby: meta_value_num` or named meta_query clauses; `new WP_Query`, `get_posts`, `rp.queryPosts`). Values always bound, never joined into SQL; numbers compare as numbers.
- New plugins: no SQL strings, dialect functions (`GROUP_CONCAT`, `ILIKE`, `JSON_EXTRACT`) or `$wpdb->query()` text. `$wpdb` only for porting WordPress plugins unchanged (rewrite hot paths with the API when you can); every value through `$wpdb->prepare()` placeholders (the core checks each statement; secure-plugins A03). API can't express it: `report_core_issue` with the use case.

## Queries
- Index every column you filter or sort by (`indexes` in `db_create_table`; `id` already). Always `limit` (default 100, max 1000) with offset/cursor paging; count with `db_count`, filter with `where`, never in code over a whole table.
- Only needed fields (`_fields=id,title,link`), not post content for titles; no whole wide rows in loops.
- Search posts with core search (`s` in query args, REST `search=`; indexed), never your own `like '%term%'` scan.
- Object cache for expensive results (`wp_cache_set` / `rp.cache.set` with `ttl`; shared via Redis/Valkey/Memcached when present), flushed when data changes. In-process caches bounded (memory-safety). Never per-visitor data under a shared key.
- The cache is a copy, never the only place: "Clear cache", a full memory cache and the 30-day limit empty it. State read back later (webhook status, last sync, tokens, what an AI tool reports) goes in an option or the plugin's own table.
- Bulk or expensive work (imports, recalculations, emails): `wp_schedule_single_event`, not a visitor's request.

## Few calls into the core (no call per item: the most common slowdown)
Every option, query, cache or REST call is a round trip.
- Never in a loop, `.map()`, `.forEach()` or per-item callback: `getPostMeta`, `get_post_meta`, `getOption`, `get_option`, `queryPosts`, `get_posts`, `new WP_Query`, `db.select`, `rp_db_select`, `$wpdb->get_*`, `getTerms`, `get_the_terms`, `wp.http`, REST calls.
- Instead: posts with fields `queryPosts(args, { metaKeys: ['price', 'sku'] })` / `get_posts()` (the core loads a list's meta together); related rows `db.select('table', { id: { in: ids } })` (1 to 500 values; chunk longer lists) or REST `include=` + `_fields=` (`orderby=include` keeps their order); fields themes show in post lists: one `rp_post_data` filter (plugin-builder).
- Settings read once per request: memo keyed by `rp.request().id`, replaced when the id changes (never grows).
- Top-level variables persist between calls and visitors (sandbox, Node): caches keyed by something safe, never one visitor's data.
- Rarely changing values (page links, image addresses, exchange rates, settings-derived): object cache (`rp.cache.set(key, value, {group, ttl})`, `wp_cache_set`), empty answers too; empty the group when the source changes (`rp_settings_saved`, save hooks).
- Slow or failure-prone work (other services, bulk sends, rebuilds): `rp.queue.push` / `wp_rs_queue_push` (retried with backoff; `unique` for repeats); recurring: scheduled event.
- `check_project` flags calls in loops: fix, or justify in AGENTS.md (e.g. at most 3 fixed items).

## Transactions
Writes that must agree (order + items + stock; transfer; booking + slot; refund + ledger line) are one unit:
- `rp.db.transaction([...])` (JS) / `rp_db_transaction()` (PHP) / `wp.db.transaction()` (Python) / `wp_plugin::db_transaction(ops)` (Rust): `db_insert`, `db_update`, `db_delete`, `db_select`, `db_count` on the plugin's own tables.
- Ops: `{op: "db_insert", table, row}`, `{op: "db_update", table, set, where, expect}`, `{op: "db_delete", table, where, expect}`. `"$0.id"` = id the first operation inserted (counted from 0). Returns `{results}`.
- Stock, counters: `set: {qty: {"+": -2}}, where: {sku, qty: {">=": 2}}, expect: 1`; no read first.
- Read-dependent values: compare-and-set. Update `where` the value is still what you read (`{"sku": "a", "qty": 3}`) with `"expect": 1`. Lost race: nothing saved, `{"error", "failed_op"}` returned; re-read and retry once, or tell the visitor it's sold out. Never check-stock-then-insert as two calls.
- `expect` counts changed rows: guards must always change a value (stock 3 to 2, pending to paid) so all three databases count alike (MySQL skips rows set to their existing value).
- Nothing slow inside (HTTP, email): after commit or scheduled.
- Run once per post (order processed, mail sent): `add_post_meta(id, '_<slug>_done', 1, true)` / `rp.addPostMeta(…, true)`; false: already done (atomic, even for two requests at once). Never get-then-update.
- Payments: pending order in one transaction, call the provider, mark paid in another, idempotently (webhooks repeat: update `where` status is still `pending`, `"expect": {"max": 1}`).

## Loops
- Every loop bounded: max pages, retries, recursion depth; no `while (true)` waiting.
- Nothing quadratic over growing data: map one list by id instead of nested loops; no `array_search`/`indexOf` in a loop over thousands.
- No sleep or polling in a request: scheduled tasks or the queue.
- Many rows (imports, re-pricing, mailing all customers): scheduled batches of a few hundred, one request each, resumable progress.
- The sandbox's per-call time limit is a safety net, not a plan.

## Definition of done: measured
`time_request` (uncached, as visitor) every added or changed page and REST route plus one normal page:
- under **200 ms**, under **30 queries**, the plugin's own calls in single digits per page (`scope` if only some pages need it);
- over: find the cause (query per item, missing index, work on every request, outside call without timeout or cache), fix, propose, re-time; report before/after;
- POST REST routes of your workspace plugin: `call_route` reports ms, queries and plugin calls. Other POST/AJAX: administrators get a `Server-Timing` header (DevTools › Network › Timing); ask the owner, or say it wasn't measured.

## No leaks
- Map rows to an explicit list of public fields; never echo a whole row, object or option.
- Private data (system rules, plus password hashes, `_`-prefixed meta) stays out of HTML attributes, page JSON and errors too.
- Every route and public address checks permission and ownership for what it returns (secure-plugins A01; never trust a request id alone).
- Visitor errors: what went wrong, no query, table or stack trace; details to `rp_log` / `rp.log` (masks secrets).
- Pages varying per cookie or header: vary the page cache (`rp_page_cache_key`); per-visitor pages opt out (`rp_page_cacheable` false, or `Cache-Control: private`).
- Keep data only as long as needed (scheduled cleanup); readme says what's stored.
