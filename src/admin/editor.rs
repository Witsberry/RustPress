//! Posts screens: the list (edit.php) and the editor (post.php / post-new.php).

use super::{expired, notice, page, pagination, Screen};
use crate::http::Resp;
use crate::posts::{Post, PostInput, PostQuery, STATUSES};
use crate::terms::TermQuery;
use crate::util::{self, esc_attr, esc_html};
use serde_json::json;

fn post_type_of(s: &Screen) -> String {
    let t = s.req.param("post_type");
    if t.is_empty() {
        "post".into()
    } else {
        t
    }
}

fn edit_link(s: &Screen, id: i64) -> String {
    s.url(&format!("post.php?post={id}&action=edit"))
}

/// edit.php
pub fn list(s: &Screen) -> Resp {
    let app = s.app;
    let pt_name = post_type_of(s);
    let Some(pt) = app.post_type(&pt_name) else { return crate::login::die(app, "Invalid post type.", "<p>Invalid post type.</p>", 400) };
    let cap = app.type_cap(&pt.name, "edit_posts");
    if !s.can(&cap) {
        return super::die_forbidden(app);
    }
    let q = if pt.name == "post" { String::new() } else { format!("post_type={}", pt.name) };
    let base = |extra: &str| -> String {
        let parts: Vec<&str> = [q.as_str(), extra].into_iter().filter(|x| !x.is_empty()).collect();
        if parts.is_empty() {
            s.url("edit.php")
        } else {
            s.url(&format!("edit.php?{}", parts.join("&")))
        }
    };
    // Bulk actions.
    let mut message = String::new();
    if s.req.is_post() && !s.req.param("bulk_action").is_empty() {
        if !s.check("bulk-posts") {
            return expired(app);
        }
        let ids = s.req.post.all_i64("post");
        let action = s.req.param("bulk_action");
        let mut n = 0;
        // A plugin's bulk action (bulk_actions-edit-<type>): handle_bulk_actions-edit-<type> gets
        // the action and the posts this user may edit (one call), and answers with a message.
        if !["trash", "untrash", "delete", "publish", "draft"].contains(&action.as_str()) {
            let offered = list_bulk_actions(app, &pt.name, false);
            if offered.iter().any(|(k, _)| *k == action) {
                let mine: Vec<i64> = ids.iter().copied().filter(|id| s.can_for("edit_post", *id) && app.get_post(*id).is_some_and(|p| p.post_type == pt.name)).take(500).collect();
                let reply = crate::hooks::apply_filters(app, &format!("handle_bulk_actions-edit-{}", pt.name), json!(""), &[json!(action), json!(mine)]);
                // WordPress handlers return the address to go back to (with their own query
                // arguments): that isn't a message, so the count is shown.
                message = reply
                    .as_str()
                    .filter(|m| !(m.starts_with("http://") || m.starts_with("https://") || m.starts_with('/') || m.starts_with('?') || m.contains(".php?")))
                    .map(|m| util::strip_tags(m).chars().take(300).collect())
                    .filter(|m: &String| !m.trim().is_empty())
                    .unwrap_or_else(|| format!("{} item{} updated.", mine.len(), if mine.len() == 1 { "" } else { "s" }));
            }
        }
        for id in &ids {
            let ok = match s.req.param("bulk_action").as_str() {
                "trash" if s.can_for("delete_post", *id) => app.trash_post(*id),
                "untrash" if s.can_for("delete_post", *id) => app.untrash_post(*id),
                "delete" if s.can_for("delete_post", *id) => app.delete_post(*id, true),
                "publish" if s.can_for("edit_post", *id) && s.can("publish_posts") => app.save_post(PostInput { id: *id, status: Some("publish".into()), ..Default::default() }).is_ok(),
                "draft" if s.can_for("edit_post", *id) => app.save_post(PostInput { id: *id, status: Some("draft".into()), ..Default::default() }).is_ok(),
                _ => false,
            };
            n += ok as usize;
        }
        if message.is_empty() {
            message = format!("{n} item{} updated.", if n == 1 { "" } else { "s" });
        }
    }
    match s.req.get.str("message").as_str() {
        "trashed" => message = "1 item moved to the Trash.".into(),
        "untrashed" => message = "1 item restored from the Trash.".into(),
        "deleted" => message = "1 item permanently deleted.".into(),
        _ => {}
    }
    let status = s.req.get.str("post_status");
    let paged = s.req.get.i64("paged").max(1);
    let per = 20;
    let search = s.req.get.str("s");
    let plugin_statuses: Vec<crate::app::PostStatus> = app.registry.read().statuses_for(&pt.name).into_iter().cloned().collect();
    let hidden: Vec<String> = plugin_statuses.iter().filter(|x| !x.show_in_admin_all_list).map(|x| x.name.clone()).collect();
    let mut query = PostQuery {
        post_type: vec![pt.name.clone()],
        per_page: per,
        page: paged,
        status: if status.is_empty() { vec!["any".into()] } else { vec![status.clone()] },
        status_not: if status.is_empty() { hidden.clone() } else { vec![] },
        ..Default::default()
    };
    if !search.is_empty() {
        query.search = Some(search.clone());
    }
    if s.req.get.has("author") {
        query.author = Some(s.req.get.i64("author"));
    }
    // Filters: a term of this type's taxonomies (`?product_cat=shoes`, `category_name`), and
    // registered meta (`meta_key`, `meta_value`): the dropdowns restrict_manage_posts draws.
    // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
    // waits for it, and every later request waits behind that).
    let taxonomies_snapshot5: Vec<_> = app.registry.read().taxonomies.iter().filter(|t| t.object_types.contains(&pt.name) || pt.taxonomies.contains(&t.name)).cloned().collect();
    for t in taxonomies_snapshot5.iter() {
        let slug = s.req.get.str(if t.name == "category" { "category_name" } else { &t.name });
        if !slug.is_empty() {
            query.tax.push(app.get_term_by("slug", &slug, &t.name).map(|x| vec![x.term_taxonomy_id]).unwrap_or_else(|| vec![0]));
        }
    }
    let meta_key = s.req.get.str("meta_key");
    if !meta_key.is_empty() && app.registry.read().registered_meta.iter().any(|m| m.key == meta_key && (m.post_type == pt.name || m.post_type == "*")) {
        let v = s.req.get.str("meta_value");
        query.meta_key = Some((meta_key, (!v.is_empty()).then_some(v)));
    }
    if pt.hierarchical && status.is_empty() && search.is_empty() {
        query.orderby = "menu_order".into();
        query.order = "ASC".into();
    }
    if !s.can(&app.type_cap(&pt.name, "edit_others_posts")) {
        query.author = Some(s.uid);
    }
    let (posts, total) = app.query_posts(&query);
    let counts = app.count_posts(&pt.name);
    let all: i64 = counts.iter().filter(|(st, _)| st != "trash" && st != "auto-draft" && st != "inherit" && !hidden.contains(st)).map(|(_, n)| n).sum();
    let mut views = vec![format!("<li><a href=\"{}\"{}>All <span class=\"count\">({all})</span></a></li>", esc_attr(&base("")), if status.is_empty() { " class=\"current\"" } else { "" })];
    let plugin_views: Vec<(String, String)> = plugin_statuses.iter().filter(|x| x.show_in_admin_status_list).map(|x| (x.name.clone(), crate::posts::status_label(app, &x.name))).collect();
    for (st, label) in STATUSES.iter().map(|(a, b)| (a.to_string(), b.to_string())).chain(plugin_views) {
        let (st, label) = (st.as_str(), esc_html(&label));
        if let Some((_, n)) = counts.iter().find(|(x, _)| x == st) {
            views.push(format!(
                "<li> | <a href=\"{}\"{}>{label} <span class=\"count\">({n})</span></a></li>",
                esc_attr(&base(&format!("post_status={st}"))),
                if status == *st { " class=\"current\"" } else { "" }
            ));
        }
    }
    // Hidden taxonomies (`show_ui` off) get no column either.
    let taxes: Vec<crate::app::Taxonomy> = app.registry.read().taxonomies.iter().filter(|t| t.show_ui() && (t.object_types.contains(&pt.name) || pt.taxonomies.contains(&t.name))).cloned().collect();
    // Columns (manage_<type>_posts_columns): a plugin adds its own (price, stock) or drops the
    // author, comments, date or a taxonomy; the title stays. Its cells come from one batch call.
    // Keys as WordPress names them: `categories`, `tags`, `taxonomy-<name>`.
    let tax_col = |name: &str| match name {
        "category" => "categories".to_string(),
        "post_tag" => "tags".to_string(),
        n => format!("taxonomy-{n}"),
    };
    let mut core_cols: Vec<(String, String)> = vec![("author".into(), "Author".into())];
    core_cols.extend(taxes.iter().map(|t| (tax_col(&t.name), t.label.clone())));
    core_cols.push(("comments".into(), "Comments".into()));
    core_cols.push(("date".into(), "Date".into()));
    // manage_<type>_posts_columns, then the screen's manage_edit-<type>_columns (WooCommerce's).
    let col_hook = format!("manage_{}_posts_columns", pt.name);
    let screen_hook = format!("manage_edit-{}_columns", pt.name);
    let (shown, custom): (Vec<String>, Vec<(String, String)>) = if app.hooks.has(&col_hook) || app.hooks.has(&screen_hook) {
        let mut have = serde_json::Map::new();
        have.insert("cb".into(), json!("<input type=\"checkbox\" />"));
        have.insert("title".into(), json!("Title"));
        for (k, l) in &core_cols {
            have.insert(k.clone(), json!(l));
        }
        let mut out = serde_json::Value::Object(have);
        for hook in [&col_hook, &screen_hook] {
            if app.hooks.has(hook) {
                out = crate::hooks::apply_filters(app, hook, out, &[]);
            }
        }
        let out = out.as_object().cloned().unwrap_or_default();
        let shown = core_cols.iter().filter(|(k, _)| out.contains_key(k)).map(|(k, _)| k.clone()).collect();
        let custom = out
            .iter()
            .filter(|(k, _)| !["cb", "title"].contains(&k.as_str()) && !core_cols.iter().any(|(c, _)| c == *k))
            .filter_map(|(k, v)| {
                let key: String = k.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
                (!key.is_empty()).then(|| (key, util::strip_tags(v.as_str().unwrap_or("")).chars().take(60).collect()))
            })
            .take(12)
            .collect();
        (shown, custom)
    } else {
        (core_cols.iter().map(|(k, _)| k.clone()).collect(), vec![])
    };
    let cells: Vec<serde_json::Value> = if custom.is_empty() || posts.is_empty() {
        vec![]
    } else {
        let items = posts.iter().flat_map(|p| custom.iter().map(move |(k, _)| (json!(""), vec![json!(k), json!(p.id)]))).collect();
        crate::hooks::apply_filters_batch(app, &format!("manage_{}_posts_custom_column", pt.name), items)
    };
    let show = |k: &str| shown.iter().any(|x| x == k);
    let list_nonce = s.nonce("bulk-posts");
    let mut rows = String::new();
    for (row_index, p) in posts.iter().enumerate() {
        let author = app.get_user(p.author).map(|u| u.display_name).unwrap_or_default();
        let title = if p.title.is_empty() { "(no title)".to_string() } else { p.title.clone() };
        let depth = if pt.hierarchical { app.post_ancestors(p).len() } else { 0 };
        let state = match p.status.as_str() {
            "draft" => " — <span class=\"post-state is-draft\">Draft</span>",
            "pending" => " — <span class=\"post-state is-pending\">Pending</span>",
            "private" => " — <span class=\"post-state is-private\">Private</span>",
            "future" => " — <span class=\"post-state is-future\">Scheduled</span>",
            _ => "",
        };
        let plugin_state =
            plugin_statuses.iter().find(|x| x.name == p.status).map(|x| format!(" — <span class=\"post-state\">{}</span>", esc_html(&crate::posts::status_label(app, &x.name)))).unwrap_or_default();
        let state = format!("{state}{plugin_state}");
        let extra_state = if app.opt("show_on_front") == "page" && app.opt_i64("page_on_front", 0) == p.id {
            " — <span class=\"post-state\">Front Page</span>"
        } else if app.opt_i64("page_for_posts", 0) == p.id && app.opt("show_on_front") == "page" {
            " — <span class=\"post-state\">Posts Page</span>"
        } else if p.post_type == "post" && app.is_sticky(p.id) {
            " — <span class=\"post-state\">Sticky</span>"
        } else if !p.password.is_empty() {
            " — <span class=\"post-state\">Password protected</span>"
        } else {
            ""
        };
        let mut actions = Vec::new();
        if p.status == "trash" {
            if s.can_for("delete_post", p.id) {
                actions.push(format!(
                    "<span class=\"untrash\"><a href=\"{}\">Restore</a></span>",
                    esc_attr(&s.action_url(&format!("post.php?post={}&action=untrash", p.id), &format!("untrash-post_{}", p.id)))
                ));
                actions.push(format!(
                    "<span class=\"delete\"><a href=\"{}\">Delete Permanently</a></span>",
                    esc_attr(&s.action_url(&format!("post.php?post={}&action=delete", p.id), &format!("delete-post_{}", p.id)))
                ));
            }
        } else {
            if s.can_for("edit_post", p.id) {
                actions.push(format!("<span class=\"edit\"><a href=\"{}\">Edit</a></span>", esc_attr(&edit_link(s, p.id))));
            }
            if s.can_for("delete_post", p.id) {
                actions.push(format!(
                    "<span class=\"trash\"><a href=\"{}\" @click.prevent=\"trash()\">Trash</a></span>",
                    esc_attr(&s.action_url(&format!("post.php?post={}&action=trash", p.id), &format!("trash-post_{}", p.id)))
                ));
            }
            let view = if p.status == "publish" { "View" } else { "Preview" };
            actions.push(format!("<span class=\"view\"><a href=\"{}\">{view}</a></span>", esc_attr(&app.permalink(p))));
        }
        // post_row_actions / page_row_actions: plugins add links ("Edit with Builder", "Duplicate").
        let row_hook = if pt.hierarchical { "page_row_actions" } else { "post_row_actions" };
        if app.hooks.has(row_hook) {
            let keys = if p.status == "trash" { vec!["untrash", "delete"] } else { vec!["edit", "trash", "view"] };
            let mut have = serde_json::Map::new();
            let mut i = 0;
            for k in keys {
                if let Some(a) = actions.get(i).filter(|a| a.starts_with(&format!("<span class=\"{k}\">"))) {
                    have.insert(k.to_string(), json!(a));
                    i += 1;
                }
            }
            let original = have.clone();
            let post = json!({"ID": p.id, "post_type": p.post_type, "post_title": p.title, "post_status": p.status, "post_name": p.name, "post_author": p.author});
            if let serde_json::Value::Object(out) = crate::hooks::apply_filters(app, row_hook, serde_json::Value::Object(have), &[post]) {
                actions = out
                    .iter()
                    .filter_map(|(k, v)| {
                        let html = v.as_str()?;
                        // The core's own links stay as they are; anything a plugin wrote is cleaned.
                        if original.get(k).and_then(|o| o.as_str()) == Some(html) {
                            Some(html.to_string())
                        } else {
                            let k: String = k.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
                            Some(format!("<span class=\"{k}\">{}</span>", util::kses(html)))
                        }
                    })
                    .take(20)
                    .collect();
            }
        }
        let mut cols = String::new();
        for t in taxes.iter().filter(|t| show(&tax_col(&t.name))) {
            let names: Vec<String> = app
                .object_terms(p.id, &t.name)
                .iter()
                .map(|x| format!("<a href=\"{}\">{}</a>", esc_attr(&base(&format!("{}={}", if t.name == "category" { "category_name" } else { &t.name }, x.slug))), esc_html(&x.name)))
                .collect();
            cols.push_str(&format!("<td class=\"column-categories\">{}</td>", if names.is_empty() { "—".into() } else { names.join(", ") }));
        }
        let date = util::parse_mysql(&p.date)
            .map(|d| {
                format!(
                    "{}<br>{}",
                    if p.status == "publish" {
                        "Published"
                    } else if p.status == "future" {
                        "Scheduled"
                    } else {
                        "Last Modified"
                    },
                    util::php_date("Y/m/d \\a\\t g:i a", &d)
                )
            })
            .unwrap_or_default();
        for (ci, (k, _)) in custom.iter().enumerate() {
            let html = cells.get(row_index * custom.len() + ci).and_then(|v| v.as_str().map(str::to_string).or_else(|| (v.is_number()).then(|| v.to_string()))).unwrap_or_default();
            cols.push_str(&format!("<td class=\"column-{k}\">{}</td>", util::kses(&html)));
        }
        let author_cell = if show("author") { format!("<td class=\"column-author\">{}</td>", esc_html(&author)) } else { String::new() };
        let comments_cell = if show("comments") { format!("<td class=\"column-comments\">{}</td>", p.comment_count) } else { String::new() };
        let date_cell = if show("date") { format!("<td class=\"column-date\" data-colname=\"Date\">{date}</td>") } else { String::new() };
        rows.push_str(&format!(
            "<tr id=\"post-{id}\" x-data=\"postRow({id}, '{row_nonce}')\" :class=\"gone && 'is-trashed'\"><th class=\"check-column\"><input type=\"checkbox\" name=\"post[]\" value=\"{id}\" aria-label=\"Select {t}\"></th><td class=\"column-title column-primary\"><strong>{pad}<a class=\"row-title\" href=\"{edit}\">{t}</a>{state}{extra_state}</strong><div class=\"row-actions\">{actions}</div><div class=\"trashed-note\" x-show=\"undo\" x-cloak>Moved to the Trash. <a href=\"#\" @click.prevent=\"restore()\">Undo</a></div><div class=\"ajax-error\" x-show=\"error\" x-text=\"error\" x-cloak></div></td>{author_cell}{cols}{comments_cell}{date_cell}</tr>",
            id = p.id,
            t = esc_html(&title),
            pad = "— ".repeat(depth),
            edit = esc_attr(&edit_link(s, p.id)),
            actions = actions.join(" | "),
            row_nonce = list_nonce,
        ));
    }
    if rows.is_empty() {
        rows = format!("<tr><td colspan=\"{}\">No {} found.</td></tr>", 2 + shown.len() + custom.len(), esc_html(&pt.label.to_lowercase()));
    }
    let mut tax_heads: String = taxes.iter().filter(|t| show(&tax_col(&t.name))).map(|t| format!("<th class=\"column-categories\">{}</th>", esc_html(&t.label))).collect();
    tax_heads.extend(custom.iter().map(|(k, l)| format!("<th class=\"column-{k}\">{}</th>", esc_html(l))));
    let author_head = if show("author") { "<th class=\"column-author\">Author</th>".to_string() } else { String::new() };
    let comments_head =
        if show("comments") { format!("<th class=\"column-comments\"><span title=\"Comments\" aria-label=\"Comments\">{}</span></th>", super::svg("comments", 18)) } else { String::new() };
    let date_head = if show("date") { "<th class=\"column-date\">Date</th>" } else { "" };
    let bulk: String = list_bulk_actions(app, &pt.name, status == "trash").iter().map(|(k, l)| format!("<option value=\"{}\">{}</option>", esc_attr(k), esc_html(l))).collect();
    // restrict_manage_posts: a plugin's filter dropdowns (form controls only) beside Filter.
    let filters = if app.hooks.has("restrict_manage_posts") {
        let html = crate::hooks::apply_filters(app, "restrict_manage_posts", json!(""), &[json!(pt.name), json!("top")]);
        html.as_str().map(util::kses_form).filter(|h| !h.trim().is_empty())
    } else {
        None
    };
    let filters = filters
        .map(|h| {
            let keep = [("post_type", if pt.name == "post" { String::new() } else { pt.name.clone() }), ("post_status", status.clone())];
            let hidden: String = keep.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("<input type=\"hidden\" name=\"{k}\" value=\"{}\">", esc_attr(v))).collect();
            format!("<form method=\"get\" class=\"actions\">{hidden}{h} <button class=\"button\">Filter</button></form>")
        })
        .unwrap_or_default();
    let body = format!(
        r#"<div class="wrap"><h1>{label}</h1> <a href="{new}" class="page-title-action">Add New {singular}</a><hr class="wp-header-end">{msg}
<ul class="subsubsub">{views}</ul>{filters}
<form method="get" class="search-box">{pt_hidden}<label class="screen-reader-text" for="post-search-input">Search</label><input type="search" id="post-search-input" name="s" value="{search}"><button class="button">Search {label}</button></form>
<form method="post">{nonce}<div class="tablenav"><div class="actions"><select name="bulk_action" aria-label="Bulk actions"><option value="">Bulk actions</option>{bulk}</select><button class="button">Apply</button></div>{pager}</div>
<table class="wp-list-table"><thead><tr><td class="check-column"><input type="checkbox" onclick="document.querySelectorAll('input[name=&quot;post[]&quot;]').forEach(c=>c.checked=this.checked)" aria-label="Select all"></td><th class="column-title column-primary">Title</th>{author_head}{tax_heads}{comments_head}{date_head}</tr></thead><tbody>{rows}</tbody></table></form></div>"#,
        label = esc_html(&pt.label),
        singular = esc_html(&pt.singular),
        new = esc_attr(&s.url(&format!("post-new.php{}", if q.is_empty() { String::new() } else { format!("?{q}") }))),
        msg = notice("success", &message),
        views = views.join(""),
        pt_hidden = if pt.name == "post" { String::new() } else { format!("<input type=\"hidden\" name=\"post_type\" value=\"{}\">", esc_attr(&pt.name)) },
        search = esc_attr(&search),
        nonce = s.nonce_field("bulk-posts"),
        pager = pagination(s, total, per, paged),
    );
    page(s, &pt.label, &format!("edit.php{}", if q.is_empty() { String::new() } else { format!("?{q}") }), &body)
}

