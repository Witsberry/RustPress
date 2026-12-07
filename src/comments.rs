//! Comments and moderation (comment.php, wp-comments-post.php).

use crate::app::{current_user_id, App};
use crate::db::{params, MetaType, Row, Val};
use crate::hooks;
use crate::util;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize, Default)]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub author: String,
    pub author_email: String,
    pub author_url: String,
    pub author_ip: String,
    pub date: String,
    pub date_gmt: String,
    pub content: String,
    pub approved: String,
    pub agent: String,
    pub comment_type: String,
    pub parent: i64,
    pub user_id: i64,
}

const COLS: &str = "comment_ID, comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_approved, comment_agent, comment_type, comment_parent, user_id";

fn row(r: &Row) -> Comment {
    Comment {
        id: r.i64(0),
        post_id: r.i64(1),
        author: r.str(2),
        author_email: r.str(3),
        author_url: r.str(4),
        author_ip: r.str(5),
        date: r.str(6),
        date_gmt: r.str(7),
        content: r.str(8),
        approved: r.str(9),
        agent: r.str(10),
        comment_type: r.str(11),
        parent: r.i64(12),
        user_id: r.i64(13),
    }
}

#[derive(Clone, Debug, Default)]
pub struct CommentQuery {
    pub post_id: Option<i64>,
    /// "approve" (1), "hold" (0), "spam", "trash" or "all".
    pub status: String,
    pub parent: Option<i64>,
    pub search: Option<String>,
    pub author_email: Option<String>,
    pub user_id: Option<i64>,
    /// Only comments of these types (`comment` with the old empty type, `review`, `pings`…); none:
    /// every type; an empty list: nothing.
    pub comment_types: Option<Vec<String>>,
    pub limit: i64,
    pub offset: i64,
    pub order: String,
    /// Only comments on published posts without a password, and search not by email: what a
    /// visitor may see (lists, counts and searches alike).
    pub public_only: bool,
    /// The caller doesn't use the total (widgets, feeds): it isn't counted (0 is returned).
    pub no_total: bool,
}

/// The MySQL index a comment list is steered to (see query_comments), if any: a post's
/// comments by post; reviews or other types besides `comment` by type; recent public comments
/// by date, only when nothing narrower (a parent, an author, a search) is asked, which has its
/// own better index.
fn hint_index(q: &CommentQuery) -> Option<&'static str> {
    let narrower = q.parent.is_some() || q.user_id.is_some() || q.author_email.is_some() || !q.search.as_deref().unwrap_or("").is_empty();
    if q.post_id.is_some() {
        Some("comment_post_ID")
    } else if !narrower && q.comment_types.as_ref().is_some_and(|t| !t.iter().any(|x| x == "comment" || x == "comments")) {
        // Reviews or another rare (or unknown) type site-wide: by type, not by walking every
        // comment's date (never for the default `comment` lists, most rows).
        Some("type_approved_date")
    } else if q.public_only && q.limit > 0 && !narrower {
        Some("comment_approved_date_gmt")
    } else {
        None
    }
}

#[cfg(test)]
mod hint_tests {
    #[test]
    fn date_index_only_for_plain_recent_lists() {
        let recent = super::CommentQuery { public_only: true, limit: 5, ..Default::default() };
        assert_eq!(super::hint_index(&recent), Some("comment_approved_date_gmt"));
        assert_eq!(super::hint_index(&super::CommentQuery { post_id: Some(1), ..Default::default() }), Some("comment_post_ID"));
        let reviews = super::CommentQuery { comment_types: Some(vec!["review".into()]), public_only: true, limit: 5, ..Default::default() };
        assert_eq!(super::hint_index(&reviews), Some("type_approved_date"));
        let plain = super::CommentQuery { comment_types: Some(vec!["comment".into()]), public_only: true, limit: 5, ..Default::default() };
        assert_eq!(super::hint_index(&plain), Some("comment_approved_date_gmt"));
        for narrower in [
            super::CommentQuery { parent: Some(3), ..super::CommentQuery { public_only: true, limit: 5, ..Default::default() } },
            super::CommentQuery { user_id: Some(3), public_only: true, limit: 5, ..Default::default() },
            super::CommentQuery { author_email: Some("a@b.c".into()), public_only: true, limit: 5, ..Default::default() },
            super::CommentQuery { search: Some("x".into()), public_only: true, limit: 5, ..Default::default() },
            super::CommentQuery { public_only: false, limit: 5, ..Default::default() },
        ] {
            assert_eq!(super::hint_index(&narrower), None);
        }
    }
}

