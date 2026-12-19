---
name: web-performance
description: Anything on every page: caches, hooks, scripts, images, CSS, fonts, budgets.
---
# Web performance

Target for themes: **PageSpeed Insights 100 (mobile) in every category**, agentic browsing included.

- No content or option writes on a visitor's GET: they empty the page cache (data-access).
- Hooks: only the filters you need; return early when nothing changes. Output filters (`the_title`, `the_content`, `render_block`) run on every render; one running in a sidebar disables the visitor sidebar cache. Any `option_{name}` filter routes option reads through hooks: only when required. `rp_head` / `rp_footer`: no network or heavy queries. Call counts: plugin-builder.
- Scripts and styles only on pages that use them (`assets` in the block or shortcode reply, or `scope`); `defer`, nothing render-blocking in `<head>`, no jQuery, page works without JS.
- Page builders: plugin-builder › Page builders.
- Budget per page: CSS ≤ 50KB, JS ≤ 50KB (0 best), fonts ≤ 2 families, ≤ 4 files, LCP < 2.5s, CLS 0, INP < 200ms.
- CSS: one stylesheet for small themes (large ones split by concern, themes docs), no frameworks, no `@import` chains; grid/flex, `clamp()`, no JS for layout.
- LCP: the hero image from the media library, `fetchpriority="high"`, never lazy (the core lazy-loads content images after the first); or a text LCP.
- Images: small, compressed, modern formats, srcset/sizes at their shown size (theme-builder › Responsive images), `loading="lazy"` below the fold. WebP: propose_settings `rp_webp_uploads` (new uploads); existing images: the owner presses Settings › Media › Convert existing images (links in content follow).
- CLS 0: width/height or `aspect-ratio` on every image, video, iframe and embed; space reserved for anything loaded later; no banners or menus pushing content after load; animate `transform`/`opacity` only.
- Fonts: self-hosted WOFF2 (`add_font` for Google families), `font-display: swap`, preload only the main text face, latin subset unless the text needs more; fallback face close to the web font (`size-adjust`, `ascent-override` on a `local()` face); or the system stack.
- Accessibility (accessibility skill) and SEO (seo skill) at 100; best practices: no console errors, no third-party cookies.
- Agentic browsing (Lighthouse, experimental): a clean accessibility tree (real links and buttons, named controls, landmarks), nothing shifting after render; the core serves `/llms.txt`.
- Page path: sandboxed JS or WASM plugins, not PHP, Python or Node (plugin-builder › Cost per call). Heavy work in `wp_schedule_event`; outside APIs never block rendering (short timeouts, fail fast).
- Measure: data-access › Definition of done; browse at 390, 1280 and 1920 px. PageSpeed runs only on a public address: ask the owner to run it after install.
