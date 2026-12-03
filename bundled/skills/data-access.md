---
name: data-access
description: Storage, portable fast queries, no per-item calls, transactions, timing, no leaks. Load before code that reads or stores data.
---
# Data access

## Storage
- Content: post types, taxonomies, meta. Settings: options. Growing records (orders, logs, votes, form entries): the plugin's own tables (`db_create_table`); never a growing list in one option or meta value.
- Test with realistic volumes (thousands of rows), not three.

## Portable: SQLite, MySQL, PostgreSQL
- Sites may switch databases. No SQL: `db_create_table`, `db_select` (`where`/`order`/`limit`), `db_insert`, `db_update`, `db_delete`, `db_count` (`rp_db_*` PHP, `rp.db.*` JS); content via WP_Query args (`meta_query`, `tax_query`, `orderby: meta_value_num`; `new WP_Query`, `get_posts`, `rp.queryPosts`). Parameters bound; numbers compare as numbers.
- No SQL strings, dialect functions (`GROUP_CONCAT`, `ILIKE`, `JSON_EXTRACT`) or `$wpdb->query()` text in new plugins; `$wpdb` is for porting WordPress plugins unchanged (rewrite hot paths with the API when you can). API can't express it: `report_core_issue` with the use case.

## Queries
- Index filtered/sorted columns (`indexes` in `db_create_table`; `id` already). Always `limit` (default 100, max 1000) with offset/cursor paging; count with `db_count` and filter with `where`, never in code over a whole table.
- Only needed fields (`_fields=id,title,link`), not post content for titles.
- Object cache for expensive results (`wp_cache_set` / `rp.cache.set` with `ttl`; shared via Redis/Valkey/Memcached when present) flushed when data changes. In-process caches bounded (memory-safety). Never per-visitor data under a shared key.
- Writes visitors never see (counters, logs, analytics): `{affectsPages: false}` (JS) / `$affects_pages = false` (PHP) keeps the page cache.
- Bulk or expensive work (imports, recalculations, emails): `wp_schedule_single_event`, not a visitor's request.

## No call per item (the most common slowdown)
- Never in a loop, `.map()`, `.forEach()` or per-item callback: `getPostMeta`, `get_post_meta`, `getOption`, `get_option`, `queryPosts`, `get_posts`, `new WP_Query`, `db.select`, `rp_db_select`, `$wpdb->get_*`, `getTerms`, `get_the_terms`, `wp.http`, REST calls.
- Instead: posts with fields `queryPosts(args, { metaKeys: ['price', 'sku'] })` / `get_posts()` (the core loads a list's meta together); related rows `db.select('table', { id: { in: ids } })` or REST `include=` + `_fields=`; settings read once per request (or memo keyed by `rp.request().id`); rarely changing lookups (page links, image addresses, exchange rates) in the object cache.
- `check_project` flags calls in loops: fix, or justify in AGENTS.md (e.g. at most 3 fixed items).

## Transactions
Writes that must agree (order + items + stock; transfer; booking + slot; refund + ledger line) are one unit:
- `rp.db.transaction([...])` (JS) / `rp_db_transaction()` (PHP) / `wp.db.transaction()` (Python): `db_insert`, `db_update`, `db_delete`, `db_select`, `db_count` on the plugin's own tables.
- Counters: compare-and-set. Update `where` the value is still what you read (`{"sku": "a", "qty": 3}`) with `"expect": 1`; lost the race → nothing saved, `{"error", "failed_op"}` returned: re-read and retry once, or tell the visitor it's sold out. Never check-stock-then-insert as two calls.
- Ops: `{op: "db_insert", table, row}`, `{op: "db_update", table, set, where, expect}`, `{op: "db_delete", table, where, expect}`. `"$N.id"` = id inserted by operation N. Returns `{results}`.
- `expect` counts changed rows: guards must always change a value (stock 3 → 2, pending → paid) so all three databases count alike (MySQL skips rows set to their existing value).
- Nothing slow inside (HTTP, email): after commit or scheduled.
- Payments: pending order in one transaction, call the provider, mark paid in another, idempotently (webhooks can repeat: update `where` status is still `pending`, `expect` at most 1).

## Loops
- Every loop bounded: max pages, max retries, max recursion depth; no `while (true)` waiting.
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
