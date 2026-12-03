# CSRF and CORS (CWE-352, 942, 1385)
Look for
- State changes on GET (links, image tags can trigger them).
- Forms and admin-ajax actions without a nonce check, or checking a nonce for a different action.
- Routes or pages that opt out of the core's cross-site check (`csrf => false`) without verifying a signature.
- `Access-Control-Allow-Origin` echoing the request origin or `*` together with credentials; JSON routes that accept form content types.
- `postMessage` receivers trusting any origin; pages that can be framed for clicks on actions.
Core defends: 419 for cross-site POST/PUT/PATCH/DELETE carrying the visitor's cookies; nonces (`wp_nonce_field`, `rp.createNonce`); admin framed only by itself.
Prove: read every handler that changes data for a nonce and capability check; list routes with `csrf => false` and check each verifies a signature; check response headers with call_route.
Severity: admin action forged: high; user action: medium.
