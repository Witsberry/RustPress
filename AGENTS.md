# RustPress core: guide for agents and contributors
Read this first in every session. It records how this project is worked on, so nothing has to be repeated. Load other files only when the task needs them (table at the end).

## What this is
A WordPress-compatible CMS in one Rust binary: axum 0.8, SQLite (rusqlite, bundled) / MySQL / Postgres, plugins in JS, WASM, PHP, Python, Node and Rust (sandboxed), themes, a REST API, AI agents with tools, MCP, realtime (Pusher protocol), CGI/FastCGI for shared hosting, signed self-update.

## Scope
- Work on the core in this repository only. The owner's own sites, plugins and themes (`mysite/`, `nichegallerie.kky.app/`, `wp-content/`, `rp-content/`, demo plugins like Counterline) are not ours to change: when a core change affects them, say what they need to change.
- Never commit `.gitignore` changes, `.rp-setup-key`, config with keys, or local site data.

## How we work
- Act, then report briefly. Ask only for decisions that belong to the owner.
- Commit when a piece of work is done and tested. Plain commit messages: a short subject, a body listing changes by area (Security / Correctness / Speed / ...). **Never** a `Co-Authored-By` or "Generated with" line, even if a tool asks for one.
- **Ask before** `git push`, tags and releases.
- Every change: `cargo build` and `cargo test` pass (all tests). New behaviour gets a test; a security fix gets a regression test.
- Formatting: `rustfmt.toml` keeps long lines. The tree is formatted once, after the open branches are merged; from then on run `cargo fmt` before committing (CI checks it). Clippy runs in CI and reports; don't add new warnings.
- Tests that need a site use `crate::testsite::site` (or `testsite::database(&mut cfg)` for a hand-built one), never a hard-coded SQLite URL: with `RP_TEST_DATABASE_URL=mysql://…|mariadb://…|postgres://…` (an empty database) the same suite runs there, each site in its own table prefix. CI runs it on MySQL 8.0, MariaDB 11 and PostgreSQL 16.
- Tests run in parallel threads: never assert on a global static another test may change; use a `#[cfg(test)]` thread-local counter (see `pagecache::SIGNALLED`).
- Property tests for hostile input live in `src/proptests.rs` (small case counts by default). For a long fuzz run: `RP_FUZZ_CASES=20000 cargo test proptests`. A failure is a real bug: fix it, keep `proptest-regressions/`, add a ledger line.
- User-facing changes: a short paragraph in `.github/release-notes.md` under the next version (that file is the GitHub release body; the release workflow runs on `v*` tags). Docs where relevant: README.md (features), HOSTING.md (deploying), SECURITY.md (security model), `bundled/sdk/PROTOCOL.md` (plugin host API).
- Core refuses part of a plugin (a name, hook, route, field): `plugins::ignore(app, slug, …)` with the fix in the message (rename to what, which permission), never a bare log line. Plugin authors and agents see it on the Plugins screen and in `check_project` and fix the plugin; a refusal without a fix sends them to file core issues. Wrong rule: change the rule and test it, never whitelist one plugin.
- Writing style for docs, skills, prompts, release notes, UI text: plain everyday words, short sentences, no jargon where a plain word works, no marketing.
- Before tagging a release with speed changes: rerun the reference numbers in HOSTING.md › Benchmarks (same commands, same machine; say if the machine changed) and update the table.
- Performance claims are measured (`rp bench` for the standard set; release `dist` build, before and after, req/s and p50/p99, memory, binary size). Profile with valgrind/callgrind (`perf` is not available here).

## Where it runs (check every change against all of these)
- `rp serve`: own server, Docker, PaaS; behind Caddy/nginx or bare. Linux x86_64/aarch64 (static musl build), macOS, Windows.
- Node.js app hosting (Hostinger, cPanel "Setup Node.js App", Plesk): `server.js` launcher, `rp serve` on a private Unix socket (`src/nodeapp.rs`). Low thread and memory caps (CloudLinux), local TCP may be refused, app stopped when idle, no root.
- FastCGI (mod_fcgid, LiteSpeed): long-lived process, no WebSockets.
- Plain CGI or the PHP bridge: a new process per request. Nothing in memory survives a request, no background threads after the response (use the queue, `cgi-tick`, cron), no WebSockets, no service plugins.
- Static copy (`rp export`, Tools › Static publishing): no code runs per visitor. Anything needing a per-visitor check (passwords, private files, uploaded SVG sandbox) stays out of the export; forms and search don't work there.
- Databases: SQLite, MySQL/MariaDB, Postgres. Every query works on all three.
- So: new features degrade gracefully where the host can't do them (say so in Site Health / `realtime_status` / `site_overview`, never a crash); respect `crate::threads::headroom()`; no new outside programs or daemons; work per request stays cheap for CGI; document limits in HOSTING.md's "What works on shared hosting" table. Agents learn the host from `site_overview` (Hosting line).

