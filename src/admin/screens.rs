//! Media, comments, terms, users, appearance, plugins, settings, tools and plugin pages.

use super::{die_forbidden, expired, notice, page, pagination, Screen};
use crate::comments::CommentQuery;
use crate::http::Resp;
use crate::posts::{Post, PostInput, PostQuery};
use crate::util::{self, esc_attr, esc_html};
use serde_json::json;

// ------------------------------------------------------------------ media

pub fn media_library(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("upload_files") {
        return die_forbidden(app);
    }
    let paged = s.req.get.i64("paged").max(1);
    let filter = s.req.get.str("attachment-filter");
    let search = s.req.get.str("s");
    let (items, total) = app.query_posts(&PostQuery {
        post_type: vec!["attachment".into()],
        status: vec!["inherit".into(), "private".into()],
        per_page: 40,
        page: paged,
        mime_prefix: if filter.is_empty() { None } else { Some(filter.clone()) },
        search: if search.is_empty() { None } else { Some(search.clone()) },
        ..Default::default()
    });
    let grid: String = items
        .iter()
        .map(|a| {
            let url = crate::media::attachment_url(app, a);
            let inner = if a.mime_type.starts_with("image/") {
                format!("<img src=\"{}\" alt=\"{}\" loading=\"lazy\">", esc_attr(&url), esc_attr(&app.post_meta(a.id, "_wp_attachment_image_alt")))
            } else {
                format!("<span class=\"file\">{}<br>{}</span>", super::svg("file", 40), esc_html(&a.title))
            };
            format!("<a class=\"media-item\" href=\"{}\" title=\"{}\">{inner}</a>", esc_attr(&s.url(&format!("post.php?post={}&action=edit", a.id))), esc_attr(&a.title))
        })
        .collect();
    let opt = |v: &str, l: &str| format!("<option value=\"{v}\"{}>{l}</option>", if filter == v { " selected" } else { "" });
    let body = format!(
        "<div class=\"wrap\"><h1>Media Library</h1> <a href=\"{}\" class=\"page-title-action\">Add New Media File</a><hr class=\"wp-header-end\">{}<div class=\"tablenav\"><form method=\"get\" class=\"actions\"><select name=\"attachment-filter\" aria-label=\"Filter by type\">{}{}{}{}{}</select><input type=\"search\" name=\"s\" value=\"{}\" placeholder=\"Search media…\"><button class=\"button\">Filter</button></form>{}</div><div class=\"media-grid\">{}</div></div>",
        esc_attr(&s.url("media-new.php")),
        if s.req.get.has("deleted") { notice("success", "Media file permanently removed.") } else { String::new() },
        opt("", "All media items"),
        opt("image/", "Images"),
        opt("audio/", "Audio"),
        opt("video/", "Video"),
        opt("application/", "Documents"),
        esc_attr(&search),
        pagination(s, total, 40, paged),
        if grid.is_empty() { "<p>No media files found.</p>".into() } else { grid }
    );
    page(s, "Media Library", "upload.php", &body)
}

pub fn media_new(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("upload_files") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("media-form") {
            return expired(app);
        }
        let mut done = Vec::new();
        for f in &s.req.files {
            match crate::media::upload(app, &f.filename, &f.data, None, 0) {
                Ok(id) => done.push(format!("<a href=\"{}\">{}</a>", esc_attr(&s.url(&format!("post.php?post={id}&action=edit"))), esc_html(&f.filename))),
                Err(e) => msg.push_str(&notice("error", &format!("“{}” has failed to upload. {}", esc_html(&f.filename), esc_html(&e)))),
            }
        }
        if !done.is_empty() {
            msg.push_str(&notice("success", &format!("Uploaded: {}", done.join(", "))));
        }
    }
    let body = format!(
        r#"<div class="wrap"><h1>Upload New Media</h1> <a href="{library}" class="page-title-action">Media Library</a><hr class="wp-header-end">{msg}
<div x-data="mediaUploader('{ajax_nonce}')" x-cloak>
<div class="upload-ui dropzone" :class="dragging && 'is-dragging'" @dragover.prevent="dragging = true" @dragleave.prevent="dragging = false" @drop.prevent="drop($event)">
<h2 style="font-weight:400;margin-top:0">Drop files to upload</h2><p>or</p>
<label class="button button-primary">Select Files<input type="file" multiple class="screen-reader-text" @change="pick($event)"></label>
<p style="color:var(--rp-text-muted)">Maximum upload file size: 64 MB.</p></div>
<ul class="upload-list" x-show="items.length">
<template x-for="(it, n) in items" :key="n"><li class="upload-item" :class="'is-' + it.state">
<div class="upload-thumb"><template x-if="it.result && it.result.is_image"><img :src="it.result.url" alt=""></template></div>
<div class="upload-info"><div class="upload-name"><span x-text="it.name"></span> <span class="upload-size" x-text="size(it.size)"></span></div>
<div class="progress" x-show="it.state === 'uploading'"><div class="progress-bar" :style="'width:' + it.progress + '%'"></div></div>
<div class="upload-state" x-show="it.state === 'uploading'" x-text="it.progress + '%'"></div>
<div class="upload-state" x-show="it.state === 'done'">Uploaded. <a :href="it.result && it.result.edit_link">Edit</a> · <a :href="it.result && it.result.url" target="_blank">View file</a></div>
<div class="ajax-error" x-show="it.state === 'error'" x-text="it.error"></div></div></li></template></ul>
</div>
<noscript><form method="post" enctype="multipart/form-data">{nonce}<div class="upload-ui"><h2 style="font-weight:400">Select files to upload</h2><p><input type="file" name="async-upload" multiple required></p><p><button class="button button-primary">Upload</button></p></div></form></noscript></div>"#,
        library = esc_attr(&s.url("upload.php")),
        ajax_nonce = s.nonce("media-form"),
        nonce = s.nonce_field("media-form"),
    );
    page(s, "Upload New Media", "upload.php", &body)
}

pub fn media_edit(s: &Screen, a: &Post) -> Resp {
    let app = s.app;
    if !s.can_for("edit_post", a.id) {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check(&format!("update-post_{}", a.id)) {
            return expired(app);
        }
        let f = &s.req.post;
        let _ = app.save_post(PostInput { id: a.id, title: Some(f.str("post_title")), excerpt: Some(f.str("excerpt")), content: Some(f.str("content")), ..Default::default() });
        app.set_post_meta(a.id, "_wp_attachment_image_alt", &f.str("alt"));
        msg = notice("success", "Media file updated.");
    }
    let a = app.get_post(a.id).unwrap_or_else(|| a.clone());
    let url = crate::media::attachment_url(app, &a);
    let meta = crate::media::metadata(app, a.id);
    let preview = if a.mime_type.starts_with("image/") {
        format!("<img src=\"{}\" alt=\"\" style=\"max-width:100%;border:1px solid var(--rp-border)\">", esc_attr(&url))
    } else {
        format!("<p><a href=\"{}\">{}</a></p>", esc_attr(&url), esc_html(&url))
    };
    let body = format!(
        r#"<div class="wrap"><h1>Edit Media</h1><hr class="wp-header-end">{msg}<form method="post">{nonce}<input type="hidden" name="action" value="edit"><input type="hidden" name="post" value="{id}">
<div id="poststuff"><div class="main"><div id="titlediv"><input type="text" name="post_title" id="title" value="{title}" aria-label="Title"></div>{preview}
<div class="form-field" style="margin-top:16px"><label for="alt">Alternative Text</label><input type="text" name="alt" id="alt" value="{alt}"><p>Describe the purpose of the image. Leave empty if the image is purely decorative.</p></div>
<div class="form-field"><label for="excerpt">Caption</label><textarea name="excerpt" id="excerpt" rows="2">{caption}</textarea></div>
<div class="form-field"><label for="content">Description</label><textarea name="content" id="content" rows="4">{desc}</textarea></div></div>
<div class="side"><div class="postbox"><h2 class="hndle">Save</h2><div class="inside"><p>Uploaded on: <b>{date}</b></p><p>File URL: <input type="text" readonly value="{url}" onclick="this.select()" style="width:100%"></p><p>File type: <b>{mime}</b></p>{dims}<div id="major-publishing-actions"><a class="submitdelete" href="{del}" onclick="return confirm('You are about to permanently remove this item from your site.')">Remove permanently</a><button class="button button-primary">Update</button></div></div></div></div></div></form></div>"#,
        nonce = s.nonce_field(&format!("update-post_{}", a.id)),
        id = a.id,
        title = esc_attr(&a.title),
        alt = esc_attr(&app.post_meta(a.id, "_wp_attachment_image_alt")),
        caption = esc_html(&a.excerpt),
        desc = esc_html(&a.content),
        date = esc_html(&a.date),
        url = esc_attr(&url),
        mime = esc_html(&a.mime_type),
        dims = match (meta.get("width"), meta.get("height")) {
            (Some(w), Some(h)) => format!("<p>Dimensions: <b>{w} by {h} pixels</b></p>"),
            _ => String::new(),
        },
        del = esc_attr(&s.action_url(&format!("post.php?post={}&action=delete", a.id), &format!("delete-post_{}", a.id))),
    );
    page(s, "Edit Media", "upload.php", &body)
}

// ------------------------------------------------------------------ comments

pub fn comments(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("moderate_comments") {
        return die_forbidden(app);
    }
    let status = s.req.get.str("comment_status");
    let st = match status.as_str() {
        "moderated" => "hold",
        "approved" => "approve",
        "spam" => "spam",
        "trash" => "trash",
        _ => "all",
    };
    let mut msg = String::new();
    if s.req.is_post() && !s.req.param("bulk_action").is_empty() {
        if !s.check("bulk-comments") {
            return expired(app);
        }
        let action = s.req.param("bulk_action");
        let ids = s.req.post.all_i64("selected_comments");
        for id in &ids {
            // Moderators change only comments on posts they may edit, as WordPress does.
            if !s.can_for("edit_comment", *id) {
                continue;
            }
            match action.as_str() {
                "remove" => {
                    app.delete_comment(*id, true);
                }
                "untrash" => {
                    app.untrash_comment(*id);
                }
                other => {
                    app.set_comment_status(*id, other);
                }
            }
        }
        msg = notice("success", &format!("{} comment{} updated.", ids.len(), if ids.len() == 1 { "" } else { "s" }));
    }
    let paged = s.req.get.i64("paged").max(1);
    let search = s.req.get.str("s");
    let (list, total) = app.query_comments(&CommentQuery {
        status: st.into(),
        search: if search.is_empty() { None } else { Some(search.clone()) },
        post_id: if s.req.get.has("p") { Some(s.req.get.i64("p")) } else { None },
        limit: 20,
        offset: (paged - 1) * 20,
        ..Default::default()
    });
    let counts = app.comment_counts();
    let n = |k: &str| counts.iter().find(|(x, _)| x == k).map(|(_, c)| *c).unwrap_or(0);
    let view = |key: &str, label: &str, count: i64| {
        format!(
            "<li>{}<a href=\"{}\"{}>{label} <span class=\"count\">({count})</span></a></li>",
            if key.is_empty() { "" } else { " | " },
            esc_attr(&s.url(&if key.is_empty() { "edit-comments.php".to_string() } else { format!("edit-comments.php?comment_status={key}") })),
            if status == key { " class=\"current\"" } else { "" }
        )
    };
    let views =
        [view("", "All", n("0") + n("1")), view("moderated", "Pending", n("0")), view("approved", "Approved", n("1")), view("spam", "Spam", n("spam")), view("trash", "Trash", n("trash"))].join("");
    let mod_nonce = s.nonce("moderate-comments");
    let mut rows = String::new();
    for c in &list {
        // Comments on posts this user can't edit (someone else's private post) stay hidden.
        if !s.can_for("edit_comment", c.id) {
            continue;
        }
        let p = app.get_post(c.post_id);
        // Plain links still work without JavaScript; Alpine turns them into in-place actions.
        let link = |action: &str, label: &str, class: &str, show: &str| {
            format!(
                "<span class=\"{class}\" x-show=\"{show}\"><a href=\"{}\" @click.prevent=\"set('{action}')\">{label}</a></span>",
                esc_attr(&s.action_url(&format!("comment.php?action={action}&c={}", c.id), &format!("{action}-comment_{}", c.id)))
            )
        };
        let acts = [
            link("approve", "Approve", "approve", "status === '0'"),
            link("unapprove", "Unapprove", "unapprove", "status === '1'"),
            format!("<span class=\"edit\" x-show=\"status === '0' || status === '1'\"><a href=\"{}\">Edit</a></span>", esc_attr(&s.url(&format!("comment.php?action=editcomment&c={}", c.id)))),
            link("spam", "Spam", "spam", "status === '0' || status === '1'"),
            link("trash", "Trash", "trash", "status === '0' || status === '1'"),
            link("untrash", "Restore", "untrash", "status === 'trash' || status === 'spam'"),
            link("remove", "Remove Permanently", "delete", "status === 'trash' || status === 'spam'"),
        ]
        .join(" ");
        rows.push_str(&format!(
            "<tr x-data=\"commentRow({id}, '{status}', '{nonce}')\" x-show=\"!gone\" x-transition.opacity :class=\"status === '0' && 'unapproved'\" :aria-busy=\"busy\"><th class=\"check-column\"><input type=\"checkbox\" name=\"selected_comments[]\" value=\"{id}\" aria-label=\"Select comment\"></th><td class=\"column-author\"><b>{author}</b><br><a href=\"mailto:{email_attr}\">{email}</a><br><span style=\"color:var(--rp-text-muted)\">{ip}</span></td><td class=\"column-primary\"><div>{text}</div><div class=\"row-actions\">{acts}</div><div class=\"ajax-error\" x-show=\"error\" x-text=\"error\" x-cloak></div></td><td class=\"column-response\">{resp}</td><td class=\"column-date\">{date}</td></tr>",
            id = c.id,
            status = esc_attr(&c.approved),
            nonce = mod_nonce,
            author = esc_html(&c.author),
            email_attr = esc_attr(&c.author_email),
            email = esc_html(&c.author_email),
            ip = esc_html(&c.author_ip),
            text = app.comment_text(c),
            resp = p.map(|p| format!("<a href=\"{}\">{}</a><br><a href=\"{}\">View Post</a>", esc_attr(&s.url(&format!("post.php?post={}&action=edit", p.id))), esc_html(&p.title), esc_attr(&app.permalink(&p)))).unwrap_or_default(),
            date = util::parse_mysql(&c.date).map(|d| util::php_date("Y/m/d \\a\\t g:i a", &d)).unwrap_or_default(),
        ));
    }
    if rows.is_empty() {
        rows = "<tr><td colspan=\"5\">No comments found.</td></tr>".into();
    }
    let bulk = if st == "trash" || st == "spam" {
        "<option value=\"untrash\">Restore</option><option value=\"remove\">Remove permanently</option>"
    } else {
        "<option value=\"hold\">Unapprove</option><option value=\"approve\">Approve</option><option value=\"spam\">Mark as spam</option><option value=\"trash\">Move to Trash</option>"
    };
    let body = format!(
        r#"<div class="wrap"><h1>Comments</h1><hr class="wp-header-end">{msg}<ul class="subsubsub">{views}</ul><form method="get" class="search-box"><input type="search" name="s" value="{search}" aria-label="Search comments"><button class="button">Search Comments</button></form>
<form method="post">{nonce}<div class="tablenav"><div class="actions"><select name="bulk_action" aria-label="Bulk actions"><option value="">Bulk actions</option>{bulk}</select><button class="button">Apply</button></div>{pager}</div>
<table class="wp-list-table"><thead><tr><td class="check-column"></td><th class="column-author">Author</th><th class="column-primary">Comment</th><th class="column-response">In response to</th><th class="column-date">Submitted on</th></tr></thead><tbody>{rows}</tbody></table></form></div>"#,
        search = esc_attr(&search),
        nonce = s.nonce_field("bulk-comments"),
        pager = pagination(s, total, 20, paged),
    );
    page(s, "Comments", "edit-comments.php", &body)
}

