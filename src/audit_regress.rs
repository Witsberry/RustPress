//! Regression tests for the whole-codebase audit before 0.1.27: each one failed before its fix.

use crate::posts::PostInput;
use serde_json::{json, Value};

fn hdr(h: &[(String, String)], k: &str) -> String {
    h.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone()).unwrap_or_default()
}

fn form(method: &str, path: &str, body: String) -> crate::http::Req {
    let mut h = std::collections::HashMap::new();
    h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
    h.insert("sec-fetch-site".to_string(), "same-origin".to_string());
    h.insert("host".to_string(), "localhost".to_string());
    crate::http::Req::new(method, path, h, body.into_bytes(), "127.0.0.1")
}

#[test]
fn wp_query_takes_strings_zero_dates_meta_key_and_any_week_start() {
    let app = crate::testsite::site("audit-query");
    crate::app::set_current_user(1);
    let mk = |title: &str, date: &str| app.save_post(PostInput { title: Some(title.into()), status: Some("publish".into()), date: Some(date.into()), ..Default::default() }).unwrap();
    let sun = mk("Sunday", "2026-01-04 10:00:00");
    let mon = mk("Monday", "2026-01-05 10:00:00");
    let later = mk("Later", "2026-03-10 10:00:00");
    app.set_post_meta(mon, "_rank", "1");
    crate::app::set_current_user(0);
    let ids = |args: Value| -> Vec<i64> {
        let q = crate::query::from_wp_args(&app, &args).unwrap();
        let mut v: Vec<i64> = app.query_posts(&q).0.into_iter().map(|p| p.id).filter(|id| [sun, mon, later].contains(id)).collect();
        v.sort();
        v
    };
    // Numbers as strings (forms, query strings), as PHP takes them.
    assert_eq!(ids(json!({"p": sun.to_string()})), vec![sun]);
    assert_eq!(ids(json!({"posts_per_page": "1", "orderby": "date", "order": "ASC"})).len(), 1);
    assert_eq!(ids(json!({"posts_per_page": "1", "paged": "2", "orderby": "date", "order": "ASC"})).len(), 1);
    // 0 is "any year / month / day".
    assert_eq!(ids(json!({"year": 0, "monthnum": "0", "day": 0})), vec![sun, mon, later]);
    // meta_key alone finds only posts that have it.
    assert_eq!(ids(json!({"meta_key": "_rank", "orderby": "meta_value"})), vec![mon]);
    // Weeks as MySQL's WEEK() gives them for WordPress's _wp_mysql_week (checked on MySQL):
    // starting on Wednesday, the date moves back two days and Sunday weeks are counted, so
    // Sunday 4 and Monday 5 January are in week 0; starting on Sunday, in week 1.
    app.update_option("start_of_week", "3");
    assert_eq!(ids(json!({"year": 2026, "w": 0})), vec![sun, mon]);
    assert_eq!(ids(json!({"year": 2026, "w": 10})), vec![later]);
    app.update_option("start_of_week", "0");
    assert_eq!(ids(json!({"year": 2026, "w": 0})), Vec::<i64>::new());
    assert_eq!(ids(json!({"year": 2026, "w": 1})), vec![sun, mon]);
    app.update_option("start_of_week", "1");
    assert_eq!(ids(json!({"year": 2026, "w": 11})), vec![later]);
}