#[derive(Default)]
pub struct NewComment {
    pub post_id: i64,
    pub author: String,
    pub email: String,
    pub url: String,
    pub content: String,
    pub parent: i64,
    pub ip: String,
    pub agent: String,
    /// `comment` when empty; a plugin's type (`review`) otherwise.
    pub comment_type: String,
    /// Comment meta written with the comment, before `comment_post` / `wp_insert_comment` fire
    /// (a review's rating is there when a plugin recounts the average).
    pub meta: Vec<(String, String)>,
    /// Other fields the form sent (from plugins' comment_form fields: captcha, consent…).
    pub fields: serde_json::Value,
    /// Sent from the admin or the API (which need the admin's nonce): an `unfiltered_html` user's
    /// HTML is kept. From the public comment form it is always filtered, because any script on the
    /// public page (a plugin's or a theme's) could post there as a signed-in administrator.
    pub trusted_context: bool,
}

/// A comment type name: lowercase letters, digits, `_` and `-`, at most 20 (the column's size).
pub fn valid_comment_type(t: &str) -> bool {
    !t.is_empty() && t.len() <= 20 && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Held or spam comments added in this process (they don't move the page generation).
static HELD_ADDED: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// What kept comment counts are checked against: the page generation, and held comments added
/// since (which leave the generation alone).
pub fn counts_generation() -> i64 {
    crate::cache::page_generation().wrapping_mul(1 << 24).wrapping_add(HELD_ADDED.load(std::sync::atomic::Ordering::Relaxed))
}

impl App {
    pub fn get_comment(&self, id: i64) -> Option<Comment> {
        self.db.row(&format!("SELECT {COLS} FROM {{comments}} WHERE comment_ID=?1"), &params![id]).map(|r| row(&r))
    }

    pub fn query_comments(&self, q: &CommentQuery) -> (Vec<Comment>, i64) {
        let mut wh: Vec<String> = Vec::new();
        let mut args: Vec<Val> = Vec::new();
        if let Some(p) = q.post_id {
            wh.push("comment_post_ID=?".into());
            args.push(Val::Int(p));
        }
        match q.status.as_str() {
            "approve" | "approved" | "1" | "" => wh.push("comment_approved='1'".into()),
            "hold" | "0" => wh.push("comment_approved='0'".into()),
            "spam" => wh.push("comment_approved='spam'".into()),
            "trash" => wh.push("comment_approved='trash'".into()),
            _ => wh.push("comment_approved IN ('0','1')".into()),
        }
        if let Some(p) = q.parent {
            wh.push("comment_parent=?".into());
            args.push(Val::Int(p));
        }
        if q.public_only {
            // EXISTS on the post's primary key, not `IN (SELECT …)`: a short list newest first walks
            // the (comment_approved, comment_date_gmt) index and looks up each comment's post,
            // instead of first reading every published post.
            let posts = self.db.t("posts");
            wh.push(format!("EXISTS (SELECT 1 FROM {posts} cp WHERE cp.ID=comment_post_ID AND cp.post_status='publish' AND cp.post_password='')"));
        }
        if let Some(s) = q.search.as_ref().filter(|s| !s.is_empty()) {
            let like = format!("%{}%", s.to_lowercase().replace('!', "!!").replace('%', "!%").replace('_', "!_"));
            if q.public_only {
                wh.push("(LOWER(comment_content) LIKE ? ESCAPE '!' OR LOWER(comment_author) LIKE ? ESCAPE '!')".into());
                args.extend([Val::Text(like.clone()), Val::Text(like)]);
            } else {
                wh.push("(LOWER(comment_content) LIKE ? ESCAPE '!' OR LOWER(comment_author) LIKE ? ESCAPE '!' OR LOWER(comment_author_email) LIKE ? ESCAPE '!')".into());
                args.extend([Val::Text(like.clone()), Val::Text(like.clone()), Val::Text(like)]);
            }
        }
        if let Some(e) = &q.author_email {
            wh.push("comment_author_email=?".into());
            args.push(Val::Text(e.clone()));
        }
        if let Some(types) = q.comment_types.as_ref() {
            // As WP_Comment_Query: `comment` is also the empty type of older databases, `pings`
            // is pingback and trackback; no valid type matches nothing.
            let mut names: Vec<&str> = Vec::new();
            for t in types {
                match t.as_str() {
                    "comment" | "comments" => names.extend(["comment", ""]),
                    "pings" => names.extend(["pingback", "trackback"]),
                    other => names.push(other),
                }
            }
            if names.is_empty() {
                wh.push("1=0".into());
            } else {
                wh.push(format!("comment_type IN ({})", vec!["?"; names.len()].join(",")));
                args.extend(names.iter().map(|t| Val::Text(t.to_string())));
            }
        }
        if let Some(u) = q.user_id {
            wh.push("user_id=?".into());
            args.push(Val::Int(u));
        }
        let w = if wh.is_empty() { "1=1".into() } else { wh.join(" AND ") };
        let order = if q.order.eq_ignore_ascii_case("asc") { "ASC" } else { "DESC" };
        // Counting reads every matching comment: kept per finished query until content changes.
        let total: i64 = if q.no_total {
            0
        } else {
            crate::posts::kept_count(format!("{}|{}|comments|{w}|{args:?}", self.db.description, self.db.prefix), || {
                self.db.query_i64(&format!("SELECT COUNT(*) FROM {} WHERE {w}", self.db.t("comments")), &args)
            })
        };
        let limit = if q.limit <= 0 { String::new() } else { format!(" LIMIT {} OFFSET {}", q.limit, q.offset.max(0)) };
        // One post's comments: MySQL would otherwise walk the approved/date index (it matches the
        // order) through most comments on the site, instead of the post's few.
        // Recent public comments (widget, comments feed), nothing narrower asked: MySQL would join every published post's
        // comments and sort them all (about 0.9 s at 200k comments) instead of walking the date
        // index newest first and checking each comment's post (under 1 ms).
        let hint = hint_index(q).map(|i| self.db.force_index("comments", i)).unwrap_or_default();
        let sql = format!("SELECT {COLS} FROM {}{hint} WHERE {w} ORDER BY comment_date_gmt {order}, comment_ID {order}{limit}", self.db.t("comments"));
        let list = self.db.rows(&sql, &args).iter().map(row).collect();
        (list, total)
    }

    /// Comments by status (approved, held, spam, trash): kept until content changes, per site,
    /// at most a minute.
    pub fn comment_counts(&self) -> Vec<(String, i64)> {
        let generation = counts_generation();
        type Kept = std::collections::HashMap<String, (i64, std::time::Instant, Vec<(String, i64)>)>;
        static KEPT: std::sync::LazyLock<parking_lot::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);
        let site = format!("{}|{}", self.db.description, self.db.prefix);
        // `generation` is read before the query: a change while it runs leaves the answer under
        // the old one.
        if let Some((g, at, v)) = KEPT.lock().get(&site) {
            if *g == generation && at.elapsed() < std::time::Duration::from_secs(60) {
                return v.clone();
            }
        }
        let v: Vec<(String, i64)> = self.db.rows("SELECT comment_approved, COUNT(*) FROM {comments} GROUP BY comment_approved", &[]).iter().map(|r| (r.str(0), r.i64(1))).collect();
        let mut kept = KEPT.lock();
        if kept.len() > 100 {
            kept.clear();
        }
        kept.insert(site, (generation, std::time::Instant::now(), v.clone()));
        v
    }

    /// wp_handle_comment_submission() + wp_new_comment(): returns the comment id.
    pub fn submit_comment(&self, mut c: NewComment) -> Result<i64, String> {
        // preprocess_comment: plugins may change a comment or refuse it ({"error": "…"}: spam, captcha).
        if self.hooks.has("preprocess_comment") {
            let v = hooks::apply_filters(
                self,
                "preprocess_comment",
                json!({"post_id": c.post_id, "author": c.author, "email": c.email, "url": c.url, "content": c.content, "parent": c.parent, "ip": c.ip, "agent": c.agent, "type": if c.comment_type.is_empty() { "comment" } else { c.comment_type.as_str() }}),
                &[c.fields.clone()],
            );
            if let Some(e) = v["error"].as_str().filter(|e| !e.is_empty()) {
                return Err(e.to_string());
            }
            for (field, slot) in [("author", &mut c.author), ("email", &mut c.email), ("url", &mut c.url), ("content", &mut c.content)] {
                if let Some(s) = v[field].as_str() {
                    *slot = s.to_string();
                }
            }
            // A plugin may set the type (WooCommerce makes comments on products `review`s); only
            // the filter can, never a field the visitor sends.
            if let Some(t) = v["type"].as_str().or(v["comment_type"].as_str()).filter(|t| valid_comment_type(t)) {
                c.comment_type = t.to_string();
            }
        }
        let post = self.get_post(c.post_id).ok_or("Sorry, comments are not allowed on this item.")?;
        if !self.comments_open(&post) {
            return Err("Sorry, comments are closed for this item.".into());
        }
        // Published: anyone; private: readers of it; drafts and the rest: people who may edit it.
        let allowed = match post.status.as_str() {
            "publish" => true,
            "private" => self.current_user_can_for("read_post", post.id),
            _ => self.current_user_can_for("edit_post", post.id),
        };
        if !allowed {
            return Err("Sorry, comments are not allowed on this item.".into());
        }
        let uid = current_user_id();
        if let Some(u) = self.get_user(uid) {
            c.author = u.display_name.clone();
            c.email = u.email.clone();
            c.url = u.url.clone();
        } else {
            if self.opt_bool("comment_registration") {
                return Err("Sorry, you must be logged in to comment.".into());
            }
            if self.opt_bool("require_name_email") && (c.author.trim().is_empty() || c.email.trim().is_empty()) {
                return Err("<strong>Error:</strong> Please fill the required fields.".into());
            }
            if !c.email.is_empty() && !util::is_email(&c.email) {
                return Err("<strong>Error:</strong> Please enter a valid email address.".into());
            }
        }
        if c.content.trim().is_empty() {
            return Err("<strong>Error:</strong> Please type your comment text.".into());
        }
        let moderator = uid > 0 && self.user_can(uid, "moderate_comments", None);
        // Flood check (wp_check_comment_flood): a few comments a minute per network, so nobody can
        // fill the moderation queue or the admin's inbox.
        if !moderator {
            let minute = chrono::Utc::now().timestamp() / 60;
            let n = crate::cache::get().incr_ttl(&format!("comment-flood:{}:{minute}", crate::throttle::net(&c.ip)), 1, 120).unwrap_or(0);
            if n > 5 {
                return Err("<strong>Error:</strong> You are posting comments too quickly. Slow down.".into());
            }
        }
        // A reply belongs to an existing comment on the same post, within a sane depth.
        if c.parent != 0 {
            let mut depth = 1;
            let mut at = c.parent;
            loop {
                let Some(parent) = self.get_comment(at) else { return Err("<strong>Error:</strong> The comment you replied to doesn't exist.".into()) };
                if parent.post_id != c.post_id {
                    return Err("<strong>Error:</strong> The comment you replied to is on another post.".into());
                }
                if parent.parent == 0 {
                    break;
                }
                depth += 1;
                at = parent.parent;
                if depth > 50 {
                    return Err("<strong>Error:</strong> That reply is too deep.".into());
                }
            }
        }
        if c.content.len() > 65525 {
            return Err("<strong>Error:</strong> Your comment is too long.".into());
        }
        let content = hooks::filter_str(self, "pre_comment_content", &c.content, &[]);
        let content = if c.trusted_context && self.user_can(uid, "unfiltered_html", None) { content } else { util::kses(&content) };
        // Duplicate detection (wp_allow_comment).
        let dup = self.db.query_i64(
            "SELECT COUNT(*) FROM {comments} WHERE comment_post_ID=?1 AND comment_content=?2 AND (comment_author=?3 OR comment_author_email=?4)",
            &params![c.post_id, content, c.author, c.email],
        );
        if dup > 0 {
            return Err("Duplicate comment detected; it looks as though you’ve already said that!".into());
        }
        let approved = self.comment_approval(uid, &c.author, &c.email);
        // Discussion settings: words that send a comment to the trash or to moderation, and too many links.
        let approved = if moderator {
            approved
        } else {
            let hay = format!("{}\n{}\n{}\n{}\n{}\n{}", c.author, c.email, c.url, content, c.ip, c.agent).to_lowercase();
            let hits = |opt: &str| self.opt(opt).lines().map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).any(|w| hay.contains(&w));
            let links = content.matches("<a ").count() + content.matches("http://").count().max(content.matches("https://").count());
            let max_links = self.opt_i64("comment_max_links", 2);
            if hits("disallowed_keys") {
                "trash".to_string()
            } else if hits("moderation_keys") || (max_links > 0 && links as i64 > max_links) {
                "0".to_string()
            } else {
                approved
            }
        };
        let approved = hooks::filter_str(self, "pre_comment_approved", &approved, &[json!({"comment_author": c.author, "comment_content": content})]);
        let now_local = util::mysql(&util::now_local(self.gmt_offset()));
        let now_gmt = util::mysql(&util::now_gmt());
        let insert = || {
            let id = self
                .db
                .insert(
                    "INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_approved, comment_agent, comment_type, comment_parent, user_id) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                    &params![c.post_id, c.author.trim(), c.email.trim(), util::esc_url(&c.url), c.ip, now_local, now_gmt, content, approved, c.agent, if c.comment_type.is_empty() { "comment" } else { c.comment_type.as_str() }, c.parent, uid],
                )
                .map_err(|e| e.to_string())?;
            for (k, v) in &c.meta {
                self.db.update_meta(MetaType::Comment, id, k, v);
            }
            self.update_comment_count(c.post_id);
            Ok::<i64, String>(id)
        };
        // A held or spam comment changes no public page: it doesn't empty the page cache, the
        // CDN or start a static export (any visitor could otherwise do that at will). The
        // admin's comment counts still see it.
        let id = if approved == "1" {
            insert()?
        } else {
            let id = crate::pagecache::quietly(insert)?;
            HELD_ADDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            id
        };
        hooks::do_action(self, "comment_post", &[json!(id), json!(approved)]);
        hooks::do_action(self, "wp_insert_comment", &[json!(id), serde_json::to_value(self.get_comment(id)).unwrap_or(Value::Null)]);
        crate::mail::comment_notice(self, id);
        if approved == "0" {
            let title = self.get_post(c.post_id).map(|p| util::decode_entities(&p.title)).unwrap_or_default();
            crate::notify::push_admins(
                self,
                "comment",
                "A comment is waiting for moderation",
                &format!("{} on “{title}”: {}", c.author.trim(), util::strip_tags(&content).chars().take(140).collect::<String>()),
                &self.admin_url("edit-comments.php?comment_status=moderated"),
                "comments-moderation",
            );
        }
        Ok(id)
    }

    /// wp_allow_comment()/check_comment(): "1" approved, "0" held for moderation.
    fn comment_approval(&self, uid: i64, author: &str, email: &str) -> String {
        if uid > 0 && self.user_can(uid, "moderate_comments", None) {
            return "1".into();
        }
        if self.opt_bool("comment_moderation") {
            return "0".into();
        }
        if self.opt_bool("comment_previously_approved") {
            // Name and email together, as WordPress does (an email alone is easy to guess).
            let ok = !email.is_empty()
                && self.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE comment_author=?1 AND comment_author_email=?2 AND comment_approved='1'", &params![author.trim(), email.trim()]) > 0;
            if !ok && uid == 0 {
                return "0".into();
            }
        }
        "1".into()
    }

    pub fn comments_open(&self, p: &crate::posts::Post) -> bool {
        if self.read_only() {
            return false; // read-only mode: comments are shown, the form isn't
        }
        let mut open = p.comment_status == "open";
        let days = self.opt_i64("close_comments_days_old", 14);
        if open && self.opt_bool("close_comments_for_old_posts") && p.post_type == "post" {
            if let Some(d) = util::parse_mysql(&p.date_gmt) {
                open = (util::now_gmt() - d).num_days() < days;
            }
        }
        hooks::filter_bool(self, "comments_open", open, &[json!(p.id)])
    }

    /// wp_set_comment_status(): approve, hold, spam, trash.
    pub fn set_comment_status(&self, id: i64, status: &str) -> bool {
        let Some(c) = self.get_comment(id) else { return false };
        let v = match status {
            "approve" | "1" => "1",
            "hold" | "0" | "unapprove" => "0",
            "spam" => "spam",
            "trash" => "trash",
            _ => return false,
        };
        if v == "trash" || v == "spam" {
            self.db.update_meta(MetaType::Comment, id, "_wp_trash_meta_status", &c.approved);
        }
        let _ = self.db.execute("UPDATE {comments} SET comment_approved=?1 WHERE comment_ID=?2", &params![v, id]);
        self.update_comment_count(c.post_id);
        hooks::do_action(self, "wp_set_comment_status", &[json!(id), json!(status)]);
        true
    }

    pub fn untrash_comment(&self, id: i64) -> bool {
        let prev = self.db.get_meta(MetaType::Comment, id, "_wp_trash_meta_status").unwrap_or_else(|| "0".into());
        self.set_comment_status(id, if prev == "1" { "approve" } else { "hold" })
    }

    pub fn update_comment(&self, id: i64, content: Option<&str>, author: Option<&str>, email: Option<&str>, url: Option<&str>) -> bool {
        let Some(c) = self.get_comment(id) else { return false };
        // The same cleaning as new comments, unless the editor may post unfiltered HTML.
        let content = content.map(|t| if self.current_user_can("unfiltered_html") { t.to_string() } else { util::kses(t) });
        let content = content.as_deref();
        let url = url.map(util::esc_url);
        let url = url.as_deref();
        let _ = self.db.execute(
            "UPDATE {comments} SET comment_content=?1, comment_author=?2, comment_author_email=?3, comment_author_url=?4 WHERE comment_ID=?5",
            &params![content.unwrap_or(&c.content), author.unwrap_or(&c.author), email.unwrap_or(&c.author_email), url.unwrap_or(&c.author_url), id],
        );
        hooks::do_action(self, "edit_comment", &[json!(id)]);
        true
    }

    /// A comment's type (`comment`, or a plugin's such as `review`): a plain name, at most 20
    /// characters. Fires no hook: the caller's `update_comment` fires `edit_comment` once.
    pub fn set_comment_type(&self, id: i64, comment_type: &str) -> bool {
        if !valid_comment_type(comment_type) || self.get_comment(id).is_none() {
            return false;
        }
        let _ = self.db.execute("UPDATE {comments} SET comment_type=?1 WHERE comment_ID=?2", &params![comment_type, id]);
        true
    }

    pub fn delete_comment(&self, id: i64, force: bool) -> bool {
        let Some(c) = self.get_comment(id) else { return false };
        if !force && c.approved != "trash" && c.approved != "spam" {
            return self.set_comment_status(id, "trash");
        }
        let _ = self.db.execute("UPDATE {comments} SET comment_parent=?1 WHERE comment_parent=?2", &params![c.parent, id]);
        let _ = self.db.execute("DELETE FROM {comments} WHERE comment_ID=?1", &params![id]);
        self.db.delete_all_meta(MetaType::Comment, id);
        self.update_comment_count(c.post_id);
        hooks::do_action(self, "deleted_comment", &[json!(id)]);
        true
    }

    pub fn update_comment_count(&self, post_id: i64) {
        let n = self.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE comment_post_ID=?1 AND comment_approved='1'", &params![post_id]);
        let _ = self.db.execute("UPDATE {posts} SET comment_count=?1 WHERE ID=?2", &params![n, post_id]);
    }

    pub fn comment_text(&self, c: &Comment) -> String {
        let t = hooks::filter_str(self, "comment_text", &c.content, &[json!(c.id)]);
        util::wpautop(&util::wptexturize(&t))
    }

    pub fn comment_link(&self, c: &Comment) -> String {
        self.get_post(c.post_id).map(|p| format!("{}#comment-{}", self.permalink(&p), c.id)).unwrap_or_default()
    }
}

