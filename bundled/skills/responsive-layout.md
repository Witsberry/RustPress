---
name: responsive-layout
description: Mobile-first CSS layout: fluid type and space, grids, breakpoints, per-size variants, navigation. Load when building or fixing layouts.
---
# Responsive layout

- Base styles for 360px; enhance with `min-width` queries (e.g. 640, 960, 1280). Content decides breakpoints, not devices.
- Fluid type/space: `font-size: clamp(1rem, 0.9rem + 0.5vw, 1.25rem)`; container padding `clamp(1rem, 4vw, 3rem)`.
- Width: text `max-width: min(65ch, 100%)`; wide sections `min(1200px, 100% - 2rem)` with `margin-inline: auto`.
- Grids: `grid-template-columns: repeat(auto-fill, minmax(min(18rem, 100%), 1fr))` (no media query needed).
- Flex rows: `flex-wrap: wrap` + `gap`, never fixed widths that overflow.
- Media: `max-width: 100%; height: auto`; embeds `aspect-ratio: 16/9`.
- Navigation: ≤ 5 items inline; more → a toggle (`button[aria-expanded]`) revealing a vertical list; CSS-only checkbox hack only if accessible.
- Tables: wrapped in an `overflow-x: auto` container.
- Never squeeze a desktop component onto a phone: wide tables, mega menus, filters and comparison grids get a per-size variant (cards or an accordion on phones), switched by breakpoint.
- Long words: `overflow-wrap: anywhere` on titles.
- Check: nothing cut off or scrolling sideways from 360px up and at 200% zoom; browse also at 768 where the layout changes.
