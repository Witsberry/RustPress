//! Custom fields: meta boxes plugins add to the post editor, and meta registered with a type.
//!
//! * **Declared boxes** (any plugin language, including the sandbox): the plugin lists its fields
//!   (text, number, select, image, related post, repeater…); RustPress draws them, checks every
//!   value against its type and saves it as post meta. Nothing of the plugin runs on save.
//! * **Drawn boxes** (`add_meta_box` in PHP, `addMetaBox(…, render)` elsewhere): the plugin returns
//!   the box's HTML; on save it reads the submitted form in `save_post` (`$_POST` in PHP,
//!   `context().request.post` elsewhere) and writes with `update_post_meta`.
//! * **Registered meta** (`register_post_meta`, `registerMeta`): a type, a default and whether the
//!   REST API shows it (`show_in_rest`); fields of declared boxes are registered too.

use crate::app::App;
use crate::util::{esc_attr, esc_html};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

pub const TYPES: &[&str] = &["text", "textarea", "html", "number", "url", "email", "date", "time", "datetime", "color", "checkbox", "select", "radio", "image", "file", "post", "user", "repeater"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Field {
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub default: Value,
    #[serde(default)]
    pub required: bool,
    /// select / radio: [{"value": "s", "label": "Small"}], ["s", "m"] or {"s": "Small"} (#33).
    #[serde(default, deserialize_with = "any_options")]
    pub options: Vec<Value>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    /// post: the content type to pick from (default "post"); user: a role to limit to.
    #[serde(default)]
    pub post_type: String,
    #[serde(default)]
    pub role: String,
    /// repeater: the fields of each row (no nested repeaters).
    #[serde(default)]
    pub fields: Vec<Field>,
    /// Shown in the REST API (default: yes for keys not starting with _).
    #[serde(default)]
    pub show_in_rest: Option<bool>,
}

/// Options as a list, or a {value: label} map in its order (what many plugins write).
fn any_options<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Value>, D::Error> {
    match Value::deserialize(d)? {
        Value::Array(a) => Ok(a),
        Value::Object(m) => Ok(m.into_iter().map(|(value, label)| json!({"value": value, "label": label.as_str().map(String::from).unwrap_or_else(|| label.to_string())})).collect()),
        Value::Null => Ok(Vec::new()),
        other => Err(serde::de::Error::custom(format!("options must be a list or a {{value: label}} map, not {other}"))),
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MetaBox {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub post_types: Vec<String>,
    /// "normal" (under the content) or "side".
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub fields: Vec<Field>,
    /// Drawn by the plugin (it returns the HTML and saves in save_post).
    #[serde(default)]
    pub render: bool,
    /// Meta keys a drawn box writes (so the plugin may write them without the content permission).
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub capability: String,
    /// What the fields belong to: "post" (default), "user" (profile screens) or "term".
    #[serde(default)]
    pub object: String,
    /// For "term" boxes: the taxonomies (default category).
    #[serde(default)]
    pub taxonomies: Vec<String>,
    #[serde(skip_deserializing)]
    pub source: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RegisteredMeta {
    /// "post", "page", a custom type, or "*" for every type.
    #[serde(default)]
    pub post_type: String,
    pub key: String,
    /// string, integer, number, boolean, array, object.
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub default: Value,
    #[serde(default)]
    pub show_in_rest: bool,
    #[serde(default)]
    pub description: String,
    /// Kept with each revision of the post and restored with it (a page builder's layout).
    #[serde(default, alias = "revisions_enabled")]
    pub revisions: bool,
    /// register_meta's object type: post (default), user, term or comment. Post and comment meta
    /// are typed and in the REST API; the others are accepted and stay readable with get_*_meta.
    #[serde(default, skip_serializing)]
    pub object: String,
    #[serde(skip_deserializing)]
    pub source: String,
}

/// Keys only the core writes.
pub fn reserved_key(k: &str) -> bool {
    // As MySQL compares keys: any case, and only plain names (see permissions::plain_name).
    let l = k.to_ascii_lowercase();
    k.is_empty()
        || k.len() > 190
        || !crate::plugins::permissions::plain_name(k)
        || l.starts_with("_wp_")
        || l.starts_with("_rp_")
        || l.starts_with("_edit_")
        || l == "_thumbnail_id"
        || k.chars().any(|c| c.is_control() || c == '<' || c == '>')
}

fn valid_key(k: &str) -> bool {
    !reserved_key(k) && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Check a box from a plugin; None (with a log line) if it can't be used.
pub fn check_box(slug: &str, mut b: MetaBox) -> Option<MetaBox> {
    let warn = |m: String| crate::logs::warning(&format!("plugin:{slug}"), &m);
    if b.id.is_empty() || !b.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') || b.id.len() > 60 {
        warn(format!("meta box id “{}” must be letters, digits, - and _; ignored", b.id));
        return None;
    }
    b.object = match b.object.as_str() {
        "user" | "term" | "option" => b.object.clone(),
        _ => "post".into(),
    };
    if b.post_types.is_empty() {
        b.post_types = vec!["post".into()];
    }
    if b.object == "term" && b.taxonomies.is_empty() {
        b.taxonomies = vec!["category".into()];
    }
    if b.context != "side" {
        b.context = "normal".into();
    }
    if b.title.trim().is_empty() {
        b.title = b.id.replace(['-', '_'], " ");
    }
    b.fields.retain(|f| {
        let ok = valid_key(&f.key) && (f.kind.is_empty() || TYPES.contains(&f.kind.as_str()));
        if !ok {
            warn(format!("meta box {}: field “{}” of type “{}” isn't valid; skipped", b.id, f.key, f.kind));
        }
        ok
    });
    for f in b.fields.iter_mut() {
        if f.kind.is_empty() {
            f.kind = "text".into();
        }
        if f.label.is_empty() {
            f.label = f.key.trim_start_matches('_').replace(['_', '-'], " ");
        }
        f.fields.retain(|sf| valid_key(&sf.key) && sf.kind != "repeater" && (sf.kind.is_empty() || TYPES.contains(&sf.kind.as_str())));
        for sf in f.fields.iter_mut() {
            if sf.kind.is_empty() {
                sf.kind = "text".into();
            }
            if sf.label.is_empty() {
                sf.label = sf.key.replace(['_', '-'], " ");
            }
        }
    }
    b.keys.retain(|k| valid_key(k));
    if b.fields.is_empty() && !b.render {
        warn(format!("meta box {} has no fields and isn't drawn by the plugin; ignored", b.id));
        return None;
    }
    b.source = slug.to_string();
    Some(b)
}

pub fn check_meta(slug: &str, mut m: RegisteredMeta) -> Option<RegisteredMeta> {
    if !valid_key(&m.key) {
        crate::logs::warning(&format!("plugin:{slug}"), &format!("register_meta: “{}” can't be used as a key; ignored", m.key));
        return None;
    }
    if m.post_type.is_empty() {
        m.post_type = "*".into();
    }
    if !["string", "integer", "number", "boolean", "array", "object"].contains(&m.kind.as_str()) {
        m.kind = "string".into();
    }
    m.source = slug.to_string();
    Some(m)
}

/// The type a field's value has in the REST API.
fn rest_type(kind: &str) -> &'static str {
    match kind {
        "number" => "number",
        "image" | "file" | "post" | "user" => "integer",
        "checkbox" => "boolean",
        "repeater" => "array",
        _ => "string",
    }
}

/// Meta registered for a post type: declared directly, and every field of a declared box.
pub fn registered_for(app: &App, post_type: &str) -> Vec<RegisteredMeta> {
    let reg = app.registry.read();
    let mut out: Vec<RegisteredMeta> = reg.registered_meta.iter().filter(|m| m.post_type == "*" || m.post_type == post_type).cloned().collect();
    for b in reg.meta_boxes.iter().filter(|b| b.object == "post" && b.post_types.iter().any(|t| t == post_type || t == "*")) {
        for f in &b.fields {
            if !out.iter().any(|m| m.key == f.key) {
                out.push(RegisteredMeta {
                    post_type: post_type.into(),
                    key: f.key.clone(),
                    kind: rest_type(&f.kind).into(),
                    default: f.default.clone(),
                    show_in_rest: f.show_in_rest.unwrap_or(!f.key.starts_with('_')),
                    description: f.label.clone(),
                    revisions: false,
                    object: String::new(),
                    source: b.source.clone(),
                });
            }
        }
    }
    out
}

/// A stored value as the registered type (REST output).
pub fn typed(kind: &str, raw: Option<String>, default: &Value) -> Value {
    let Some(raw) = raw else { return default.clone() };
    match kind {
        "integer" => raw.trim().parse::<i64>().map(Value::from).unwrap_or(default.clone()),
        "number" => raw.trim().parse::<f64>().ok().and_then(|f| serde_json::Number::from_f64(f).map(Value::Number)).unwrap_or(default.clone()),
        "boolean" => json!(matches!(raw.trim(), "1" | "true" | "yes" | "on")),
        "array" | "object" => serde_json::from_str(&raw).unwrap_or(default.clone()),
        _ => json!(raw),
    }
}

/// A REST value to store for a registered type; Err if it doesn't fit.
pub fn untyped(kind: &str, v: &Value) -> Result<String, String> {
    Ok(match kind {
        "integer" => v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).ok_or("must be a whole number")?.to_string(),
        "number" => v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).ok_or("must be a number")?.to_string(),
        "boolean" => {
            if v.as_bool().unwrap_or(false) || v == "1" || v == "true" {
                "1".into()
            } else {
                String::new()
            }
        }
        "array" if v.is_array() => v.to_string(),
        "object" if v.is_object() => v.to_string(),
        "array" | "object" => return Err(format!("must be {}", if kind == "array" { "a list" } else { "an object" })),
        _ => crate::util::strip_tags(&v.as_str().map(String::from).unwrap_or_else(|| v.to_string())),
    })
}

/// Boxes for the editor of this post type.
pub fn boxes_for(app: &App, post_type: &str) -> Vec<MetaBox> {
    app.registry.read().meta_boxes.iter().filter(|b| b.object == "post" && b.post_types.iter().any(|t| t == post_type || t == "*")).cloned().collect()
}

/// Boxes for user profiles, or for the terms of a taxonomy.
pub fn boxes_for_object(app: &App, object: &str, taxonomy: &str) -> Vec<MetaBox> {
    app.registry.read().meta_boxes.iter().filter(|b| b.object == object && (object != "term" || b.taxonomies.iter().any(|t| t == taxonomy || t == "*"))).cloned().collect()
}

/// The fields of user or term boxes as form-table sections (`id` 0: a new one).
pub fn render_object(app: &App, object: &str, taxonomy: &str, id: i64) -> String {
    let mt = if object == "user" { crate::db::MetaType::User } else { crate::db::MetaType::Term };
    let mut out = String::new();
    for b in boxes_for_object(app, object, taxonomy) {
        if !b.capability.is_empty() && !app.current_user_can(&b.capability) {
            continue;
        }
        let rows: String = b
            .fields
            .iter()
            .map(|f| {
                let stored = if id > 0 { app.db.get_meta(mt, id, &f.key) } else { None };
                format!("<div class=\"rpf-box\" style=\"max-width:640px;margin-bottom:14px\">{}</div>", field_row(app, f, &stored.unwrap_or_else(|| default_str(f))))
            })
            .collect();
        out.push_str(&format!("<h2>{}</h2>{rows}", esc_html(&b.title)));
    }
    out
}

/// A settings screen's sections (fields are options), as form rows.
pub fn render_settings(app: &App, boxes: &[MetaBox]) -> String {
    let mut out = String::new();
    for b in boxes {
        let rows: String = b
            .fields
            .iter()
            .map(|f| {
                let stored = app.option(&f.key);
                format!("<div class=\"rpf-box\" style=\"max-width:640px;margin-bottom:14px\">{}</div>", field_row(app, f, &stored.unwrap_or_else(|| default_str(f))))
            })
            .collect();
        if !b.title.is_empty() {
            out.push_str(&format!("<h2>{}</h2>", esc_html(&b.title)));
        }
        out.push_str(&rows);
    }
    out
}

/// Check a settings screen's form; the options to save, or every wrong field.
pub fn collect_settings(app: &App, boxes: &[MetaBox], form: &crate::http::Params) -> Result<Vec<(String, String)>, Vec<String>> {
    collect_boxes(app, boxes, form)
}

/// Check and save the user or term fields from a form. Errors list every wrong field.
pub fn save_object(app: &App, object: &str, taxonomy: &str, id: i64, form: &crate::http::Params) -> Result<(), Vec<String>> {
    let boxes: Vec<MetaBox> = boxes_for_object(app, object, taxonomy).into_iter().filter(|b| b.capability.is_empty() || app.current_user_can(&b.capability)).collect();
    let values = collect_boxes(app, &boxes, form)?;
    let mt = if object == "user" { crate::db::MetaType::User } else { crate::db::MetaType::Term };
    for (k, v) in values {
        if v.is_empty() {
            app.db.delete_meta(mt, id, &k);
        } else {
            app.db.update_meta(mt, id, &k, &v);
        }
    }
    if object == "term" {
        crate::pagecache::content_changed_by("term fields");
    }
    Ok(())
}

/// Keys the declared boxes of this post type own (kept out of the generic Custom Fields box).
pub fn owned_keys(app: &App, post_type: &str) -> Vec<String> {
    boxes_for(app, post_type).iter().flat_map(|b| b.fields.iter().map(|f| f.key.clone()).chain(b.keys.iter().cloned())).collect()
}

fn options(f: &Field) -> Vec<(String, String)> {
    f.options
        .iter()
        .filter_map(|o| match o {
            Value::String(s) => Some((s.clone(), s.clone())),
            Value::Number(n) => Some((n.to_string(), n.to_string())),
            Value::Object(m) => {
                let v = m.get("value").map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))?;
                Some((v.clone(), m.get("label").and_then(|l| l.as_str()).map(String::from).unwrap_or(v)))
            }
            _ => None,
        })
        .collect()
}