pub fn comment_action(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("moderate_comments") {
        return die_forbidden(app);
    }
    let id = s.req.param("c").parse::<i64>().unwrap_or(0);
    let action = s.req.param("action");
    let Some(c) = app.get_comment(id) else { return crate::login::die(app, "Invalid comment ID.", "<p>Invalid comment ID.</p>", 404) };
    if !s.can_for("edit_comment", id) {
        return die_forbidden(app);
    }
    if action == "editcomment" {
        let body = format!(
            r#"<div class="wrap"><h1>Edit Comment</h1><hr class="wp-header-end"><form method="post" action="{}">{}<input type="hidden" name="action" value="editedcomment"><input type="hidden" name="c" value="{}">
<div class="form-field"><label for="newcomment_author">Name</label><input type="text" name="newcomment_author" id="newcomment_author" value="{}"></div>
<div class="form-field"><label for="newcomment_author_email">Email</label><input type="email" name="newcomment_author_email" id="newcomment_author_email" value="{}"></div>
<div class="form-field"><label for="newcomment_author_url">URL</label><input type="url" name="newcomment_author_url" id="newcomment_author_url" value="{}"></div>
<div class="form-field"><label for="content">Comment</label><textarea name="content" id="content" rows="8">{}</textarea></div>
<div class="form-field"><label for="comment_status">Status</label><select name="comment_status" id="comment_status"><option value="1"{}>Approved</option><option value="0"{}>Pending</option><option value="spam"{}>Spam</option></select></div>
<p><button class="button button-primary">Update</button></p></form></div>"#,
            esc_attr(&s.url("comment.php")),
            s.nonce_field(&format!("update-comment_{id}")),
            id,
            esc_attr(&c.author),
            esc_attr(&c.author_email),
            esc_attr(&c.author_url),
            esc_html(&c.content),
            if c.approved == "1" { " selected" } else { "" },
            if c.approved == "0" { " selected" } else { "" },
            if c.approved == "spam" { " selected" } else { "" },
        );
        return page(s, "Edit Comment", "edit-comments.php", &body);
    }
    if action == "editedcomment" {
        if !s.check(&format!("update-comment_{id}")) {
            return expired(app);
        }
        let f = &s.req.post;
        app.update_comment(id, Some(&f.str("content")), Some(&f.str("newcomment_author")), Some(&f.str("newcomment_author_email")), Some(&f.str("newcomment_author_url")));
        app.set_comment_status(id, &f.str("comment_status"));
        return Resp::redirect(&s.url("edit-comments.php"));
    }
    if !s.check(&format!("{action}-comment_{id}")) {
        return expired(app);
    }
    match action.as_str() {
        "approve" => {
            app.set_comment_status(id, "approve");
        }
        "unapprove" => {
            app.set_comment_status(id, "hold");
        }
        "spam" => {
            app.set_comment_status(id, "spam");
        }
        "trash" => {
            app.set_comment_status(id, "trash");
        }
        "untrash" => {
            app.untrash_comment(id);
        }
        "remove" => {
            app.delete_comment(id, true);
        }
        _ => {}
    }
    Resp::redirect(&s.url("edit-comments.php"))
}

// ------------------------------------------------------------------ terms

