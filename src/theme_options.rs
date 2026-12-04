//! Theme options: a theme lists what the site owner can change in `theme-options.json`, and
//! Appearance › Theme Options edits it. Values live in `theme_mods_<theme>` like WordPress's
//! theme mods (next to the menu locations), and templates read them as `options.<id>`.
//!
//! ```json
//! {"sections": [{"id": "hero", "title": "Home hero", "fields": [
//!   {"id": "hero_title", "type": "text", "label": "Headline", "default": "…"},
//!   {"id": "hero_image", "type": "image", "label": "Image"},
//!   {"id": "accent", "type": "color", "label": "Accent", "default": "#b7410e"},
//!   {"id": "show_hero", "type": "toggle", "label": "Show the hero", "default": true},
//!   {"id": "cta", "type": "link", "label": "Button"},
//!   {"id": "layout", "type": "select", "label": "Layout", "options": {"grid": "Grid", "list": "List"}},
//!   {"id": "features", "type": "repeater", "label": "Features", "fields": [ … ]}
//! ]}]}
//! ```
//! Types: text, textarea, richtext, url, number, color, toggle, select, image, file, page, post,
//! link, repeater.
//! Images are attachment IDs; templates get `{id, url, alt, width, height, srcset, sizes,
//! thumbnail, medium, medium_large, large}`. `file` is any media item (`{id, url, title, mime}`).
//! `page` / `post` (with `"post_type"`) store the item's ID; templates get `{id, url, title}`.
//!
//! Links point at what they link to, not at an address: a `link` stores `{"text", "target":
//! "post:12" | "term:5" | "media:7" | "home" | "custom", "url", "new_tab"}` and templates get the
//! item's address as it is now, so changing a slug, the permalink structure or where media lives
//! never breaks it. Only `"custom"` links (and `url` fields) keep the address that was typed. A
//! link to something deleted or unpublished falls back to the last address it had, with
//! `broken: true`. Colors and numbers are also CSS variables
//! (`--opt-<id>`) in `theme_options_css`, handy for Tailwind (`bg-[var(--opt-accent)]`).

use crate::app::App;
use serde_json::{json, Map, Value};
use std::path::Path;

pub const FILE: &str = "theme-options.json";

pub fn schema(dir: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(dir.join(FILE)).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v["sections"].is_array().then_some(v)
}

fn mods_key(slug: &str) -> String {
    format!("theme_mods_{slug}")
}

pub fn stored(app: &App, slug: &str) -> Map<String, Value> {
    app.opt_json(&mods_key(slug)).as_object().cloned().unwrap_or_default()
}

/// Replace every stored value of a theme (rolling back a change).
pub fn replace(app: &App, slug: &str, mods: Map<String, Value>) {
    app.update_option_json(&mods_key(slug), &Value::Object(mods));
}

/// Save the owner's values (keeps other theme mods such as menu locations).
pub fn save(app: &App, slug: &str, values: Map<String, Value>) {
    let mut mods = stored(app, slug);
    for (k, v) in values {
        mods.insert(k, v);
    }
    app.update_option_json(&mods_key(slug), &Value::Object(mods));
}

fn image(app: &App, v: &Value) -> Value {
    let id = v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
    let Some(p) = (id > 0).then(|| app.get_post(id)).flatten().filter(|p| p.post_type == "attachment") else { return Value::Null };
    let mut out = json!({"id": id, "url": crate::media::attachment_url(app, &p), "alt": app.post_meta(id, "_wp_attachment_image_alt")});
    if let Some((set, sizes, w, h)) = crate::media::srcset(app, id) {
        out["srcset"] = json!(set);
        out["sizes"] = json!(sizes);
        out["width"] = json!(w);
        out["height"] = json!(h);
    }
    for s in ["thumbnail", "medium", "medium_large", "large"] {
        out[s] = json!(crate::media::size_url(app, id, s));
    }
    out
}

/// What a link target ("post:12", "term:5", "media:7", "home") points at now: (address, title).
pub fn target_url(app: &App, target: &str) -> Option<(String, String)> {
    if target == "home" {
        return Some((app.home_url("/"), app.blogname()));
    }
    let (kind, id) = target.split_once(':')?;
    let id: i64 = id.parse().ok().filter(|n| *n > 0)?;
    match kind {
        "post" => app.get_post(id).filter(|p| p.status == "publish" && p.post_type != "attachment").map(|p| (app.permalink(&p), crate::util::strip_tags(&p.title))),
        "media" => app.get_post(id).filter(|p| p.post_type == "attachment").map(|p| (crate::media::attachment_url(app, &p), crate::util::strip_tags(&p.title))),
        "term" => app.get_term(id).map(|t| (app.term_link(&t), t.name.clone())),
        _ => None,
    }
}

