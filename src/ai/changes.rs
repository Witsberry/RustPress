//! Changes agents ask for. Anything that touches the live site waits here until a person
//! approves it; applying takes a snapshot first so every change can be rolled back.

use crate::ai::{ai_dir, audit, now, workspace};
use crate::app::App;
use crate::posts::PostInput;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn dir(app: &App) -> PathBuf {
    ai_dir(app).join("changes")
}

fn path(app: &App, id: &str) -> Option<PathBuf> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(dir(app).join(format!("{id}.json")))
}

pub fn get(app: &App, id: &str) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path(app, id)?).ok()?).ok()
}

pub fn save(app: &App, c: &Value) -> Result<(), String> {
    let p = path(app, c["id"].as_str().unwrap_or("")).ok_or("bad change id")?;
    crate::ai::write_atomic(&p, serde_json::to_string_pretty(c).unwrap().as_bytes())
}

pub fn list(app: &App, limit: usize) -> Vec<Value> {
    // Lists and counts don't need the diff or undo data (get() reads a change in full).
    fn summary(c: &Value) -> Value {
        let mut s = c.clone();
        if let Some(o) = s.as_object_mut() {
            o.remove("diff");
            o.remove("undo");
        }
        s
    }
    let mut v: Vec<Value> = crate::ai::summaries(&dir(app), summary);
    v.sort_by(|a, b| b["created"].as_str().cmp(&a["created"].as_str()));
    v.truncate(limit);
    v
}

/// Ids of the changes a chat proposed that still wait for approval (small cached summaries).
pub fn pending_for(app: &App, conversation: &str) -> Vec<Value> {
    crate::ai::summaries(&dir(app), |c| json!({"id": c["id"], "status": c["status"], "conversation": c["conversation"], "created": c["created"]}))
        .into_iter()
        .filter(|c| c["status"] == "pending" && c["conversation"] == conversation)
        .map(|c| c["id"].clone())
        .collect()
}

/// Whether a change for this workspace project waits for approval.
pub fn pending_for_project(app: &App, project: &str) -> bool {
    crate::ai::summaries(&dir(app), |c| json!({"status": c["status"], "project": c["args"]["project"]})).iter().any(|c| c["status"] == "pending" && c["project"] == project)
}

pub fn pending_count(app: &App) -> usize {
    crate::ai::summaries(&dir(app), |c| json!({"status": c["status"]})).iter().filter(|c| c["status"] == "pending").count()
}