/// The list's bulk actions: the core's, then a plugin's (`bulk_actions-edit-<type>`: a map of
/// action to label; it may drop the core's too). Not for the Trash view.
fn list_bulk_actions(app: &crate::app::App, post_type: &str, trash: bool) -> Vec<(String, String)> {
    let core: Vec<(String, String)> = if trash {
        vec![("untrash".into(), "Restore".into()), ("delete".into(), "Delete permanently".into())]
    } else {
        vec![("publish".into(), "Publish".into()), ("draft".into(), "Move to Draft".into()), ("trash".into(), "Move to Trash".into())]
    };
    let hook = format!("bulk_actions-edit-{post_type}");
    if trash || !app.hooks.has(&hook) {
        return core;
    }
    let have: serde_json::Map<String, serde_json::Value> = core.iter().map(|(k, l)| (k.clone(), json!(l))).collect();
    let out = crate::hooks::apply_filters(app, &hook, serde_json::Value::Object(have), &[]);
    let Some(out) = out.as_object() else { return core };
    out.iter()
        .filter_map(|(k, v)| {
            let key: String = k.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(60).collect();
            let label: String = util::strip_tags(v.as_str()?).chars().take(60).collect();
            (!key.is_empty() && !label.trim().is_empty()).then_some((key, label))
        })
        .take(20)
        .collect()
}

