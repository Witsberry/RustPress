//! The index, settings, types, taxonomies, statuses, search, plugins, themes and the
//! RustPress-specific `wp-rs/v1` namespace.

use super::{err, forbidden, no_route, ok, paged, RestReq, Result};
use crate::app::{ctx, App};
use crate::posts::PostQuery;
use crate::terms::TermQuery;
use crate::util;
use serde_json::{json, Map, Value};

pub fn index(app: &App) -> Value {
    let mut namespaces = vec!["wp/v2".to_string(), "rp/v1".to_string()];
    let mut routes = Map::new();
    for (route, methods) in core_routes(app) {
        let ns = route.trim_start_matches('/').split('/').take(2).collect::<Vec<_>>().join("/");
        routes.insert(route, json!({"namespace": ns, "methods": methods}));
    }
    // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
    // waits for it, and every later request waits behind that).
    let routes_snapshot6: Vec<_> = app.registry.read().routes.iter().cloned().collect();
    for pr in routes_snapshot6.iter() {
        if !namespaces.contains(&pr.namespace) {
            namespaces.push(pr.namespace.clone());
        }
        routes.insert(format!("/{}{}", pr.namespace, pr.route), json!({"namespace": pr.namespace, "methods": pr.methods}));
    }
    json!({
        "name": app.blogname(),
        "description": app.opt("blogdescription"),
        "url": app.site_url("").trim_end_matches('/'),
        "home": app.home_url("").trim_end_matches('/'),
        "gmt_offset": app.gmt_offset(),
        "timezone_string": app.opt("timezone_string"),
        "namespaces": namespaces,
        "authentication": {"application-passwords": {"endpoints": {"authorization": app.admin_url("profile.php#application-passwords")}}},
        "site_logo": 0,
        "site_icon": 0,
        "routes": routes,
        "rustpress": {"version": crate::app::VERSION, "database": format!("{:?}", app.db.dialect)},
    })
}

fn core_routes(app: &App) -> Vec<(String, Vec<&'static str>)> {
    let mut v = Vec::new();
    // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
    // waits for it, and every later request waits behind that).
    let post_types_snapshot7: Vec<_> = app.registry.read().post_types.iter().filter(|p| p.in_rest()).cloned().collect();
    for p in post_types_snapshot7.iter() {
        v.push((format!("/wp/v2/{}", p.rest_base), vec!["GET", "POST"]));
        v.push((format!("/wp/v2/{}/(?P<id>[\\d]+)", p.rest_base), vec!["GET", "POST", "PUT", "PATCH", "DELETE"]));
    }
    // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
    // waits for it, and every later request waits behind that).
    let taxonomies_snapshot8: Vec<_> = app.registry.read().taxonomies.iter().filter(|t| t.in_rest()).cloned().collect();
    for t in taxonomies_snapshot8.iter() {
        v.push((format!("/wp/v2/{}", t.rest_base), vec!["GET", "POST"]));
        v.push((format!("/wp/v2/{}/(?P<id>[\\d]+)", t.rest_base), vec!["GET", "POST", "PUT", "PATCH", "DELETE"]));
    }
    for (r, m) in [
        ("/wp/v2/comments", vec!["GET", "POST"]),
        ("/wp/v2/comments/(?P<id>[\\d]+)", vec!["GET", "POST", "PUT", "PATCH", "DELETE"]),
        ("/wp/v2/users", vec!["GET", "POST"]),
        ("/wp/v2/users/me", vec!["GET", "POST", "PUT", "PATCH", "DELETE"]),
        ("/wp/v2/users/(?P<id>[\\d]+)", vec!["GET", "POST", "PUT", "PATCH", "DELETE"]),
        ("/wp/v2/settings", vec!["GET", "POST", "PUT", "PATCH"]),
        ("/wp/v2/types", vec!["GET"]),
        ("/wp/v2/taxonomies", vec!["GET"]),
        ("/wp/v2/statuses", vec!["GET"]),
        ("/wp/v2/search", vec!["GET"]),
        ("/wp/v2/plugins", vec!["GET"]),
        ("/wp/v2/plugins/(?P<plugin>[^/]+)", vec!["POST", "PUT", "PATCH", "DELETE"]),
        ("/wp/v2/themes", vec!["GET"]),
        ("/rp/v1/host", vec!["POST"]),
        ("/rp/v1/remote-install/(?P<id>[A-Za-z0-9]+)", vec!["GET"]),
        ("/rp/v1/hooks", vec!["GET"]),
        ("/rp/v1/options/(?P<name>[^/]+)", vec!["GET", "POST"]),
        ("/rp/v1/themes/(?P<theme>[^/]+)/activate", vec!["POST"]),
        ("/rp/v1/redirects", vec!["GET", "POST"]),
        ("/rp/v1/notifications", vec!["GET", "DELETE"]),
        ("/rp/v1/notifications/read", vec!["POST"]),
        ("/rp/v1/realtime/auth", vec!["POST"]),
        ("/rp/v1/token", vec!["POST"]),
        ("/rp/v1/token/refresh", vec!["POST"]),
        ("/rp/v1/token/revoke", vec!["POST"]),
        ("/rp/v1/token/sessions", vec!["GET"]),
        ("/rp/v1/token/sessions/(?P<id>[\\w]+)", vec!["DELETE"]),
        ("/rp/v1/redirects/(?P<id>[\\d]+)", vec!["GET", "POST", "PUT", "PATCH", "DELETE"]),
    ] {
        v.push((r.to_string(), m));
    }
    v
}