#[cfg(test)]
mod kept_counts_tests {
    use crate::comments::CommentQuery;

    /// Comment counts and list totals are kept, and follow a new comment and a status change.
    #[test]
    fn comment_counts_follow_changes() {
        let app = crate::testsite::site("comment-counts");
        let p = app.save_post(crate::posts::PostInput { title: Some("C".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        let count = |st: &str| app.comment_counts().iter().find(|(s, _)| s == st).map(|(_, n)| *n).unwrap_or(0);
        let held_total = || app.query_comments(&CommentQuery { status: "hold".into(), ..Default::default() }).1;
        let (approved, held) = (count("1"), count("0"));
        assert_eq!(held_total(), held);
        let c = app
            .db
            .insert(
                "INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_karma, comment_approved, comment_agent, comment_type, comment_parent, user_id) \
                 VALUES (?1, 'A', 'a@example.com', '', '127.0.0.1', '2024-01-01 00:00:00', '2024-01-01 00:00:00', 'Hi', 0, '0', '', 'comment', 0, 0)",
                &crate::params![p],
            )
            .unwrap();
        assert_eq!((count("1"), count("0")), (approved, held + 1));
        assert_eq!(held_total(), held + 1);
        assert!(app.set_comment_status(c, "approve"));
        assert_eq!((count("1"), count("0")), (approved + 1, held));
        assert_eq!(held_total(), held);
    }
}