/// post.php: save, trash, restore, delete, or show the editor.
/// The theme's page around a post's content, for the block editor's canvas (see
/// `frontend::editor_shell`). Only for someone who may edit the post; never cached, and a
/// sandbox policy so opening it directly runs nothing.
pub fn shell(s: &Screen) -> Resp {
    let id = s.req.get.i64("post");
    if id <= 0 || s.app.get_post(id).is_none() || !s.app.current_user_can_for("edit_post", id) {
        return Resp::new(404, "text/plain; charset=UTF-8", "Not found");
    }
    match crate::frontend::editor_shell(s.app, id) {
        Some(html) => Resp::html(html).header("Cache-Control", "no-store").header("Content-Security-Policy", "sandbox").header("X-Robots-Tag", "noindex"),
        None => Resp::new(204, "text/plain; charset=UTF-8", ""),
    }
}

pub fn post_php(s: &Screen) -> Resp {
    let app = s.app;
    let id = s.req.param("post").parse::<i64>().unwrap_or(0);
    let action = s.req.param("action");
    if s.req.is_post() && action == "quickdraft" {
        if !s.check("add-post") || !s.can("edit_posts") {
            return expired(app);
        }
        let r = app.save_post(PostInput {
            post_type: Some("post".into()),
            title: Some(s.req.post.str("post_title")),
            content: Some(s.req.post.str("content")),
            status: Some("draft".into()),
            ..Default::default()
        });
        return Resp::redirect(&match r {
            Ok(_) => s.url("index.php"),
            Err(_) => s.url("index.php"),
        });
    }
    if s.req.is_post() && action == "editpost" {
        return save(s, id);
    }
    let Some(p) = app.get_post(id) else { return crate::login::die(app, "Invalid post ID.", "<p>You attempted to edit an item that doesn’t exist. Perhaps it was deleted?</p>", 404) };
    let list_url = s.url(&format!("edit.php{}", if p.post_type == "post" { String::new() } else { format!("?post_type={}", p.post_type) }));
    let back = |msg: &str| Resp::redirect(&util::add_query_arg(&list_url, "message", msg));
    match action.as_str() {
        "trash" => {
            if !s.check(&format!("trash-post_{id}")) {
                return expired(app);
            }
            if !s.can_for("delete_post", id) {
                return super::die_forbidden(app);
            }
            app.trash_post(id);
            back("trashed")
        }
        "untrash" => {
            if !s.check(&format!("untrash-post_{id}")) {
                return expired(app);
            }
            if !s.can_for("delete_post", id) {
                return super::die_forbidden(app);
            }
            app.untrash_post(id);
            back("untrashed")
        }
        "delete" => {
            if !s.check(&format!("delete-post_{id}")) {
                return expired(app);
            }
            if !s.can_for("delete_post", id) {
                return super::die_forbidden(app);
            }
            let is_media = p.post_type == "attachment";
            app.delete_post(id, true);
            if is_media {
                Resp::redirect(&s.url("upload.php?deleted=1"))
            } else {
                back("deleted")
            }
        }
        _ => {
            if p.post_type == "attachment" {
                return super::screens::media_edit(s, &p);
            }
            edit(s, Some(p))
        }
    }
}

/// How long an editor's lock lasts without a refresh (WordPress: 150 seconds).
const LOCK_SECS: i64 = 150;

/// Who else is editing this post now: their name, from `_edit_lock` (`time:user`, as WordPress
/// stores it) when it is fresh and not ours.
pub fn lock_holder(app: &crate::app::App, id: i64, me: i64) -> Option<String> {
    held_by_other(app, &app.post_meta(id, "_edit_lock"), me)
}

/// The other editor's name when the lock value `time:user` is fresh and not ours.
fn held_by_other(app: &crate::app::App, v: &str, me: i64) -> Option<String> {
    let (ts, uid) = v.split_once(':')?;
    let (ts, uid) = (ts.trim().parse::<i64>().ok()?, uid.trim().parse::<i64>().ok()?);
    let age = chrono::Utc::now().timestamp() - ts;
    // Old, or dated in the future (never written by us): nobody's.
    if uid == me || uid <= 0 || !(-60..=LOCK_SECS).contains(&age) {
        return None;
    }
    Some(app.get_user(uid).map(|u| u.display_name).filter(|n| !n.is_empty()).unwrap_or_else(|| "Someone".into()))
}

