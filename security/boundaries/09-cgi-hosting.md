# 09 CGI/FastCGI → shared-hosting boundary
Trust: the web server in front, other accounts on the host, environment variables and headers it passes.
Files: `src/cgi.rs`, `src/server.rs`, `src/config.rs`, `src/hostcheck.rs`, `deploy/`.
Invariants (must hold; a failing one is a finding)
- `X-Forwarded-*` believed only from `trusted_proxies`. Under plain CGI a `Proxy:` header becomes env `HTTP_PROXY` (httpoxy): never passed to child processes (agent CLIs, PHP shim) or read by our HTTP client.
- `rp-config.toml`, the database and keys outside the web root or refused by rules; file modes 0600/0700.
- Body limits and read timeouts in CGI and FastCGI as in `serve`.
- FastCGI sockets not reachable by other users; no secrets in argv (visible in `/proc`).
Attacks: IP spoofing through forwarded headers (rate limits, sign-in throttling), reading config through the web server, other cPanel users reading files, slowloris (no header timeout in `axum::serve`; proxies cover it), request smuggling between the front server and us.
Test: CGI env with `HTTP_PROXY` and `HTTP_X_FORWARDED_FOR`; fetch `/rp-config.toml` through each deploy config.