fn default_str(f: &Field) -> String {
    match &f.default {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

// ------------------------------------------------------------------ drawing

/// The input for one field. `name` is the form name, `value` the stored value.
fn input(app: &App, f: &Field, name: &str, value: &str, id: &str) -> String {
    let (n, v, i) = (esc_attr(name), esc_attr(value), esc_attr(id));
    let req = if f.required { " required" } else { "" };
    let ph = if f.placeholder.is_empty() { String::new() } else { format!(" placeholder=\"{}\"", esc_attr(&f.placeholder)) };
    let num = |k: &str, v: Option<f64>| v.map(|x| format!(" {k}=\"{x}\"")).unwrap_or_default();
    match f.kind.as_str() {
        "textarea" | "html" => format!("<textarea name=\"{n}\" id=\"{i}\" rows=\"{}\" class=\"large-text\"{req}{ph}>{}</textarea>", if f.kind == "html" { 6 } else { 3 }, esc_html(value)),
        "number" => format!(
            "<input type=\"number\" name=\"{n}\" id=\"{i}\" value=\"{v}\"{}{}{}{req}{ph}>",
            num("min", f.min),
            num("max", f.max),
            f.step.map(|s| format!(" step=\"{s}\"")).unwrap_or_else(|| " step=\"any\"".into())
        ),
        "url" | "email" | "date" | "time" | "color" => format!("<input type=\"{}\" name=\"{n}\" id=\"{i}\" value=\"{v}\" class=\"regular-text\"{req}{ph}>", f.kind),
        "datetime" => format!("<input type=\"datetime-local\" name=\"{n}\" id=\"{i}\" value=\"{v}\"{req}>"),
        "checkbox" => format!(
            "<input type=\"hidden\" name=\"{n}\" value=\"\"><label><input type=\"checkbox\" name=\"{n}\" id=\"{i}\" value=\"1\"{}> {}</label>",
            if value == "1" { " checked" } else { "" },
            esc_html(&f.label)
        ),
        "select" => format!(
            "<select name=\"{n}\" id=\"{i}\"{req}><option value=\"\">—</option>{}</select>",
            options(f).iter().map(|(ov, ol)| format!("<option value=\"{}\"{}>{}</option>", esc_attr(ov), if ov == value { " selected" } else { "" }, esc_html(ol))).collect::<String>()
        ),
        "radio" => options(f)
            .iter()
            .map(|(ov, ol)| {
                format!("<label style=\"margin-right:12px\"><input type=\"radio\" name=\"{n}\" value=\"{}\"{}> {}</label>", esc_attr(ov), if ov == value { " checked" } else { "" }, esc_html(ol))
            })
            .collect(),
        // The media library dialog (choose or upload); the stored value is the attachment id.
        "image" | "file" => crate::media::field_html(app, name, id, value.parse().unwrap_or(0), &f.kind, &f.label),
        "post" => {
            let pt = if f.post_type.is_empty() { "post" } else { f.post_type.as_str() };
            let items = app.db.rows(
                "SELECT ID, post_title FROM {posts} WHERE post_type=?1 AND post_status IN ('publish','draft','pending','private','future') ORDER BY post_title LIMIT 500",
                &crate::db::params![pt],
            );
            format!(
                "<select name=\"{n}\" id=\"{i}\"{req}><option value=\"\">—</option>{}</select>",
                items.iter().map(|r| format!("<option value=\"{}\"{}>{}</option>", r.i64(0), if r.i64(0).to_string() == value { " selected" } else { "" }, esc_html(&r.str(1)))).collect::<String>()
            )
        }
        "user" => {
            let users = app.db.rows("SELECT ID, display_name FROM {users} ORDER BY display_name LIMIT 500", &[]);
            format!(
                "<select name=\"{n}\" id=\"{i}\"{req}><option value=\"\">—</option>{}</select>",
                users.iter().map(|r| format!("<option value=\"{}\"{}>{}</option>", r.i64(0), if r.i64(0).to_string() == value { " selected" } else { "" }, esc_html(&r.str(1)))).collect::<String>()
            )
        }
        _ => format!("<input type=\"text\" name=\"{n}\" id=\"{i}\" value=\"{v}\" class=\"regular-text\"{req}{ph}>"),
    }
}

fn field_row(app: &App, f: &Field, value: &str) -> String {
    let id = format!("rpf-{}", f.key);
    let help = if f.description.is_empty() { String::new() } else { format!("<p class=\"description\">{}</p>", esc_html(&f.description)) };
    if f.kind == "repeater" {
        return repeater(app, f, value);
    }
    let label = if f.kind == "checkbox" {
        String::new()
    } else {
        format!("<label for=\"{}\" class=\"rpf-label\">{}{}</label>", esc_attr(&id), esc_html(&f.label), if f.required { " <span style=\"color:var(--rp-error)\">*</span>" } else { "" })
    };
    format!("<div class=\"rpf-field\">{label}{}{help}</div>", input(app, f, &format!("rpfield[{}]", f.key), value, &id))
}

/// Rows of sub-fields, added and removed in the browser; saved as a JSON list.
fn repeater(app: &App, f: &Field, value: &str) -> String {
    let rows: Vec<Map<String, Value>> = serde_json::from_str(value).unwrap_or_default();
    let row_html = |i: &str, row: &Map<String, Value>| -> String {
        let cells: String = f
            .fields
            .iter()
            .map(|sf| {
                let v = row.get(&sf.key).map(|v| v.as_str().map(String::from).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })).unwrap_or_default();
                let lbl = if sf.kind == "checkbox" { String::new() } else { format!("<label class=\"rpf-label\">{}</label>", esc_html(&sf.label)) };
                format!("<div class=\"rpf-cell\">{lbl}{}</div>", input(app, sf, &format!("rpfield[{}][{i}][{}]", f.key, sf.key), &v, &format!("rpf-{}-{i}-{}", f.key, sf.key)))
            })
            .collect();
        format!("<div class=\"rpf-row\">{cells}<button type=\"button\" class=\"button-link rpf-del\" onclick=\"this.closest('.rpf-row').remove()\" aria-label=\"Remove row\">Remove</button></div>")
    };
    let existing: String = rows.iter().enumerate().map(|(i, r)| row_html(&i.to_string(), r)).collect();
    let template = row_html("__i__", &Map::new());
    format!(
        "<div class=\"rpf-field rpf-repeater\"><span class=\"rpf-label\">{}</span>{}<input type=\"hidden\" name=\"rpfield[{}][present]\" value=\"1\"><div class=\"rpf-rows\">{existing}</div><template>{template}</template><button type=\"button\" class=\"button\" onclick=\"var w=this.parentNode,t=w.querySelector('template'),n=Date.now();w.querySelector('.rpf-rows').insertAdjacentHTML('beforeend',t.innerHTML.split('__i__').join(n))\">Add row</button></div>",
        esc_html(&f.label),
        if f.description.is_empty() { String::new() } else { format!("<p class=\"description\">{}</p>", esc_html(&f.description)) },
        esc_attr(&f.key)
    )
}

