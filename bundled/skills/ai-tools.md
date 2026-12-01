---
name: ai-tools
description: Giving a plugin AI tools and using them: how a plugin registers a tool, where it shows up, its name, how approval works, and what to do when a call is refused. Load before adding an AI tool to a plugin, before calling a plugin's tool for the first time, and whenever a tool call is refused or waits.
---
# AI tools from plugins

## What exists (facts, not guesses)
- **Your tools and access:** call `my_access`. It lists your abilities, every tool you can call
  right now (core, plugin and external), each one's risk, and which plugin tools the owner turned
  off. Never describe a setting, screen or permission you haven't seen there or in rustpress_docs.
- **Where the owner controls them:**
  - AI › Agents: each agent's abilities (site, content, code, deploy, review).
  - AI › Agents, "Tools from plugins": tick or untick each plugin tool.
  - AI › External tools: tools from outside MCP servers.
  - AI › Changes: every proposal waiting for approval.
- There is no per-tool "grant" for an agent beyond those. A plugin tool is available when its
  plugin is **active**, the owner hasn't unticked it, and its `ability` is one of yours.

## What the core already covers (don't duplicate it)
- Settings: `get_settings` / `propose_settings`, core settings and every plugin settings page drawn
  with `addSettingsPage`. A plugin with its settings there needs no settings tool.
- Theme options: `get_theme_options` / `propose_theme_options`.
- Menus `list_menus` / `propose_menu`; categories and tags `list_terms` / `propose_term`; comments
  `list_comments` / `propose_comment_moderation`; redirects; content and page addresses.
- A plugin tool is for the plugin's own features and data beyond those: every action the owner
  could take on the plugin's screens should have a tool, so agents can help with it too.

## Adding a tool to a plugin
- JS: `wp.registerAiTool('save_products', {description, inputSchema, risk: 'ask', ability: 'content'}, cb)`.
  PHP: `rp_register_ai_tool('save_products', [...], $cb)`. Read the SDK (rustpress_docs sdk-*).
- **Name** as the agent sees it: `<plugin_slug>__<tool>` with dashes turned into underscores, e.g.
  `rp_shop__save_products` for the plugin `rp-shop`. my_access shows the exact names. Don't repeat
  the slug inside the tool name (`rpshop__rpshop_save_products` is clumsy).
- **risk**:
  - `read`: looks only, runs at once.
  - `draft`: creates drafts or plugin data nothing visitors see, runs at once.
  - `ask` (the default, and right for anything visitors would see): the call becomes a proposal.
    The owner approves it under AI › Changes or in the chat, and only then does it run.
- **ability**: `content` for content and data tools, `site` for read-only reports, `code` or
  `deploy` almost never.
- A tight `inputSchema` (required fields, enums, max lengths). Validate again in the callback.
  Return a short summary (ids created, what was skipped), not whole records.
- Create-only or idempotent where you can (skip existing SKUs or slugs), and a `dry_run` option
  for bulk tools.

## After the plugin with the tool is approved and active
1. Call `my_access` and confirm the tool is listed. If it isn't, report the facts it shows:
   - plugin inactive;
   - tool unticked;
   - ability missing.
2. Call it. For `ask` tools the result says the call is **waiting for approval**. Tell the owner
   that, what exactly will happen, and where to approve (in the chat card or AI › Changes). Then
   stop and wait. The approval comes back to you as a note.
3. When a call is refused, quote the exact error. Say only what `my_access` or the error shows.
   Never invent causes or settings. If the error came from your own runtime (for example
   "requested permissions … haven't granted"), say that plainly; it is not a RustPress setting.
   Suggest one concrete next step, such as starting a new chat so the new tool list loads, or
   using an existing import screen.

## Bulk data (sample products, imports)
- Prefer the plugin's own tool or importer over writing to the database.
- Mark sample data so it's easy to remove (`DEMO-` SKUs, a "sample" tag) and say how to remove it.
