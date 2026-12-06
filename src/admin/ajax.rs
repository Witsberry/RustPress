//! wp-admin/admin-ajax.php: the admin's background requests (WordPress's admin-ajax).
//!
//! Every request is a POST with `action` and a nonce; the answer is
//! `{"success": true|false, "data": …}` like wp_send_json_success / wp_send_json_error.
//! Plugins add their own actions with `add_action('wp_ajax_{action}')` (signed-in users) or
//! `wp_ajax_nopriv_{action}` (visitors); what they print is sent back.

use super::{svg, Screen};
use crate::app::{current_user_id, App};
use crate::http::{Req, Resp};
use crate::posts::PostInput;
use crate::util;
use serde_json::{json, Value};

fn success(data: Value) -> Resp {
    Resp::json(200, &json!({"success": true, "data": data})).header("Cache-Control", "no-store")
}

fn failure(status: u16, message: &str) -> Resp {
    Resp::json(status, &json!({"success": false, "data": {"message": message}})).header("Cache-Control", "no-store")
}

pub fn handle(app: &App, req: &Req) -> Resp {
    let action = req.param("action");
    if action.is_empty() {
        return Resp::text(400, "0");
    }
    let uid = current_user_id();
    if uid == 0 {
        // Visitors only reach actions a plugin opened to them.
        let hook = format!("wp_ajax_nopriv_{action}");
        if app.hooks.has(&hook) {
            return plugin_action(app, req, &hook);
        }
        return Resp::text(400, "0");
    }
    let s = Screen { app, req, uid };
    if !req.is_post() {
        return failure(405, "Use POST.");
    }
    let nonce_ok = |name: &str| {
        let n = if req.param("_ajax_nonce").is_empty() { req.param("_wpnonce") } else { req.param("_ajax_nonce") };
        app.verify_nonce(&n, name, uid, &crate::app::session_token())
    };
    match action.as_str() {
        "upload-attachment" => {
            if !nonce_ok("media-form") {
                return failure(403, "The link you followed has expired.");
            }
            if !s.can("upload_files") {
                return failure(403, "Sorry, you are not allowed to upload files.");
            }
            let Some(f) = req.files.first() else { return failure(400, "No file was uploaded.") };
            let parent = req.post.i64("post_id");
            if parent > 0 && !s.can_for("edit_post", parent) {
                return failure(403, "Sorry, you are not allowed to attach files to this post.");
            }
            match crate::media::upload(app, &f.filename, &f.data, None, parent) {
                Ok(id) => {
                    let a = app.get_post(id).unwrap_or_default();
                    let url = crate::media::attachment_url(app, &a);
                    success(
                        json!({"id": id, "title": a.title, "filename": f.filename, "url": url, "mime": a.mime_type, "is_image": a.mime_type.starts_with("image/"), "edit_link": s.url(&format!("post.php?post={id}&action=edit"))}),
                    )
                }
                Err(e) => failure(400, &e),
            }
        }
        "install-plugin" => {
            if !nonce_ok("plugin-upload") {
                return failure(403, "The link you followed has expired.");
            }
            if !s.can("install_plugins") {
                return failure(403, "Sorry, you are not allowed to install plugins on this site.");
            }
            let Some(f) = req.files.iter().find(|f| f.field == "pluginzip") else { return failure(400, "Please choose a plugin file to upload.") };
            if crate::plugins::installer::is_package(&f.filename, &f.data) {
                return match app.plugins.install_package(app, &f.data, req.post.has("replace")) {
                    Err(e) => failure(400, &e),
                    Ok((list, was_active)) => {
                        let (on, errors) = crate::plugins::installer::activate_package(app, &list, &was_active, req.post.has("activate"));
                        let names: Vec<String> = list.iter().map(|i| format!("{} ({})", i.name, i.signed_label())).collect();
                        let warnings: Vec<String> = list.iter().filter_map(|i| i.warning.clone()).collect();
                        success(
                            json!({"package": true, "name": names.join(", "), "count": list.len(), "replaced": list.iter().any(|i| i.replaced), "activated": !on.is_empty() && errors.is_empty(), "activation_error": if errors.is_empty() { Value::Null } else { json!(errors.join("; ")) }, "warning": if warnings.is_empty() { Value::Null } else { json!(warnings.join(" ")) }, "plugins_url": s.url("plugins.php")}),
                        )
                    }
                };
            }
            match app.plugins.install_upload(app, &f.filename, &f.data, req.post.has("replace")) {
                Err(e) => failure(400, &e),
                Ok(done) => {
                    let mut activated = false;
                    let mut activation_error = Value::Null;
                    if req.post.has("activate") {
                        match app.plugins.activate(app, &done.slug) {
                            Ok(()) => activated = true,
                            Err(e) => activation_error = json!(e),
                        }
                    }
                    let signed = done.signed_label();
                    success(
                        json!({"slug": done.slug, "name": done.name, "replaced": done.replaced, "warning": done.warning, "signed": signed, "signer": done.signer, "activated": activated, "activation_error": activation_error, "plugins_url": s.url("plugins.php")}),
                    )
                }
            }
        }
        "toggle-plugin" => {
            if !nonce_ok("toggle-plugin") {
                return failure(403, "The link you followed has expired.");
            }
            if !s.can("activate_plugins") {
                return failure(403, "Sorry, you are not allowed to manage plugins for this site.");
            }
            let slug = req.post.str("plugin");
            if req.post.str("status") == "active" {
                if let Err(e) = app.plugins.activate(app, &slug) {
                    return failure(400, &format!("Plugin could not be activated: {e}"));
                }
            } else {
                if let Err(e) = app.plugins.can_deactivate(app, &slug) {
                    return failure(400, &e);
                }
                app.plugins.deactivate(app, &slug);
            }
            success(json!({"plugin": slug, "active": app.plugins.is_active(&slug)}))
        }
        "moderate-comment" => {
            if !nonce_ok("moderate-comments") {
                return failure(403, "The link you followed has expired.");
            }
            if !s.can("moderate_comments") {
                return failure(403, "Sorry, you are not allowed to moderate comments.");
            }
            let id = req.post.i64("id");
            if app.get_comment(id).is_none() {
                return failure(404, "Invalid comment ID.");
            }
            if !s.can_for("edit_comment", id) {
                return failure(403, "Sorry, you are not allowed to edit this comment.");
            }
            match req.post.str("status").as_str() {
                "remove" => {
                    app.delete_comment(id, true);
                }
                "untrash" => {
                    app.untrash_comment(id);
                }
                other => {
                    if !app.set_comment_status(id, other) {
                        return failure(400, "Unknown status.");
                    }
                }
            }
            let status = app.get_comment(id).map(|c| c.approved).unwrap_or_else(|| "removed".into());
            let pending = app.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE comment_approved='0'", &[]);
            success(json!({"id": id, "status": status, "pending": pending}))
        }
        "trash-post" | "untrash-post" => {
            if !nonce_ok("bulk-posts") {
                return failure(403, "The link you followed has expired.");
            }
            let id = req.post.i64("id");
            if !s.can_for("delete_post", id) {
                return failure(403, "Sorry, you are not allowed to move this item to the Trash.");
            }
            let ok = if action == "trash-post" { app.trash_post(id) } else { app.untrash_post(id) };
            if !ok {
                return failure(400, "Nothing changed.");
            }
            success(json!({"id": id, "status": app.get_post(id).map(|p| p.status).unwrap_or_default()}))
        }
        // The dashboard's Screen Options and box order, for this user only.
        "dashboard-prefs" => {
            if !nonce_ok("dashboard-prefs") {
                return failure(403, "The link you followed has expired.");
            }
            let ids = |v: &serde_json::Value| -> Vec<String> {
                v.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str())
                    .filter(|x| !x.is_empty() && x.len() <= 130 && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                    .take(100)
                    .map(String::from)
                    .collect()
            };
            let hidden: serde_json::Value = serde_json::from_str(&req.param("hidden")).unwrap_or(json!([]));
            let order: serde_json::Value = serde_json::from_str(&req.param("order")).unwrap_or(json!({}));
            let mut prefs: serde_json::Value = serde_json::from_str(&app.user_meta(uid, super::DASHBOARD_PREFS)).unwrap_or(json!({}));
            if !prefs.is_object() {
                prefs = json!({});
            }
            if !req.param("hidden").is_empty() {
                prefs["hidden"] = json!(ids(&hidden));
            }
            if order.is_object() {
                prefs["order"] = json!({"normal": ids(&order["normal"]), "side": ids(&order["side"])});
            }
            app.set_user_meta(uid, super::DASHBOARD_PREFS, &prefs.to_string());
            success(prefs)
        }
        "save-draft" => {
            if !nonce_ok("add-post") {
                return failure(403, "The link you followed has expired.");
            }
            if !s.can("edit_posts") {
                return failure(403, "Sorry, you are not allowed to create posts.");
            }
            let title = req.post.str("post_title");
            let content = req.post.str("content");
            if title.trim().is_empty() && content.trim().is_empty() {
                return failure(400, "Write a title or some content first.");
            }
            match app.save_post(PostInput { post_type: Some("post".into()), title: Some(title), content: Some(content), status: Some("draft".into()), ..Default::default() }) {
                Ok(id) => {
                    let p = app.get_post(id).unwrap_or_default();
                    let date = util::parse_mysql(&p.date).map(|d| util::php_date("M jS, g:i a", &d)).unwrap_or_default();
                    success(
                        json!({"id": id, "title": if p.title.is_empty() { "(no title)".to_string() } else { p.title }, "date": date, "edit_link": s.url(&format!("post.php?post={id}&action=edit"))}),
                    )
                }
                Err(e) => failure(400, &e),
            }
        }
        // The open editor keeps its lock on the post (WordPress's heartbeat refresh), and learns
        // whether someone else is editing it.
        "rp-edit-lock" => {
            if !nonce_ok("block-preview") {
                return failure(403, "The link you followed has expired.");
            }
            let post_id = req.post.i64("post_id");
            if post_id <= 0 || app.get_post(post_id).is_none() || !s.can_for("edit_post", post_id) {
                return failure(403, "Sorry, you are not allowed to edit this.");
            }
            success(json!({"editing": super::editor::touch_lock(app, post_id, s.uid)}))
        }
        // The editor's live preview of a plugin block: rendered exactly like on the site.
        "rp-block-preview" => {
            if !nonce_ok("block-preview") {
                return failure(403, "The link you followed has expired.");
            }
            let post_id = req.post.i64("post_id");
            let post_type = req.post.str("post_type");
            let allowed = if post_id > 0 { s.can_for("edit_post", post_id) } else { s.can(&app.type_cap(if post_type.is_empty() { "post" } else { &post_type }, "create_posts")) };
            if !allowed {
                return failure(403, "Sorry, you are not allowed to edit this.");
            }
            // A whole block as markup (any block the editor can't show from its saved HTML: core
            // widgets, plugin blocks), rendered as on the site.
            let markup = req.post.str("markup");
            if !markup.is_empty() {
                if markup.len() > 200_000 {
                    return failure(413, "The block is too large to preview.");
                }
                let blocks = crate::blocks::parse_blocks(&markup);
                let mut names = Vec::new();
                fn collect(b: &crate::blocks::Block, out: &mut Vec<String>) {
                    if let Some(n) = &b.name {
                        out.push(n.clone());
                    }
                    b.inner_blocks.iter().for_each(|c| collect(c, out));
                }
                blocks.iter().for_each(|b| collect(b, &mut names));
                // A plugin's block (described or plain `blocks`) isn't run here when the plugin is
                // kept out of the admin.
                let owner_out = |n: &String| {
                    let owner = app.registry.read().blocks.get(n).cloned();
                    match owner {
                        Some(crate::hooks::Callback::Plugin(slug)) => !crate::plugins::scope::allows(app, &slug),
                        _ => false,
                    }
                };
                if names.iter().any(|n| owner_out(n) || crate::blocks::block_type(app, n).is_some_and(|bt| !crate::plugins::scope::allows(app, &bt.source))) {
                    return failure(404, "This block isn't offered by an active plugin.");
                }
                let html: String = blocks.iter().map(|b| crate::blocks::render_block(app, b)).collect();
                return success(json!({"html": html}));
            }
            let name = req.post.str("name");
            let Some(bt) = crate::blocks::block_type(app, &name) else { return failure(404, "This block isn't offered by an active plugin.") };
            if !crate::plugins::scope::allows(app, &bt.source) {
                return failure(404, "This block isn't offered by an active plugin.");
            }
            let raw = req.post.str("attributes");
            if raw.len() > 200_000 {
                return failure(413, "The block's settings are too large.");
            }
            let attrs: Value = serde_json::from_str(&raw).unwrap_or(json!({}));
            let b = crate::blocks::Block { name: Some(name), attrs: if attrs.is_object() { attrs } else { json!({}) }, ..Default::default() };
            success(json!({"html": crate::blocks::render_block(app, &b)}))
        }
        "add-term" => {
            if !nonce_ok("add-tag") {
                return failure(403, "The link you followed has expired.");
            }
            let tax = req.post.str("taxonomy");
            // As on the terms screen: a taxonomy kept out of the admin (menus, a plugin's
            // internal one) takes no terms from here. A non-public one with a screen (show_ui) does.
            let open = app.taxonomy(&tax).is_some_and(|t| t.show_ui());
            if !open || !s.can(&app.tax_cap(&tax, "edit_terms")) {
                return failure(403, "Sorry, you are not allowed to add terms.");
            }
            match app.insert_term(&req.post.str("tag-name"), &tax, &req.post.str("slug"), &req.post.str("description"), req.post.i64("parent").max(0)) {
                Ok(t) => success(
                    json!({"id": t.term_id, "name": t.name, "slug": t.slug, "description": t.description, "count": t.count, "parent": t.parent, "edit_link": s.url(&format!("term.php?taxonomy={}&tag_ID={}", t.taxonomy, t.term_id)), "view_link": app.term_link(&t)}),
                ),
                Err(e) => failure(400, e.split('|').next().unwrap_or("")),
            }
        }
        "icons" => success(json!({"up": svg("up", 16), "down": svg("down", 16), "close": svg("close", 16)})),
        other => {
            let hook = format!("wp_ajax_{other}");
            if app.hooks.has(&hook) {
                plugin_action(app, req, &hook)
            } else {
                Resp::text(400, "0")
            }
        }
    }
}