pub fn terms(s: &Screen) -> Resp {
    let app = s.app;
    let tax_name = {
        let t = s.req.param("taxonomy");
        if t.is_empty() {
            "post_tag".to_string()
        } else {
            t
        }
    };
    let Some(tax) = app.taxonomy(&tax_name) else { return crate::login::die(app, "Invalid taxonomy.", "<p>Invalid taxonomy.</p>", 400) };
    // Kept out of the admin (`show_ui` off): its plugin manages the terms, as in WordPress.
    if !tax.show_ui() {
        return crate::login::die(app, "Not editable here", "<p>Sorry, you are not allowed to edit terms in this taxonomy.</p>", 403);
    }
    if !s.can(&app.tax_cap(&tax.name, "manage_terms")) {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() && s.req.param("action") == "add-tag" {
        if !s.check("add-tag") {
            return expired(app);
        }
        if !s.can(&app.tax_cap(&tax.name, "edit_terms")) {
            return die_forbidden(app);
        }
        let f = &s.req.post;
        match app.insert_term(&f.str("tag-name"), &tax.name, &f.str("slug"), &f.str("description"), f.i64("parent").max(0)) {
            Ok(_) => msg = notice("success", &format!("{} added.", esc_html(&tax.singular))),
            Err(e) => msg = notice("error", &esc_html(e.split('|').next().unwrap_or(""))),
        }
    }
    if s.req.get.str("action") == "remove" {
        let id = s.req.get.i64("tag_ID");
        if !s.check(&format!("remove-tag_{id}")) {
            return expired(app);
        }
        if !s.can(&app.tax_cap(&tax.name, "delete_terms")) {
            return die_forbidden(app);
        }
        msg = match app.delete_term(id, &tax.name) {
            Ok(()) => notice("success", &format!("{} removed.", esc_html(&tax.singular))),
            Err(e) => notice("error", &esc_html(&e)),
        };
    }
    if s.req.get.has("updated") {
        msg = notice("success", &format!("{} updated.", esc_html(&tax.singular)));
    }
    let default_cat = app.opt_i64("default_category", 1);
    let search = s.req.get.str("s").to_lowercase();
    let can_delete = s.can(&app.tax_cap(&tax.name, "delete_terms"));
    let mut rows = String::new();
    for (depth, t) in app.terms_tree(&tax.name) {
        if !search.is_empty() && !t.name.to_lowercase().contains(&search) {
            continue;
        }
        let mut acts = vec![format!("<span class=\"edit\"><a href=\"{}\">Edit</a></span>", esc_attr(&s.url(&format!("term.php?taxonomy={}&tag_ID={}", tax.name, t.term_id))))];
        if can_delete && !(tax.name == "category" && t.term_id == default_cat) {
            acts.push(format!(
                "<span class=\"delete\"><a href=\"{}\" onclick=\"return confirm('Remove this term?')\">Remove</a></span>",
                esc_attr(&s.action_url(&format!("edit-tags.php?taxonomy={}&action=remove&tag_ID={}", tax.name, t.term_id), &format!("remove-tag_{}", t.term_id)))
            ));
        }
        acts.push(format!("<span class=\"view\"><a href=\"{}\">View</a></span>", esc_attr(&app.term_link(&t))));
        rows.push_str(&format!(
            "<tr><td class=\"column-primary\"><strong>{}<a class=\"row-title\" href=\"{}\">{}</a></strong><div class=\"row-actions\">{}</div></td><td>{}</td><td>{}</td><td>{}</td></tr>",
            "— ".repeat(depth),
            esc_attr(&s.url(&format!("term.php?taxonomy={}&tag_ID={}", tax.name, t.term_id))),
            esc_html(&t.name),
            acts.join(" | "),
            esc_html(&util::trim_words(&t.description, 12, "…")),
            esc_html(&t.slug),
            t.count
        ));
    }
    if rows.is_empty() {
        rows = "<tr><td colspan=\"4\">No terms found.</td></tr>".into();
    }
    let parent_field = if tax.hierarchical {
        let opts: String = app.terms_tree(&tax.name).iter().map(|(d, t)| format!("<option value=\"{}\">{}{}</option>", t.term_id, "&nbsp;&nbsp;".repeat(*d), esc_html(&t.name))).collect();
        format!(
            "<div class=\"form-field\"><label for=\"parent\">Parent {}</label><select name=\"parent\" id=\"parent\" x-model=\"parent\"><option value=\"-1\">None</option>{opts}</select></div>",
            esc_html(&tax.singular)
        )
    } else {
        String::new()
    };
    let body = format!(
        r#"<div class="wrap"><h1>{label}</h1><hr class="wp-header-end">{msg}<form method="get" class="search-box"><input type="hidden" name="taxonomy" value="{tax}"><input type="search" name="s" value="{search}" aria-label="Search"><button class="button">Search {label}</button></form>
<div class="col-wrap" style="clear:both" x-data="termForm('{tax}', '{ajax_nonce}')"><div><h2>Add New {singular}</h2><form method="post" @submit.prevent="add()">{nonce}<input type="hidden" name="action" value="add-tag"><input type="hidden" name="taxonomy" value="{tax}">
<div class="form-field"><label for="tag-name">Name</label><input name="tag-name" id="tag-name" type="text" required x-model="name"><p>The name is how it appears on your site.</p></div>
<div class="form-field"><label for="tag-slug">Slug</label><input name="slug" id="tag-slug" type="text" x-model="slug"><p>The “slug” is the URL-friendly version of the name.</p></div>
{parent_field}<div class="form-field"><label for="tag-description">Description</label><textarea name="description" id="tag-description" rows="5" x-model="description"></textarea></div>
<p class="submit"><button class="button button-primary" :disabled="busy">Add New {singular}</button> <span class="ajax-error" x-show="error" x-text="error" x-cloak></span></p></form></div>
<div><table class="wp-list-table"><thead><tr><th class="column-primary">Name</th><th>Description</th><th>Slug</th><th style="width:60px">Count</th></tr></thead><tbody>
<template x-for="t in added" :key="t.id"><tr class="just-added"><td class="column-primary"><strong><a class="row-title" :href="t.edit_link" x-text="t.name"></a></strong><div class="row-actions"><span class="edit"><a :href="t.edit_link">Edit</a></span> | <span class="view"><a :href="t.view_link">View</a></span></div></td><td x-text="t.description"></td><td x-text="t.slug"></td><td x-text="t.count"></td></tr></template>
{rows}</tbody></table></div></div></div>"#,
        label = esc_html(&tax.label),
        singular = esc_html(&tax.singular),
        tax = esc_attr(&tax.name),
        search = esc_attr(&s.req.get.str("s")),
        nonce = s.nonce_field("add-tag"),
        ajax_nonce = s.nonce("add-tag"),
    );
    page(s, &tax.label, &format!("edit-tags.php?taxonomy={}", tax.name), &body)
}

pub fn term_edit(s: &Screen) -> Resp {
    let app = s.app;
    let tax_name = s.req.param("taxonomy");
    let id = s.req.param("tag_ID").parse::<i64>().unwrap_or(0);
    if !s.can(&app.tax_cap(&tax_name, "edit_terms")) {
        return die_forbidden(app);
    }
    let (Some(tax), Some(t)) = (app.taxonomy(&tax_name), app.get_term_in(id, &tax_name)) else {
        return crate::login::die(app, "Invalid term.", "<p>You attempted to edit an item that doesn’t exist.</p>", 404);
    };
    if !tax.show_ui() {
        return crate::login::die(app, "Not editable here", "<p>Sorry, you are not allowed to edit terms in this taxonomy.</p>", 403);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check(&format!("update-tag_{id}")) {
            return expired(app);
        }
        let f = &s.req.post;
        match crate::fields::save_object(app, "term", &tax.name, id, f) {
            Err(errors) => msg = notice("error", &format!("<strong>Nothing was saved:</strong> {}", esc_html(&errors.join("; ")))),
            Ok(()) => {
                // Drawn fields are saved by edited_{taxonomy} / edited_term handlers, which see the form.
                crate::fields::set_submitted(Some(crate::fields::submitted_for_plugins(f)));
                let r = app.update_term(id, &tax.name, Some(&f.str("name")), Some(&f.str("slug")), Some(&f.str("description")), if tax.hierarchical { Some(f.i64("parent").max(0)) } else { None });
                if r.is_ok() {
                    let _ = crate::hooks::do_action(app, &format!("edited_{}", tax.name), &[json!(id), json!(t.term_taxonomy_id)]);
                }
                crate::fields::set_submitted(None);
                match r {
                    Ok(_) => return Resp::redirect(&s.url(&format!("edit-tags.php?taxonomy={}&updated=1", tax.name))),
                    Err(e) => msg = notice("error", &esc_html(&e)),
                }
            }
        }
    }
    let parent_row = if tax.hierarchical {
        let opts: String = app
            .terms_tree(&tax.name)
            .iter()
            .filter(|(_, x)| x.term_id != id)
            .map(|(d, x)| format!("<option value=\"{}\"{}>{}{}</option>", x.term_id, if x.term_id == t.parent { " selected" } else { "" }, "&nbsp;&nbsp;".repeat(*d), esc_html(&x.name)))
            .collect();
        format!("<tr><th><label for=\"parent\">Parent</label></th><td><select name=\"parent\" id=\"parent\"><option value=\"0\">None</option>{opts}</select></td></tr>")
    } else {
        String::new()
    };
    let body = format!(
        r#"<div class="wrap"><h1>Edit {singular}</h1><hr class="wp-header-end">{msg}<form method="post">{nonce}<table class="form-table">
<tr><th><label for="name">Name</label></th><td><input name="name" id="name" type="text" class="regular-text" value="{name}" required></td></tr>
<tr><th><label for="slug">Slug</label></th><td><input name="slug" id="slug" type="text" class="regular-text" value="{slug}"></td></tr>{parent_row}
<tr><th><label for="description">Description</label></th><td><textarea name="description" id="description" rows="5" class="large-text">{desc}</textarea></td></tr>{plugin_rows}</table>{plugin_fields}
<p class="submit"><button class="button button-primary">Update</button> <a href="{back}">Back to {label}</a></p></form></div>"#,
        singular = esc_html(&tax.singular),
        label = esc_html(&tax.label),
        nonce = s.nonce_field(&format!("update-tag_{id}")),
        name = esc_attr(&t.name),
        slug = esc_attr(&t.slug),
        desc = esc_html(&t.description),
        back = esc_attr(&s.url(&format!("edit-tags.php?taxonomy={}", tax.name))),
        plugin_rows = crate::util::kses_form(&crate::hooks::do_action(
            app,
            &format!("{}_edit_form_fields", tax.name),
            &[json!({"term_id": t.term_id, "name": t.name, "slug": t.slug, "taxonomy": tax.name}), json!(tax.name)]
        )),
        plugin_fields = crate::fields::render_object(app, "term", &tax.name, t.term_id),
    );
    page(s, &format!("Edit {}", tax.singular), &format!("edit-tags.php?taxonomy={}", tax.name), &body)
}

// ------------------------------------------------------------------ users

pub fn users(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("list_users") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.param("action") == "remove" {
        let id = s.req.param("user").parse::<i64>().unwrap_or(0);
        if s.req.is_post() {
            if !s.check(&format!("remove-user_{id}")) || !s.can("delete_users") || id == s.uid {
                return expired(app);
            }
            let reassign = if s.req.post.str("content_option") == "reassign" { Some(s.req.post.i64("reassign_user")) } else { None };
            app.delete_user(id, reassign);
            msg = notice("success", "User removed.");
        } else if let Some(u) = app.get_user(id) {
            let (all, _) = app.users(None, None, -1, 0);
            let opts: String = all.iter().filter(|x| x.id != id).map(|x| format!("<option value=\"{}\">{}</option>", x.id, esc_html(&x.login))).collect();
            let body = format!(
                "<div class=\"wrap\"><h1>Remove User</h1><form method=\"post\">{}<input type=\"hidden\" name=\"action\" value=\"remove\"><input type=\"hidden\" name=\"user\" value=\"{id}\"><p>You have chosen to remove this user: <b>{}</b></p><p>What should be done with content owned by this user?</p><p><label><input type=\"radio\" name=\"content_option\" value=\"drop\" checked> Remove all content.</label></p><p><label><input type=\"radio\" name=\"content_option\" value=\"reassign\"> Attribute all content to:</label> <select name=\"reassign_user\">{opts}</select></p><p><button class=\"button button-primary\">Confirm Removal</button></p></form></div>",
                s.nonce_field(&format!("remove-user_{id}")),
                esc_html(&u.login)
            );
            return page(s, "Remove User", "users.php", &body);
        }
    }
    if s.req.get.has("added") {
        msg = notice("success", "New user created.");
    }
    let role = s.req.get.str("role");
    let search = s.req.get.str("s");
    let paged = s.req.get.i64("paged").max(1);
    let (list, total) = app.users(Some(&role), Some(&search), 20, (paged - 1) * 20);
    let role_names = app.role_names();
    let (all, _) = app.users(None, None, -1, 0);
    let mut views =
        vec![format!("<li><a href=\"{}\"{}>All <span class=\"count\">({})</span></a></li>", esc_attr(&s.url("users.php")), if role.is_empty() { " class=\"current\"" } else { "" }, all.len())];
    for (k, name) in &role_names {
        let n = all.iter().filter(|u| app.user_roles(u.id).contains(k)).count();
        if n > 0 {
            views.push(format!(
                "<li> | <a href=\"{}\"{}>{} <span class=\"count\">({n})</span></a></li>",
                esc_attr(&s.url(&format!("users.php?role={k}"))),
                if role == *k { " class=\"current\"" } else { "" },
                esc_html(name)
            ));
        }
    }
    let mut rows = String::new();
    for u in &list {
        let roles: Vec<String> = app.user_roles(u.id).iter().map(|r| role_names.iter().find(|(k, _)| k == r).map(|(_, n)| n.clone()).unwrap_or_else(|| r.clone())).collect();
        let mut acts =
            vec![format!("<span class=\"edit\"><a href=\"{}\">Edit</a></span>", esc_attr(&s.url(&if u.id == s.uid { "profile.php".to_string() } else { format!("user-edit.php?user_id={}", u.id) })))];
        if u.id != s.uid && s.can("delete_users") {
            acts.push(format!("<span class=\"delete\"><a href=\"{}\">Remove</a></span>", esc_attr(&s.url(&format!("users.php?action=remove&user={}", u.id)))));
        }
        acts.push(format!("<span class=\"view\"><a href=\"{}\">View</a></span>", esc_attr(&app.author_url(u))));
        rows.push_str(&format!(
            "<tr><td class=\"column-primary\" style=\"display:flex;gap:10px;align-items:flex-start\">{}<div><strong><a href=\"{}\">{}</a></strong><div class=\"row-actions\">{}</div></div></td><td>{}</td><td><a href=\"mailto:{}\">{}</a></td><td>{}</td><td>{}</td></tr>",
            app.avatar(&u.email, &u.display_name, 32),
            esc_attr(&s.url(&format!("user-edit.php?user_id={}", u.id))),
            esc_html(&u.login),
            acts.join(" | "),
            esc_html(&u.display_name),
            esc_attr(&u.email),
            esc_html(&u.email),
            esc_html(&roles.join(", ")),
            app.user_post_count(u.id)
        ));
    }
    let body = format!(
        r#"<div class="wrap"><h1>Users</h1> <a href="{}" class="page-title-action">Add New User</a><hr class="wp-header-end">{msg}<ul class="subsubsub">{}</ul><form method="get" class="search-box"><input type="search" name="s" value="{}" aria-label="Search users"><button class="button">Search Users</button></form>
<div class="tablenav"><div></div>{}</div><table class="wp-list-table"><thead><tr><th class="column-primary">Username</th><th>Name</th><th>Email</th><th>Role</th><th style="width:60px">Posts</th></tr></thead><tbody>{rows}</tbody></table></div>"#,
        esc_attr(&s.url("user-new.php")),
        views.join(""),
        esc_attr(&search),
        pagination(s, total, 20, paged)
    );
    page(s, "Users", "users.php", &body)
}

fn role_select(s: &Screen, current: &str) -> String {
    s.app.role_names().iter().map(|(k, n)| format!("<option value=\"{k}\"{}>{}</option>", if k == current { " selected" } else { "" }, esc_html(n))).collect()
}

pub fn user_new(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("create_users") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    let f = &s.req.post;
    if s.req.is_post() {
        if !s.check("create-user") {
            return expired(app);
        }
        let role = f.str("role");
        let role_ok = app.role_names().iter().any(|(k, _)| *k == role) && (role == app.opt("default_role") || s.can("promote_users"));
        let weak = if role_ok { crate::password::problem(&f.str("pass1"), &[&f.str("user_login"), &f.str("email")]) } else { Some("You can't give new users that role.".to_string()) };
        match weak.map(Err).unwrap_or_else(|| app.insert_user(&f.str("user_login"), &f.str("email"), &f.str("pass1"), &f.str("role"), "")) {
            Ok(id) => {
                app.set_user_meta(id, "first_name", &f.str("first_name"));
                app.set_user_meta(id, "last_name", &f.str("last_name"));
                let full = format!("{} {}", f.str("first_name"), f.str("last_name")).trim().to_string();
                let _ = app.update_user_fields(id, None, Some(&f.str("url")), if full.is_empty() { None } else { Some(&full) }, None);
                return Resp::redirect(&s.url("users.php?added=1"));
            }
            Err(e) => msg = notice("error", &format!("<strong>Error:</strong> {}", esc_html(&e))),
        }
    }
    let default_role = app.opt("default_role");
    let body = format!(
        r#"<div class="wrap"><h1>Add New User</h1><hr class="wp-header-end">{msg}<p>Create a brand new user and add them to this site.</p><form method="post">{nonce}<table class="form-table">
<tr><th><label for="user_login">Username (required)</label></th><td><input name="user_login" id="user_login" type="text" class="regular-text" value="{login}" required></td></tr>
<tr><th><label for="email">Email (required)</label></th><td><input name="email" id="email" type="email" class="regular-text" value="{email}" required></td></tr>
<tr><th><label for="first_name">First Name</label></th><td><input name="first_name" id="first_name" type="text" class="regular-text" value="{first}"></td></tr>
<tr><th><label for="last_name">Last Name</label></th><td><input name="last_name" id="last_name" type="text" class="regular-text" value="{last}"></td></tr>
<tr><th><label for="url">Website</label></th><td><input name="url" id="url" type="url" class="regular-text" value="{url}"></td></tr>
<tr><th><label for="pass1">Password</label></th><td><input name="pass1" id="pass1" type="password" class="regular-text" value="{pw}" required minlength="8" autocomplete="new-password"><p class="description">A strong password was generated: use the eye to see or copy it, or type your own.</p></td></tr>
<tr><th><label for="role">Role</label></th><td><select name="role" id="role">{roles}</select></td></tr></table>
<p class="submit"><button class="button button-primary">Add New User</button></p></form></div>"#,
        nonce = s.nonce_field("create-user"),
        login = esc_attr(&f.str("user_login")),
        email = esc_attr(&f.str("email")),
        first = esc_attr(&f.str("first_name")),
        last = esc_attr(&f.str("last_name")),
        url = esc_attr(&f.str("url")),
        pw = esc_attr(&util::random_token(16)),
        roles = role_select(s, &if f.has("role") { f.str("role") } else { default_role }),
    );
    page(s, "Add New User", "user-new.php", &body)
}

/// A language menu row: `site_default` adds a "Site default" choice (the profile).
fn language_row(name: &str, label: &str, current: &str, site_default: Option<&str>, langs: &[(String, String)], help: &str) -> String {
    let mut opts = String::new();
    if let Some(d) = site_default {
        opts.push_str(&format!("<option value=\"\"{}>Site default ({})</option>", if current.is_empty() { " selected" } else { "" }, esc_html(d)));
    }
    for (l, n) in langs {
        opts.push_str(&format!("<option value=\"{}\"{} lang=\"{}\">{}</option>", esc_attr(l), if l == current { " selected" } else { "" }, esc_attr(&crate::i18n::lang_attr(l)), esc_html(n)));
    }
    format!("<tr><th><label for=\"{name}\">{label}</label></th><td><select name=\"{name}\" id=\"{name}\">{opts}</select><p class=\"description\">{help}</p></td></tr>")
}

pub fn profile(s: &Screen, user_id: i64) -> Resp {
    let app = s.app;
    let own = user_id == s.uid;
    if !app.user_can(s.uid, "edit_user", Some(user_id)) {
        return die_forbidden(app);
    }
    let Some(u) = app.get_user(user_id) else { return crate::login::die(app, "Invalid user ID.", "<p>Invalid user ID.</p>", 404) };
    let mut msg = String::new();
    let mut new_app_password = String::new();
    if s.req.is_post() {
        if !s.check(&format!("update-user_{user_id}")) {
            return expired(app);
        }
        let f = &s.req.post;
        if f.str("action") == "new-app-password" {
            let name = f.str("app_password_name");
            // An application password outlives a password change: your password first, so a
            // stolen session can't turn into lasting API access.
            let me = app.get_user(s.uid).unwrap_or_default();
            // Counted like sign-ins, so a stolen session can't guess the password here.
            let ip = s.req.remote.clone();
            if let Some(wait) = crate::throttle::blocked("login", &ip, &me.login) {
                msg = notice("error", &esc_html(&crate::throttle::wait_message(wait)));
            } else if !crate::users::check_password(&f.str("app_current_pass"), &me.pass) {
                crate::throttle::failed("login", &ip, &me.login);
                msg = notice("error", "<strong>Error:</strong> Enter your password to create an application password.");
            } else if !name.trim().is_empty() {
                let (_, pw) = app.create_app_password(user_id, name.trim());
                new_app_password = pw;
            }
        } else if f.str("action") == "revoke-app-password" {
            app.revoke_app_password(user_id, &f.str("uuid"));
            msg = notice("success", "Application password revoked.");
        } else if f.str("action") == "sign-out-app" {
            crate::apptokens::sign_out(app, user_id, &f.str("session"));
            msg = notice("success", "The app was signed out.");
        } else {
            let (p1, p2) = (f.str("pass1"), f.str("pass2"));
            // Your own email or password: the current password first, so a borrowed browser or a
            // stolen session can't take the account over. Admins editing others are exempt.
            let sensitive = own && (!p1.is_empty() || !f.str("email").trim().eq_ignore_ascii_case(u.email.trim()));
            if sensitive && !crate::users::check_password(&f.str("current_pass"), &u.pass) {
                msg = notice("error", "<strong>Error:</strong> Enter your current password to change your email address or password.");
            } else if !p1.is_empty() && p1 != p2 {
                msg = notice("error", "<strong>Error:</strong> Passwords do not match.");
            } else if let Some(e) = (!p1.is_empty())
                .then(|| {
                    let u = app.get_user(user_id);
                    crate::password::problem(&p1, &[u.as_ref().map(|u| u.login.as_str()).unwrap_or(""), u.as_ref().map(|u| u.email.as_str()).unwrap_or("")])
                })
                .flatten()
            {
                msg = notice("error", &format!("<strong>Error:</strong> {}", esc_html(&e)));
            } else {
                for k in ["first_name", "last_name", "nickname", "description"] {
                    app.set_user_meta(user_id, k, &f.str(k));
                }
                app.set_user_meta(user_id, "show_admin_bar_front", if f.has("admin_bar_front") { "true" } else { "false" });
                // Only a name from the fixed list is stored (it becomes a class on every page).
                if let Some((k, _)) = super::SCHEMES.iter().find(|(k, _)| *k == f.str("admin_color")) {
                    app.set_user_meta(user_id, "admin_color", k);
                }
                if let Some((k, _)) = super::MODES.iter().find(|(k, _)| *k == f.str("admin_mode")) {
                    app.set_user_meta(user_id, "admin_mode", k);
                }
                let locale = crate::i18n::clean(&f.str("locale")).filter(|l| crate::i18n::available(app).iter().any(|(x, _)| x == l)).unwrap_or_default();
                app.set_user_meta(user_id, "locale", &locale);
                match app.update_user_fields(user_id, Some(&f.str("email")), Some(&f.str("url")), Some(&f.str("display_name")), if p1.is_empty() { None } else { Some(&p1) }) {
                    Ok(()) => msg = notice("success", if own { "Profile updated." } else { "User updated." }),
                    Err(e) => msg = notice("error", &esc_html(&e)),
                }
                if !own && f.has("role") && s.can("promote_users") {
                    app.set_user_role(user_id, &f.str("role"));
                }
                // Plugins' profile fields: declared ones checked and saved; drawn ones saved by
                // their personal_options_update / edit_user_profile_update handlers ($_POST).
                if let Err(errors) = crate::fields::save_object(app, "user", "", user_id, f) {
                    msg = notice("error", &format!("<strong>Some fields weren't saved:</strong> {}", esc_html(&errors.join("; "))));
                }
                crate::fields::set_submitted(Some(crate::fields::submitted_for_plugins(f)));
                let _ = crate::hooks::do_action(app, if own { "personal_options_update" } else { "edit_user_profile_update" }, &[json!(user_id)]);
                crate::fields::set_submitted(None);
                if own && !p1.is_empty() {
                    // A new password signs you out everywhere; sign this browser back in.
                    let cookie = app.create_session(user_id, false, &s.req.remote, &s.req.user_agent());
                    return Resp::redirect(&s.url("profile.php?updated=1")).cookie(&cookie);
                }
            }
        }
    }
    if s.req.get.has("updated") {
        msg = notice("success", "Profile updated.");
    }
    let u = app.get_user(u.id).unwrap_or(u);
    let first = app.user_meta(u.id, "first_name");
    let last = app.user_meta(u.id, "last_name");
    let nickname = app.user_meta(u.id, "nickname");
    let mut display: Vec<String> = vec![u.login.clone(), nickname.clone(), first.clone(), last.clone(), format!("{first} {last}").trim().to_string(), u.display_name.clone()];
    display.retain(|x| !x.is_empty());
    display.sort();
    display.dedup();
    let display_opts: String = display.iter().map(|o| format!("<option{}>{}</option>", if *o == u.display_name { " selected" } else { "" }, esc_html(o))).collect();
    let role_row = if !own && s.can("promote_users") {
        format!(
            "<tr><th><label for=\"role\">Role</label></th><td><select name=\"role\" id=\"role\">{}</select></td></tr>",
            role_select(s, app.user_roles(u.id).first().map(|x| x.as_str()).unwrap_or(""))
        )
    } else {
        String::new()
    };
    let date = |v: &serde_json::Value| v.as_i64().and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.format("%B %-d, %Y").to_string());
    let app_pw_rows: String = app
        .app_passwords(u.id)
        .iter()
        .map(|p| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td><form method=\"post\" style=\"margin:0\">{}<input type=\"hidden\" name=\"action\" value=\"revoke-app-password\"><input type=\"hidden\" name=\"uuid\" value=\"{}\"><button class=\"button button-link-delete\">Revoke</button></form></td></tr>",
                esc_html(p["name"].as_str().unwrap_or("")),
                date(&p["created"]).unwrap_or_default(),
                date(&p["last_used"]).unwrap_or_else(|| "—".into()),
                s.nonce_field(&format!("update-user_{}", u.id)),
                esc_attr(p["uuid"].as_str().unwrap_or(""))
            )
        })
        .collect();
    let app_sessions = crate::apptokens::list(app, u.id);
    let signed_in_apps = if app_sessions.is_empty() {
        String::new()
    } else {
        let rows: String = app_sessions
            .iter()
            .map(|a| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td><form method=\"post\" style=\"margin:0\">{}<input type=\"hidden\" name=\"action\" value=\"sign-out-app\"><input type=\"hidden\" name=\"session\" value=\"{}\"><button class=\"button button-link-delete\">Sign out</button></form></td></tr>",
                    esc_html(a["device"].as_str().unwrap_or("App")),
                    date(&a["created"]).unwrap_or_default(),
                    date(&a["last_used"]).unwrap_or_default(),
                    esc_html(a["ip"].as_str().unwrap_or("")),
                    s.nonce_field(&format!("update-user_{}", u.id)),
                    esc_attr(a["id"].as_str().unwrap_or(""))
                )
            })
            .collect();
        format!("<h2 id=\"signed-in-apps\">Signed-in apps</h2><p>Apps signed in with this account's password. Changing the password signs them all out.</p><div style=\"overflow-x:auto\"><table class=\"wp-list-table widefat fixed striped\"><thead><tr><th>App</th><th>Signed in</th><th>Last used</th><th>Address</th><th></th></tr></thead><tbody>{rows}</tbody></table></div>")
    };
    let new_pw_html = if new_app_password.is_empty() {
        String::new()
    } else {
        notice(
            "success",
            &format!("Your new password is: <code style=\"font-size:16px\">{}</code><br>Be sure to save this in a safe location. You will not be able to retrieve it.", esc_html(&new_app_password)),
        )
    };
    let title = if own { "Profile".to_string() } else { format!("Edit User {}", u.login) };
    let sessions = app.session_count(u.id);
    let body = format!(
        r#"<div class="wrap"><h1>{title}</h1><hr class="wp-header-end">{msg}<form method="post">{nonce}
<h2>Personal Options</h2><table class="form-table"><tr><th>Toolbar</th><td><label><input type="checkbox" name="admin_bar_front" value="1"{bar}> Show Toolbar when viewing site</label></td></tr><tr><th scope="row">Admin Color Scheme</th><td><fieldset class="rp-schemes"><legend class="screen-reader-text">Admin Color Scheme</legend>{schemes}</fieldset></td></tr><tr><th scope="row">Appearance</th><td><fieldset><legend class="screen-reader-text">Appearance</legend>{modes}</fieldset><p class="description">Match system follows your device's light or dark setting.</p></td></tr>{lang_row}</table>
<h2>Name</h2><table class="form-table">
<tr><th><label for="user_login">Username</label></th><td><input type="text" id="user_login" value="{login}" disabled class="regular-text"><p class="description">Usernames cannot be changed.</p></td></tr>{role_row}
<tr><th><label for="first_name">First Name</label></th><td><input type="text" name="first_name" id="first_name" value="{first}" class="regular-text"></td></tr>
<tr><th><label for="last_name">Last Name</label></th><td><input type="text" name="last_name" id="last_name" value="{last}" class="regular-text"></td></tr>
<tr><th><label for="nickname">Nickname (required)</label></th><td><input type="text" name="nickname" id="nickname" value="{nickname}" class="regular-text"></td></tr>
<tr><th><label for="display_name">Display name publicly as</label></th><td><select name="display_name" id="display_name">{display_opts}</select></td></tr></table>
<h2>Contact Info</h2><table class="form-table">
<tr><th><label for="email">Email (required)</label></th><td><input type="email" name="email" id="email" value="{email}" class="regular-text" required></td></tr>
<tr><th><label for="url">Website</label></th><td><input type="url" name="url" id="url" value="{url}" class="regular-text"></td></tr></table>
<h2>About {about}</h2><table class="form-table"><tr><th><label for="description">Biographical Info</label></th><td><textarea name="description" id="description" rows="5" class="large-text">{bio}</textarea></td></tr></table>
<h2>Account Management</h2><table class="form-table">
{current_pass}<tr><th><label for="pass1">New Password</label></th><td><input type="password" name="pass1" id="pass1" class="regular-text" autocomplete="new-password"><p class="description">Leave blank to keep the current password.</p></td></tr>
<tr><th><label for="pass2">Repeat New Password</label></th><td><input type="password" name="pass2" id="pass2" class="regular-text" autocomplete="new-password"></td></tr>
<tr><th>Sessions</th><td>{sessions} active session{sp}.</td></tr></table>
{plugin_fields}
<p class="submit"><button class="button button-primary">{button}</button></p></form>
<h2 id="application-passwords">Application Passwords</h2><p>Application passwords allow authentication via the REST API (HTTP Basic auth) without your real password.</p>{new_pw_html}
<form method="post">{nonce}<input type="hidden" name="action" value="new-app-password"><div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap"><label for="app_password_name">New Application Password Name</label><input type="text" name="app_password_name" id="app_password_name" class="regular-text" placeholder="e.g. Mobile app"><input type="password" name="app_current_pass" autocomplete="current-password" placeholder="Your password" aria-label="Your password"><button class="button">Add New Application Password</button></div></form>
{app_table}{signed_in_apps}</div>"#,
        nonce = s.nonce_field(&format!("update-user_{}", u.id)),
        bar = if app.user_meta(u.id, "show_admin_bar_front") != "false" { " checked" } else { "" },
        schemes = {
            let cur = super::scheme_of(app, u.id);
            super::SCHEMES
                .iter()
                .map(|(k, name)| {
                    format!(
                        "<label class=\"rp-scheme\"><input type=\"radio\" name=\"admin_color\" value=\"{k}\"{}><span class=\"rp-swatch admin-color-{k}\" aria-hidden=\"true\"></span>{name}</label>",
                        if *k == cur { " checked" } else { "" }
                    )
                })
                .collect::<String>()
        },
        modes = {
            let cur = super::mode_of(app, u.id);
            super::MODES
                .iter()
                .map(|(k, name)| format!("<label class=\"rp-mode\"><input type=\"radio\" name=\"admin_mode\" value=\"{k}\"{}> {name}</label> ", if *k == cur { " checked" } else { "" }))
                .collect::<String>()
        },
        lang_row = language_row("locale", "Language", &app.user_meta(u.id, "locale"), Some(&crate::i18n::site_locale(app)), &crate::i18n::available(app), "The admin's language for this user."),
        login = esc_attr(&u.login),
        first = esc_attr(&first),
        last = esc_attr(&last),
        nickname = esc_attr(&nickname),
        email = esc_attr(&u.email),
        url = esc_attr(&u.url),
        about = if own { "Yourself" } else { "the user" },
        bio = esc_html(&app.user_meta(u.id, "description")),
        sp = if sessions == 1 { "" } else { "s" },
        button = if own { "Update Profile" } else { "Update User" },
        current_pass = if own {
            "<tr><th><label for=\"current_pass\">Current Password</label></th><td><input type=\"password\" name=\"current_pass\" id=\"current_pass\" class=\"regular-text\" autocomplete=\"current-password\"><p class=\"description\">Needed to change your email address or password.</p></td></tr>"
        } else {
            ""
        },
        plugin_fields = format!(
            "{}{}",
            crate::fields::render_object(app, "user", "", u.id),
            crate::util::kses_form(&crate::hooks::do_action(
                app,
                if own { "show_user_profile" } else { "edit_user_profile" },
                &[json!({"ID": u.id, "user_login": u.login, "user_email": u.email, "display_name": u.display_name, "roles": app.user_roles(u.id)})]
            ))
        ),
        app_table = if app_pw_rows.is_empty() {
            String::new()
        } else {
            format!(
                "<table class=\"wp-list-table\" style=\"margin-top:12px\"><thead><tr><th>Name</th><th>Created</th><th>Last Used</th><th>Revoke</th></tr></thead><tbody>{app_pw_rows}</tbody></table>"
            )
        },
    );
    page(s, &title, if own { "profile.php" } else { "users.php" }, &body)
}

