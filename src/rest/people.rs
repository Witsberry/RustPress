//! wp/v2 comments and users.

use super::{created, err, forbidden, no_route, ok, paged, RestReq, Result};
use crate::app::{current_user_id, App};
use crate::comments::{Comment, CommentQuery, NewComment};
use crate::hooks;
use crate::users::User;
use crate::util;
use serde_json::{json, Value};

pub fn comments_route(app: &App, r: &RestReq, seg: &[&str], id: Option<i64>) -> Result {
    match (r.method.as_str(), seg.len()) {
        ("GET" | "HEAD", 3) => list_comments(app, r),
        ("POST", 3) => create_comment(app, r),
        ("GET" | "HEAD", 4) => get_comment(app, r, id),
        ("POST" | "PUT" | "PATCH", 4) => update_comment(app, r, id),
        ("DELETE", 4) => delete_comment(app, r, id),
        _ => Err(no_route()),
    }
}

pub fn users_route(app: &App, r: &RestReq, seg: &[&str]) -> Result {
    let me = seg.get(3) == Some(&"me");
    let id = if me { Some(current_user_id()) } else { seg.get(3).and_then(|s| s.parse().ok()) };
    match (r.method.as_str(), seg.len()) {
        ("GET" | "HEAD", 3) => list_users(app, r),
        ("POST", 3) => create_user(app, r),
        ("GET" | "HEAD", 4) => get_user(app, r, id, me),
        ("POST" | "PUT" | "PATCH", 4) => update_user(app, r, id),
        ("DELETE", 4) => delete_user(app, r, id),
        _ => Err(no_route()),
    }
}

fn comment_json(app: &App, c: &Comment, edit: bool) -> Value {
    let mut v = json!({
        "id": c.id, "post": c.post_id, "parent": c.parent, "author": c.user_id, "author_name": c.author, "author_url": c.author_url,
        "date": util::rest_date(&c.date), "date_gmt": util::rest_date(&c.date_gmt),
        "content": {"rendered": app.comment_text(c)}, "link": app.comment_link(c),
        "status": match c.approved.as_str() { "1" => "approved", "0" => "hold", other => other },
        "type": c.comment_type,
        "author_avatar_urls": {},
        "meta": [],
        "_links": {"self": [{"href": app.rest_url(&format!("wp/v2/comments/{}", c.id))}], "up": [{"embeddable": true, "post_type": "post", "href": app.rest_url(&format!("wp/v2/posts/{}", c.post_id))}]},
    });
    if edit {
        v["author_email"] = json!(c.author_email);
        v["author_ip"] = json!(c.author_ip);
        v["author_user_agent"] = json!(c.agent);
        v["content"]["raw"] = json!(c.content);
    }
    v
}

fn list_comments(app: &App, r: &RestReq) -> Result {
    let (page, per) = r.page();
    let moderator = app.current_user_can("moderate_comments");
    let status = r.s("status").unwrap_or_else(|| "approve".into());
    if status != "approve" && status != "approved" && !moderator {
        return Err(forbidden("Query parameter not permitted: status"));
    }
    let q = CommentQuery {
        post_id: r.i("post"),
        status,
        parent: r.i("parent"),
        search: r.s("search"),
        author_email: if moderator { r.s("author_email") } else { None },
        user_id: r.i("author"),
        limit: per,
        offset: (page - 1) * per,
        order: r.s("order").unwrap_or_else(|| "desc".into()),
        public_only: !moderator,
        no_total: false,
    };
    let (list, total) = app.query_comments(&q);
    let visible: Vec<Value> = list
        .iter()
        .filter_map(|c| {
            // A moderator sees, in full, comments on posts they may edit (as WordPress's
            // edit_comment): not the notes on another type with its own capabilities.
            let full = moderator && app.current_user_can_for("edit_comment", c.id);
            let public = c.approved == "1" && app.get_post(c.post_id).is_some_and(|p| p.status == "publish" && p.password.is_empty());
            (full || public).then(|| comment_json(app, c, r.edit_context() && full))
        })
        .collect();
    paged(json!(visible), total, per)
}

