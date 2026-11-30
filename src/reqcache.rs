//! A read cache for one web request: a page asks for the same posts, users and post terms many
//! times (author boxes, cards, widgets, menus). It is active only while a request is handled
//! (background threads never use it), and any database write empties it.

use crate::posts::Post;
use crate::terms::Term;
use crate::users::User;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static POSTS: RefCell<HashMap<i64, Option<Post>>> = RefCell::new(HashMap::new());
    static USERS: RefCell<HashMap<i64, Option<User>>> = RefCell::new(HashMap::new());
    static TERMS: RefCell<HashMap<(i64, String), Vec<Term>>> = RefCell::new(HashMap::new());
    static VALUES: RefCell<HashMap<&'static str, serde_json::Value>> = RefCell::new(HashMap::new());
}

pub fn begin() {
    invalidate();
    ACTIVE.with(|a| a.set(true));
}

pub fn end() {
    ACTIVE.with(|a| a.set(false));
    invalidate();
}

pub fn invalidate() {
    POSTS.with(|c| c.borrow_mut().clear());
    USERS.with(|c| c.borrow_mut().clear());
    TERMS.with(|c| c.borrow_mut().clear());
    VALUES.with(|c| c.borrow_mut().clear());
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
    ACTIVE.with(|a| a.get())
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
