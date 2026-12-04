# Resource abuse and DoS (CWE-400, 770, 1333, 407, 799)
Look for
- Lists without a limit or with `per_page` up to anything; search or filters over whole tables; N+1 queries per item.
- Regex on input with nested quantifiers (`(a+)+`, `(.*a){20}`); parsing deeply nested JSON/XML from input.
- Work per request that grows with stored data (loops over all orders); outside calls on page load without timeout or cache.
- Costly or sensitive actions (sign-up, codes, contact mail, checkout, AI calls, exports) without a rate limit: `rp.rateLimit(key, max, window)`, 429 when over.
- Unbounded growth: options or meta appended per visitor, in-memory caches without a cap, files per request.
Core defends: request body limits, plugin call timeouts and memory caps, page cache.
Prove: time_request the routes; call_route with `per_page=100000`, long strings (100 KB), crafted regex input; check_project findings for per-item calls; repeat a costly action 30 times.
Severity: one request takes the site down: high; slow but bounded: medium/low.
