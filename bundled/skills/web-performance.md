---
name: web-performance
description: Page speed: Core Web Vitals budgets, CSS, JS, fonts, images, server cost of hooks. Load for anything on every page.
---
# Web performance

- Budget per page: CSS ≤ 50KB, JS ≤ 50KB (0 best), fonts ≤ 2 files, LCP < 2.5s, CLS < 0.1, INP < 200ms.
- CSS: one stylesheet, no frameworks for small themes, critical layout first, no `@import` chains; grid/flex, `clamp()`, no JS for layout.
- JS: only if needed, `defer`, no jQuery, page works without it; scroll via `requestAnimationFrame`, passive listeners, IntersectionObserver.
- Fonts: self-hosted WOFF2, `font-display: swap`, preload only the main text face, subset; prefer variable fonts or the system stack.
- Images: srcset/sizes, modern formats, `loading="lazy"` except the LCP image (`fetchpriority="high"`), always width/height or `aspect-ratio`.
- Every-page hooks (`the_content`, `rp_head`, `rp_footer`): no network or heavy queries; object cache with `ttl`; plugins scoped.
- Page path: sandboxed JS or Rust/WASM (~0.15-0.3 ms per call), not PHP/Python/Node services (~1 ms per call; plugin-builder).
- Heavy work in `wp_schedule_event`; third-party APIs never block rendering (short timeouts, fail fast).