/// Take or refresh the lock unless someone else holds a fresh one (never taken from them).
/// Returns the other editor's name when they hold it.
///
/// Taken atomically: two editors opening the post at the same moment can't both get it. One
/// transaction per post at a time (SQLite: the write lock; MySQL and PostgreSQL: the post's row,
/// locked FOR UPDATE), so reading the lock and writing ours can't interleave with another taker.
pub fn touch_lock(app: &crate::app::App, id: i64, me: i64) -> Option<String> {
    use crate::db::{params, Dialect};
    let db = &app.db;
    let mine = format!("{}:{me}", chrono::Utc::now().timestamp());
    // Bookkeeping, not content: no page cache flush, CDN purge or static publish.
    crate::pagecache::quietly(|| {
        db.transaction(|| {
            if db.dialect != Dialect::Sqlite {
                db.rows("SELECT ID FROM {posts} WHERE ID=?1 FOR UPDATE", &params![id]);
            }
            let rows = db.rows("SELECT meta_id, meta_value FROM {postmeta} WHERE post_id=?1 AND meta_key='_edit_lock' ORDER BY meta_id", &params![id]);
            if let Some(other) = rows.first().and_then(|r| held_by_other(app, &r.str(1), me)) {
                return Ok(Some(other));
            }
            match rows.first() {
                None => db.insert("INSERT INTO {postmeta} (post_id, meta_key, meta_value) VALUES (?1, '_edit_lock', ?2)", &params![id, mine.as_str()]).map(|_| ()),
                Some(first) => {
                    // One lock row (an old duplicate goes).
                    if rows.len() > 1 {
                        db.execute("DELETE FROM {postmeta} WHERE post_id=?1 AND meta_key='_edit_lock' AND meta_id>?2", &params![id, first.i64(0)])?;
                    }
                    db.execute("UPDATE {postmeta} SET meta_value=?1 WHERE meta_id=?2", &params![mine.as_str(), first.i64(0)]).map(|_| ())
                }
            }?;
            Ok(None)
        })
        .unwrap_or(None)
    })
}

/// The post as an editor opened it: its modified time and a fingerprint of what it says, so a
/// change saved in the same second is noticed too (`2026-01-02 03:04:05|9f2c…`).
fn opened_token(p: &Post) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for part in [&p.title, &p.content, &p.excerpt, &p.status, &p.password, &p.date_gmt, &p.name] {
        h.update(part.as_bytes());
        h.update([0u8]);
    }
    format!("{}|{}", p.modified_gmt, &hex::encode(h.finalize())[..16])
}

/// Whether the post is still as the editor opened it (a form from before the fingerprint
/// carries only the time).
fn same_state(opened: &str, now: &str) -> bool {
    match opened.split_once('|') {
        Some(_) => opened == now,
        None => now.split('|').next() == Some(opened),
    }
}

fn save(s: &Screen, id: i64) -> Resp {
    let app = s.app;
    let f = &s.req.post;
    if !s.check(&format!("update-post_{id}")) {
        return expired(app);
    }
    let pt_name = if id > 0 { app.get_post(id).map(|p| p.post_type).unwrap_or_default() } else { f.str("post_type") };
    let Some(pt) = app.post_type(&pt_name) else { return expired(app) };
    if id > 0 && !s.can_for("edit_post", id) || id == 0 && !s.can(&app.type_cap(&pt.name, "create_posts")) {
        return super::die_forbidden(app);
    }
    let mut status = f.str("post_status");
    let can_publish = s.can(&app.type_cap(&pt.name, "publish_posts"));
    if (status == "publish" || status == "private" || status == "future") && !can_publish {
        status = "pending".into();
    }
    let visibility = f.str("visibility");
    if visibility == "private" && status == "publish" {
        status = "private".into();
    }
    let mut input = PostInput {
        id,
        post_type: Some(pt.name.clone()),
        title: Some(f.str("post_title")),
        content: Some(f.str("content")),
        excerpt: if f.has("excerpt") { Some(f.str("excerpt")) } else { None },
        status: Some(status),
        name: if f.has("post_name") { Some(f.str("post_name")) } else { None },
        comment_status: Some(if f.has("comment_status") { "open".into() } else { "closed".into() }),
        ping_status: Some(if f.has("ping_status") { "open".into() } else { "closed".into() }),
        password: Some(if visibility == "password" { f.str("post_password") } else { String::new() }),
        date: Some(f.str("post_date")).filter(|d| !d.is_empty()),
        featured_media: if f.has("_thumbnail_id") { Some(f.i64("_thumbnail_id")) } else { None },
        // Sticky is an editor's call, as in WordPress.
        sticky: if pt.name == "post" && s.can(&app.type_cap(&pt.name, "edit_others_posts")) { Some(f.has("sticky")) } else { None },
        ..Default::default()
    };
    if f.has("post_author") && s.can(&app.type_cap(&pt.name, "edit_others_posts")) {
        input.author = Some(f.i64("post_author"));
    }
    if pt.hierarchical {
        input.parent = Some(f.i64("parent_id"));
        input.menu_order = Some(f.i64("menu_order"));
    }
    if f.has("page_template") {
        input.meta.push(("_wp_page_template".into(), f.str("page_template")));
    }
    if f.has("rp_seo_present") {
        input.meta.push((crate::seo::META_TITLE.into(), util::strip_tags(&f.str("rp_seo_title")).trim().chars().take(120).collect()));
        input.meta.push((crate::seo::META_DESCRIPTION.into(), util::strip_tags(&f.str("rp_seo_description")).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect()));
        input.meta.push((crate::seo::META_NOINDEX.into(), if f.has("rp_seo_noindex") { "1".into() } else { String::new() }));
    }
    let taxes: Vec<crate::app::Taxonomy> = app.registry.read().taxonomies.iter().filter(|t| t.object_types.contains(&pt.name) || pt.taxonomies.contains(&t.name)).cloned().collect();
    // Terms only for taxonomies the user may assign (assign_terms), as WordPress's edit_post.
    for t in taxes.into_iter().filter(|t| app.current_user_can(&app.tax_cap(&t.name, "assign_terms"))) {
        if t.hierarchical {
            if f.has(&format!("tax_present_{}", t.name)) {
                input.terms.push((t.name.clone(), f.all_i64(&format!("tax_input_{}", t.name))));
            }
        } else if f.has(&format!("tax_input_{}", t.name)) {
            input.terms.push((t.name.clone(), app.term_ids_from_names(&f.str(&format!("tax_input_{}", t.name)), &t.name)));
        }
    }
    // Fields of plugins' meta boxes: checked against their types; nothing is saved if one is wrong.
    match crate::fields::collect(app, &pt.name, f) {
        Ok(values) => input.meta.extend(values),
        Err(errors) => {
            let list: String = errors.iter().map(|e| format!("<li>{}</li>", esc_html(e))).collect();
            return crate::login::die(
                app,
                "Some fields need fixing",
                &format!("<p>Nothing was saved. Please go back and fix:</p><ul>{list}</ul><p><a href=\"javascript:history.back()\">« Back to the editor</a></p>"),
                400,
            );
        }
    }
    // Custom fields (postmeta) edited in the "Custom Fields" box.
    let owned = crate::fields::owned_keys(app, &pt.name);
    for (i, k) in f.all("meta_key").iter().enumerate() {
        let k = k.trim();
        // Plain names only, as MySQL finds the row: `＿edit_lock` or `_thumbnail_id ` would reach
        // the protected `_` keys (see fields::reserved_key).
        if !k.is_empty() && !k.starts_with('_') && !crate::fields::reserved_key(k) && !owned.iter().any(|o| o == k) {
            input.meta.push((k.to_string(), f.all("meta_value").get(i).cloned().unwrap_or_default()));
        }
    }
    // Saved by someone else (or another window) since this editor was opened: this save still
    // goes through (their version is kept as a revision), and the editor says so.
    let opened = f.str("rp_opened");
    let conflict = if id > 0 && !opened.is_empty() {
        // Named only when the last change was a save here (scheduled publishing, REST, plugins and
        // agents don't say who): otherwise 0, "changed".
        app.get_post(id).map(|cur| opened_token(&cur)).filter(|now| !same_state(&opened, now)).map(|now| {
            if app.post_meta(id, "_rp_saved_at") == now {
                app.post_meta(id, "_edit_last").parse::<i64>().unwrap_or(0)
            } else {
                0
            }
        })
    } else {
        None
    };
    // Plugins drawing their own boxes read the form in save_post ($_POST in PHP).
    crate::fields::set_submitted(Some(crate::fields::submitted_for_plugins(f)));
    let saved = app.save_post(input);
    crate::fields::set_submitted(None);
    match saved {
        Ok(new_id) => {
            app.set_post_meta(new_id, "_edit_last", &s.uid.to_string());
            if let Some(now) = app.get_post(new_id) {
                app.set_post_meta(new_id, "_rp_saved_at", &opened_token(&now));
            }
            touch_lock(app, new_id, s.uid);
            let mut to = util::add_query_arg(&edit_link(s, new_id), "message", if id == 0 { "6" } else { "1" });
            // Who saved in between is read again when the page is shown, never from the address.
            if let Some(by) = conflict {
                app.set_user_meta(s.uid, "rp_save_conflict", &format!("{new_id}:{by}"));
                to = util::add_query_arg(&to, "conflict", "1");
            }
            Resp::redirect(&to)
        }
        Err(e) => crate::login::die(app, "Could not save", &format!("<p>{}</p>", esc_html(&e)), 400),
    }
}

