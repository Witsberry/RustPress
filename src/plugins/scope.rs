//! Where a plugin runs. A plugin's filters and actions are called only on the requests its scope
//! allows, so a plugin that only matters on the shop isn't run on every blog post. Shortcodes,
//! blocks, REST routes, admin pages and scheduled events aren't limited: they only run when used.
//!
//! The scope comes from the owner (Plugins › Where it runs, option `rp_plugin_scope`), or else
//! from the plugin (`"scope"` in plugin.json; `Load On:` / `Load On Paths:` headers in PHP).
//! An empty scope means everywhere, as before.

use crate::app::App;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Scope {
    /// "front" (public pages, feeds), "admin" (the admin and login), "rest" (the REST API).
    #[serde(default)]
    pub areas: Vec<String>,
    /// Public pages only at these paths (`*` matches anything): `/shop/*`, `/`.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Never at these paths.
    #[serde(default)]
    pub exclude_paths: Vec<String>,
    /// Public pages only showing these content types (singular views): `product`, `page`.
    #[serde(default)]
    pub post_types: Vec<String>,
    /// Public pages only of these kinds: home, front_page, single, page, singular, archive, search, 404.
    #[serde(default)]
    pub pages: Vec<String>,
}

impl Scope {
    pub fn is_everywhere(&self) -> bool {
        self.areas.is_empty() && self.paths.is_empty() && self.exclude_paths.is_empty() && self.post_types.is_empty() && self.pages.is_empty()
    }