/// Record a request for approval. Returns the change.
pub fn propose(app: &App, kind: &str, args: Value, summary: String, reason: &str, conversation: &str, agent: &str, user: i64) -> Result<Value, String> {
    let mut c = json!({
        "id": crate::ai::new_id("c"), "kind": kind, "args": args, "summary": summary, "reason": reason,
        "status": "pending", "conversation": conversation, "agent": agent, "user": user, "created": now(),
    });
    // A tool call is approved with exactly these arguments: show all of them, not a summary.
    if matches!(kind, "mcp_tool" | "plugin_tool") {
        let full = serde_json::to_string_pretty(&args["args"]).unwrap_or_default();
        if full.len() > 100_000 {
            return Err("The arguments are too long for the owner to review (over 100,000 characters); pass less.".into());
        }
        c["diff"] = json!(format!("Arguments, exactly as they will be sent:\n{full}"));
    }
    match kind {
        "install" => {
            let project = args["project"].as_str().unwrap_or("");
            let src = workspace::project_dir(app, project)?;
            if !src.is_dir() {
                return Err(format!("No project “{project}” in the workspace."));
            }
            let pkind = workspace::project_kind(&src);
            let target = target_dir(app, pkind, project);
            // Freeze the project now, check and build that copy, and install only that copy.
            if workspace::walk(&src, 5001).len() > 5000 {
                return Err("This project has more than 5,000 files, too many to review. Remove what it doesn't need.".into());
            }
            let cid = c["id"].as_str().unwrap_or("").to_string();
            let frozen = payload_dir(app, &cid);
            copy_tree(&src, &frozen)?;
            let report = crate::ai::check::check_dir(&frozen, pkind);
            if report.count("error") > 0 || report.count("high") > 0 {
                let _ = std::fs::remove_dir_all(&frozen);
                return Err(format!("Fix these before proposing the install:\n{}", report.text()));
            }
            let src = frozen;
            c["check"] = json!(report.text());
            c["payload_hash"] = json!(tree_hash(&src));
            c["project_kind"] = json!(pkind);
            c["replaces"] = json!(target.exists());
            c["replaces_non_ai"] = json!(target.exists() && !target.join(".rp-ai").exists());
            let diff = dir_diff(&target, &src);
            if diff.len() > MAX_DIFF {
                let _ = std::fs::remove_dir_all(&src);
                return Err(format!("This change is too large to review in one go ({} KB of diff, the limit is {} KB). Split it into smaller projects or steps.", diff.len() / 1024, MAX_DIFF / 1024));
            }
            c["diff"] = json!(diff);
            if pkind == "plugin" {
                let manifest = crate::plugins::read_manifest(&src);
                // A remote service or a custom program: what would run isn't in this diff.
                if let Some(m) = &manifest {
                    if m.url.as_deref().is_some_and(|u| !u.trim().is_empty()) {
                        let _ = std::fs::remove_dir_all(&src);
                        return Err("Agents can't propose a plugin served from another address (`url` in plugin.json): the code that would run isn't part of what the owner reviews. Build it to run here (js, wasm, PHP or Python).".into());
                    }
                    if m.command.as_ref().is_some_and(|c| !c.is_empty()) {
                        let _ = std::fs::remove_dir_all(&src);
                        return Err("Agents can't propose a plugin that starts its own program (`command` in plugin.json). Use an `entry` file in js, wasm, PHP or Python.".into());
                    }
                }
                let perms = manifest.as_ref().and_then(|m| m.permissions.clone());
                c["permissions"] = json!(crate::plugins::permissions::label(&perms));
                c["summary"] = json!(format!("{}, permissions: {}", c["summary"].as_str().unwrap_or(""), crate::plugins::permissions::label(&perms)));
                let mut notes = Vec::new();
                if crate::plugins::permissions::has(&perms, "options") {
                    notes.push(crate::plugins::permissions::OPTIONS_NOTE.to_string());
                }
                // A drop-in: the owner sees whose settings and data it takes over.
                if let Some(m) = manifest.as_ref().filter(|m| !m.takes_over.is_empty()) {
                    notes.push(format!("Drop-in for {}: uses their settings, data and hooks (only while they are turned off).", m.takes_over.join(", ")));
                    if !m.hands_out.is_empty() {
                        notes.push(format!("Lets an add-on take over: {}.", m.hands_out.join(", ")));
                    }
                }
                if !notes.is_empty() {
                    c["access_note"] = json!(notes.join(" "));
                }
                // Only "js" and "wasm" run in the sandbox; anything else is a program on the server.
                let runtime = manifest.as_ref().map(|m| m.runtime.clone()).unwrap_or_default();
                let serves = manifest.as_ref().is_some_and(|m| m.serve.as_ref().is_some_and(|s| !s.is_empty()));
                let has_php = workspace::walk(&src, 500).iter().any(|(f, _)| f.ends_with(".php"));
                if serves || has_php || !matches!(runtime.as_str(), "js" | "wasm" | "none") {
                    c["warning"] = json!(format!("This plugin runs as a program on the server ({}), outside the sandbox: its permissions limit what it asks the site for, not what its code can do on this server (files, network). Read it before approving, or ask for a JavaScript (\"js\") version, which runs sandboxed.", if has_php { "PHP".to_string() } else if runtime.is_empty() || runtime == "stdio" { "per-call program".into() } else { runtime.clone() }));
                }
            }
            if c["replaces_non_ai"] == json!(true) {
                c["warning"] = json!(format!("This REPLACES the existing {pkind} “{project}”, which was not made by an agent. A snapshot is kept for rollback."));
            }
            let _ = workspace::sync(app, project);
            if target.exists() {
                c["live_hashes"] = json!(workspace::file_hashes(&target));
            }
            if let Some(w) = workspace::stale(app, project) {
                let prev = c["warning"].as_str().map(|w| format!("{w} ")).unwrap_or_default();
                c["warning"] = json!(format!("{prev}{w} Installing this copy undoes those installed changes; ask the agent to merge them first unless that's what you want."));
            }
        }
        "skill" | "update_content" | "publish_content" => {
            c["diff"] = json!(live_diff(app, kind, &args)?);
        }
        // Sent publicly to someone else's repository: the exact changes, fingerprinted.
        "directory_contribute" => {
            let (kind, slug) = (args["kind"].as_str().unwrap_or(""), args["slug"].as_str().unwrap_or(""));
            let (version, diff) = crate::directory_custom::contribution_diff(app, kind, slug)?;
            let repo = crate::directory::repo_of(app, kind, slug, "").ok_or("This package's repository isn't known.")?;
            c["args"]["digest"] = json!(crate::directory_custom::fingerprint(&diff).unwrap_or(""));
            c["args"]["repo"] = json!(repo);
            c["diff"] = json!(format!("Pull request to github.com/{repo} (public): {}\nChanges to version {version}:\n\n{diff}", args["title"].as_str().unwrap_or("")));
        }
        // What the owner lets onto the server: who signed it, what it may do.
        "directory_install" => {
            let p = crate::directory::find(args["kind"].as_str().unwrap_or(""), args["slug"].as_str().unwrap_or("")).ok_or("It isn't in the directory any more.")?;
            c["diff"] = json!(format!(
                "{} {} ({}) from the RustPress directory\nBy {} · {} · {}\nAccess: {}\nPermissions: {}\nNeeds: {}\nSigned by publisher key {} · repository github.com/{}\n\n{}",
                p.name,
                p.version,
                p.slug,
                if p.author.is_empty() { &p.repo } else { &p.author },
                if p.trust.is_empty() { "community" } else { &p.trust },
                if p.license.is_empty() { "licence not stated" } else { &p.license },
                p.access_label(),
                p.permissions.as_ref().map(|v| v.join(", ")).filter(|s| !s.is_empty()).unwrap_or_else(|| "none".into()),
                if p.requires.is_empty() { "nothing else".to_string() } else { p.requires.join(", ") },
                p.fingerprint(),
                p.repo,
                p.description
            ));
        }
        // Publishing is public and can't be taken back: show exactly where and which files.
        "directory_publish" => {
            let it = crate::directory_publish::item(app, args["kind"].as_str().unwrap_or(""), args["slug"].as_str().unwrap_or(""))?;
            // The same list the publish uses, fingerprinted: approval publishes exactly these.
            let (files, left) = crate::directory_publish::files_to_publish(&it.dir)?;
            c["args"]["digest"] = json!(crate::directory_publish::digest(&it.dir, &files)?);
            let who = crate::directory_publish::user(app).unwrap_or_else(|| "<your GitHub account>".into());
            let first = !crate::directory_publish::record(app, &it.kind, &it.slug).is_object();
            // The link is set when the repository and listing are made; later versions keep it.
            let homepage = match (first, it.homepage.is_empty()) {
                (false, _) => String::new(),
                (true, true) => format!("\nLearn-more link on the listing: https://github.com/{who}/{} (the default: no Plugin URI, Theme URI or Author URI is set)", it.slug),
                (true, false) => format!("\nLearn-more link on the listing: {}", it.homepage),
            };
            c["diff"] = json!(format!(
                "Publish {} {} {} publicly to github.com/{who}/{} (release v{}, signed with this site's publisher key){}.\nThis can't be undone from here: a published release stays public.{homepage}\n\nFiles that go public:\n{}\n\nStay private (not published):\n{}",
                it.kind, it.name, it.version, it.slug, it.version.trim_start_matches('v'),
                if crate::directory_publish::record(app, &it.kind, &it.slug).is_object() { "" } else { ", and ask the directory to list it (pull request)" },
                files.join("\n"),
                if left.is_empty() { "(none)".to_string() } else { left.join("\n") }
            ));
        }
        "wp_conversion" => {
            c["diff"] = json!(crate::wpmigrate::convert::plan_text(app, args["what"].as_str().unwrap_or(""))?);
        }
        // Checked now, so the owner only sees a move that can run; checked again on approval.
        "finish_migration" => {
            c["diff"] = json!(crate::wpmigrate::finish::plan(app, true)?.text());
            c["warning"] = json!("This moves the whole site to a new folder and restarts it. The old folder is kept as a backup; it can't be undone with one click.");
        }
        "redirect" => {
            let mut d = String::new();
            match args["action"].as_str().unwrap_or("save") {
                "delete" => {
                    if let Some(r) = crate::redirects::get(app, args["id"].as_i64().unwrap_or(0)) {
                        d.push_str(&format!("- {} → {} ({})\n", r.source, if r.code == 410 { "gone".into() } else { r.target.clone() }, r.code));
                    }
                }
                _ => {
                    let src = args["source"].as_str().unwrap_or("");
                    if let Some(r) = crate::redirects::find(app, src) {
                        d.push_str(&format!("- {} → {} ({})\n", r.source, r.target, r.code));
                    }
                    d.push_str(&format!("+ {} → {} ({})\n", src, args["target"].as_str().unwrap_or(""), args["code"].as_i64().unwrap_or(301)));
                }
            }
            c["diff"] = json!(d);
        }
        k if crate::ai::site_tools::KINDS.contains(&k) => {
            if let Some(d) = crate::ai::site_tools::diff(app, k, &c["args"]) {
                c["diff"] = json!(d);
            }
        }
        _ => {}
    }
    // Invisible and direction-changing characters shown as marks: the diff reads as it runs.
    if let Some(d) = c["diff"].as_str() {
        if let std::borrow::Cow::Owned(marked) = crate::util::show_hidden(d) {
            c["diff"] = json!(marked);
            let prev = c["warning"].as_str().map(|w| format!("{w} ")).unwrap_or_default();
            c["warning"] = json!(format!("{prev}The files contain invisible or direction-changing characters (shown as ⟨U+…⟩): code may read differently than it runs."));
        }
    }
    // What the diff was made against: approving re-checks it, so a change made since (an editor's
    // fix, a setting changed by hand) is never silently overwritten by a stale proposal.
    if let Some(b) = base(app, kind, &args) {
        c["base"] = json!(b);
    }
    save(app, &c)?;
    audit(app, json!({"event": "change_proposed", "change": c["id"], "kind": kind, "agent": agent, "user": user, "summary": c["summary"]}));
    {
        let n = pending_count(app);
        let who = crate::ai::agent(app, agent).map(|a| a.name).unwrap_or_else(|| if agent.starts_with("mcp") { "An MCP client".into() } else { agent.to_string() });
        crate::notify::push_admins(
            app,
            "change",
            &format!("{who} needs your approval"),
            c["summary"].as_str().unwrap_or(""),
            &app.admin_url("ai/changes"),
            &format!("change-{}", c["id"].as_str().unwrap_or("")),
        );
        let _ = n;
        crate::notify::badges_admins(app);
    }
    Ok(c)
}

