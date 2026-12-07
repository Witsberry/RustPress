---
name: site-rebuild
description: Recreating a site uploaded as a zip or files that isn't WordPress (static HTML, Next.js, React, Vue, Astro, Laravel, other PHP or JS apps) natively in RustPress.
---
# Rebuild an uploaded site

Uploaded zip (`list_imports`) or attached source files (`.tsx`, `.vue`… read as text; never ask for renamed copies). The code never runs here. Rebuild natively: same look, same URLs, every page editable by the owner. Where content, options, images and fonts go: theme-builder › Where content goes (default; ask the owner only to change it).

## Steps
1. **Map**: list_import_files (outline per file), search_import_files, then read_import_file only the lines needed (from_line). Find routes (`*.html`; Next.js `app/**/page.tsx`, `pages/`; Vue, Astro `pages/`; Laravel below), shared layout, components, styles, fonts, images, dynamic parts. Data in components (arrays of features, testimonials) is content.
2. **Theme** (theme-builder): tokens from the original (Tailwind config or CSS variables); header, footer, nav as parts; same CSS. Each section design becomes a class on a layout block, styled in the theme's CSS. Framework motion (React state, Framer Motion): theme-builder › Animation.
3. **Fonts**: `add_font` for each Google family (`next/font/google`, fonts.googleapis.com links, `@import`). Font files in the import: `use_import_file` into `<theme>/assets/fonts`.
4. **Images**: site-specific ones via `use_import_file` `to: "media"` (real title and alt); design images into the theme's `assets/`. Remote images (CDN, `next/image` sources): ask the owner for the files or addresses, then `save_media_from_url`.
5. **Pages**: `create_draft` per route: the original slug, text verbatim, sections as blocks, images by media ID. Home page: Settings › Reading.
6. **Dynamic parts** (forms, sign-in, accounts, search, API routes, models): core first, else a plugin (plugin-builder, secure-plugins). Data in a database or headless CMS: ask_owner for an export (CSV, JSON, SQL), never `.env` or keys.
7. **URLs**: `propose_redirect` each old URL that changed.
8. **Verify** (your workflow's checks, again after every fix), then browse every page at 390 and 1280 px against the original: same look, no console or request errors, every old URL resolves, forms send. Then propose_install.

## Laravel
- Blade layouts and `@section`s: theme parts and `{% block %}`s. `<x-…>` components and `@include`d partials: parts.
- Pages (`Route::view`, simple controllers): block pages.
- `database/migrations`: the schema for plugin tables. Eloquent models, controllers with logic, `routes/api.php`, jobs, mail: plugin tables, REST routes, `wp_schedule_event`, `wp_mail`.
- Laravel auth: core users and roles. `config/*.php`: names only, never values from `.env`.

Zip too big: ask for it without `node_modules`, `vendor` and build folders (`.next`, `dist`).
