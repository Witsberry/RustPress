---
name: responsive-layout
description: Mobile-first CSS layout: fluid sizes, grids, breakpoints, per-size variants, navigation.
---
# Responsive layout

- Base styles for 320px, enhanced with `min-width` queries (e.g. 640, 960, 1280) where the content needs them, not per device.
- Fluid type and space: `font-size: clamp(1rem, 0.9rem + 0.5vw, 1.25rem)`; container padding `clamp(1rem, 4vw, 3rem)`.
- **Width (default; narrower only when the owner asks):** pages use the screen. Page frame (header, footer, sections, lists, grids, shop, cart, account and every plugin page): `width: 100%; max-width: 100rem; margin-inline: auto; padding-inline: clamp(1rem, 4vw, 4rem)` (starter: `frame`); backgrounds full-bleed; grids gain columns as the screen widens. Only running text (paragraphs, headings, lists in content) gets `max-width: min(72ch, 100%)`; blocks, plugin output, tables and wide images keep the frame. Never a fixed or narrow page width (under 90rem). Check 1280 and 1920 px (the browser's widest): empty side space at most about a tenth each side.
- Grids: `grid-template-columns: repeat(auto-fill, minmax(min(18rem, 100%), 1fr))` (no media query needed). Flex rows: `flex-wrap: wrap` + `gap`, no fixed widths that overflow.
- Media `max-width: 100%; height: auto`; embeds `aspect-ratio: 16/9`. Tables in an `overflow-x: auto` box. Titles `overflow-wrap: anywhere`.
- Navigation: up to 5 items inline; more behind a toggle (`button[aria-expanded]`) that shows a vertical list.
- Never squeeze a desktop component onto a phone: wide tables, mega menus, filters and comparison grids get a phone variant (cards or an accordion) switched by breakpoint.
- Check: browse at 390, 1280 and 1920 px (every skill uses these); nothing cut off or scrolling sideways from 320px up and at 200% zoom; browse at 768 too where the layout changes.
