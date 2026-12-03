# XSS and unsafe output (CWE-79, 80, 83, 116)
Look for
- Output not escaped for its context: text `esc_html`, attributes `esc_attr`, URLs `esc_url`, rich text `wp_kses_post`, JS `rp.esc`; templates with `|safe` on visitor data.
- URLs from input in `href`/`src`: `javascript:`, `data:`, `vbscript:` schemes.
- Browser scripts: `innerHTML`, `insertAdjacentHTML`, `document.write`, jQuery `.html()` with data; `postMessage` handlers without an origin check.
- Admin screens showing visitor data (orders, form entries, comments, names): stored XSS that runs as the admin is the worst kind.
- SVG, HTML or Markdown accepted from users and shown inline; CSS from input in `style`.
Core defends: template auto-escaping; uploads served with a sandbox CSP (scripts off); SVG uploads only with `unfiltered_upload`; kses.
Prove: submit `"><svg onload=alert(1)>`, `javascript:alert(1)`, `</script><script>alert(1)</script>` in every field that is shown later; browse the page and the admin screen; read the console.
Severity: runs in the admin: high/critical; on public pages for visitors: high/medium.
