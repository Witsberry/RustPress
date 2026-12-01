//! A read cache for one web request: a page asks for the same posts, users and post terms many
//! times (author boxes, cards, widgets, menus). It is active only while a request is handled
//! (background threads never use it), and any database write empties it.

use crate::posts::Post;
use crate::terms::Term;
use crate::users::User;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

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
    static META: RefCell<HashMap<(u8, i64), std::rc::Rc<Vec<(String, String)>>>> = RefCell::new(HashMap::new());
    /// Term lookups (by id, slug, taxonomy…), by their query and parameters.
    static TERM_QUERIES: RefCell<HashMap<String, Vec<Term>>> = RefCell::new(HashMap::new());
}

pub fn begin() {
    clear_local();
    ACTIVE.with(|a| a.set(true));
}

pub fn end() {
    ACTIVE.with(|a| a.set(false));
    clear_local();
}

pub fn invalidate() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    clear_local();
}

fn clear_local() {
    SEEN.with(|s| s.set(GENERATION.load(std::sync::atomic::Ordering::Relaxed)));
    POSTS.with(|c| c.borrow_mut().clear());
    USERS.with(|c| c.borrow_mut().clear());
    TERMS.with(|c| c.borrow_mut().clear());
    VALUES.with(|c| c.borrow_mut().clear());
    META.with(|c| c.borrow_mut().clear());
    TERM_QUERIES.with(|c| c.borrow_mut().clear());
}

/// All meta of one object, loaded once per request (None outside a request: no cache).
pub fn meta(kind: u8, id: i64, load: impl FnOnce() -> Vec<(String, String)>) -> Option<std::rc::Rc<Vec<(String, String)>>> {
    if !active() {
        return None;
    }
    if let Some(hit) = META.with(|c| c.borrow().get(&(kind, id)).cloned()) {
        return Some(hit);
    }
    let v = std::rc::Rc::new(load());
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
        META.with(|c| c.borrow_mut().insert((kind, id), std::rc::Rc::new(all)));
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

fn active() -> bool {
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

#[cfg(test)]
mod tests {
    #[test]
    fn meta_cached_until_any_write() {
        super::begin();
        let mut loads = 0;
        let mut get = || super::meta(1, 7, || {
            loads += 1;
            vec![("k".into(), "v".into())]
        });
        assert_eq!(get().unwrap()[0].1, "v");
        get();
        assert_eq!(loads, 1);
        // A write on another thread (a plugin process's host call) empties this request's cache.
        std::thread::spawn(super::invalidate).join().unwrap();
        assert_eq!(super::meta_missing(1, &[7]), vec![7]);
        super::end();
        assert!(super::meta(1, 7, Vec::new).is_none());
    }
}
