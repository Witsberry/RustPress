---
name: security-audit
description: Security review of a theme or plugin: threat model, then only the attack classes its code touches, proven.
---
# Security audit
Target: a workspace project, an installed theme or plugin (active or not: list_installed_files, read_installed_file), or an uploaded zip (list_imports, read_import_file). Read only: never activate or run third-party code to test it.
Goal: real weaknesses an attacker can use, proven. Ten confirmed beat a hundred guesses. Never "secure" because nothing was found: say what was checked.

## Method
Builders on their own project: steps 1 to 3, then fix each finding before proposing (no report or verdict).
1. Map the attack surface from list_files and AGENTS.md: every input (routes, forms, admin-ajax, shortcodes, blocks, hooks other plugins fire, uploads, webhooks, imports, a theme's sections and demos, realtime, AI tools) and every sink (database, files, outside requests, HTML, emails, processes). Who reaches each: visitor, signed-in role, admin, another plugin, an agent.
2. Pick the classes below whose trigger matches. Load only those files (load_skill name security-audit, file …), one at a time.
3. For each candidate: trace input to sink in the code; check what already stops it (core defences listed in each file); prove it (call_route as visitor / role / admin, browse, check_project, read_logs). Unproven: label it.
4. Chains: two medium issues that combine into a high one (a leak that feeds a takeover) are reported as the chain.

## Every review
- Whole project, every time: a change is the entry point, not the scope. Old code it reaches with new inputs gets the same attack. An earlier verdict proves nothing.
- Always try, whatever the classes: other spellings of a checked name (`ADMIN`, `name `, fullwidth `ａdmin`: MySQL matches option names, meta keys and slugs ignoring case and trailing spaces); data saved unchecked then shown or trusted later; checks done when work is queued or scheduled but not when it runs; counts of `-1`, `0`, huge; the same check on every path to the same data (REST, AJAX, form, shortcode, block, preview, cron, host call).

## Classes: load the file when the code…
| Code touches | File |
|---|---|
| IDs from requests, roles, capabilities, routes, admin actions | attacks/access-control.md |
| database, templates, shell, headers, emails, CSV, logs | attacks/injection.md |
| HTML output, URLs, SVG, Markdown, CSS, browser scripts | attacks/xss-output.md |
| forms, state changes, cross-origin calls, CORS headers | attacks/csrf-cors.md |
| outside requests, URLs from users or settings, webhooks | attacks/ssrf-outbound.md |
| file names, paths, uploads, zips, private files | attacks/files-paths.md |
| sign-in, passwords, codes, tokens, sessions, reset flows | attacks/auth-tokens.md |
| lists, search, loops, regex, sizes, anything per request | attacks/abuse-dos.md |
| errors, logs, responses, search and counts, emails | attacks/disclosure.md |
| money, stock, limits, one-time actions, concurrent writes | attacks/logic-races.md |
| AI tools, prompts, content an agent reads | attacks/ai-agents.md |
| realtime channels, live updates | attacks/realtime.md |
| dependencies, downloads, build steps, updates | attacks/supply-chain.md |
| code you didn't write (third-party, uploaded, nulled), obfuscated code | attacks/malware-backdoors.md |
| content a theme puts on the site (see Theme content): sections (`patterns/`), demos (`demos/`: content.xml, demo.json widgets, options and settings, media) | attacks/malware-backdoors.md |

## Report (one block per finding, most severe first)
`ID · title · severity (critical/high/medium/low) · confidence (confirmed/likely/possible) · CWE`
`file:line · who can do it (visitor / role / admin) · steps · impact · proof (tool result) · exact fix · regression test`
Then: chains; what was checked and holds (one line each); what couldn't be checked and why.
Verdict, first line of the report: **safe to use** / **use after fixes** (list them) / **don't use** (backdoor, malware, or critical unfixable). Critical or high blocks install and activation.
Next step: offer the owner a choice with ask_owner (report only, or fix). Fix: copy it (create_project from_installed), fix, propose_install. Already active and critical: propose_activation to turn it off now (a theme: propose activating another). Don't use: suggest a safer alternative or building it here.