// ------------------------------------------------------------------ appearance

pub fn themes(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("switch_themes") {
        return die_forbidden(app);
    }
    // Install or update a plugin a theme needs (the buttons on its card).
    let mut msg = super::directory_screen::handle_post(s, "plugin").unwrap_or_default();
    if s.req.get.str("action") == "delete" {
        let slug = s.req.get.str("stylesheet");
        if !s.check(&format!("delete-theme_{slug}")) {
            return expired(app);
        }
        msg = match crate::themes::delete(app, &slug) {
            Ok(()) => notice("success", "Theme deleted."),
            Err(e) => notice("error", &esc_html(&e)),
        };
    }
    if s.req.get.str("action") == "activate" {
        let slug = s.req.get.str("stylesheet");
        if !s.check(&format!("switch-theme_{slug}")) {
            return expired(app);
        }
        msg = match crate::themes::switch(app, &slug) {
            Ok(()) => notice("success", &format!("New theme activated. <a href=\"{}\">Visit site</a>", esc_attr(&app.home_url("/")))),
            Err(e) => notice("error", &esc_html(&e)),
        };
    }
    let active = app.opt("stylesheet");
    let mut cards = String::new();
    let mut themes = crate::themes::list(app);
    themes.sort_by_key(|t| t.slug != active);
    let updates: std::collections::HashMap<String, crate::directory::Offer> =
        crate::directory::known_updates(app).into_iter().filter(|o| o.package.kind == "theme").map(|o| (o.package.slug.clone(), o)).collect();
    for t in &themes {
        let is_active = t.slug == active;
        let css = std::fs::read_to_string(t.dir.join("style.css")).unwrap_or_default();
        let color = |var: &str, dflt: &str| {
            css.split(&format!("--{var}:"))
                .nth(1)
                .and_then(|r| r.split(';').next())
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || "#(),.% -".contains(c)))
                .unwrap_or_else(|| dflt.to_string())
        };
        let (bg, surface, text, accent) = (color("bg", "#fbfaf7"), color("surface", "#ffffff"), color("text", "#1f2328"), color("accent", "#b7410e"));
        // A WordPress theme would render broken: no Activate, a way to convert or migrate it.
        let wordpress = crate::themes::is_wordpress_theme(&t.dir);
        let activate = if is_active {
            String::new()
        } else if wordpress {
            format!("<a class=\"button\" href=\"{}\" title=\"{}\">Convert or migrate first</a> ", esc_attr(&s.url("wp-migrate.php")), esc_attr(crate::themes::WP_THEME_REFUSED))
        } else {
            format!(
                "<a class=\"button button-primary\" href=\"{}\">Activate</a> ",
                esc_attr(&s.action_url(&format!("themes.php?action=activate&stylesheet={}", t.slug), &format!("switch-theme_{}", t.slug)))
            )
        };
        let badge = if wordpress {
            format!(" <a class=\"chip\" href=\"{}\" style=\"font-size:var(--rp-text-sm);padding:1px 6px;border-radius:var(--rp-radius-pill);background:var(--rp-warning-tint);color:var(--rp-warning);text-decoration:none\">WordPress theme</a>", esc_attr(&s.url("wp-migrate.php")))
        } else {
            String::new()
        };
        // The theme's own screenshot (screenshot.webp, WordPress' screenshot.png/.jpg), else a sketch in its colours.
        let shot_html = match ["screenshot.webp", "screenshot.png", "screenshot.jpg"].into_iter().find(|f| t.dir.join(f).is_file()) {
            Some(f) => format!(
                "<div class=\"shot\" style=\"padding:0;background:{bg}\"><img src=\"{}\" alt=\"\" width=\"1200\" height=\"900\" loading=\"lazy\" decoding=\"async\" style=\"width:100%;height:100%;object-fit:cover;object-position:top;display:block\"></div>",
                esc_attr(&format!("{}?v={}", app.home_url(&format!("rp-content/themes/{}/{f}", t.slug)), std::fs::metadata(t.dir.join(f)).and_then(|m| m.modified()).ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)))
            ),
            None => format!("<div class=\"shot\" style=\"background:{bg}\" aria-hidden=\"true\"><i style=\"background:{surface};height:28px;border:1px solid rgba(127,127,127,.25)\"></i><i style=\"background:{text};width:55%;height:14px\"></i><i style=\"background:{text};width:85%;opacity:.35\"></i><i style=\"background:{text};width:75%;opacity:.35\"></i><i style=\"background:{accent};width:30%\"></i><i style=\"background:{surface};flex:1;border:1px solid rgba(127,127,127,.25)\"></i></div>"),
        };
        cards.push_str(&format!(
            "<div class=\"theme{}\">{shot_html}<div class=\"theme-name\"><span>{}{}</span>{}</div><div style=\"padding:0 15px 12px;margin:0;color:var(--rp-text-muted)\">{}{}</div></div>",
            if is_active { " active" } else { "" },
            if is_active { "Active: " } else { "" },
            format!("{}{badge}", esc_html(&t.name)),
            format!(
                "{}<a class=\"button\" href=\"{}\" title=\"Download as .zip\">Export</a>{}",
                activate,
                esc_attr(&super::packages::export_url(s, "theme", &t.slug)),
                if is_active || t.slug == crate::themes::DEFAULT_THEME || app.opt("template") == t.slug || !s.can("delete_themes") && !s.can("manage_options") {
                    String::new()
                } else {
                    format!(
                        " <a class=\"button-link-delete\" style=\"margin-left:6px\" href=\"{}\" onclick=\"return confirm('Delete this theme and its files?')\">Delete</a>",
                        esc_attr(&s.action_url(&format!("themes.php?action=delete&stylesheet={}", t.slug), &format!("delete-theme_{}", t.slug)))
                    )
                }
            ),
            esc_html(&t.description),
            {
                let mut note = if t.template.is_empty() { String::new() } else { format!(" <em>(child of {})</em>", esc_html(&t.template)) };
                if let Some(u) = updates.get(&t.slug) {
                    note.push_str(&super::directory_screen::update_note(s, u));
                }
                if !t.requires.is_empty() || !t.requires_rustpress.is_empty() {
                    let missing = crate::plugins::deps::missing(app, &t.requires, &t.requires_rustpress);
                    let needs: Vec<String> = t.requires.iter().cloned().chain((!t.requires_rustpress.is_empty()).then(|| format!("RustPress {}+", t.requires_rustpress))).collect();
                    note.push_str(&format!("<br><span style=\"font-size:12px\">Requires: {}</span>", esc_html(&needs.join(", "))));
                    if !missing.is_empty() {
                        note.push_str(&format!("<br><span style=\"font-size:12px;color:var(--rp-error)\">Missing: {}</span>", esc_html(&missing.join(", "))));
                        note.push_str(&super::demos_screen::needs_html(s, &t.requires, "themes.php"));
                    }
                }
                // A quiet link at the foot of the card, as on the Plugins screen.
                if let Some(repo) = crate::directory::repo_of(app, "theme", &t.slug, "") {
                    note.push_str(&format!(
                        "<div style=\"margin-top:8px;font-size:12px\"><a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\" title=\"Open a pre-filled issue on github.com/{}\">Report an issue<span class=\"screen-reader-text\"> (opens GitHub)</span></a></div>",
                        esc_attr(&crate::directory::issue_url(&repo, "", &format!("### What happens\n\n### Steps to reproduce\n1. \n\n### Expected\n\n{}", crate::directory::issue_environment(app, &t.name, &t.version)))),
                        esc_attr(&repo)
                    ));
                }
                note
            },
        ));
    }
    let body = format!(
        "<div class=\"wrap\"><h1>Themes <span class=\"count\" style=\"font-size:14px;color:var(--rp-text-muted)\">({})</span></h1> <a class=\"page-title-action\" href=\"{}\">Add New Theme</a> <a class=\"page-title-action\" href=\"{}\">Export all</a><hr class=\"wp-header-end\">{msg}<p>Themes live in <code>rp-content/themes/</code>: a <code>style.css</code> with a header comment plus HTML templates (<code>templates/index.html</code>, <code>singular.html</code>, <code>archive.html</code>…) chosen by the WordPress template hierarchy. Child themes override only what they contain.</p><div class=\"theme-browser\">{cards}</div></div>",
        themes.len(),
        esc_attr(&s.url("theme-install.php")),
        esc_attr(&super::packages::export_url(s, "themes", "")),
    );
    page(s, "Themes", "themes.php", &body)
}

// ------------------------------------------------------------------ plugins

