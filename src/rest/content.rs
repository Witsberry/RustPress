//! wp/v2 posts, pages, media, custom post types, revisions and terms.

use super::{created, err, forbidden, no_route, ok, paged, RestReq, Result};
use crate::app::{current_user_id, App};
use crate::hooks;
use crate::posts::{Post, PostInput, PostQuery};
use crate::terms::{Term, TermQuery};
use crate::util;
use serde_json::{json, Map, Value};

pub fn posts_route(app: &App, r: &RestReq, post_type: &str, seg: &[&str], id: Option<i64>) -> Result {
    // A type that isn't public (shown in the admin only) is listed only to people who can edit posts.
    let public = app.post_type(post_type).is_some_and(|t| t.public || t.name == "attachment");
    if !public && matches!(r.method.as_str(), "GET" | "HEAD") && !app.current_user_can(&app.type_cap(post_type, "edit_posts")) {
        return Err(err(if current_user_id() > 0 { 403 } else { 401 }, "rest_cannot_read", "Sorry, you are not allowed to list these items."));
    }
    match (r.method.as_str(), seg.len(), seg.get(4).copied()) {
        ("GET" | "HEAD", 3, _) => list_posts(app, r, post_type),
        ("POST", 3, _) if post_type == "attachment" => upload_media(app, r),
        ("POST", 3, _) => save_post(app, r, post_type, None),
        ("GET" | "HEAD", 4, _) => get_post(app, r, id, post_type),
        ("POST" | "PUT" | "PATCH", 4, _) if post_type == "attachment" => {
            // Media: the post fields, and the image's alternative text (after the edit was allowed).
            let res = save_post(app, r, post_type, id)?;
            match (id, r.s("alt_text")) {
                (Some(id), Some(alt)) => {
                    app.set_post_meta(id, "_wp_attachment_image_alt", &util::strip_tags(&alt).chars().take(300).collect::<String>());
                    get_post(app, r, Some(id), post_type)
                }
                _ => Ok(res),
            }
        }
        ("POST" | "PUT" | "PATCH", 4, _) => save_post(app, r, post_type, id),
        ("DELETE", 4, _) => delete_post(app, r, id, post_type),
        ("GET", 5, Some("revisions")) => revisions(app, id),
        _ => Err(no_route()),
    }
}

pub fn terms_route(app: &App, r: &RestReq, taxonomy: &str, seg: &[&str], id: Option<i64>) -> Result {
    // Private taxonomies (navigation menus) are only for people who may edit the theme.
    if app.taxonomy(taxonomy).map(|t| !t.public).unwrap_or(false) && !app.current_user_can("edit_theme_options") {
        return Err(forbidden("Sorry, you are not allowed to view menus."));
    }
    match (r.method.as_str(), seg.len()) {
        ("GET" | "HEAD", 3) => list_terms(app, r, taxonomy),
        ("POST", 3) => save_term(app, r, taxonomy, None),
        ("GET" | "HEAD", 4) => app.get_term_in(id.unwrap_or(0), taxonomy).map(|t| ok(term_json(app, &t))).unwrap_or_else(|| Err(err(404, "rest_term_invalid", "Term does not exist."))),
        ("POST" | "PUT" | "PATCH", 4) => save_term(app, r, taxonomy, id),
        ("DELETE", 4) => delete_term(app, r, id, taxonomy),
        _ => Err(no_route()),
    }
}

fn can_read(app: &App, p: &Post) -> bool {
    can_read_at(app, p, 0)
}

fn can_read_at(app: &App, p: &Post, depth: u8) -> bool {
    // Types that aren't public (a plugin's orders, entries, coupons) only for people who edit them.
    if !app.post_type(&p.post_type).is_some_and(|t| t.public || t.name == "attachment" || t.name == "revision") && !app.current_user_can_for("edit_post", p.id) {
        return false;
    }
    match p.status.as_str() {
        "publish" => true,
        // Attachments and revisions are as visible as what they belong to (unattached media is
        // public). A few levels at most: a parent loop must not recurse forever.
        "inherit" => {
            if p.parent == 0 {
                crate::media::unattached_public(app, p)
            } else {
                depth < 4 && app.get_post(p.parent).is_some_and(|pp| can_read_at(app, &pp, depth + 1))
            }
        }
        "private" => app.current_user_can_for("read_post", p.id),
        _ => app.current_user_can_for("edit_post", p.id),
    }
}