/// The diff of a skill or content change against what is live now.
fn live_diff(app: &App, kind: &str, args: &Value) -> Result<String, String> {
    match kind {
        "skill" => {
            // The description goes into every agent's system prompt: always shown, changed or not.
            let (old_desc, old) = crate::ai::skills::get(app, args["name"].as_str().unwrap_or("")).map(|s| (s.description, s.body)).unwrap_or_default();
            let desc = args["description"].as_str().unwrap_or("");
            let desc_diff = if old_desc == desc { format!("  {desc}\n") } else { format!("- {old_desc}\n+ {desc}\n") };
            return Ok(format!(
                "--- skill {} description (in every agent's instructions)\n{desc_diff}--- skill {} text\n{}",
                args["name"].as_str().unwrap_or(""),
                args["name"].as_str().unwrap_or(""),
                line_diff(&old, args["body"].as_str().unwrap_or(""))
            ));
        }
        "update_content" => {
            let id = args["id"].as_i64().unwrap_or(0);
            let p = app.get_post(id).ok_or("No such post.")?;
            let mut d = String::new();
            if let Some(t) = args["title"].as_str() {
                d.push_str(&format!("--- title\n- {}\n+ {}\n", p.title, t));
            }
            if let Some(t) = args["content"].as_str() {
                d.push_str("--- content\n");
                d.push_str(&line_diff(&p.content, t));
            }
            if let Some(t) = args["excerpt"].as_str() {
                d.push_str(&format!("--- excerpt\n- {}\n+ {}\n", p.excerpt, t));
            }
            if let Some(m) = args["meta"].as_object() {
                for (k, v) in m {
                    let label = match k.as_str() {
                        crate::seo::META_TITLE => "search title",
                        crate::seo::META_DESCRIPTION => "search description",
                        crate::seo::META_NOINDEX => "noindex",
                        other => other,
                    };
                    d.push_str(&format!("--- {label}\n- {}\n+ {}\n", app.post_meta(id, k), v.as_str().unwrap_or("")));
                }
            }
            if let Some(f) = args["featured_image"].as_i64() {
                let show = |i: i64| if i > 0 { app.get_post(i).map(|m| format!("#{i} {}", crate::media::attachment_url(app, &m))).unwrap_or(format!("#{i}")) } else { "none".into() };
                d.push_str(&format!("--- featured image\n- {}\n+ {}\n", show(app.post_meta(id, "_thumbnail_id").parse().unwrap_or(0)), show(f)));
            }
            if let Some(slug) = args["slug"].as_str() {
                let old_url = app.permalink(&p);
                d.push_str(&format!("--- address\n- {old_url}  (slug {})\n+ slug {slug}\n", p.name));
                if p.status == "publish" {
                    d.push_str(&format!("  The old address will redirect (301) to the new one (Tools › Redirects).\n"));
                }
            }
            return Ok(d);
        }
        "publish_content" => {
            // Publishing shows exactly what goes live, not only its title.
            let p = app.get_post(args["id"].as_i64().unwrap_or(0)).ok_or("No such post.")?;
            Ok(format!("--- publish ({} → publish)\n+ title: {}\n{}", p.status, p.title, line_diff("", &p.content)))
        }
        _ => Ok(String::new()),
    }
}

/// A fingerprint of the live state a proposal was made against (None: nothing to compare).
fn base(app: &App, kind: &str, args: &Value) -> Option<String> {
    let d = match kind {
        "skill" | "update_content" | "publish_content" => live_diff(app, kind, args).ok()?,
        k if crate::ai::site_tools::KINDS.contains(&k) => crate::ai::site_tools::diff(app, k, args)?,
        _ => return None,
    };
    Some(crate::util::sha256_hex(d.as_bytes()))
}

fn target_dir(app: &App, kind: &str, slug: &str) -> PathBuf {
    if kind == "theme" {
        app.cfg.themes_dir().join(slug)
    } else {
        app.cfg.plugins_dir().join(slug)
    }
}

/// The frozen copy of a proposed install: what the owner sees in the diff is exactly what gets
/// installed, whatever happens in the workspace afterwards.
/// The largest diff shown for approval; bigger proposals are refused, never shown in part.
const MAX_DIFF: usize = 2 << 20;

pub fn payload_dir(app: &App, id: &str) -> PathBuf {
    dir(app).join(format!("{id}.payload"))
}

/// A fingerprint of every file in a folder (paths and contents).
pub fn tree_hash(dir: &Path) -> String {
    let mut files = workspace::walk(dir, 100_000);
    files.sort();
    let mut all = String::new();
    for (rel, _) in files {
        let data = std::fs::read(dir.join(&rel)).unwrap_or_default();
        all.push_str(&format!("{rel}\0{}\n", crate::util::sha256_hex(&data)));
    }
    crate::util::sha256_hex(all.as_bytes())
}