/// The editor screen.
pub fn edit(s: &Screen, existing: Option<Post>) -> Resp {
    let app = s.app;
    let pt_name = existing.as_ref().map(|p| p.post_type.clone()).unwrap_or_else(|| post_type_of(s));
    let Some(pt) = app.post_type(&pt_name) else { return crate::login::die(app, "Invalid post type.", "<p>Invalid post type.</p>", 400) };
    let is_page = pt.name == "page";
    match &existing {
        Some(p) if !s.can_for("edit_post", p.id) => return super::die_forbidden(app),
        None if !s.can(&app.type_cap(&pt.name, "create_posts")) => return super::die_forbidden(app),
        _ => {}
    }
    let p = existing.clone().unwrap_or(Post {
        post_type: pt.name.clone(),
        status: "draft".into(),
        comment_status: if is_page || app.opt("default_comment_status") == "closed" { "closed".into() } else { "open".into() },
        ping_status: "open".into(),
        author: s.uid,
        ..Default::default()
    });
    let id = p.id;
    let message = match s.req.get.str("message").as_str() {
        "1" => format!("{} updated. <a href=\"{}\">View {}</a>", esc_html(&pt.singular), esc_attr(&app.permalink(&p)), esc_html(&pt.singular.to_lowercase())),
        "6" => format!("{} saved. <a href=\"{}\">View {}</a>", esc_html(&pt.singular), esc_attr(&app.permalink(&p)), esc_html(&pt.singular.to_lowercase())),
        _ => String::new(),
    };
    // Someone saved in between (see save), or is editing it now.
    let mut warning = String::new();
    // Shown once, to the person whose save it was (the note is theirs, kept on their account).
    let by = if id > 0 && s.req.get.has("conflict") {
        let note = app.user_meta(s.uid, "rp_save_conflict");
        app.db.delete_meta(crate::db::MetaType::User, s.uid, "rp_save_conflict");
        note.split_once(':').filter(|(p, _)| p.parse::<i64>().ok() == Some(id)).and_then(|(_, b)| b.parse::<i64>().ok())
    } else {
        None
    };
    if let Some(by) = by {
        let thing = esc_html(&pt.singular.to_lowercase());
        let text = match by {
            0 => format!("This {thing} was changed after you opened it (by a scheduled publish, another tool or someone else). Your version is the one saved now; the other is kept as an earlier version (Revisions). Check nothing is missing."),
            b if b == s.uid => format!("You saved this {thing} in another window or tab after opening it here. This version is the one saved now; the other is kept as an earlier version (Revisions)."),
            b => format!(
                "{} saved this {thing} after you opened it. Your version is the one saved now; theirs is kept as an earlier version (Revisions). Check nothing of theirs is missing.",
                esc_html(&app.get_user(b).map(|u| u.display_name).filter(|n| !n.is_empty()).unwrap_or_else(|| "Someone".into()))
            ),
        };
        warning.push_str(&super::notice("warning", &text));
    }
    let editing_now = if id > 0 && !s.req.is_post() { touch_lock(app, id, s.uid) } else { None };
    if let Some(other) = &editing_now {
        warning.push_str(&super::notice(
            "warning",
            &format!("<b>{}</b> is editing this {} now. If you both save, the last save wins (the other version is kept in Revisions).", esc_html(other), esc_html(&pt.singular.to_lowercase())),
        ));
    }
    let images: Vec<serde_json::Value> = app
        .query_posts(&PostQuery { post_type: vec!["attachment".into()], status: vec!["inherit".into()], mime_prefix: Some("image/".into()), per_page: 200, ..Default::default() })
        .0
        .iter()
        .map(|a| json!({"id": a.id, "title": if a.title.is_empty() { a.name.clone() } else { a.title.clone() }, "url": crate::media::attachment_url(app, a), "alt": app.post_meta(a.id, "_wp_attachment_image_alt")}))
        .collect();
    let can_publish = s.can(if is_page { "publish_pages" } else { "publish_posts" });
    // A plugin's status (an order's "Processing") is kept by Update and offered in the list.
    let plugin_statuses: Vec<crate::app::PostStatus> = app.registry.read().statuses_for(&p.post_type).into_iter().cloned().collect();
    let custom_status = plugin_statuses.iter().any(|x| x.name == p.status);
    let plugin_opts: String = plugin_statuses
        .iter()
        .map(|x| format!("<option value=\"{}\"{}>{}</option>", esc_attr(&x.name), if x.name == p.status { " selected" } else { "" }, esc_html(&crate::posts::status_label(app, &x.name))))
        .collect();
    let primary_label = if custom_status || p.status == "publish" || p.status == "private" || p.status == "future" {
        "Update"
    } else if can_publish {
        "Publish"
    } else {
        "Submit for Review"
    };
    let visibility = if p.status == "private" {
        "private"
    } else if !p.password.is_empty() {
        "password"
    } else {
        "public"
    };
    let date_value = if p.date.is_empty() || p.date.starts_with("0000") { String::new() } else { p.date.replace(' ', "T").chars().take(16).collect() };

    // Sidebar boxes.
    let mut side = String::new();
    side.push_str(&format!(
        r#"<div class="postbox"><h2 class="hndle">Publish</h2><div class="inside">
<p>Status: <b>{status_label}</b></p>
<label for="post_status_select">Status</label><select id="post_status_select" @change="$refs.status.value = $event.target.value"><option value="draft"{d}>Draft</option><option value="pending"{pe}>Pending Review</option>{pub_opt}{plugin_opts}</select>
<label for="visibility">Visibility</label><select name="visibility" id="visibility" x-model="visibility"><option value="public"{vp}>Public</option><option value="password"{vw}>Password protected</option><option value="private"{vr}>Private</option></select>
<div id="pw-row" x-show="visibility === 'password'" style="display:{pwd}"><label for="post_password">Password</label><input type="text" name="post_password" id="post_password" value="{pw}"></div>
<label for="post_date">Publish date</label><input type="datetime-local" name="post_date" id="post_date" value="{date}"><p class="description" style="color:var(--rp-text-muted);margin:2px 0">Leave empty to publish immediately; a future date schedules it.</p>
{sticky}
<div id="major-publishing-actions"><div>{trash}</div><div style="display:flex;gap:6px">{preview}<button type="submit" name="post_status_submit" value="draft" class="button" @click="$refs.status.value = 'draft'">Save Draft</button><button type="submit" name="post_status_submit" value="{primary_status}" class="button button-primary" @click="{primary_click}">{primary_label}</button></div></div>
</div></div>"#,
        status_label = if custom_status { esc_html(&crate::posts::status_label(app, &p.status)) } else { STATUSES.iter().find(|(st, _)| *st == p.status).map(|(_, l)| *l).unwrap_or("Draft").to_string() },
        d = sel(&p.status, "draft"),
        pe = sel(&p.status, "pending"),
        pub_opt = if can_publish { format!("<option value=\"publish\"{}>Published</option>", if p.status == "publish" || p.status == "private" || p.status == "future" { " selected" } else { "" }) } else { String::new() },
        vp = sel(visibility, "public"),
        vw = sel(visibility, "password"),
        vr = sel(visibility, "private"),
        pwd = if visibility == "password" { "block" } else { "none" },
        pw = esc_attr(&p.password),
        date = esc_attr(&date_value),
        sticky = if pt.name == "post" { format!("<p><label style=\"font-weight:400\"><input type=\"checkbox\" name=\"sticky\" value=\"1\"{}> Stick to the top of the blog</label></p>", if app.is_sticky(id) { " checked" } else { "" }) } else { String::new() },
        trash = if id > 0 && s.can_for("delete_post", id) { format!("<a class=\"submitdelete\" href=\"{}\">Move to Trash</a>", esc_attr(&s.action_url(&format!("post.php?post={id}&action=trash"), &format!("trash-post_{id}")))) } else { String::new() },
        preview = if id > 0 { format!("<a class=\"button\" href=\"{}\" target=\"_blank\">{}</a>", esc_attr(&if p.status == "publish" { app.permalink(&p) } else { crate::headless::preview_url(app, &p).unwrap_or_else(|| app.home_url(&format!("/?p={id}&preview=true"))) }), if p.status == "publish" { "View" } else { "Preview" }) } else { String::new() },
        primary_status = if custom_status { esc_attr(&p.status) } else if can_publish { "publish".to_string() } else { "pending".to_string() },
        plugin_opts = plugin_opts,
        // With a plugin status, Update saves the status chosen in the list; a plugin status
        // chosen in the list is saved by Publish too.
        primary_click = if custom_status {
            "$refs.status.value = document.getElementById('post_status_select').value".to_string()
        } else {
            format!("const v = document.getElementById('post_status_select').value; $refs.status.value = ['draft', 'pending', 'publish'].includes(v) ? '{0}' : v", if can_publish { "publish" } else { "pending" })
        },
    ));
    if id > 0 {
        side.push_str(&format!(
            "<div class=\"postbox\"><h2 class=\"hndle\">Permalink</h2><div class=\"inside\"><label for=\"post_name\">URL slug</label><input type=\"text\" name=\"post_name\" id=\"post_name\" value=\"{}\"><p style=\"word-break:break-all;margin-top:6px\"><a href=\"{}\" target=\"_blank\">{}</a></p></div></div>",
            esc_attr(&p.name),
            esc_attr(&app.permalink(&p)),
            esc_html(&app.permalink(&p))
        ));
    }
    // A taxonomy kept out of the admin (`show_ui` off) gets no box, as in WordPress; saving only
    // touches the taxonomies whose fields came back, so its terms stay as they are.
    let taxes: Vec<crate::app::Taxonomy> = app.registry.read().taxonomies.iter().filter(|t| t.show_ui() && (t.object_types.contains(&pt.name) || pt.taxonomies.contains(&t.name))).cloned().collect();
    for t in &taxes {
        let current: Vec<i64> = app.object_terms(id, &t.name).iter().map(|x| x.term_id).collect();
        if t.hierarchical {
            let current = if id == 0 && t.name == "category" { vec![app.opt_i64("default_category", 1)] } else { current };
            let items: String = app
                .terms_tree(&t.name)
                .iter()
                .map(|(depth, term)| {
                    format!(
                        "<li style=\"margin-left:{}px\"><label><input type=\"checkbox\" name=\"tax_input_{}[]\" value=\"{}\"{}> {}</label></li>",
                        depth * 16,
                        t.name,
                        term.term_id,
                        if current.contains(&term.term_id) { " checked" } else { "" },
                        esc_html(&term.name)
                    )
                })
                .collect();
            side.push_str(&format!(
                "<div class=\"postbox\"><h2 class=\"hndle\">{}</h2><div class=\"inside\"><input type=\"hidden\" name=\"tax_present_{}\" value=\"1\"><ul class=\"categorychecklist\">{}</ul>{}</div></div>",
                esc_html(&t.label),
                t.name,
                if items.is_empty() { "<li>None yet.</li>".into() } else { items },
                if s.can(&app.tax_cap(&t.name, "edit_terms")) { format!("<p><a href=\"{}\">+ Add New {}</a></p>", esc_attr(&s.url(&format!("edit-tags.php?taxonomy={}", t.name))), esc_html(&t.singular)) } else { String::new() }
            ));
        } else {
            let names: Vec<String> = app.object_terms(id, &t.name).iter().map(|x| x.name.clone()).collect();
            let (popular, _) = app.get_terms(&t.name, &TermQuery { orderby: "count".into(), order: "desc".into(), limit: 10, hide_empty: true, ..Default::default() });
            side.push_str(&format!(
                "<div class=\"postbox\"><h2 class=\"hndle\">{}</h2><div class=\"inside\"><label for=\"tax_input_{n}\">Separate with commas</label><input type=\"text\" name=\"tax_input_{n}\" id=\"tax_input_{n}\" value=\"{}\">{}</div></div>",
                esc_html(&t.label),
                esc_attr(&names.join(", ")),
                if popular.is_empty() { String::new() } else { format!("<p style=\"color:var(--rp-text-muted)\">Most used: {}</p>", popular.iter().map(|x| esc_html(&x.name)).collect::<Vec<_>>().join(", ")) },
                n = t.name
            ));
        }
    }
    if pt.supports.iter().any(|x| x == "thumbnail") {
        let current = app.post_meta(id, "_thumbnail_id").parse::<i64>().unwrap_or(0);
        side.push_str(&format!(
            "<div class=\"postbox\"><h2 class=\"hndle\"><label for=\"_thumbnail_id\">Featured image</label></h2><div class=\"inside\">{}</div></div>",
            crate::media::field_html(app, "_thumbnail_id", "_thumbnail_id", current, "image", "featured image")
        ));
    }
    if pt.hierarchical {
        let (all, _) = app.query_posts(&PostQuery {
            post_type: vec![pt.name.clone()],
            status: vec!["publish".into(), "draft".into(), "private".into(), "pending".into()],
            per_page: -1,
            orderby: "title".into(),
            order: "ASC".into(),
            exclude: if id > 0 { vec![id] } else { vec![] },
            ..Default::default()
        });
        let parents: String = all.iter().map(|x| format!("<option value=\"{}\"{}>{}</option>", x.id, if x.id == p.parent { " selected" } else { "" }, esc_html(&x.title))).collect();
        side.push_str(&format!(
            "<div class=\"postbox\"><h2 class=\"hndle\">{} Attributes</h2><div class=\"inside\"><label for=\"parent_id\">Parent</label><select name=\"parent_id\" id=\"parent_id\"><option value=\"0\">(no parent)</option>{parents}</select>{}<label for=\"menu_order\">Order</label><input type=\"number\" name=\"menu_order\" id=\"menu_order\" value=\"{}\" class=\"small-text\"></div></div>",
            esc_html(&pt.singular),
            template_select(app, &pt.name, id),
            p.menu_order
        ));
    } else if crate::themes::offers_templates(app, &pt.name) {
        side.push_str(&format!("<div class=\"postbox\"><h2 class=\"hndle\">Template</h2><div class=\"inside\">{}</div></div>", template_select(app, &pt.name, id)));
    }
    if s.can(if is_page { "edit_others_pages" } else { "edit_others_posts" }) {
        let (users, _) = app.users(None, None, -1, 0);
        let opts: String = users
            .iter()
            .filter(|u| app.user_can(u.id, "edit_posts", None))
            .map(|u| format!("<option value=\"{}\"{}>{}</option>", u.id, if u.id == p.author { " selected" } else { "" }, esc_html(&u.display_name)))
            .collect();
        side.push_str(&format!("<div class=\"postbox\"><h2 class=\"hndle\">Author</h2><div class=\"inside\"><select name=\"post_author\" aria-label=\"Author\">{opts}</select></div></div>"));
    }
    if pt.supports.iter().any(|x| x == "comments") {
        side.push_str(&format!(
            "<div class=\"postbox\"><h2 class=\"hndle\">Discussion</h2><div class=\"inside\"><label style=\"font-weight:400\"><input type=\"checkbox\" name=\"comment_status\" value=\"open\"{}> Allow comments</label><label style=\"font-weight:400\"><input type=\"checkbox\" name=\"ping_status\" value=\"open\"{}> Allow pingbacks &amp; trackbacks</label></div></div>",
            if p.comment_status == "open" { " checked" } else { "" },
            if p.ping_status == "open" { " checked" } else { "" }
        ));
    }
    // Search & sharing: this page's title and description in search results and links, and whether
    // search engines may list it.
    if pt.public && crate::seo::enabled(app) {
        side.push_str(&format!(
            "<div class=\"postbox\"><h2 class=\"hndle\">Search &amp; sharing</h2><div class=\"inside\" x-data=\"{{ d: {} }}\"><input type=\"hidden\" name=\"rp_seo_present\" value=\"1\"><label for=\"rp_seo_title\">Title in search results</label><input type=\"text\" name=\"rp_seo_title\" id=\"rp_seo_title\" value=\"{}\" placeholder=\"The page title\" maxlength=\"120\" style=\"width:100%\"><label for=\"rp_seo_description\">Description</label><textarea name=\"rp_seo_description\" id=\"rp_seo_description\" rows=\"3\" maxlength=\"300\" style=\"width:100%\" x-model=\"d\" placeholder=\"From the excerpt or the first words\"></textarea><p class=\"description\" :style=\"d.length > 160 ? 'color:var(--rp-error)' : ''\"><span x-text=\"d.length\"></span>/160 characters (search engines show about 160)</p><label style=\"font-weight:400\"><input type=\"checkbox\" name=\"rp_seo_noindex\" value=\"1\"{}> Hide from search engines</label></div></div>",
            esc_attr(&serde_json::to_string(&app.post_meta(id, crate::seo::META_DESCRIPTION)).unwrap_or_default()),
            esc_attr(&app.post_meta(id, crate::seo::META_TITLE)),
            if crate::util::truthy(&json!(app.post_meta(id, crate::seo::META_NOINDEX))) { " checked" } else { "" }
        ));
    }
    if id > 0 {
        let revs = app.revisions(id);
        if !revs.is_empty() {
            side.push_str(&format!(
                "<div class=\"postbox\"><h2 class=\"hndle\">Revisions</h2><div class=\"inside\"><p>{} earlier version{} saved.</p></div></div>",
                revs.len(),
                if revs.len() == 1 { "" } else { "s" }
            ));
        }
    }

    // Main column.
    let excerpt_box = if pt.supports.iter().any(|x| x == "excerpt") {
        format!("<div class=\"postbox\" style=\"margin-top:20px\"><h2 class=\"hndle\">Excerpt</h2><div class=\"inside\"><textarea name=\"excerpt\" rows=\"3\" class=\"large-text\" aria-label=\"Excerpt\">{}</textarea><p style=\"color:var(--rp-text-muted)\">Excerpts are optional hand-crafted summaries of your content.</p></div></div>", esc_html(&p.excerpt))
    } else {
        String::new()
    };
    let owned_keys = crate::fields::owned_keys(app, &pt.name);
    let (boxes_normal, boxes_side) = crate::fields::render_boxes(app, &pt.name, id);
    side.push_str(&boxes_side);
    let custom_fields: String = app
        .db
        .get_all_meta(crate::db::MetaType::Post, id)
        .into_iter()
        .filter(|(k, _)| !k.starts_with('_') && !owned_keys.iter().any(|o| o == k))
        .chain(std::iter::once((String::new(), String::new())))
        .map(|(k, v)| format!("<tr><td><input type=\"text\" name=\"meta_key[]\" value=\"{}\" placeholder=\"Name\" style=\"width:100%\"></td><td><textarea name=\"meta_value[]\" rows=\"1\" style=\"width:100%\" placeholder=\"Value\">{}</textarea></td></tr>", esc_attr(&k), esc_html(&v)))
        .collect();
    // The theme's page around the content: this post's, or before a new one is saved, the
    // newest published one of its type that this user may edit (else the plain canvas).
    let shell_for = if id > 0 {
        Some(id)
    } else {
        app.query_posts(&PostQuery { post_type: vec![pt.name.clone()], status: vec!["publish".into()], per_page: 5, ..Default::default() })
            .0
            .into_iter()
            .map(|x| x.id)
            .find(|x| s.can_for("edit_post", *x))
    };
    // The block editor's settings: plugin blocks, theme colours, icons.
    let plugin_types = crate::blocks::types_for(app, &pt.name);
    let editor_cfg = json!({
        "types": plugin_types.iter().map(|b| json!({
            "name": b.name, "title": b.title, "description": b.description, "category": b.category,
            "icon": super::svg(if b.icon.is_empty() { "plugins" } else { &b.icon }, 20),
            "fields": b.fields, "preview": b.preview.unwrap_or(true), "keywords": b.keywords, "aligns": b.aligns(),
        })).collect::<Vec<_>>(),
        "previewNonce": s.nonce("block-preview"),
        "ajaxUrl": s.url("admin-ajax.php"),
        "postId": id,
        "postType": pt.name,
        "themeCss": crate::themes::asset_url(app, "style.css"),
        "homeUrl": app.home_url("/"),
        "shellUrl": shell_for.map(|n| format!("{}?post={n}", s.url("editor-shell"))).unwrap_or_default(),
        "coreCss": format!("{}?ver={}", s.url("css/core-blocks.css"), super::asset_ver()),
        "tokens": crate::themes::design_tokens(app),
        // The theme's content and wide widths (theme.json settings.layout), for the plain canvas.
        "layout": crate::themes::active(app).and_then(|t| std::fs::read(t.dir.join("theme.json")).ok()).and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok()).map(|j| {
            let ok = |v: &serde_json::Value| v.as_str().filter(|s| s.len() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || ".%() +-,".contains(c))).map(String::from);
            json!({"content": ok(&j["settings"]["layout"]["contentSize"]), "wide": ok(&j["settings"]["layout"]["wideSize"])})
        }),
        "images": images,
        "icons": block_icons(),
        // The theme's ready-made sections (patterns/*.html) for the insert menu.
        "sections": crate::patterns::for_editor(app).into_iter().map(|p| json!({
            "name": p.name, "title": p.title, "keywords": p.keywords, "category": p.category, "description": p.description, "markup": p.markup,
        })).collect::<Vec<_>>(),
    });
    // Scripts and styles for the editor only (enqueue_block_editor_assets, assets "where": ["editor"]).
    crate::assets::collect(app, "editor", &[json!(pt.name)]);
    let body = format!(
        r#"<div class="wrap"><h1>{heading}</h1>{new_link}<hr class="wp-header-end">{msg}
<form name="post" id="post" method="post" action="{action}" x-data="blockEditor" x-init="visibility = '{visibility}'" @submit="beforeSubmit()">{nonce}
<input type="hidden" name="action" value="editpost"><input type="hidden" name="post" value="{id}"><input type="hidden" name="post_type" value="{pt}"><input type="hidden" name="rp_opened" value="{opened}">
<input type="hidden" name="post_status" id="post_status_hidden" x-ref="status" value="{status}">
<div id="poststuff"><div class="main">
<div id="titlediv"><label class="screen-reader-text" for="title">Add title</label><input type="text" name="post_title" id="title" value="{title}" placeholder="Add title" autocomplete="off"></div>
<textarea name="content" id="content" hidden>{content}</textarea>
<noscript><p class="notice notice-warning" style="padding:8px 12px">The block editor needs JavaScript. You can still edit the raw content below.</p><textarea name="content" rows="18" class="large-text">{content}</textarea></noscript>
<div id="rp-be" class="rp-be" x-ignore></div>
{excerpt_box}
{boxes_normal}
<div class="postbox"><h2 class="hndle">Custom Fields</h2><div class="inside"><table style="width:100%">{custom_fields}</table></div></div>
</div><div class="side">{side}</div></div></form></div>
<script type="application/json" id="rp-be-config">{editor_cfg}</script><script>window.rpBlocks=window.rpBlocks||{{edits:{{}},registerEdit:function(n,f){{this.edits[n]=f;}}}};</script><script defer src="{editor_js}"></script>"#,
        heading = if id == 0 { format!("Add New {}", esc_html(&pt.singular)) } else { format!("Edit {}", esc_html(&pt.singular)) },
        new_link = if id > 0 {
            format!(
                " <a href=\"{}\" class=\"page-title-action\">Add New {}</a>",
                esc_attr(&s.url(&format!("post-new.php{}", if pt.name == "post" { String::new() } else { format!("?post_type={}", pt.name) }))),
                esc_html(&pt.singular)
            )
        } else {
            String::new()
        },
        msg = format!("{}{warning}", notice("success", &message)),
        opened = esc_attr(&opened_token(&p)),
        action = esc_attr(&s.url("post.php")),
        nonce = s.nonce_field(&format!("update-post_{id}")),
        pt = esc_attr(&pt.name),
        status = esc_attr(if p.status.is_empty() { "draft" } else { &p.status }),
        title = esc_attr(&p.title),
        content = esc_html(&p.content),
        editor_cfg = serde_json::to_string(&editor_cfg).unwrap_or_default().replace('<', "\\u003c"),
        editor_js = esc_attr(&format!("{}?ver={}", s.url("js/block-editor.js"), super::asset_ver())),
        visibility = visibility,
    );
    let active = format!("edit.php{}", if pt.name == "post" { String::new() } else { format!("?post_type={}", pt.name) });
    page(s, &if id == 0 { format!("Add New {}", pt.singular) } else { format!("Edit {}", pt.singular) }, &active, &body)
}

