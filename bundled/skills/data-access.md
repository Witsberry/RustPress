---
name: data-access
description: Fast database access and no data leaks. Load before writing or reviewing any plugin, theme or site code that reads or stores data.
---
# Data access: fast queries, nothing leaked

Every page view may run your code. A slow query or a query per item multiplies across visitors;
a field returned that the visitor shouldn't see is a breach. Both are review failures.

## Know the data first
- Call `db_schema` (structure and row counts, never rows) before designing storage or queries,
  and `list_endpoints` before adding an address.
- Use what exists before adding storage: post types, taxonomies and metadata for content; options
  for a few settings; **plugin tables** (`db_create_table`) for records that grow (orders, logs,
  votes, form entries). Never store growing lists in one option or one meta value.

## One code path for SQLite, MySQL and PostgreSQL
- A site may run on any of the three, and move between them. Plugins never write SQL: use the
  structured database API (`db_create_table`, `db_select` with `where`/`order`/`limit`,
  `db_insert`, `db_update`, `db_delete`, `db_count`; `rp_db_*` in PHP, `rp.db.*` in JS) and
  WP_Query arguments for content (`meta_query`, `tax_query`, `orderby: meta_value_num`; `new
  WP_Query`, `get_posts`, `rp.queryPosts`). The core turns them into the right SQL for each
  database, with bound parameters, and numbers compare as numbers everywhere.
- Never build SQL strings, dialect-specific functions (`GROUP_CONCAT`, `ILIKE`, `JSON_EXTRACT`) or
  `$wpdb->query()` text in a new plugin. `$wpdb` exists for porting WordPress plugins unchanged: the
  core checks each statement (own tables, content tables read-only, portable functions, bound
  values), so ported code runs on every database; rewrite hot paths with the API when you can. If something can't be expressed with the API, say so and use
  `report_core_issue` with the use case instead of working around it.

## Fast queries
- Index every column you filter or sort by (`indexes` in `db_create_table`); `id` is indexed.
- Ask for one page: always a `limit` (default 100, at most 1000) and `offset`/cursor paging. Never
  load a whole table to filter or count it in code: use `where` and `db_count`.
- No query per item (N+1): fetch related rows in one call with `{"id": {"in": [...]}}`, or
  through the REST API's `include=` and `_fields=`.
- Ask only for the fields you need (`_fields=id,title,link` on REST); don't pull post content to
  show titles.
- Cache expensive results in the object cache (`wp_cache_set` / `wp.cache.set`, with a `ttl`;
  shared through Redis/Valkey/Memcached when the site has one) and delete or flush the group when
  the data changes. In-process caches are bounded (see memory-safety). Never cache per-visitor data
  under a shared key; vary the page cache with `rp_page_cache_key` or opt out with
  `rp_page_cacheable`.
- Writes that don't change public pages (view counters, logs, analytics) pass
  `affects_pages: false`, so they don't empty the page cache on every visit.
- Expensive or bulk work (imports, recalculations, emails) goes to scheduled tasks
  (`wp_schedule_single_event`), not into a visitor's request.
- Expect thousands of rows: test with realistic volumes, not three.

## No call per item (the most common slowdown)
Every database or host call costs a round trip; in a loop it costs one per item, on every view.
- Never call these inside a loop, `.map()`, `.forEach()` or per-item callback: `getPostMeta`,
  `get_post_meta`, `getOption`, `get_option`, `queryPosts`, `get_posts`, `new WP_Query`,
  `db.select`, `rp_db_select`, `$wpdb->get_*`, `getTerms`, `get_the_terms`, `wp.http`, REST calls.
- Instead, one call for the list, with what each item needs:
  - posts with their fields: `queryPosts(args, { metaKeys: ['price', 'sku'] })` /
    `get_posts()` then the core's meta cache (WordPress style: meta for a list is loaded together);
  - related rows: `db.select('table', { id: { in: ids } })`, REST `include=` with `_fields=`;
  - settings: read once at the start of the request (or keep in a per-request memo keyed by
    `rp.request().id`), never per item;
  - lookups that rarely change (page links, image addresses, exchange rates): the object cache.