pub fn namespace_index(app: &App, ns: &str) -> Value {
    let routes: Map<String, Value> = core_routes(app).into_iter().filter(|(r, _)| r.starts_with(&format!("/{ns}"))).map(|(r, m)| (r, json!({"namespace": ns, "methods": m}))).collect();
    json!({"namespace": ns, "routes": routes})
}

fn type_json(p: &crate::app::PostType) -> Value {
    json!({"name": p.label, "slug": p.name, "description": "", "hierarchical": p.hierarchical, "has_archive": if p.has_archive.is_null() { json!(p.source != "core") } else { p.has_archive.clone() }, "rest_base": p.rest_base, "rest_namespace": "wp/v2",
        "taxonomies": p.taxonomies, "supports": p.supports.iter().map(|s| (s.clone(), json!(true))).collect::<Map<_, _>>(), "labels": {"name": p.label, "singular_name": p.singular}})
}

fn tax_json(t: &crate::app::Taxonomy) -> Value {
    json!({"name": t.label, "slug": t.name, "description": "", "types": t.object_types, "hierarchical": t.hierarchical, "rest_base": t.rest_base, "rest_namespace": "wp/v2", "labels": {"name": t.label, "singular_name": t.singular}})
}

pub fn site_route(app: &App, r: &RestReq, seg: &[&str]) -> Result {
    let m = r.method.as_str();
    match (seg[2], m, seg.len()) {
        ("settings", "GET", 3) => get_settings(app),
        ("settings", "POST" | "PUT" | "PATCH", 3) => update_settings(app, r),
        ("types", "GET", 3) => ok(Value::Object(app.registry.read().post_types.iter().filter(|p| p.in_rest() || crate::rest::plugin_call()).map(|p| (p.name.clone(), type_json(p))).collect())),
        ("types", "GET", 4) => {
            app.post_type(seg[3]).filter(|p| p.in_rest() || crate::rest::plugin_call()).map(|p| ok(type_json(&p))).unwrap_or_else(|| Err(err(404, "rest_type_invalid", "Invalid post type.")))
        }
        ("taxonomies", "GET", 3) => ok(Value::Object(app.registry.read().taxonomies.iter().filter(|t| t.in_rest() || crate::rest::plugin_call()).map(|t| (t.name.clone(), tax_json(t))).collect())),
        ("taxonomies", "GET", 4) => {
            app.taxonomy(seg[3]).filter(|t| t.in_rest() || crate::rest::plugin_call()).map(|t| ok(tax_json(&t))).unwrap_or_else(|| Err(err(404, "rest_taxonomy_invalid", "Invalid taxonomy.")))
        }
        ("statuses", "GET", 3) => {
            let mut all: serde_json::Map<String, Value> = crate::posts::STATUSES
                .iter()
                .filter(|(s, _)| *s != "trash")
                .map(|(s, n)| (s.to_string(), json!({"name": n, "slug": s, "public": *s == "publish", "queryable": *s == "publish"})))
                .collect();
            // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
            // waits for it, and every later request waits behind that).
            let post_statuses_snapshot9: Vec<_> = app.registry.read().post_statuses.iter().cloned().collect();
            for st in post_statuses_snapshot9.iter() {
                all.insert(
                    st.name.clone(),
                    json!({"name": crate::posts::status_label(app, &st.name), "slug": st.name, "public": false, "queryable": false, "show_in_list": st.show_in_admin_all_list}),
                );
            }
            ok(Value::Object(all))
        }
        ("search", "GET", 3) => search(app, r),
        ("plugins", "GET", 3) => list_plugins(app),
        ("plugins", "POST", 3) => install_plugin(app, r),
        ("plugins", "GET", n) if n >= 4 => {
            app.plugins.find(app, seg[3].trim_end_matches(".php")).map(|p| ok(plugin_json(app, &p))).unwrap_or_else(|| Err(err(404, "rest_plugin_not_found", "Plugin not found.")))
        }
        ("plugins", "POST" | "PUT" | "PATCH", n) if n >= 4 => update_plugin(app, r, seg[3]),
        ("plugins", "DELETE", n) if n >= 4 => delete_plugin(app, seg[3]),
        ("themes", "GET", 3) => list_themes(app, r),
        ("menu-locations", "GET", 3) => {
            if !app.current_user_can("edit_theme_options") {
                return Err(forbidden("Sorry, you are not allowed to view menu locations."));
            }
            let assigned = crate::menus::assigned(app);
            ok(Value::Object(
                crate::menus::locations(app)
                    .into_iter()
                    .map(|(k, label)| {
                        let menu = assigned.iter().find(|(l, _)| *l == k).map(|(_, id)| *id).unwrap_or(0);
                        (k.clone(), json!({"name": k, "description": label, "menu": menu}))
                    })
                    .collect(),
            ))
        }
        _ => Err(no_route()),
    }
}

