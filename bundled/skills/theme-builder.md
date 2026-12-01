---
name: theme-builder
description: How to build RustPress themes the right way: brief first, design tokens and typography before templates, option-driven and linked by ID, accessible (WCAG 2.2 AA) on mobile and desktop, search- and agent-readable, fast, with consistent icons; presentation only (features belong in plugins, required plugins declared). Load before creating or changing any theme.
---
# Theme builder

## Order of work (never skip a step)
1. **Requirements, from the owner (never decided by you).** Read site_overview, the content and
   Settings, then ask_owner with one brief (`questions`, recommended options where sensible): what the
   site is for and its goals, who it serves, the tone (2–3 adjectives), brand colours and fonts,
   sites they like and dislike, a logo and icon (Settings › General; offer to make them), the pages
   and sections it needs, calls to action, languages, and for search and AI assistants the
   organization or person behind it, profiles elsewhere and a one-sentence summary (Settings › SEO,
   used for JSON-LD and llms.txt). Then write a one-screen spec (goal, audience, pages, sections,
   options, acceptance criteria) and ask the owner to confirm it. Fill Settings › SEO with the
   answers. Only when the owner says to decide yourself: choose, and list your assumptions.
   **Identity too (before create_project):** only for this site, or reusable on other sites? Then
   name, slug, author, author URL, description, licence. A reusable theme never carries this site's
   name; offer to brainstorm 3–5 names. Suggest defaults from what you remember about the owner.
2. **Design tokens before any template.** In `tailwind.css` `@theme` (or `:root` custom properties):
   colour roles (bg, surface, text, muted, border, accent, accent-contrast, focus, success, warning,
   danger) for light and dark, a type scale (modular, 1.2–1.333, fluid with clamp() for display
   sizes), font families (system stack or at most 2 self-hosted WOFF2 with `font-display: swap`),
   line heights, a 4/8 spacing scale, radii, one shadow scale, motion durations. Check every
   text/background pair for contrast (4.5:1 body, 3:1 large text and UI) before using it. Write the
   tokens and the type pairing (and why it suits this site) at the top of AGENTS.md.
3. **Layout and components** from tokens only: no raw hex values, pixel sizes or font names in
   templates. `parts/base.html` holds the document and `{% block main %}` (plugin templates extend
   it), header, navigation, footer.
4. **Templates** for every view (front page, posts, pages, archives, search, 404), with real
   content and the empty, long-title and no-image cases.
5. **Theme options** (`theme-options.json`) for everything an owner might change, then preview and
   check (below) before proposing it.

## Defaults (unless the owner says otherwise)
- Start from the Tailwind starter (create_project kind=theme). Tailwind v4 classes in templates; tokens in `tailwind.css` `@theme`; compiled CSS, never a CDN script.
- Every theme ships `theme-options.json` (Appearance › Theme Options, live preview). Anything an owner might want to change is an option: logo, colours, hero/intro copy, images, buttons, section toggles, footer text and links, social links, layout choices (select), counts.
- Images are `image` options (owner picks from the Media Library) or come from posts (featured images). Never hard-code image URLs or bundle stock photos. Always a graceful fallback when empty (hide the block, show title text).
- Content comes from the site: posts, pages, menus (`nav`), categories, site name/description, options. No hard-coded marketing copy, lorem ipsum, fake testimonials, fake stats or invented company facts. Template text is limited to UI labels ("Search", "Older posts").
- Repeating structures (features, links, team, FAQ) are `repeater` options or real content, never copy-pasted markup.

## Themes present; plugins do
A theme is the look of a site: layout, typography, colour, templates. Anything that should survive
a theme change is a plugin's job, so switching themes never loses content or features.
- **Never in a theme:** content types, taxonomies, custom fields that store data, shortcodes or
  blocks people put in content, forms that save or send, SEO or analytics code, payments. Propose a
  small plugin for those (and ask the owner) instead.
- **Plugin features the theme styles:** if the design needs one (a shop, events, bookings), check
  whether a plugin provides it (list_plugins) and style its markup and templates; declare it only
  when the theme truly can't work without it: `Requires Plugins: shop-core` in `style.css` (and
  `Requires RustPress: 0.1.4` when needed). RustPress then won't activate the theme until it's there.
  Optional ones are checked in templates and hidden when absent; a missing plugin never breaks a page.
- **Loose coupling:** templates use the core's data (`posts`, `nav`, `options`, `site`) and a
  plugin's documented template data or blocks only; never its tables, options or private classes.