- `check_project` flags calls inside loops; fix each one or explain in AGENTS.md why it's bounded
  (a loop over at most 3 fixed items).

## Transactions: all saved or none
Any change made of several writes that must agree (an order with its items and the stock it
takes, a transfer between two balances, a booking and the slot it fills, a refund and its
ledger line) is one transaction, never separate calls:
- `db.transaction([...])` / `rp_db_transaction()` / `wp.db.transaction()`: a list of `db_insert`,
  `db_update`, `db_delete`, `db_select`, `db_count` on the plugin's own tables, run as one unit.
- Guard shared counters with a compare-and-set, not read-then-write: update `where` the value is
  still what you read (`{"sku": "a", "qty": 3}`) and `"expect": 1`; if another visitor got there
  first, nothing is saved and you get `{"error", "failed_op"}`: re-read and retry once, or tell the
  visitor it's sold out. Never "check stock, then insert the order" as two calls.
- Link rows created together with `"$0.id"` (the id operation 0 inserted).
- `expect` counts rows the update changed: write guards so the update always changes a value
  (stock 3 → 2, status pending → paid), which counts the same on SQLite, MySQL and PostgreSQL
  (MySQL doesn't count a row set to the value it already had).
- Keep transactions short: no outside HTTP calls, emails or slow work inside; do those after it
  commits (or in a scheduled task).
- Payments: record the pending order in one transaction, call the payment service, then mark it
  paid in another, idempotently (the webhook may arrive twice: update `where` status is still
  `pending`, `expect` at most 1).

## Loops and work per request
- Every loop has a known bound: paging loops stop at a maximum page count, retries at a maximum
  number of tries, recursion at a maximum depth. No `while (true)` waiting for something.
- Nothing quadratic over data that grows: no nested loops over two lists of rows (index one into
  a map by id first), no `array_search`/`indexOf` inside a loop over thousands of items.
- Never sleep or poll inside a request; use scheduled tasks or the queue.
- Work on many rows (imports, re-pricing, emails to all customers) runs in scheduled batches of
  a few hundred, each its own request, with progress stored so it can resume.
- The sandbox stops a call that runs past its time limit; that's a safety net, not a plan.

## Definition of done: measured, not assumed
After the project is installed, `time_request` every page and REST route it adds or changes, and
one normal page (a plugin hooked into every page costs there too). Uncached, as a visitor:
- under **200 ms**, under **30 database queries**, and a plugin's own calls in single digits per
  page (declare a `scope` when it's only needed on some pages);
- anything over: find the cause (the list above first), fix, propose the update, time again;
- report the numbers (before and after) to the owner. POST actions (add to cart, forms) can't be
  timed with `time_request`: ask the owner for the `Server-Timing` numbers their browser shows, or
  say plainly they weren't measured.

## Never leak data
- Return and render only what the visitor is allowed to see and actually needs. Map rows to an
  explicit list of public fields; never echo a whole row, object or option.
- Never expose emails, IP addresses, tokens, password hashes, private meta (`_`-prefixed keys),
  drafts, private posts or other users' records on public pages, feeds, REST routes or HTML
  attributes, JSON in the page, or error messages.
- Every REST route and public address checks permission for what it returns
  (`permission_callback`), and per-user data checks it belongs to the current user (no IDOR:
  never trust an id from the request on its own).
- Error messages say what went wrong for the visitor, not the query, table or stack trace; details
  go to the log (`rp_log` / `wp.log`), which masks secrets.
- Pages showing per-visitor data are not cacheable (`rp_page_cacheable` filter returns false, or
  send `Cache-Control: private`).
- Keep only what's needed, as long as needed: delete what's no longer used (scheduled cleanup),
  and say in the plugin's readme what it stores.
