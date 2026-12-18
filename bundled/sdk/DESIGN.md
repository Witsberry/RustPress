# RustPress admin design system

Every admin screen, the core's and plugins', looks and behaves the same: calm, readable, safe.
The admin stylesheet is on every admin page; plugins use its **WordPress class names** and its
**`--rp-` tokens**, and add nothing else. The site's front end is the owner's brand: themes keep
their own palette. Only the admin is uniform.

Easiest path: declared settings pages (`addSettingsPage`, `sections`), meta boxes and dashboard
widgets are drawn by the core and get all of this for free. Hand-written screens follow the rules below.
`check_project` warns about raw colours, own fonts/radii/shadows, fixed widths over 320px, `nowrap`
text and outside stylesheets in a plugin's admin files (`admin/` folder, `admin*` names, assets with
`"where": ["admin"]`, stylesheets enqueued in `admin_enqueue_scripts`).

## Tokens
Use `var(--rp-…)`; never a raw colour, font, radius or shadow. Dark mode and the user's colour
scheme (Users › Profile: Rust, Teal, Ocean, Plum, Graphite) change the values, not the names, so a
screen built on tokens follows both. Never hard-code the orange: it is only the default accent.

| Token | Light (Rust) | Use |
|---|---|---|
| `--rp-canvas` | #f6f5f4 | page background |
| `--rp-surface` | #fff | boxes, tables, fields |
| `--rp-surface-2` | #faf9f8 | table headers, box footers, quiet panels |
| `--rp-hover` | #f3f0ed | hover rows, neutral pills |
| `--rp-border` | #e4e0dc | hairlines between and around things (`--rp-line` = 1px solid) |
| `--rp-border-strong` | #cfc8c2 | secondary button borders, dashed drop zones |
| `--rp-field-border` | #8c857f | form field borders (3:1) |
| `--rp-text` / `-strong` / `-muted` | #2d2926 / #1c1917 / #625b55 | body / headings, titles / help, meta |
| `--rp-accent` | #a84a1e | primary buttons, links, current item, focus. Nothing else |
| `--rp-accent-hover` / `-active` | #8f3f1a / #8f2e08 | their hover and pressed states |
| `--rp-accent-tint` / `-border` | #fbf3ee / #e9cdbd | selected rows, current tab backgrounds |
| `--rp-text-on-accent` | #fff (dark mode: near-black) | text on accent backgrounds |
| `--rp-success` / `-tint` / `-border` | #2e6b3c … | saved, live, active |
| `--rp-warning` / `-tint` / `-border` | #6e5300 … (ochre) | pending, needs attention |
| `--rp-error` / `-tint` / `-border` | #a3263a … (crimson) | failed, destructive links |
| `--rp-info` / `-tint` / `-border` | = accent | information notices |
| `--rp-focus` | = accent | focus rings |
| `--rp-font` / `--rp-font-mono` | system stack / ui-monospace | all text / code |
| `--rp-text-sm` `-md` `-lg` `-xl` | 12 / 13 / 14 / 22px | meta / body / titles, emphasis / page title |
| `--rp-leading` / `-tight` | 1.5 / 1.25 | body / headings |
| `--rp-weight` `-medium` `-bold` | 400 / 500 / 600 | |
| `--rp-space-1` … `-7` | 4 8 12 16 24 32 48px | all gaps, padding, margins |
| `--rp-radius` / `-pill` | 4px / 999px | everything / pills and counts |
| `--rp-shadow` | soft | popovers, menus, dialogs only |
| `--rp-control-h` / `-sm` / `-touch` | 32 / 24 / 44px | buttons and fields |
| `--rp-duration` / `--rp-ease` | .16s / ease-out | hover and colour changes |
| `--rp-z-menu` `-bar` `-flyout` `-popover` `-toast` `-modal` | | stacking |

Breakpoints (media queries can't read variables): **782px** mobile admin (menu drawer, stacked
tables, labels above fields), **960px** one column, **600px** small phones; `(pointer: coarse)` touch.