const SETTINGS: &[(&str, &str, &str)] = &[
    ("title", "blogname", "string"),
    ("description", "blogdescription", "string"),
    ("url", "siteurl", "string"),
    ("email", "admin_email", "string"),
    ("timezone", "timezone_string", "string"),
    ("date_format", "date_format", "string"),
    ("time_format", "time_format", "string"),
    ("start_of_week", "start_of_week", "integer"),
    ("language", "WPLANG", "string"),
    ("use_smilies", "use_smilies", "boolean"),
    ("default_category", "default_category", "integer"),
    ("default_post_format", "default_post_format", "string"),
    ("posts_per_page", "posts_per_page", "integer"),
    ("show_on_front", "show_on_front", "string"),
    ("page_on_front", "page_on_front", "integer"),
    ("page_for_posts", "page_for_posts", "integer"),
    ("default_ping_status", "default_ping_status", "string"),
    ("default_comment_status", "default_comment_status", "string"),
    ("site_logo", "site_logo", "integer"),
    ("site_icon", "site_icon", "integer"),
];

fn get_settings(app: &App) -> Result {
    if !app.current_user_can("manage_options") {
        return Err(forbidden("Sorry, you are not allowed to do that."));
    }
    let mut m = Map::new();
    for (key, opt, kind) in SETTINGS {
        let raw = app.opt(opt);
        m.insert(
            key.to_string(),
            match *kind {
                "integer" => json!(raw.parse::<i64>().unwrap_or(0)),
                "boolean" => json!(raw == "1"),
                _ => json!(if *key == "language" && raw.is_empty() { "en_US".to_string() } else { raw }),
            },
        );
    }
    ok(Value::Object(m))
}

fn update_settings(app: &App, r: &RestReq) -> Result {
    if !app.current_user_can("manage_options") {
        return Err(forbidden("Sorry, you are not allowed to do that."));
    }
    for (key, opt, kind) in SETTINGS {
        if let Some(v) = r.params.get(*key) {
            let s = match (kind, v) {
                (&"boolean", Value::Bool(b)) => (if *b { "1" } else { "0" }).to_string(),
                (_, Value::String(s)) => s.clone(),
                (_, Value::Null) => continue,
                (_, other) => other.to_string(),
            };
            if *key == "email" && !util::is_email(&s) {
                return Err(err(400, "rest_invalid_param", "Invalid parameter(s): email"));
            }
            app.update_option(opt, &s);
        }
    }
    get_settings(app)
}