    /// A short description for the Plugins screen.
    pub fn describe(&self) -> String {
        if self.is_everywhere() {
            return "Everywhere".into();
        }
        let mut parts = Vec::new();
        if !self.areas.is_empty() {
            parts.push(
                self.areas
                    .iter()
                    .map(|a| match a.as_str() {
                        "front" => "public pages",
                        "admin" => "admin",
                        "rest" => "REST API",
                        o => o,
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        if !self.paths.is_empty() {
            parts.push(format!("only {}", self.paths.join(", ")));
        }
        if !self.post_types.is_empty() {
            parts.push(format!("only {}", self.post_types.join(", ")));
        }
        if !self.pages.is_empty() {
            parts.push(format!("only {}", self.pages.join(", ")));
        }
        if !self.exclude_paths.is_empty() {
            parts.push(format!("not {}", self.exclude_paths.join(", ")));
        }
        parts.join("; ")
    }
}

thread_local! {
    /// (area, path) of the request being handled; None in background work (cron, imports…).
    static REQUEST: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    static CACHE: RefCell<HashMap<String, Scope>> = RefCell::new(HashMap::new());
}

pub fn begin_request(path: &str) {
    let area = if path == crate::routes::ADMIN || path.starts_with(&format!("{}/", crate::routes::ADMIN)) || path == crate::routes::LOGIN {
        "admin"
    } else if path.starts_with("/rp-json") || path.starts_with("/wp-json") {
        "rest"
    } else {
        "front"
    };
    REQUEST.with(|r| *r.borrow_mut() = Some((area.to_string(), path.to_string())));
    CACHE.with(|c| c.borrow_mut().clear());
}

/// Sets the request being handled (None: background work) and returns the one before it.
pub fn swap_request(r: Option<(String, String)>) -> Option<(String, String)> {
    CACHE.with(|c| c.borrow_mut().clear());
    REQUEST.with(|x| std::mem::replace(&mut *x.borrow_mut(), r))
}

pub fn end_request() {
    REQUEST.with(|r| *r.borrow_mut() = None);
    CACHE.with(|c| c.borrow_mut().clear());
}

const OPTION: &str = "rp_plugin_scope";

/// The owner's setting for a plugin, if any.
pub fn owner_scope(app: &App, slug: &str) -> Option<Scope> {
    let v = app.opt_json(OPTION);
    serde_json::from_value(v.get(slug)?.clone()).ok()
}

pub fn save_owner_scope(app: &App, slug: &str, scope: Option<&Scope>) {
    let mut v = app.opt_json(OPTION);
    if !v.is_object() {
        v = Value::Object(Default::default());
    }
    match scope {
        Some(s) => v[slug] = serde_json::to_value(s).unwrap_or_default(),
        None => {
            if let Some(o) = v.as_object_mut() {
                o.remove(slug);
            }
        }
    }
    app.update_option_json(OPTION, &v);
}

/// The scope in force: the owner's, else the plugin's own.
pub fn effective(app: &App, slug: &str) -> Scope {
    if let Some(s) = CACHE.with(|c| c.borrow().get(slug).cloned()) {
        return s;
    }
    let s = owner_scope(app, slug).or_else(|| app.plugins.find(app, slug).and_then(|p| p.manifest.scope)).unwrap_or_default();
    CACHE.with(|c| c.borrow_mut().insert(slug.to_string(), s.clone()));
    s
}

/// `*` matches any run of characters; a trailing slash doesn't matter.
pub fn path_matches(pattern: &str, path: &str) -> bool {
    let norm = |s: &str| {
        let s = s.split(['?', '#']).next().unwrap_or("");
        if s.len() > 1 {
            s.trim_end_matches('/').to_string()
        } else {
            s.to_string()
        }
    };
    let (p, s) = (norm(pattern.trim()), norm(path));
    // `/shop/*` covers `/shop` itself too.
    if let Some(base) = p.strip_suffix("/*") {
        if s == base || (base.is_empty() && s == "/") {
            return true;
        }
    }
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return p == s;
    }
    let mut rest = s.as_str();
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            match rest.strip_prefix(part) {
                Some(r) => rest = r,
                None => return false,
            }
        } else if i == parts.len() - 1 {
            return part.is_empty() || rest.ends_with(part);
        } else if let Some(at) = rest.find(part) {
            rest = &rest[at + part.len()..];
        } else {
            return false;
        }
    }
    true
}

/// Whether the plugin's filters and actions run for the current request.
pub fn allows(app: &App, slug: &str) -> bool {
    let Some((area, path)) = REQUEST.with(|r| r.borrow().clone()) else { return true };
    let s = effective(app, slug);
    if s.is_everywhere() {
        return true;
    }
    if !s.areas.is_empty() && !s.areas.contains(&area) {
        return false;
    }
    if area != "front" {
        return true;
    }
    if s.exclude_paths.iter().any(|p| path_matches(p, &path)) {
        return false;
    }
    if !s.paths.is_empty() && !s.paths.iter().any(|p| path_matches(p, &path)) {
        return false;
    }
    if s.post_types.is_empty() && s.pages.is_empty() {
        return true;
    }
    // Content type and page kind are known once the page has been worked out; hooks that fire
    // earlier are let through.
    let q = crate::frontend::current_query();
    if q.is_null() {
        return true;
    }
    if !s.post_types.is_empty() {
        let ty = q["post"]["type"].as_str().unwrap_or("");
        if !s.post_types.iter().any(|t| t == ty) {
            return false;
        }
    }
    if !s.pages.is_empty() && !s.pages.iter().any(|k| q["is"][k.as_str()].as_bool() == Some(true)) {
        return false;
    }
    true
}

/// A scope from PHP headers: `Load On: front, admin`, `Load On Paths: /shop/*, /cart`.
pub fn from_headers(head: &str) -> Option<Scope> {
    let list = |name: &str| crate::util::header_field(head, name).map(|v| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>()).unwrap_or_default();
    let s = Scope { areas: list("Load On").into_iter().map(|a| a.to_ascii_lowercase()).collect(), paths: list("Load On Paths"), ..Default::default() };
    (!s.is_everywhere()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::path_matches;

    #[test]
    fn matches_paths() {
        assert!(path_matches("/shop/*", "/shop/shoes/"));
        assert!(path_matches("/shop/*", "/shop"));
        assert!(path_matches("/", "/"));
        assert!(!path_matches("/", "/about/"));
        assert!(path_matches("/about", "/about/?x=1"));
        assert!(path_matches("*/feed", "/category/news/feed/"));
        assert!(!path_matches("/shop/*", "/blog/shop/"));
        assert!(path_matches("/a*c", "/abc"));
    }
}