fn get_comment(app: &App, r: &RestReq, id: Option<i64>) -> Result {
    let c = id.and_then(|i| app.get_comment(i)).ok_or_else(|| err(404, "rest_comment_invalid_id", "Invalid comment ID."))?;
    let moderator = app.current_user_can_for("edit_comment", c.id);
    if c.approved != "1" && !moderator {
        return Err(forbidden("Sorry, you are not allowed to read this comment."));
    }
    // Comments are as visible as their post: private, draft and password-protected posts' ones
    // only for those who may read the post.
    let post_public = app.get_post(c.post_id).is_some_and(|p| p.status == "publish" && p.password.is_empty());
    if !moderator && !post_public && !app.current_user_can_for("edit_post", c.post_id) {
        return Err(err(404, "rest_comment_invalid_id", "Invalid comment ID."));
    }
    ok(comment_json(app, &c, r.edit_context() && moderator))
}

fn create_comment(app: &App, r: &RestReq) -> Result {
    if current_user_id() == 0 && !hooks::filter_bool(app, "rest_allow_anonymous_comments", false, &[]) {
        return Err(err(401, "rest_comment_login_required", "Sorry, you must be logged in to comment."));
    }
    let c = NewComment {
        post_id: r.i("post").unwrap_or(0),
        author: r.s("author_name").unwrap_or_default(),
        email: r.s("author_email").unwrap_or_default(),
        url: r.s("author_url").unwrap_or_default(),
        content: r.text("content").unwrap_or_default(),
        parent: r.i("parent").unwrap_or(0),
        ip: String::new(),
        agent: r.header("user-agent"),
        fields: serde_json::Value::Null,
        trusted_context: true,
    };
    let id = app.submit_comment(c).map_err(|e| err(400, "rest_comment_failed", &util::strip_tags(&e)))?;
    if let Some(s) = r.s("status") {
        if app.current_user_can("moderate_comments") {
            app.set_comment_status(id, if s == "approved" { "approve" } else { &s });
        }
    }
    created(comment_json(app, &app.get_comment(id).unwrap_or_default(), true))
}

fn update_comment(app: &App, r: &RestReq, id: Option<i64>) -> Result {
    let c = id.and_then(|i| app.get_comment(i)).ok_or_else(|| err(404, "rest_comment_invalid_id", "Invalid comment ID."))?;
    if !app.current_user_can_for("edit_comment", c.id) {
        return Err(forbidden("Sorry, you are not allowed to edit this comment."));
    }
    app.update_comment(c.id, r.text("content").as_deref(), r.s("author_name").as_deref(), r.s("author_email").as_deref(), r.s("author_url").as_deref());
    if let Some(s) = r.s("status") {
        app.set_comment_status(c.id, if s == "approved" { "approve" } else { &s });
    }
    ok(comment_json(app, &app.get_comment(c.id).unwrap_or_default(), true))
}

fn delete_comment(app: &App, r: &RestReq, id: Option<i64>) -> Result {
    let c = id.and_then(|i| app.get_comment(i)).ok_or_else(|| err(404, "rest_comment_invalid_id", "Invalid comment ID."))?;
    if !app.current_user_can_for("edit_comment", c.id) {
        return Err(forbidden("Sorry, you are not allowed to delete this comment."));
    }
    let previous = comment_json(app, &c, true);
    if r.b("force") == Some(true) {
        app.delete_comment(c.id, true);
        ok(json!({"deleted": true, "previous": previous}))
    } else {
        app.set_comment_status(c.id, "trash");
        ok(comment_json(app, &app.get_comment(c.id).unwrap_or_default(), true))
    }
}

pub fn user_json(app: &App, u: &User, edit: bool) -> Value {
    let mut v = json!({
        "id": u.id, "name": u.display_name, "url": u.url, "description": app.user_meta(u.id, "description"), "link": app.author_url(u), "slug": u.nicename,
        "avatar_urls": {}, "meta": [],
        "_links": {"self": [{"href": app.rest_url(&format!("wp/v2/users/{}", u.id))}], "collection": [{"href": app.rest_url("wp/v2/users")}]},
    });
    if edit {
        v["username"] = json!(u.login);
        v["email"] = json!(u.email);
        v["first_name"] = json!(app.user_meta(u.id, "first_name"));
        v["last_name"] = json!(app.user_meta(u.id, "last_name"));
        v["nickname"] = json!(app.user_meta(u.id, "nickname"));
        v["registered_date"] = json!(util::rest_date(&u.registered));
        v["roles"] = json!(app.user_roles(u.id));
        v["capabilities"] = serde_json::Value::Object(app.user_caps(u.id).into_iter().map(|c| (c, json!(true))).collect());
    }
    v
}