/// The boxes for the editor: (normal, side) HTML. Drawn boxes ask their plugin for the HTML.
pub fn render_boxes(app: &App, post_type: &str, post_id: i64) -> (String, String) {
    let (mut normal, mut side) = (String::new(), String::new());
    for b in boxes_for(app, post_type) {
        if !b.capability.is_empty() && !app.current_user_can(&b.capability) {
            continue;
        }
        let mut inner = String::new();
        for f in &b.fields {
            let stored = if post_id > 0 { app.db.get_meta(crate::db::MetaType::Post, post_id, &f.key) } else { None };
            inner.push_str(&field_row(app, f, &stored.unwrap_or_else(|| default_str(f))));
        }
        if b.render {
            let post = if post_id > 0 { app.get_post(post_id).map(|p| crate::rest::content::post_json(app, &p, true, false)).unwrap_or(Value::Null) } else { json!({"id": 0, "type": post_type}) };
            match app.plugins.call(app, &b.source, "meta_box", &b.id, &[post]) {
                // Plugin HTML, filtered like any untrusted author's (forms and inputs allowed).
                Ok(r) => inner.push_str(&crate::util::kses_form(&r.output.or_else(|| r.result.and_then(|v| v.as_str().map(String::from))).unwrap_or_default())),
                Err(e) => inner.push_str(&format!("<p class=\"description\" style=\"color:var(--rp-error)\">This box couldn't be shown: {}</p>", esc_html(&e))),
            }
        }
        let html = format!("<div class=\"postbox rpf-box\" id=\"rpbox-{}\"><h2 class=\"hndle\">{}</h2><div class=\"inside\">{inner}</div></div>", esc_attr(&b.id), esc_html(&b.title));
        if b.context == "side" {
            side.push_str(&html);
        } else {
            normal.push_str(&html);
        }
    }
    (normal, side)
}

