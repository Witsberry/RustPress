---
name: ai-tools
description: Plugin AI tools: register, name, risk and approval; what to do when a call is refused or waits. Load before adding or first calling one.
---
# AI tools from plugins

## What exists
- `my_access`: your abilities, every tool you can call now (core, plugin, external) with its risk, and plugin tools the owner turned off.
- Owner controls: AI › Agents (abilities site, content, code, deploy, review; "Tools from plugins" ticks each plugin tool), AI › External tools (outside MCP servers), AI › Changes (pending proposals). No other per-tool grant.
- A plugin tool is available when its plugin is **active**, not unticked, and its `ability` is one of yours.
- Don't duplicate core tools: settings (`get_settings` / `propose_settings`, incl. every `addSettingsPage` page), theme options (`get_theme_options` / `propose_theme_options`), menus (`list_menus` / `propose_menu`), terms (`list_terms` / `propose_term`), comments (`list_comments` / `propose_comment_moderation`), redirects, content, page addresses. Plugin tools cover every action on the plugin's own screens.

## Adding one
- JS `rp.registerAiTool('save_products', {description, inputSchema, risk: 'ask', ability: 'content'}, cb)`; PHP `rp_register_ai_tool('save_products', [...], $cb)`.
- Agents see `<plugin_slug>__<tool>`, dashes → underscores (`rp_shop__save_products` for `rp-shop`; exact names in my_access). Don't repeat the slug (`rpshop__rpshop_save_products`).
- risk: `read` (looks only) and `draft` (drafts or plugin data visitors don't see) run at once; `ask` (default, right for anything visitors see) becomes a proposal, run after the owner approves (AI › Changes or chat).
- ability: `content` for content and data, `site` for read-only reports, `code`/`deploy` almost never.
- Tight `inputSchema` (required, enums, max lengths), re-validated in the callback; return a short summary (ids created, skipped), not records.
- Idempotent or create-only (skip existing SKUs/slugs); `dry_run` for bulk.

## Calling one (plugin approved and active)
1. `my_access` lists it? If not, report what it shows: plugin inactive, tool unticked, or ability missing.
2. An `ask` tool returns **waiting for approval**: tell the owner exactly what will happen and where to approve (chat card or AI › Changes), then stop; approval returns as a note.
3. Refused: quote the exact error; state only what it or `my_access` shows. An error from your own runtime ("requested permissions … haven't granted") is not a RustPress setting: say so. Suggest one next step (new chat to load the new tool list, or an existing import screen).

## Bulk data (samples, imports)
Use the plugin's tool or importer, not database writes. Mark samples (`DEMO-` SKUs, a "sample" tag) and say how to remove them.
