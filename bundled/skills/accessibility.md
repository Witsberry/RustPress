---
name: accessibility
description: WCAG 2.2 AA checklist for themes, templates and plugin output — semantics, keyboard, contrast, forms, media. Load for any front-end or admin markup.
---
# Accessibility (WCAG 2.2 AA)

## Structure
- Landmarks: `header`, `nav[aria-label]`, `main#content`, `footer`; one `h1` per page; headings never skip levels.
- Skip link to `#content` as first focusable element.
- Lists for lists, buttons for actions (`button`), links for navigation (`a[href]`). Never `div` with click handlers.

## Keyboard & focus
- Everything reachable and operable by keyboard, in visual order. No `tabindex` > 0.
- Visible focus: `:focus-visible { outline: 2px solid currentColor; outline-offset: 2px }`. Never `outline: none` without replacement.
- Menus/dialogs: Esc closes, focus returns to trigger, focus trapped inside open modal.

## Contrast & colour
- Text 4.5:1, large text/UI components 3:1. Never convey meaning by colour alone (add text/icon).

## Images & media
- Informative `img` → meaningful `alt`; decorative → `alt=""`. Icons in buttons → `aria-label` on button.
- Video: captions; no autoplay with sound; pause control for motion > 5s.

## Forms
- Every input has a `<label for>`; required marked in text, not only `*` colour; errors tied with `aria-describedby`, announced (`role="alert"`).
- Correct `type`/`autocomplete` (email, name, url).

## Motion & layout
- Respect `prefers-reduced-motion`. Content reflows at 320px width and 200% zoom without loss.
- Touch targets ≥ 24×24px (44 recommended).

## Dynamic content
- Status updates: `aria-live="polite"`. Toggles: `aria-expanded`, `aria-controls`. Current page link: `aria-current="page"`.
