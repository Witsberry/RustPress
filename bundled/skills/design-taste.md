---
name: design-taste
description: Visual design judgment: hierarchy, type, spacing, colour, restraint, no generic AI look. Load before designing or restyling anything visible.
---
# Design taste

Goal: calm, confident, specific to this site. Derive palette and layout from the site's purpose and existing content.
The admin (core and plugin screens) uses the shared admin design system instead (`rustpress_docs` topic `design`); this skill is for the site front end, where the owner's brand rules.

## Hierarchy
- One focal point per screen; size/weight/colour follow what should be seen first, second, third.
- Max 3 text sizes per component. Headings carry structure, not decoration.
- Proximity: related items close, sections far apart (section gap ≥ 2× element gap).

## Type
- 1–2 families suited to the site, or the system stack; not Inter/Poppins/Montserrat by default.
- Body 16–20px, line-height 1.5–1.7, measure 60–75 characters (`max-width: 65ch`).
- Modular scale 1.2–1.333. Headings line-height 1.1–1.25; slight negative letter-spacing on large display text only.
- Real marks: “ ” ’ … ; no ALL CAPS paragraphs; caps labels get +0.05em tracking.

## Spacing
- One 4/8 scale (4 8 12 16 24 32 48 64 96); no arbitrary values.
- Whitespace over borders and boxes; remove a divider before adding one.

## Colour
- Neutral base + one accent (+ optional secondary). Accent marks action/emphasis only, ≤10% of the surface.
- Near-black on off-white, not pure #000 on #fff.
- Colours as CSS variables; hover/active derived from the same hue.
- Dark mode: lower saturation, surfaces raised in lightness steps, never invert images.

## Components
- One radius (0, 4, 8 or 12px) and one shadow style. Clear primary vs secondary buttons.
- List images: consistent aspect ratio (`aspect-ratio` + `object-fit: cover`), never stretched.
- Design empty, loading and error states.
- Motion: 150–250ms ease-out, purposeful.

## Restraint: never the generic AI look
- Remove before adding; every element earns its place.
- No purple/indigo/blue-violet gradients, glassmorphism, neon glows, gradient text, random blobs, emoji as icons or bullets.
- No stock "hero + three feature cards + testimonial + CTA" unless the content calls for it, no centred everything, no giant rounded soft-shadow cards everywhere.

## Check
Squint test (hierarchy reads blurred); long titles, no image, empty lists still look right.