// ------------------------------------------------------------------ saving

/// A submitted value checked against the field's type; Err explains what's wrong.
fn clean(app: &App, f: &Field, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return if f.required && f.kind != "checkbox" { Err(format!("{} is required", f.label)) } else { Ok(String::new()) };
    }
    let label = &f.label;
    Ok(match f.kind.as_str() {
        "textarea" => crate::util::strip_tags(raw),
        "html" => crate::util::kses(raw),
        "number" => {
            let n: f64 = raw.parse().map_err(|_| format!("{label} must be a number"))?;
            if f.min.is_some_and(|m| n < m) || f.max.is_some_and(|m| n > m) {
                return Err(format!("{label} must be between {} and {}", f.min.map(|x| x.to_string()).unwrap_or("…".into()), f.max.map(|x| x.to_string()).unwrap_or("…".into())));
            }
            raw.to_string()
        }
        "url" => {
            let u = crate::util::esc_url_raw(raw);
            if u.is_empty() {
                return Err(format!("{label} must be a web address"));
            }
            u
        }
        "email" => {
            if !crate::util::is_email(raw) {
                return Err(format!("{label} must be an email address"));
            }
            raw.to_string()
        }
        "date" => chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").map(|_| raw.to_string()).map_err(|_| format!("{label} must be a date"))?,
        "time" => {
            chrono::NaiveTime::parse_from_str(raw, "%H:%M").or_else(|_| chrono::NaiveTime::parse_from_str(raw, "%H:%M:%S")).map(|_| raw.to_string()).map_err(|_| format!("{label} must be a time"))?
        }
        "datetime" => chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M").map(|_| raw.to_string()).map_err(|_| format!("{label} must be a date and time"))?,
        "color" => {
            if !(raw.len() == 7 && raw.starts_with('#') && raw[1..].chars().all(|c| c.is_ascii_hexdigit())) {
                return Err(format!("{label} must be a colour like #1a2b3c"));
            }
            raw.to_ascii_lowercase()
        }
        "checkbox" => {
            if raw == "1" {
                "1".into()
            } else {
                String::new()
            }
        }
        "select" | "radio" => {
            if !options(f).iter().any(|(v, _)| v == raw) {
                return Err(format!("{label}: “{raw}” isn't one of the choices"));
            }
            raw.to_string()
        }
        "image" | "file" => {
            let id: i64 = raw.parse().map_err(|_| format!("{label} must be a media item"))?;
            app.get_post(id)
                .filter(|p| p.post_type == "attachment" && (f.kind == "file" || p.mime_type.starts_with("image/")))
                .ok_or(format!("{label}: no such {}", if f.kind == "image" { "image" } else { "file" }))?;
            id.to_string()
        }
        "post" => {
            let id: i64 = raw.parse().map_err(|_| format!("{label} must be an item"))?;
            let pt = if f.post_type.is_empty() { "post" } else { f.post_type.as_str() };
            app.get_post(id).filter(|p| p.post_type == pt).ok_or(format!("{label}: no such {pt}"))?;
            id.to_string()
        }
        "user" => {
            let id: i64 = raw.parse().map_err(|_| format!("{label} must be a user"))?;
            app.get_user(id).ok_or(format!("{label}: no such user"))?;
            id.to_string()
        }
        _ => crate::util::strip_tags(raw).replace(['\n', '\r'], " "),
    })
}