fn list_users(app: &App, r: &RestReq) -> Result {
    let (page, per) = r.page();
    let can_list = app.current_user_can("list_users");
    // Without list_users, only people who have published something are public (as in WordPress):
    // one page of them in SQL, not a query per registered user.
    if !can_list {
        let include = r.ids("include");
        let (users, total) = app.published_authors(r.s("search").as_deref(), r.s("slug").as_deref(), include.as_deref(), per, (page - 1) * per);
        let data: Vec<Value> = users.iter().map(|u| user_json(app, u, false)).collect();
        return paged(json!(data), total, per);
    }
    let (mut users, _) = app.users(r.s("roles").as_deref(), r.s("search").as_deref(), -1, 0);
    if r.s("who").as_deref() == Some("authors") {
        users.retain(|u| app.user_can(u.id, "edit_posts", None));
    }
    if let Some(slug) = r.s("slug") {
        users.retain(|u| u.nicename == slug);
    }
    if let Some(inc) = r.ids("include") {
        users.retain(|u| inc.contains(&u.id));
    }
    let total = users.len() as i64;
    let data: Vec<Value> = users.iter().skip(((page - 1) * per) as usize).take(per as usize).map(|u| user_json(app, u, r.edit_context() && can_list)).collect();
    paged(json!(data), total, per)
}

fn get_user(app: &App, r: &RestReq, id: Option<i64>, me: bool) -> Result {
    if me && current_user_id() == 0 {
        return Err(err(401, "rest_not_logged_in", "You are not currently logged in."));
    }
    let u = id.and_then(|i| app.get_user(i)).ok_or_else(|| err(404, "rest_user_invalid_id", "Invalid user ID."))?;
    let own = u.id == current_user_id();
    if !own && !app.current_user_can("list_users") && app.user_post_count(u.id) == 0 {
        return Err(forbidden("Sorry, you are not allowed to list users."));
    }
    ok(user_json(app, &u, (r.edit_context() || me) && (own || app.current_user_can("edit_users"))))
}

fn role_param(r: &RestReq) -> Option<String> {
    match r.params.get("roles") {
        Some(Value::Array(a)) => a.first().and_then(|v| v.as_str()).map(String::from),
        Some(Value::String(s)) => s.split(',').next().map(|x| x.trim().to_string()),
        _ => None,
    }
}

fn create_user(app: &App, r: &RestReq) -> Result {
    if !app.current_user_can("create_users") {
        return Err(forbidden("Sorry, you are not allowed to create new users."));
    }
    let role = role_param(r).filter(|r| !r.is_empty()).unwrap_or_else(|| app.opt("default_role"));
    if !app.role_names().iter().any(|(k, _)| *k == role) || (role != app.opt("default_role") && !app.current_user_can("promote_users")) {
        return Err(err(400, "rest_user_invalid_role", "Sorry, you are not allowed to give users that role."));
    }
    // A plugin (acting as the administrator) needs "site" to create a user with site-wide powers.
    if crate::plugins::role_is_powerful(app, &role) && crate::plugins::current_plugin_lacks(app, "site") {
        return Err(forbidden("A plugin needs the “site” permission to create users with this role."));
    }
    let id = app
        .insert_user(
            &{
                let pw = r.s("password").unwrap_or_default();
                if let Some(e) = crate::password::problem(&pw, &[&r.s("username").unwrap_or_default(), &r.s("email").unwrap_or_default()]) {
                    return Err(err(400, "rest_user_weak_password", &e));
                }
                r.s("username").unwrap_or_default()
            },
            &r.s("email").unwrap_or_default(),
            &r.s("password").unwrap_or_default(),
            &role,
            &r.s("name").unwrap_or_default(),
        )
        .map_err(|e| err(400, "existing_user_login", &e))?;
    for k in ["first_name", "last_name", "nickname", "description"] {
        if let Some(v) = r.s(k) {
            app.set_user_meta(id, k, &v);
        }
    }
    created(user_json(app, &app.get_user(id).unwrap_or_default(), true))
}