/// Run a plugin's wp_ajax_* action and send back what it printed.
fn plugin_action(app: &App, req: &Req, hook: &str) -> Resp {
    let action = req.param("action");
    // A plugin's exemption counts only when every handler of the action is that plugin's own.
    let owner = app.registry.read().csrf_except_ajax.iter().find(|(a, _)| *a == action).map(|(_, s)| s.clone());
    let exempt = owner.is_some_and(|slug| app.hooks.handlers(hook).iter().all(|h| h.source == slug)) || crate::csrf::site_exempt(app, &format!("/rp-admin/admin-ajax.php?action={action}"));
    if !exempt && !crate::csrf::check_req(app, req) {
        return crate::csrf::rejected(app, true);
    }
    // Nonces stay in: the plugin checks its own (check_ajax_referer); they are namespaced to it, so
    // they are no use for anything else.
    let params: serde_json::Map<String, Value> = req.get.0.iter().chain(req.post.0.iter()).map(|(k, v)| (k.clone(), json!(v))).collect();
    let out = crate::hooks::do_action(app, hook, &[Value::Object(params)]);
    let ct = if out.trim_start().starts_with('{') || out.trim_start().starts_with('[') { "application/json; charset=UTF-8" } else { "text/html; charset=UTF-8" };
    // Opened directly (a link to admin-ajax.php), a plugin's output must not run as an admin page:
    // sandboxed, no scripts. Scripts that fetch it read the text as before.
    Resp::new(200, ct, out)
        .header("Cache-Control", "no-store")
        .header("Content-Security-Policy", "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src * data:")
        .header("X-Content-Type-Options", "nosniff")
}