/// A valid target string, or None.
fn clean_target(t: &str) -> Option<String> {
    let t = t.trim();
    if t == "home" || t == "custom" {
        return Some(t.to_string());
    }
    let (kind, id) = t.split_once(':')?;
    (["post", "term", "media"].contains(&kind) && id.parse::<i64>().is_ok_and(|n| n > 0)).then(|| t.to_string())
}

fn post_ref(app: &App, v: &Value, post_type: &str) -> Value {
    let id = v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(0);
    match (id > 0).then(|| app.get_post(id)).flatten().filter(|p| p.status == "publish" && (post_type.is_empty() || p.post_type == post_type)) {
        Some(p) => json!({"id": id, "url": app.permalink(&p), "title": crate::util::strip_tags(&p.title)}),
        None => Value::Null,
    }
}

/// One field's value for templates (defaults applied, images and links expanded).
fn resolve(app: &App, f: &Value, raw: Option<&Value>) -> Value {
    let raw = raw.filter(|v| !v.is_null() && v.as_str() != Some("")).cloned().unwrap_or_else(|| f["default"].clone());
    match f["type"].as_str().unwrap_or("text") {
        "image" => image(app, &raw),
        "file" => {
            let id = raw.as_i64().or_else(|| raw.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
            match (id > 0).then(|| app.get_post(id)).flatten().filter(|p| p.post_type == "attachment") {
                Some(p) => json!({"id": id, "url": crate::media::attachment_url(app, &p), "title": crate::util::strip_tags(&p.title), "mime": p.mime_type}),
                None => Value::Null,
            }
        }
        "page" => post_ref(app, &raw, f["post_type"].as_str().unwrap_or("page")),
        "post" => post_ref(app, &raw, f["post_type"].as_str().unwrap_or("post")),
        "toggle" => json!(crate::util::truthy(&raw)),
        "number" => raw.as_f64().or_else(|| raw.as_str().and_then(|s| s.parse().ok())).map(|n| json!(n)).unwrap_or(Value::Null),
        "link" => {
            let o = raw.as_object().cloned().unwrap_or_default();
            let target = o.get("target").and_then(|t| t.as_str()).and_then(clean_target).unwrap_or_else(|| "custom".into());
            let saved_url = stored_url(o.get("url").and_then(|u| u.as_str()).unwrap_or(""));
            let text = crate::util::decode_entities(o.get("text").and_then(|t| t.as_str()).unwrap_or(""));
            let (url, title, broken) = if target == "custom" {
                (saved_url, String::new(), false)
            } else {
                match target_url(app, &target) {
                    Some((u, t)) => (u, t, false),
                    None => (saved_url, String::new(), true),
                }
            };
            json!({"text": if text.is_empty() { title.clone() } else { text }, "url": url, "new_tab": o.get("new_tab").map(crate::util::truthy).unwrap_or(false), "target": target, "title": title, "broken": broken})
        }
        "repeater" => {
            let fields = f["fields"].as_array().cloned().unwrap_or_default();
            json!(raw
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|row| {
                    let mut o = Map::new();
                    for sf in &fields {
                        let id = sf["id"].as_str().unwrap_or("");
                        o.insert(id.to_string(), resolve(app, sf, row.get(id)));
                    }
                    Value::Object(o)
                })
                .collect::<Vec<_>>())
        }
        "url" => json!(stored_url(raw.as_str().unwrap_or(""))),
        // Templates escape text themselves: an entity typed into a value or a default ("&#8217;",
        // "&amp;") would show literally, so values hold plain characters.
        "text" | "textarea" => match raw.as_str() {
            Some(t) => json!(crate::util::decode_entities(t)),
            None => raw,
        },
        _ => raw,
    }
}

/// Ids of the posts, pages and media a field's value points at.
fn referenced(f: &Value, raw: &Value, ids: &mut Vec<i64>) {
    let num = |v: &Value| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|n| *n > 0);
    match f["type"].as_str().unwrap_or("text") {
        "image" | "file" | "page" | "post" => ids.extend(num(raw)),
        "link" => {
            if let Some((kind, id)) = raw["target"].as_str().and_then(|t| t.split_once(':')) {
                if kind == "post" || kind == "media" {
                    ids.extend(id.parse::<i64>().ok().filter(|n| *n > 0));
                }
            }
        }
        "repeater" => {
            for row in raw.as_array().into_iter().flatten() {
                for sf in f["fields"].as_array().into_iter().flatten() {
                    let id = sf["id"].as_str().unwrap_or("");
                    let v = row.get(id).filter(|v| !v.is_null() && v.as_str() != Some("")).cloned().unwrap_or_else(|| sf["default"].clone());
                    referenced(sf, &v, ids);
                }
            }
        }
        _ => {}
    }
}

