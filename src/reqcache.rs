//! A read cache for one web request: a page asks for the same posts, users and post terms many
//! times (author boxes, cards, widgets, menus). It is active only while a request is handled
//! (background threads never use it), and any database write empties it.

use crate::posts::Post;
use crate::terms::Term;
use crate::users::User;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// A request's cache between the host calls of plugin processes (PHP, Python, Node): each call
/// takes it for its own thread and puts it back, so reads aren't repeated across calls. Only for
/// requests still being answered; any write anywhere empties it, as for the thread's own cache.
struct Parked {
    gen: u64,
    at: std::time::Instant,
    posts: HashMap<i64, Option<Post>>,
    users: HashMap<i64, Option<User>>,
    terms: HashMap<(i64, String), Vec<Term>>,
    meta: HashMap<(u8, i64), std::sync::Arc<Vec<(String, String)>>>,
    term_queries: HashMap<String, Vec<Term>>,
}

static PARKED: std::sync::LazyLock<parking_lot::Mutex<HashMap<String, Parked>>> = std::sync::LazyLock::new(Default::default);

thread_local! {
    static BORROWED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// A plugin's host call made for request `id`: use that request's cache on this thread.
pub fn borrow(id: &str) {
    if id.is_empty() || !crate::visitor::is_live(id) {
        return;
    }
    let parked = PARKED.lock().remove(id);
    clear_local();
    let now = GENERATION.load(std::sync::atomic::Ordering::Relaxed);
    if let Some(p) = parked.filter(|p| p.gen == now) {
        POSTS.with(|c| *c.borrow_mut() = p.posts);
        USERS.with(|c| *c.borrow_mut() = p.users);
        TERMS.with(|c| *c.borrow_mut() = p.terms);
        META.with(|c| *c.borrow_mut() = p.meta);
        TERM_QUERIES.with(|c| *c.borrow_mut() = p.term_queries);
    }
    ACTIVE.with(|a| a.set(true));
    BORROWED.with(|b| *b.borrow_mut() = Some(id.to_string()));
}

/// The host call is done: put the request's cache back (unless something was written since).
pub fn give_back() {
    let Some(id) = BORROWED.with(|b| b.borrow_mut().take()) else { return };
    let now = GENERATION.load(std::sync::atomic::Ordering::Relaxed);
    if SEEN.with(|s| s.get()) == now && crate::visitor::is_live(&id) {
        let p = Parked {
            gen: now,
            at: std::time::Instant::now(),
            posts: POSTS.with(|c| std::mem::take(&mut *c.borrow_mut())),
            users: USERS.with(|c| std::mem::take(&mut *c.borrow_mut())),
            terms: TERMS.with(|c| std::mem::take(&mut *c.borrow_mut())),
            meta: META.with(|c| std::mem::take(&mut *c.borrow_mut())),
            term_queries: TERM_QUERIES.with(|c| std::mem::take(&mut *c.borrow_mut())),
        };
        let mut all = PARKED.lock();
        // Checked again under the lock: a request that ended meanwhile has already dropped its
        // entry, and one put back now would never be removed.
        all.retain(|_, q| q.at.elapsed() < std::time::Duration::from_secs(300));
        if crate::visitor::is_live(&id) && (all.len() < 64 || all.contains_key(&id)) {
            match all.get_mut(&id) {
                // Another host call of the same request put its cache back meanwhile: merge.
                Some(q) if q.gen == now => {
                    q.posts.extend(p.posts);
                    q.users.extend(p.users);
                    q.terms.extend(p.terms);
                    q.meta.extend(p.meta);
                    q.term_queries.extend(p.term_queries);
                }
                _ => {
                    all.insert(id, p);
                }
            }
        }
    }
    clear_local();
}

/// The request is over: its parked cache goes.
pub fn drop_parked(id: &str) {
    PARKED.lock().remove(id);
}

/// Bumped by every database write on any thread (plugins in other processes write through the
/// core's local API on other threads): each request's cache empties when it changes.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

thread_local! {
    static SEEN: Cell<u64> = const { Cell::new(0) };
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static POSTS: RefCell<HashMap<i64, Option<Post>>> = RefCell::new(HashMap::new());
    static USERS: RefCell<HashMap<i64, Option<User>>> = RefCell::new(HashMap::new());
    static TERMS: RefCell<HashMap<(i64, String), Vec<Term>>> = RefCell::new(HashMap::new());
    static VALUES: RefCell<HashMap<&'static str, serde_json::Value>> = RefCell::new(HashMap::new());
    /// All meta of an object, by (meta type, id): one query answers every key asked for.
    static META: RefCell<HashMap<(u8, i64), std::sync::Arc<Vec<(String, String)>>>> = RefCell::new(HashMap::new());
    /// Term lookups (by id, slug, taxonomy…), by their query and parameters.
    static TERM_QUERIES: RefCell<HashMap<String, Vec<Term>>> = RefCell::new(HashMap::new());
    /// Lists of posts and terms loaded this request (newest last), so a filter over their links
    /// can run once for the whole list; and the filtered links.
    static POST_LISTS: RefCell<Vec<Vec<i64>>> = const { RefCell::new(Vec::new()) };
    static TERM_LISTS: RefCell<Vec<Vec<(i64, String)>>> = const { RefCell::new(Vec::new()) };
    static LINKS: RefCell<HashMap<(char, i64), (String, String)>> = RefCell::new(HashMap::new());
    /// Counts per object (a post's revisions), by (what, id).
    static COUNTS: RefCell<HashMap<(&'static str, i64), i64>> = RefCell::new(HashMap::new());
    /// A user's capabilities, by user id and the number of registered content types (a type
    /// registered later in the request brings its own capabilities).
    static CAPS: RefCell<HashMap<(i64, usize), std::sync::Arc<Vec<String>>>> = RefCell::new(HashMap::new());
}

pub fn begin() {
    BORROWED.with(|b| b.borrow_mut().take());
    clear_local();
    ACTIVE.with(|a| a.set(true));
}

pub fn end() {
    ACTIVE.with(|a| a.set(false));
    clear_local();
}

/// The process-wide write count (tests measuring the cache retry while other tests write).
#[cfg(test)]
pub fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn invalidate() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    clear_local();
}

/// Held while a write runs: empties caches before it and again once it's done, so a read made
/// by another thread while the write was running isn't kept.
pub struct Writing;

pub fn writing() -> Writing {
    invalidate();
    Writing
}

impl Drop for Writing {
    fn drop(&mut self) {
        invalidate();
    }
}

fn clear_local() {
    SEEN.with(|s| s.set(GENERATION.load(std::sync::atomic::Ordering::Relaxed)));
    POSTS.with(|c| c.borrow_mut().clear());
    USERS.with(|c| c.borrow_mut().clear());
    TERMS.with(|c| c.borrow_mut().clear());
    VALUES.with(|c| c.borrow_mut().clear());
    META.with(|c| c.borrow_mut().clear());
    TERM_QUERIES.with(|c| c.borrow_mut().clear());
    POST_LISTS.with(|c| c.borrow_mut().clear());
    TERM_LISTS.with(|c| c.borrow_mut().clear());
    LINKS.with(|c| c.borrow_mut().clear());
    COUNTS.with(|c| c.borrow_mut().clear());
    CAPS.with(|c| c.borrow_mut().clear());
}

pub fn remember_post_list(ids: Vec<i64>) {
    if active() && ids.len() > 1 {
        POST_LISTS.with(|l| {
            let mut l = l.borrow_mut();
            if l.len() >= 100 {
                l.remove(0);
            }
            l.push(ids);
        });
    }
}

pub fn remember_term_list(ids: Vec<(i64, String)>) {
    if active() && ids.len() > 1 {
        TERM_LISTS.with(|l| {
            let mut l = l.borrow_mut();
            if l.len() >= 100 {
                l.remove(0);
            }
            l.push(ids);
        });
    }
}

/// The newest list holding this post (or term), if any.
pub fn post_list_of(id: i64) -> Option<Vec<i64>> {
    if !active() {
        return None;
    }
    POST_LISTS.with(|l| l.borrow().iter().rev().find(|v| v.contains(&id)).cloned())
}

pub fn term_list_of(id: i64) -> Option<Vec<(i64, String)>> {
    if !active() {
        return None;
    }
    TERM_LISTS.with(|l| l.borrow().iter().rev().find(|v| v.iter().any(|(t, _)| *t == id)).cloned())
}

/// A filtered link ('p' post, 't' term) worked out earlier this request.
/// A filtered link kept for the request, if it was made from the same unfiltered link (`from`:
/// the object's address and status), so an edited copy of a post isn't given the stored one.
pub fn link(kind: char, id: i64, from: &str) -> Option<String> {
    if !active() {
        return None;
    }
    LINKS.with(|c| c.borrow().get(&(kind, id)).filter(|(f, _)| f == from).map(|(_, u)| u.clone()))
}

pub fn put_link(kind: char, id: i64, from: String, url: String) {
    if active() {
        LINKS.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() < 50_000 {
                c.insert((kind, id), (from, url));
            }
        });
    }
}

