---
name: design-taste
description: Front-end visual judgment: hierarchy, type, spacing, colour, no generic AI look.
---
# Design taste

Goal: calm, confident, specific to this site; palette and layout from its purpose and content. Admin screens use the admin design system instead (rustpress_docs `design`).

## Hierarchy
- One focal point per screen; size, weight and colour follow what should be seen first, second, third.
- At most 3 text sizes per component. Headings carry structure, not decoration.
- Related items close, sections far apart (section gap ≥ 2× element gap).

## Type
- 1–2 families suited to the site, or the system stack; not Inter/Poppins/Montserrat by default.
- Body 16–20px, line-height 1.5–1.7, measure 60–75 characters (`max-width: min(72ch, 100%)`, as responsive-layout).
- Scale 1.2–1.333. Headings line-height 1.1–1.25; slight negative letter-spacing on large display text only.
- Real marks: “ ” ’ …; no ALL CAPS paragraphs; caps labels +0.05em tracking.

## Spacing and colour
- One 4/8 scale (4 8 12 16 24 32 48 64 96); no arbitrary values. Whitespace over borders; remove a divider before adding one.
- Neutral base + one accent (optional secondary). Accent for action and emphasis only, ≤10% of the surface.
- Near-black on off-white, not #000 on #fff. Colours as CSS variables; hover and active from the same hue.
- Dark mode: lower saturation, surfaces lighter step by step, never inverted images.

## Components
- One radius (0, 4, 8 or 12px), one shadow style, clear primary and secondary buttons.
- List images: one aspect ratio (`aspect-ratio` + `object-fit: cover`), never stretched.
- Design empty, loading and error states. Motion 150–250ms ease-out, with a purpose.

## Never the generic AI look
- Remove before adding; every element earns its place.
- No purple/indigo gradients, glassmorphism, neon glows, gradient text, random blobs, emoji as icons or bullets.
- No stock "hero + three cards + testimonial + CTA" unless the content calls for it; not everything centred; no giant soft-shadow cards everywhere.

## Check
Squint test (hierarchy reads blurred); long titles, no image and empty lists still look right.
