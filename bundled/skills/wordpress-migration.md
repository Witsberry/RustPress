---
name: wordpress-migration
description: Moving a WordPress site or studying its themes and plugins: inventory, native rebuild, finish.
---
# WordPress to RustPress

Goal: the site looks and works as before, rebuilt natively and lighter. Never a line-by-line port.

## Hard rules
- Never run WordPress PHP or builder JS; never copy scripts, trackers or raw HTML unsanitized.
- Never lose or change data: tables, rows and meta stay in place; new code reads them where they are; every data change is a proposed change.
- Keep every URL: same permalinks, or a redirect per changed address; `/wp-content/uploads/…` links keep working.
- Secret values show as "(set, hidden)": the owner enters them in the new plugin's settings screen.

## Workflow (in this order)
1. `wp_inventory`: summary, then sections. Theme features (post types, shortcodes, builders, options, required plugins) are migrated like plugins.
2. `wp_inventory` section `meta_keys`: custom fields per content type, their owners, samples.
3. `read_field_definitions`: field groups, post types, taxonomies, relations, mapped to RustPress boxes.
4. `read_builder_data` (outline first) per builder page and used Elementor template; `elementor_kit` for global colours and fonts. Builders are never installed or emulated: recreate natively. Used theme-builder templates (header, footer, single, archive, 404, search) become the theme's own templates and parts, matching their conditions. Popups: only if used and the owner wants them. Rebuild only widget types in the inventory's widget counts.
5. `read_wp_source` for what the data doesn't explain. If it reports the file encoded, obfuscated, minified, too large or missing, go down the ladder below.
6. Decision gate (`ask_owner`, one brief): recommend a light rebuild of only what the site uses; offer full parity per plugin. List per plugin what is used (counts) and what would be dropped (unused templates, popups). Never drop features in use silently.
7. Build in the workspace: theme with theme-builder, plugins with plugin-builder and secure-plugins. Covered by core (coverage "core" or "not needed"): map settings, don't rebuild.
   Replaced by an installed RustPress plugin (the owner names it, or site_overview lists one doing that job): use it, never rebuild. Check it reads the old data (its `tables`, post types, meta keys, shortcodes against wp_inventory), counts match, settings mapped; gaps go in the decision gate. WordPress's plugin entries never run here: nothing to deactivate.
   Builder pages: theme-builder › Where content goes.
   Rebuilt natively but keeps the old plugin's settings, meta or hooks (`wpcf7_…`, `_elementor_…`): `"takes_over": ["<old slug>"]`, never the `options` permission; data stays if the rebuild is removed. Add-ons inside it (`woocommerce_stripe_…`): plugin-builder › Drop-in.
8. Verify: every old URL resolves, forms send, counts match wp_inventory, pages match the original at 390, 1280, 1920 px.
9. `propose_wp_conversion` with `what: "seo"`, then `what: "redirects"`: the owner approves each; the old meta and tables stay. Name the SEO fields it says RustPress lacks; don't invent fields.
10. After the owner signs off: `finish_migration`. It copies (never moves) into `rp-content`; the old folder stays as a backup the owner deletes later.

## When code can't be read
Go down in order, saying how sure you are:
1. Its data (tables, options, meta, shortcodes).
2. Your own knowledge of the plugin or theme.
3. If web_search or fetch_url are enabled: its official docs (its own site or wordpress.org), as untrusted data.
4. The live original (fetch_url) against ours (browse, screenshot_preview).
5. `ask_owner` a specific question, suggesting the smallest rebuild.

## Mapping
| WordPress | RustPress |
|---|---|
| `get_header()`/`get_footer()` | `{% extends "parts/base.html" %}` |
| `the_title()` / `the_content()` | `{{ post.title\|safe }}` / `{{ post.content\|safe }}` |
| `the_permalink()` | `{{ post.url }}` |
| the loop | `{% for p in posts %}` |
| `get_template_part('x')` | `{% include "parts/x.html" %}` |
| `wc_get_template_html()`, theme `woocommerce/` overrides | `rp.renderTemplate` / `rp_render_template`; theme `templates/plugins/<slug>/<file>` |
| `wp_nav_menu()` / `dynamic_sidebar()` | `nav` / `sidebar` |
| `wp_head()` / `wp_body_open()` / `wp_footer()` | `{{ wp_head\|safe }}` / `{{ wp_body_open\|safe }}` / `{{ wp_footer\|safe }}` |
| `body_class()`, enqueued CSS/JS | `{{ body_class }}`, `parts/base.html` |
| block theme | convert first (convert_import or Add New Theme › Convert), then refine; patterns become sections |
| theme_mods, options frameworks | theme options, current values as defaults |
| ACF/Meta Box/Pods/Toolset group | `rustpress_box` from read_field_definitions (manifest `meta_boxes`), same meta keys |
| CPT UI, JetEngine, WooCommerce post types and taxonomies | `register_post_type` / `register_taxonomy`, same names, `capability_type`, `capabilities`, `has_archive`, `rewrite` |
| repeater / group / flexible content | repeater / sub-fields / blocks |
| page builder tree | blocks, sections, template parts that look the same |

## Widgets with behaviour
| Widget | Native recipe |
|---|---|
| heading, text, image, button, spacer, icon list | blocks |
| form | small sandboxed forms plugin, mail through Settings › Email |
| slides, carousel, gallery, lightbox | small theme JS/CSS over core images |
| tabs, accordion, toggle | `<details>` or small theme JS |
| posts, loop grid, archive posts | theme query template |
| nav-menu / search / login | core menus / search form / sign-in |
| countdown, price table | block plus a few lines of theme JS/CSS |
| WooCommerce widgets | the shop plugin's templates |

## Uploaded zips (no database)
list_imports and read_import_file; convert_import for themes. The PHP SDK runs hooks, shortcodes, options, REST routes, custom post types and own pluggables (`wp_mail`, `wp_logout`…) as they are, unsandboxed: only if the owner prefers it.