- **Reusable:** no site-specific copy, addresses or IDs in templates (theme options and the site's
  content instead); a child theme changes only what it contains.

## theme-options.json
`{"sections":[{"id","title","description","fields":[{"id","type","label","help","default"}]}]}`.
Types: text, textarea, richtext, url, number, color, toggle (`text` = checkbox label), select (`options` {value: label}), image, file (any media item), page / post (one item; `post_type` for other types), link, repeater (`fields`, `item` = singular name).
Templates: `options.<id>`; images → `{url, alt, width, height, srcset, sizes, thumbnail, medium, medium_large, large}`; file → `{id, url, title, mime}`; page/post → `{id, url, title}`; colours/numbers also as CSS variables `--opt-<id>` (tie Tailwind tokens to them: `--color-accent: var(--opt-accent, <fallback>)`).
Check values before using: `{% if options.hero_image %}`, `{% if options.cta.url %}`.

Links to the site's own pages, posts, categories or media are never typed addresses. Use a `link` option (the owner picks a page, post, category, media file, the home page, or "Custom address" for other sites), a `page`/`post` option, or the menus (`nav`). They store what they point at, so the address follows when a slug, the permalink structure or the media location changes. Templates get `options.cta` → `{text, url, new_tab, target, title, broken}` (`text` falls back to the page's title; `broken` when what it pointed at was deleted or unpublished: hide the link then). Never hard-code `/about/`, `/shop/` or `/rp-content/uploads/…` in templates or option defaults; for a link default leave the target empty so the owner chooses.

## Performance first
- Once installed, `time_request` the home page, a post, an archive and any page with heavy
  sections: under 200 ms uncached. Slower: find what costs it (a loop running a query per item,
  huge menus or option lookups in a loop) and fix it.
- No JS unless a feature needs it; when needed, small, `defer`, progressive enhancement.
- Responsive images: `srcset`/`sizes` from the context, width/height always, `loading="lazy"` except the first large image (`fetchpriority="high"`).
- System font stack or at most 2 self-hosted WOFF2 files. No icon fonts; inline SVG for the few icons needed.
- One compiled stylesheet; keep it small (no unused component libraries).

## Accessible on every device (WCAG 2.2 AA, load the accessibility skill)
- Sticky or fixed headers and bars pinned to the top use
  `top: var(--wp-admin--admin-bar--height, 0px)`, so signed-in users' toolbar never covers them.
- Mobile first; check 360, 768, 1024, 1440 wide and at 200% zoom: no horizontal scroll, nothing cut off.
  Look at each with screenshot_preview, not only the HTML.
- When one layout can't serve every size without compromise (wide tables, mega menus, filters,
  comparison grids), build a variant per size: cards or an accordion on phones, the full layout on
  desktop, switched by breakpoint. Never squeeze a desktop component onto a phone.
- Every control is styled from the tokens: buttons (primary, secondary, ghost; hover, focus-visible,
  active, disabled), inputs, selects, checkboxes. A bare browser-default `<button>` or `<input>`
  anywhere, including plugin output the theme wraps, is a bug.
- `<html lang>`, a skip link to `<main id="main">`, landmarks (`header`, `nav aria-label`, `main`,
  `footer`), one h1, headings in order, lists for lists.
- Keyboard: everything reachable and usable with Tab/Enter/Escape in a sensible order; menus and
  dialogs trap and return focus; a visible focus ring from the `focus` token (never `outline: none`
  without a replacement).
- Targets at least 24×24 px (44×44 for main actions); spacing so they don't touch.
- Text contrast 4.5:1, large text and controls 3:1; never colour alone for meaning.
- Images: `alt` (empty for decoration), width/height; icons `aria-hidden="true"` next to text, or a
  label when they stand alone.
- Forms: visible `<label>`s, `autocomplete`, errors in text next to the field and announced.
- Motion: respects `prefers-reduced-motion`; nothing flashes; no autoplaying sound.

## Every language and direction
- `<html lang="{{ site.lang }}" dir="{{ site.dir }}">` in the base layout. `is_rtl` (and
  `site.rtl`) is true for Arabic, Hebrew, Persian, Urdu and other right-to-left languages.