fn search(app: &App, r: &RestReq) -> Result {
    let (page, per) = r.page();
    if r.s("type").as_deref() == Some("term") {
        let mut out = Vec::new();
        for tax in ["category", "post_tag"] {
            for t in app.get_terms(tax, &TermQuery { search: r.s("search"), ..Default::default() }).0 {
                out.push(json!({"id": t.term_id, "title": t.name, "url": app.term_link(&t), "type": "term", "subtype": tax}));
            }
        }
        let total = out.len() as i64;
        return paged(json!(out.into_iter().skip(((page - 1) * per) as usize).take(per as usize).collect::<Vec<_>>()), total, per);
    }
    let subtype = r.s("subtype").unwrap_or_else(|| "any".into());
    let types: Vec<String> = if subtype == "any" {
        app.registry.read().post_types.iter().filter(|p| p.public && p.name != "attachment").map(|p| p.name.clone()).collect()
    } else {
        // Only public post types can be searched by name.
        subtype.split(',').filter(|t| app.post_type(t).is_some_and(|p| p.public && p.name != "attachment")).map(String::from).collect()
    };
    if types.is_empty() {
        return paged(json!([]), 0, per);
    }
    let (posts, total) = app.query_posts(&PostQuery { post_type: types, search: r.s("search"), per_page: per, page, ..Default::default() });
    paged(json!(posts.iter().map(|p| json!({"id": p.id, "title": app.the_title(p), "url": app.permalink(p), "type": "post", "subtype": p.post_type})).collect::<Vec<_>>()), total, per)
}

fn plugin_json(app: &App, p: &crate::plugins::PluginInfo) -> Value {
    json!({"plugin": p.slug, "status": if app.plugins.is_active(&p.slug) { "active" } else { "inactive" }, "name": p.manifest.name, "plugin_uri": p.manifest.plugin_uri, "author": p.manifest.author,
        "description": {"raw": p.manifest.description, "rendered": util::esc_html(&p.manifest.description)}, "version": p.manifest.version, "runtime": p.manifest.runtime, "error": p.error})
}

fn list_plugins(app: &App) -> Result {
    if !app.current_user_can("activate_plugins") {
        return Err(forbidden("Sorry, you are not allowed to manage plugins for this site."));
    }
    ok(json!(app.plugins.discover(app).iter().map(|p| plugin_json(app, p)).collect::<Vec<_>>()))
}

/// POST /wp/v2/plugins with a file (multipart field `pluginzip`, or a raw body with
/// Content-Disposition: attachment; filename="x.zip"). `status=active` activates it.
fn install_plugin(app: &App, r: &RestReq) -> Result {
    if !app.current_user_can("install_plugins") {
        return Err(forbidden("Sorry, you are not allowed to install plugins on this site."));
    }
    let (name, data) = if let Some(f) = r.files.iter().find(|f| f.field == "pluginzip").or(r.files.first()) {
        (f.filename.clone(), f.data.clone())
    } else {
        let cd = r.header("content-disposition");
        let name = cd.split("filename=").nth(1).map(|s| s.trim_matches(|c| c == '"' || c == '\'' || c == ' ').to_string()).unwrap_or_default();
        if name.is_empty() || r.raw_body.is_empty() {
            return Err(err(400, "rest_upload_no_data", "No plugin file supplied. Send a .zip as the `pluginzip` field."));
        }
        (name, r.raw_body.clone())
    };
    let done = app.plugins.install_upload(app, &name, &data, r.b("replace").unwrap_or(false)).map_err(|e| err(400, "rest_plugin_install_failed", &e))?;
    let mut activation_error = None;
    if r.s("status").as_deref() == Some("active") {
        if let Err(e) = app.plugins.activate(app, &done.slug) {
            activation_error = Some(e);
        }
    }
    let p = app.plugins.find(app, &done.slug).ok_or_else(|| err(500, "rest_plugin_not_found", "Installed plugin not found."))?;
    let mut v = plugin_json(app, &p);
    v["warning"] = json!(done.warning);
    v["signed"] = json!(done.signed_label());
    v["signer"] = json!(done.signer);
    v["activation_error"] = json!(activation_error);
    Ok(super::Out { status: 201, data: v, headers: vec![] })
}

