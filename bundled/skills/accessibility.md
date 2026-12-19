---
name: accessibility
description: WCAG 2.2 AA for any markup: semantics, keyboard, contrast, forms, media, motion.
---
# Accessibility (WCAG 2.2 AA)

## Structure
- `<html lang>`; landmarks `header`, `nav[aria-label]`, `main#content`, `footer`; one `h1`; no skipped heading levels.
- Skip link to `#content` as the first focusable element.
- Lists for lists, `button` for actions, `a[href]` for navigation; never a clickable `div`.

## Keyboard and focus
- Everything works by keyboard (Tab, Enter, Escape) in visual order; no `tabindex` > 0.
- Visible focus (`:focus-visible { outline: 2px solid currentColor; outline-offset: 2px }`; themes: the `focus` token); never `outline: none` without a replacement.
- Menus and dialogs: Esc closes, focus returns to the trigger; an open modal traps focus.

## Contrast and colour
- Text 4.5:1; large text and UI parts 3:1. Never colour alone for meaning (add text or an icon).

## Images and media
- Informative `img`: meaningful `alt`; decorative: `alt=""`; width and height set.
- Icons beside text `aria-hidden="true"`; icon-only buttons get `aria-label`.
- Video: captions, no autoplay with sound, a pause control for motion over 5 s.

## Forms
- A visible `<label for>` on every input; required marked in text, not only a red `*`.
- Errors in text by the field, tied with `aria-describedby`, announced (`role="alert"`).
- Right `type` and `autocomplete` (email, name, url).

## Motion, layout, dynamic content
- Respect `prefers-reduced-motion`; nothing flashes.
- Reflows at 320 px and 200% zoom without loss. Touch targets 44×44 px (24×24 is the WCAG floor, e.g. inline links), not touching.
- Status updates `aria-live="polite"`; toggles `aria-expanded` + `aria-controls`; current page `aria-current="page"`.
