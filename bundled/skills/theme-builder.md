---
name: theme-builder
description: Theme work: where content, images and fonts go, brief, tokens, theme options, links by ID, presentation only, RTL, motion, icons, licence.
---
# Theme builder

Template syntax, hierarchy, context variables, SEO output: rustpress_docs `themes`.

## Where content goes (default; the owner may change it)
- **One page's content** (hero, sections, features, FAQ, CTAs, their text and images): blocks in that page, editable in the block editor. A section is a layout block with a `className` styled by the theme's CSS (rustpress_docs `content` › Designed sections); the editor canvas loads that CSS. Every heading, text, image, button and list is its own core block, so the owner edits each in place; never Custom HTML (`wp:html`) for content (create_draft reports any). Icons and decoration: theme CSS on the className, or an image block. Never theme options or template HTML for one page's content.
- **Ready-made sections the owner adds to any page** (hero, features, pricing, CTA): `patterns/<name>.html` (› Sections), picked from the editor's insert menu. Never README steps to paste markup.
- **Theme options**: only what is site-wide or repeats on several pages: logo, colours, header CTA, footer text and links, social links, contact details, layout choices (select), counts.
- **Templates and parts**: layout and chrome only (header, footer, navigation, wrappers, archives, 404).
- **Repeated items** (blog, products, team, case studies): posts or a content type (a plugin).
- **Images**: site-specific ones (photos, products, this site's logo and hero) in the media library, used by ID in blocks, featured images or `image` options. Images that belong to a reusable theme's design (icons, backgrounds, textures, default illustrations, section images) in its `assets/`. Never remote URLs. Missing: hide the block or show title text.
- **Fonts**: self-hosted (`add_font` for Google; web-performance › Fonts). Never a font CDN.

## Order of work (no skipped steps)
1. **Brief**: after site_overview, content and Settings, one ask_owner of at most 10 questions (more are dropped: group related topics, e.g. identity in one, colours, fonts and logo in one, or ask in two rounds; recommended options): purpose and goals, audience, tone (2–3 adjectives), brand colours and fonts, sites they like and dislike, logo and icon (Settings › General; offer to make them), pages and sections, calls to action, languages, demos to ship with a reusable theme (› Demos); for search and AI assistants: the organization or person behind it, profiles elsewhere, a one-sentence summary. Put those in Settings › SEO (feeds JSON-LD and llms.txt). One-screen spec (goal, audience, pages, sections, options, acceptance criteria), owner-confirmed.
2. **Design tokens** in `tailwind.css` `@theme` (or `:root` custom properties):
   - colour roles, light and dark: bg, surface, text, muted, border, accent, accent-contrast, focus, success, warning, danger
   - type scale (fluid `clamp()` for display sizes), font families (system stack or at most 2 self-hosted), line heights, 4/8 spacing scale, radii, one shadow scale, motion durations (values: design-taste)
   - check contrast of every text/background pair before use
   - top of AGENTS.md: tokens and type pairing, and why they suit this site.
3. **Layout and components** from tokens only: no raw hex, pixel sizes or font names in templates. `parts/base.html`: document, header, navigation, footer, `{% block main %}`. Theme options (› theme-options.json) for everything the owner may change, before the templates that read `options.*`.
4. **Templates** for every view (front page, posts, pages, archives, search, 404); test real content and empty, long-title, no-image cases.
   - **Responsive images** (the core makes sizes on upload; the browser picks one): every image a template prints from `post.featured_image` or an `image` option gets `src` = `.large` (else `.url`), `srcset` and `width`/`height` from the object (`site.logo` has only `url`, `alt`, `width`, `height`: no srcset), and `sizes` = its real shown width, never the default (full-bleed hero `100vw`; 3-column card `(min-width: 1024px) 33vw, (min-width: 640px) 50vw, 100vw`; content column `(min-width: 760px) 720px, 100vw`). Cropped slots: `aspect-ratio` + `object-fit: cover`. `loading="lazy" decoding="async"` below the fold; the LCP image `fetchpriority="high"`, never lazy. No `srcset` (SVG, GIF, a small image): plain with width/height. Image blocks in content get all of this from the core: add nothing, but give `style.css` `Content Width:` and `Wide Width:` (px, the content column and wide blocks) so their `sizes` fit. Photos only from the media library (theme `assets/` and URLs have no sizes).
5. **Sections** (`patterns/`, › Sections): each designed block from the spec the owner may want on more pages; check_project until none is left out.
6. **Check and install**: Deliver's checks, then propose_install with activate; the owner approves.
7. **Demos** (reusable themes, when the owner wants them; › Demos): on the installed, active theme (Appearance › Demos lists only its demos), propose_theme_options for the demo's values, then its content and save_demo; propose_install again to ship it.

## Defaults (unless the owner says otherwise)
- Tailwind v4 classes (starter); compiled CSS, never a CDN script.
- **Roomy layout** on every device (responsive-layout › Width): the starter's `frame`, never a narrow fixed column; restyled plugin pages (shop, cart, checkout, account) too.
- App-like page changes: the core already fetches pages ahead on hover. Add `@view-transition { navigation: auto; }` and `view-transition-name` on lasting parts (header, a card image becoming the hero), inside `@media (prefers-reduced-motion: no-preference)`. No SPA framework or client-side router.
- More than page changes (something kept running across pages, a region updated in place, forms answered without a reload, live updates): load_skill turbo, after the owner agrees.
- Content from the site (posts, pages, `nav`, categories, site name/description, options). No lorem ipsum, fake testimonials or stats, invented company facts. Template text: UI labels only ("Search", "Older posts").
- Repeating structures: blocks or posts; `repeater` options only for site-wide lists (footer links, social); never copy-pasted markup.

## Themes present; plugins do
Whatever must survive a theme switch (content, features) is a plugin's job.
- **Never in a theme** (propose a small plugin, ask the owner): content types, taxonomies, data-storing custom fields, shortcodes or blocks used in content, forms that save or send, SEO or analytics code, payments.
- **Plugin features** (shop, events, bookings): find the plugin in site_overview, style its markup and templates. Declare it only if the theme can't work without it: `Requires Plugins: shop-core` in `style.css` (plus `Requires RustPress: <version from site_overview>` when needed); the theme then won't activate without it. Optional plugins: checked in templates, hidden when absent; never a broken page.
- **Restyle a plugin's markup** (cart, checkout, account, product parts): copy its `templates/<file>` to `templates/plugins/<plugin-slug>/<file>` (child before parent; parts too; only files the plugin ships), keep its variables. Whole-page ones (`single-product.html`): same name in `templates/`.
- **Loose coupling:** core data (`posts`, `nav`, `options`, `site`) and plugins' documented template data or blocks only; never their tables, options or private classes.
- **Blocks in templates:** `{{ block("acme/card", title="Hi") }}`, `{% call block("acme/box") %}inner{% endcall %}`: renders as in content; unknown or wrong attributes are template errors; dynamic blocks only (core/archives, categories, latest-posts, navigation, search, plugin blocks); max 200 calls a page, 8 deep. Optional plugin's block: wrap in `{% if block_exists("acme/card") %}`, never a broken page.
- **Sign-out link:** `{{ wp_logout_url("/my-account/") }}` (signed, no confirmation screen; back to that page).
- **Static copy** (Tools › Static publishing, `rp export`): only files linked from pages (`href`, `src`, `srcset`, CSS `url()`) are copied; files a script loads by itself (imports, fetched JSON, fonts from JS) are missing: link them or inline them. Search, comments and forms don't work there (the publish screen warns the owner); never the only way to reach content.
- **Block editor canvas:** copies the single template's stylesheets, `<html>`/`<body>` classes and the elements around `{{ post.content|safe }}` (id, class, style, lang, dir only; no scripts). Put the content in its own wrapper (`<div class="entry-content">`), style blocks through that wrapper and CSS, not JS. Style `.alignwide` and `.alignfull` (plugin blocks get them too); `theme.json` `settings.layout.contentSize`/`wideSize` set the plain canvas widths.
- **Reusable:** no site-specific copy, addresses or IDs in templates; a child theme changes only what it contains.

## Sections
`patterns/<name>.html`: name of letters, digits, `-`, `_`; directly in `patterns/` (no subfolders or links). A child theme's file replaces the parent's of the same name.
```
<!--
Title: Hero with image
Keywords: hero, banner
Category: Hero
Description: Big heading, text and a button over an image.
-->
<!-- wp:group {"className":"hero"} --> … <!-- /wp:group -->
```
- `Title` required. Editor search reads Title, Keywords, Category and Description.
- Body: block markup as for one page's content (above), styled by the theme's CSS classes. Filled in: `{{ theme_url }}` (the folder the file is in, as in templates: `{{ theme_url }}assets/hero.webp`), `{{ site.home }}`, `{{ year }}`; no other template code or `options.*`.
- Starter text says what goes there ("Say what you do in one line"); Defaults apply (no fake facts). Images: placeholders from `assets/` the owner replaces.
- Inserted as the page's own blocks, saved through the normal content filtering (no scripts). Changing the file later leaves pages that used it as they are.
- Limits: 64 KB a file, 200 sections, 1 MB together. check_project reports files the editor leaves out and template code in them.
- Not offered while a workspace theme is previewed; the owner sees them after install.

## Demos
Sample sites a reusable theme ships in `demos/<name>/`; owners import one at Appearance › Demos (preview first; their own front page, menus, options, widgets and title stay unless they choose to replace them). Per demo:
1. Content on this site (the owner agrees; proposals as usual): neutral sample pages, posts and plugin items (Defaults: no real people, reviews or claims), images in the media library that may be redistributed, menus in theme locations, widgets, theme option values.
2. save_demo (`types` for plugin content such as `product`, with `requires`): copies those, their media, the front and posts page, and title, tagline, posts per page and date formats.
3. Its picture: take_listing_screenshot with `demo`; check_project until no demo finding.
- Plugin content goes along only as post types, terms and meta (data-access › Storage). Plugins it needs go in `requires`: owners get Install buttons.
- Limits: 12 demos; each 500 items, 150 media files, 60 MB.

## theme-options.json
Themes add no admin screens: the core draws these options in the admin design system. The theme's front end uses its own tokens, never the admin's `--rp-` ones.
`{"sections":[{"id","title","description","fields":[{"id","type","label","help","default"}]}]}`
- Types: text, textarea, richtext, url, number, color, toggle (`text` = checkbox label), select (`options` {value: label}), image, file (any media item), page / post (one item; `post_type` for other types), link, repeater (`fields`, `item` = singular name).
- Templates read `options.<id>`: image = `{url, alt, width, height, srcset, sizes, thumbnail, medium, medium_large, large}`; file = `{id, url, title, mime}`; page/post = `{id, url, title}`; colours/numbers also as CSS variables `--opt-<id>` (tie tokens to them: `--color-accent: var(--opt-accent, <fallback>)`).
- Check before use: `{% if options.hero_image %}`, `{% if options.cta.url %}`.

**Own pages, posts, categories, media: never typed addresses.** Use a `link` option (page, post, category, media file, home, or "Custom address" for other sites), a `page`/`post` option, or `nav`; they store the target, so slug, permalink and media moves follow. `options.cta` = `{text, url, new_tab, target, title, broken}` (`text` falls back to the page title; `broken` when the target was deleted or unpublished: hide the link). Never hard-code `/about/`, `/shop/` or `/rp-content/uploads/…` in templates or defaults; a link default leaves the target empty.

## Performance
- Page weight, scripts, images, hooks: web-performance. Measure home, a post, an archive and heavy pages per data-access › Definition of done (usual theme causes: a query per item, huge menus, option lookups in a loop).
- No service workers (the core's app mode does that); never frame or fetch admin screens.

## Theme-specific accessibility (rest: accessibility)
- Controls styled from tokens: buttons (primary, secondary, ghost), inputs, selects, checkboxes, including wrapped plugin output. Focus ring from the `focus` token. Skip link to `<main id="content">` (as in the starter).

## Every language and direction
- Base layout: `<html lang="{{ site.lang }}" dir="{{ site.dir }}">`. `is_rtl` (and `site.rtl`) is true for Arabic, Hebrew, Persian, Urdu and other right-to-left languages.
- Direction-neutral CSS: logical properties (`margin-inline-start`, `padding-inline-end`, `inset-inline-start`, `border-inline-start`, `text-align: start`); Tailwind `ms-`/`me-`/`ps-`/`pe-`/`start-`/`end-`/`text-start`, never `ml-`/`left-`/`text-left`. Pointing icons (arrows, chevrons) flip with `rtl:-scale-x-100` or `[dir=rtl] .icon { transform: scaleX(-1) }`. What can't be logical goes in `rtl.css` (loads after the theme's styles on RTL sites).
- Theme-written text (buttons, labels, added headings) via `{{ __("Read more") }}`; text domain = theme slug; translations in `languages/<theme-slug>-<locale>.json`. Test via propose_settings WPLANG `ar` only when the owner asks.

## Readable by search engines and AI agents
Beyond the semantics in the themes docs: `<figure>`/`<figcaption>`; tables with headers; links and buttons with visible text saying what they do ("Read the 2026 report", not "Click here"); important content in the HTML, not only script-drawn; one URL per piece of content; breadcrumbs on deep pages as `<nav aria-label="Breadcrumb">` + ordered list.

## Animation (when the owner wants motion)
Lightest option that does the job:
1. **CSS**: reusable keyframes/utilities on the motion tokens (fades, slides, reveals, hovers, loaders); `transform` and `opacity` only.
2. **Alpine.js** (in the starter) for state-tied motion: `x-transition` for menus, dialogs, accordions, tabs; `x-intersect` to reveal sections on scroll.
3. **A library** (GSAP, Motion, Lottie…) only when the owner names one or the effect needs a timeline, scroll-scrubbing or path morphing; say why first. Install as a theme asset (no runtime CDN), `defer`, only on pages that use it; check its licence; record it in AGENTS.md.

Always: `prefers-reduced-motion: reduce` turns motion off (content still appears); no layout shift; nothing blocking reading or input; UI 150–250 ms (design-taste); no endless loops near text; no flashing over 3 times a second.

## Icons and graphics
- One icon set per theme: bundled Lucide (find_icons, get_icon; ISC), or Tabler (MIT) / Heroicons (MIT). Copy as inline SVG into a `parts/icons.html` macro (`viewBox="0 0 24 24"`, `stroke="currentColor"`, one stroke width, `aria-hidden="true"`); note set and licence in AGENTS.md. Never icon fonts, emoji as icons, or mixed sets.
- Missing icon: draw to match (24 grid, stroke width, caps, joins, 2 px padding).
- Illustrations: small SVG using tokens.
- Share image 1200×630, site icon 512×512, hero illustration: SVG from the tokens, saved with make_image (png, webp or cleaned svg); site icon and logo set in Settings › General if the owner agrees.

## Deliver
- Licence as the owner chose (any, proprietary included, under RustPress's plugin and theme exception). A theme copied or ported from a GPL theme stays GPL; fonts, icons and libraries must allow the licence; never copy RustPress core source. Reusable themes ship a `LICENSE` file and credit third-party assets.
- AGENTS.md lists every option and the template that uses it.
- Done when: check_project has no error or high finding, and browse shows home, a post, a page, search and 404 at 390, 1280 and 1920 px (mobile menu open) with no console or request errors.
- In browse, really look (spacing, hierarchy, overflow, contrast, broken images), open the mobile menu, run a search, fix every console or request error. No browser on the server: screenshot_preview falls back to text.
- take_listing_screenshot (home, or the page that shows the theme best): Appearance › Themes card and directory picture. Look at it; retake if it shows nothing useful. More views (a post, the menu open, mobile): take_listing_screenshot with `n` 2–8; the directory shows them as a gallery.
- Icon: the owner's attached logo → use_attachment with `project` and `as: icon`; otherwise write `icon.svg` (square viewBox, bold simple mark in the theme's colours, no text). The directory build makes it 256x256.
- `README.md` for site owners: what it looks like, setup, theme options, sections (insert menu › Sections), demos (Appearance › Demos), required plugins, FAQ. Show the screenshots in it: `![Home page](screenshot.webp)`, `![Mobile menu](screenshots/2.webp)`.
- README is public (GitHub, search engines): title or first sentence says "RustPress theme" with the kind of site in a searcher's words (`# Harbor: a RustPress theme for cafés and restaurants`); Installation names RustPress (Appearance › Themes); Requirements: `RustPress <version> or later`. First mention links `[RustPress](https://rustpress.witsberry.com)` for readers new to it. Under the title, badges for GitHub: `[![Downloads](https://img.shields.io/github/downloads/<GitHub account>/<slug>/total)](https://github.com/<GitHub account>/<slug>/releases)` and `[![Release](https://img.shields.io/github/v/release/<GitHub account>/<slug>)](https://github.com/<GitHub account>/<slug>/releases/latest)` (the dashboard hides them). Once, plainly; no keyword lists; the theme description the same way (it becomes the GitHub description).
- Publishing to the directory (propose_directory_publish), first time: one ask_owner for the public links, defaults shown and recommended: author name (default: the theme's `Author`); a homepage people learn more on (their site, demo, shop page or a profile elsewhere; default: `https://github.com/<GitHub account>/<slug>`). Write them in style.css `Author`, `Theme URI`, `Author URI` before proposing; https only.
- `CHANGELOG.md`: `## <version>` then what changed for site owners, newest first; each publish's commit message and release notes come from it.