fn update_plugin(app: &App, r: &RestReq, slug: &str) -> Result {
    if !app.current_user_can("activate_plugins") {
        return Err(forbidden("Sorry, you are not allowed to manage plugins for this site."));
    }
    let slug = slug.trim_end_matches(".php");
    match r.s("status").as_deref() {
        Some("active") => app.plugins.activate(app, slug).map_err(|e| err(500, "rest_plugin_activation_failed", &e))?,
        Some("inactive") => {
            app.plugins.can_deactivate(app, slug).map_err(|e| err(400, "rest_plugin_required", &e))?;
            app.plugins.deactivate(app, slug)
        }
        _ => {}
    }
    app.plugins.find(app, slug).map(|p| ok(plugin_json(app, &p))).unwrap_or_else(|| Err(err(404, "rest_plugin_not_found", "Plugin not found.")))
}

fn delete_plugin(app: &App, slug: &str) -> Result {
    if !app.current_user_can("delete_plugins") {
        return Err(forbidden("Sorry, you are not allowed to delete plugins for this site."));
    }
    let slug = slug.trim_end_matches(".php");
    let p = app.plugins.find(app, slug).ok_or_else(|| err(404, "rest_plugin_not_found", "Plugin not found."))?;
    let previous = plugin_json(app, &p);
    app.plugins.delete(app, slug).map_err(|e| err(400, "rest_cannot_delete_active_plugin", &e))?;
    ok(json!({"deleted": true, "previous": previous}))
}

fn list_themes(app: &App, r: &RestReq) -> Result {
    if !app.current_user_can("switch_themes") && !app.current_user_can("edit_posts") {
        return Err(forbidden("Sorry, you are not allowed to view themes."));
    }
    let active = app.opt("stylesheet");
    let mut list: Vec<Value> = crate::themes::list(app)
        .iter()
        .map(|t| {
            json!({"stylesheet": t.slug, "template": if t.template.is_empty() { t.slug.clone() } else { t.template.clone() }, "name": {"raw": t.name, "rendered": t.name},
                "description": {"raw": t.description, "rendered": t.description}, "version": t.version, "author": {"raw": t.author, "rendered": t.author}, "status": if t.slug == active { "active" } else { "inactive" }})
        })
        .collect();
    if r.s("status").as_deref() == Some("active") {
        list.retain(|t| t["status"] == "active");
    }
    ok(json!(list))
}

