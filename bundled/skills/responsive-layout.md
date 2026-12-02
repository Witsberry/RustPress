---
name: responsive-layout
description: Mobile-first CSS layout: fluid type and space, grids, breakpoints, navigation patterns. Load when building or fixing layouts.
---
# Responsive layout

- Mobile first: base styles for 360px; enhance with `min-width` queries (e.g. 640, 960, 1280). Content decides breakpoints, not devices.
- Fluid type/space: `font-size: clamp(1rem, 0.9rem + 0.5vw, 1.25rem)`; container padding `clamp(1rem, 4vw, 3rem)`.
- Content width: `max-width: min(65ch, 100%)` for text; wide sections `min(1200px, 100% - 2rem)` centred with `margin-inline: auto`.
- Grids: `grid-template-columns: repeat(auto-fill, minmax(min(18rem, 100%), 1fr))`: no media query needed.
- Flex rows wrap (`flex-wrap: wrap`, `gap`): never fixed widths that overflow.
- Images/media: `max-width: 100%; height: auto`; embeds via `aspect-ratio: 16/9`.
- Navigation: ≤ 5 items inline; beyond that a toggle (`button[aria-expanded]`) revealing a vertical list; CSS-only checkbox hack acceptable if accessible.
- Tables: wrap in `overflow-x: auto` container.
- Test with browse at 390 and 1280 (768 where the layout changes); nothing breaks from 360 px up or at 200% zoom; long words (`overflow-wrap: anywhere` on titles).
