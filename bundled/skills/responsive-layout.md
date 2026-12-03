---
name: responsive-layout
description: Mobile-first CSS layout: fluid sizes, grids, breakpoints, per-size variants, navigation.
---
# Responsive layout

- Base styles for 360px, enhanced with `min-width` queries (e.g. 640, 960, 1280) where the content needs them, not per device.
- Fluid type and space: `font-size: clamp(1rem, 0.9rem + 0.5vw, 1.25rem)`; container padding `clamp(1rem, 4vw, 3rem)`.
- Width: text `max-width: min(65ch, 100%)`; wide sections `min(1200px, 100% - 2rem)` with `margin-inline: auto`.
- Grids: `grid-template-columns: repeat(auto-fill, minmax(min(18rem, 100%), 1fr))` (no media query needed). Flex rows: `flex-wrap: wrap` + `gap`, no fixed widths that overflow.
- Media `max-width: 100%; height: auto`; embeds `aspect-ratio: 16/9`. Tables in an `overflow-x: auto` box. Titles `overflow-wrap: anywhere`.
- Navigation: up to 5 items inline; more behind a toggle (`button[aria-expanded]`) that shows a vertical list.
- Never squeeze a desktop component onto a phone: wide tables, mega menus, filters and comparison grids get a phone variant (cards or an accordion) switched by breakpoint.
- Check: nothing cut off or scrolling sideways from 360px up and at 200% zoom; browse at 768 too where the layout changes.
