# SSRF and outbound requests (CWE-918, 441, 601)
Look for
- Any outside request whose URL, host or path comes from a user, a setting a low role controls, imported content or a webhook payload.
- Redirect following to other hosts; HTTPS downgraded to HTTP; secrets (API keys) sent to a URL the user chose.
- Responses from outside services trusted as data shown raw or as instructions.
- Open redirects: `redirect_to`, `return`, `next` parameters sent to `Location` without allow-listing.
Core defends: plugin `http` only with the `network` permission and its host list (parsed as the client parses it; no userinfo or backslash), private and local addresses refused (also after redirects and DNS), 15 s and 5 MB caps; `wp_safe_redirect` style checks in core redirects.
Prove: give `http://127.0.0.1/`, `http://169.254.169.254/`, `http://[::1]/`, `https://allowed.example@evil.example/`, `https://evil.example\@allowed.example/` and a redirecting URL wherever a URL is accepted; give `//evil.example` and `/\evil.example` to redirect parameters.
Severity: reaching internal services or metadata: high/critical; open redirect: low/medium.