pub fn snapshot_dir(app: &App, id: &str) -> PathBuf {
    ai_dir(app).join("snapshots").join(id)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for (rel, _) in workspace::walk(from, 100_000) {
        let dest = to.join(&rel);
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::copy(from.join(&rel), &dest).map_err(|e| e.to_string())?;
    }
    // Keep markers (hidden files are skipped by walk).
    if from.join(".rp-ai").exists() {
        let _ = std::fs::copy(from.join(".rp-ai"), to.join(".rp-ai"));
    }
    Ok(())
}

/// Approve and apply a pending change (called only from a person's click).
/// One approval at a time: two clicks at once must not apply a change twice.
static APPROVING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

pub fn approve(app: &App, id: &str, user: i64) -> Result<Value, String> {
    let _one = APPROVING.lock();
    let mut c = get(app, id).ok_or("No such change.")?;
    if c["status"] != "pending" {
        return Err(format!("This change is already {}.", c["status"].as_str().unwrap_or("")));
    }
    let args = c["args"].clone();
    may_change(app, &c, user, "Approving")?;
    if let Some(was) = c["base"].as_str() {
        if base(app, c["kind"].as_str().unwrap_or(""), &args).as_deref() != Some(was) {
            return Err("What this change edits was changed since it was proposed, so the diff you saw is out of date. Reject it and ask the agent to propose it again.".into());
        }
    }
    let result: Result<(String, Value), String> = (|| match c["kind"].as_str().unwrap_or("") {
        "install" => {
            if app.cfg.disallow_file_mods {
                return Err("Installing is turned off on this site (disallow_file_mods).".into());
            }
            let project = args["project"].as_str().unwrap_or("");
            // Only the copy frozen at proposal time, and only if it is untouched.
            let src = payload_dir(app, id);
            if !src.is_dir() || c["payload_hash"].as_str() != Some(tree_hash(&src).as_str()) {
                return Err("The proposed files are missing or were changed after the proposal, so they don't match the diff you saw. Ask the agent to propose the install again.".into());
            }
            let kind = c["project_kind"].as_str().unwrap_or_else(|| workspace::project_kind(&src)).to_string();
            let kind = kind.as_str();
            let target = target_dir(app, kind, project);
            // Edits to the installed copy after the proposal would be undone without anyone seeing.
            if target.exists() && !c["live_hashes"].is_null() && c["live_hashes"] != json!(workspace::file_hashes(&target)) {
                return Err(format!(
                    "The installed “{project}” was changed after this was proposed, so installing it would undo those changes. Ask the agent to bring them into its copy and propose again."
                ));
            }
            // A merged directory update whose release has since been withdrawn isn't installed.
            if let Ok(ws) = workspace::project_dir(app, project) {
                let upstream = std::fs::read_to_string(ws.join(".rp-origin.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|o| o["upstream"].clone()).unwrap_or(Value::Null);
                if let (Some(k), Some(sl)) = (upstream["kind"].as_str(), upstream["slug"].as_str()) {
                    if let Some(e) = crate::directory_custom::withdrawn_merge(app, k, sl) {
                        return Err(e);
                    }
                }
            }
            let mut undo = json!({"kind": kind, "target": target, "existed": target.exists(),
                "prev_theme": app.opt("stylesheet"), "plugin_was_active": app.plugins.is_active(project)});
            if target.exists() {
                if kind == "plugin" && app.plugins.is_active(project) {
                    app.plugins.deactivate(app, project);
                }
                copy_tree(&target, &snapshot_dir(app, id))?;
            }
            // Settings, credentials, data and installed dependencies the agent's copy never had
            // stay: moved aside (all or nothing), then back into the new folder. What an earlier
            // attempt left aside goes back first and is never thrown away.
            let aside = payload_dir(app, &format!("{id}-kept"));
            if aside.is_dir() && target.exists() {
                workspace::restore_private(&target, &aside)?;
            }
            if target.exists() {
                workspace::keep_private(&target, &aside)?;
                if let Err(e) = std::fs::remove_dir_all(&target) {
                    let _ = workspace::restore_private(&target, &aside);
                    return Err(e.to_string());
                }
            }
            copy_tree(&src, &target)?;
            workspace::restore_private(&target, &aside)?;
            // The workspace copy now matches what's installed: later edits to either are told apart.
            if let Ok(ws) = workspace::project_dir(app, project) {
                if ws.is_dir() {
                    // A merged directory update: its new version is the untouched base from now on.
                    let upstream = std::fs::read_to_string(ws.join(".rp-origin.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|o| o["upstream"].clone()).unwrap_or(Value::Null);
                    if upstream.is_object() {
                        crate::directory_custom::merged_installed(app, &upstream);
                    }
                    let _ = workspace::write_origin(&ws, kind, &workspace::installed_version(kind, &target), &workspace::file_hashes(&target).unwrap_or_default(), &[]);
                }
            }
            crate::themes::flush_templates();
            let _ = std::fs::write(target.join(".rp-ai"), format!("installed by change {id}\n"));
            if kind == "theme" && crate::tailwind::input(&target).is_some() {
                crate::tailwind::build(app, &target)?;
            }
            let mut msg = format!("Installed {kind} “{project}”.");
            if args["activate"].as_bool().unwrap_or(false) || undo["plugin_was_active"] == json!(true) {
                if kind == "theme" {
                    crate::themes::switch(app, project)?;
                    msg.push_str(" Activated it.");
                } else {
                    match app.plugins.activate_with(app, project, false) {
                        Ok(()) => {
                            msg.push_str(" Activated it.");
                            // Add-ons built on it load its new version too.
                            for (s, e) in app.plugins.reload_dependents(app, &[project.to_string()], &[]) {
                                msg.push_str(&format!(" “{s}”, which needs it, could not be reloaded: {e}"));
                            }
                        }
                        Err(e) => {
                            undo["activate_error"] = json!(e);
                            msg.push_str(&format!(" It could not be activated: {e}"));
                        }
                    }
                }
            }
            Ok((msg, undo))
        }
        "skill" => {
            let name = args["name"].as_str().unwrap_or("");
            let prev = crate::ai::skills::save(app, name, args["description"].as_str().unwrap_or(""), args["body"].as_str().unwrap_or(""))?;
            Ok((format!("Saved skill “{name}”."), json!({"name": name, "prev": prev})))
        }
        "activate_theme" => {
            let slug = args["slug"].as_str().unwrap_or("");
            let prev = app.opt("stylesheet");
            crate::themes::switch(app, slug)?;
            Ok((format!("Activated theme “{slug}”."), json!({"prev_theme": prev})))
        }
        "activate_plugin" => {
            let slug = args["slug"].as_str().unwrap_or("");
            app.plugins.activate(app, slug)?;
            Ok((format!("Activated plugin “{slug}”."), json!({})))
        }
        "directory_install" => {
            let (kind, slug) = (args["kind"].as_str().unwrap_or(""), args["slug"].as_str().unwrap_or(""));
            // Exactly what the owner saw: same version, same publisher.
            let p = crate::directory::find(kind, slug).ok_or("It isn't in the directory any more.")?;
            if Some(p.version.as_str()) != args["version"].as_str() || Some(p.key.as_str()) != args["key"].as_str() || Some(p.sha256.as_str()) != args["sha256"].as_str() {
                return Err("The directory listing changed since this was proposed. Reject it and ask for a new proposal.".into());
            }
            let activate = args["activate"] == json!(true);
            let undo = json!({"was_active": kind == "plugin" && app.plugins.is_active(slug), "prev_theme": app.opt("stylesheet")});
            // This listing, as checked: not looked up again.
            let msg = crate::directory::install_exact(app, &p, activate)?;
            Ok((msg, undo))
        }
        "directory_contribute" => {
            let (kind, slug) = (args["kind"].as_str().unwrap_or(""), args["slug"].as_str().unwrap_or(""));
            let (digest, repo) = (args["digest"].as_str().unwrap_or(""), args["repo"].as_str().unwrap_or(""));
            if digest.is_empty() || repo.is_empty() {
                return Err("Reject it and ask for a new proposal.".into());
            }
            let url = crate::directory_custom::contribute(app, kind, slug, args["title"].as_str().unwrap_or(""), args["description"].as_str().unwrap_or(""), Some((digest, repo)))?;
            Ok((format!("Sent as a pull request: {url}"), json!({})))
        }
        "directory_publish" => {
            let (kind, slug) = (args["kind"].as_str().unwrap_or(""), args["slug"].as_str().unwrap_or(""));
            // The version the owner saw: an edit since then needs a new proposal.
            let it = crate::directory_publish::item(app, kind, slug)?;
            if Some(it.version.as_str()) != args["version"].as_str() {
                return Err("The version changed since this was proposed. Reject it and ask the agent to propose again.".into());
            }
            let out = crate::directory_publish::publish(app, kind, slug, Some(args["digest"].as_str().unwrap_or("-")))?;
            Ok((out.message(&it), json!({})))
        }
        "deactivate_plugin" => {
            let slug = args["slug"].as_str().unwrap_or("");
            app.plugins.can_deactivate(app, slug)?;
            app.plugins.deactivate(app, slug);
            Ok((format!("Deactivated plugin “{slug}”."), json!({})))
        }
        "update_content" | "publish_content" => {
            let pid = args["id"].as_i64().unwrap_or(0);
            let p = app.get_post(pid).ok_or("The post no longer exists.")?;
            let mut undo = json!({"id": pid, "title": p.title, "content": p.content, "excerpt": p.excerpt, "status": p.status, "slug": p.name});
            // Only the page's own search and share fields, as checked when proposed.
            let meta: Vec<(String, String)> = args["meta"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, _)| [crate::seo::META_TITLE, crate::seo::META_DESCRIPTION, crate::seo::META_NOINDEX].contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect();
            for (k, _) in &meta {
                undo["meta"][k] = json!(app.post_meta(pid, k));
            }
            if args["featured_image"].is_i64() {
                undo["featured_image"] = json!(app.post_meta(pid, "_thumbnail_id").parse::<i64>().unwrap_or(0));
            }
            let mut input = PostInput { id: pid, ..Default::default() };
            if c["kind"] == "publish_content" {
                input.status = Some("publish".into());
            } else {
                input.title = args["title"].as_str().map(String::from);
                input.content = args["content"].as_str().map(String::from);
                input.excerpt = args["excerpt"].as_str().map(String::from);
                input.name = args["slug"].as_str().map(String::from);
                input.meta = meta;
                input.featured_media = args["featured_image"].as_i64();
            }
            crate::app::set_current_user(user);
            app.save_post(input)?;
            Ok((if c["kind"] == "publish_content" { format!("Published “{}”.", p.title) } else { format!("Updated “{}”.", p.title) }, undo))
        }
        "redirect" => {
            let existing = match args["action"].as_str().unwrap_or("save") {
                "delete" => crate::redirects::get(app, args["id"].as_i64().unwrap_or(0)),
                _ => crate::redirects::find(app, args["source"].as_str().unwrap_or("")),
            };
            let undo = json!({"prev": existing.as_ref().map(|r| r.json())});
            if args["action"] == "delete" {
                let r = existing.ok_or("That redirect no longer exists.")?;
                crate::redirects::delete(app, r.id)?;
                return Ok((format!("Deleted the redirect from {}.", r.source), undo));
            }
            let id = crate::redirects::save(
                app,
                existing.map(|r| r.id).unwrap_or(0),
                args["source"].as_str().unwrap_or(""),
                args["target"].as_str().unwrap_or(""),
                args["code"].as_i64().unwrap_or(301),
                args["note"].as_str().unwrap_or(""),
            )?;
            Ok((format!("Saved redirect #{id}: {} → {}.", args["source"].as_str().unwrap_or(""), args["target"].as_str().unwrap_or("")), json!({"prev": undo["prev"], "id": id})))
        }
        "finish_migration" => Ok((crate::wpmigrate::finish::start(app, user)?, json!({}))),
        "wp_conversion" => crate::wpmigrate::convert::apply(app, c["args"]["what"].as_str().unwrap_or("")),
        "plugin_tool" => {
            let (slug, tool) = (args["slug"].as_str().unwrap_or(""), args["tool"].as_str().unwrap_or(""));
            if !app.registry.read().ai_tools.iter().any(|t| t.source == slug && t.tool == tool) {
                return Err(format!("The plugin “{slug}” no longer offers {tool}."));
            }
            let out = crate::ai::tools::call_plugin_tool(app, slug, tool, &args["args"], user, c["agent"].as_str().unwrap_or(""))?;
            Ok((out.chars().take(4000).collect(), json!({})))
        }
        "mcp_tool" => {
            match crate::ai::mcp_client::find(app, args["key"].as_str().unwrap_or(""), None) {
                Some((srv, t)) if srv["id"] == args["server"] && t["name"] == args["tool"] => {}
                _ => return Err("That external tool is no longer available (the server was changed or removed).".into()),
            }
            crate::app::set_current_user(user);
            let out = crate::ai::mcp_client::call(app, args["key"].as_str().unwrap_or(""), &args["args"], c["conversation"].as_str().unwrap_or(""))?;
            Ok((out.chars().take(4000).collect(), json!({})))
        }
        k if crate::ai::site_tools::KINDS.contains(&k) => {
            crate::app::set_current_user(user);
            crate::ai::site_tools::apply(app, &c).unwrap_or_else(|| Err("Unknown change.".into()))
        }
        other => Err(format!("Unknown change kind “{other}”.")),
    })();
    c["decided_by"] = json!(user);
    c["decided_at"] = json!(now());
    // The frozen copy has served its purpose (the live copy and the snapshot remain).
    let _ = std::fs::remove_dir_all(payload_dir(app, id));
    match result {
        Ok((msg, undo)) => {
            c["status"] = json!("applied");
            c["result"] = json!(msg);
            c["undo"] = undo;
        }
        Err(e) => {
            c["status"] = json!("failed");
            c["result"] = json!(e);
        }
    }
    save(app, &c)?;
    audit(app, json!({"event": "change_decided", "change": id, "status": c["status"], "user": user, "result": c["result"]}));
    // A change that went live must leave the site working; otherwise undo it at once.
    let live = matches!(c["kind"].as_str(), Some("activate_theme" | "activate_plugin" | "deactivate_plugin"))
        || (c["kind"] == "directory_install" && (c["args"]["activate"] == json!(true) || c["undo"]["was_active"] == json!(true) || c["undo"]["prev_theme"] == c["args"]["slug"]))
        || (c["kind"] == "install" && (c["args"]["activate"] == json!(true) || c["undo"]["plugin_was_active"] == json!(true)));
    if c["status"] == "applied" && live {
        if let Err(problem) = health_check(app) {
            let undone = rollback(app, id, user);
            let mut c2 = get(app, id).unwrap_or(c.clone());
            match &undone {
                Ok(_) => {
                    c2["result"] = json!(format!("Applied, but the site failed a health check ({problem}), so it was rolled back automatically."));
                    c2["auto_rolled_back"] = json!(true);
                }
                Err(e) => c2["result"] = json!(format!("Applied, but the site failed a health check ({problem}), and it couldn't be rolled back automatically: {e} Fix it now.")),
            }
            save(app, &c2)?;
            audit(app, json!({"event": "auto_rollback", "change": id, "reason": problem}));
            notify(app, &c2);
            return Ok(c2);
        }
        watch(id, user);
    }
    notify(app, &c);
    Ok(c)
}

/// Render a few public pages as a visitor would; any error or 5xx fails the check.
pub fn health_check(app: &App) -> Result<(), String> {
    let mut paths = vec!["/".to_string()];
    let (posts, _) = app.query_posts(&crate::posts::PostQuery { per_page: 1, ..Default::default() });
    if let Some(p) = posts.first() {
        let link = app.permalink(p);
        let home = app.home_url("/");
        paths.push(format!("/{}", link.strip_prefix(&home).unwrap_or(&link).trim_start_matches('/')));
    }
    let prev = crate::app::ctx();
    crate::app::set_ctx(crate::app::RequestCtx::default());
    let mut result = Ok(());
    for path in &paths {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::frontend::render_path(app, path)));
        match r {
            Ok(Ok((status, _))) if status < 500 => {}
            Ok(Ok((status, _))) => result = Err(format!("{path} answered {status}")),
            Ok(Err(e)) => result = Err(format!("{path}: {}", e.lines().next().unwrap_or("").chars().take(200).collect::<String>())),
            Err(_) => result = Err(format!("{path} crashed")),
        }
        if result.is_err() {
            break;
        }
    }
    crate::app::set_ctx(prev);
    result
}

// After a change goes live, server errors in the next minutes undo it too.
struct Watch {
    id: String,
    user: i64,
    since: std::time::Instant,
    errors: u32,
}
static WATCH: parking_lot::Mutex<Option<Watch>> = parking_lot::Mutex::new(None);
const WATCH_FOR: std::time::Duration = std::time::Duration::from_secs(15 * 60);
const WATCH_ERRORS: u32 = 3;

fn watch(id: &str, user: i64) {
    *WATCH.lock() = Some(Watch { id: id.to_string(), user, since: std::time::Instant::now(), errors: 0 });
}

/// Called for every response: repeated 5xx errors soon after a change roll it back.
pub fn record_status(app: &App, status: u16) {
    if status < 500 {
        return;
    }
    let target = {
        let mut w = WATCH.lock();
        match w.as_mut() {
            Some(x) if x.since.elapsed() < WATCH_FOR => {
                x.errors += 1;
                if x.errors >= WATCH_ERRORS {
                    w.take().map(|x| (x.id, x.user))
                } else {
                    None
                }
            }
            Some(_) => {
                *w = None;
                None
            }
            None => None,
        }
    };
    if let Some((id, user)) = target {
        // Errors a visitor can cause on purpose (bad input to a route) don't undo an approved
        // change: only when the site's own pages fail too.
        if health_check(app).is_ok() {
            *WATCH.lock() = Some(Watch { id, user, since: std::time::Instant::now(), errors: 0 });
            return;
        }
        if rollback(app, &id, user).is_ok() {
            if let Some(mut c) = get(app, &id) {
                c["result"] = json!(format!("Rolled back automatically: the site answered with server errors {WATCH_ERRORS} times after this change."));
                c["auto_rolled_back"] = json!(true);
                let _ = save(app, &c);
                notify(app, &c);
            }
            audit(app, json!({"event": "auto_rollback", "change": id, "reason": "server errors"}));
            app.log(&format!("change {id} rolled back automatically after repeated server errors"));
        }
    }
}

pub fn reject(app: &App, id: &str, user: i64, note: &str) -> Result<Value, String> {
    let mut c = get(app, id).ok_or("No such change.")?;
    if c["status"] != "pending" {
        return Err("This change is no longer pending.".into());
    }
    c["status"] = json!("rejected");
    let _ = std::fs::remove_dir_all(payload_dir(app, id));
    c["decided_by"] = json!(user);
    c["decided_at"] = json!(now());
    if !note.is_empty() {
        c["result"] = json!(note);
    }
    save(app, &c)?;
    audit(app, json!({"event": "change_decided", "change": id, "status": "rejected", "user": user}));
    notify(app, &c);
    Ok(c)
}

/// Undo an applied change from its snapshot.
/// Whether an applied change of this kind can be undone (running a plugin's or an external
/// service's tool can't: what it did happened outside RustPress's records).
pub fn can_roll_back(c: &Value) -> bool {
    !matches!(c["kind"].as_str().unwrap_or(""), "plugin_tool" | "mcp_tool" | "finish_migration" | "directory_publish" | "directory_contribute")
}

/// Approving or undoing a change needs the right to make that change yourself, not only access
/// to the AI screens.
fn may_change(app: &App, c: &Value, user: i64, what: &str) -> Result<(), String> {
    let pid = c["args"]["id"].as_i64();
    let need: (&str, Option<i64>) = match c["kind"].as_str().unwrap_or("") {
        "install" if c["project_kind"] == "theme" => ("install_themes", None),
        "install" => ("install_plugins", None),
        "directory_install" if c["args"]["kind"] == "theme" && c["args"]["activate"] == json!(true) && !app.user_can(user, "switch_themes", None) => ("switch_themes", None),
        "directory_install" if c["args"]["kind"] == "theme" => ("install_themes", None),
        "directory_install" if c["args"]["activate"] == json!(true) && !app.user_can(user, "activate_plugins", None) => ("activate_plugins", None),
        "directory_install" => ("install_plugins", None),
        "activate_theme" => ("switch_themes", None),
        "activate_plugin" | "deactivate_plugin" => ("activate_plugins", None),
        "update_content" => ("edit_post", pid),
        "publish_content" => ("publish_post", pid),
        _ => ("manage_options", None),
    };
    if !app.user_can(user, need.0, need.1) {
        return Err(format!("{what} this needs the “{}” capability, which your account doesn't have.", need.0));
    }
    Ok(())
}

pub fn rollback(app: &App, id: &str, user: i64) -> Result<Value, String> {
    let mut c = get(app, id).ok_or("No such change.")?;
    if c["status"] != "applied" {
        return Err("Only applied changes can be rolled back.".into());
    }
    may_change(app, &c, user, "Rolling back")?;
    if c["kind"] == "install" && app.cfg.disallow_file_mods {
        return Err("Changing installed code is turned off on this site (disallow_file_mods).".into());
    }
    let undo = c["undo"].clone();
    let res: Result<String, String> = (|| match c["kind"].as_str().unwrap_or("") {
        "install" => {
            let project = c["args"]["project"].as_str().unwrap_or("");
            let kind = undo["kind"].as_str().unwrap_or("plugin");
            let target = target_dir(app, kind, project);
            // Never remove the live copy unless the previous version can be put back.
            if undo["existed"] == json!(true) && !snapshot_dir(app, id).is_dir() {
                return Err("The saved copy from before this change was removed by the automatic cleanup (it keeps the newest change per project and anything from the last 90 days), so it can't be rolled back. Nothing was changed.".into());
            }
            if kind == "plugin" && app.plugins.is_active(project) {
                app.plugins.deactivate(app, project);
            }
            if kind == "theme" && app.opt("stylesheet") == project {
                let prev = undo["prev_theme"].as_str().unwrap_or(crate::themes::DEFAULT_THEME);
                let prev = if prev == project && undo["existed"] != json!(true) { crate::themes::DEFAULT_THEME } else { prev };
                let _ = crate::themes::switch(app, prev);
            }
            // The current settings and data win over the snapshot's older ones.
            let aside = payload_dir(app, &format!("{id}-kept-rollback"));
            if aside.is_dir() && target.exists() {
                workspace::restore_private(&target, &aside)?;
            }
            if target.exists() {
                if undo["existed"] == json!(true) {
                    workspace::keep_private(&target, &aside)?;
                }
                if let Err(e) = std::fs::remove_dir_all(&target) {
                    let _ = workspace::restore_private(&target, &aside);
                    return Err(e.to_string());
                }
            }
            if undo["existed"] == json!(true) {
                copy_tree(&snapshot_dir(app, id), &target)?;
                workspace::restore_private(&target, &aside)?;
                // The agent's copy isn't replaced by the rolled-back files: its differences now
                // count as its own changes.
                if let Ok(ws) = workspace::project_dir(app, project) {
                    if ws.is_dir() {
                        let _ = workspace::write_origin(&ws, kind, &workspace::installed_version(kind, &target), &workspace::file_hashes(&target).unwrap_or_default(), &[]);
                    }
                }
                if kind == "plugin" && undo["plugin_was_active"] == json!(true) {
                    // Add-ons built on it go back to its old version too (activate reloads them).
                    let _ = app.plugins.activate(app, project);
                }
                if kind == "theme" && undo["prev_theme"].as_str() == Some(project) {
                    let _ = crate::themes::switch(app, project);
                }
                Ok(format!("Restored the previous “{project}”."))
            } else {
                Ok(format!("Removed “{project}”."))
            }
        }
        "skill" => {
            let name = undo["name"].as_str().unwrap_or("");
            match undo["prev"].as_str() {
                Some(prev) => {
                    let (n, d, b) = crate::ai::skills::parse(prev).ok_or("The previous version can't be read.")?;
                    crate::ai::skills::save(app, &n, &d, &b)?;
                    Ok("Restored the previous version of the skill.".into())
                }
                None => {
                    crate::ai::skills::delete(app, name);
                    Ok("Removed the skill.".into())
                }
            }
        }
        "redirect" => match undo["prev"].as_object() {
            Some(prev) => {
                let g = |k: &str| prev.get(k).cloned().unwrap_or_default();
                crate::redirects::save(
                    app,
                    if c["args"]["action"] == "delete" { 0 } else { g("id").as_i64().unwrap_or(0) },
                    g("source").as_str().unwrap_or(""),
                    g("target").as_str().unwrap_or(""),
                    g("code").as_i64().unwrap_or(301),
                    g("note").as_str().unwrap_or(""),
                )?;
                Ok("Restored the previous redirect.".into())
            }
            None => {
                if let Some(id) = undo["id"].as_i64() {
                    crate::redirects::delete(app, id)?;
                }
                Ok("Removed the redirect.".into())
            }
        },
        "wp_conversion" => crate::wpmigrate::convert::undo(app, &undo),
        "activate_theme" => {
            crate::themes::switch(app, undo["prev_theme"].as_str().unwrap_or(crate::themes::DEFAULT_THEME))?;
            Ok("Switched back to the previous theme.".into())
        }
        "activate_plugin" => {
            app.plugins.deactivate(app, c["args"]["slug"].as_str().unwrap_or(""));
            Ok("Deactivated the plugin again.".into())
        }
        // Undo what went live; the files stay installed (remove them on Plugins or Themes).
        "directory_install" => {
            let slug = c["args"]["slug"].as_str().unwrap_or("");
            if c["args"]["kind"] == "theme" {
                let prev = undo["prev_theme"].as_str().unwrap_or(crate::themes::DEFAULT_THEME);
                if prev == slug {
                    return Err("This updated the active theme; the previous version isn't kept. Activate another theme on Themes.".into());
                }
                if c["args"]["activate"] == json!(true) {
                    crate::themes::switch(app, prev)?;
                    return Ok("Switched back to the previous theme; the new one stays installed.".into());
                }
                Err("Nothing went live to undo; delete the theme on Themes if you don't want it.".into())
            } else if undo["was_active"] != json!(true) && app.plugins.is_active(slug) {
                app.plugins.deactivate(app, slug);
                Ok("Deactivated the plugin; it stays installed (delete it on Plugins).".into())
            } else {
                Err("An update can't be undone here; the previous version isn't kept.".into())
            }
        }
        "deactivate_plugin" => {
            let slug = c["args"]["slug"].as_str().unwrap_or("");
            app.plugins.activate(app, slug)?;
            Ok("Activated the plugin again.".into())
        }
        "update_content" | "publish_content" => {
            crate::app::set_current_user(user);
            app.save_post(PostInput {
                id: undo["id"].as_i64().unwrap_or(0),
                title: undo["title"].as_str().map(String::from),
                content: undo["content"].as_str().map(String::from),
                excerpt: undo["excerpt"].as_str().map(String::from),
                status: undo["status"].as_str().map(String::from),
                name: undo["slug"].as_str().filter(|_| c["args"]["slug"].is_string()).map(String::from),
                meta: undo["meta"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect(),
                featured_media: undo["featured_image"].as_i64(),
                ..Default::default()
            })?;
            Ok("Restored the previous version.".into())
        }
        k if crate::ai::site_tools::KINDS.contains(&k) => {
            crate::app::set_current_user(user);
            crate::ai::site_tools::undo(app, &c, &undo).unwrap_or_else(|| Err("This change can't be rolled back.".into()))
        }
        _ => Err("This change can't be rolled back.".into()),
    })();
    let msg = res?;
    c["status"] = json!("rolled_back");
    c["rolled_back_by"] = json!(user);
    c["rolled_back_at"] = json!(now());
    c["result"] = json!(msg);
    save(app, &c)?;
    audit(app, json!({"event": "change_rolled_back", "change": id, "user": user}));
    notify(app, &c);
    Ok(c)
}

fn notify(app: &App, c: &Value) {
    // Decided: its "needs approval" notification is done, and every admin's badge changes.
    for uid in crate::notify::admins(app) {
        let mut items = crate::notify::list(app, uid);
        let g = format!("change-{}", c["id"].as_str().unwrap_or(""));
        if items.iter().any(|n| n["group"] == g.as_str() && n["read"] != true) {
            for n in items.iter_mut().filter(|n| n["group"] == g.as_str()) {
                n["read"] = json!(true);
            }
            app.set_user_meta(uid, "rp_notifications", &Value::Array(items).to_string());
        }
    }
    crate::notify::badges_admins(app);
    let conv = c["conversation"].as_str().unwrap_or("");
    if conv.is_empty() {
        return;
    }
    let text = format!(
        "Change {} ({}) was {}: {}",
        c["id"].as_str().unwrap_or(""),
        c["summary"].as_str().unwrap_or(""),
        c["status"].as_str().unwrap_or("").replace('_', " "),
        c["result"].as_str().unwrap_or("")
    );
    crate::ai::agent::note(app, conv, "change", &text, json!({"change": c["id"], "status": c["status"], "rollback": can_roll_back(c)}));
}

// ------------------------------------------------------------------ diffs

/// A unified-style line diff (LCS), for review screens.
pub fn line_diff(old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    if a.len() * b.len() > 4_000_000 {
        // Too big to align line by line: show every old and every new line, nothing hidden.
        let mut out = format!("@@ large change: {} lines replaced by {} lines, shown in full @@\n", a.len(), b.len());
        for l in &a {
            out.push_str(&format!("- {l}\n"));
        }
        for l in &b {
            out.push_str(&format!("+ {l}\n"));
        }
        return out;
    }
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    let mut ops: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            ops.push((' ', a[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(('-', a[i]));
            i += 1;
        } else {
            ops.push(('+', b[j]));
            j += 1;
        }
    }
    ops.extend(a[i..].iter().map(|l| ('-', *l)));
    ops.extend(b[j..].iter().map(|l| ('+', *l)));
    // Keep 2 lines of context around changes.
    let mut out = String::new();
    let changed: Vec<bool> = ops.iter().map(|o| o.0 != ' ').collect();
    let mut last_shown: Option<usize> = None;
    for (k, (op, line)) in ops.iter().enumerate() {
        let near = (k.saturating_sub(2)..=(k + 2).min(ops.len().saturating_sub(1))).any(|x| changed[x]);
        if near {
            if let Some(l) = last_shown {
                if k > l + 1 {
                    out.push_str("@@\n");
                }
            }
            out.push(*op);
            out.push(' ');
            out.push_str(line);
            out.push('\n');
            last_shown = Some(k);
        }
    }
    out
}

/// What installing `new` over `old` changes, file by file.
pub fn dir_diff(old: &Path, new: &Path) -> String {
    // Settings, data and dependencies of the installed copy are kept on install: not "removed".
    let olds: Vec<(String, u64)> = if old.exists() { workspace::walk(old, 5000).into_iter().filter(|(rel, _)| workspace::agent_visible(rel)).collect() } else { vec![] };
    let news = workspace::walk(new, 5000);
    let mut out = String::new();
    // Every file and every line is shown; a proposal too big to show in full is refused instead.
    for (rel, _) in &olds {
        if !new.join(rel).exists() {
            out.push_str(&format!("=== removed {rel}\n"));
        }
    }
    for (rel, _) in &news {
        let o = old.join(rel);
        let nn = new.join(rel);
        let nt = std::fs::read_to_string(&nn).ok();
        if !o.exists() {
            match nt {
                // Any file that is text is shown, whatever its extension: a template or script can't
                // hide in `assets/x.woff2`.
                Some(t) => {
                    out.push_str(&format!("=== added {rel}\n"));
                    for l in t.lines() {
                        out.push_str("+ ");
                        out.push_str(l);
                        out.push('\n');
                    }
                }
                _ => out.push_str(&format!("=== added {rel} (binary)\n")),
            }
        } else {
            let ot = std::fs::read_to_string(&o).ok();
            match (ot, nt) {
                (Some(a), Some(b)) if a != b => {
                    out.push_str(&format!("=== changed {rel}\n"));
                    out.push_str(&line_diff(&a, &b));
                }
                (None, None) => {
                    if std::fs::read(&o).ok() != std::fs::read(&nn).ok() {
                        out.push_str(&format!("=== changed {rel} (binary)\n"));
                    }
                }
                // Binary before, text now: show all of the new text.
                (None, Some(b)) => {
                    out.push_str(&format!("=== changed {rel} (was binary, now text)\n"));
                    for l in b.lines() {
                        out.push_str(&format!("+ {l}\n"));
                    }
                }
                (Some(_), None) => out.push_str(&format!("=== changed {rel} (now binary)\n")),
                _ => {}
            }
        }
    }
    if out.is_empty() {
        out.push_str("(no file changes)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn diff_marks_changes() {
        let d = super::line_diff("a\nb\nc", "a\nB\nc");
        assert!(d.contains("- b") && d.contains("+ B"));
    }
}
