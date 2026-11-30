---
name: theme-builder
description: How to build RustPress themes that owners can run themselves: dynamic, option-driven, reusable, fast and responsive, with no generic AI look. Load before creating or changing any theme.
---
# Theme builder

## Defaults (unless the owner says otherwise)
- Start from the Tailwind starter (create_project kind=theme). Tailwind v4 classes in templates; tokens in `tailwind.css` `@theme`; compiled CSS, never a CDN script.
- Every theme ships `theme-options.json` (Appearance › Theme Options, live preview). Anything an owner might want to change is an option: logo, colours, hero/intro copy, images, buttons, section toggles, footer text and links, social links, layout choices (select), counts.
- Images are `image` options (owner picks from the Media Library) or come from posts (featured images). Never hard-code image URLs or bundle stock photos. Always a graceful fallback when empty (hide the block, show title text).
- Content comes from the site: posts, pages, menus (`nav`), categories, site name/description, options. No hard-coded marketing copy, lorem ipsum, fake testimonials, fake stats or invented company facts. Template text is limited to UI labels ("Search", "Older posts").
- Repeating structures (features, links, team, FAQ) are `repeater` options or real content, never copy-pasted markup.

## theme-options.json
`{"sections":[{"id","title","description","fields":[{"id","type","label","help","default"}]}]}`.
Types: text, textarea, richtext, url, number, color, toggle (`text` = checkbox label), select (`options` {value: label}), image, file (any media item), page / post (one item; `post_type` for other types), link, repeater (`fields`, `item` = singular name).
Templates: `options.<id>`; images → `{url, alt, width, height, srcset, sizes, thumbnail, medium, medium_large, large}`; file → `{id, url, title, mime}`; page/post → `{id, url, title}`; colours/numbers also as CSS variables `--opt-<id>` (tie Tailwind tokens to them: `--color-accent: var(--opt-accent, <fallback>)`).
Check values before using: `{% if options.hero_image %}`, `{% if options.cta.url %}`.

Links to the site's own pages, posts, categories or media are never typed addresses. Use a `link` option (the owner picks a page, post, category, media file, the home page, or "Custom address" for other sites), a `page`/`post` option, or the menus (`nav`). They store what they point at, so the address follows when a slug, the permalink structure or the media location changes. Templates get `options.cta` → `{text, url, new_tab, target, title, broken}` (`text` falls back to the page's title; `broken` when what it pointed at was deleted or unpublished: hide the link then). Never hard-code `/about/`, `/shop/` or `/rp-content/uploads/…` in templates or option defaults; for a link default leave the target empty so the owner chooses.

## Performance first
- No JS unless a feature needs it; when needed, small, `defer`, progressive enhancement.
- Responsive images: `srcset`/`sizes` from the context, width/height always, `loading="lazy"` except the first large image (`fetchpriority="high"`).
- System font stack or at most 2 self-hosted WOFF2 files. No icon fonts; inline SVG for the few icons needed.
- One compiled stylesheet; keep it small (no unused component libraries).

## Responsive and accessible
- Mobile first; test 360, 768, 1024, 1440. Fluid type with clamp() where it helps. Touch targets ≥ 44px.
- Semantic landmarks, one h1, visible focus, skip link, alt text, sufficient contrast (load the accessibility skill).

## Never (the generic AI look)
- Purple/indigo/blue-violet gradients, glassmorphism, neon glows, gradient text, random blobs.
- Inter/Poppins/Montserrat by default for everything; pick type that suits the site, or the system stack.
- Emoji as icons or bullets; em dashes in copy (use commas, colons or periods); "Elevate/Unlock/Seamless/Supercharge" copy.
- Stock "hero + three feature cards + testimonial + CTA" layout when the content doesn't call for it; centred everything; giant rounded cards with soft shadows everywhere.
- Derive palette and layout from the site's purpose and existing content; restraint, hierarchy and whitespace (load design-taste).

## Deliver
- AGENTS.md lists every option and which template uses it.
- preview_theme the home page, a post, a page, search and 404; check_project; then propose_install.
