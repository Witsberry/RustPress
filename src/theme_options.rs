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
//! Types: text, textarea, richtext, url, number, color, toggle, select, image, link, repeater.
//! Images are attachment IDs; templates get `{id, url, alt, width, height, srcset, sizes,
//! thumbnail, medium, medium_large, large}`. Colors and numbers are also CSS variables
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

/// One field's value for templates (defaults applied, images and links expanded).
fn resolve(app: &App, f: &Value, raw: Option<&Value>) -> Value {
    let raw = raw.filter(|v| !v.is_null() && v.as_str() != Some("")).cloned().unwrap_or_else(|| f["default"].clone());
    match f["type"].as_str().unwrap_or("text") {
        "image" => image(app, &raw),
        "toggle" => json!(crate::util::truthy(&raw)),
        "number" => raw.as_f64().or_else(|| raw.as_str().and_then(|s| s.parse().ok())).map(|n| json!(n)).unwrap_or(Value::Null),
        "link" => {
            let o = raw.as_object().cloned().unwrap_or_default();
            json!({"text": o.get("text").cloned().unwrap_or(json!("")), "url": o.get("url").cloned().unwrap_or(json!("")), "new_tab": o.get("new_tab").map(crate::util::truthy).unwrap_or(false)})
        }
        "repeater" => {
            let fields = f["fields"].as_array().cloned().unwrap_or_default();
            json!(raw.as_array().cloned().unwrap_or_default().iter().map(|row| {
                let mut o = Map::new();
                for sf in &fields {
                    let id = sf["id"].as_str().unwrap_or("");
                    o.insert(id.to_string(), resolve(app, sf, row.get(id)));
                }
                Value::Object(o)
            }).collect::<Vec<_>>())
        }
        _ => raw,
    }
}

fn fields(schema: &Value) -> Vec<Value> {
    schema["sections"].as_array().into_iter().flatten().flat_map(|s| s["fields"].as_array().cloned().unwrap_or_default()).collect()
}

/// `options` for templates, and the CSS variables line.
pub fn context(app: &App, dir: &Path, slug: &str) -> (Value, String) {
    context_with(app, dir, slug, None)
}

/// Like `context`, with unsaved values (the live preview) taking the place of the stored ones.
pub fn context_with(app: &App, dir: &Path, slug: &str, overrides: Option<Map<String, Value>>) -> (Value, String) {
    let Some(schema) = schema(dir) else { return (json!({}), String::new()) };
    let mut mods = stored(app, slug);
    if let Some(o) = overrides {
        mods.extend(o);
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
pub fn from_form(schema: &Value, form: &crate::http::Params) -> Map<String, Value> {
    let mut out = Map::new();
    for f in fields(schema) {
        let id = f["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        out.insert(id.clone(), field_from_form(&f, form, &format!("opt[{id}]")));
    }
    out
}

fn field_from_form(f: &Value, form: &crate::http::Params, name: &str) -> Value {
    let get = |k: &str| form.str(k);
    match f["type"].as_str().unwrap_or("text") {
        "toggle" => json!(form.has(name)),
        "number" => get(name).trim().parse::<f64>().map(|n| json!(n)).unwrap_or(Value::Null),
        "image" => get(name).trim().parse::<i64>().map(|n| json!(n)).unwrap_or(Value::Null),
        "color" => {
            let c = get(name).trim().to_string();
            if c.starts_with('#') && c.len() <= 9 && c[1..].chars().all(|ch| ch.is_ascii_hexdigit()) { json!(c) } else { Value::Null }
        }
        "url" => json!(crate::util::esc_url(get(name).trim())),
        "select" => {
            let v = get(name);
            if f["options"].get(&v).is_some() { json!(v) } else { Value::Null }
        }
        "link" => json!({"text": get(&format!("{name}[text]")), "url": crate::util::esc_url(get(&format!("{name}[url]")).trim()), "new_tab": form.has(&format!("{name}[new_tab]"))}),
        "repeater" => {
            let n: usize = get(&format!("{name}[count]")).parse().unwrap_or(0).min(100);
            let subs = f["fields"].as_array().cloned().unwrap_or_default();
            json!((0..n).filter(|i| form.has(&format!("{name}[{i}][_keep]"))).map(|i| {
                let mut o = Map::new();
                for sf in &subs {
                    let sid = sf["id"].as_str().unwrap_or("");
                    o.insert(sid.to_string(), field_from_form(sf, form, &format!("{name}[{i}][{sid}]")));
                }
                Value::Object(o)
            }).collect::<Vec<_>>())
        }
        "richtext" => json!(crate::util::kses(&get(name))),
        _ => json!(get(name)),
    }
}