pub fn post_json(app: &App, p: &Post, edit: bool, embed: bool) -> Value {
    let pt = app.post_type(&p.post_type);
    let rest_base = pt.as_ref().map(|x| x.rest_base.clone()).unwrap_or_else(|| p.post_type.clone());
    let protected = !p.password.is_empty();
    let show_content = !protected || edit;
    let mut v = json!({
        "id": p.id,
        "date": util::rest_date(&p.date),
        "date_gmt": util::rest_date(&p.date_gmt),
        "guid": {"rendered": p.guid},
        "modified": util::rest_date(&p.modified),
        "modified_gmt": util::rest_date(&p.modified_gmt),
        "slug": p.name,
        "status": p.status,
        "type": p.post_type,
        "link": app.permalink(p),
        "title": {"rendered": app.the_title(p)},
        "author": p.author,
        "comment_status": p.comment_status,
        "ping_status": p.ping_status,
        "template": app.post_meta(p.id, "_wp_page_template"),
        "meta": {},
    });
    if p.post_type == "attachment" {
        let meta = crate::media::metadata(app, p.id);
        v["description"] = json!({"rendered": util::wpautop(&p.content)});
        v["caption"] = json!({"rendered": util::wpautop(&p.excerpt)});
        v["alt_text"] = json!(app.post_meta(p.id, "_wp_attachment_image_alt"));
        v["media_type"] = json!(if p.mime_type.starts_with("image/") { "image" } else { "file" });
        v["mime_type"] = json!(p.mime_type);
        v["source_url"] = json!(crate::media::attachment_url(app, p));
        let mut sizes = serde_json::Map::new();
        for (name, s) in meta["sizes"].as_object().into_iter().flatten() {
            let mut s = s.clone();
            s["source_url"] = json!(crate::media::size_url(app, p.id, name));
            sizes.insert(name.clone(), s);
        }
        if !sizes.is_empty() {
            sizes.insert(
                "full".into(),
                json!({"file": meta.get("file"), "width": meta.get("width"), "height": meta.get("height"), "mime_type": p.mime_type, "source_url": crate::media::attachment_url(app, p)}),
            );
        }
        v["media_details"] = json!({"width": meta.get("width"), "height": meta.get("height"), "file": meta.get("file"), "filesize": meta.get("filesize"), "sizes": sizes});
        v["post"] = if p.parent > 0 { json!(p.parent) } else { Value::Null };
    } else {
        v["content"] = json!({"rendered": if show_content { app.the_content(p) } else { String::new() }, "protected": protected});
        v["excerpt"] = json!({"rendered": if show_content { hooks::filter_str(app, "the_excerpt", &app.the_excerpt(p), &[]) } else { String::new() }, "protected": protected});
        v["featured_media"] = json!(app.post_meta(p.id, "_thumbnail_id").parse::<i64>().unwrap_or(0));
        if pt.as_ref().map(|x| x.hierarchical).unwrap_or(false) {
            v["parent"] = json!(p.parent);
            v["menu_order"] = json!(p.menu_order);
        }
        if p.post_type == "post" {
            v["sticky"] = json!(app.is_sticky(p.id));
            v["format"] = json!("standard");
        }
        let taxes: Vec<crate::app::Taxonomy> = app
            .registry
            .read()
            .taxonomies
            .iter()
            .filter(|t| t.in_rest() || crate::rest::plugin_call())
            .filter(|t| t.object_types.contains(&p.post_type) || pt.as_ref().map(|x| x.taxonomies.contains(&t.name)).unwrap_or(false))
            .cloned()
            .collect();
        for t in &taxes {
            v[&t.rest_base] = json!(app.object_terms(p.id, &t.name).iter().map(|x| x.term_id).collect::<Vec<_>>());
        }
    }
    if edit {
        v["title"]["raw"] = json!(p.title);
        if p.post_type != "attachment" {
            v["content"]["raw"] = json!(p.content);
            v["content"]["block_version"] = json!(if crate::blocks::has_blocks(&p.content) { 1 } else { 0 });
            v["excerpt"]["raw"] = json!(p.excerpt);
            v["password"] = json!(p.password);
        }
        // Registered meta comes out typed (and may be hidden, or shown even with a leading _);
        // other custom fields as text, as before.
        let registered = crate::fields::registered_for(app, &p.post_type);
        let stored = app.db.get_all_meta(crate::db::MetaType::Post, p.id);
        let mut meta: Map<String, Value> = stored.iter().filter(|(k, _)| !k.starts_with('_') && !registered.iter().any(|m| &m.key == k)).map(|(k, v)| (k.clone(), json!(v))).collect();
        for m in registered.iter().filter(|m| m.show_in_rest) {
            let raw = stored.iter().find(|(k, _)| *k == m.key).map(|(_, v)| v.clone());
            meta.insert(m.key.clone(), crate::fields::typed(&m.kind, raw, &m.default));
        }
        v["meta"] = Value::Object(meta);
    }
    let self_link = app.rest_url(&format!("wp/v2/{rest_base}/{}", p.id));
    v["_links"] = json!({
        "self": [{"href": self_link}],
        "collection": [{"href": app.rest_url(&format!("wp/v2/{rest_base}"))}],
        "author": [{"embeddable": true, "href": app.rest_url(&format!("wp/v2/users/{}", p.author))}],
        "replies": [{"embeddable": true, "href": app.rest_url(&format!("wp/v2/comments?post={}", p.id))}],
        "version-history": [{"count": app.revision_count(p.id), "href": format!("{self_link}/revisions")}],
    });
    if embed {
        let mut emb = Map::new();
        if let Some(u) = app.get_user(p.author) {
            emb.insert("author".into(), json!([super::people::user_json(app, &u, false)]));
        }
        if let Some(a) = app.featured_image(p.id) {
            emb.insert("wp:featuredmedia".into(), json!([post_json(app, &a, false, false)]));
        }
        if p.post_type == "post" {
            let terms: Vec<Value> = ["category", "post_tag"].iter().map(|t| json!(app.object_terms(p.id, t).iter().map(|x| term_json(app, x)).collect::<Vec<_>>())).collect();
            emb.insert("wp:term".into(), json!(terms));
        }
        v["_embedded"] = Value::Object(emb);
    }
    hooks::apply_filters(app, &format!("rest_prepare_{}", p.post_type), v, &[json!(p.id)])
}