/// All meta of one object, loaded once per request (None outside a request: no cache).
pub fn meta(kind: u8, id: i64, load: impl FnOnce() -> Vec<(String, String)>) -> Option<std::sync::Arc<Vec<(String, String)>>> {
    if !active() {
        return None;
    }
    if let Some(hit) = META.with(|c| c.borrow().get(&(kind, id)).cloned()) {
        return Some(hit);
    }
    let v = std::sync::Arc::new(load());
    META.with(|c| {
        let mut c = c.borrow_mut();
        // A page touching thousands of objects keeps memory bounded.
        if c.len() > 20_000 {
            c.clear();
        }
        c.insert((kind, id), v.clone());
    });
    Some(v)
}

/// Objects whose meta isn't loaded yet (to load many in one query).
pub fn meta_missing(kind: u8, ids: &[i64]) -> Vec<i64> {
    if !active() {
        return Vec::new();
    }
    META.with(|c| {
        let c = c.borrow();
        ids.iter().copied().filter(|id| !c.contains_key(&(kind, *id))).collect()
    })
}

pub fn put_meta(kind: u8, id: i64, all: Vec<(String, String)>) {
    if active() {
        META.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() < 20_000 {
                c.insert((kind, id), std::sync::Arc::new(all));
            }
        });
    }
}