fn update_user(app: &App, r: &RestReq, id: Option<i64>) -> Result {
    let u = id.and_then(|i| app.get_user(i)).ok_or_else(|| err(404, "rest_user_invalid_id", "Invalid user ID."))?;
    if !app.user_can(current_user_id(), "edit_user", Some(u.id)) {
        return Err(forbidden("Sorry, you are not allowed to edit this user."));
    }
    // A plugin without "site" can't grant site-wide powers or take over a powerful account
    // (its password, email or role).
    if crate::plugins::current_plugin_lacks(app, "site") {
        let touches_account = r.s("password").is_some_and(|p| !p.is_empty()) || r.s("email").is_some() || role_param(r).is_some();
        if (crate::plugins::user_is_powerful(app, u.id) && touches_account) || role_param(r).is_some_and(|role| crate::plugins::role_is_powerful(app, &role)) {
            return Err(forbidden("A plugin needs the “site” permission to change this user's role, password or email."));
        }
    }
    // Your own email or password: the current password too (as on the profile screen), so a
    // stolen session or app token can't take the account over for good.
    let changes_email = r.s("email").is_some_and(|e| !e.trim().eq_ignore_ascii_case(&u.email));
    if u.id == current_user_id() && crate::app::ctx().plugin.is_none() && (changes_email || r.s("password").is_some_and(|p| !p.is_empty())) {
        let given = r.s("current_password").unwrap_or_default();
        if given.is_empty() || !crate::users::check_password(&given, &u.pass) {
            return Err(err(403, "rest_user_current_password", "Changing your own email or password needs current_password."));
        }
    }
    if let Some(role) = role_param(r) {
        if !app.current_user_can("promote_users") || u.id == current_user_id() {
            return Err(forbidden("Sorry, you are not allowed to edit roles of this user."));
        }
        if !app.role_names().iter().any(|(k, _)| *k == role) {
            return Err(err(400, "rest_user_invalid_role", "Sorry, you are not allowed to give users that role."));
        }
        app.set_user_role(u.id, &role);
    }
    if let Some(pw) = r.s("password").filter(|p| !p.is_empty()) {
        if let Some(e) = crate::password::problem(&pw, &[&u.login, &u.email]) {
            return Err(err(400, "rest_user_weak_password", &e));
        }
    }
    app.update_user_fields(u.id, r.s("email").as_deref(), r.s("url").as_deref(), r.s("name").as_deref(), r.s("password").as_deref()).map_err(|e| err(400, "rest_user_invalid", &e))?;
    for k in ["first_name", "last_name", "nickname", "description"] {
        if let Some(v) = r.s(k) {
            app.set_user_meta(u.id, k, &v);
        }
    }
    ok(user_json(app, &app.get_user(u.id).unwrap_or_default(), true))
}

fn delete_user(app: &App, r: &RestReq, id: Option<i64>) -> Result {
    let u = id.and_then(|i| app.get_user(i)).ok_or_else(|| err(404, "rest_user_invalid_id", "Invalid user ID."))?;
    if !app.current_user_can("delete_users") {
        return Err(forbidden("Sorry, you are not allowed to delete this user."));
    }
    if crate::plugins::user_is_powerful(app, u.id) && crate::plugins::current_plugin_lacks(app, "site") {
        return Err(forbidden("A plugin needs the “site” permission to delete this user."));
    }
    if r.b("force") != Some(true) {
        return Err(err(501, "rest_trash_not_supported", "Users do not support trashing. Set 'force=true' to delete."));
    }
    let previous = user_json(app, &u, true);
    app.delete_user(u.id, r.i("reassign"));
    ok(json!({"deleted": true, "previous": previous}))
}

#[cfg(test)]
mod dos_tests {
    use crate::posts::{PostInput, PostQuery};
    use serde_json::json;

