# Information disclosure (CWE-200, 209, 532, 203, 359)
Look for
- Responses with more fields than the caller may see: emails, IPs, tokens, private meta, drafts, other users' records, internal ids of private objects.
- Errors showing SQL, paths, stack traces or config to visitors.
- Logs with passwords, tokens, keys, full card or personal data (`rp.log` masks known secrets, not all personal data).
- Oracles: counts, totals, search results or timing that answer "does X exist / contain Y" about private data (X-WP-Total on filtered lists, search over protected content).
- Debug routes, test endpoints or verbose modes left on.
Core defends: REST hides protected and private content; private statuses need capabilities.
Prove: call_route each route as visitor and compare to admin output field by field; search for a word only a private item contains and watch the total; trigger errors with bad input.
Severity: personal data or secrets: high; internal details: low.