pub fn put_term_query(key: String, terms: Vec<Term>) {
    if active() {
        TERM_QUERIES.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() <= 5_000 {
                c.entry(key).or_insert(terms);
            }
        });
    }
}

pub fn term_query(key: String, load: impl FnOnce() -> Vec<Term>) -> Vec<Term> {
    if !active() {
        return load();
    }
    if let Some(hit) = TERM_QUERIES.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let v = load();
    TERM_QUERIES.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 5_000 {
            c.clear();
        }
        c.insert(key, v.clone());
    });
    v
}

/// A derived value (merged settings) worked out once per request.
pub fn value(key: &'static str, load: impl FnOnce() -> serde_json::Value) -> serde_json::Value {
    if !active() {
        return load();
    }
    if let Some(v) = VALUES.with(|c| c.borrow().get(key).cloned()) {
        return v;
    }
    let v = load();
    VALUES.with(|c| c.borrow_mut().insert(key, v.clone()));
    v
}

/// A user's capabilities, worked out once per request (every permission check needs them).
pub fn caps(user_id: i64, types: usize, load: impl FnOnce() -> Vec<String>) -> std::sync::Arc<Vec<String>> {
    if !active() {
        return std::sync::Arc::new(load());
    }
    if let Some(v) = CAPS.with(|c| c.borrow().get(&(user_id, types)).cloned()) {
        return v;
    }
    let v = std::sync::Arc::new(load());
    CAPS.with(|c| c.borrow_mut().insert((user_id, types), v.clone()));
    v
}

