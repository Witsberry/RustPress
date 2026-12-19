---
name: turbo
description: Hotwired Turbo for app-like themes.
---
# Hotwired Turbo

HTML from the server, not JSON + a JS framework. Reach for each layer only when the one before isn't enough: plain pages with prefetch and CSS view transitions (theme-builder) → Drive → Frames → Streams. Ask the owner before turning Drive on: it changes how every page's scripts run.

## Load
- `add_library` `turbo` saves the checked official build into the theme (`assets/js/turbo-<version>.js`, MIT header kept) and returns its `<script type="module">` tag for the `<head>`: load it only that way (the core adds a cache hash to the address), and use `window.Turbo` in theme code, never `import` from the file (a second copy would start). Never a CDN, never typed or pasted by hand. The theme keeps that version; update only by running add_library again, then retest. Theme CSS/JS links with `data-turbo-track="reload"`.
- Drive on: Settings › Reading › fetch pages ahead off (propose_settings `rp_speculation` `off`); Turbo prefetches on hover itself.
- Frames or Streams without Drive: `<script type="module">Turbo.session.drive = false</script>` right after the tag.

## Drive (whole-page changes without reloads)
- Theme JS: start on `turbo:load` (not `DOMContentLoaded`), safe to run again; undo on `turbo:before-cache` (close menus, stop timers). Visits counted on `turbo:load` in the browser.
- Something that must keep running (audio/video player, cart drawer, chat): one stable `id` + `data-turbo-permanent`, same place in every template.
- `data-turbo="false"` on: the core comment form and sign-in, forms and links you didn't write and test (plugin checkouts, page builder forms), admin, sign-out and file/download links, pages whose plugins need a full load. External links leave Turbo by themselves.
- Turbo prefetches links on hover, query strings included: any GET link that changes something (add to cart, unsubscribe, a plugin action) gets `data-turbo-prefetch="false"`, and better, becomes a POST form. The core ignores prefetches of its sign-out link.

## Frames (one region: inline edit, filters, tabs, "load more", lazy widgets)
- `<turbo-frame id="product-list">…</turbo-frame>`; links and forms inside replace only that frame. The answer must contain a `<turbo-frame>` with the same `id`, or the frame shows "Content missing".
- The answer can be a normal page (template prints the same frame; served from the page cache) or a plugin page (`rp.registerPage('/shop/list', cb)` returning just the frame: smaller, but not cached unless you cache it).
- Lazy: `<turbo-frame id="reviews" src="/shop/reviews/42" loading="lazy">Loading…</turbo-frame>`: below-the-fold or slow parts, the page stays cacheable.
- Search/filter forms: `method="get"` + `data-turbo-frame="results"` + `data-turbo-action="advance"` (URL updates, Back works). Leave a frame: `data-turbo-frame="_top"`.
- Small frames: one per editable unit. Never one frame around the whole page.

## Streams (a form answer or live event changes several places)
- Plugin page handling a POST (`rp.registerPage(path, cb)`, `rp_register_page()`), after its nonce and permission checks:
  - success, request `Accept` contains `text/vnd.turbo-stream.html`: `{status: 200, headers: {'Content-Type': 'text/vnd.turbo-stream.html; charset=utf-8'}, body: '<turbo-stream action="append" target="comments"><template>…</template></turbo-stream>…'}` (actions: append, prepend, replace, update, remove, before, after, refresh).
  - success otherwise: `{status: 303, headers: {Location: url}}`, so the form works without JS.
  - invalid input: status 422 with the form and its errors (Turbo renders it; 200 does nothing).
- Everything inside `<template>` is HTML on the page: escape every value (`esc_html`, `esc_attr`); never echo submitted text raw.
- Live (realtime_status shows how): the plugin publishes a small stream message on its channel, the page applies it: `RPRealtime(key).subscribe('<slug>-room-5', (e, d) => Turbo.renderStreamMessage(d.html))` (key: realtime_status). Public channels: only what every visitor may see; per-user data on `private-<slug>-…`. Keep payloads small; prefer `refresh` or ids when many subscribers.

## Check
Browse 5+ pages in a row at 390, 1280 and 1920 px: console clean, no script running twice, menus/sliders work after Back/Forward, forms show errors and succeed, works with JS off.