/// `wp-rs/v1`: plugin host calls, hook inspection, options and theme switching.
pub fn rustpress_routes(app: &App, r: &RestReq, seg: &[&str]) -> Result {
    match (r.method.as_str(), seg) {
        ("POST", ["host"]) => {
            let Some(slug) = ctx().plugin else { return Err(err(401, "rest_forbidden", "Only plugins (with their token) may call the host.")) };
            ok(crate::plugins::host_op(app, &slug, &Value::Object(r.params.clone())))
        }
        // A remote plugin's vendor confirms an install really is this site's (remote.rs).
        ("GET", ["remote-install", id]) => match crate::plugins::remote::proof(app, id) {
            Some(proof) => ok(json!({"proof": proof})),
            None => Err(err(404, "rest_not_found", "No such install.")),
        },
        ("GET", ["hooks"]) => {
            if !app.current_user_can("manage_options") {
                return Err(forbidden("Sorry, you are not allowed to do that."));
            }
            let hooks: Map<String, Value> =
                app.hooks.snapshot().into_iter().map(|(k, hs)| (k, json!(hs.iter().map(|h| json!({"priority": h.priority, "source": h.source, "callback": h.label})).collect::<Vec<_>>()))).collect();
            ok(Value::Object(hooks))
        }
        ("POST", ["themes", slug, "activate"]) => {
            if !app.current_user_can("switch_themes") {
                return Err(forbidden("Sorry, you are not allowed to switch themes."));
            }
            crate::themes::switch(app, slug).map_err(|e| err(400, "rest_theme_invalid", &e))?;
            ok(json!({"active": slug}))
        }
        ("GET", ["notifications"]) => {
            let uid = crate::app::current_user_id();
            if uid <= 0 || crate::app::ctx().plugin.is_some() {
                return Err(forbidden("Sign in first."));
            }
            let items = crate::notify::list(app, uid);
            let unread = items.iter().filter(|n| n["read"] != true).count();
            ok(
                json!({"unread": unread, "notifications": items.into_iter().take(50).collect::<Vec<_>>(), "pending_changes": if app.current_user_can("manage_options") { crate::ai::changes::pending_count(app) } else { 0 }}),
            )
        }
        ("POST", ["notifications", "read"]) => {
            let uid = crate::app::current_user_id();
            if uid <= 0 || crate::app::ctx().plugin.is_some() {
                return Err(forbidden("Sign in first."));
            }
            let id = r.s("id").filter(|i| !i.is_empty());
            ok(json!({"unread": crate::notify::mark_read(app, uid, id.as_deref())}))
        }
        ("DELETE", ["notifications"]) => {
            let uid = crate::app::current_user_id();
            if uid <= 0 || crate::app::ctx().plugin.is_some() {
                return Err(forbidden("Sign in first."));
            }
            crate::notify::clear(app, uid);
            ok(json!({"unread": 0}))
        }
        ("POST", ["realtime", "auth"]) => {
            if crate::app::ctx().plugin.is_some() {
                return Err(forbidden("Plugins sign channels with their app secret."));
            }
            let res =
                crate::realtime::authorize(app, &r.s("app").unwrap_or_else(|| crate::realtime::ADMIN_KEY.into()), &r.s("socket_id").unwrap_or_default(), &r.s("channel_name").unwrap_or_default());
            match res {
                Ok(v) => ok(v),
                Err(e) => Err(err(403, "rest_forbidden", &e)),
            }
        }
        (m, ["redirects", rest @ ..]) if rest.len() <= 1 => {
            if !app.current_user_can("manage_options")
                || crate::app::ctx().plugin.is_some()
                    && !app.plugins.find(app, &crate::app::ctx().plugin.unwrap_or_default()).is_some_and(|p| p.manifest.permissions.as_ref().is_none_or(|v| v.iter().any(|x| x == "redirects")))
            {
                return Err(forbidden("Sorry, you are not allowed to manage redirects."));
            }
            let id: i64 = rest.first().and_then(|i| i.parse().ok()).unwrap_or(0);
            let num = |k: &str| r.params.get(k).and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
            match (m, id) {
                ("GET", 0) => {
                    let per = num("per_page").unwrap_or(50).clamp(1, 500);
                    let page = num("page").unwrap_or(1).max(1);
                    let (list, total) = crate::redirects::list(app, &r.s("search").unwrap_or_default(), per, (page - 1) * per);
                    ok(json!({"total": total, "redirects": list.iter().map(|x| x.json()).collect::<Vec<_>>()}))
                }
                ("GET", id) => crate::redirects::get(app, id).map(|x| ok(x.json())).unwrap_or_else(|| Err(err(404, "rest_not_found", "No such redirect."))),
                ("DELETE", id) if id > 0 => match crate::redirects::delete(app, id) {
                    Ok(true) => ok(json!({"deleted": true, "id": id})),
                    _ => Err(err(404, "rest_not_found", "No such redirect.")),
                },
                ("POST" | "PUT" | "PATCH", id) => {
                    let prev = if id > 0 { Some(crate::redirects::get(app, id).ok_or_else(|| err(404, "rest_not_found", "No such redirect."))?) } else { None };
                    let pick = |k: &str, old: Option<String>| r.s(k).or(old).unwrap_or_default();
                    let saved = crate::redirects::save(
                        app,
                        id,
                        &pick("source", prev.as_ref().map(|p| p.source.clone())),
                        &pick("target", prev.as_ref().map(|p| p.target.clone())),
                        num("code").or(prev.as_ref().map(|p| p.code)).unwrap_or(301),
                        &pick("note", prev.as_ref().map(|p| p.note.clone())),
                    )
                    .map_err(|e| err(400, "rest_invalid_param", &e))?;
                    ok(crate::redirects::get(app, saved).map(|x| x.json()).unwrap_or_default())
                }
                _ => Err(no_route()),
            }
        }
        ("GET" | "POST", ["options", name]) => {
            if !app.current_user_can("manage_options") {
                return Err(forbidden("Sorry, you are not allowed to do that."));
            }
            // A plugin (its token or a host call) gets the same option rules as the host API.
            if let Some(slug) = crate::app::ctx().plugin {
                let perms = app.plugins.find(app, &slug).map(|p| p.manifest.permissions).unwrap_or(Some(vec![]));
                if !crate::plugins::permissions::option_allowed(&perms, &slug, name, r.method == "POST") {
                    return Err(forbidden(&crate::plugins::permissions::denied(&slug, "options", &format!("access the option “{name}”"))));
                }
            }
            if r.method == "POST" {
                app.update_option(name, &r.s("value").unwrap_or_default());
            }
            ok(json!({"name": name, "value": app.option(name)}))
        }
        _ => Err(no_route()),
    }
}
