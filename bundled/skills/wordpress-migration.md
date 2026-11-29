---
name: wordpress-migration
description: Mapping WordPress themes, plugins and concepts to RustPress equivalents. Load when studying an uploaded WordPress theme or plugin to recreate it.
---
# WordPress → RustPress

## Themes
- Block theme (theme.json, templates/*.html with `<!-- wp:` markup): use convert_import first; it converts styles, templates, parts and patterns. Then fix what CONVERSION.md lists.
- Classic theme (PHP templates): rebuild templates in MiniJinja. Map:
  `get_header()/get_footer()` → `{% extends "parts/base.html" %}`; `the_title()` → `{{ post.title|safe }}`; `the_content()` → `{{ post.content|safe }}`; `the_permalink()` → `{{ post.url }}`; loop `while(have_posts())` → `{% for p in posts %}`; `get_template_part('x')` → `{% include "parts/x.html" %}`; `wp_nav_menu()` → `{% for item in nav %}`; `dynamic_sidebar()` → `sidebar` context; `body_class()` → `{{ body_class }}`; `wp_head()/wp_footer()` → `{{ wp_head|safe }}`/`{{ wp_footer|safe }}`.
- Keep the original CSS; class names usually transfer. Customizer options → hard-code current values or theme settings in CSS variables.
- functions.php: enqueued CSS/JS → `<link>`/`<script defer>` in parts/base.html; image sizes/menus/widgets → built in.

## Plugins
- Hooks, shortcodes, options, REST routes, CPTs/taxonomies, settings pages map 1:1 via the PHP SDK.
- `$wpdb`/custom tables → options or post meta; `WP_Query` → REST via `wp_rs_api('GET', '/wp/v2/posts?...')`.
- `wp_enqueue_script/style` → print tags in `wp_head`/`wp_footer` actions.
- Cron (`wp_schedule_event`) works as-is. Transients → options with expiry timestamps.
- Gutenberg blocks with React editors: rebuild as shortcodes or dynamic blocks (render callback only).
- Explain to the owner what can't be carried over before building.
