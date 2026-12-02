---
name: accessibility
description: WCAG 2.2 AA checklist for front-end and admin markup: semantics, keyboard, contrast, forms, media, motion. Load for any markup.
---
# Accessibility (WCAG 2.2 AA)

## Structure
- `<html lang>`; landmarks `header`, `nav[aria-label]`, `main#content`, `footer`; one `h1`; headings never skip levels.
- Skip link to `#content`, first focusable element.
- Lists for lists, `button` for actions, `a[href]` for navigation; never a `div` with a click handler.

## Keyboard and focus
- Everything reachable and operable by keyboard (Tab/Enter/Escape), in visual order; no `tabindex` > 0.
- Visible focus, e.g. `:focus-visible { outline: 2px solid currentColor; outline-offset: 2px }`; never `outline: none` without a replacement.
- Menus/dialogs: Esc closes, focus returns to the trigger, focus trapped inside an open modal.

## Contrast and colour
- Text 4.5:1; large text and UI components 3:1. Never colour alone for meaning (add text or an icon).

## Images and media
- Informative `img`: meaningful `alt`; decorative: `alt=""`; width/height set.
- Icons beside text: `aria-hidden="true"`; icon-only buttons: `aria-label` on the button.
- Video: captions; no autoplay with sound; pause control for motion > 5s.

## Forms
- Every input has a visible `<label for>`; required marked in text, not only a coloured `*`.
- Errors in text next to the field, tied with `aria-describedby`, announced (`role="alert"`).
- Correct `type`/`autocomplete` (email, name, url).

## Motion and layout
- Respect `prefers-reduced-motion`; nothing flashes.
- Reflows at 320px width and 200% zoom without loss.
- Touch targets 44×44px (24×24 is the WCAG floor, e.g. inline links), spaced so they don't touch.

## Dynamic content
- Status updates `aria-live="polite"`; toggles `aria-expanded` + `aria-controls`; current page link `aria-current="page"`.
