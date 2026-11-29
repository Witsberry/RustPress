---
name: web-performance
description: Speed for themes and plugins: Core Web Vitals, CSS/JS/fonts/images, server-side cost of plugins. Load when building or reviewing anything that runs on every page.
---
# Web performance

## Budget
- Per page: CSS ≤ 50KB, JS ≤ 50KB (0 is best), fonts ≤ 2 files, LCP < 2.5s, CLS < 0.1, INP < 200ms.

## CSS
- One stylesheet, no frameworks for small themes. Critical layout first; avoid `@import` chains.
- Prefer modern layout (grid/flex, `clamp()`), no JS for layout.

## JS
- Only when needed; `defer` always; no jQuery. Progressive enhancement: page works without JS.
- No layout thrash in scroll handlers: `requestAnimationFrame`, passive listeners, IntersectionObserver.

## Fonts
- Self-host WOFF2, `font-display: swap`, preload the main text face only, subset if possible; prefer variable fonts or system stack.

## Images
- Correct size (srcset/sizes), modern formats, `loading="lazy"` except the LCP image (`fetchpriority="high"`), always width/height or `aspect-ratio`.

## Plugins (server side)
- Hooks on every page (`the_content`, `wp_head`, `wp_footer`) must be cheap: no network calls, no heavy queries; cache results in an option with a timestamp.
- Plugins load only where needed: declare a scope (plugin.json "scope": areas, paths, post_types, pages; PHP
  `Load On:` / `Load On Paths:` headers) so a plugin for the shop doesn't run on blog posts or in the admin.
- Language choice: PHP (few ms per call, kept warm) for normal work; Node HTTP service for busy/IO-heavy plugins; Rust/WASM for hot paths; Python for data/ML.
- Schedule heavy work with wp_schedule_event instead of doing it during page loads.
- Never block rendering on third-party APIs; fail fast with timeouts.