/// The submitted values of a form field `rpfield[key][i][sub]` for a repeater, cleaned.
fn clean_repeater(app: &App, f: &Field, form: &crate::http::Params) -> Result<String, String> {
    let prefix = format!("rpfield[{}][", f.key);
    let mut rows: std::collections::BTreeMap<String, Map<String, Value>> = Default::default();
    let mut order: Vec<String> = Vec::new();
    for (k, v) in &form.0 {
        let Some(rest) = k.strip_prefix(&prefix) else { continue };
        let Some((i, sub)) = rest.split_once("][") else { continue };
        let sub = sub.trim_end_matches(']');
        let Some(sf) = f.fields.iter().find(|x| x.key == sub) else { continue };
        if !order.contains(&i.to_string()) {
            order.push(i.to_string());
        }
        let row = rows.entry(i.to_string()).or_default();
        // A checkbox sends a hidden "" then "1": keep the last.
        let val = clean(app, sf, v).map_err(|e| format!("{} (row {}): {e}", f.label, order.len()))?;
        row.insert(
            sub.to_string(),
            match sf.kind.as_str() {
                "number" => val.parse::<f64>().ok().and_then(|n| serde_json::Number::from_f64(n).map(Value::Number)).unwrap_or(Value::Null),
                "checkbox" => json!(val == "1"),
                "image" | "file" | "post" | "user" => val.parse::<i64>().map(Value::from).unwrap_or(Value::Null),
                _ => json!(val),
            },
        );
    }
    let list: Vec<Value> = order.iter().filter_map(|i| rows.remove(i)).filter(|r| r.values().any(|v| !v.is_null() && v != "" && v != &json!(false))).map(Value::Object).take(500).collect();
    Ok(if list.is_empty() { String::new() } else { Value::Array(list).to_string() })
}

