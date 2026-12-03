---
name: wordpress-migration
description: Mapping WordPress themes, plugins and concepts to RustPress. Load when studying an uploaded WordPress theme or plugin to recreate it.
---
# WordPress → RustPress

Before building, tell the owner what can't be carried over, and that a converted or ported WordPress theme or plugin keeps its own licence (usually GPL): it can't become proprietary.

## Themes
- Start with convert_import, then fix what CONVERSION.md lists. Block themes (theme.json, `templates/*.html` with `<!-- wp:` markup) convert fully: styles, templates, parts, patterns. Classic (PHP) themes keep their CSS and assets on starter templates; rebuild the templates in MiniJinja:
  - `get_header()`/`get_footer()` → `{% extends "parts/base.html" %}`
  - `the_title()` → `{{ post.title|safe }}`; `the_content()` → `{{ post.content|safe }}`; `the_permalink()` → `{{ post.url }}`
  - `while(have_posts())` → `{% for p in posts %}`; `get_template_part('x')` → `{% include "parts/x.html" %}`
  - `wp_nav_menu()` → `{% for item in nav %}`; `dynamic_sidebar()` → `sidebar` context; `body_class()` → `{{ body_class }}`
  - `wp_head()`/`wp_body_open()`/`wp_footer()` → `{{ wp_head|safe }}`/`{{ wp_body_open|safe }}`/`{{ wp_footer|safe }}`
- Keep the original CSS; class names usually transfer. Customizer settings → theme-options.json fields (current values as defaults; colours reach CSS as `--opt-<id>`).
- functions.php: enqueued CSS/JS → `<link>`/`<script defer>` in parts/base.html; image sizes, menus, widgets are built in.

## Plugins (PHP SDK)
- Hooks, shortcodes, options, REST routes, CPTs/taxonomies, settings pages, `wp_enqueue_script/style`, cron (`wp_schedule_event`) and transients work as-is (transients live in the cache and may vanish early).
- `$wpdb` works for ported code (its own tables via dbDelta/CREATE TABLE; content tables read-only with content:read). New code: `rp_db_*` (`rp_db_create_table`) and `WP_Query`; REST via `rp_api('GET', '/wp/v2/posts?...')` (alias `wp_rs_api`).
- Gutenberg blocks with React editors: rebuild as shortcodes or dynamic blocks (render callback only).