pub fn plugins(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("activate_plugins") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    let action = s.req.get.str("action");
    if !action.is_empty() {
        let slug = s.req.get.str("plugin");
        if !s.check(&format!("{action}-plugin_{slug}")) {
            return expired(app);
        }
        msg = match action.as_str() {
            // A plugin run by its vendor elsewhere: the owner sees what it shares first.
            "activate" if s.req.get.str("confirm") != "1" && crate::plugins::remote::consent(app, &slug).is_some() => {
                let (host, perms) = crate::plugins::remote::consent(app, &slug).unwrap_or_default();
                let name = app.plugins.find(app, &slug).map(|p| p.manifest.name).unwrap_or_else(|| slug.clone());
                let body = format!(
                    r#"<div class="wrap"><h1>Turn on {n}?</h1><p>This plugin runs on <strong>{h}</strong>, its vendor's service, not on your site. Its code stays there: you can't see or change it.</p><p>While it's on, {h} receives:</p><ul style="list-style:disc;margin-left:24px"><li>what its permissions allow: {p}</li><li>for each page or screen it works on: the address, form fields sent to it, the signed-in user's id and roles, and the visitor's IP address and browser</li></ul><p>If {h} stops answering, its features pause and your pages still load. Turning it off tells {h} and ends its access.</p><p><a class="button button-primary" href="{yes}">Turn on</a> <a class="button" href="{no}">Cancel</a></p></div>"#,
                    n = esc_html(&name),
                    h = esc_html(&host),
                    p = esc_html(&perms),
                    yes = esc_attr(&s.action_url(&format!("plugins.php?action=activate&plugin={slug}&confirm=1"), &format!("activate-plugin_{slug}"))),
                    no = esc_attr(&s.url("plugins.php")),
                );
                return super::page(s, "Turn on plugin", "plugins.php", &body);
            }
            // The consent screen's "Turn on" (its nonce checked above).
            "activate" if crate::plugins::remote::consent(app, &slug).is_some() => match app.plugins.activate_consented(app, &slug) {
                Ok(()) => notice("success", "Plugin activated."),
                Err(e) => notice("error", &format!("Plugin could not be activated: {}", esc_html(&e))),
            },
            "activate" => match app.plugins.activate(app, &slug) {
                Ok(()) => notice("success", "Plugin activated."),
                Err(e) => notice("error", &format!("Plugin could not be activated: {}", esc_html(&e))),
            },
            "deactivate" => match app.plugins.can_deactivate(app, &slug) {
                Ok(()) => {
                    app.plugins.deactivate(app, &slug);
                    notice("success", "Plugin deactivated.")
                }
                Err(e) => notice("error", &esc_html(&e)),
            },
            "remove-ask" if s.can("delete_plugins") => {
                // Show what the plugin stored and let the owner keep or delete it.
                let name = app.plugins.find(app, &slug).map(|p| p.manifest.name).unwrap_or_else(|| slug.clone());
                let d = crate::dbtools::plugin_data(app, &slug);
                let mut details = String::new();
                for (t, n) in &d.tables {
                    details.push_str(&format!("<li>table <code>{}</code> ({n} rows)</li>", esc_html(t)));
                }
                for o in d.options.iter().take(50) {
                    details.push_str(&format!("<li>setting <code>{}</code></li>", esc_html(o)));
                }
                for (k, key, n) in &d.meta {
                    details.push_str(&format!("<li>{k} metadata <code>{}</code> ({n})</li>", esc_html(key)));
                }
                if d.cron > 0 {
                    details.push_str(&format!("<li>{} scheduled task(s)</li>", d.cron));
                }
                let remove = |data: bool| esc_attr(&s.action_url(&format!("plugins.php?action=remove&plugin={slug}{}", if data { "&data=1" } else { "" }), &format!("remove-plugin_{slug}")));
                let body = if d.is_empty() {
                    format!(
                        r#"<div class="wrap"><h1>Remove {n}</h1><p>The plugin's files will be deleted. It stored no data in the database.</p><p><a class="button button-primary" href="{}">Remove</a> <a class="button" href="{}">Cancel</a></p></div>"#,
                        remove(false),
                        esc_attr(&s.url("plugins.php")),
                        n = esc_html(&name)
                    )
                } else {
                    format!(
                        r#"<div class="wrap"><h1>Remove {n}</h1><p>The plugin's files will be deleted. It also stored {summary}:</p><ul style="list-style:disc;margin-left:24px">{details}</ul><p>Keep the data if you may install the plugin again.</p><p><a class="button button-primary" href="{keep}">Remove the plugin, keep its data</a> <a class="button button-link-delete" href="{all}" onclick="return confirm('Delete the plugin and all its data for good?')">Remove the plugin and its data</a> <a class="button" href="{cancel}">Cancel</a></p></div>"#,
                        n = esc_html(&name),
                        summary = esc_html(&d.summary()),
                        keep = remove(false),
                        all = remove(true),
                        cancel = esc_attr(&s.url("plugins.php"))
                    )
                };
                return super::page(s, "Remove plugin", "plugins.php", &body);
            }
            "remove" if s.can("delete_plugins") => match app.plugins.delete(app, &slug) {
                Ok(()) if s.req.get.str("data") == "1" => {
                    let d = crate::dbtools::remove_plugin_data(app, &slug);
                    notice("success", &format!("Plugin removed, with its data ({}).", esc_html(&d.summary())))
                }
                Ok(()) => notice("success", "Plugin removed. Its data is kept (Tools › Database lists it)."),
                Err(e) => notice("error", &esc_html(&e)),
            },
            _ => String::new(),
        };
    }
    let list = app.plugins.discover(app);
    let active_n = list.iter().filter(|p| app.plugins.is_active(&p.slug)).count();
    let toggle_nonce = s.nonce("toggle-plugin");
    // New versions in the directory list as last fetched (never waits on the network).
    let updates: std::collections::HashMap<String, crate::directory::Offer> =
        crate::directory::known_updates(app).into_iter().filter(|o| o.package.kind == "plugin").map(|o| (o.package.slug.clone(), o)).collect();
    // Plugins that belong together are shown together: add-ons under the plugin they require,
    // and plugins sharing a `group` name; each group in the order it can be turned on.
    let by_slug: std::collections::HashMap<&str, &crate::plugins::PluginInfo> = list.iter().map(|p| (p.slug.as_str(), p)).collect();
    let group_of = |p: &crate::plugins::PluginInfo| -> String {
        if !p.manifest.group.trim().is_empty() {
            return format!("g:{}", p.manifest.group.trim());
        }
        let mut cur = p;
        for _ in 0..10 {
            if !cur.manifest.group.trim().is_empty() {
                return format!("g:{}", cur.manifest.group.trim());
            }
            match cur.manifest.requires.iter().map(|r| crate::plugins::deps::parse(r).0).find_map(|r| by_slug.get(r.as_str()).copied()) {
                Some(next) if next.slug != cur.slug => cur = next,
                _ => break,
            }
        }
        format!("p:{}", cur.slug)
    };
    let mut groups: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
    for p in &list {
        groups.entry(group_of(p)).or_default().push(p.slug.clone());
    }
    let label_of = |key: &str| -> String {
        match key.split_once(':') {
            Some(("g", g)) => g.to_string(),
            Some((_, slug)) => by_slug.get(slug).map(|p| p.manifest.name.clone()).unwrap_or_else(|| slug.to_string()),
            None => key.to_string(),
        }
    };
    let mut ordered_groups: Vec<(String, Vec<String>)> = groups.into_iter().map(|(k, members)| (k, crate::plugins::installer::activation_order(app, &members))).collect();
    ordered_groups.sort_by_key(|(k, _)| label_of(k).to_lowercase());
    let mut rows = String::new();
    for (key, members) in &ordered_groups {
        let in_group = members.len() > 1;
        if in_group {
            rows.push_str(&format!(
                "<tr class=\"plugin-group\"><th class=\"check-column\"><input type=\"checkbox\" class=\"rp-pick-group\" data-slugs=\"{}\" aria-label=\"Select all of {}\"></th><td colspan=\"2\"><strong>{}</strong> <span class=\"count\" style=\"color:var(--rp-text-muted)\">· {} plugins that work together</span></td></tr>",
                esc_attr(&members.join(",")),
                esc_attr(&label_of(key)),
                esc_html(&label_of(key)),
                members.len()
            ));
        }
        for p in members.iter().filter_map(|m| by_slug.get(m.as_str()).copied()) {
            let active = app.plugins.is_active(&p.slug);
            let mut acts = Vec::new();
            let activate_url = s.action_url(&format!("plugins.php?action=activate&plugin={}", p.slug), &format!("activate-plugin_{}", p.slug));
            let deactivate_url = s.action_url(&format!("plugins.php?action=deactivate&plugin={}", p.slug), &format!("deactivate-plugin_{}", p.slug));
            // A remote plugin's Activate opens the screen that shows what it shares with its
            // vendor (a full page, never the in-place toggle).
            let activate_link = if crate::plugins::remote::is_remote(&p.manifest) {
                format!("<a href=\"{}\">Activate</a>", esc_attr(&activate_url))
            } else {
                format!("<a href=\"{}\" @click.prevent=\"toggle()\">Activate</a>", esc_attr(&activate_url))
            };
            if active {
                acts.push(format!("<span class=\"deactivate\" x-show=\"active\"><a href=\"{}\" @click.prevent=\"toggle()\">Deactivate</a></span><span class=\"activate\" x-show=\"!active\" x-cloak>{activate_link}</span>", esc_attr(&deactivate_url)));
                // A copy: the registry isn't held while the loop runs (a plugin loading meanwhile
                // waits for it, and every later request waits behind that).
                let admin_pages_snapshot10: Vec<_> = app.registry.read().admin_pages.iter().filter(|x| x.source == p.slug).cloned().collect();
                for pg in admin_pages_snapshot10.iter() {
                    acts.push(format!("<a href=\"{}\">{}</a>", esc_attr(&s.url(&format!("admin.php?page={}", pg.slug))), esc_html(&pg.menu_title)));
                }
            } else {
                acts.push(format!("<span class=\"activate\" x-show=\"!active\">{activate_link}</span><span class=\"deactivate\" x-show=\"active\" x-cloak><a href=\"{}\" @click.prevent=\"toggle()\">Deactivate</a></span>", esc_attr(&deactivate_url)));
                if s.can("delete_plugins") && app.plugins.dependents(app, &p.slug).is_empty() {
                    acts.push(format!(
                        "<span class=\"delete\"><a href=\"{}\">Remove</a></span>",
                        esc_attr(&s.action_url(&format!("plugins.php?action=remove-ask&plugin={}", p.slug), &format!("remove-ask-plugin_{}", p.slug)))
                    ));
                }
            }
            let deps = app.plugins.dependents(app, &p.slug);
            let mut dep_note = updates.get(&p.slug).map(|u| super::directory_screen::update_note(s, u)).unwrap_or_default();
            if !p.manifest.requires.is_empty() || !p.manifest.requires_rustpress.is_empty() {
                let needs: Vec<String> =
                    p.manifest.requires.iter().cloned().chain((!p.manifest.requires_rustpress.is_empty()).then(|| format!("RustPress {}+", p.manifest.requires_rustpress))).collect();
                dep_note.push_str(&format!("<div style=\"color:var(--rp-text-muted);margin-top:4px\">Requires: {}</div>", esc_html(&needs.join(", "))));
                if !p.active {
                    let missing = crate::plugins::deps::missing(app, &p.manifest.requires, &p.manifest.requires_rustpress);
                    if !missing.is_empty() {
                        dep_note.push_str(&format!("<div style=\"color:var(--rp-error);margin-top:2px\">Missing: {}</div>", esc_html(&missing.join(", "))));
                    }
                }
            }
            if !deps.is_empty() {
                dep_note.push_str(&format!(
                    "<div style=\"color:var(--rp-text-muted);margin-top:4px\">Required by: {}</div>",
                    esc_html(&deps.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>().join(", "))
                ));
            }
            if s.can("manage_options") && !app.cfg.disallow_file_edit && !app.cfg.disallow_file_mods {
                acts.push(format!("<span class=\"edit\"><a href=\"{}\">Edit</a></span>", esc_attr(&s.url(&format!("plugin-editor.php?slug={}", p.slug)))));
            }
            if s.can("manage_options") {
                acts.push(format!("<span class=\"export\"><a href=\"{}\" title=\"Download as .zip\">Export</a></span>", esc_attr(&super::packages::export_url(s, "plugin", &p.slug))));
            }
            if s.can("activate_plugins") {
                if let Some(repo) = crate::directory::repo_of(app, "plugin", &p.slug, &p.manifest.plugin_uri) {
                    let body = format!("### What happens\n\n### Steps to reproduce\n1. \n\n### Expected\n\n{}", crate::directory::issue_environment(app, &p.manifest.name, &p.manifest.version));
                    acts.push(format!(
                        "<span class=\"report\"><a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\" title=\"Open a pre-filled issue on github.com/{}\">Report an issue<span class=\"screen-reader-text\"> (opens GitHub)</span></a></span>",
                        esc_attr(&crate::directory::issue_url(&repo, "", &body)),
                        esc_attr(&repo)
                    ));
                }
            }
            if s.can("activate_plugins") {
                let sc = crate::plugins::scope::effective(app, &p.slug);
                acts.push(format!(
                    "<span class=\"scope\"><a href=\"{}\" title=\"{}\">Where it runs{}</a></span>",
                    esc_attr(&s.url(&format!("plugin-scope.php?plugin={}", p.slug))),
                    esc_attr(&sc.describe()),
                    if sc.is_everywhere() { String::new() } else { format!(": {}", esc_html(&sc.describe())) }
                ));
            }
            let mut err = app.plugins.error(&p.slug).map(|e| format!("<div class=\"notice notice-error\" style=\"margin:6px 0 0\"><p>{}</p></div>", esc_html(&e))).unwrap_or_default();
            let mem = &app.opt_json("rp_plugin_memory")[&p.slug];
            if let Some(n) = mem["restarts"].as_u64() {
                err.push_str(&format!(
                "<div class=\"notice notice-warning\" style=\"margin:6px 0 0\"><p>Restarted {n} time{} for using too much memory (last {} MB, limit {} MB). It probably leaks memory; ask the QA Tester agent to review it.</p></div>",
                if n == 1 { "" } else { "s" },
                mem["last_mb"],
                mem["limit_mb"]
            ));
            }
            if !active {
                if let Some((reason, error, _)) = crate::plugins::health::auto_off(app, &p.slug) {
                    err.push_str(&format!(
                        "<div class=\"notice notice-error\" style=\"margin:6px 0 0\"><p>{} Last error: <code>{}</code>. Fix the cause, then activate it again.</p></div>",
                        esc_html(&reason),
                        esc_html(&error)
                    ));
                }
            }
            for (hook, error, _, until, trips) in crate::plugins::health::notices(app, &p.slug) {
                let rest = if until > chrono::Utc::now().timestamp() { format!("resting, tries again {}", crate::cron::relative(until)) } else { "running again".to_string() };
                err.push_str(&format!(
                "<div class=\"notice notice-warning\" style=\"margin:6px 0 0\"><p>Background job <code>{}</code> failed 5 times in a row ({} time{} lately; {}). Last error: <code>{}</code></p></div>",
                esc_html(&hook),
                trips,
                if trips == 1 { "" } else { "s" },
                esc_html(&rest),
                esc_html(if error.is_empty() { "(none given)" } else { &error })
            ));
            }
            if !p.manifest.takes_over.is_empty() || !p.manifest.hands_out.is_empty() {
                let names = p.manifest.takes_over.iter().map(|n| format!("<code>{}</code>", esc_html(n))).collect::<Vec<_>>().join(", ");
                err.push_str(&format!(
                    "<div style=\"margin-top:4px;color:var(--rp-text-muted);font-size:var(--rp-text-sm)\">{}{}</div>",
                    if names.is_empty() { String::new() } else { format!("Drop-in for {names}: uses their settings, data and hooks. Their data stays when this plugin is removed.") },
                    if p.manifest.hands_out.is_empty() {
                        String::new()
                    } else {
                        format!(" Lets an add-on take over: {}.", p.manifest.hands_out.iter().map(|n| format!("<code>{}</code>", esc_html(n))).collect::<Vec<_>>().join(", "))
                    }
                ));
                for problem in app.plugins.takeover_problems(app, &p.slug) {
                    err.push_str(&format!("<div class=\"notice notice-warning\" style=\"margin:6px 0 0\"><p>{}</p></div>", esc_html(&problem)));
                }
            }
            let ignored = app.plugins.ignored(&p.slug);
            if !ignored.is_empty() {
                let items: String = ignored.iter().map(|w| format!("<li>{}</li>", esc_html(w))).collect();
                err.push_str(&format!("<div class=\"notice notice-warning\" style=\"margin:6px 0 0\"><p>Parts of this plugin were ignored when it started; each line says how to fix the plugin:</p><ul style=\"margin:0 0 6px 18px;list-style:disc\">{items}</ul></div>"));
            }
            if crate::plugins::process::runs_per_call(&p) {
                err.push_str("<div class=\"notice notice-warning\" style=\"margin:6px 0 0\"><p>Starts a new program on every call (often 10–50 ms each, on every page it hooks into). Faster: the sandboxed JavaScript or WebAssembly runtime, a PHP or Python plugin (kept running) or an HTTP service. Or limit it to the pages that need it (Where it runs).</p></div>");
            }
            let rt = if p.manifest.runtime.is_empty() { "stdio".to_string() } else { p.manifest.runtime.clone() };
            // A classic WordPress plugin: it runs as it does today (PHP SDK), with a way to migrate it.
            let wp_path = if p.dir.file_name().is_some_and(|n| n.to_string_lossy() == p.slug) { p.dir.clone() } else { p.dir.join(format!("{}.php", p.slug)) };
            if crate::wpmigrate::is_wordpress_plugin(&wp_path) && s.can("manage_options") {
                err.push_str(&format!("<div style=\"margin-top:4px\"><a href=\"{}\" style=\"font-size:var(--rp-text-sm);padding:1px 6px;border-radius:var(--rp-radius-pill);background:var(--rp-warning-tint);color:var(--rp-warning);text-decoration:none\">WordPress plugin</a> <span style=\"color:var(--rp-text-muted);font-size:var(--rp-text-sm)\">Runs through the PHP compatibility layer; Tools › Migrate from WordPress can rebuild what it does natively.</span></div>", esc_attr(&s.url("wp-migrate.php"))));
            }
            rows.push_str(&format!(
            "<tr class=\"{}{grouped}\" x-data=\"pluginRow('{slug}', {active_js}, '{tnonce}')\" :class=\"active ? 'active' : 'inactive'\" :aria-busy=\"busy\"><th class=\"check-column\"><input type=\"checkbox\" class=\"rp-pick\" value=\"{slug}\" aria-label=\"Select {pick_name}\"></th><td class=\"column-primary\" style=\"width:28%{indent}\"><strong>{}</strong><span class=\"plugin-runtime {rt}\">{rt}</span> <span class=\"plugin-runtime\" title=\"What this plugin may do through the site\" style=\"{perm_style}\">{perm}</span>{remote_badge}<div class=\"row-actions\" style=\"visibility:visible\">{}</div>{dep_note}<div class=\"ajax-error\" x-show=\"error\" x-text=\"error\" x-cloak></div></td><td><p style=\"margin:0 0 6px\">{}</p><div style=\"color:var(--rp-text-muted)\">Version {} | By {}{}</div>{err}</td></tr>",
            if active { "active" } else { "inactive" },
            esc_html(&p.manifest.name),
            acts.join(" | "),
            esc_html(&p.manifest.description),
            esc_html(&p.manifest.version),
            esc_html(&p.manifest.author),
            if p.manifest.plugin_uri.is_empty() { String::new() } else { format!(" | <a href=\"{}\">Visit plugin site</a>", esc_attr(&crate::util::esc_url(&p.manifest.plugin_uri))) },
            rt = esc_html(&rt),
            perm = esc_html(&crate::plugins::permissions::label(&p.manifest.permissions)),
            remote_badge = crate::plugins::remote::host_of(&p.manifest).filter(|_| crate::plugins::remote::is_remote(&p.manifest)).map(|h| format!(" <span class=\"plugin-runtime\" title=\"Runs on its vendor's service; receives what its permissions allow and visitor details\">runs on {}</span>", esc_html(&h))).unwrap_or_default(),
            perm_style = if crate::plugins::permissions::has(&p.manifest.permissions, "full") || p.manifest.permissions.is_none() { "background:var(--rp-warning-tint);color:var(--rp-warning)" } else { "background:var(--rp-success-tint);color:var(--rp-success)" },
            slug = esc_attr(&p.slug),
            active_js = active,
            tnonce = toggle_nonce,
            pick_name = esc_attr(&p.manifest.name),
            grouped = if in_group { " in-group" } else { "" },
            // Add-ons sit under the plugin they build on.
            indent = if in_group && members.first() != Some(&p.slug) { ";padding-inline-start:28px" } else { "" },
        ));
        }
    }
    if rows.is_empty() {
        rows = "<tr><td colspan=\"3\">No plugins found. Add a folder to <code>rp-content/plugins/</code>.</td></tr>".into();
    }
    let body = format!(
        r#"<div class="wrap"><h1>Plugins</h1>{add_new}<hr class="wp-header-end">{msg}<ul class="subsubsub"><li>All <span class="count">({})</span></li><li> | Active <span class="count">({active_n})</span></li><li> | Inactive <span class="count">({})</span></li></ul>
{bulk}<table class="wp-list-table" style="margin-top:12px"><thead><tr><td class="check-column"><input type="checkbox" id="rp-pick-all" aria-label="Select all plugins"></td><th class="column-primary">Plugin</th><th>Description</th></tr></thead><tbody>{rows}</tbody></table>
<div class="postbox" style="margin-top:20px"><h2 class="hndle">Write a plugin in any language</h2><div class="inside"><p>Each folder in <code>rp-content/plugins/</code> is a plugin. Three ways to run one:</p>
<ul style="list-style:disc;padding-left:20px"><li><b>WebAssembly</b> (<code>"runtime": "wasm"</code>) — compiled from Rust, C, Zig, AssemblyScript…; runs sandboxed inside the core.</li>
<li><b>Process</b> (<code>"runtime": "stdio"</code>) — PHP, Python, Node, Ruby or any program. Classic PHP plugins with a <code>Plugin Name:</code> header work as they are: <code>add_filter</code>, <code>add_action</code>, <code>add_shortcode</code>, <code>register_rest_route</code>, <code>register_post_type</code> and <code>add_menu_page</code> are provided.</li>
<li><b>HTTP service</b> (<code>"runtime": "http"</code>) — a long-running server in any language, external (<code>url</code>) or started by the core (<code>serve</code>).</li></ul>
<p>The protocol and SDKs for PHP, JavaScript, Python and Rust are in the <code>sdk/</code> folder next to <code>rp-config.toml</code>.</p></div></div></div>"#,
        list.len(),
        list.len() - active_n,
        bulk = if s.can("manage_options") {
            format!(
                "<div class=\"tablenav top\" style=\"margin-top:10px\"><button type=\"button\" class=\"button\" id=\"rp-download-picked\" disabled>Download selected</button> <span class=\"description\" id=\"rp-picked-note\">Tick plugins to download them as one <code>.package.zip</code> that installs them together on another site.</span></div>\
<script>(function(){{var base={base};function picked(){{return Array.prototype.slice.call(document.querySelectorAll('.rp-pick:checked')).map(function(c){{return c.value}})}}\
function sync(){{var n=picked().length,b=document.getElementById('rp-download-picked');b.disabled=!n;b.textContent=n?'Download selected ('+n+')':'Download selected'}}\
document.addEventListener('change',function(e){{var t=e.target;if(t.id==='rp-pick-all')document.querySelectorAll('.rp-pick,.rp-pick-group').forEach(function(c){{c.checked=t.checked}});\
else if(t.classList.contains('rp-pick-group'))t.dataset.slugs.split(',').forEach(function(sl){{var c=document.querySelector('.rp-pick[value=\"'+CSS.escape(sl)+'\"]');if(c)c.checked=t.checked}});sync()}});\
document.addEventListener('click',function(e){{if(e.target.id==='rp-download-picked'){{var l=picked();if(l.length)location.href=base+'&slugs='+encodeURIComponent(l.join(','))}}}});}})();</script>",
                base = serde_json::to_string(&super::packages::export_url(s, "package", "")).unwrap_or_default().replace("</", "<\\/")
            )
        } else {
            String::new()
        },
        add_new = if s.can("install_plugins") && !app.cfg.disallow_file_mods {
            format!(
                " <a href=\"{}\" class=\"page-title-action\">Add New Plugin</a> <a href=\"{}\" class=\"page-title-action\">Export all</a>",
                esc_attr(&s.url("plugin-install.php")),
                esc_attr(&super::packages::export_url(s, "plugins", ""))
            )
        } else {
            String::new()
        },
    );
    page(s, "Plugins", "plugins.php", &body)
}

