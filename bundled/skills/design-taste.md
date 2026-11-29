---
name: design-taste
description: Visual design judgment for themes and pages — hierarchy, type, spacing, colour, restraint. Load before designing or restyling anything visible.
---
# Design taste

Goal: calm, confident, specific to this site. Not generic "AI template" look.

## Hierarchy first
- One focal point per screen. Decide what the visitor should see first, second, third; size/weight/colour follow that order.
- Max 3 text sizes per component. Headings carry structure, not decoration.
- Group by proximity: related items close, sections far apart (section gap ≥ 2× element gap).

## Type
- 2 families max (often 1). Body 16–20px, line-height 1.5–1.7, measure 60–75 characters (`max-width: 65ch`).
- Modular scale (1.2–1.333). Headings tighter line-height (1.1–1.25), slight negative letter-spacing on large display text only.
- Real typographic marks: “ ” ’ — … ; no ALL CAPS paragraphs; caps labels get +0.05em tracking.

## Spacing
- One spacing scale (4/8-based: 4 8 12 16 24 32 48 64 96). Never arbitrary values.
- Generous whitespace beats borders and boxes. Remove a divider before adding one.

## Colour
- Neutral base + one accent (+ one optional secondary). Accent marks action/emphasis only — ≤10% of the surface.
- Text contrast ≥ 4.5:1 (large ≥ 3:1). Avoid pure #000 on #fff; use near-black/off-white.
- Define colours as CSS variables; derive hover/active from the same hue.
- Dark mode: lower saturation, raise surface lightness steps, never invert images.

## Components
- Consistent radius (pick one: 0, 4, 8 or 12px) and one shadow style. Buttons: clear primary vs secondary; ≥ 44px touch height.
- Images: consistent aspect ratios in lists (`aspect-ratio` + `object-fit: cover`), never stretched.
- Empty, loading, error states designed, not forgotten.

## Restraint
- Remove before adding. Every element must earn its place.
- No gratuitous gradients, glassmorphism, emoji bullets, stock "hero + 3 icons" unless the content calls for it.
- Motion: 150–250ms ease-out, purposeful, respects `prefers-reduced-motion`.

## Check before shipping
- Squint test: hierarchy still reads blurred. Mobile 360px: no horizontal scroll, tap targets fine. Long titles, no image, empty lists still look right.
