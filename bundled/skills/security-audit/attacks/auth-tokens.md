# Sign-in, tokens, sessions (CWE-287, 307, 384, 613, 640, 330, 208)
Look for
- A plugin's own login, password check, token table or JWT: refuse it; core app sign-in (`/rp-json/rp/v1/token`) and sessions exist.
- One-time codes (OTP, email links, invites, reset): length and randomness (`randomToken`, `random_token`, never `Math.random`), expiry, single use, tied to the user and purpose, rate limited (`rp.rateLimit`).
- Comparing secrets with `==` (timing); tokens in URLs, logs or analytics.
- Different answers or timings for "no such user" and "wrong password" (enumeration).
- Second-factor plugins: the `authenticate` filter refuses without the code on both the login form and app sign-in.
Core defends: bcrypt, sign-in throttling per address and account, HttpOnly SameSite cookies, rotating refresh tokens with reuse detection, password change signs everything out.
Prove: request a code 20 times (429 expected), reuse a used code, use an expired one, try another user's code; compare responses for existing and missing accounts.
Severity: account takeover: critical; brute-forceable codes: high; enumeration: low/medium.