fn sel(a: &str, b: &str) -> &'static str {
    if a == b {
        " selected"
    } else {
        ""
    }
}

/// Block icons for the editor (Lucide).
fn block_icons() -> serde_json::Value {
    const NAMES: &[&str] = &[
        "align-center",
        "palette",
        "align-left",
        "align-right",
        "archive",
        "arrow-up-left",
        "between-horizontal-end",
        "between-vertical-end",
        "bold",
        "box",
        "brackets",
        "captions",
        "chevron-down",
        "chevron-up",
        "chevrons-down-up",
        "code",
        "code-xml",
        "columns-2",
        "columns-3",
        "ellipsis-vertical",
        "file-code",
        "folder",
        "grip-vertical",
        "heading",
        "image",
        "image-play",
        "image-up",
        "indent-decrease",
        "indent-increase",
        "italic",
        "keyboard",
        "layout-template",
        "link",
        "list",
        "list-ordered",
        "list-tree",
        "maximize-2",
        "menu",
        "message-square",
        "minus",
        "monitor",
        "smartphone",
        "tablet",
        "mouse-pointer-click",
        "move-vertical",
        "newspaper",
        "pilcrow",
        "plus",
        "quote",
        "redo-2",
        "rows-2",
        "rows-3",
        "scissors",
        "search",
        "square",
        "square-dashed",
        "strikethrough",
        "table",
        "tags",
        "text",
        "text-quote",
        "type",
        "undo-2",
        "video",
    ];
    serde_json::Value::Object(NAMES.iter().filter_map(|n| Some((n.to_string(), serde_json::Value::String(crate::graphics::icon_svg(n, 20, 1.75, "")?)))).collect())
}