pub fn active() -> bool {
    if !ACTIVE.with(|a| a.get()) {
        return false;
    }
    // Something was written elsewhere since this cache was filled: start over.
    if SEEN.with(|s| s.get()) != GENERATION.load(std::sync::atomic::Ordering::Relaxed) {
        clear_local();
    }
    true
}

pub fn post(id: i64, load: impl FnOnce() -> Option<Post>) -> Option<Post> {
    if !active() {
        return load();
    }
    if let Some(hit) = POSTS.with(|c| c.borrow().get(&id).cloned()) {
        return hit;
    }
    let v = load();
    POSTS.with(|c| c.borrow_mut().insert(id, v.clone()));
    v
}

/// Whether a post isn't cached yet (outside a request: never cached, so nothing to load ahead).
pub fn post_missing(id: i64) -> bool {
    active() && !POSTS.with(|c| c.borrow().contains_key(&id))
}

/// Posts just loaded as a list: later lookups by id come from them.
pub fn put_posts(posts: &[Post]) {
    if active() {
        POSTS.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() < 20_000 {
                for p in posts {
                    c.entry(p.id).or_insert_with(|| Some(p.clone()));
                }
            }
        });
    }
}

pub fn user(id: i64, load: impl FnOnce() -> Option<User>) -> Option<User> {
    if !active() {
        return load();
    }
    if let Some(hit) = USERS.with(|c| c.borrow().get(&id).cloned()) {
        return hit;
    }
    let v = load();
    USERS.with(|c| c.borrow_mut().insert(id, v.clone()));
    v
}

pub fn terms_missing(object_id: i64, taxonomy: &str) -> bool {
    active() && !TERMS.with(|c| c.borrow().contains_key(&(object_id, taxonomy.to_string())))
}

pub fn put_terms(object_id: i64, taxonomy: &str, terms: Vec<Term>) {
    if active() {
        TERMS.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() < 20_000 {
                c.insert((object_id, taxonomy.to_string()), terms);
            }
        });
    }
}

pub fn terms(object_id: i64, taxonomy: &str, load: impl FnOnce() -> Vec<Term>) -> Vec<Term> {
    if !active() {
        return load();
    }
    let key = (object_id, taxonomy.to_string());
    if let Some(hit) = TERMS.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let v = load();
    TERMS.with(|c| c.borrow_mut().insert(key, v.clone()));
    v
}

/// A count about one object, worked out once per request (outside a request: no cache).
pub fn count(what: &'static str, id: i64, load: impl FnOnce() -> i64) -> i64 {
    if !active() {
        return load();
    }
    if let Some(n) = COUNTS.with(|c| c.borrow().get(&(what, id)).copied()) {
        return n;
    }
    let n = load();
    put_count(what, id, n);
    n
}

/// Whether a count isn't cached yet (outside a request: never cached, so nothing to load ahead).
pub fn count_missing(what: &'static str, id: i64) -> bool {
    active() && !COUNTS.with(|c| c.borrow().contains_key(&(what, id)))
}

pub fn put_count(what: &'static str, id: i64, n: i64) {
    if active() {
        COUNTS.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() < 20_000 {
                c.insert((what, id), n);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn meta_cached_until_any_write() {
        // Writes by tests running at the same time empty the cache too (the generation is
        // process-wide): try again until two reads ran with no write between them.
        for attempt in 0.. {
            super::begin();
            let before = super::GENERATION.load(std::sync::atomic::Ordering::SeqCst);
            let mut loads = 0;
            let mut get = || {
                super::meta(1, 7, || {
                    loads += 1;
                    vec![("k".into(), "v".into())]
                })
            };
            assert_eq!(get().unwrap()[0].1, "v");
            get();
            if super::GENERATION.load(std::sync::atomic::Ordering::SeqCst) == before || attempt == 200 {
                assert_eq!(loads, 1);
                break;
            }
        }
        // A write on another thread (a plugin process's host call) empties this request's cache.
        std::thread::spawn(super::invalidate).join().unwrap();
        assert_eq!(super::meta_missing(1, &[7]), vec![7]);
        super::end();
        assert!(super::meta(1, 7, Vec::new).is_none());
    }
}