/// plugin-install.php — upload a plugin (.zip or .php) and optionally activate it.
pub fn plugin_install(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("install_plugins") {
        return die_forbidden(app);
    }
    if app.cfg.disallow_file_mods {
        return page(
            s,
            "Add Plugins",
            "plugin-install.php",
            &format!(
                "<div class=\"wrap\"><h1>Add Plugins</h1>{}</div>",
                notice("warning", "Installing plugins is turned off on this site (<code>disallow_file_mods</code> in <code>rp-config.toml</code>).")
            ),
        );
    }
    let mut msg = String::new();
    let current = super::directory_screen::current_tab(s);
    let upload_tab = current == "upload";
    if current == "publish" {
        return super::directory_publish_screen::screen(s, "plugin", "plugin-install.php");
    }
    if let Some(m) = super::directory_screen::handle_post(s, "plugin") {
        msg = m;
    } else if s.req.is_post() {
        if !s.check("plugin-upload") {
            return expired(app);
        }
        match s.req.files.iter().find(|f| f.field == "pluginzip") {
            None => msg = notice("error", "Please choose a plugin file to upload."),
            Some(f) if crate::plugins::installer::is_package(&f.filename, &f.data) => match app.plugins.install_package(app, &f.data, s.req.post.has("replace")) {
                Err(e) => msg = notice("error", &format!("<strong>Installation failed:</strong> {}", esc_html(&e))),
                Ok((list, was_active)) => {
                    let names: Vec<String> = list.iter().map(|i| format!("{} ({})", i.name, i.signed_label())).collect();
                    msg.push_str(&notice("success", &format!("Package installed: {}.", esc_html(&names.join(", ")))));
                    for w in list.iter().filter_map(|i| i.warning.as_ref()) {
                        msg.push_str(&notice("warning", &esc_html(w)));
                    }
                    let (on, errors) = crate::plugins::installer::activate_package(app, &list, &was_active, s.req.post.has("activate"));
                    if !on.is_empty() {
                        msg.push_str(&notice("success", &format!("Active: {}.", esc_html(&on.join(", ")))));
                    }
                    for e in errors {
                        msg.push_str(&notice("error", &format!("Could not be activated: {}", esc_html(&e))));
                    }
                }
            },
            Some(f) => match app.plugins.install_upload(app, &f.filename, &f.data, s.req.post.has("replace")) {
                Err(e) => msg = notice("error", &format!("<strong>Installation failed:</strong> {}", esc_html(&e))),
                Ok(done) => {
                    msg.push_str(&notice(
                        "success",
                        &format!("Plugin “{}” {} successfully. {}.", esc_html(&done.name), if done.replaced { "updated" } else { "installed" }, esc_html(&done.signed_label())),
                    ));
                    if let Some(w) = &done.warning {
                        msg.push_str(&notice("warning", &esc_html(w)));
                    }
                    if s.req.post.has("activate") {
                        msg.push_str(&match app.plugins.activate(app, &done.slug) {
                            Ok(()) => notice("success", "Plugin activated."),
                            Err(e) => notice("error", &format!("The plugin was installed but could not be activated: {}", esc_html(&e))),
                        });
                    } else {
                        msg.push_str(&format!(
                            "<p><a class=\"button button-primary\" href=\"{}\">Activate Plugin</a> <a class=\"button\" href=\"{}\">Go to Plugins</a></p>",
                            esc_attr(&s.action_url(&format!("plugins.php?action=activate&plugin={}", done.slug), &format!("activate-plugin_{}", done.slug))),
                            esc_attr(&s.url("plugins.php"))
                        ));
                    }
                }
            },
        }
    }
    let tabs = super::directory_screen::tabs(s, "plugin-install.php", current);
    if !upload_tab {
        return page(
            s,
            "Add Plugins",
            "plugin-install.php",
            &format!(
                "<div class=\"wrap\"><h1>Add Plugins</h1> <a href=\"{}\" class=\"page-title-action\">Installed Plugins</a><hr class=\"wp-header-end\">{tabs}{msg}{}</div>",
                esc_attr(&s.url("plugins.php")),
                super::directory_screen::browse(s, "plugin", "plugin-install.php")
            ),
        );
    }
    let body = format!(
        r#"<div class="wrap"><h1>Add Plugins</h1> <a href="{back}" class="page-title-action">Installed Plugins</a><hr class="wp-header-end">{tabs}{msg}
<div class="upload-ui"><h2 style="font-weight:400;margin-top:0">Upload Plugin</h2><p>If you have a plugin in a .zip format (or a single .php plugin file), you may install it by uploading it here. A <code>.package.zip</code> (several plugins, e.g. downloaded with “Download selected” on the Plugins screen) installs them all together, each checked first.</p>
<form method="post" enctype="multipart/form-data" style="display:inline-flex;flex-direction:column;gap:12px;align-items:center" x-data="pluginUploader('{ajax_nonce}')" @submit.prevent="send()">{nonce}
<input type="file" name="pluginzip" accept=".zip,.php,application/zip" required aria-label="Plugin file" @change="choose($event)">
<label><input type="checkbox" name="activate" value="1" checked x-model="activate"> Activate after installing</label>
<label><input type="checkbox" name="replace" value="1" x-model="replace"> Replace existing plugins with the uploaded versions</label>
<button class="button button-primary" :disabled="state === 'uploading'"><span x-show="state !== 'uploading'">Install Now</span><span x-show="state === 'uploading'" x-cloak>Installing…</span></button>
<div class="progress progress-wide" x-show="state === 'uploading'" x-cloak><div class="progress-bar" :style="'width:' + progress + '%'"></div></div>
<div class="notice notice-success" x-show="state === 'done'" x-cloak style="text-align:left"><p x-text="message"></p><p><a class="button" :href="result && result.plugins_url">Go to Plugins</a></p></div>
<div class="notice notice-warning" x-show="warning" x-cloak style="text-align:left"><p x-text="warning"></p></div>
<div class="notice notice-error" x-show="state === 'error'" x-cloak style="text-align:left"><p><strong>Installation failed:</strong> <span x-text="message"></span></p></div>
</form></div>
<div class="postbox"><h2 class="hndle">What can be installed</h2><div class="inside">
<ul style="list-style:disc;padding-left:20px">
<li><b>RustPress plugins</b> in any language: a folder with a <code>plugin.json</code> (WebAssembly, a program such as Python or Node, or an HTTP service).</li>
<li><b>PHP plugins</b> written the classic way with a <code>Plugin Name:</code> header, using filters, actions, shortcodes, settings, REST routes and content types.</li>
<li><b>Not supported:</b> large WordPress plugins built on WordPress internals, such as WooCommerce, Yoast or Elementor. They install, but won't activate.</li></ul>
<p>Plugins run with the site’s full trust. Only install plugins from people you trust.</p></div></div></div>"#,
        back = esc_attr(&s.url("plugins.php")),
        nonce = s.nonce_field("plugin-upload"),
        ajax_nonce = s.nonce("plugin-upload"),
    );
    page(s, "Add Plugins", "plugin-install.php", &body)
}

/// A setting that holds an image from the media library (the media dialog: choose or upload).
fn image_row(s: &Screen, key: &str, label: &str, desc: &str) -> String {
    let app = s.app;
    let id = app.opt_i64(key, 0);
    let warn = if key == "site_icon" {
        crate::siteicon::error(app).map(|e| format!("<p class=\"description\" style=\"color:var(--rp-error)\">This image can't be used as the icon: {}</p>", esc_html(&e))).unwrap_or_default()
    } else {
        String::new()
    };
    format!(
        r#"<tr><th><label for="{key}">{label}</label></th><td>{field}<p class="description">{desc}</p>{warn}</td></tr>"#,
        field = crate::media::field_html(app, key, key, id.max(0), "image", label),
    )
}

/// admin.php?page=… — a screen rendered by a plugin.
pub fn plugin_page(s: &Screen) -> Resp {
    let app = s.app;
    let slug = s.req.get.str("page");
    let Some(p) = app.registry.read().admin_pages.iter().find(|x| x.slug == slug).cloned() else {
        return crate::login::die(app, "Not found", "<p>Sorry, you are not allowed to access this page.</p>", 404);
    };
    if !s.can(&p.capability) {
        return die_forbidden(app);
    }
    if s.req.is_post() && !s.check(&format!("plugin-page_{slug}")) {
        return expired(app);
    }
    // A settings screen the core draws: sections of fields, each saved as an option.
    if !p.settings.is_empty() {
        let mut msg = String::new();
        if s.req.is_post() {
            match crate::fields::collect_settings(app, &p.settings, &s.req.post) {
                Ok(values) => {
                    for (k, v) in &values {
                        if v.is_empty() {
                            app.delete_option(k);
                        } else {
                            app.update_option(k, v);
                        }
                    }
                    let saved: serde_json::Map<String, serde_json::Value> = values.into_iter().map(|(k, v)| (k, json!(v))).collect();
                    crate::hooks::do_action(app, "rp_settings_saved", &[json!(slug), serde_json::Value::Object(saved)]);
                    msg = notice("success", "Settings saved.");
                }
                Err(errors) => msg = notice("error", &format!("<p>Nothing was saved. Please fix:</p><ul>{}</ul>", errors.iter().map(|e| format!("<li>{}</li>", esc_html(e))).collect::<String>())),
            }
        }
        let body = format!(
            "<div class=\"wrap\"><h1>{}</h1><hr class=\"wp-header-end\">{msg}{}<form method=\"post\" class=\"rp-settings\">{}{}<p class=\"submit\"><button type=\"submit\" class=\"button button-primary\">Save Changes</button></p></form></div>",
            esc_html(&p.title),
            if p.description.is_empty() { String::new() } else { format!("<p style=\"max-width:760px\">{}</p>", esc_html(&p.description)) },
            s.nonce_field(&format!("plugin-page_{slug}")),
            crate::fields::render_settings(app, &p.settings)
        );
        return page(s, &p.title, &format!("admin.php?page={slug}"), &body);
    }
    let args = json!({
        "method": s.req.method,
        "get": s.req.get.0.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>(),
        "post": s.req.post.0.iter().filter(|(k, _)| k != "_wpnonce").map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>(),
    });
    let html = match app.plugins.call(app, &p.source, "admin_page", &slug, &[args]) {
        Ok(r) => r.output.or_else(|| r.result.and_then(|v| v.as_str().map(String::from))).unwrap_or_default(),
        Err(e) => notice("error", &format!("The plugin failed to render this page: {}", esc_html(&e))),
    };
    // Without the "admin" permission a plugin's screen is plain HTML and forms: no scripts.
    let html = if crate::plugins::plugin_has(app, &p.source, "admin") { html } else { crate::util::kses_admin_page(&html) };
    // Forms printed by the plugin get a nonce so the core can check them.
    let html = html.replace("</form>", &format!("{}</form>", s.nonce_field(&format!("plugin-page_{slug}"))));
    // Settings API forms post to options.php: they come back to this screen, where the plugin
    // saves its own registered settings (see the PHP SDK's __wprs_save_settings).
    let here = esc_attr(&s.url(&format!("admin.php?page={slug}")));
    let html = ["action=\"options.php\"", "action='options.php'", &format!("action=\"{}\"", esc_attr(&s.url("options.php"))), &format!("action=\"{}\"", s.url("options.php"))]
        .iter()
        .fold(html, |h, from| h.replace(from, &format!("action=\"{here}\"")));
    if p.fullscreen {
        return super::bare_page(s, &p.title, &format!("admin.php?page={slug}"), &html);
    }
    page(s, &p.title, &format!("admin.php?page={slug}"), &html)
}

// ------------------------------------------------------------------ settings

/// After the site address changed: offer to count and update links to the old one. Nothing
/// is counted here (a full scan on every visit would be slow on big sites): "Count links" does it.
fn address_links_notice(s: &Screen, file: &str) -> String {
    let moves = crate::search_replace::pending(s.app);
    if moves.is_empty() {
        return String::new();
    }
    let olds: Vec<String> = moves.iter().map(|(o, _)| format!("<code>{}</code>", esc_html(o))).collect();
    let new = moves.last().map(|(_, n)| n.as_str()).unwrap_or("");
    format!(
        "<div class=\"notice notice-warning\"><p>The site address changed. Your content may still link to the old address {}. Update those links to <code>{}</code>? Back up the database first: this changes posts, pages, builder layouts, menus and settings at once. Plugins' own tables aren't changed.</p><form method=\"post\" action=\"{}\">{}<p><button class=\"button\" name=\"rp_address_links\" value=\"count\">Count links</button> <button class=\"button button-primary\" name=\"rp_address_links\" value=\"update\">Update links</button> <button class=\"button\" name=\"rp_address_links\" value=\"dismiss\">Dismiss</button></p></form></div>",
        olds.join(", "),
        esc_html(new),
        esc_attr(&s.url(file)),
        s.nonce_field("rp-address-links")
    )
}

