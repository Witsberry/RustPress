---
name: web-performance
description: Anything on every page: caches, hooks, scripts, images, CSS, fonts, budgets.
---
# Web performance

- No content or option writes on a visitor's GET: they empty the page cache (data-access).
- Hooks: only the filters you need; return early when nothing changes. Output filters (`the_title`, `the_content`, `render_block`) run on every render; one that runs in a sidebar stops the visitor sidebar cache. Any `option_{name}` filter sends option reads through hooks: only when required. `rp_head` / `rp_footer`: no network or heavy queries. Call counts: plugin-builder.
- Scripts and styles only on pages that use them (`assets` in the block or shortcode reply, or `scope`); `defer`, nothing render-blocking in `<head>`, no jQuery, page works without JS.
- Builders: per-page CSS `rp.files.putPublic` on save (hashed, cached), never per request; content `<!-- rp:raw -->`; header/footer one `rp_template_parts` call.
- Images: small, compressed, modern formats, srcset/sizes, always width/height or `aspect-ratio`; `loading="lazy"` except the LCP image.
- Budget per page: CSS ≤ 50KB, JS ≤ 50KB (0 best), fonts ≤ 2 files, LCP < 2.5s, CLS < 0.1, INP < 200ms.
- CSS: one stylesheet, no frameworks for small themes, no `@import` chains; grid/flex, `clamp()`, no JS for layout.
- Fonts: self-hosted WOFF2, `font-display: swap`, preload only the main text face, subset; or the system stack.
- Page path: sandboxed JS or WASM plugins, not PHP, Python or Node (costs: plugin-builder). Heavy work in `wp_schedule_event`; outside APIs never block rendering (short timeouts, fail fast).
- Measure: data-access › Definition of done.