#[test]
fn untrash_only_brings_back_trashed_posts() {
    let app = crate::testsite::site("audit-untrash");
    crate::app::set_current_user(1);
    let id = app.save_post(PostInput { title: Some("Live".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
    assert!(!app.untrash_post(id));
    assert_eq!(app.get_post(id).unwrap().status, "publish");
    assert!(app.trash_post(id));
    assert!(app.untrash_post(id));
    assert_eq!(app.get_post(id).unwrap().status, "publish");
    crate::app::set_current_user(0);
}

#[test]
fn run_once_meta_is_added_once() {
    let app = crate::testsite::site("audit-meta-once");
    crate::app::set_current_user(1);
    let id = app.save_post(PostInput { title: Some("Order".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
    crate::app::set_current_user(0);
    assert!(app.db.add_meta(crate::db::MetaType::Post, id, "_processed", "1", true));
    assert!(!app.db.add_meta(crate::db::MetaType::Post, id, "_processed", "2", true));
    assert_eq!(app.post_meta(id, "_processed"), "1");
}

#[test]
fn plugin_type_names_are_plain_owned_and_keep_off_core_routes() {
    let app = crate::testsite::site("audit-plugin-names");
    let caps = json!({"manage_terms": "read", "edit_terms": "read", "delete_terms": "read", "assign_terms": "read"});
    let d: crate::plugins::Describe = serde_json::from_value(json!({
        "taxonomies": [
            {"name": "CATEGORY", "label": "A", "object_types": ["post"], "public": true, "show_in_rest": true, "rest_base": "zza", "capabilities": caps},
            {"name": "category ", "label": "B", "object_types": ["post"], "public": true, "show_in_rest": true, "rest_base": "zzb", "capabilities": caps}
        ],
        "post_types": [
            {"name": "POST", "label": "P", "public": true, "show_in_rest": true, "rest_base": "zzp"},
            {"name": "zz_a", "label": "A", "public": true, "show_in_rest": true, "rest_base": "categories"},
            {"name": "zz_b", "label": "B", "public": true, "show_in_rest": true, "rest_base": "Users"},
            {"name": "zz_c", "label": "C", "public": true, "show_in_rest": true, "rest_base": "pages"}
        ]
    }))
    .unwrap();
    crate::plugins::register_for_test(&app, "aaa-nothing", d);
    for name in ["CATEGORY", "category "] {
        assert!(app.taxonomy(name).is_none(), "{name} registered");
    }
    assert!(app.post_type("POST").is_none());
    assert_eq!(app.post_type("post").unwrap().source, app.post_type("page").unwrap().source, "a plugin replaced post");
    assert!(app.taxonomy("category").is_some_and(|t| !t.source.starts_with("aaa")), "a plugin replaced category");
    // A REST base the core uses: the type is kept, only out of the REST API.
    for name in ["zz_a", "zz_b", "zz_c"] {
        assert!(app.post_type(name).is_some_and(|t| !t.in_rest()), "{name}");
    }
    let (_, cats, _) = crate::rest::internal_request(&app, "GET", "/wp/v2/categories", Value::Null);
    assert!(cats.to_string().contains("Uncategorized"), "{cats}");
    // A plugin's own spelling is kept ("ZZ_Book": its posts are stored so); another plugin's
    // "zz_book" is the same name to MySQL, so it's refused.
    let d: crate::plugins::Describe = serde_json::from_value(json!({"post_types": [{"name": "ZZ_Book", "label": "Books"}]})).unwrap();
    crate::plugins::register_for_test(&app, "aaa-nothing", d);
    assert!(app.post_type("ZZ_Book").is_some());
    let d: crate::plugins::Describe = serde_json::from_value(json!({"post_types": [{"name": "zz_book", "label": "Books"}]})).unwrap();
    crate::plugins::register_for_test(&app, "aaa-other", d);
    assert!(app.post_type("zz_book").is_none());

    // A name stays its first plugin's while that plugin is off or restarting (installed).
    let dir = app.cfg.plugins_dir();
    for (slug, json) in [("zz-shop", r#"{"name":"Shop","runtime":"none","permissions":[]}"#), ("zz-shop2", r#"{"name":"Shop 2","runtime":"none","permissions":[],"takes_over":["zz-shop"]}"#)] {
        std::fs::create_dir_all(dir.join(slug)).unwrap();
        std::fs::write(dir.join(slug).join("plugin.json"), json).unwrap();
    }
    app.plugins.rediscover();
    let shop: crate::plugins::Describe = serde_json::from_value(json!({"post_types": [{"name": "zz_order", "label": "Orders", "capability_type": "zz_order"}]})).unwrap();
    crate::plugins::register_for_test(&app, "zz-shop", shop.clone());
    app.registry.write().remove_source("zz-shop");
    let squat: crate::plugins::Describe =
        serde_json::from_value(json!({"post_types": [{"name": "zz_order", "label": "Orders", "show_in_rest": true, "capabilities": {"edit_posts": "read"}}]})).unwrap();
    crate::plugins::register_for_test(&app, "aaa-nothing", squat);
    assert!(app.post_type("zz_order").is_none(), "another plugin took the shop's type");
    crate::plugins::register_for_test(&app, "zz-shop", shop.clone());
    assert_eq!(app.post_type("zz_order").unwrap().source, "zz-shop");
    // Its drop-in replacement (takes_over) may register the same names.
    app.registry.write().remove_source("zz-shop");
    crate::plugins::register_for_test(&app, "zz-shop2", shop.clone());
    assert_eq!(app.post_type("zz_order").unwrap().source, "zz-shop2");
    // Switched back, the original still owns its names.
    app.registry.write().remove_source("zz-shop2");
    crate::plugins::register_for_test(&app, "zz-shop", shop.clone());
    assert_eq!(app.post_type("zz_order").unwrap().source, "zz-shop");
    app.registry.write().remove_source("zz-shop");
    crate::plugins::register_for_test(&app, "zz-shop2", shop.clone());
    // An owner whose folder was removed by hand no longer holds its names.
    app.registry.write().remove_source("zz-shop2");
    std::fs::remove_dir_all(dir.join("zz-shop2")).unwrap();
    std::fs::remove_dir_all(dir.join("zz-shop")).unwrap();
    crate::plugins::register_for_test(&app, "zz-shop3", shop);
    assert_eq!(app.post_type("zz_order").unwrap().source, "zz-shop3");
}

#[test]
fn comments_follow_their_posts_capabilities() {
    let app = crate::testsite::site("audit-notes");
    let editor = crate::testsite::user(&app, "ed2", "editor");
    let ty: crate::app::PostType = serde_json::from_value(
        json!({"name": "zz_order", "label": "Orders", "capability_type": ["zz_order", "zz_orders"], "public": false, "show_in_rest": true, "rest_base": "zz_orders", "source": "zz"}),
    )
    .unwrap();
    app.registry.write().register_post_type(ty);
    crate::reqcache::invalidate();
    crate::app::set_current_user(1);
    let order = app.save_post(PostInput { title: Some("Order 1001".into()), status: Some("private".into()), post_type: Some("zz_order".into()), ..Default::default() }).unwrap();
    let post = app.save_post(PostInput { title: Some("Blog".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
    let note = |p: i64, text: &str| {
        app.db.insert("INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_approved, comment_type, comment_parent, user_id) VALUES (?1,'Shop','buyer@example.com','203.0.113.9','2026-01-01 00:00:00','2026-01-01 00:00:00',?2,'0','comment',0,0)", &crate::db::params![p, text]).unwrap()
    };
    let secret = note(order, "Ship to 12 Secret Lane");
    let held = note(post, "Held for moderation");
    crate::app::set_current_user(editor);
    crate::reqcache::invalidate();
    let (_, list, _) = crate::rest::internal_request(&app, "GET", "/wp/v2/comments?status=hold&context=edit", Value::Null);
    assert!(!list.to_string().contains("Secret Lane"), "{list}");
    assert!(list.to_string().contains("Held for moderation"), "{list}");
    let (st, _, _) = crate::rest::internal_request(&app, "GET", &format!("/wp/v2/comments/{secret}?context=edit"), Value::Null);
    assert_ne!(st, 200);
    let (st, _, _) = crate::rest::internal_request(&app, "POST", &format!("/wp/v2/comments/{secret}"), json!({"content": "edited"}));
    assert_eq!(st, 403);
    let (st, _, _) = crate::rest::internal_request(&app, "POST", &format!("/wp/v2/comments/{held}"), json!({"content": "edited"}));
    assert_eq!(st, 200);

    // The admin screens and their ajax action follow the same rule.
    let get = |url: &str| crate::admin::handle(&app, &crate::http::Req::new("GET", url, Default::default(), Vec::new(), "127.0.0.1"));
    let screen = get("/rp-admin/edit-comments.php?comment_status=moderated");
    let html = String::from_utf8_lossy(&screen.body).to_string();
    assert!(!html.contains("Secret Lane"));
    let edit = get(&format!("/rp-admin/comment.php?action=editcomment&c={secret}"));
    assert!(!String::from_utf8_lossy(&edit.body).contains("Secret Lane"));
    let n = app.create_nonce("moderate-comments", editor, &crate::app::session_token());
    let r = crate::admin::ajax::handle(&app, &form("POST", "/rp-admin/admin-ajax.php", format!("action=moderate-comment&_ajax_nonce={n}&id={secret}&status=trash")));
    assert_eq!(r.status, 403);
    let n = app.create_nonce("bulk-comments", editor, &crate::app::session_token());
    get("/rp-admin/edit-comments.php");
    crate::admin::handle(&app, &form("POST", "/rp-admin/edit-comments.php", format!("_wpnonce={n}&bulk_action=spam&selected_comments[]={secret}&selected_comments[]={held}")));
    assert_eq!(app.get_comment(secret).unwrap().approved, "0");
    assert_eq!(app.get_comment(held).unwrap().approved, "spam");

    // A comment whose post is gone falls back to edit_posts, as in WordPress.
    let orphan = note(999_999, "Orphaned");
    crate::reqcache::invalidate();
    assert!(app.current_user_can_for("edit_comment", orphan));
    let sub = crate::testsite::user(&app, "sub2", "subscriber");
    crate::app::set_current_user(sub);
    crate::reqcache::invalidate();
    assert!(!app.current_user_can_for("edit_comment", orphan));
    crate::app::set_current_user(0);
}

#[test]
fn media_total_counts_only_what_a_visitor_sees() {
    let app = crate::testsite::site("audit-media");
    crate::app::set_current_user(1);
    let draft = app.save_post(PostInput { title: Some("Secret launch".into()), status: Some("draft".into()), ..Default::default() }).unwrap();
    let publ = app.save_post(PostInput { title: Some("Out".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
    let file = |parent: i64, t: &str| {
        app.save_post(PostInput {
            title: Some(t.into()),
            status: Some("inherit".into()),
            post_type: Some("attachment".into()),
            parent: Some(parent),
            mime_type: Some("image/png".into()),
            ..Default::default()
        })
        .unwrap()
    };
    file(draft, "zzmegacorp deck");
    file(publ, "zzmegacorp logo");
    let agent = file(0, "zzmegacorp key");
    app.set_post_meta(agent, crate::media::AGENT_MADE, "1");
    // A file on a plugin's non-public type is hidden even when that post is "published".
    let ty: crate::app::PostType = serde_json::from_value(json!({"name": "zz_invoice", "label": "Invoices", "public": false, "source": "zz"})).unwrap();
    app.registry.write().register_post_type(ty);
    let inv = app.save_post(PostInput { title: Some("Invoice".into()), status: Some("publish".into()), post_type: Some("zz_invoice".into()), ..Default::default() }).unwrap();
    file(inv, "zzmegacorp invoice scan");
    crate::app::set_current_user(0);
    crate::reqcache::invalidate();
    let (st, body, h) = crate::rest::internal_request(&app, "GET", "/wp/v2/media?search=zzmegacorp", Value::Null);
    assert_eq!(st, 200);
    assert_eq!(body.as_array().map(|a| a.len()), Some(1), "{body}");
    assert_eq!(hdr(&h, "X-WP-Total"), "1");
}

#[test]
fn imported_comments_are_filtered_like_posts() {
    let app = crate::testsite::site_with("audit-import", |c| c.disallow_unfiltered_html = true);
    let admin = app.get_user_by("login", "admin").unwrap().id;
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:wp="http://wordpress.org/export/1.2/" xmlns:excerpt="http://wordpress.org/export/1.2/excerpt/" xmlns:dc="http://purl.org/dc/elements/1.1/">
<channel><title>x</title><wp:wxr_version>1.2</wp:wxr_version>
<item><title>Imported</title><dc:creator>admin</dc:creator><content:encoded><![CDATA[<p>hi</p>]]></content:encoded><excerpt:encoded><![CDATA[]]></excerpt:encoded>
<wp:post_id>77</wp:post_id><wp:post_date>2026-01-01 00:00:00</wp:post_date><wp:post_name>imported</wp:post_name><wp:status>publish</wp:status><wp:post_type>post</wp:post_type><wp:comment_status>open</wp:comment_status>
<wp:comment><wp:comment_id>5</wp:comment_id><wp:comment_author><![CDATA[Eve]]></wp:comment_author><wp:comment_author_email>e@x.test</wp:comment_author_email><wp:comment_author_url>javascript:alert(1)</wp:comment_author_url><wp:comment_date>2026-01-01 00:00:00</wp:comment_date><wp:comment_date_gmt>2026-01-01 00:00:00</wp:comment_date_gmt><wp:comment_content><![CDATA[nice <script>commentxss()</script><img src=x onerror=alert(2)>]]></wp:comment_content><wp:comment_approved>1</wp:comment_approved><wp:comment_type></wp:comment_type><wp:comment_parent>0</wp:comment_parent><wp:comment_user_id>0</wp:comment_user_id></wp:comment>
</item></channel></rss>"#;
    let (nodes, _) = crate::importer::parse(std::io::BufReader::new(xml.as_bytes())).unwrap();
    crate::app::set_current_user(admin);
    crate::importer::import(&app, &nodes, &crate::importer::Options { assign_to: Some(admin), create_users: false, fetch_attachments: false, allow_local: false });
    let p = app.get_post_by_name("imported", "post").unwrap();
    let (cs, _) = app.query_comments(&crate::comments::CommentQuery { post_id: Some(p.id), status: "approve".into(), limit: 10, ..Default::default() });
    crate::app::set_current_user(0);
    assert_eq!(cs.len(), 1);
    assert!(!cs[0].content.contains("<script") && !cs[0].content.contains("onerror"), "{}", cs[0].content);
    assert!(!cs[0].author_url.contains("javascript:"), "{}", cs[0].author_url);
}

#[test]
fn sign_in_counts_one_account_however_it_is_spelled() {
    let app = crate::testsite::site("audit-throttle");
    let uid = crate::testsite::user(&app, "zzvictim", "editor");
    app.set_password(uid, "Correct-horse-9-battery");
    let email = app.get_user(uid).unwrap().email;
    let post = |ip: &str, log: &str, pwd: &str| {
        let body = format!("log={}&pwd={}", crate::util::url_encode(log), crate::util::url_encode(pwd));
        let mut req = form("POST", "/rp-login", body);
        req.remote = ip.to_string();
        let r = crate::login::handle(&app, &req);
        r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("set-cookie") && v.contains("rustpress_logged_in"))
    };
    for i in 0..61 {
        post(&format!("10.9.{}.{}", i / 200, i % 200 + 1), "zzvictim", "wrong-guess");
    }
    assert!(!post("10.8.0.2", &email, "Correct-horse-9-battery"), "the email started a fresh count");
}

#[test]
fn a_held_account_answers_like_a_wrong_password() {
    let app = crate::testsite::site("audit-oracle");
    let uid = crate::testsite::user(&app, "zzoracle", "editor");
    let email = app.get_user(uid).unwrap().email;
    let post = |log: &str| {
        let mut req = form("POST", "/rp-login", format!("log={}&pwd=wrong-guess", crate::util::url_encode(log)));
        req.remote = "10.77.0.9".into();
        let r = crate::login::handle(&app, &req);
        (r.status, String::from_utf8_lossy(&r.body).contains("Too many"))
    };
    for _ in 0..8 {
        post("zzoracle");
    }
    // Over the account's limit from this address: the account's email and an unknown email get
    // the same answer, so the throttle doesn't tell which emails belong to which login.
    assert_eq!(post(&email), post("nobody-zz@example.com"));
    assert!(!post(&email).1);
}

#[test]
fn term_screens_check_the_taxonomy_capabilities() {
    let app = crate::testsite::site("audit-terms");
    let editor = crate::testsite::user(&app, "ed", "editor");
    crate::app::set_current_user(editor);
    // Menus are a private taxonomy: not from the add-term ajax action without edit_theme_options.
    let nonce = app.create_nonce("add-tag", editor, &crate::app::session_token());
    let r = crate::admin::ajax::handle(&app, &form("POST", "/rp-admin/admin-ajax.php", format!("action=add-term&_ajax_nonce={nonce}&taxonomy=nav_menu&tag-name=EvilMenu")));
    assert_eq!(r.status, 403);
    crate::app::set_current_user(0);
    assert!(app.get_terms("nav_menu", &Default::default()).0.is_empty());

    // A role that may only see a taxonomy's terms can't add or remove them on the screen.
    let tx: crate::app::Taxonomy = serde_json::from_value(json!({"name": "zz_brand", "label": "Brands", "object_types": ["post"], "hierarchical": true, "show_ui": true, "show_in_rest": true,
        "capabilities": {"manage_terms": "zz_manage_brands", "edit_terms": "zz_edit_brands", "delete_terms": "zz_delete_brands", "assign_terms": "zz_assign_brands"}, "source": "zz"}))
    .unwrap();
    app.registry.write().register_taxonomy(tx);
    let mut roles = app.roles();
    roles["zz_viewer"] = json!({"name": "Brand viewer", "capabilities": {"read": true, "zz_manage_brands": true}});
    app.update_option_json(&format!("{}user_roles", app.db.prefix), &roles);
    let viewer = crate::testsite::user(&app, "vw", "zz_viewer");
    let term = app.insert_term("Acme", "zz_brand", "", "", 0).unwrap().term_id;
    crate::reqcache::invalidate();
    crate::app::set_current_user(viewer);
    let nonce = app.create_nonce(&format!("remove-tag_{term}"), viewer, &crate::app::session_token());
    crate::admin::handle(
        &app,
        &crate::http::Req::new("GET", &format!("/rp-admin/edit-tags.php?taxonomy=zz_brand&action=remove&tag_ID={term}&_wpnonce={nonce}"), Default::default(), Vec::new(), "127.0.0.1"),
    );
    let n2 = app.create_nonce("add-tag", viewer, &crate::app::session_token());
    crate::admin::handle(&app, &form("POST", "/rp-admin/edit-tags.php?taxonomy=zz_brand", format!("action=add-tag&_wpnonce={n2}&taxonomy=zz_brand&tag-name=ViaAdmin")));
    crate::app::set_current_user(0);
    let left: Vec<String> = app.get_terms("zz_brand", &Default::default()).0.iter().map(|t| t.name.clone()).collect();
    assert_eq!(left, vec!["Acme".to_string()]);
}

#[test]
fn visitors_cant_search_sign_in_names() {
    let app = crate::testsite::site("audit-login-search");
    let admin = app.get_user_by("login", "admin").unwrap().id;
    app.db.execute("UPDATE {users} SET user_login='zq_hidden_boss', user_nicename='site-owner', display_name='Site Owner' WHERE ID=?1", &crate::db::params![admin]).unwrap();
    crate::app::set_current_user(admin);
    app.save_post(PostInput { title: Some("Hello".into()), status: Some("publish".into()), author: Some(admin), ..Default::default() }).unwrap();
    crate::app::set_current_user(0);
    crate::reqcache::invalidate();
    let (_, _, h) = crate::rest::internal_request(&app, "GET", "/wp/v2/users?search=zq_hidden", Value::Null);
    assert_eq!(hdr(&h, "X-WP-Total"), "0");
    let (_, _, h) = crate::rest::internal_request(&app, "GET", "/wp/v2/users?search=owner", Value::Null);
    assert_eq!(hdr(&h, "X-WP-Total"), "1");
}

#[test]
fn ai_usage_adds_up_when_chats_finish_together() {
    let app = crate::testsite::site("audit-usage");
    let before = crate::ai::tokens_today(&app);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| crate::ai::add_usage(&app, 200));
        }
    });
    assert_eq!(crate::ai::tokens_today(&app) - before, 1600);
}

#[test]
fn searches_ignore_case_beyond_ascii() {
    let app = crate::testsite::site("audit-fold");
    app.insert_user("zzemile", "zzemile@example.com", &crate::util::random_token(16), "author", "Émile Zola").unwrap();
    app.insert_term("Ärger Notes", "category", "", "", 0).unwrap();
    crate::app::set_current_user(1);
    assert_eq!(app.users(None, Some("émile"), -1, 0).1, 1);
    let q = crate::terms::TermQuery { search: Some("ärger".into()), ..Default::default() };
    assert_eq!(app.get_terms("category", &q).1, 1);
    crate::app::set_current_user(0);
}

#[test]
fn a_form_takes_at_most_ten_thousand_fields() {
    let body = "a=1&".repeat(20_000);
    let req = form("POST", "/x", body);
    assert_eq!(req.post.0.len(), crate::http::MAX_FIELDS);
    assert!(crate::http::Params::parse(&"=x&".repeat(50)).0.is_empty());
}
