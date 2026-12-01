//! Address bases of content types and taxonomies that plugins add: `/product/<slug>/`,
//! `/product-category/<slug>/`. A plugin asks for one with `rewrite: {slug: 'product'}` (as in
//! WordPress); the owner can change it under Settings › Permalinks. Addresses under an earlier
//! base, or under the type's own name, move on with a 301 once nothing else answers there.

use crate::app::{App, PostType, Taxonomy};
use serde_json::{json, Value};

/// Owner-chosen bases, by type or taxonomy name.
const BASES: &str = "rp_permalink_bases";
/// Bases used before, by name (newest last), so old links keep working.
const OLD_BASES: &str = "rp_permalink_old_bases";

/// Addresses the core and its sections own: never a base.
const RESERVED: &[&str] = &["rp-admin", "rp-json", "rp-content", "rp-login", "rp-mcp", "rp-ws", "wp-admin", "wp-json", "wp-content", "wp-includes", "wp-login.php", "author", "search", "page", "feed", "comments", "sitemap.xml", "apps"];

/// A base as one address segment: lowercase letters, digits, `-` and `_`.
pub fn clean_base(s: &str) -> Option<String> {
    let b = s.trim().trim_matches('/').to_ascii_lowercase();
    (!b.is_empty() && b.len() <= 60 && b.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')).then_some(b)
}

/// The base a plugin asked for in `rewrite.slug`, if it is a usable single segment.
pub fn requested(rewrite: &Value) -> Option<String> {
    rewrite["slug"].as_str().and_then(clean_base)
}

fn chosen(app: &App, name: &str) -> Option<String> {
    app.opt_json(BASES)[name].as_str().and_then(clean_base)
}

pub fn type_base(app: &App, pt: &PostType) -> String {
    chosen(app, &pt.name).unwrap_or_else(|| pt.rewrite_slug.clone())
}

pub fn tax_base(app: &App, tx: &Taxonomy) -> String {
    chosen(app, &tx.name).unwrap_or_else(|| tx.rewrite_slug.clone())
}

/// Types and taxonomies from plugins whose base can be set: (name, label, current base, default).
pub fn editable(app: &App) -> Vec<(String, String, String, String)> {
    let reg = app.registry.read();
    let types = reg.post_types.iter().filter(|p| p.source != "core" && p.public).map(|p| (p.name.clone(), p.label.clone(), type_base(app, p), p.rewrite_slug.clone()));
    let taxes = reg.taxonomies.iter().filter(|t| t.source != "core" && t.public && t.name != "nav_menu").map(|t| (t.name.clone(), t.label.clone(), tax_base(app, t), t.rewrite_slug.clone()));
    types.chain(taxes).collect()
}

/// Save the owner's bases (`name → base`; empty means the plugin's default). Returns errors.
pub fn save(app: &App, wanted: &[(String, String)]) -> Vec<String> {
    let list = editable(app);
    let mut errors = Vec::new();
    let mut bases = app.opt_json(BASES).as_object().cloned().unwrap_or_default();
    let mut old = app.opt_json(OLD_BASES).as_object().cloned().unwrap_or_default();
    // Bases taken by core addresses and the other types and taxonomies.
    let core_taken = [app.opt("category_base"), app.opt("tag_base"), "category".into(), "tag".into(), "attachment".into()];
    let mut taken: Vec<(String, String)> = list.iter().map(|(n, _, b, _)| (n.clone(), b.clone())).collect();
    for (name, raw) in wanted {
        let Some((_, label, current, default)) = list.iter().find(|(n, ..)| n == name) else { continue };
        let base = if raw.trim().is_empty() {
            default.clone()
        } else {
            match clean_base(raw) {
                Some(b) => b,
                None => {
                    errors.push(format!("{label}: use lowercase letters, numbers, - and _ only (one word, no slashes)."));
                    continue;
                }
            }
        };
        if base == *current {
            continue;
        }
        if RESERVED.contains(&base.as_str()) || core_taken.iter().any(|c| c.trim_matches('/') == base) || taken.iter().any(|(n, b)| n != name && *b == base) {
            errors.push(format!("{label}: “{base}” is already used by another address."));
            continue;
        }
        let mut prev: Vec<Value> = old.get(name).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        prev.retain(|v| v.as_str() != Some(current.as_str()) && v.as_str() != Some(base.as_str()));
        prev.push(json!(current));
        let skip = prev.len().saturating_sub(10);
        old.insert(name.clone(), json!(prev[skip..].to_vec()));
        if base == *default {
            bases.remove(name);
        } else {
            bases.insert(name.clone(), json!(base));
        }
        if let Some(t) = taken.iter_mut().find(|(n, _)| n == name) {
            t.1 = base;
        }
    }
    app.update_option_json(BASES, &Value::Object(bases));
    app.update_option_json(OLD_BASES, &Value::Object(old));
    errors
}

/// A request under a type's or taxonomy's earlier base (or its plain name) that answers under the
/// current one: where to send it. Only used when nothing else answered the address.
pub fn moved(app: &App, path: &str) -> Option<String> {
    let trimmed = path.trim_start_matches('/');
    let (first, rest) = trimmed.split_once('/').unwrap_or((trimmed, ""));
    if first.is_empty() {
        return None;
    }
    let old = app.opt_json(OLD_BASES);
    for (name, _, base, _) in editable(app) {
        let earlier = old[&name].as_array().into_iter().flatten().filter_map(|v| v.as_str()).any(|b| b == first);
        if first != base && (first == name || earlier) {
            return Some(format!("/{base}/{rest}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn bases() {
        use super::clean_base;
        assert_eq!(clean_base("/Product/").as_deref(), Some("product"));
        assert_eq!(clean_base("product-category").as_deref(), Some("product-category"));
        assert!(clean_base("shop/product").is_none());
        assert!(clean_base("").is_none());
        assert!(clean_base("a b").is_none());
        assert_eq!(super::requested(&serde_json::json!({"slug": "product", "with_front": false})).as_deref(), Some("product"));
        assert!(super::requested(&serde_json::json!(false)).is_none());
    }
}