/// A stored address as plain text for a template (which escapes it). Older versions stored it
/// HTML-escaped (`&amp;`).
fn stored_url(u: &str) -> String {
    crate::util::esc_url_raw(&crate::util::decode_entities(u))
}

fn fields(schema: &Value) -> Vec<Value> {
    schema["sections"].as_array().into_iter().flatten().flat_map(|s| s["fields"].as_array().cloned().unwrap_or_default()).collect()
}

/// `options` for templates and the CSS variables line. `overrides` are unsaved values from the
/// customizer's live preview; they take the place of the stored ones.
pub fn context_with(app: &App, dir: &Path, slug: &str, overrides: Option<Map<String, Value>>) -> (Value, String) {
    let Some(schema) = schema(dir) else { return (json!({}), String::new()) };
    let mut mods = stored(app, slug);
    if let Some(o) = overrides {
        mods.extend(o);
    }
    // Every post, page and image the options point at, loaded together (with their meta) rather
    // than one query each.
    let mut ids = Vec::new();
    for f in fields(&schema) {
        let id = f["id"].as_str().unwrap_or("");
        let raw = mods.get(id).filter(|v| !v.is_null() && v.as_str() != Some("")).cloned().unwrap_or_else(|| f["default"].clone());
        referenced(&f, &raw, &mut ids);
    }
    if !ids.is_empty() {
        app.prime_posts(&ids);
    }
    let mut out = Map::new();
    let mut css = Vec::new();
    for f in fields(&schema) {
        let id = f["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        let v = resolve(app, &f, mods.get(&id));
        match f["type"].as_str() {
            Some("color") => {
                if let Some(c) = v.as_str().filter(|c| c.chars().all(|ch| ch.is_ascii_alphanumeric() || "#(),.% -".contains(ch))) {
                    css.push(format!("--opt-{}:{c}", id.replace('_', "-")));
                }
            }
            Some("number") => {
                if let Some(n) = v.as_f64() {
                    css.push(format!("--opt-{}:{n}", id.replace('_', "-")));
                }
            }
            _ => {}
        }
        out.insert(id, v);
    }
    let css = if css.is_empty() { String::new() } else { format!(":root{{{}}}", css.join(";")) };
    (Value::Object(out), css)
}

/// Read the posted form back into stored values (validated against the schema).
pub fn from_form(app: &App, schema: &Value, form: &crate::http::Params) -> Map<String, Value> {
    let mut out = Map::new();
    for f in fields(schema) {
        let id = f["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        out.insert(id.clone(), field_from_form(app, &f, form, &format!("opt[{id}]")));
    }
    out
}

fn field_from_form(app: &App, f: &Value, form: &crate::http::Params, name: &str) -> Value {
    let get = |k: &str| form.str(k);
    match f["type"].as_str().unwrap_or("text") {
        "toggle" => json!(form.has(name)),
        "number" => get(name).trim().parse::<f64>().map(|n| json!(n)).unwrap_or(Value::Null),
        "image" | "file" | "page" | "post" => get(name).trim().parse::<i64>().ok().filter(|n| *n > 0).map(|n| json!(n)).unwrap_or(Value::Null),
        "color" => {
            let c = get(name).trim().to_string();
            if c.starts_with('#') && c.len() <= 9 && c[1..].chars().all(|ch| ch.is_ascii_hexdigit()) {
                json!(c)
            } else {
                Value::Null
            }
        }
        "url" => json!(crate::util::esc_url_raw(get(name).trim())),
        "select" => {
            let v = get(name);
            if f["options"].get(&v).is_some() {
                json!(v)
            } else {
                Value::Null
            }
        }
        "link" => {
            let target = clean_target(&get(&format!("{name}[target]"))).unwrap_or_else(|| "custom".into());
            // Linked items keep their current address as a fallback in case they're deleted later.
            let url = if target == "custom" { crate::util::esc_url_raw(get(&format!("{name}[url]")).trim()) } else { target_url(app, &target).map(|(u, _)| u).unwrap_or_default() };
            json!({"text": get(&format!("{name}[text]")), "target": target, "url": url, "new_tab": form.has(&format!("{name}[new_tab]"))})
        }
        "repeater" => {
            let n: usize = get(&format!("{name}[count]")).parse().unwrap_or(0).min(100);
            let subs = f["fields"].as_array().cloned().unwrap_or_default();
            json!((0..n)
                .filter(|i| form.has(&format!("{name}[{i}][_keep]")))
                .map(|i| {
                    let mut o = Map::new();
                    for sf in &subs {
                        let sid = sf["id"].as_str().unwrap_or("");
                        o.insert(sid.to_string(), field_from_form(app, sf, form, &format!("{name}[{i}][{sid}]")));
                    }
                    Value::Object(o)
                })
                .collect::<Vec<_>>())
        }
        "richtext" => json!(crate::util::kses(&get(name))),
        _ => json!(get(name)),
    }
}
