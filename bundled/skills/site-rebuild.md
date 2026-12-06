---
name: site-rebuild
description: Recreating a site uploaded as a zip that isn't WordPress (static HTML, Next.js, React, Laravel, other PHP or JS apps) natively in RustPress.
---
# Rebuild an uploaded site

Uploaded zip (`list_imports` kind); its code never runs here. Rebuild natively, same look and URLs:
1. Map (list_import_files): pages and routes (`*.html`; Next.js `app/`, `pages/`; Laravel `routes/web.php`, `resources/views`), shared layout, styles, assets, dynamic parts.
2. Content: each page a page or post (`create_draft`), text verbatim; repeated items (blog, products, team) posts or a content type.
3. Layout: a theme (theme-builder); header, footer, components as parts; same CSS (Tailwind: the theme's build); fonts, icons, theme images via `use_import_file` into the theme.
4. Content images: `use_import_file` `to: "media"` with title and alt.
5. Dynamic parts (forms, sign-in, accounts, search, API routes, models): core first, else a plugin (plugin-builder, secure-plugins); models become plugin tables.
6. Data in a database (Laravel, a headless CMS): ask_owner for an export (CSV, JSON, SQL), never `.env` or keys.
7. Old URLs: `propose_redirect` each; verify every old URL resolves, forms send, pages match the original at 390 and 1280 px.
Zip too big: ask for it without `node_modules`, `vendor` and build folders (`.next`, `dist`).