    fn site() -> (crate::app::AppRef, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("rp-people-dos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
        crate::testsite::database(&mut cfg);
        let app = crate::app::App::new(cfg).unwrap();
        let input = crate::install::InstallInput {
            url: "http://localhost".into(),
            title: "People".into(),
            admin_user: "admin".into(),
            admin_password: crate::util::random_token(16),
            admin_email: "admin@example.com".into(),
            public: true,
            sample_content: true,
        };
        crate::install::install(&app, &input).unwrap();
        (app, root)
    }

    fn slugs(data: &serde_json::Value) -> Vec<String> {
        data.as_array().unwrap().iter().map(|u| u["slug"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn anonymous_users_list_is_published_authors_paged_and_huge_pages_dont_overflow() {
        let (app, root) = site();
        let app: &crate::app::App = &app;
        crate::app::set_ctx(crate::app::RequestCtx::default());
        let mut ids = vec![];
        for login in ["alice", "bob", "carol", "dave"] {
            ids.push(app.insert_user(login, &format!("{login}@example.com"), &crate::util::random_token(16), "author", login).unwrap());
        }
        let post = |author: i64, post_type: &str, status: &str| {
            app.save_post(PostInput { post_type: Some(post_type.into()), title: Some("T".into()), status: Some(status.into()), author: Some(author), ..Default::default() }).unwrap();
        };
        post(ids[0], "post", "publish");
        post(ids[1], "post", "draft");
        post(ids[2], "page", "publish");
        // dave has nothing and bob only a draft: neither is listed to visitors.
        let (st, data, headers) = super::super::internal_request(app, "GET", "/wp/v2/users?per_page=100", json!({}));
        assert_eq!(st, 200, "{data}");
        assert_eq!(slugs(&data), vec!["admin", "alice", "carol"]);
        assert!(data[0].get("email").is_none());
        assert!(headers.contains(&("X-WP-Total".into(), "3".into())), "{headers:?}");
        let (_, data, _) = super::super::internal_request(app, "GET", "/wp/v2/users?per_page=2&page=2", json!({}));
        assert_eq!(slugs(&data), vec!["carol"]);
        let (_, data, _) = super::super::internal_request(app, "GET", "/wp/v2/users?search=AL", json!({}));
        assert_eq!(slugs(&data), vec!["alice"]);
        let (_, data, _) = super::super::internal_request(app, "GET", "/wp/v2/users?slug=bob", json!({}));
        assert_eq!(data, json!([]));
        // The author sitemap lists the same people.
        let body = String::from_utf8(crate::feed::sitemap_page(app, "/sitemap-users-1.xml").body).unwrap();
        assert!(body.contains("alice") && body.contains("carol") && !body.contains("bob") && !body.contains("dave"), "{body}");
        let body = String::from_utf8(crate::feed::sitemap_page(app, "/sitemap-users-2.xml").body).unwrap();
        assert!(!body.contains("alice"), "{body}");

        // Huge page numbers: no overflow panic (debug builds check), just an empty page.
        for route in ["/wp/v2/users", "/wp/v2/posts", "/wp/v2/pages", "/wp/v2/categories", "/wp/v2/tags", "/wp/v2/comments", "/wp/v2/search"] {
            for page in [i64::MAX.to_string(), u32::MAX.to_string(), i64::MIN.to_string()] {
                let (st, data, _) = super::super::internal_request(app, "GET", &format!("{route}?page={page}&per_page=100"), json!({}));
                assert!(st == 200 || st == 400, "{route} {page}: {st} {data}");
            }
        }
        for page in [i64::MAX, i64::MIN, u32::MAX as i64] {
            let (posts, _) = app.query_posts(&PostQuery { page, per_page: 1000, ..Default::default() });
            assert!(page < 1 || posts.is_empty());
        }
        let _ = crate::feed::sitemap_page(app, &format!("/sitemap-posts-post-{}.xml", i64::MAX));
        let _ = crate::feed::sitemap_page(app, &format!("/sitemap-users-{}.xml", i64::MAX));
        let _ = std::fs::remove_dir_all(root);
    }
}