- Write direction-neutral CSS so the theme flips by itself: logical properties
  (`margin-inline-start`, `padding-inline-end`, `inset-inline-start`, `border-inline-start`,
  `text-align: start`) and in Tailwind `ms-`/`me-`/`ps-`/`pe-`/`start-`/`end-`/`text-start`,
  never `ml-`/`left-`/`text-left`. Icons that point (arrows, chevrons) flip with `rtl:-scale-x-100`
  or `[dir=rtl] .icon { transform: scaleX(-1) }`. Anything that can't be logical goes in `rtl.css`,
  which loads after the theme's styles on right-to-left sites.
- Every piece of text the theme writes (buttons, labels, "Read more", headings it adds) through
  `{{ __("Read more") }}`; the theme's slug is its text domain. Translations live in
  `languages/<theme-slug>-<locale>.json`. Test a page with `propose_settings` WPLANG `ar` only when
  the owner asks; otherwise check the CSS uses logical properties.

## Read well by search engines and AI agents
- The core prints descriptions, link previews, JSON-LD, robots and llms.txt; never add your own.
- Text is plain characters, never HTML entities (’ ' & —, not &#39; &amp; &rsquo;), in templates'
  `{{ }}` strings, theme-options.json defaults and content: templates escape once for you, and an
  entity shows up literally in pages, titles, share previews and addresses.
- Meaningful, stable HTML: real `<a href>` links and `<button>`s with visible text, `<time
  datetime>`, `<article>`, `<nav aria-label>`, `<figure>`/`<figcaption>`, tables with headers.
- Everything important is in the HTML, not only drawn by scripts; buttons and links say what they
  do ("Read the 2026 report", not "Click here"); one URL per piece of content.
- Breadcrumbs as `<nav aria-label="Breadcrumb">` with an ordered list on deep pages.

## Animation (when the owner wants motion)
- If the owner only asks for "animations", choose the lightest thing that does the job:
  1. **CSS first**: reusable keyframes and utility classes built on the motion tokens (durations,
     easing) for fades, slides, reveals, hovers and loaders; `transform` and `opacity` only.
  2. **Alpine.js** (already in the starter) for motion tied to state: `x-transition` for menus,
     dialogs, accordions and tabs, `x-intersect` to reveal sections as they scroll into view.
  3. **A library only when the owner names one** (GSAP, Motion, Lottie…) or the effect truly needs a
     timeline, scroll-scrubbing or path morphing; say why before adding it. Install it as a theme
     asset (no CDN at runtime), load it `defer` and only on the pages that use it, check its
     licence, and record it in AGENTS.md.
- Always: `@media (prefers-reduced-motion: reduce)` turns motion off (content still appears), no
  layout shift, nothing that blocks reading or input, 150–400 ms for UI, nothing that loops forever
  near text, no flashing more than 3 times a second.

## Icons and graphics
- One icon set for the whole theme: the bundled Lucide set (find_icons, get_icon; ISC) or Tabler
  (MIT) / Heroicons (MIT), copied as inline SVG into a `parts/icons.html` macro (`viewBox="0 0 24 24"`, `stroke="currentColor"`, one stroke
  width, `aria-hidden="true"`), noting the set and its licence in AGENTS.md. Never icon fonts, never
  emoji as icons, never mixed sets.
- An icon the set lacks is drawn to match: same 24 grid, stroke width, caps and joins, 2 px padding.
- Illustrations and decorative graphics are SVG (small, themeable with tokens); photos come from the
  media library. Never hot-link images from other sites.
- Graphics the site needs as images (social share image 1200×630, a site icon 512×512, a hero
  illustration) are drawn as SVG from the design tokens and saved with make_image (png or webp, or
  the cleaned svg); set the site icon and logo in Settings › General when the owner agrees.

## Never (the generic AI look)
- Purple/indigo/blue-violet gradients, glassmorphism, neon glows, gradient text, random blobs.
- Inter/Poppins/Montserrat by default for everything; pick type that suits the site, or the system stack.
- Emoji as icons or bullets; em dashes in copy (use commas, colons or periods); "Elevate/Unlock/Seamless/Supercharge" copy.
- Stock "hero + three feature cards + testimonial + CTA" layout when the content doesn't call for it; centred everything; giant rounded cards with soft shadows everywhere.
- Derive palette and layout from the site's purpose and existing content; restraint, hierarchy and whitespace (load design-taste).

## Deliver
- AGENTS.md lists every option and which template uses it.
- preview_theme the home page, a post, a page, search and 404; check_project; then propose_install.
- screenshot_preview the key pages (desktop and ~390px mobile) and actually look: spacing, hierarchy, overflow, contrast, broken images. Fix what looks off before proposing. (Falls back to text when the server has no browser.)