/// The Template choice: theme, plugin and core templates for this type (`_wp_page_template`).
fn template_select(app: &crate::app::App, post_type: &str, id: i64) -> String {
    let current = if id > 0 { app.post_meta(id, "_wp_page_template") } else { String::new() };
    let opts: String = crate::themes::page_templates(app, post_type).iter().map(|(v, l)| format!("<option value=\"{}\"{}>{}</option>", esc_attr(v), sel(v, &current), esc_html(l))).collect();
    format!("<label for=\"page_template\">Template</label><select name=\"page_template\" id=\"page_template\"><option value=\"default\">Default template</option>{opts}</select>")
}

#[cfg(test)]
mod shell_tests {
    use crate::http::Req;
    use crate::posts::PostInput;
    use std::collections::HashMap;

    fn get(app: &crate::app::App, uid: i64, path: &str) -> crate::http::Resp {
        let mut h = HashMap::new();
        h.insert("host".to_string(), "localhost".to_string());
        crate::app::set_current_user(uid);
        let r = crate::admin::handle(app, &Req::new("GET", path, h, Vec::new(), "192.0.2.62"));
        crate::app::set_current_user(0);
        r
    }

    /// A theme that picks its layout from the content (`"zz-flag" in post.content`) gets the
    /// real content in the editor's canvas too, so the canvas has the site's wrappers; the
    /// content itself is swapped for the mark.
    #[test]
    fn editor_shell_follows_layouts_chosen_from_the_content() {
        let app = crate::testsite::site("editor-shell-layout");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        let theme = app.cfg.themes_dir().join("zzlayout");
        std::fs::create_dir_all(theme.join("templates")).unwrap();
        std::fs::write(theme.join("style.css"), "/*\nTheme Name: ZZ Layout\n*/").unwrap();
        std::fs::write(
            theme.join("templates/singular.html"),
            r#"<!DOCTYPE html><html><head><title>t</title></head><body>{% if "zz-flag" in post.content %}<main class="zz-wide">{{ post.content|safe }}</main>{% else %}<main class="zz-narrow">{{ post.content|safe }}</main>{% endif %}</body></html>"#,
        )
        .unwrap();
        crate::themes::forget_list();
        app.update_option("stylesheet", "zzlayout");
        app.update_option("template", "zzlayout");
        let id = app
            .save_post(PostInput {
                title: Some("Funnel".into()),
                status: Some("publish".into()),
                post_type: Some("page".into()),
                content: Some("<div class=\"zz-flag\"><p>Hello there, this is the body</p></div>".into()),
                author: Some(admin),
                ..Default::default()
            })
            .unwrap();
        let r = get(&app, admin, &format!("/rp-admin/editor-shell?post={id}"));
        let body = String::from_utf8_lossy(&r.body).to_string();
        assert_eq!(r.status, 200, "{body}");
        assert!(body.contains(&format!("<main class=\"zz-wide\">{}</main>", crate::frontend::EDITOR_MARK)), "{body}");
        assert!(!body.contains("Hello there"), "{body}");
    }