fn q_needs_own(app: &App, status: &[String], post_type: &str) -> bool {
    // The type's own capability (edit_others_shop_orders), so an editor can't search a shop's orders.
    status.iter().any(|s| s != "publish" && s != "inherit") && !app.current_user_can(&app.type_cap(post_type, "edit_others_posts"))
}

fn list_posts(app: &App, r: &RestReq, post_type: &str) -> Result {
    let (page, per) = r.page();
    let mut q = PostQuery { post_type: vec![post_type.into()], per_page: per, page, ..Default::default() };
    let status: Vec<String> =
        r.s("status").map(|s| s.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_else(|| vec![if post_type == "attachment" { "inherit".into() } else { "publish".into() }]);
    if status.iter().any(|s| s != "publish" && s != "inherit") && !app.current_user_can(&app.type_cap(post_type, "edit_posts")) {
        return Err(err(if current_user_id() > 0 { 403 } else { 400 }, "rest_invalid_param", "Status is forbidden."));
    }
    // Without edit_others_*: only their own non-public posts are queried at all, so neither the
    // list nor its total (a search oracle) reveals others' drafts or private posts.
    let own_only = q_needs_own(app, &status, post_type);
    q.status = status;
    q.search = r.s("search");
    q.author = if own_only { Some(current_user_id()) } else { r.i("author") };
    q.parent = r.i("parent");
    q.name = r.s("slug");
    q.include = r.ids("include").unwrap_or_default();
    q.exclude = r.ids("exclude").unwrap_or_default();
    if let Some(o) = r.s("orderby") {
        // "include": in the order the ids were given, as WordPress.
        q.orderby = if o == "include" { "post__in".into() } else { o };
    }
    if let Some(o) = r.s("order") {
        q.order = o;
    }
    if post_type == "attachment" {
        if let Some(mt) = r.s("media_type") {
            q.mime_prefix = Some(format!("{mt}/"));
        }
        if let Some(mt) = r.s("mime_type") {
            q.mime_prefix = Some(mt);
        }
        // The total counts only media the reader may see: otherwise X-WP-Total with ?search
        // tells a visitor about files on drafts and private posts (and hidden agent-made ones).
        if !app.current_user_can("edit_others_posts") {
            let uid = crate::app::current_user_id();
            // A published parent of a public type: a plugin's private orders are published too.
            let public: Vec<String> = app.registry.read().post_types.iter().filter(|t| t.public).map(|t| t.name.clone()).collect();
            let mut vals = vec![crate::db::Val::Int(if uid > 0 { uid } else { -1 })];
            vals.extend(public.iter().map(|n| crate::db::Val::Text(n.clone())));
            q.extra_sql.push((
                format!(
                    "(p.post_author = ? OR (p.post_parent = 0 AND NOT EXISTS (SELECT 1 FROM {} am WHERE am.post_id = p.ID AND am.meta_key = '{}')) OR EXISTS (SELECT 1 FROM {} pp WHERE pp.ID = p.post_parent AND pp.post_status = 'publish' AND pp.post_type IN ({})))",
                    app.db.t("postmeta"),
                    crate::media::AGENT_MADE,
                    app.db.t("posts"),
                    if public.is_empty() { "''".to_string() } else { vec!["?"; public.len()].join(",") }
                ),
                vals,
            ));
        }
    }
    if r.b("sticky") == Some(true) {
        let s = app.sticky_posts();
        q.include = if s.is_empty() { vec![-1] } else { s };
    }
    // Collected first: the read lock would otherwise be held for the whole loop.

    let t_list: Vec<_> = app.registry.read().taxonomies.iter().filter(|t| t.in_rest() || crate::rest::plugin_call()).cloned().collect::<Vec<_>>();

    for t in t_list {
        if let Some(ids) = r.ids(&t.rest_base) {
            q.tax.push(ids.iter().filter_map(|id| app.get_term_in(*id, &t.name)).map(|t| t.term_taxonomy_id).collect());
        }
    }
    let (posts, total) = app.query_posts(&q);
    let edit = r.edit_context();
    let embed = r.params.contains_key("_embed");
    // Each item links its revisions with their count: one query for the page, not one per post.
    app.prime_revision_counts(&posts.iter().map(|p| p.id).collect::<Vec<_>>());
    let data: Vec<Value> = posts.iter().filter(|p| can_read(app, p)).map(|p| post_json(app, p, edit && app.current_user_can_for("edit_post", p.id), embed)).collect();
    paged(json!(data), total, per)
}

fn get_post(app: &App, r: &RestReq, id: Option<i64>, post_type: &str) -> Result {
    let p = id.and_then(|i| app.get_post(i)).filter(|p| p.post_type == post_type).ok_or_else(|| err(404, "rest_post_invalid_id", "Invalid post ID."))?;
    // A headless front end's draft preview: a short-lived token for exactly this post.
    if let Some(token) = r.s("preview_token") {
        if !crate::headless::preview_token_ok(app, p.id, &token) {
            return Err(forbidden("The preview link has expired or isn't valid. Open the preview again from the editor."));
        }
        let mut v = post_json(app, &p, false, false);
        v["content"]["rendered"] = json!(app.the_content(&p));
        v["excerpt"]["rendered"] = json!(app.the_excerpt(&p));
        return ok(v);
    }
    if !can_read(app, &p) {
        return Err(forbidden("Sorry, you are not allowed to view this post."));
    }
    if r.edit_context() && !app.current_user_can_for("edit_post", p.id) {
        return Err(forbidden("Sorry, you are not allowed to edit this post."));
    }
    if !p.password.is_empty() && r.s("password").as_deref() == Some(p.password.as_str()) {
        let mut v = post_json(app, &p, false, false);
        v["content"]["rendered"] = json!(app.the_content(&p));
        return ok(v);
    }
    ok(post_json(app, &p, r.edit_context(), r.params.contains_key("_embed")))
}

fn save_post(app: &App, r: &RestReq, post_type: &str, id: Option<i64>) -> Result {
    // The type's own capabilities (edit_products for capability_type "product"), as the editor uses.
    let existing = match id {
        Some(i) => Some(app.get_post(i).filter(|p| p.post_type == post_type).ok_or_else(|| err(404, "rest_post_invalid_id", "Invalid post ID."))?),
        None => None,
    };
    match &existing {
        Some(p) if !app.current_user_can_for("edit_post", p.id) => return Err(forbidden("Sorry, you are not allowed to edit this post.")),
        None if !app.current_user_can(&app.type_cap(post_type, "create_posts")) => return Err(forbidden("Sorry, you are not allowed to create posts as this user.")),
        _ => {}
    }
    let status = r.s("status");
    if let Some(s) = &status {
        if (s == "publish" || s == "future" || s == "private") && !app.current_user_can(&app.type_cap(post_type, "publish_posts")) {
            return Err(forbidden("Sorry, you are not allowed to publish posts in this post type."));
        }
    }
    // A scheduled post goes out when its date passes (a new date in the past publishes it now):
    // changing one is publishing.
    if existing.as_ref().is_some_and(|p| p.status == "future") && !app.current_user_can(&app.type_cap(post_type, "publish_posts")) {
        return Err(forbidden("Sorry, you are not allowed to publish posts in this post type."));
    }
    if let Some(a) = r.i("author") {
        if a != current_user_id() && !app.current_user_can(&app.type_cap(post_type, "edit_others_posts")) {
            return Err(forbidden("Sorry, you are not allowed to create posts as this user."));
        }
    }
    // Media: attaching to another post (`post`, or `parent`) needs the right to edit that post, as
    // on upload: an attachment is as visible as its parent, and the parent's page lists it.
    let parent = if post_type == "attachment" { r.i("post").or_else(|| r.i("parent")) } else { r.i("parent") };
    if let Some(np) = parent.filter(|np| post_type == "attachment" && *np > 0 && Some(*np) != existing.as_ref().map(|e| e.parent)) {
        if !app.current_user_can_for("edit_post", np) {
            return Err(forbidden("Sorry, you are not allowed to attach files to this post."));
        }
    }
    // A featured image must be an image the caller may see (not a private post's, not hidden agent media).
    if let Some(fm) = r.i("featured_media").filter(|f| *f > 0) {
        let ok = app.get_post(fm).is_some_and(|m| m.post_type == "attachment" && (can_read(app, &m) || app.current_user_can_for("edit_post", fm)));
        if !ok {
            return Err(err(400, "rest_invalid_featured_media", "Invalid featured media ID."));
        }
    }
    let offset = app.gmt_offset();
    let mut input = PostInput {
        id: id.unwrap_or(0),
        post_type: Some(post_type.into()),
        title: r.text("title"),
        content: r.text("content"),
        excerpt: r.text("excerpt"),
        status: status.or_else(|| if existing.is_none() { Some("draft".into()) } else { None }),
        name: r.s("slug"),
        author: r.i("author"),
        parent,
        menu_order: r.i("menu_order"),
        comment_status: r.s("comment_status"),
        ping_status: r.s("ping_status"),
        password: r.s("password"),
        date: r.s("date").or_else(|| r.s("date_gmt").and_then(|d| util::parse_mysql(&d)).map(|d| util::mysql(&(d + chrono::Duration::seconds((offset * 3600.0) as i64))))),
        featured_media: r.i("featured_media"),
        // Sticky is an editor's call, as in WordPress.
        sticky: r.b("sticky").filter(|_| app.current_user_can(&app.type_cap(post_type, "edit_others_posts"))),
        ..Default::default()
    };
    // Collected first: the read lock would otherwise be held for the whole loop.

    let t_list: Vec<_> = app.registry.read().taxonomies.iter().filter(|t| t.in_rest() || crate::rest::plugin_call()).cloned().collect::<Vec<_>>();

    for t in t_list {
        if let Some(ids) = r.ids(&t.rest_base) {
            // Clearing the terms (an empty list) assigns none, so WordPress doesn't check it.
            if !ids.is_empty() && !app.current_user_can(&app.tax_cap(&t.name, "assign_terms")) {
                return Err(err(403, "rest_cannot_assign_term", "Sorry, you are not allowed to assign the provided terms."));
            }
            input.terms.push((t.name.clone(), ids));
        }
    }
    // Custom fields: a value sets the field, null deletes it (as in WordPress's REST API).
    let mut meta_deletes: Vec<String> = Vec::new();
    if let Some(Value::Object(meta)) = r.params.get("meta") {
        let registered = crate::fields::registered_for(app, post_type);
        for (k, v) in meta {
            let reg = registered.iter().find(|m| &m.key == k);
            // Keys starting with _ only when registered for the REST API; registered keys hidden from it are refused.
            match reg {
                Some(m) if !m.show_in_rest => return Err(crate::rest::err(400, "rest_invalid_param", &format!("meta.{k} isn't writable through the REST API"))),
                None if k.starts_with('_') || crate::fields::reserved_key(k) => continue,
                _ => {}
            }
            if v.is_null() {
                meta_deletes.push(k.clone());
                continue;
            }
            let value = match reg {
                Some(m) => crate::fields::untyped(&m.kind, v).map_err(|e| crate::rest::err(400, "rest_invalid_param", &format!("meta.{k} {e}")))?,
                None => v.as_str().map(String::from).unwrap_or_else(|| v.to_string()),
            };
            input.meta.push((k.clone(), value));
        }
    }
    if let Some(t) = r.s("template") {
        input.meta.push(("_wp_page_template".into(), t));
    }
    let new_id = app.save_post(input).map_err(|e| crate::rest::client_error(400, "rest_cannot_create", &e))?;
    for k in meta_deletes {
        app.delete_post_meta(new_id, &k);
    }
    let p = app.get_post(new_id).unwrap_or_default();
    hooks::do_action(app, &format!("rest_insert_{post_type}"), &[json!(new_id), json!(existing.is_none())]);
    let v = post_json(app, &p, true, false);
    if existing.is_none() {
        let mut o = created(v)?;
        let base = app.post_type(post_type).map(|x| x.rest_base).unwrap_or_default();
        o.headers.push(("Location".into(), app.rest_url(&format!("wp/v2/{base}/{new_id}"))));
        Ok(o)
    } else {
        ok(v)
    }
}

fn delete_post(app: &App, r: &RestReq, id: Option<i64>, post_type: &str) -> Result {
    let p = id.and_then(|i| app.get_post(i)).filter(|p| p.post_type == post_type).ok_or_else(|| err(404, "rest_post_invalid_id", "Invalid post ID."))?;
    let own_media = post_type == "attachment" && app.current_user_can("upload_files") && p.author == current_user_id();
    if !app.current_user_can_for("delete_post", p.id) && !own_media && !(post_type == "attachment" && app.current_user_can("edit_others_posts")) {
        return Err(forbidden("Sorry, you are not allowed to delete this post."));
    }
    let force = r.b("force").unwrap_or(false) || post_type == "attachment";
    let previous = post_json(app, &p, true, false);
    if force {
        app.delete_post(p.id, true);
        ok(json!({"deleted": true, "previous": previous}))
    } else {
        if p.status == "trash" {
            return Err(err(410, "rest_already_trashed", "The post has already been deleted."));
        }
        app.trash_post(p.id);
        ok(post_json(app, &app.get_post(p.id).unwrap_or(p), true, false))
    }
}

fn revisions(app: &App, id: Option<i64>) -> Result {
    let p = id.and_then(|i| app.get_post(i)).ok_or_else(|| err(404, "rest_post_invalid_parent", "Invalid post parent ID."))?;
    if !app.current_user_can_for("edit_post", p.id) {
        return Err(forbidden("Sorry, you are not allowed to view revisions of this post."));
    }
    // Meta kept with revisions and shown in REST (a builder's layout), per revision.
    let keys: Vec<String> = app.registry.read().registered_meta.iter().filter(|m| m.revisions && m.show_in_rest && (m.post_type == p.post_type || m.post_type == "*")).map(|m| m.key.clone()).collect();
    let revs = app.revisions(p.id);
    if !keys.is_empty() {
        app.db.prime_meta(crate::db::MetaType::Post, &revs.iter().map(|r| r.id).collect::<Vec<_>>());
    }
    let list: Vec<Value> = revs
        .iter()
        .rev()
        .map(|rv| {
            let mut v = json!({"id": rv.id, "author": rv.author, "date": util::rest_date(&rv.date), "date_gmt": util::rest_date(&rv.date_gmt), "parent": p.id, "slug": rv.name,
                "title": {"rendered": rv.title, "raw": rv.title}, "content": {"rendered": util::wpautop(&rv.content), "raw": rv.content}, "excerpt": {"rendered": rv.excerpt, "raw": rv.excerpt}});
            if !keys.is_empty() {
                v["meta"] = Value::Object(keys.iter().map(|k| (k.clone(), json!(app.db.get_meta(crate::db::MetaType::Post, rv.id, k).unwrap_or_default()))).collect());
            }
            v
        })
        .collect();
    ok(json!(list))
}

fn upload_media(app: &App, r: &RestReq) -> Result {
    if !app.current_user_can("upload_files") {
        return Err(forbidden("Sorry, you are not allowed to upload media on this site."));
    }
    let (name, data) = if let Some(f) = r.files.first() {
        (f.filename.clone(), f.data.clone())
    } else {
        // Raw body with `Content-Disposition: attachment; filename="photo.jpg"`.
        let cd = r.header("content-disposition");
        let name = cd.split("filename=").nth(1).map(|s| s.trim_matches(|c| c == '"' || c == '\'' || c == ' ').to_string()).unwrap_or_default();
        if name.is_empty() || r.raw_body.is_empty() {
            return Err(err(400, "rest_upload_no_data", "No data supplied."));
        }
        (name, r.raw_body.clone())
    };
    // Attaching to a post needs the right to edit that post.
    let parent = r.i("post").unwrap_or(0);
    if parent > 0 && !app.current_user_can_for("edit_post", parent) {
        return Err(forbidden("Sorry, you are not allowed to attach files to this post."));
    }
    let id = crate::media::upload(app, &name, &data, r.text("title").as_deref(), parent).map_err(|e| err(400, "rest_upload_unknown_error", &e))?;
    if let Some(alt) = r.s("alt_text") {
        app.set_post_meta(id, "_wp_attachment_image_alt", &alt);
    }
    if r.text("caption").is_some() || r.text("description").is_some() {
        let _ = app.save_post(PostInput { id, excerpt: r.text("caption"), content: r.text("description"), ..Default::default() });
    }
    created(post_json(app, &app.get_post(id).unwrap_or_default(), true, false))
}

pub fn term_json(app: &App, t: &Term) -> Value {
    let tax = app.taxonomy(&t.taxonomy);
    let base = tax.as_ref().map(|x| x.rest_base.clone()).unwrap_or_default();
    let mut v = json!({"id": t.term_id, "count": t.count, "description": t.description, "link": app.term_link(t), "name": t.name, "slug": t.slug, "taxonomy": t.taxonomy, "meta": []});
    if tax.map(|x| x.hierarchical).unwrap_or(false) {
        v["parent"] = json!(t.parent);
    }
    v["_links"] = json!({"self": [{"href": app.rest_url(&format!("wp/v2/{base}/{}", t.term_id))}], "collection": [{"href": app.rest_url(&format!("wp/v2/{base}"))}]});
    v
}

fn list_terms(app: &App, r: &RestReq, taxonomy: &str) -> Result {
    let (page, per) = r.page();
    let mut q = TermQuery {
        hide_empty: r.b("hide_empty").unwrap_or(false),
        parent: r.i("parent"),
        search: r.s("search"),
        include: r.ids("include").unwrap_or_default(),
        slug: r.s("slug"),
        orderby: r.s("orderby").unwrap_or_else(|| "name".into()),
        order: r.s("order").unwrap_or_else(|| "asc".into()),
        limit: per,
        offset: (page - 1) * per,
    };
    if let Some(post) = r.i("post") {
        // Only for posts the caller may read (WordPress: rest_forbidden_context): no terms of
        // drafts or private posts, and no "does this id exist" answer.
        if !app.get_post(post).is_some_and(|p| can_read(app, &p)) {
            return Err(err(if current_user_id() > 0 { 403 } else { 401 }, "rest_forbidden_context", "Sorry, you are not allowed to list terms of this post."));
        }
        let ids: Vec<i64> = app.object_terms(post, taxonomy).iter().map(|t| t.term_id).collect();
        q.include = if ids.is_empty() { vec![-1] } else { ids };
    }
    let (terms, total) = app.get_terms(taxonomy, &q);
    paged(json!(terms.iter().map(|t| term_json(app, t)).collect::<Vec<_>>()), total, per)
}

fn save_term(app: &App, r: &RestReq, taxonomy: &str, id: Option<i64>) -> Result {
    // New tags (a flat taxonomy) need assign_terms, as in WordPress; categories and changes edit_terms.
    let flat = app.taxonomy(taxonomy).is_some_and(|t| !t.hierarchical);
    let cap = app.tax_cap(taxonomy, if flat && id.is_none() { "assign_terms" } else { "edit_terms" });
    if !app.current_user_can(&cap) {
        return Err(forbidden("Sorry, you are not allowed to create terms in this taxonomy."));
    }
    let t = match id {
        Some(i) => app.update_term(i, taxonomy, r.s("name").as_deref(), r.s("slug").as_deref(), r.s("description").as_deref(), r.i("parent")),
        None => app.insert_term(&r.s("name").unwrap_or_default(), taxonomy, &r.s("slug").unwrap_or_default(), &r.s("description").unwrap_or_default(), r.i("parent").unwrap_or(0)),
    };
    match t {
        Ok(t) if id.is_none() => created(term_json(app, &t)),
        Ok(t) => ok(term_json(app, &t)),
        Err(e) => {
            let (msg, existing) = e.split_once('|').map(|(m, id)| (m.to_string(), id.parse::<i64>().ok())).unwrap_or((e.clone(), None));
            let mut o = err(400, if existing.is_some() { "term_exists" } else { "rest_cannot_create" }, &msg);
            if let Some(eid) = existing {
                o.data["data"]["term_id"] = json!(eid);
            }
            Err(o)
        }
    }
}

fn delete_term(app: &App, r: &RestReq, id: Option<i64>, taxonomy: &str) -> Result {
    if !app.current_user_can(&app.tax_cap(taxonomy, "delete_terms")) {
        return Err(forbidden("Sorry, you are not allowed to delete this term."));
    }
    let t = id.and_then(|i| app.get_term_in(i, taxonomy)).ok_or_else(|| err(404, "rest_term_invalid", "Term does not exist."))?;
    if r.b("force") != Some(true) {
        return Err(err(501, "rest_trash_not_supported", "Terms do not support trashing. Set 'force=true' to delete."));
    }
    let previous = term_json(app, &t);
    app.delete_term(t.term_id, taxonomy).map_err(|e| err(400, "rest_cannot_delete", &e))?;
    ok(json!({"deleted": true, "previous": previous}))
}
