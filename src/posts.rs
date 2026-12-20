//! Posts, pages, attachments and custom post types (post.php, class-wp-query.php, link-template.php).

use crate::app::{current_user_id, App};
use crate::db::{params, MetaType, Row, Val};
use crate::hooks;
use crate::util;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize, Default)]
pub struct Post {
    pub id: i64,
    pub author: i64,
    pub date: String,
    pub date_gmt: String,
    pub content: String,
    pub title: String,
    pub excerpt: String,
    pub status: String,
    pub comment_status: String,
    pub ping_status: String,
    pub password: String,
    pub name: String,
    pub modified: String,
    pub modified_gmt: String,
    pub parent: i64,
    pub guid: String,
    pub menu_order: i64,
    pub post_type: String,
    pub mime_type: String,
    pub comment_count: i64,
}

const COLS: &str = "ID, post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_password, post_name, post_modified, post_modified_gmt, post_parent, guid, menu_order, post_type, post_mime_type, comment_count";

fn row(r: &Row) -> Post {
    Post {
        id: r.i64(0),
        author: r.i64(1),
        date: r.str(2),
        date_gmt: r.str(3),
        content: r.str(4),
        title: r.str(5),
        excerpt: r.str(6),
        status: r.str(7),
        comment_status: r.str(8),
        ping_status: r.str(9),
        password: r.str(10),
        name: r.str(11),
        modified: r.str(12),
        modified_gmt: r.str(13),
        parent: r.i64(14),
        guid: r.str(15),
        menu_order: r.i64(16),
        post_type: r.str(17),
        mime_type: r.str(18),
        comment_count: r.i64(19),
    }
}

/// Fields for wp_insert_post(); `None` keeps the stored value on update.
#[derive(Clone, Debug, Default)]
pub struct PostInput {
    pub id: i64,
    pub post_type: Option<String>,
    pub title: Option<String>,
    pub content: Option<String>,
    pub excerpt: Option<String>,
    pub status: Option<String>,
    pub name: Option<String>,
    pub author: Option<i64>,
    pub parent: Option<i64>,
    pub menu_order: Option<i64>,
    pub comment_status: Option<String>,
    pub ping_status: Option<String>,
    pub password: Option<String>,
    pub date: Option<String>,
    pub mime_type: Option<String>,
    pub guid: Option<String>,
    /// taxonomy → term ids
    pub terms: Vec<(String, Vec<i64>)>,
    pub meta: Vec<(String, String)>,
    pub featured_media: Option<i64>,
    pub sticky: Option<bool>,
}

/// One key of an ordering: a column name as WP_Query's orderby takes it, or a meta key.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OrderPart {
    pub by: String,
    /// Order by this meta key's value (as a number when `numeric`).
    pub meta: Option<(String, bool)>,
    pub desc: bool,
}

/// The column WP_Query's orderby names.
fn order_column(by: &str) -> &'static str {
    match by {
        "title" => "p.post_title",
        "modified" => "p.post_modified",
        "menu_order" => "p.menu_order",
        "id" | "ID" => "p.ID",
        "name" | "slug" => "p.post_name",
        "comment_count" => "p.comment_count",
        "author" => "p.post_author",
        "parent" => "p.post_parent",
        "type" => "p.post_type",
        "rand" => "RANDOM()",
        _ => "p.post_date",
    }
}

/// A WP_Query-like request.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PostQuery {
    pub post_type: Vec<String>,
    pub status: Vec<String>,
    /// Left out of an `any` list (plugin statuses hidden from the admin's "All" view).
    pub status_not: Vec<String>,
    pub include: Vec<i64>,
    pub exclude: Vec<i64>,
    pub name: Option<String>,
    pub parent: Option<i64>,
    pub author: Option<i64>,
    pub search: Option<String>,
    /// term_taxonomy ids; a post must have at least one of each group.
    pub tax: Vec<Vec<i64>>,
    pub year: Option<i32>,
    pub month: Option<u32>,
    pub day: Option<u32>,
    pub mime_prefix: Option<String>,
    pub per_page: i64,
    pub page: i64,
    pub orderby: String,
    pub order: String,
    pub sticky_first: bool,
    pub meta_key: Option<(String, Option<String>)>,
    /// WP_Query meta_query / tax_query, already SQL (crate::query) with their parameters.
    #[serde(skip)]
    pub meta_sql: Option<(String, Vec<Val>)>,
    #[serde(skip)]
    pub tax_sql: Option<(String, Vec<Val>)>,
    /// Order by a meta value: (key, as a number).
    pub order_meta: Option<(String, bool)>,
    /// WP_Query's orderby as a list ("menu_order title", or {"price_clause": "ASC", "title": "DESC"}):
    /// used instead of orderby/order when set.
    pub order_parts: Vec<OrderPart>,
    /// More conditions on `p` from WP_Query arguments (date_query, author__in…), already SQL.
    #[serde(skip)]
    pub extra_sql: Vec<(String, Vec<Val>)>,
    /// Skip this many (overrides page).
    pub offset: Option<i64>,
    /// Titles and links only (sitemaps, sidebars, dropdowns): their terms aren't loaded ahead.
    #[serde(skip)]
    pub light: bool,
    /// The caller doesn't use the total (menus, widgets): it isn't counted (0 is returned).
    #[serde(skip)]
    pub no_total: bool,
}

impl Default for PostQuery {
    fn default() -> Self {
        PostQuery {
            post_type: vec!["post".into()],
            status: vec!["publish".into()],
            status_not: vec![],
            include: vec![],
            exclude: vec![],
            name: None,
            parent: None,
            author: None,
            search: None,
            tax: vec![],
            year: None,
            month: None,
            day: None,
            mime_prefix: None,
            per_page: 10,
            page: 1,
            orderby: "date".into(),
            order: "DESC".into(),
            sticky_first: false,
            meta_key: None,
            meta_sql: None,
            tax_sql: None,
            order_meta: None,
            order_parts: vec![],
            extra_sql: vec![],
            offset: None,
            light: false,
            no_total: false,
        }
    }
}

/// How often page views look for scheduled posts that are due (seconds): they go live at most
/// this late.
pub const DUE_CHECK_SECS: i64 = 10;

/// Whether this view should look for due scheduled posts: the first one in each
/// `DUE_CHECK_SECS` window, across processes when the cache is shared. `site` keeps sites apart.
pub(crate) fn due_check_turn(site: &str, now: i64) -> bool {
    static DONE: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, i64>>> = std::sync::LazyLock::new(Default::default);
    let slot = now.div_euclid(DUE_CHECK_SECS);
    {
        let mut done = DONE.lock();
        if done.get(site) == Some(&slot) {
            return false; // this process already checked (or saw it checked) in this window
        }
        if done.len() > 1000 {
            done.clear();
        }
        done.insert(site.to_string(), slot);
    }
    let key = format!("publish-due:{}:{slot}", &crate::util::sha256_hex(site.as_bytes())[..16]);
    let c = crate::cache::get();
    // Looked at first (reading writes nothing), so only the first view of a window writes the
    // counter. A cache that can't be reached: check anyway (posts must go live).
    match c.incr_ttl(&key, 0, (DUE_CHECK_SECS * 2) as u64) {
        Some(n) if n > 0 => false,
        _ => c.incr_ttl(&key, 1, (DUE_CHECK_SECS * 2) as u64).is_none_or(|n| n == 1),
    }
}

/// Kept answers are filed under a 128-bit hash of their key, not the key text: a request can
/// make a huge key (thousands of `include` ids), and 500 of those would hold a lot of memory.
type KeyHash = [u8; 16];