    /// The block editor's canvas comes from the theme's real page: the content spot is marked
    /// for the edited post only (a draft too), its text never sent; only people who may edit
    /// the post get it, never cached, sandboxed if opened directly.
    #[test]
    fn editor_shell_is_the_theme_page_for_editors_only() {
        let app = crate::testsite::site("editor-shell");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        let author = crate::testsite::user(&app, "au", "author");
        let id = app
            .save_post(PostInput { title: Some("Draft title".into()), status: Some("draft".into()), content: Some("<p>SECRET_BODY</p>".into()), author: Some(admin), ..Default::default() })
            .unwrap();
        // Plugins see the editor's render as a preview, not a visit (analytics skip it).
        app.hooks.add_native("wp_footer", 10, "zz_seen", |app, _| {
            let p = crate::frontend::current_query()["is"]["preview"].as_bool().unwrap_or(false);
            app.update_option("zz_seen", if p { "preview" } else { "visit" });
            serde_json::Value::Null
        });
        let r = get(&app, admin, &format!("/rp-admin/editor-shell?post={id}"));
        let body = String::from_utf8_lossy(&r.body).to_string();
        assert_eq!(r.status, 200, "{body}");
        assert_eq!(app.opt("zz_seen"), "preview");
        crate::frontend::render_path(&app, "/").unwrap();
        assert_eq!(app.opt("zz_seen"), "visit");
        assert_eq!(body.matches(crate::frontend::EDITOR_MARK).count(), 1, "{body}");
        assert!(!body.contains("<p>SECRET_BODY</p>") && body.contains("<link") && !body.contains("admin-bar"), "{body}");
        let h = |k: &str| r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone()).unwrap_or_default();
        assert_eq!((h("Content-Security-Policy"), h("Cache-Control")), ("sandbox".to_string(), "no-store".to_string()));
        // Someone who can't edit it: nothing.
        assert_eq!(get(&app, author, &format!("/rp-admin/editor-shell?post={id}")).status, 404);
        assert_eq!(get(&app, admin, "/rp-admin/editor-shell?post=999999").status, 404);
        // The marker is gone afterwards: the real page shows the content again.
        crate::app::set_current_user(admin);
        let (_, page) = crate::frontend::render_path(&app, &format!("/?p={id}")).unwrap();
        crate::app::set_current_user(0);
        assert!(page.contains("SECRET_BODY") && !page.contains(crate::frontend::EDITOR_MARK));
        // A password-protected post: its editor gets the spot; visitors still get the form.
        let locked = app
            .save_post(PostInput {
                title: Some("Locked".into()),
                status: Some("publish".into()),
                content: Some("<p>LOCKED_BODY</p>".into()),
                password: Some("pw".into()),
                author: Some(admin),
                ..Default::default()
            })
            .unwrap();
        let r = get(&app, admin, &format!("/rp-admin/editor-shell?post={locked}"));
        let body = String::from_utf8_lossy(&r.body).to_string();
        assert!(r.status == 200 && body.contains(crate::frontend::EDITOR_MARK) && !body.contains("LOCKED_BODY"), "{body}");
        let (_, page) = crate::frontend::render_path(&app, &format!("/?p={locked}")).unwrap();
        assert!(!page.contains("LOCKED_BODY") && !page.contains(crate::frontend::EDITOR_MARK) && page.contains("post_password"), "{page}");
    }
}

#[cfg(test)]
mod lock_tests {
    use crate::http::Req;
    use crate::posts::PostInput;
    use std::collections::HashMap;

    fn get(app: &crate::app::App, uid: i64, path: &str) -> String {
        let mut h = HashMap::new();
        h.insert("host".to_string(), "localhost".to_string());
        crate::app::set_current_user(uid);
        let r = crate::admin::handle(app, &Req::new("GET", path, h, Vec::new(), "192.0.2.63"));
        crate::app::set_current_user(0);
        String::from_utf8_lossy(&r.body).to_string()
    }

    /// Two editors on one post: the second is told who is editing; a save over someone else's
    /// newer save goes through, keeps theirs as a revision and says so; a stale lock is free.
    #[test]
    fn editors_see_each_other_and_conflicting_saves_are_reported() {
        let app = crate::testsite::site("edit-lock");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        let ed = crate::testsite::user(&app, "eddie", "editor");
        let id = app.save_post(PostInput { title: Some("Shared".into()), status: Some("publish".into()), content: Some("v1".into()), author: Some(admin), ..Default::default() }).unwrap();
        let edit = format!("/rp-admin/post.php?post={id}&action=edit");
        assert!(!get(&app, admin, &edit).contains("is editing this"));
        let second = get(&app, ed, &edit);
        assert!(second.contains("is editing this") && second.contains("admin"), "the second editor is warned");
        assert_eq!(super::lock_holder(&app, id, admin), None, "the first keeps the lock");
        // A stale lock is nobody's.
        app.set_post_meta(id, "_edit_lock", &format!("{}:{admin}", chrono::Utc::now().timestamp() - super::LOCK_SECS - 5));
        assert_eq!(super::touch_lock(&app, id, ed), None);
        assert_eq!(super::lock_holder(&app, id, admin).as_deref(), Some("eddie"));
        // The conflict: opened at one version, someone saved since; this save goes through, theirs
        // is kept as a revision, and the editor says who.
        let opened = super::opened_token(&app.get_post(id).unwrap());
        app.db.execute("UPDATE {posts} SET post_modified_gmt='2001-01-01 00:00:00', post_content='theirs' WHERE ID=?1", &crate::db::params![id]).unwrap();
        app.set_post_meta(id, "_edit_last", &ed.to_string());
        app.set_post_meta(id, "_rp_saved_at", &super::opened_token(&app.get_post(id).unwrap()));
        let save = |opened: &str, content: &str| {
            let nonce = app.create_nonce(&format!("update-post_{id}"), admin, "");
            let mut h = HashMap::new();
            h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
            h.insert("host".to_string(), "localhost".to_string());
            let body = format!("action=editpost&post={id}&post_type=post&post_status=publish&post_title=Shared&content={content}&rp_opened={}&_wpnonce={nonce}", crate::util::url_encode(opened));
            crate::app::set_current_user(admin);
            let r = crate::admin::handle(&app, &Req::new("POST", "/rp-admin/post.php", h, body.into_bytes(), "192.0.2.63"));
            crate::app::set_current_user(0);
            r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| v.clone()).unwrap_or_default()
        };
        let to = save(&opened, "mine");
        assert!(to.contains("conflict=1") && !to.contains(&format!("conflict={ed}")), "{to}");
        assert_eq!(app.get_post(id).unwrap().content, "mine");
        assert!(app.revisions(id).iter().any(|r| r.content == "theirs"), "their version is kept");
        let path = to.split_once("/rp-admin").map(|(_, p)| format!("/rp-admin{p}")).unwrap_or(to.clone());
        let shown = get(&app, admin, &path);
        assert!(shown.contains("saved this post after you opened it") && shown.contains("eddie"), "{shown}");
        // Shown once; a made-up address names nobody (no user's name from an id in the URL).
        let again = get(&app, admin, &path);
        assert!(!again.contains("saved this post after you opened it"));
        let sub = crate::testsite::user(&app, "secretsub", "subscriber");
        assert!(!get(&app, admin, &format!("{edit}&conflict={sub}")).contains("secretsub"));
        // Changed in the same second it was opened (same modified time): still noticed, and not
        // named (not saved in the editor).
        let opened = super::opened_token(&app.get_post(id).unwrap());
        app.db.execute("UPDATE {posts} SET post_content='same second' WHERE ID=?1", &crate::db::params![id]).unwrap();
        let to = save(&opened, "mine2");
        assert!(to.contains("conflict=1"), "{to}");
        let path = to.split_once("/rp-admin").map(|(_, p)| format!("/rp-admin{p}")).unwrap_or(to.clone());
        assert!(get(&app, admin, &path).contains("was changed after you opened it"));
        // Unchanged since opened: no notice; a form from before the fingerprint (time only) still works.
        let p = app.get_post(id).unwrap();
        assert!(!save(&super::opened_token(&p), "mine3").contains("conflict"));
        let p = app.get_post(id).unwrap();
        assert!(!save(&p.modified_gmt, "mine4").contains("conflict"));
        // Two editors opening a post at the very same moment: exactly one gets the lock.
        for round in 0..6 {
            let post = app.save_post(PostInput { title: Some(format!("Race {round}")), status: Some("draft".into()), author: Some(admin), ..Default::default() }).unwrap();
            let got: Vec<Option<String>> = std::thread::scope(|sc| {
                let hs: Vec<_> = [admin, ed]
                    .into_iter()
                    .map(|u| {
                        let app = &app;
                        sc.spawn(move || super::touch_lock(app, post, u))
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            assert_eq!(got.iter().filter(|g| g.is_none()).count(), 1, "round {round}: {got:?}");
            let rows = app.db.query_i64("SELECT COUNT(*) FROM {postmeta} WHERE post_id=?1 AND meta_key='_edit_lock'", &crate::db::params![post]);
            assert_eq!(rows, 1);
        }
        // A lock refresh is bookkeeping: no cache flush, CDN purge or static publish.
        let before = crate::pagecache::SIGNALLED.with(|n| n.get());
        super::touch_lock(&app, id, admin);
        assert_eq!(crate::pagecache::SIGNALLED.with(|n| n.get()), before, "a lock refresh isn't a content change");
        // A lock dated in the future is nobody's; look-alike keys in Custom Fields can't reach it.
        app.set_post_meta(id, "_edit_lock", &format!("9999999999:{ed}"));
        assert_eq!(super::lock_holder(&app, id, admin), None);
        assert!(crate::fields::reserved_key("\u{ff3f}edit_lock") && crate::fields::reserved_key("_edit_lock "));
    }
}