pub fn settings(s: &Screen, file: &str) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let section = if file == "options.php" { s.req.param("option_page") } else { file.trim_start_matches("options-").trim_end_matches(".php").to_string() };
    let fields: &[&str] = match section.as_str() {
        "general" => &[
            "blogname",
            "blogdescription",
            "site_icon",
            "site_logo",
            "siteurl",
            "home",
            "admin_email",
            "users_can_register",
            "default_role",
            "WPLANG",
            "gmt_offset",
            "date_format",
            "time_format",
            "start_of_week",
            "rp_csrf_except",
            "rp_pwa",
            "rp_pwa_color",
            crate::pwa::PATHS_OPTION,
        ],
        "writing" => &["default_category", "default_post_format"],
        "reading" => &["show_on_front", "page_on_front", "page_for_posts", "posts_per_page", "posts_per_rss", "rss_use_excerpt", "blog_public", "rp_speculation"],
        "discussion" => &[
            "default_comment_status",
            "default_ping_status",
            "require_name_email",
            "comment_registration",
            "close_comments_for_old_posts",
            "close_comments_days_old",
            "thread_comments",
            "thread_comments_depth",
            "comment_moderation",
            "comment_previously_approved",
            "show_avatars",
        ],
        "media" => &[
            "uploads_use_yearmonth_folders",
            "thumbnail_size_w",
            "thumbnail_size_h",
            "medium_size_w",
            "medium_size_h",
            "large_size_w",
            "large_size_h",
            crate::webp::ON,
            crate::webp::QUALITY,
            crate::webp::KEEP,
        ],
        "permalink" => &["permalink_structure", "category_base", "tag_base"],
        _ => return Resp::redirect(&s.url("options-general.php")),
    };
    let checkboxes = [
        "rp_pwa",
        "users_can_register",
        "rss_use_excerpt",
        "require_name_email",
        "comment_registration",
        "close_comments_for_old_posts",
        "thread_comments",
        "comment_moderation",
        "comment_previously_approved",
        "show_avatars",
        "uploads_use_yearmonth_folders",
        crate::webp::ON,
        crate::webp::KEEP,
    ];
    let mut msg = String::new();
    if s.req.is_post() && section == "general" && s.req.post.has("rp_address_links") {
        // The notice below: update links to the old site address, or dismiss it. The addresses
        // come from what the site recorded when its address changed, never from the form.
        if !s.check("rp-address-links") {
            return expired(app);
        }
        let moves = crate::search_replace::pending(app);
        let action = s.req.post.str("rp_address_links");
        if (action == "update" || action == "count") && !moves.is_empty() {
            let dry = action == "count";
            msg = match crate::search_replace::run(app, &crate::search_replace::Replacer::addresses(&moves), dry) {
                Ok(r) => {
                    let mut extra = String::new();
                    if !r.skipped.is_empty() {
                        extra.push_str(&format!(" {} stored values can't be read safely and are left as they are.", r.skipped.len()));
                    }
                    if r.changed_meanwhile > 0 {
                        extra.push_str(&format!(" {} were edited while this ran and were left as they are now: update again to include them.", r.changed_meanwhile));
                    }
                    if dry {
                        notice("info", &format!("Links to the old address: {}.{extra}", r.summary()))
                    } else {
                        if r.changed_meanwhile == 0 {
                            crate::search_replace::clear_pending(app);
                        }
                        notice("success", &format!("Links updated: {}.{extra}", r.summary()))
                    }
                }
                Err(e) => notice("error", &format!("Links weren't {}: {}", if dry { "counted" } else { "updated" }, esc_html(&e))),
            };
        } else if action == "dismiss" {
            crate::search_replace::clear_pending(app);
        }
    } else if s.req.is_post() {
        if !s.check(&format!("{section}-options")) {
            return expired(app);
        }
        for f in fields {
            if checkboxes.contains(f) {
                app.update_option(f, if s.req.post.has(f) { "1" } else { "0" });
            } else if *f == "default_comment_status" || *f == "default_ping_status" {
                app.update_option(f, if s.req.post.has(f) { "open" } else { "closed" });
            } else if *f == "blog_public" {
                app.update_option(f, if s.req.post.has(f) { "0" } else { "1" });
            } else if *f == "permalink_structure" {
                let choice = s.req.post.str("selection");
                let v = if choice == "custom" { s.req.post.str("permalink_structure") } else { choice };
                let v = if v.is_empty() || v.starts_with('/') { v } else { format!("/{v}") };
                app.update_option(f, &v);
            } else if *f == "WPLANG" {
                let v = crate::i18n::clean(&s.req.post.str(f)).filter(|l| crate::i18n::available(app).iter().any(|(x, _)| x == l)).unwrap_or_else(|| "en_US".into());
                app.update_option(f, if v == "en_US" { "" } else { &v });
            } else if *f == "rp_speculation" {
                let v = s.req.post.str(f);
                app.update_option(f, if v == "off" || v == "conservative" { &v } else { "moderate" });
            } else if *f == crate::webp::QUALITY {
                let q = s.req.post.i64(f);
                app.update_option(f, &(if (1..=100).contains(&q) { q } else { 82 }).to_string());
            } else if *f == crate::pwa::PATHS_OPTION {
                let v: Vec<String> = s.req.post.str(f).lines().map(|l| l.trim().to_string()).filter(|l| crate::pwa::keepable_path(l)).take(50).collect();
                app.update_option(f, &v.join("\n"));
            } else if *f == "rp_pwa_color" {
                let v = s.req.post.str(f).trim().to_ascii_lowercase();
                app.update_option(f, if crate::pwa::valid_color(&v) { &v } else { "" });
            } else if *f == "rp_csrf_except" {
                // Paths only, one per line (a trailing * matches the rest).
                let v: Vec<String> = s.req.post.str(f).lines().map(|l| l.trim().to_string()).filter(|l| l.starts_with('/') && l.len() <= 200 && !l.contains(char::is_whitespace)).take(50).collect();
                app.update_option(f, &v.join("\n"));
            } else if *f == "site_icon" || *f == "site_logo" {
                // An image from the media library (0: none).
                let id = s.req.post.i64(f).max(0);
                let ok = id == 0 || app.get_post(id).is_some_and(|p| p.post_type == "attachment" && p.mime_type.starts_with("image/"));
                if !ok {
                    msg = notice("error", "Choose an image from the media library.");
                    continue;
                }
                let changed = app.opt_i64(f, 0) != id;
                app.update_option(f, &id.to_string());
                if *f == "site_icon" && changed {
                    if let Err(e) = crate::siteicon::generate(app) {
                        msg = notice("error", &format!("Settings saved, but the site icon can't be used: {}", esc_html(&e)));
                    }
                }
            } else if s.req.post.has(f) {
                let v = s.req.post.str(f);
                if *f == "admin_email" && !util::is_email(&v) {
                    msg = notice("error", "The email address entered did not appear to be a valid email address.");
                    continue;
                }
                app.update_option(f, v.trim());
            }
        }
        if section == "permalink" {
            // Bases of the content types and taxonomies plugins add.
            let wanted: Vec<(String, String)> = s.req.post.0.iter().filter_map(|(k, v)| Some((k.strip_prefix("rp_base[")?.strip_suffix(']')?.to_string(), v.clone()))).collect();
            let errors = crate::permalinks::save(app, &wanted);
            if !errors.is_empty() {
                msg = notice("error", &errors.iter().map(|e| esc_html(e)).collect::<Vec<_>>().join("<br>"));
            }
        }
        if section == "media" && s.req.post.has("rp_webp_convert") && msg.is_empty() {
            msg = match crate::webp::start_bulk(app) {
                Ok(()) => notice("success", "Settings saved. Existing JPEG and PNG images are being converted to WebP in the background."),
                Err(e) => notice("error", &format!("Settings saved, but the conversion can't start: {}", esc_html(&e))),
            };
        }
        if msg.is_empty() {
            msg = notice("success", if section == "permalink" { "Permalink structure updated." } else { "Settings saved." });
        }
    }
    let o = |k: &str| esc_attr(&app.opt(k));
    let chk = |k: &str| if app.opt_bool(k) { " checked" } else { "" };
    let text = |k: &str, label: &str, desc: &str| {
        format!(
            "<tr><th><label for=\"{k}\">{label}</label></th><td><input name=\"{k}\" id=\"{k}\" type=\"text\" class=\"regular-text\" value=\"{}\">{}</td></tr>",
            o(k),
            if desc.is_empty() { String::new() } else { format!("<p class=\"description\">{desc}</p>") }
        )
    };
    let num = |k: &str, label: &str, suffix: &str| {
        format!("<tr><th><label for=\"{k}\">{label}</label></th><td><input name=\"{k}\" id=\"{k}\" type=\"number\" class=\"small-text\" value=\"{}\"> {suffix}</td></tr>", o(k))
    };
    let check = |k: &str, label: &str, desc: &str| format!("<tr><th>{label}</th><td><label><input name=\"{k}\" type=\"checkbox\" value=\"1\"{}> {desc}</label></td></tr>", chk(k));
    let pages_select = |k: &str| {
        let (pages, _) = app.query_posts(&PostQuery { post_type: vec!["page".into()], per_page: -1, orderby: "title".into(), order: "ASC".into(), ..Default::default() });
        let cur = app.opt_i64(k, 0);
        format!(
            "<select name=\"{k}\" id=\"{k}\"><option value=\"0\">— Select —</option>{}</select>",
            pages.iter().map(|p| format!("<option value=\"{}\"{}>{}</option>", p.id, if p.id == cur { " selected" } else { "" }, esc_html(&p.title))).collect::<String>()
        )
    };
    let (title, rows) = match section.as_str() {
        "general" => {
            let now = util::now_local(app.gmt_offset());
            let date_radios: String = ["F j, Y", "Y-m-d", "m/d/Y", "d/m/Y"].iter().map(|f| format!("<label style=\"display:block\"><input type=\"radio\" name=\"date_format\" value=\"{f}\"{}> {} <code>{f}</code></label>", if app.opt("date_format") == *f { " checked" } else { "" }, util::php_date(f, &now))).collect();
            let time_radios: String = ["g:i a", "g:i A", "H:i"].iter().map(|f| format!("<label style=\"display:block\"><input type=\"radio\" name=\"time_format\" value=\"{f}\"{}> {} <code>{f}</code></label>", if app.opt("time_format") == *f { " checked" } else { "" }, util::php_date(f, &now))).collect();
            // Whole and half hours, and the quarter hours in use (Nepal +5:45, Chatham +12:45…).
            let cur_off = app.gmt_offset();
            let offsets: String = (-48..=56)
                .map(|q| q as f64 / 4.0)
                .filter(|h| h.fract() == 0.0 || h.fract().abs() == 0.5 || [5.75, 8.75, 12.75].contains(h))
                .map(|h| {
                    let mins = (h.abs() * 60.0).round() as i64;
                    let label = format!("UTC{}{}{}", if h < 0.0 { "-" } else { "+" }, mins / 60, if mins % 60 == 0 { String::new() } else { format!(":{:02}", mins % 60) });
                    let value = if h.fract() == 0.0 { format!("{}", h as i64) } else { format!("{h}") };
                    format!("<option value=\"{value}\"{}>{label}</option>", if (cur_off - h).abs() < 0.001 { " selected" } else { "" })
                })
                .collect();
            let days: String = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"].iter().enumerate().map(|(i, d)| format!("<option value=\"{i}\"{}>{d}</option>", if app.opt("start_of_week") == i.to_string() { " selected" } else { "" })).collect();
            (
                "General Settings",
                [
                    text("blogname", "Site Title", ""),
                    text("blogdescription", "Tagline", "In a few words, explain what this site is about."),
                    image_row(s, "site_icon", "Site Icon", "The browser tab icon, the home-screen icon on phones and the icon search results show. A square image of at least 512 × 512 pixels (PNG or SVG); RustPress makes every size from it."),
                    image_row(s, "site_logo", "Site Logo", "Your logo, for themes that show one (available to themes as <code>site.logo</code>)."),
                    format!(
                        "<tr><th>App</th><td><label><input type=\"checkbox\" name=\"rp_pwa\" value=\"1\"{}> Installable app</label><p class=\"description\">Visitors can add the site to their home screen and open it like an app (with the Site Icon), and pages they opened still work offline. The home page, published pages and the 10 newest posts are ready offline from the first visit. Signed-in pages and the admin are never kept.</p><p><label>App colour <input type=\"color\" name=\"rp_pwa_color\" value=\"{}\"></label></p><p><label for=\"rp_pwa_offline\">Also keep offline (one path per line, e.g. <code>/menu</code>)</label><br><textarea name=\"rp_pwa_offline\" id=\"rp_pwa_offline\" rows=\"3\" class=\"large-text code\">{}</textarea></p></td></tr>",
                        if crate::pwa::enabled(app) { " checked" } else { "" },
                        esc_attr(&crate::pwa::color(app)),
                        esc_html(&app.opt(crate::pwa::PATHS_OPTION))
                    ),
                    text("siteurl", "Software Address (URL)", ""),
                    text("home", "Site Address (URL)", "Enter the address here if you want your site home page to be different from the software’s address."),
                    text("admin_email", "Administration Email Address", "This address is used for admin purposes."),
                    check("users_can_register", "Membership", "Anyone can register"),
                    format!("<tr><th><label for=\"default_role\">New User Default Role</label></th><td><select name=\"default_role\" id=\"default_role\">{}</select></td></tr>", role_select(s, &app.opt("default_role"))),
                    language_row("WPLANG", "Site Language", &crate::i18n::site_locale(app), None, &crate::i18n::available(app), "The language of the site and, unless a user picks their own, the admin. Arabic, Hebrew, Persian, Urdu and other right-to-left languages turn the layout right to left. Translations come from language packs (any plugin or theme with a <code>languages/</code> folder, or <code>rp-content/languages/</code>)."),
                    format!("<tr><th><label for=\"gmt_offset\">Timezone</label></th><td><select name=\"gmt_offset\" id=\"gmt_offset\">{offsets}</select><p class=\"description\">Universal time is <code>{}</code>. Local time is <code>{}</code>.</p></td></tr>", util::mysql(&util::now_gmt()), util::mysql(&now)),
                    format!("<tr><th>Date Format</th><td>{date_radios}</td></tr>"),
                    format!("<tr><th>Time Format</th><td>{time_radios}</td></tr>"),
                    format!("<tr><th><label for=\"start_of_week\">Week Starts On</label></th><td><select name=\"start_of_week\" id=\"start_of_week\">{days}</select></td></tr>"),
                    format!("<tr><th><label for=\"rp_csrf_except\">Accept posts from other sites</label></th><td><textarea name=\"rp_csrf_except\" id=\"rp_csrf_except\" rows=\"3\" class=\"large-text code\" placeholder=\"/checkout/return&#10;/webhooks/*\">{}</textarea><p class=\"description\">Forms and requests that change something must come from this site, or they are refused (419 Page Expired), so other sites can't act in your visitors' name. List addresses that must accept them anyway, one per line (<code>*</code> at the end matches the rest), such as a payment page that posts back through the visitor's browser. Webhooks from other servers carry no cookies and need no entry.</p></td></tr>", esc_html(&app.opt("rp_csrf_except"))),
                ]
                .concat(),
            )
        }
        "writing" => {
            let cats: String = app.terms_tree("category").iter().map(|(d, t)| format!("<option value=\"{}\"{}>{}{}</option>", t.term_id, if t.term_id == app.opt_i64("default_category", 1) { " selected" } else { "" }, "&nbsp;&nbsp;".repeat(*d), esc_html(&t.name))).collect();
            ("Writing Settings", format!("<tr><th><label for=\"default_category\">Default Post Category</label></th><td><select name=\"default_category\" id=\"default_category\">{cats}</select></td></tr><tr><th><label for=\"default_post_format\">Default Post Format</label></th><td><select name=\"default_post_format\" id=\"default_post_format\"><option value=\"0\">Standard</option></select></td></tr>"))
        }
        "reading" => (
            "Reading Settings",
            [
                format!(
                    "<tr><th>Your homepage displays</th><td><label style=\"display:block\"><input type=\"radio\" name=\"show_on_front\" value=\"posts\"{}> Your latest posts</label><label style=\"display:block\"><input type=\"radio\" name=\"show_on_front\" value=\"page\"{}> A static page (select below)</label><p><label for=\"page_on_front\">Homepage:</label> {}</p><p><label for=\"page_for_posts\">Posts page:</label> {}</p></td></tr>",
                    if app.opt("show_on_front") != "page" { " checked" } else { "" },
                    if app.opt("show_on_front") == "page" { " checked" } else { "" },
                    pages_select("page_on_front"),
                    pages_select("page_for_posts")
                ),
                num("posts_per_page", "Blog pages show at most", "posts"),
                num("posts_per_rss", "Syndication feeds show the most recent", "items"),
                check("rss_use_excerpt", "For each post in a feed, include", "Excerpt only (instead of full text)"),
                format!("<tr><th>Search engine visibility</th><td><label><input name=\"blog_public\" type=\"checkbox\" value=\"0\"{}> Discourage search engines from indexing this site</label></td></tr>", if app.opt("blog_public") == "0" { " checked" } else { "" }),
                {
                    let m = crate::speculation::mode(app);
                    let opt = |v: &str, label: &str| format!("<option value=\"{v}\"{}>{label}</option>", if m == v { " selected" } else { "" });
                    format!(
                        "<tr><th><label for=\"rp_speculation\">Load pages ahead</label></th><td><select name=\"rp_speculation\" id=\"rp_speculation\">{}{}{}</select><p class=\"description\">Visitors' browsers fetch a page when the pointer rests on its link, so it opens at once. Only the page itself, only for visitors who aren't signed in; nothing runs before they click.</p></td></tr>",
                        opt("moderate", "On hover (recommended)"),
                        opt("conservative", "On click"),
                        opt("off", "Off")
                    )
                },
            ]
            .concat(),
        ),
        "discussion" => (
            "Discussion Settings",
            [
                format!(
                    "<tr><th>Default post settings</th><td><label style=\"display:block\"><input name=\"default_ping_status\" type=\"checkbox\" value=\"open\"{}> Allow link notifications from other blogs (pingbacks and trackbacks)</label><label style=\"display:block\"><input name=\"default_comment_status\" type=\"checkbox\" value=\"open\"{}> Allow people to submit comments on new posts</label></td></tr>",
                    if app.opt("default_ping_status") == "open" { " checked" } else { "" },
                    if app.opt("default_comment_status") == "open" { " checked" } else { "" }
                ),
                check("require_name_email", "Other comment settings", "Comment author must fill out name and email"),
                check("comment_registration", "", "Users must be registered and logged in to comment"),
                check("close_comments_for_old_posts", "", "Automatically close comments on old posts"),
                num("close_comments_days_old", "", "days old"),
                check("thread_comments", "", "Enable threaded (nested) comments"),
                num("thread_comments_depth", "", "levels deep"),
                check("comment_moderation", "Before a comment appears", "Comment must be manually approved"),
                check("comment_previously_approved", "", "Comment author must have a previously approved comment"),
                check("show_avatars", "Avatars", "Show Avatars"),
            ]
            .concat(),
        ),
        "media" => (
            "Media Settings",
            [
                num("thumbnail_size_w", "Thumbnail width", "px"),
                num("thumbnail_size_h", "Thumbnail height", "px"),
                num("medium_size_w", "Medium max width", "px"),
                num("medium_size_h", "Medium max height", "px"),
                num("large_size_w", "Large max width", "px"),
                num("large_size_h", "Large max height", "px"),
                check("uploads_use_yearmonth_folders", "Uploading Files", "Organize my uploads into month- and year-based folders"),
                check(crate::webp::ON, "WebP", "Save uploaded JPEG and PNG images as WebP (smaller files, same look; kept as they are when WebP wouldn't be smaller)"),
                format!(
                    "<tr><th><label for=\"{q}\">WebP quality</label></th><td><input name=\"{q}\" id=\"{q}\" type=\"number\" min=\"1\" max=\"100\" class=\"small-text\" value=\"{}\"> <span class=\"description\">1–100; 82 looks the same as the original for photos.</span></td></tr>",
                    crate::webp::quality(app) as i64,
                    q = crate::webp::QUALITY
                ),
                check(crate::webp::KEEP, "", "Keep the original file too (otherwise it's deleted once the WebP is saved)"),
                webp_bulk_row(app),
            ]
            .concat(),
        ),
        _ => {
            let cur = app.opt("permalink_structure");
            let home = app.home_url("").trim_end_matches('/').to_string();
            let opts = [
                ("", "Plain", format!("{home}/?p=123")),
                ("/%year%/%monthnum%/%day%/%postname%/", "Day and name", format!("{home}/2026/11/29/sample-post/")),
                ("/%year%/%monthnum%/%postname%/", "Month and name", format!("{home}/2026/11/sample-post/")),
                ("/archives/%post_id%", "Numeric", format!("{home}/archives/123")),
                ("/%postname%/", "Post name", format!("{home}/sample-post/")),
            ];
            let is_custom = !opts.iter().any(|(v, _, _)| *v == cur);
            let radios: String = opts.iter().map(|(v, l, ex)| format!("<label style=\"display:block;margin:6px 0\"><input type=\"radio\" name=\"selection\" value=\"{v}\"{}> <b>{l}</b> <code>{}</code></label>", if cur == *v { " checked" } else { "" }, esc_html(ex))).collect();
            (
                "Permalink Settings",
                [
                    format!(
                        "<tr><th>Permalink structure</th><td>{radios}<label style=\"display:block;margin:6px 0\"><input type=\"radio\" name=\"selection\" value=\"custom\" id=\"rp-pl-custom\"{}> <b>Custom Structure</b></label><input name=\"permalink_structure\" id=\"rp-pl-struct\" type=\"text\" class=\"regular-text code\" value=\"{}\"><div style=\"margin:8px 0\"><span class=\"description\" style=\"display:block;margin-bottom:4px\">Available tags:</span><button type=\"button\" class=\"button button-small\" data-tag=\"%year%\" style=\"margin:0 4px 4px 0\">%year%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%monthnum%\" style=\"margin:0 4px 4px 0\">%monthnum%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%day%\" style=\"margin:0 4px 4px 0\">%day%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%hour%\" style=\"margin:0 4px 4px 0\">%hour%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%minute%\" style=\"margin:0 4px 4px 0\">%minute%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%second%\" style=\"margin:0 4px 4px 0\">%second%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%post_id%\" style=\"margin:0 4px 4px 0\">%post_id%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%postname%\" style=\"margin:0 4px 4px 0\">%postname%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%category%\" style=\"margin:0 4px 4px 0\">%category%</button><button type=\"button\" class=\"button button-small\" data-tag=\"%author%\" style=\"margin:0 4px 4px 0\">%author%</button></div><script>(function(){{var f=document.getElementById('rp-pl-struct'),c=document.getElementById('rp-pl-custom');if(!f||!c)return;
document.querySelectorAll('input[name=selection]').forEach(function(r){{r.addEventListener('change',function(){{if(r.checked&&r!==c)f.value=r.value;}});}});
f.addEventListener('input',function(){{c.checked=true;}});f.addEventListener('focus',function(){{if(!f.value)f.value='/';}});
document.querySelectorAll('[data-tag]').forEach(function(b){{b.addEventListener('click',function(){{var t=b.dataset.tag,v=f.value,i=f.selectionStart==null?v.length:f.selectionStart,j=f.selectionEnd==null?v.length:f.selectionEnd;
var pre=v.slice(0,i),post=v.slice(j);if(pre&&!pre.endsWith('/'))t='/'+t;if(!post.startsWith('/'))t=t+'/';if(!pre)t='/'+t.replace(/^\\//,'');f.value=pre+t+post;c.checked=true;f.focus();var p=(pre+t).length;f.setSelectionRange(p,p);}});}});}})();</script><p class=\"description\">Available tags: <code>%year%</code> <code>%monthnum%</code> <code>%day%</code> <code>%hour%</code> <code>%minute%</code> <code>%second%</code> <code>%post_id%</code> <code>%postname%</code> <code>%category%</code> <code>%author%</code></p></td></tr>",
                        if is_custom { " checked" } else { "" },
                        esc_attr(&cur)
                    ),
                    text("category_base", "Category base", "Defaults to <code>category</code>."),
                    text("tag_base", "Tag base", "Defaults to <code>tag</code>."),
                    {
                        // Content types and taxonomies from plugins (Product base, Product category base…).
                        let list = crate::permalinks::editable(app);
                        if list.is_empty() {
                            String::new()
                        } else {
                            let rows: String = list
                                .iter()
                                .map(|(name, label, base, default)| {
                                    format!(
                                        "<tr><th><label for=\"rp_base_{n}\">{l} base</label></th><td><input name=\"rp_base[{n}]\" id=\"rp_base_{n}\" type=\"text\" class=\"regular-text code\" value=\"{b}\" placeholder=\"{d}\"><p class=\"description\">{example} Empty: <code>{d}</code>, the plugin's default.</p></td></tr>",
                                        n = esc_attr(name),
                                        l = esc_html(label),
                                        b = esc_attr(base),
                                        d = esc_attr(default),
                                        example = esc_html(&app.home_url(&format!("/{base}/…/"))),
                                    )
                                })
                                .collect();
                            format!("<tr><th colspan=\"2\"><h2 style=\"margin:16px 0 0\">Content from plugins</h2><p class=\"description\" style=\"font-weight:400\">The first part of the address of each type and taxonomy. Changing one moves its pages; the old addresses redirect to the new ones.</p></th></tr>{rows}")
                        }
                    },
                ]
                .concat(),
            )
        }
    };
    if section == "general" {
        msg.push_str(&address_links_notice(s, file));
    }
    let body = format!(
        "<div class=\"wrap\"><h1>{title}</h1><hr class=\"wp-header-end\">{msg}<form method=\"post\" action=\"{}\">{}<input type=\"hidden\" name=\"option_page\" value=\"{section}\"><table class=\"form-table\">{rows}</table><p class=\"submit\"><button class=\"button button-primary\">Save Changes</button></p></form></div>",
        esc_attr(&s.url(file)),
        s.nonce_field(&format!("{section}-options"))
    );
    page(s, title, &format!("options-{section}.php"), &body)
}

// ------------------------------------------------------------------ tools

pub fn tools(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut cleanup_msg = String::new();
    if s.req.is_post() && s.req.post.str("do") == "sandbox" {
        if !s.check("rp-sandbox") {
            return expired(app);
        }
        app.update_option(crate::plugins::sandbox::UNSANDBOXED_OPTION, if s.req.post.has("unsandboxed") { "1" } else { "0" });
        cleanup_msg = notice("success", "Saved. Plugins pick it up when they next start.");
    }
    if s.req.is_post() && s.req.post.str("do") == "cleanup" {
        if !s.check("rp-cleanup") {
            return expired(app);
        }
        let r = crate::housekeeping::run(app, false);
        cleanup_msg = if r.lines.is_empty() {
            notice("success", "Nothing to clean up.")
        } else {
            notice("success", &format!("Cleaned up, freed {}: {}.", crate::housekeeping::human(r.bytes), esc_html(&r.lines.join("; "))))
        };
    }
    let hooks: String = app
        .hooks
        .snapshot()
        .iter()
        .filter(|(_, hs)| !hs.is_empty())
        .map(|(name, hs)| {
            format!(
                "<tr><td><code>{}</code></td><td>{}</td></tr>",
                esc_html(name),
                hs.iter()
                    .map(|h| format!("{} <span style=\"color:var(--rp-text-muted)\">({}, priority {})</span>", esc_html(&h.label), esc_html(&h.source), h.priority))
                    .collect::<Vec<_>>()
                    .join("<br>")
            )
        })
        .collect();
    let (post_types, taxes, shortcodes, routes) = {
        let reg = app.registry.read();
        let mut sc: Vec<String> = reg.shortcodes.keys().map(|k| format!("[{}]", esc_html(k))).collect();
        sc.sort();
        (
            reg.post_types.iter().map(|p| format!("{} <span style=\"color:var(--rp-text-muted)\">({})</span>", esc_html(&p.name), esc_html(&p.source))).collect::<Vec<_>>().join(", "),
            reg.taxonomies.iter().map(|t| format!("{} <span style=\"color:var(--rp-text-muted)\">({})</span>", esc_html(&t.name), esc_html(&t.source))).collect::<Vec<_>>().join(", "),
            sc.join(" "),
            reg.routes
                .iter()
                .map(|r| format!("{} /rp-json/{}{} <span style=\"color:var(--rp-text-muted)\">({})</span>", r.methods.join(","), esc_html(&r.namespace), esc_html(&r.route), esc_html(&r.source)))
                .collect::<Vec<_>>()
                .join("<br>"),
        )
    };
    let counts = |t: &str| app.db.query_i64(&format!("SELECT COUNT(*) FROM {{{t}}}"), &[]);
    let body = format!(
        r#"<div class="wrap"><h1>Site Health</h1><hr class="wp-header-end">
<div class="postbox"><h2 class="hndle">Server</h2><div class="inside"><table class="form-table">
<tr><th>Software</th><td>{} {}</td></tr>
<tr><th>Database</th><td>{}<br>Server version {}</td></tr>
<tr><th>Cache</th><td>{cache}</td></tr>
<tr><th>Table prefix</th><td><code>{}</code></td></tr>
<tr><th>Rows</th><td>{} posts, {} comments, {} users, {} terms, {} options</td></tr>
<tr><th>Site folder</th><td><code>{}</code></td></tr>
<tr><th>Plugin SDKs</th><td><code>{}</code></td></tr></table></div></div>
<div class="postbox"><h2 class="hndle">Registered content</h2><div class="inside"><p><b>Post types:</b> {post_types}</p><p><b>Taxonomies:</b> {taxes}</p><p><b>Shortcodes:</b> {shortcodes}</p><p><b>Plugin REST routes:</b><br>{routes}</p></div></div>
<div class="postbox"><h2 class="hndle">Hooks (actions and filters)</h2><div class="inside"><table class="wp-list-table"><thead><tr><th style="width:30%">Hook</th><th>Callbacks</th></tr></thead><tbody>{hooks}</tbody></table></div></div></div>"#,
        crate::app::PRODUCT,
        crate::app::VERSION,
        esc_html(&app.db.description),
        esc_html(&app.db.server_version()),
        esc_html(&app.db.prefix),
        counts("posts"),
        counts("comments"),
        counts("users"),
        counts("terms"),
        counts("options"),
        esc_html(&app.cfg.root.display().to_string()),
        esc_html(&app.plugins.sdk_dir().display().to_string()),
        cache = esc_html(&format!("{}: {}", crate::cache::get().describe(), crate::cache::get().ping().unwrap_or_else(|e| format!("can't reach it ({e})")))),
        routes = if routes.is_empty() { "none".to_string() } else { routes },
    );
    // Storage and the daily cleanup.
    // The host checks start helper programs and the folder sizes walk every file: measured at
    // most every 10 minutes, or when asked again (and after a cleanup).
    let recheck = s.req.get.has("recheck") || (s.req.is_post() && s.req.post.str("do") == "cleanup");
    let (measured, host_checks, folders) = host_health(app, recheck);
    let rows: String = folders.iter().map(|(k, b)| format!("<tr><th>{}</th><td>{}</td></tr>", esc_html(k), crate::housekeeping::human(*b))).collect();
    let last = app.opt_json("rp_housekeeping_report");
    let last_line = match last["at"].as_i64().and_then(|t| chrono::DateTime::from_timestamp(t, 0)) {
        Some(at) => format!(
            "Last automatic cleanup: {} UTC{}.",
            at.format("%Y-%m-%d %H:%M"),
            last["lines"]
                .as_array()
                .filter(|l| !l.is_empty())
                .map(|l| format!(", removed {}", esc_html(&l.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("; "))))
                .unwrap_or_else(|| ", nothing to remove".into())
        ),
        None => "The automatic cleanup runs once a day.".into(),
    };
    let storage = format!(
        "<div class=\"postbox\"><h2 class=\"hndle\">Storage and cleanup</h2><div class=\"inside\">{cleanup_msg}<table class=\"form-table\">{rows}</table>\
         <p class=\"description\">{last_line} It clears AI temporary and build files, uploaded zips after 30 days, AI workspace projects untouched for 30 days once installed (90 days if never installed; never while a change waits for approval), rollback copies after 90 days (the newest change of each project keeps its copy), editor backups after 90 days, trash and spam after 30 days and auto-drafts after 7, and rotates logs over 5 MB.</p>\
         <form method=\"post\">{}<input type=\"hidden\" name=\"do\" value=\"cleanup\"><button class=\"button\">Clean up now</button></form></div></div>",
        s.nonce_field("rp-cleanup")
    );
    // The OS sandbox for plugin programs (PHP, Python, Node, commands).
    let st = crate::plugins::sandbox::status();
    let rows: String = st.lines().iter().map(|(k, v)| format!("<tr><th>{}</th><td>{}</td></tr>", esc_html(k), esc_html(v))).collect();
    let toggle = if st.available() {
        String::new()
    } else {
        let on = if app.opt(crate::plugins::sandbox::UNSANDBOXED_OPTION) == "1" { " checked" } else { "" };
        format!("<form method=\"post\">{}<input type=\"hidden\" name=\"do\" value=\"sandbox\"><p><label><input type=\"checkbox\" name=\"unsandboxed\" value=\"1\"{on}> Run plugin programs without the sandbox</label><br><small style=\"color:var(--rp-text-muted)\">Only for plugins whose code you trust: unsandboxed, a plugin program can read this site's settings and database password and anything this server's user can. Off, PHP, Python and Node plugins don't start here; js and wasm plugins always run (sandboxed inside RustPress).</small></p><button class=\"button\">Save</button></form>", s.nonce_field("rp-sandbox"))
    };
    let sandbox = format!("<div class=\"postbox\"><h2 class=\"hndle\">Plugin sandbox</h2><div class=\"inside\"><p>PHP, Python and Node plugins run as separate programs. Here they are {}.</p><table class=\"form-table\">{rows}</table>{toggle}<p class=\"description\">js and wasm plugins run inside RustPress, sandboxed on every system.</p></div></div>", if !st.available() { "<b>not sandboxed</b>" } else if st.landlock < 4 { "contained by the operating system, <b>except outgoing network connections</b> (this Linux kernel can't limit TCP; 6.7+ can)" } else { "contained by the operating system" });
    let host: String = host_checks
        .iter()
        .map(|c| {
            let mark = match c.1 {
                Some(true) => "<span style=\"color:var(--rp-success)\">✓</span> ",
                Some(false) => "<span style=\"color:var(--rp-error)\">✗</span> ",
                None => "",
            };
            format!("<tr><th>{}</th><td>{mark}{}</td></tr>", esc_html(c.0), esc_html(&c.2))
        })
        .collect();
    let ago = measured.elapsed().as_secs() / 60;
    let when = if ago == 0 { "Measured just now".to_string() } else { format!("Measured {ago} minute{} ago", if ago == 1 { "" } else { "s" }) };
    let again = esc_attr(&s.url("site-health.php?recheck=1"));
    let host = format!("<div class=\"postbox\"><h2 class=\"hndle\">This host</h2><div class=\"inside\"><table class=\"form-table\">{host}</table><p class=\"description\">{when} (with the folder sizes below): <a href=\"{again}\">check again</a>. <code>rp doctor</code> on the server also checks outgoing connections.</p></div></div>");
    let body =
        body.replacen("<div class=\"postbox\"><h2 class=\"hndle\">Registered content</h2>", &format!("{host}{sandbox}{storage}<div class=\"postbox\"><h2 class=\"hndle\">Registered content</h2>"), 1);
    page(s, "Site Health", "tools.php", &body)
}

type HostChecks = Vec<(&'static str, Option<bool>, String)>;

/// Site Health's host checks and folder sizes, kept 10 minutes per site (see `tools`).
fn host_health(app: &crate::app::App, recheck: bool) -> (std::time::Instant, std::sync::Arc<HostChecks>, std::sync::Arc<Vec<(String, u64)>>) {
    type Kept = std::collections::HashMap<std::path::PathBuf, (std::time::Instant, std::sync::Arc<HostChecks>, std::sync::Arc<Vec<(String, u64)>>)>;
    static KEPT: std::sync::LazyLock<parking_lot::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);
    if !recheck {
        if let Some((at, h, f)) = KEPT.lock().get(&app.cfg.root) {
            if at.elapsed() < std::time::Duration::from_secs(600) {
                return (*at, h.clone(), f.clone());
            }
        }
    }
    let checks: HostChecks = crate::hostcheck::run(&app.cfg.root, false, Some(app.home_url("/rp-cron"))).into_iter().map(|c| (c.name, c.ok, c.detail)).collect();
    let v = (std::time::Instant::now(), std::sync::Arc::new(checks), std::sync::Arc::new(crate::housekeeping::storage(app)));
    let mut kept = KEPT.lock();
    if kept.len() > 100 {
        kept.clear();
    }
    kept.insert(app.cfg.root.clone(), v.clone());
    v
}

#[cfg(test)]
mod host_health_tests {
    /// Site Health's host checks are measured once, kept, and measured again when asked.
    #[test]
    fn host_checks_kept_until_asked_again() {
        let app = crate::testsite::site("host-health");
        let (a, checks, folders) = super::host_health(&app, false);
        assert!(!checks.is_empty() && !folders.is_empty());
        let (b, again, _) = super::host_health(&app, false);
        assert_eq!(a, b, "kept");
        assert!(std::sync::Arc::ptr_eq(&checks, &again));
        let (c, _, _) = super::host_health(&app, true);
        assert!(c > a, "measured again");
    }
}

/// Settings › Media: convert the images already uploaded, with the running conversion's progress.
fn webp_bulk_row(app: &crate::app::App) -> String {
    let state = app.opt_json(crate::webp::BULK);
    let left = crate::webp::remaining(app);
    let progress = if state["running"] == true {
        format!("Converting: {} done, {} left as they were, {} left to do.", state["converted"].as_i64().unwrap_or(0), state["skipped"].as_i64().unwrap_or(0), left)
    } else if state.is_object() {
        format!(
            "Last run: {} converted ({} saved), {} left as they were.",
            state["converted"].as_i64().unwrap_or(0),
            util::size_format(state["saved"].as_u64().unwrap_or(0)),
            state["skipped"].as_i64().unwrap_or(0)
        )
    } else {
        String::new()
    };
    let all = app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='attachment' AND post_mime_type IN ('image/jpeg','image/png')", &[]);
    format!(
        "<tr><th>Existing images</th><td><button type=\"submit\" name=\"rp_webp_convert\" value=\"1\" class=\"button\"{}>Convert existing images to WebP ({all})</button><p class=\"description\">Runs in the background. Links in posts and page builder data are updated, then the old files are deleted (kept when “Keep the original file” is on). {}</p></td></tr>",
        // Pressing it again while running starts over (a crashed run never blocks it).
        if all == 0 { " disabled" } else { "" },
        esc_html(&progress)
    )
}
