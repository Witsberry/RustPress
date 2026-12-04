//! Rewrite rules and query variables from plugins (add_rewrite_rule, add_rewrite_tag, the
//! query_vars filter, get_query_var), like WordPress.
//!
//! A rule maps an address to query arguments: `^shop/cart/?$` → `index.php?pagename=cart&shop_view=cart`,
//! `^events/([0-9]{4})/?$` → `index.php?post_type=event&event_year=$matches[1]`. "top" rules are
//! tried before the core's own addresses, "bottom" ones only when nothing else matched. Core
//! arguments (p, page_id, pagename, name, post_type, cat, category_name, tag, s, paged, author, m…)
//! choose what is shown; the plugin's registered query variables are what `get_query_var()` and
//! `context.query.vars` return. A rule that sets only the plugin's variables shows the home view,
//! and the plugin picks its template with `template_include`.
//!
//! Rules are matched with Rust's regex engine (linear time: no catastrophic backtracking), against
//! the path without its leading slash, at most 50 rules a plugin, 300 characters each.

use crate::app::App;
use regex::Regex;
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RuleDecl {
    pub regex: String,
    pub query: String,
    #[serde(default)]
    pub after: String,
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub pattern: Regex,
    pub regex: String,
    pub query: String,
    pub top: bool,
    pub source: String,
}

/// Query arguments the core understands (they choose what a page shows).
const CORE_VARS: &[&str] =
    &["p", "page_id", "pagename", "name", "post_type", "cat", "category_name", "tag", "s", "paged", "author", "author_name", "m", "year", "monthnum", "day", "attachment_id", "feed"];

thread_local! {
    static VARS: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
}

/// Check a plugin's rules; bad ones are logged and skipped.
pub fn check(slug: &str, rules: Vec<RuleDecl>) -> Vec<Rule> {
    rules
        .into_iter()
        .take(50)
        .filter_map(|r| {
            let warn = |m: &str| crate::logs::warning(&format!("plugin:{slug}"), &format!("rewrite rule “{}”: {m}; ignored", r.regex));
            if r.regex.is_empty() || r.regex.len() > 300 || r.query.len() > 500 {
                warn("empty or too long");
                return None;
            }
            let body = r.regex.trim_start_matches('^');
            if ["rp-admin", "rp-json", "rp-content", "rp-login", "wp-admin", "wp-json", "wp-content"].iter().any(|core| body.starts_with(core)) {
                warn("core addresses can't be rewritten");
                return None;
            }
            let pattern = match regex::RegexBuilder::new(&format!("^(?:{body})")).size_limit(1 << 20).build() {
                Ok(p) => p,
                Err(e) => {
                    warn(&format!("isn't a valid pattern ({e})"));
                    return None;
                }
            };
            Some(Rule { pattern, regex: r.regex.clone(), query: r.query.trim_start_matches("index.php").trim_start_matches('?').to_string(), top: r.after == "top", source: slug.to_string() })
        })
        .collect()
}

/// The query arguments a rule gives for this path, with `$matches[n]` filled in.
fn expand(rule: &Rule, path: &str) -> Option<Vec<(String, String)>> {
    let c = rule.pattern.captures(path)?;
    let mut out = Vec::new();
    for pair in rule.query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let mut val = v.to_string();
        for i in (1..c.len()).rev() {
            val = val.replace(&format!("$matches[{i}]"), c.get(i).map(|m| m.as_str()).unwrap_or(""));
        }
        out.push((crate::util::url_decode(k), crate::util::url_decode(&val)));
    }
    Some(out)
}

/// The request as a matching rule rewrites it (`top`: the rules tried before the core's own).
pub fn rewrite(app: &App, req: &crate::http::Req, top: bool) -> Option<crate::http::Req> {
    let rules: Vec<Rule> = app.registry.read().rewrite_rules.iter().filter(|r| r.top == top).cloned().collect();
    if rules.is_empty() {
        return None;
    }
    let path = req.path.trim_start_matches('/');
    for rule in rules {
        if !crate::plugins::scope::allows(app, &rule.source) {
            continue;
        }
        let Some(args) = expand(&rule, path) else { continue };
        let mut r = req.clone();
        r.path = "/".into();
        for (k, v) in args {
            r.get.0.retain(|(x, _)| *x != k);
            r.get.0.push((k, v));
        }
        return Some(r);
    }
    None
}

/// Remember the registered query variables of this request (from a rule or the query string).
pub fn set_vars(app: &App, req: &crate::http::Req) {
    let registered: Vec<String> = app.registry.read().query_vars.iter().map(|(v, _)| v.clone()).collect();
    let mut m = BTreeMap::new();
    for v in registered {
        if let Some(x) = req.get.get(&v) {
            m.insert(v, x.chars().take(500).collect());
        }
    }
    VARS.with(|x| *x.borrow_mut() = m);
}

/// Set one query variable of this request (a custom post type's single page: its slug).
pub fn set_var(name: &str, value: &str) {
    VARS.with(|x| {
        x.borrow_mut().insert(name.to_string(), value.chars().take(500).collect());
    });
}

/// Put back the variables of an outer request (after rendering a page inside it).
pub fn restore_vars(v: &serde_json::Value) {
    let m: BTreeMap<String, String> = v.as_object().map(|o| o.iter().filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_string()))).collect()).unwrap_or_default();
    VARS.with(|x| *x.borrow_mut() = m);
}

pub fn vars() -> serde_json::Value {
    VARS.with(|x| serde_json::to_value(&*x.borrow()).unwrap_or_default())
}

/// Does a rewritten request choose something to show (a core argument), or only set variables?
pub fn has_core_var(req: &crate::http::Req) -> bool {
    CORE_VARS.iter().any(|v| req.get.has(v))
}

/// A valid query variable name.
pub fn valid_var(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !CORE_VARS.contains(&v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules_expand() {
        let r =
            check("shop", vec![RuleDecl { regex: "^events/([0-9]{4})/([a-z-]+)/?$".into(), query: "index.php?post_type=event&year=$matches[1]&event_slug=$matches[2]".into(), after: "top".into() }]);
        assert_eq!(r.len(), 1);
        assert_eq!(expand(&r[0], "events/2026/rust-conf/").unwrap(), vec![("post_type".into(), "event".into()), ("year".into(), "2026".into()), ("event_slug".into(), "rust-conf".into())]);
        assert!(expand(&r[0], "events/20x6/a/").is_none());
        assert!(check("x", vec![RuleDecl { regex: "^rp-admin/x".into(), query: "a=1".into(), after: String::new() }]).is_empty());
        assert!(check("x", vec![RuleDecl { regex: "(".into(), query: "a=1".into(), after: String::new() }]).is_empty());
        assert!(valid_var("shop_view") && !valid_var("p") && !valid_var("a b"));
    }
}