fn key_hash(key: &str) -> KeyHash {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(key.as_bytes());
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// A permalink structure with its `%tag%`s filled in by `value` (None: the tag stays as written).
/// One pass: a value is never searched for tags itself.
fn fill_structure(structure: &str, mut value: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(structure.len() + 32);
    let mut rest = structure;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%').and_then(|j| value(&after[..j]).map(|v| (j, v))) {
            Some((j, v)) => {
                out.push_str(&v);
                rest = &after[j + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

type SearchKept = std::collections::HashMap<KeyHash, (i64, std::time::Instant, Vec<i64>, i64)>;
static SEARCHES: std::sync::LazyLock<parking_lot::Mutex<SearchKept>> = std::sync::LazyLock::new(Default::default);

/// A kept search answer (ids, total) still good: same content generation, under a minute old
/// (other processes' changes reach the generation within about a second; a minute bounds the rest).
fn search_kept(key: &str) -> Option<(Vec<i64>, i64)> {
    let generation = crate::cache::page_generation();
    let h = key_hash(key);
    let kept = SEARCHES.lock();
    let (g, at, ids, total) = kept.get(&h)?;
    (*g == generation && at.elapsed() < std::time::Duration::from_secs(60)).then(|| (ids.clone(), *total))
}

/// Keep a search answer under the generation read before its queries ran: a change while they
/// ran leaves it under the old generation, so it is never served.
fn search_keep(key: String, generation: i64, ids: Vec<i64>, total: i64) {
    let h = key_hash(&key);
    let mut kept = SEARCHES.lock();
    if kept.len() >= 500 {
        kept.retain(|_, v| v.0 == generation && v.1.elapsed() < std::time::Duration::from_secs(60));
        if kept.len() >= 500 {
            kept.clear();
        }
    }
    kept.insert(h, (generation, std::time::Instant::now(), ids, total));
}

type TotalKept = std::collections::HashMap<KeyHash, (i64, std::time::Instant, i64)>;
static TOTALS: std::sync::LazyLock<parking_lot::Mutex<TotalKept>> = std::sync::LazyLock::new(Default::default);

/// A kept post count still good: same content generation, under a minute old.
fn total_kept(key: &str) -> Option<i64> {
    let generation = crate::cache::page_generation();
    let h = key_hash(key);
    let kept = TOTALS.lock();
    let (g, at, n) = kept.get(&h)?;
    (*g == generation && at.elapsed() < std::time::Duration::from_secs(60)).then_some(*n)
}

/// A count kept until content changes (same rules as listing totals): `load` runs on a miss.
pub(crate) fn kept_count(key: String, load: impl FnOnce() -> i64) -> i64 {
    if let Some(n) = total_kept(&key) {
        return n;
    }
    let generation = crate::cache::page_generation();
    let n = load();
    total_keep(key, generation, n);
    n
}

/// Keep a count under the generation read before it ran (see `search_keep`).
fn total_keep(key: String, generation: i64, n: i64) {
    let h = key_hash(&key);
    let mut kept = TOTALS.lock();
    if kept.len() >= 2000 {
        kept.retain(|_, v| v.0 == generation && v.1.elapsed() < std::time::Duration::from_secs(60));
        if kept.len() >= 2000 {
            kept.clear();
        }
    }
    kept.insert(h, (generation, std::time::Instant::now(), n));
}

/// The highest page number a listing goes to (bigger ones are treated as this one).
pub const MAX_PAGE: i64 = 1_000_000;
/// Largest meta value kept with a revision (a builder layout is usually well under this).
const REVISION_META_MAX: usize = 4 << 20;

/// The words a search looks for, as WordPress: cut to 200 characters, duplicates dropped, and with
/// more than 9 words the whole phrase is one term (each word costs three LIKEs over every post).
pub fn search_terms(s: &str) -> Vec<String> {
    let s: String = s.trim().chars().take(200).collect::<String>().to_lowercase();
    let mut terms: Vec<String> = Vec::new();
    for w in s.split_whitespace() {
        if !terms.iter().any(|t| t == w) {
            terms.push(w.to_string());
        }
    }
    if terms.len() > 9 {
        return vec![s.split_whitespace().collect::<Vec<_>>().join(" ")];
    }
    terms
}

/// The WHERE clauses of a search, one per term. The text of password-protected posts is
/// searched only when `protected_ok`.
///
/// SQLite's LIKE already ignores case for A-Z, and its LOWER() changes nothing else, so there
/// the columns are compared as they are: lowering every post's text first doubled the time.
/// `index`: the SQLite trigram index of posts, when there is one: each word of 3 characters or
/// more first narrows the posts to those whose text can contain it (the LIKE still decides).
fn search_clauses(s: &str, protected_ok: bool, dialect: crate::db::Dialect, index: Option<&str>) -> Vec<(String, Vec<Val>)> {
    let body = if protected_ok { "" } else { "p.post_password = '' AND " };
    let col = |c: &str| if dialect == crate::db::Dialect::Sqlite { c.to_string() } else { format!("LOWER({c})") };
    let (title, content, excerpt) = (col("p.post_title"), col("p.post_content"), col("p.post_excerpt"));
    let terms = search_terms(s);
    let mut clauses: Vec<(String, Vec<Val>)> = terms
        .iter()
        .map(|term| {
            // `%` and `_` are literal in a search (`!` escapes them on every database).
            let like = format!("%{}%", term.replace('!', "!!").replace('%', "!%").replace('_', "!_"));
            (format!("({title} LIKE ? ESCAPE '!' OR ({body}({content} LIKE ? ESCAPE '!' OR {excerpt} LIKE ? ESCAPE '!')))"), vec![Val::Text(like.clone()), Val::Text(like.clone()), Val::Text(like)])
        })
        .collect();
    // All the words of 3 characters or more in one index lookup (the index answers "a AND b"
    // far faster than each word on its own).
    let indexed: Vec<String> = terms.iter().filter(|t| t.chars().count() >= 3).map(|t| format!("\"{}\"", t.replace('"', "\"\""))).collect();
    if let Some(t) = index.filter(|_| !indexed.is_empty()) {
        clauses.insert(0, (format!("p.ID IN (SELECT rowid FROM {t} WHERE {t} MATCH ?)"), vec![Val::Text(indexed.join(" AND "))]));
    }
    clauses
}

#[cfg(test)]
mod search_tests {
    use super::*;

    /// Kept answers are filed under a fixed 16-byte hash: a request with thousands of `include`
    /// ids can't make the caches hold its whole key text, and kept counts still work.
    #[test]
    fn kept_answers_use_hashed_keys() {
        assert_eq!(std::mem::size_of::<KeyHash>(), 16);
        let big: String = (0..200_000).map(|i| format!("{i},")).collect();
        let key = format!("hash-test|{big}");
        // Another test's write moves the generation and starts the store over: a few tries.
        let kept = (0..50).any(|_| {
            let first = kept_count(key.clone(), || 7);
            let second = kept_count(key.clone(), || 8);
            first == second
        });
        assert!(kept, "kept under its hash");
        assert_eq!(kept_count(format!("{key}x"), || 9), 9, "another key isn't confused with it");
    }

    /// Tags are filled in one pass, unknown ones stay, and a value isn't searched for tags.
    #[test]
    fn permalink_structure_filled_once() {
        let v = |t: &str| match t {
            "year" => Some("2026".to_string()),
            "postname" => Some("a%year%b".to_string()),
            _ => None,
        };
        assert_eq!(fill_structure("/%year%/%postname%/", v), "/2026/a%year%b/");
        assert_eq!(fill_structure("/%foo%bar%year%/", v), "/%foo%bar2026/");
        assert_eq!(fill_structure("/100%/%year", v), "/100%/%year");
        let mut asked = Vec::new();
        fill_structure("/%postname%/", |t| {
            asked.push(t.to_string());
            Some(String::new())
        });
        assert_eq!(asked, ["postname"], "only the tags used are worked out");
    }

    /// SQLite searches go through the trigram index, which follows new, edited and deleted posts,
    /// and finds exactly what reading every post did: any case for A-Z, quotes and wildcards as
    /// typed, short words, protected posts' text hidden.
    #[test]
    fn search_index_follows_posts() {
        let app = crate::testsite::site("search-index");
        if app.db.dialect != crate::db::Dialect::Sqlite {
            return;
        }
        assert!(app.db.has_search_index());
        let found = |s: &str| app.query_posts(&PostQuery { search: Some(s.into()), ..Default::default() }).0.iter().map(|p| p.id).collect::<Vec<_>>();
        let id = app
            .save_post(PostInput { title: Some("Quartz \"Zephyr\" Notes".into()), content: Some("<p>A xylograph of 50% oak</p>".into()), status: Some("publish".into()), ..Default::default() })
            .unwrap();
        assert_eq!(found("xylograph"), [id]);
        assert_eq!(found("XYLOGRAPH quartz"), [id]);
        assert_eq!(found("\"zephyr\""), [id], "quotes in a word");
        assert_eq!(found("50%"), [id]);
        assert!(found("5_%").is_empty(), "wildcards are literal");
        assert!(found("xylographs").is_empty());
        // Edited: the old words go, the new ones come.
        app.save_post(PostInput { id, content: Some("<p>Now about a vibraphone</p>".into()), ..Default::default() }).unwrap();
        assert!(found("xylograph").is_empty());
        assert_eq!(found("vibraphone"), [id]);
        // A password hides the text (not the title) from visitors.
        app.save_post(PostInput { id, password: Some("pw".into()), ..Default::default() }).unwrap();
        assert!(found("vibraphone").is_empty());
        assert_eq!(found("quartz"), [id]);
        // Deleted: gone from the index too.
        app.db.execute("DELETE FROM {posts} WHERE ID=?1", &crate::db::params![id]).unwrap();
        let left = app.db.query_i64(&format!("SELECT COUNT(*) FROM {t} WHERE {t} MATCH '\"quartz\"' AND rowid=?1", t = app.db.t("posts_search")), &crate::db::params![id]);
        assert_eq!(left, 0);
        // The plan reads the index, not every post.
        let (w, a) = search_clauses("vibraphone", true, crate::db::Dialect::Sqlite, Some(&app.db.t("posts_search"))).remove(0);
        let plan: Vec<String> = app.db.rows(&format!("EXPLAIN QUERY PLAN SELECT p.ID FROM {{posts}} p WHERE {}", w), &a).iter().map(|r| r.str(3)).collect();
        assert!(plan.iter().any(|d| d.contains("VIRTUAL TABLE INDEX")), "{plan:?}");
    }

    /// Case is ignored for A-Z on every database (SQLite compares the columns without LOWER());
    /// `%` and `_` in a search stay literal.
    #[test]
    fn search_ignores_case_and_wildcards() {
        let app = crate::testsite::site("search-case");
        let id = app.save_post(PostInput { title: Some("Summer Garden".into()), content: Some("A big LAKE view".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        let found = |s: &str| {
            let q = PostQuery { search: Some(s.into()), ..Default::default() };
            app.query_posts(&q).0.iter().any(|p| p.id == id)
        };
        assert!(found("summer"));
        assert!(found("SUMMER garden"));
        assert!(found("lake VIEW"));
        assert!(!found("lake_view"), "_ is literal");
        assert!(!found("su%er"), "% is literal");
        assert!(!found("winter"));
        // The answer is kept, and a content change shows at once.
        let count = |s: &str| app.query_posts(&PostQuery { search: Some(s.into()), ..Default::default() }).1;
        assert_eq!(count("summer"), 1);
        // Measured again until no other test wrote in between (any write, process-wide, empties it).
        let mut fewest = u64::MAX;
        for _ in 0..200 {
            assert_eq!(count("summer"), 1);
            let before = crate::reqcache::generation();
            let _ = crate::db::take_stats();
            assert_eq!(count("summer"), 1);
            let q = crate::db::take_stats().0;
            fewest = fewest.min(q as u64);
            if crate::reqcache::generation() == before {
                break;
            }
        }
        assert!(fewest <= 1, "a repeat search loads its posts, nothing more: {fewest} queries");
        let two = app.save_post(PostInput { title: Some("Summer Two".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        assert_eq!(count("summer"), 2);
        let first = app.query_posts(&PostQuery { search: Some("summer".into()), ..Default::default() }).0;
        assert_eq!(first.iter().map(|p| p.id).collect::<Vec<_>>().len(), 2);
        app.save_post(PostInput { id: two, status: Some("draft".into()), ..Default::default() }).unwrap();
        assert_eq!(count("summer"), 1);
        assert_eq!(app.query_posts(&PostQuery { search: Some("summer".into()), ..Default::default() }).0[0].id, id);
    }
    #[test]
    fn long_searches_stay_bounded() {
        assert_eq!(search_terms("  Foo bar foo  BAR baz "), vec!["foo", "bar", "baz"]);
        // 1000 words: one term (the phrase, at most 200 characters), not 3000 LIKEs.
        let long: String = (0..1000).map(|i| format!("w{i} ")).collect();
        let clauses = search_clauses(&long, false, crate::db::Dialect::Mysql, None);
        assert!(clauses.len() <= 9);
        assert!(clauses.iter().map(|(w, _)| w.matches("LIKE").count()).sum::<usize>() <= 27);
        assert_eq!(clauses.len(), 1);
        assert!(search_terms(&long)[0].chars().count() <= 200);
        // The same word repeated is one term; characters, not bytes, are counted.
        assert_eq!(search_clauses(&"same ".repeat(1000), true, crate::db::Dialect::Sqlite, None).len(), 1);
        assert_eq!(search_terms(&"é".repeat(300))[0].chars().count(), 200);
        let nine: String = (0..9).map(|i| format!("w{i} ")).collect();
        assert_eq!(search_terms(&nine).len(), 9);
    }
}

/// A status's label: the core's, a plugin's, or the name itself.
pub fn status_label(app: &App, status: &str) -> String {
    if let Some((_, l)) = STATUSES.iter().find(|(s, _)| *s == status) {
        return l.to_string();
    }
    let reg = app.registry.read();
    reg.post_statuses.iter().find(|s| s.name == status).map(|s| if s.label.is_empty() { s.name.clone() } else { s.label.clone() }).unwrap_or_else(|| status.to_string())
}

pub const STATUSES: &[(&str, &str)] = &[("publish", "Published"), ("future", "Scheduled"), ("draft", "Draft"), ("pending", "Pending"), ("private", "Private"), ("trash", "Trash")];

/// The filter a post type's links go through.
fn link_hook(post_type: &str) -> &'static str {
    match post_type {
        "post" => "post_link",
        "page" => "page_link",
        _ => "post_type_link",
    }
}

impl App {
    pub fn get_post(&self, id: i64) -> Option<Post> {
        if id <= 0 {
            return None;
        }
        crate::reqcache::post(id, || self.db.row(&format!("SELECT {COLS} FROM {{posts}} WHERE ID=?1"), &params![id]).map(|r| row(&r)))
    }

    pub fn get_post_by_name(&self, name: &str, post_type: &str) -> Option<Post> {
        self.db
            .row(
                &format!("SELECT {COLS} FROM {{posts}} WHERE post_name=?1 AND post_type=?2 AND post_status<>'trash' ORDER BY CASE WHEN post_status='publish' THEN 0 ELSE 1 END, ID LIMIT 1"),
                &params![name, post_type],
            )
            .map(|r| row(&r))
    }

    /// get_page_by_path(): `parent/child` slugs.
    pub fn get_page_by_path(&self, path: &str, post_type: &str) -> Option<Post> {
        let parts: Vec<&str> = path.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
        let mut parent = 0;
        let mut found = None;
        for part in parts {
            // `+post_parent`: look up by name. Every top-level post has parent 0, and SQLite
            // (no statistics) would otherwise walk them all through the parent index.
            let p = self
                .db
                .row(
                    &format!("SELECT {COLS} FROM {{posts}} WHERE post_name=?1 AND post_type=?2 AND +post_parent=?3 AND post_status<>'trash' ORDER BY ID LIMIT 1"),
                    &params![util::url_decode(part), post_type, parent],
                )
                .map(|r| row(&r))?;
            parent = p.id;
            found = Some(p);
        }
        found
    }

    pub fn post_meta(&self, id: i64, key: &str) -> String {
        self.db.get_meta(MetaType::Post, id, key).unwrap_or_default()
    }

    pub fn set_post_meta(&self, id: i64, key: &str, value: &str) {
        self.db.update_meta(MetaType::Post, id, key, value);
        // Not for the core's own bookkeeping keys (they start with _ and change constantly).
        if !key.starts_with('_') && self.hooks.has("updated_post_meta") {
            hooks::do_action(self, "updated_post_meta", &[json!(id), json!(key), json!(value)]);
        }
    }

    pub fn delete_post_meta(&self, id: i64, key: &str) {
        self.db.delete_meta(MetaType::Post, id, key);
        if !key.starts_with('_') && self.hooks.has("deleted_post_meta") {
            hooks::do_action(self, "deleted_post_meta", &[json!(id), json!(key)]);
        }
    }

    /// WP_Query: returns the page of posts and the total number found.
    /// Load posts by id in one query (and their meta) for the rest of the request.
    pub fn prime_posts(&self, ids: &[i64]) {
        let mut ids: Vec<i64> = ids.iter().copied().filter(|id| crate::reqcache::post_missing(*id)).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return;
        }
        for chunk in ids.chunks(500) {
            let list = chunk.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            let posts: Vec<Post> = self.db.rows(&format!("SELECT {COLS} FROM {{posts}} WHERE ID IN ({list})"), &[]).iter().map(row).collect();
            crate::reqcache::put_posts(&posts);
            self.db.prime_meta(crate::db::MetaType::Post, chunk);
        }
    }

    pub fn query_posts(&self, q: &PostQuery) -> (Vec<Post>, i64) {
        if q.sticky_first && q.orderby != "post__in" {
            let sticky = self.sticky_posts();
            if !sticky.is_empty() && sticky.len() <= 500 {
                return self.query_sticky_first(q, &sticky);
            }
        }
        let mut wh = Vec::new();
        let mut args: Vec<Val> = Vec::new();
        let mut push = |w: String, a: Vec<Val>, wh: &mut Vec<String>| {
            wh.push(w);
            args.extend(a);
        };
        if !q.post_type.is_empty() && !q.post_type.iter().any(|t| t == "any") {
            let ph = q.post_type.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            push(format!("p.post_type IN ({ph})"), q.post_type.iter().map(|s| Val::Text(s.clone())).collect(), &mut wh);
        } else {
            push("p.post_type NOT IN ('revision','nav_menu_item','user_request')".into(), vec![], &mut wh);
        }
        if !q.status.is_empty() && !q.status.iter().any(|s| s == "any") {
            let ph = q.status.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            push(format!("p.post_status IN ({ph})"), q.status.iter().map(|s| Val::Text(s.clone())).collect(), &mut wh);
        } else if q.status.iter().any(|s| s == "any") {
            push("p.post_status NOT IN ('trash','auto-draft')".into(), vec![], &mut wh);
        }
        if !q.status_not.is_empty() {
            let ph = q.status_not.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            push(format!("p.post_status NOT IN ({ph})"), q.status_not.iter().map(|s| Val::Text(s.clone())).collect(), &mut wh);
        }
        if !q.include.is_empty() {
            push(format!("p.ID IN ({})", q.include.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")), vec![], &mut wh);
        }
        if !q.exclude.is_empty() {
            push(format!("p.ID NOT IN ({})", q.exclude.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")), vec![], &mut wh);
        }
        if let Some(n) = &q.name {
            push("p.post_name = ?".into(), vec![Val::Text(n.clone())], &mut wh);
        }
        if let Some(p) = q.parent {
            push("p.post_parent = ?".into(), vec![Val::Int(p)], &mut wh);
        }
        if let Some(a) = q.author {
            push("p.post_author = ?".into(), vec![Val::Int(a)], &mut wh);
        }
        if let Some(s) = q.search.as_ref().filter(|s| !s.trim().is_empty()) {
            // The text of password-protected posts is searched only for those who may edit
            // others' posts: otherwise search would answer "is this word in it?" to anyone.
            // Each type's own capability (edit_others_shop_orders): edit_others_posts isn't enough.
            let types = if q.post_type.is_empty() { vec!["post".to_string()] } else { q.post_type.clone() };
            let protected_ok = types.iter().all(|t| self.current_user_can(&self.type_cap(t, "edit_others_posts")));
            let index = self.db.has_search_index().then(|| self.db.t("posts_search"));
            for (w, a) in search_clauses(s, protected_ok, self.db.dialect, index.as_deref()) {
                push(w, a, &mut wh);
            }
        }
        for group in &q.tax {
            if group.is_empty() {
                push("1=0".into(), vec![], &mut wh);
                continue;
            }
            push(
                format!("p.ID IN (SELECT object_id FROM {} WHERE term_taxonomy_id IN ({}))", self.db.t("term_relationships"), group.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")),
                vec![],
                &mut wh,
            );
        }
        // A year (month, day) archive is a range of post_date, so the date index is used; a month
        // or day without a year (rare) compares the part.
        match (q.year, q.month, q.day) {
            (Some(y), m, d) if (1..=9998).contains(&y) => {
                // Whole timestamps: MySQL compares a DATETIME only with one.
                let day = |y: i32, m: u32, d: u32| chrono::NaiveDate::from_ymd_opt(y, m, d);
                let (from, to) = match (m, d) {
                    (None, _) => (day(y, 1, 1), day(y + 1, 1, 1)),
                    (Some(m), None) => (day(y, m, 1), if m == 12 { day(y + 1, 1, 1) } else { day(y, m + 1, 1) }),
                    (Some(m), Some(d)) => (day(y, m, d), day(y, m, d).and_then(|x| x.succ_opt())),
                };
                match (from, to) {
                    (Some(f), Some(t)) => push("p.post_date >= ? AND p.post_date < ?".into(), vec![Val::Text(format!("{f} 00:00:00")), Val::Text(format!("{t} 00:00:00"))], &mut wh),
                    _ => push("1=0".into(), vec![], &mut wh),
                }
                if let (None, Some(d)) = (m, d) {
                    push("substr(p.post_date,9,2) = ?".into(), vec![Val::Text(format!("{d:02}"))], &mut wh);
                }
            }
            (y, m, d) => {
                if let Some(y) = y {
                    push("substr(p.post_date,1,4) = ?".into(), vec![Val::Text(format!("{y:04}"))], &mut wh);
                }
                if let Some(m) = m {
                    push("substr(p.post_date,6,2) = ?".into(), vec![Val::Text(format!("{m:02}"))], &mut wh);
                }
                if let Some(d) = d {
                    push("substr(p.post_date,9,2) = ?".into(), vec![Val::Text(format!("{d:02}"))], &mut wh);
                }
            }
        }
        if let Some(m) = &q.mime_prefix {
            push("p.post_mime_type LIKE ?".into(), vec![Val::Text(format!("{m}%"))], &mut wh);
        }
        if let Some((k, v)) = &q.meta_key {
            match v {
                Some(v) => push(format!("p.ID IN (SELECT post_id FROM {} WHERE meta_key=? AND meta_value=?)", self.db.t("postmeta")), vec![Val::Text(k.clone()), Val::Text(v.clone())], &mut wh),
                None => push(format!("p.ID IN (SELECT post_id FROM {} WHERE meta_key=?)", self.db.t("postmeta")), vec![Val::Text(k.clone())], &mut wh),
            }
        }
        for (sql, a) in [&q.meta_sql, &q.tax_sql].into_iter().flatten().chain(q.extra_sql.iter()) {
            push(format!("({sql})"), a.clone(), &mut wh);
        }
        let where_sql = if wh.is_empty() { "1=1".to_string() } else { wh.join(" AND ") };
        let order = if q.order.eq_ignore_ascii_case("asc") { "ASC" } else { "DESC" };
        let col = order_column(&q.orderby);
        let mut order_args: Vec<Val> = Vec::new();
        let mut order_sql = format!("{col} {order}, p.ID {order}");
        if !q.order_parts.is_empty() && q.order_meta.is_none() {
            let mut keys = Vec::new();
            for part in q.order_parts.iter().take(10) {
                let dir = if part.desc { "DESC" } else { "ASC" };
                match &part.meta {
                    Some((k, num)) => {
                        let v = if *num { crate::query::numeric(&self.db.dialect, "m.meta_value") } else { "m.meta_value".into() };
                        keys.push(format!("(SELECT MIN({v}) FROM {} m WHERE m.post_id=p.ID AND m.meta_key=?) {dir}", self.db.t("postmeta")));
                        order_args.push(Val::Text(k.clone()));
                    }
                    None if part.by == "post__in" && !q.include.is_empty() => {
                        keys.push(format!("CASE p.ID {} END", q.include.iter().enumerate().map(|(i, id)| format!("WHEN {id} THEN {i}")).collect::<Vec<_>>().join(" ")));
                    }
                    None => keys.push(format!("{} {dir}", order_column(&part.by))),
                }
            }
            keys.push(format!("p.ID {order}"));
            order_sql = keys.join(", ");
        } else if let Some((k, num)) = &q.order_meta {
            let v = if *num { crate::query::numeric(&self.db.dialect, "m.meta_value") } else { "m.meta_value".into() };
            order_sql = format!("(SELECT MIN({v}) FROM {} m WHERE m.post_id=p.ID AND m.meta_key=?) {order}, p.ID {order}", self.db.t("postmeta"));
            order_args.push(Val::Text(k.clone()));
        } else if q.orderby == "post__in" && !q.include.is_empty() {
            order_sql = format!("CASE p.ID {} END", q.include.iter().enumerate().map(|(i, id)| format!("WHEN {id} THEN {i}")).collect::<Vec<_>>().join(" "));
        }
        if q.sticky_first {
            let sticky = self.sticky_posts();
            if !sticky.is_empty() {
                order_sql = format!("(p.ID IN ({})) DESC, {order_sql}", sticky.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","));
            }
        }
        // A huge `page` (`?paged=9223372036854775807`) must not overflow: clamp it, multiply saturating.
        let limit =
            if q.per_page < 0 { String::new() } else { format!(" LIMIT {} OFFSET {}", q.per_page, q.offset.unwrap_or_else(|| (q.page.clamp(1, MAX_PAGE) - 1).saturating_mul(q.per_page)).max(0)) };
        let cols = COLS.split(", ").map(|c| format!("p.{c}")).collect::<Vec<_>>().join(", ");
        // A search reads the text of every post: its answer (ids and total) is kept until content
        // changes. The key is the finished SQL and its values, so who is asking (protected posts,
        // statuses) is part of it.
        let search_key = q
            .search
            .as_ref()
            .filter(|s| !s.trim().is_empty() && q.per_page >= 0 && q.per_page <= 100)
            .map(|_| format!("{}|{}|{where_sql}|{args:?}|{order_sql}|{order_args:?}|{limit}|{}", self.db.description, self.db.prefix, q.no_total));
        let kept = search_key.as_deref().and_then(|k| search_kept(k)).and_then(|(ids, total)| {
            if ids.is_empty() {
                return Some((Vec::new(), total));
            }
            let list = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            let mut found: Vec<Post> = self.db.rows(&format!("SELECT {cols} FROM {} p WHERE p.ID IN ({list})", self.db.t("posts")), &[]).iter().map(row).collect();
            if found.len() != ids.len() {
                return None; // changed meanwhile: ask again
            }
            found.sort_by_key(|p| ids.iter().position(|i| *i == p.id));
            Some((found, total))
        });
        let generation = crate::cache::page_generation(); // read before the queries (see search_keep)
        let (posts, total): (Vec<Post>, i64) = match kept {
            Some(hit) => hit,
            None => {
                let total: i64 = if q.no_total {
                    0
                } else {
                    // Counting reads every matching row (each listing page, the REST API's
                    // X-WP-Total): kept per finished query until content changes.
                    let key = format!("{}|{}|{where_sql}|{args:?}", self.db.description, self.db.prefix);
                    match total_kept(&key) {
                        Some(n) => n,
                        None => {
                            let n = self.db.query_i64(&format!("SELECT COUNT(*) FROM {} p WHERE {where_sql}", self.db.t("posts")), &args);
                            total_keep(key, generation, n);
                            n
                        }
                    }
                };
                let sql = format!("SELECT {cols} FROM {} p WHERE {where_sql} ORDER BY {order_sql}{limit}", self.db.t("posts"));
                let mut all_args = args.clone();
                all_args.extend(order_args);
                let posts: Vec<Post> = self.db.rows(&sql, &all_args).iter().map(row).collect();
                if let Some(k) = search_key {
                    search_keep(k, generation, posts.iter().map(|p| p.id).collect(), total);
                }
                (posts, total)
            }
        };
        // Their meta, in one query, for whatever shows them next (cards, prices, images).
        if posts.len() > 1 {
            self.db.prime_meta(crate::db::MetaType::Post, &posts.iter().map(|p| p.id).collect::<Vec<_>>());
        }
        crate::reqcache::put_posts(&posts);
        crate::reqcache::remember_post_list(posts.iter().map(|p| p.id).collect());
        // Their terms (categories, tags, the types' own taxonomies), in one query.
        if posts.len() > 1 && posts.len() <= 100 && !q.light {
            let mut taxes: Vec<String> = vec!["category".into(), "post_tag".into()];
            {
                let reg = self.registry.read();
                for p in &posts {
                    for t in reg
                        .taxonomies
                        .iter()
                        .filter(|t| t.object_types.contains(&p.post_type))
                        .map(|t| &t.name)
                        .chain(reg.post_types.iter().filter(|x| x.name == p.post_type).flat_map(|x| x.taxonomies.iter()))
                    {
                        if !taxes.contains(t) && taxes.len() < 20 {
                            taxes.push(t.clone());
                        }
                    }
                }
            }
            self.prime_object_terms(&posts.iter().map(|p| p.id).collect::<Vec<_>>(), &taxes);
        }
        // Their featured images (attachments are posts too), in one query with their meta.
        if posts.len() > 1 && posts.iter().any(|p| p.post_type != "attachment") {
            let thumbs: Vec<i64> =
                posts.iter().filter_map(|p| self.db.get_meta(crate::db::MetaType::Post, p.id, "_thumbnail_id")).filter_map(|v| v.trim().parse::<i64>().ok()).filter(|id| *id > 0).collect();
            self.prime_posts(&thumbs);
        }
        (posts, total)
    }

    pub fn count_posts(&self, post_type: &str) -> Vec<(String, i64)> {
        self.db.rows("SELECT post_status, COUNT(*) FROM {posts} WHERE post_type=?1 GROUP BY post_status", &params![post_type]).iter().map(|r| (r.str(0), r.i64(1))).collect()
    }

    /// Sticky posts first: those the query finds, then a page of the others. Two queries that
    /// each use the date index, instead of one ordering every post by "is it sticky".
    fn query_sticky_first(&self, q: &PostQuery, sticky: &[i64]) -> (Vec<Post>, i64) {
        let mut s = q.clone();
        s.sticky_first = false;
        s.include = if q.include.is_empty() { sticky.to_vec() } else { q.include.iter().filter(|i| sticky.contains(i)).copied().collect() };
        let stuck = if s.include.is_empty() {
            Vec::new()
        } else {
            (s.per_page, s.offset, s.page, s.no_total) = (-1, None, 1, true);
            self.query_posts(&s).0
        };
        let mut r = q.clone();
        r.sticky_first = false;
        r.exclude.extend(stuck.iter().map(|p| p.id));
        let len = stuck.len() as i64;
        if q.per_page < 0 {
            let (rest, total) = self.query_posts(&r);
            return (stuck.into_iter().chain(rest).collect(), total + len);
        }
        let o = q.offset.unwrap_or_else(|| (q.page.clamp(1, MAX_PAGE) - 1).saturating_mul(q.per_page)).max(0);
        let first: Vec<Post> = stuck.into_iter().skip(o.min(len) as usize).take(q.per_page.max(0) as usize).collect();
        let wanted = q.per_page - first.len() as i64;
        r.offset = Some((o - len).max(0));
        r.per_page = wanted.max(1);
        let (rest, total) = self.query_posts(&r);
        (first.into_iter().chain(rest.into_iter().take(wanted.max(0) as usize)).collect(), total + len)
    }

    pub fn sticky_posts(&self) -> Vec<i64> {
        self.opt_json("sticky_posts").as_array().map(|a| a.iter().filter_map(|v| v.as_i64()).collect()).unwrap_or_default()
    }

    pub fn is_sticky(&self, id: i64) -> bool {
        self.sticky_posts().contains(&id)
    }

    fn set_sticky(&self, id: i64, on: bool) {
        let mut s = self.sticky_posts();
        s.retain(|x| *x != id);
        if on {
            s.push(id);
        }
        self.update_option_json("sticky_posts", &json!(s));
    }

    /// Would making `parent` the parent of `id` create a loop? (Walks up at most 100 levels; a
    /// chain that long counts as a loop too.)
    pub fn parent_loops(&self, id: i64, parent: i64) -> bool {
        let mut at = parent;
        for _ in 0..100 {
            if at == 0 {
                return false;
            }
            if at == id {
                return true;
            }
            at = self.db.query_i64("SELECT post_parent FROM {posts} WHERE ID=?1", &crate::db::params![at]);
        }
        true
    }

    /// wp_unique_post_slug()
    pub fn unique_slug(&self, slug: &str, id: i64, post_type: &str, parent: i64) -> String {
        let base = if slug.is_empty() { "untitled".to_string() } else { slug.to_string() };
        let reserved = [
            "rp-admin",
            "rp-json",
            "rp-content",
            "rp-login",
            "rp-comments",
            "rp-cron",
            "wp-admin",
            "wp-json",
            "wp-content",
            "wp-includes",
            "sitemap.xml",
            "feed",
            "page",
            "embed",
            "category",
            "tag",
            "author",
            "search",
            "comments",
        ];
        let hierarchical = self.post_type(post_type).map(|p| p.hierarchical).unwrap_or(false);
        let mut candidate = base.clone();
        let mut n = 2;
        loop {
            let taken = if hierarchical {
                self.db.query_i64(
                    "SELECT COUNT(*) FROM {posts} WHERE post_name=?1 AND post_type=?2 AND ID<>?3 AND post_parent=?4 AND post_status NOT IN ('trash','auto-draft')",
                    &params![candidate, post_type, id, parent],
                )
            } else {
                self.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_name=?1 AND post_type=?2 AND ID<>?3 AND post_status NOT IN ('trash','auto-draft')", &params![candidate, post_type, id])
            };
            if taken == 0 && !reserved.contains(&candidate.as_str()) && !(candidate.len() == 4 && candidate.chars().all(|c| c.is_ascii_digit()) && post_type == "post") {
                return candidate;
            }
            candidate = format!("{base}-{n}");
            n += 1;
        }
    }

    /// wp_insert_post() / wp_update_post().
    pub fn save_post(&self, input: PostInput) -> Result<i64, String> {
        let existing = if input.id > 0 { Some(self.get_post(input.id).ok_or("Invalid post ID.")?) } else { None };
        let mut p = existing.clone().unwrap_or(Post {
            post_type: "post".into(),
            status: "draft".into(),
            comment_status: if self.opt("default_comment_status") == "closed" { "closed".into() } else { "open".into() },
            ping_status: if self.opt("default_ping_status") == "closed" { "closed".into() } else { "open".into() },
            author: current_user_id().max(0),
            ..Default::default()
        });
        if let Some(v) = input.post_type {
            p.post_type = v;
        }
        if existing.is_none() && p.post_type == "page" {
            p.comment_status = "closed".into();
            p.ping_status = "closed".into();
        }
        if let Some(v) = input.title {
            p.title = v;
        }
        if let Some(v) = input.content {
            p.content = v;
        }
        if let Some(v) = input.excerpt {
            p.excerpt = v;
        }
        if let Some(v) = input.status {
            p.status = v;
        }
        if let Some(v) = input.author {
            p.author = v;
        }
        if let Some(v) = input.parent {
            if p.id != 0 && self.parent_loops(p.id, v) {
                return Err("A post can't be its own parent (or its own ancestor's child).".into());
            }
            p.parent = v;
        }
        if let Some(v) = input.menu_order {
            p.menu_order = v;
        }
        if let Some(v) = input.comment_status {
            p.comment_status = v;
        }
        if let Some(v) = input.ping_status {
            p.ping_status = v;
        }
        if let Some(v) = input.password {
            p.password = v;
        }
        if let Some(v) = input.mime_type {
            p.mime_type = v;
        }
        if !STATUSES.iter().any(|(s, _)| *s == p.status) && !["inherit", "auto-draft"].contains(&p.status.as_str()) && self.registry.read().post_status(&p.status, &p.post_type).is_none() {
            return Err(format!("Invalid post status: {}", p.status));
        }
        // "inherit" is for attachments and revisions only (it would let a post skip review).
        if p.status == "inherit" && !["attachment", "revision"].contains(&p.post_type.as_str()) {
            return Err("Invalid post status: inherit".into());
        }
        if self.post_type(&p.post_type).is_none() && !["revision", "attachment"].contains(&p.post_type.as_str()) {
            return Err(format!("Invalid post type: {}", p.post_type));
        }
        // Content filtering for users who may not post unfiltered HTML (kses_init_filters).
        // Plugins (which act as the administrator) are filtered too unless they have "site".
        let plugin = crate::app::ctx().plugin.is_some();
        if (plugin && crate::plugins::current_plugin_lacks(self, "site")) || (!plugin && current_user_id() > 0 && !self.user_can(current_user_id(), "unfiltered_html", None)) {
            p.content = util::kses(&p.content);
            p.title = util::kses_title(&p.title);
            p.excerpt = util::kses(&p.excerpt);
        }
        let data = hooks::apply_filters(
            self,
            "wp_insert_post_data",
            json!({"post_title": p.title, "post_content": p.content, "post_excerpt": p.excerpt, "post_status": p.status, "post_type": p.post_type}),
            &[],
        );
        if let Some(o) = data.as_object() {
            p.title = o.get("post_title").and_then(|v| v.as_str()).unwrap_or(&p.title).to_string();
            p.content = o.get("post_content").and_then(|v| v.as_str()).unwrap_or(&p.content).to_string();
            p.excerpt = o.get("post_excerpt").and_then(|v| v.as_str()).unwrap_or(&p.excerpt).to_string();
            p.status = o.get("post_status").and_then(|v| v.as_str()).unwrap_or(&p.status).to_string();
        }

        // Dates: given local date, or now; publishing in the future means "future".
        let offset = self.gmt_offset();
        let now_local = util::now_local(offset);
        let date_given = input.date.as_deref().and_then(util::parse_mysql);
        if let Some(d) = date_given {
            p.date = util::mysql(&d);
        } else if p.date.is_empty() || p.date.starts_with("0000") || (existing.as_ref().map(|e| e.status == "draft" || e.status == "pending").unwrap_or(false) && p.status == "publish") {
            p.date = util::mysql(&now_local);
        }
        let local = util::parse_mysql(&p.date).unwrap_or(now_local);
        p.date_gmt = util::mysql(&(local - chrono::Duration::seconds((offset * 3600.0) as i64)));
        if p.status == "publish" && local > now_local + chrono::Duration::seconds(30) {
            p.status = "future".into();
        }
        if p.status == "future" && local <= now_local {
            p.status = "publish".into();
        }
        p.modified = util::mysql(&now_local);
        p.modified_gmt = util::mysql(&util::now_gmt());

        // Slug
        let wanted = input.name.clone().map(|n| util::sanitize_title(&n)).unwrap_or_else(|| p.name.clone());
        let wanted = if wanted.is_empty() && p.status != "draft" && p.status != "auto-draft" { util::sanitize_title(&p.title) } else { wanted };
        if !wanted.is_empty() || p.status == "publish" {
            p.name = self.unique_slug(&wanted, p.id, &p.post_type, p.parent);
        }

        let old_status = existing.as_ref().map(|e| e.status.clone()).unwrap_or_else(|| "new".into());
        // A published page whose address changes keeps its old address working (redirects.rs).
        let old_link = existing
            .as_ref()
            .filter(|e| e.status == "publish" && !["attachment", "revision", "nav_menu_item"].contains(&e.post_type.as_str()) && (e.name != p.name || e.parent != p.parent))
            .map(|e| self.permalink(e));
        let id = if let Some(e) = &existing {
            // Keep a revision of the previous version (wp_save_post_revision), with the meta
            // registered with `revisions: true` (a builder's layout: a change to it alone counts).
            if !["attachment", "revision"].contains(&p.post_type.as_str()) && e.status != "auto-draft" {
                let keys = self.revision_meta_keys(&p.post_type);
                let old_meta: Vec<(String, Option<String>)> = keys.iter().map(|k| (k.clone(), self.db.get_meta(MetaType::Post, e.id, k))).collect();
                let meta_changed = old_meta.iter().any(|(k, old)| input.meta.iter().any(|(ik, v)| ik == k && old.as_deref() != Some(v.as_str())));
                if e.content != p.content || e.title != p.title || e.excerpt != p.excerpt || meta_changed {
                    if let Some(rev) = self.save_revision(e) {
                        for (k, v) in old_meta {
                            if let Some(v) = v.filter(|v| v.len() <= REVISION_META_MAX) {
                                self.db.update_meta(MetaType::Post, rev, &k, &v);
                            }
                        }
                    }
                }
            }
            self.db
                .execute(
                    "UPDATE {posts} SET post_author=?1, post_date=?2, post_date_gmt=?3, post_content=?4, post_title=?5, post_excerpt=?6, post_status=?7, comment_status=?8, ping_status=?9, post_password=?10, post_name=?11, post_modified=?12, post_modified_gmt=?13, post_parent=?14, menu_order=?15, post_type=?16, post_mime_type=?17 WHERE ID=?18",
                    &params![p.author, p.date, p.date_gmt, p.content, p.title, p.excerpt, p.status, p.comment_status, p.ping_status, p.password, p.name, p.modified, p.modified_gmt, p.parent, p.menu_order, p.post_type, p.mime_type, e.id],
                )
                .map_err(|e| e.to_string())?;
            e.id
        } else {
            let id = self
                .db
                .insert(
                    "INSERT INTO {posts} (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_password, post_name, post_modified, post_modified_gmt, post_parent, menu_order, post_type, post_mime_type, guid) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,'')",
                    &params![p.author, p.date, p.date_gmt, p.content, p.title, p.excerpt, p.status, p.comment_status, p.ping_status, p.password, p.name, p.modified, p.modified_gmt, p.parent, p.menu_order, p.post_type, p.mime_type],
                )
                .map_err(|e| e.to_string())?;
            let guid = input.guid.clone().unwrap_or_else(|| {
                let base = self.opt("home");
                if p.post_type == "page" {
                    format!("{base}/?page_id={id}")
                } else {
                    format!("{base}/?p={id}")
                }
            });
            let _ = self.db.execute("UPDATE {posts} SET guid=?1 WHERE ID=?2", &params![guid, id]);
            id
        };

        if let Some(old) = old_link {
            if let Some(np) = self.get_post(id).filter(|np| np.status == "publish") {
                let new = self.permalink(&np);
                if new != old {
                    crate::redirects::on_slug_change(self, &old, &new);
                }
            }
        }

        // Terms: posts always have at least the default category.
        let mut terms = input.terms.clone();
        if p.post_type == "post" && existing.is_none() && !terms.iter().any(|(t, ids)| t == "category" && !ids.is_empty()) {
            let def = self.opt_i64("default_category", 1);
            if let Some(tt) = self.get_term(def) {
                terms.retain(|(t, _)| t != "category");
                terms.push(("category".into(), vec![tt.term_id]));
            }
        }
        for (tax, ids) in &terms {
            let ids = if tax == "category" && ids.is_empty() { vec![self.opt_i64("default_category", 1)] } else { ids.clone() };
            self.set_object_terms(id, tax, &ids);
        }
        for (k, v) in &input.meta {
            self.set_post_meta(id, k, v);
        }
        if let Some(fm) = input.featured_media {
            if fm > 0 {
                self.set_post_meta(id, "_thumbnail_id", &fm.to_string());
            } else {
                self.db.delete_meta(MetaType::Post, id, "_thumbnail_id");
            }
        }
        if let Some(s) = input.sticky {
            self.set_sticky(id, s);
        }

        let post = self.get_post(id).unwrap_or_default();
        let pj = serde_json::to_value(&post).unwrap_or(Value::Null);
        if old_status != post.status {
            hooks::do_action(self, "transition_post_status", &[json!(post.status), json!(old_status), pj.clone()]);
            hooks::do_action(self, &format!("{}_{}", post.status, post.post_type), &[json!(id), pj.clone()]);
        }
        hooks::do_action(self, &format!("save_post_{}", post.post_type), &[json!(id), pj.clone(), json!(existing.is_some())]);
        if let Some(before) = &existing {
            // post_updated: the post before and after the change.
            hooks::do_action(self, "post_updated", &[json!(id), pj.clone(), json!({"id": before.id, "title": before.title, "status": before.status, "slug": before.name, "content": before.content})]);
        }
        hooks::do_action(self, "save_post", &[json!(id), pj.clone(), json!(existing.is_some())]);
        hooks::do_action(self, "wp_insert_post", &[json!(id), pj, json!(existing.is_some())]);
        Ok(id)
    }

    /// Registered meta kept with revisions for this post type.
    pub fn revision_meta_keys(&self, post_type: &str) -> Vec<String> {
        self.registry.read().registered_meta.iter().filter(|m| m.revisions && (m.post_type == post_type || m.post_type == "*")).map(|m| m.key.clone()).collect()
    }

    /// Put a revision back (wp_restore_post_revision): its title, content, excerpt and the meta
    /// kept with it. The current version becomes a revision first.
    pub fn restore_revision(&self, revision_id: i64) -> Result<i64, String> {
        let rev = self.get_post(revision_id).filter(|r| r.post_type == "revision").ok_or("No such revision.")?;
        let post = self.get_post(rev.parent).ok_or("The revision's post is gone.")?;
        let keys = self.revision_meta_keys(&post.post_type);
        let meta: Vec<(String, String)> = keys.iter().map(|k| (k.clone(), self.db.get_meta(MetaType::Post, rev.id, k).unwrap_or_default())).collect();
        self.save_post(PostInput { id: post.id, title: Some(rev.title.clone()), content: Some(rev.content.clone()), excerpt: Some(rev.excerpt.clone()), meta: meta.clone(), ..Default::default() })?;
        // Keys the revision didn't have (added later) go, as they weren't part of that version.
        for (k, v) in &meta {
            if v.is_empty() {
                self.delete_post_meta(post.id, k);
            }
        }
        hooks::do_action(self, "wp_restore_post_revision", &[json!(post.id), json!(rev.id)]);
        Ok(post.id)
    }

    fn save_revision(&self, prev: &Post) -> Option<i64> {
        let name = format!("{}-revision-v1", prev.id);
        let rev = self.db.insert(
            "INSERT INTO {posts} (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_name, post_modified, post_modified_gmt, post_parent, post_type, guid) VALUES (?1,?2,?3,?4,?5,?6,'inherit','closed','closed',?7,?2,?3,?8,'revision','')",
            &params![prev.author, prev.modified, prev.modified_gmt, prev.content, prev.title, prev.excerpt, name, prev.id],
        );
        // Keep the newest 25 revisions.
        // (Selected first: MySQL can't LIMIT inside an IN subquery on the same table.)
        let old = self.db.col_i64("SELECT ID FROM {posts} WHERE post_type='revision' AND post_parent=?1 ORDER BY ID DESC LIMIT 1000 OFFSET 25", &params![prev.id]);
        // In batches: a post with many old revisions trims them in a few statements.
        for chunk in old.chunks(200) {
            let ph = vec!["?"; chunk.len()].join(",");
            let ids: Vec<Val> = chunk.iter().map(|i| Val::Int(*i)).collect();
            let _ = self.db.execute(&format!("DELETE FROM {{postmeta}} WHERE post_id IN ({ph})"), &ids);
            let _ = self.db.execute(&format!("DELETE FROM {{posts}} WHERE ID IN ({ph})"), &ids);
        }
        rev.ok()
    }

    pub fn revisions(&self, id: i64) -> Vec<Post> {
        let q = PostQuery { post_type: vec!["revision".into()], status: vec!["inherit".into()], parent: Some(id), per_page: -1, orderby: "id".into(), no_total: true, ..Default::default() };
        self.query_posts(&q).0
    }

    /// How many revisions a post has (`revisions(id).len()` without loading them). Counted for a
    /// whole list at once by `prime_revision_counts`.
    pub fn revision_count(&self, id: i64) -> i64 {
        crate::reqcache::count("revisions", id, || self.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='revision' AND post_status='inherit' AND post_parent=?1", &params![id]))
    }

    /// The revision counts of many posts in one query (a REST list's `version-history` links).
    pub fn prime_revision_counts(&self, ids: &[i64]) {
        let ids: Vec<i64> = ids.iter().copied().filter(|id| crate::reqcache::count_missing("revisions", *id)).collect();
        if ids.is_empty() {
            return;
        }
        let ph = (1..=ids.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
        let args: Vec<Val> = ids.iter().map(|i| Val::Int(*i)).collect();
        let mut found: std::collections::HashMap<i64, i64> = self
            .db
            .rows(&format!("SELECT post_parent, COUNT(*) FROM {{posts}} WHERE post_type='revision' AND post_status='inherit' AND post_parent IN ({ph}) GROUP BY post_parent"), &args)
            .iter()
            .map(|r| (r.i64(0), r.i64(1)))
            .collect();
        for id in ids {
            crate::reqcache::put_count("revisions", id, found.remove(&id).unwrap_or(0));
        }
    }

    /// wp_trash_post()
    pub fn trash_post(&self, id: i64) -> bool {
        let Some(p) = self.get_post(id) else { return false };
        if p.status == "trash" {
            return false;
        }
        self.set_post_meta(id, "_wp_trash_meta_status", &p.status);
        self.set_post_meta(id, "_wp_trash_meta_time", &chrono::Utc::now().timestamp().to_string());
        let _ = self.db.execute("UPDATE {posts} SET post_status='trash' WHERE ID=?1", &params![id]);
        hooks::do_action(self, "trashed_post", &[json!(id)]);
        true
    }

    pub fn untrash_post(&self, id: i64) -> bool {
        // Only a trashed post comes back; anything else stays as it is (as in WordPress).
        if self.get_post(id).is_none_or(|p| p.status != "trash") {
            return false;
        }
        let prev = self.post_meta(id, "_wp_trash_meta_status");
        let prev = if prev.is_empty() { "draft".to_string() } else { prev };
        let _ = self.db.execute("UPDATE {posts} SET post_status=?1 WHERE ID=?2", &params![prev, id]);
        self.db.delete_meta(MetaType::Post, id, "_wp_trash_meta_status");
        self.db.delete_meta(MetaType::Post, id, "_wp_trash_meta_time");
        hooks::do_action(self, "untrashed_post", &[json!(id)]);
        true
    }

    /// wp_delete_post(): move to trash unless `force`.
    pub fn delete_post(&self, id: i64, force: bool) -> bool {
        let Some(p) = self.get_post(id) else { return false };
        if !force && p.status != "trash" && p.post_type != "attachment" && self.opt_i64("empty_trash_days", 30) > 0 {
            return self.trash_post(id);
        }
        hooks::do_action(self, "before_delete_post", &[json!(id)]);
        if p.post_type == "attachment" {
            crate::media::delete_files(self, &p);
        }
        for r in self.revisions(id) {
            let _ = self.db.execute("DELETE FROM {posts} WHERE ID=?1", &params![r.id]);
        }
        // Children of a deleted page move up a level.
        let _ = self.db.execute("UPDATE {posts} SET post_parent=?1 WHERE post_parent=?2 AND post_type<>'revision'", &params![p.parent, id]);
        let tts: Vec<i64> = self.object_tt_ids(id);
        let _ = self.db.execute("DELETE FROM {term_relationships} WHERE object_id=?1", &params![id]);
        for tt in tts {
            self.update_term_count(tt);
        }
        let _ = self.db.execute("DELETE FROM {comments} WHERE comment_post_ID=?1", &params![id]);
        self.db.delete_all_meta(MetaType::Post, id);
        let _ = self.db.execute("DELETE FROM {posts} WHERE ID=?1", &params![id]);
        self.set_sticky(id, false);
        hooks::do_action(self, "deleted_post", &[json!(id)]);
        true
    }

    /// `publish_due_posts` for page views: at most once every `DUE_CHECK_SECS` seconds per site
    /// (the check reads the whole posts table). Shared between processes through the cache (files
    /// under CGI/FastCGI, the cache server with `cache_url`), so CGI processes don't each run it.
    /// Cron runs the check every time.
    pub fn publish_due_posts_throttled(&self) {
        if self.read_only() {
            return;
        }
        if due_check_turn(&self.due_site(), chrono::Utc::now().timestamp()) {
            self.publish_due_posts();
        }
    }

    /// The site the due-post throttle counts for: its database and table prefix, so two sites
    /// sharing a content folder each get their own turn.
    pub(crate) fn due_site(&self) -> String {
        format!("{}|{}", self.db.description, self.db.prefix)
    }

    /// Publish scheduled posts whose time has come (wp-cron's publish_future_post).
    pub fn publish_due_posts(&self) {
        if self.read_only() {
            return; // read-only mode: scheduled posts stay scheduled
        }
        let now = util::mysql(&util::now_gmt());
        let ids: Vec<i64> = self.db.col_i64("SELECT ID FROM {posts} WHERE post_status='future' AND post_date_gmt<=?1", &params![now]);
        for id in ids {
            let _ = self.save_post(PostInput { id, status: Some("publish".into()), ..Default::default() });
        }
    }

    pub fn post_ancestors(&self, p: &Post) -> Vec<Post> {
        let mut out = Vec::new();
        let mut parent = p.parent;
        while parent > 0 && out.len() < 20 {
            match self.get_post(parent) {
                Some(pp) => {
                    parent = pp.parent;
                    out.push(pp);
                }
                None => break,
            }
        }
        out
    }

    /// get_permalink()
    /// get_permalink(), with the `post_link` / `page_link` / `post_type_link` filters.
    pub fn permalink(&self, p: &Post) -> String {
        let link = crate::permalinks::map_link(self, &self.permalink_raw(p));
        let hook = link_hook(&p.post_type);
        if !self.hooks.has(hook) {
            return link;
        }
        // What the filters are given: kept links are reused only for the same.
        let from = |x: &Post, l: &str| format!("{l}\n{}", x.status);
        if let Some(done) = crate::reqcache::link('p', p.id, &from(p, &link)) {
            return done;
        }
        // A plugin filters links: for a post from a list, filter the whole list's links in one
        // call per plugin and keep them for the request.
        let plugin_filters = self.hooks.handlers(hook).iter().any(|h| matches!(h.callback, hooks::Callback::Plugin(_)));
        if plugin_filters {
            if let Some(ids) = crate::reqcache::post_list_of(p.id) {
                let posts: Vec<Post> = ids.iter().filter_map(|id| if *id == p.id { Some(p.clone()) } else { self.get_post(*id) }).filter(|x| link_hook(&x.post_type) == hook).collect();
                let raws: Vec<String> = posts.iter().map(|x| crate::permalinks::map_link(self, &self.permalink_raw(x))).collect();
                let items: Vec<(Value, Vec<Value>)> =
                    posts.iter().zip(&raws).map(|(x, l)| (json!(l), vec![json!({"id": x.id, "type": x.post_type, "slug": x.name, "status": x.status, "parent": x.parent})])).collect();
                let outs = hooks::apply_filters_batch(self, hook, items);
                for ((x, l), v) in posts.iter().zip(&raws).zip(outs) {
                    let s = match v {
                        Value::String(s) => s,
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    crate::reqcache::put_link('p', x.id, from(x, l), s);
                }
                if let Some(done) = crate::reqcache::link('p', p.id, &from(p, &link)) {
                    return done;
                }
            }
        }
        let out = hooks::filter_str(self, hook, &link, &[json!({"id": p.id, "type": p.post_type, "slug": p.name, "status": p.status, "parent": p.parent})]);
        crate::reqcache::put_link('p', p.id, from(p, &link), out.clone());
        out
    }

    fn permalink_raw(&self, p: &Post) -> String {
        let structure = self.opt("permalink_structure");
        let pretty = !structure.is_empty();
        let link = match p.post_type.as_str() {
            "page" => {
                if self.opt("show_on_front") == "page" && self.opt_i64("page_on_front", 0) == p.id {
                    self.home_url("/")
                } else if pretty && !p.name.is_empty() {
                    let mut parts: Vec<String> = self.post_ancestors(p).iter().rev().map(|a| a.name.clone()).collect();
                    parts.push(p.name.clone());
                    self.home_url(&format!("/{}/", parts.join("/")))
                } else {
                    self.home_url(&format!("/?page_id={}", p.id))
                }
            }
            "post" => {
                if pretty && !p.name.is_empty() && !["draft", "pending", "auto-draft"].contains(&p.status.as_str()) {
                    let d = util::parse_mysql(&p.date).unwrap_or_else(util::now_gmt);
                    // Only the tags the structure uses are worked out (a category or author is a lookup).
                    let path = fill_structure(&structure, |tag| {
                        Some(match tag {
                            "year" => util::php_date("Y", &d),
                            "monthnum" => util::php_date("m", &d),
                            "day" => util::php_date("d", &d),
                            "hour" => util::php_date("H", &d),
                            "minute" => util::php_date("i", &d),
                            "second" => util::php_date("s", &d),
                            "postname" => p.name.clone(),
                            "post_id" => p.id.to_string(),
                            "category" => self.object_terms(p.id, "category").first().map(|t| t.slug.clone()).unwrap_or_else(|| "uncategorized".into()),
                            "author" => self.get_user(p.author).map(|u| u.nicename).unwrap_or_default(),
                            _ => return None,
                        })
                    });
                    self.home_url(&path)
                } else {
                    self.home_url(&format!("/?p={}", p.id))
                }
            }
            "attachment" => self.home_url(&format!("/?attachment_id={}", p.id)),
            other => {
                let pt = self.post_type(other);
                match pt {
                    Some(pt) if pretty && !p.name.is_empty() && pt.has_pretty_address() => {
                        // A hierarchical type's child: its ancestors' names too (/docs/guide/install/),
                        // which is what the router looks up.
                        let mut parts: Vec<String> = if pt.hierarchical { self.post_ancestors(p).iter().rev().map(|a| a.name.clone()).collect() } else { Vec::new() };
                        parts.push(p.name.clone());
                        self.home_url(&format!("/{}/{}/", crate::permalinks::type_base(self, &pt), parts.join("/")))
                    }
                    _ => self.home_url(&format!("/?post_type={other}&p={}", p.id)),
                }
            }
        };
        link
    }

    /// Post title for display: the_title filter, "Protected:" / "Private:" prefixes.
    pub fn the_title(&self, p: &Post) -> String {
        let mut t = if p.title.is_empty() { String::new() } else { p.title.clone() };
        if !p.password.is_empty() {
            t = format!("Protected: {t}");
        } else if p.status == "private" {
            t = format!("Private: {t}");
        }
        hooks::filter_str(self, "the_title", &t, &[json!(p.id)])
    }

    /// Post content for display (the_content filter: blocks, shortcodes, wpautop…).
    pub fn the_content(&self, p: &Post) -> String {
        hooks::filter_str(self, "the_content", &p.content, &[json!(p.id)])
    }

    /// get_the_excerpt(): the manual excerpt, or the first 55 words of the content.
    pub fn the_excerpt(&self, p: &Post) -> String {
        // A protected post shows nothing of its content until its password is given (feeds,
        // blocks, archives), like get_the_excerpt().
        if !p.password.is_empty() && !crate::login::post_password_ok(self, p) {
            return "There is no excerpt because this is a protected post.".into();
        }
        let text = if p.excerpt.trim().is_empty() {
            let content = crate::blocks::strip_block_comments(&crate::shortcodes::strip_shortcodes(self, &p.content));
            let len = hooks::apply_filters(self, "excerpt_length", json!(55), &[]).as_u64().unwrap_or(55) as usize;
            let more = hooks::filter_str(self, "excerpt_more", " […]", &[]);
            util::trim_words(&content, len, &more)
        } else {
            p.excerpt.clone()
        };
        hooks::filter_str(self, "get_the_excerpt", &text, &[json!(p.id)])
    }

    pub fn featured_image(&self, post_id: i64) -> Option<Post> {
        let id: i64 = self.post_meta(post_id, "_thumbnail_id").parse().ok()?;
        self.get_post(id).filter(|a| a.post_type == "attachment")
    }
}

#[cfg(test)]
mod revision_meta_tests {
    use super::*;

    /// A builder's layout registered with `revisions: true`: a change to it alone starts a
    /// revision, the revision keeps the old layout, and restoring puts both back.
    #[test]
    fn registered_meta_follows_revisions() {
        let app = crate::testsite::site("rev-meta");
        crate::app::set_current_user(1);
        let m: crate::fields::RegisteredMeta = serde_json::from_value(json!({"post_type": "page", "key": "zz_layout", "revisions_enabled": true})).unwrap();
        app.registry.write().registered_meta.push(m);
        let save = |id: i64, content: &str, layout: &str| {
            app.save_post(PostInput {
                id,
                post_type: Some("page".into()),
                title: Some("B".into()),
                content: Some(content.into()),
                status: Some("publish".into()),
                meta: vec![("zz_layout".into(), layout.into()), ("zz_other".into(), layout.into())],
                ..Default::default()
            })
            .unwrap()
        };
        let id = save(0, "v1", "[1]");
        assert!(app.revisions(id).is_empty());
        save(id, "v1", "[1]");
        assert!(app.revisions(id).is_empty(), "nothing changed: no revision");
        save(id, "v1", "[1,2]");
        let revs = app.revisions(id);
        assert_eq!(revs.len(), 1, "a layout change alone makes a revision");
        assert_eq!(app.post_meta(revs[0].id, "zz_layout"), "[1]");
        assert_eq!(app.post_meta(revs[0].id, "zz_other"), "", "only registered keys are kept");
        save(id, "v2", "[1,2,3]");
        let first = revs[0].id;
        app.restore_revision(first).unwrap();
        let p = app.get_post(id).unwrap();
        assert_eq!((p.content.as_str(), app.post_meta(id, "zz_layout").as_str()), ("v1", "[1]"));
        assert_eq!(app.revisions(id).len(), 3, "the replaced version became a revision");
        assert!(app.restore_revision(id).is_err(), "only revisions restore");
        // Trimmed revisions take their meta with them.
        for i in 0..30 {
            save(id, &format!("c{i}"), &format!("[{i}]"));
        }
        assert_eq!(app.post_meta(first, "zz_layout"), "", "trimmed revision's meta removed");
        // Plugins without content permissions can't list or restore.
        let r = crate::plugins::host_op(&app, "zz-none", &json!({"op": "restore_revision", "id": app.revisions(id)[0].id}));
        assert!(r["error"].as_str().is_some_and(|e| e.contains("content:write")), "{r}");
        let r = crate::plugins::host_op(&app, "zz-none", &json!({"op": "revisions", "id": id}));
        assert!(r["error"].as_str().is_some_and(|e| e.contains("content:read")), "{r}");
    }
}