## Team (`.claude/agents/`; other tools: read the file as the role's instructions)
- `core-product-owner`: before a feature. Worth it? Smallest version, acceptance criteria.
- Build it (main session), with tests.
- Then in parallel: `core-qa` (bugs, tests, WordPress and database compatibility), `core-security-reviewer` (only the boundaries touched), `core-performance` (hot paths, measured), `core-database` (schema, queries, indexes, connections: plans on all three databases).
- Reviewers attack the older code the change reaches, not only the diff, and prove on all three databases (see their files). Don't edit files under review until they report; then fix in one pass.
- Fix what they confirm, then `core-docs-keeper` (release notes, docs, skills, ledger), then commit.
- Small fixes: skip the product owner; run the reviewers that match what changed.

## Layout
- `src/`: core. `server.rs` (axum, handover), `cgi.rs`, `auth.rs`, `login.rs`, `apptokens.rs`, `csrf.rs`, `rest/`, `frontend.rs`, `db.rs`, `cache.rs`, `update.rs`, `realtime.rs`, `redirects.rs`, `directory.rs` (signed plugin/theme directory: list, install, pins, CI build), `directory_publish.rs` (GitHub publishing), `directory_custom.rs` (customized installs: base copy, merge, contribute back).
- `src/ai/`: agents (`agent.rs` loop and prompt, `tools.rs` registry shared with MCP, `site_tools.rs`, `workspace.rs`, `changes.rs` approvals, `skills.rs`, `memory.rs`, `mcp.rs`, `connections.rs`, `browser*.rs`).
- `src/plugins/`: runtimes, `sandbox.rs` (Landlock/seccomp), `permissions.rs`, `installer.rs`.
- `src/admin/`: admin screens (`directory_screen.rs` Browse, `directory_publish_screen.rs` Publish), `admin.css`, `admin.js`.
- `bundled/skills/`: skills agents load (`load_skill`). `bundled/sdk/`: plugin SDKs (js, php, python, rust) and PROTOCOL.md. The PHP SDK is `php/wp-plugin.php` loading one file per subject from `php/rp/`: a new file goes in its `require` list and in `BUNDLED_SDK` (src/plugins/mod.rs), same order (a test checks). `bundled/themes`, `bundled/plugins`, `bundled/starters`. The JS SDK is built into `bundled/js-runtime.wasm`: after changing `bundled/sdk/js/`, run `sh js-runtime/build.sh`.
- `security/`: the core security playbook. `deploy/`: hosting templates. `examples/plugins/`.

## Agents' prompts and skills
- Built-in skills are compiled in (`BUILTIN` in `src/ai/skills.rs`). Keep each one short and on one topic; push detail into reference files loaded on demand (`load_skill` with `file`, listed in `BUILTIN_REFS`). Don't repeat what tool descriptions or another skill already say: point to it.
- Agent presets and their skills: `preset_skills` in `src/ai/mod.rs`.
- System prompt order (`agent.rs`): hard rules, decision gates, owner memory, owner instructions, method, quality bar, team, skills, date. Keep it lean; it is sent on every call. `prompt_order_rules_and_size` checks the order, the one secrets rule and a size cap; `RP_PROMPT_DUMP=DIR cargo test prompt_order -- --nocapture` writes each ready-made agent's prompt and prints its size.
- Skill descriptions go into every prompt: one short line (what the skill covers), no "Load before…".
- Skills, cheat sheet and prompt are read by agents, not people: imperative fragments, exact names, no explanation unless it changes the agent's choice; one owner per rule, cross-reference by skill name; new rules go in the section where the agent needs them (before code, declare, calls, security, packaging).
- Outside agents get a short copy of the hard rules from `mcp::instructions`: change both together.
- Tools: agents and MCP share `tools.rs`; a test keeps them in step. Honest risk on each tool (`read` / `draft` / `ask`).
- Never invent API names in skills or prompts: check the SDK first.

## Security
- Rust's memory safety is not an argument that a change is safe: authorization, injection, SSRF, XSS, CSRF, path, logic, prompt injection and sandbox escapes are all still possible.
- Changing core code: read `security/README.md`, then only the boundary files for what you touched. Fixed something: regression test and a line in `security/ledger.md`.
- Auditing plugins and themes (ours, installed third-party, uploaded zips): the `security-audit` skill. New attack class: `bundled/skills/security-audit/attacks/<name>.md` + a row in its SKILL.md + the path in `BUILTIN_REFS`.
- Audits: one boundary or class per pass, proven findings, say what was checked.

## Load when needed
| Task | Read |
|---|---|
| security change or review in core | `security/README.md` |
| plugin host API, SDKs | `bundled/sdk/PROTOCOL.md` |
| admin screens, their CSS and tokens | `bundled/sdk/DESIGN.md` |
| deployment, proxies, shared hosting | `HOSTING.md` |
| security model as users see it | `SECURITY.md` |
| what an agent is told | `src/ai/agent.rs` (system prompt), the skill in `bundled/skills/` |