## Components (WordPress class names)
```html
<div class="wrap"><h1 class="wp-heading-inline">Bookings</h1> <a class="page-title-action" href="…">Add New</a><hr class="wp-header-end">
<div class="notice notice-success"><p>Booking saved.</p></div>      <!-- -info -warning -error: tint, bar and icon -->
<button class="button button-primary">Save Changes</button> <button class="button">Preview</button> <a class="button-link-delete" href="…">Delete</a>
<span class="rp-pill rp-pill-success">Confirmed</span>             <!-- -warning -error -info; plain .rp-pill = neutral -->
<table class="form-table"><tr><th><label for="x">Name</label></th><td><input id="x" class="regular-text"><p class="description">Shown on the invoice.</p></td></tr></table>
<table class="wp-list-table widefat"><thead><tr><th class="column-primary">Guest</th><th>Date</th></tr></thead>
  <tbody><tr><td class="column-primary"><strong><a class="row-title" href="…">Ana</a></strong>
    <div class="row-actions"><span class="edit"><a href="…">Edit</a> | </span><span class="trash"><a href="…">Trash</a></span></div></td>
    <td data-colname="Date">12 May</td></tr></tbody></table>
<div class="postbox"><div class="postbox-header"><h2 class="hndle">Summary</h2></div><div class="inside">…</div></div>
<nav class="nav-tab-wrapper"><a class="nav-tab nav-tab-active" href="…">General</a><a class="nav-tab" href="…">Emails</a></nav>
<div class="rp-empty"><h2>No bookings yet</h2><p>Bookings appear here when guests reserve a table.</p><a class="button button-primary" href="…">Add a booking</a></div>
```
Also: `.subsubsub` views, `.tablenav` + `.search-box`, `.large-text`, `.small-text`, `.button-small`,
`.description`, `.widefat`, `.screen-reader-text`. Own layout classes are slug-prefixed and use tokens.

## Do / don't
- Colour means something: accent for action and current state (≤10% of a screen); green saved/live, ochre pending, red failed. Everything else neutral.
- Destructive actions (delete, trash, deactivate, remove) are red **text links** (`button-link-delete`, `row-actions .trash`), away from the primary button. Never a big red button. Confirmations say what happens: "Delete 3 bookings? This can't be undone."
- Show state: "Saved" after saving, a pill for each status, an unsaved-changes cue on forms that save later.
- Errors and warnings: a notice with plain words and what to do next; tints, not alarm blocks.
- No layout shift: hover and focus never change size, weight or position.
- One primary button per screen. Boxes have a 1px border, no shadow.
- No gradients, glows, glass, emoji as icons, decorative illustrations, extra fonts or CSS frameworks in the admin. Icons: the core's Lucide set (`find_icons`).

## Accessibility
- Text 4.5:1, controls and focus 3:1 (the tokens meet this in every scheme, light and dark; a core test checks).
- Never colour alone: a pill or notice always has words, links in text are underlined.
- Focus is always visible (`:focus-visible` uses `--rp-focus`); never `outline: none` without a replacement.
- Every field has a `<label>`; help in `.description`, errors in text next to the field.

## Responsive and touch (every screen)
- Works from 320px to wide screens with **no sideways page scroll**.
- Below 782px: list tables stack (primary column full width; other cells as lines under it, labelled by `data-colname`; in tables of 5+ columns only cells with `data-colname` show); other tables scroll inside their own box (`.widefat`); `.form-table` puts labels above fields; fields are full width with 16px text (no zoom on phones).
- No fixed widths over 320px (`max-width`, `%`, `min(100%, …)`, grids with `minmax(min(20rem,100%),1fr)`); no `white-space: nowrap` on text; long names and addresses wrap (`overflow-wrap: anywhere`); images `max-width: 100%`.
- Touch: targets 44×44px (`--rp-control-h-touch`), nothing only on hover (row actions show on touch), checkboxes and radios clickable through their label.
- Dialogs and dropdowns fit the screen; sticky bars respect `env(safe-area-inset-*)`.

## Dark mode and right-to-left
- Dark mode follows the system (`prefers-color-scheme`) unless the user picks Light or Dark in Users › Profile › Appearance; tokens handle both. Don't add your own dark rules (`prefers-color-scheme` in a plugin's CSS ignores that choice).
- Right-to-left languages: use logical properties (`margin-inline-start`, `padding-inline-end`, `inset-inline-start`, `text-align: start`). The core mirrors physical `left`/`right` for you, but logical properties are clearer.