/// Read the declared boxes' fields from the editor form. Errors list every field that's wrong.
pub fn collect(app: &App, post_type: &str, form: &crate::http::Params) -> Result<Vec<(String, String)>, Vec<String>> {
    let boxes: Vec<MetaBox> = boxes_for(app, post_type).into_iter().filter(|b| b.capability.is_empty() || app.current_user_can(&b.capability)).collect();
    collect_boxes(app, &boxes, form)
}

fn collect_boxes(app: &App, boxes: &[MetaBox], form: &crate::http::Params) -> Result<Vec<(String, String)>, Vec<String>> {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for b in boxes {
        for f in &b.fields {
            if f.kind == "repeater" {
                if form.has(&format!("rpfield[{}][present]", f.key)) {
                    match clean_repeater(app, f, form) {
                        Ok(v) => out.push((f.key.clone(), v)),
                        Err(e) => errors.push(e),
                    }
                }
                continue;
            }
            let name = format!("rpfield[{}]", f.key);
            if !form.has(&name) {
                continue;
            }
            // Checkboxes send a hidden "" before the box's "1": the last value wins.
            let raw = form.all(&name).last().cloned().unwrap_or_default();
            match clean(app, f, &raw) {
                Ok(v) => out.push((f.key.clone(), v)),
                Err(e) => errors.push(e),
            }
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// The editor's form as plain fields for plugins' save_post (core fields and the nonce left out).
pub fn submitted_for_plugins(form: &crate::http::Params) -> Value {
    let core =
        ["_wpnonce", "_wp_http_referer", "action", "post", "post_type", "post_status", "post_title", "content", "excerpt", "post_name", "post_password", "visibility", "post_date", "post_author"];
    let mut m = Map::new();
    for (k, v) in &form.0 {
        if core.contains(&k.as_str()) || k.starts_with("rpfield[") || k == "meta_key[]" || k == "meta_value[]" {
            continue;
        }
        match m.get_mut(k) {
            Some(Value::Array(a)) => a.push(json!(v)),
            Some(prev) => *prev = json!([prev.clone(), v]),
            None => {
                m.insert(k.clone(), json!(v));
            }
        }
    }
    Value::Object(m)
}

thread_local! {
    /// The editor form being saved (for plugins' save_post), during that request only.
    static SUBMITTED: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
}

pub fn set_submitted(v: Option<Value>) {
    SUBMITTED.with(|s| *s.borrow_mut() = v);
}

/// The editor form being saved, taken off the thread (put it back with set_submitted).
pub fn take_submitted() -> Option<Value> {
    SUBMITTED.with(|s| s.borrow_mut().take())
}

/// What plugins see as `context().request.post` / `$_POST` while the editor saves.
pub fn submitted() -> Value {
    SUBMITTED.with(|s| s.borrow().clone()).unwrap_or(Value::Null)
}
