//! Custom fields WordPress left: which meta keys are in use (`meta_keys`), and the field groups,
//! post types and taxonomies the field plugins defined (`read_field_definitions`), normalised and
//! mapped to RustPress's declared field boxes, post types and taxonomies. Read-only.

use super::known::meta_owner;
use super::{cut, redact_named, SECRETS_NOTE};
use crate::app::App;
use crate::db::params;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Rows of postmeta read for the key counts; beyond this, the newest rows are a sample.
const META_SAMPLE_ROWS: i64 = 300_000;
const KEYS_PER_TYPE: usize = 60;
const SAMPLES: usize = 150;
const OUT_CAP: usize = 40_000;

fn sample_value(app: &App, table: &str, key: &str) -> Value {
    let v = app.db.row(&format!("SELECT meta_value FROM {{{table}}} WHERE meta_key = ? AND meta_value <> '' LIMIT 1"), &params![key]).map(|r| r.str(0)).unwrap_or_default();
    match redact_named(key, &v) {
        Value::String(s) => json!(cut(&s, 80)),
        other => {
            let s = other.to_string();
            if s.len() > 120 {
                json!(format!("{}…", cut(&s, 120)))
            } else {
                other
            }
        }
    }
}

/// The lowest meta_id read (0: all rows) and whether that is a sample.
fn window(app: &App, table: &str) -> (i64, i64, bool) {
    let total = app.db.query_i64(&format!("SELECT COUNT(*) FROM {{{table}}}"), &[]);
    if total <= META_SAMPLE_ROWS {
        return (0, total, false);
    }
    let max = app.db.query_i64(&format!("SELECT MAX(meta_id) FROM {{{table}}}"), &[]);
    (max - META_SAMPLE_ROWS, total, true)
}

/// `wp_inventory` section `meta_keys`: per content type, the custom-field keys in use with
/// counts, a short sample and the plugin they probably belong to; `_` keys grouped by owner.
pub fn meta_keys(app: &App, page: usize) -> Value {
    let (from, total, sampled) = window(app, "postmeta");
    let rows = app.db.rows(
        "SELECT p.post_type, m.meta_key, COUNT(*) FROM {postmeta} m JOIN {posts} p ON p.ID = m.post_id WHERE m.meta_id > ? GROUP BY p.post_type, m.meta_key ORDER BY 3 DESC LIMIT 3000",
        &params![from],
    );
    let mut by_type: BTreeMap<String, Vec<(String, i64)>> = BTreeMap::new();
    for r in rows {
        let t = r.str(0);
        if matches!(t.as_str(), "revision" | "nav_menu_item" | "customize_changeset" | "oembed_cache") {
            continue;
        }
        by_type.entry(t).or_default().push((r.str(1), r.i64(2)));
    }
    let mut samples = 0;
    let mut types = Vec::new();
    let per = 8;
    let names: Vec<String> = by_type.keys().cloned().collect();
    let page = page.max(1);
    for t in names.iter().skip((page - 1) * per).take(per) {
        let keys = &by_type[t];
        let visible: BTreeSet<&str> = keys.iter().filter(|(k, _)| !k.starts_with('_')).map(|(k, _)| k.as_str()).collect();
        let mut fields = Vec::new();
        let mut internal: BTreeMap<String, (usize, i64, Vec<String>)> = BTreeMap::new();
        for (k, n) in keys {
            if let Some(name) = k.strip_prefix('_') {
                // ACF keeps `_name` → field key beside each value `name`.
                let owner = if visible.contains(name) { "field reference (ACF)".to_string() } else { meta_owner(k).unwrap_or("other").to_string() };
                let e = internal.entry(owner).or_default();
                e.0 += 1;
                e.1 += n;
                if e.2.len() < 12 {
                    e.2.push(k.clone());
                }
                continue;
            }
            if fields.len() >= KEYS_PER_TYPE {
                continue;
            }
            let sample = if samples < SAMPLES {
                samples += 1;
                sample_value(app, "postmeta", k)
            } else {
                Value::Null
            };
            fields.push(json!({"key": k, "count": n, "owner": meta_owner(k), "sample": sample}));
        }
        let internal: Vec<Value> = internal.into_iter().map(|(o, (keys, rows, names))| json!({"owner": o, "keys": keys, "rows": rows, "names": names})).collect();
        types.push(json!({"post_type": t, "fields": fields, "internal": internal, "more_fields": visible.len().saturating_sub(KEYS_PER_TYPE)}));
    }
    let (ufrom, utotal, usampled) = window(app, "usermeta");
    let users: Vec<Value> = app
        .db
        .rows("SELECT meta_key, COUNT(*) FROM {usermeta} WHERE umeta_id > ? GROUP BY meta_key ORDER BY 2 DESC LIMIT 200", &params![ufrom])
        .into_iter()
        .filter(|r| meta_owner(&r.str(0)) != Some("WordPress") && !r.str(0).starts_with(&app.db.prefix))
        .take(40)
        .map(|r| json!({"key": r.str(0), "count": r.i64(1), "owner": meta_owner(&r.str(0)), "sample": sample_value(app, "usermeta", &r.str(0))}))
        .collect();
    let terms: Vec<Value> = app
        .db
        .rows("SELECT tt.taxonomy, m.meta_key, COUNT(*) FROM {termmeta} m JOIN {term_taxonomy} tt ON tt.term_id = m.term_id GROUP BY tt.taxonomy, m.meta_key ORDER BY 3 DESC LIMIT 40", &[])
        .into_iter()
        .map(|r| json!({"taxonomy": r.str(0), "key": r.str(1), "count": r.i64(2), "owner": meta_owner(&r.str(1)), "sample": sample_value(app, "termmeta", &r.str(1))}))
        .collect();
    json!({
        "post_meta": {"rows": total, "sampled": sampled.then(|| format!("counts from the newest {META_SAMPLE_ROWS} of {total} rows")), "types": types, "page": page, "more_pages": names.len() > page * per, "content_types": names.len()},
        "user_meta": {"rows": utotal, "sampled": usampled, "keys": users},
        "term_meta": terms,
    })
}

// ------------------------------------------------------------------ field definitions

/// A RustPress field type for a WordPress one (None: no direct equivalent, with a note).
pub fn map_type(kind: &str) -> (Option<&'static str>, &'static str) {
    match kind {
        "text" | "password" | "google_map" | "map" | "oembed" | "slug" | "phone" | "tel" | "textfield" => (Some("text"), if kind == "password" { "stored as text: never a real password" } else { "" }),
        "textarea" | "textarea_small" | "textarea_code" | "paragraph" => (Some("textarea"), ""),
        "wysiwyg" | "editor" | "html" | "rich_text" | "wysiwyg_editor" => (Some("html"), ""),
        "number" | "range" | "numeric" | "slider" | "currency" => (Some("number"), ""),
        "email" => (Some("email"), ""),
        "url" | "link" | "website" | "page_link" => (Some("url"), if kind == "link" { "ACF link arrays hold url, title and target: keep the url" } else { "" }),
        "image" | "single_image" | "image_advanced" | "file_upload_image" | "media_image" | "background-image" => (Some("image"), ""),
        "file" | "file_upload" | "file_advanced" | "media" | "video" | "audio" => (Some("file"), ""),
        "gallery" | "image_upload" | "images" => (Some("repeater"), "a gallery: a repeater of images"),
        "select" | "select_advanced" | "dropdown" | "pick" | "button_group" | "image_select" => (Some("select"), ""),
        "radio" | "radio_inline" => (Some("radio"), ""),
        "checkbox" | "checkbox_list" | "checkboxes" | "multicheck" => (Some("select"), "several choices: stored as a list; a select keeps one"),
        "true_false" | "switch" | "toggle" | "boolean" | "checkbox_single" | "on_off" => (Some("checkbox"), ""),
        "date_picker" | "date" | "text_date" | "date_time_picker" if kind.contains("time") => (Some("datetime"), ""),
        "date_picker" | "date" | "text_date" => (Some("date"), ""),
        "datetime" | "text_datetime_timestamp" => (Some("datetime"), ""),
        "time_picker" | "time" | "text_time" => (Some("time"), ""),
        "color_picker" | "color" | "colorpicker" | "rgba" => (Some("color"), ""),
        "post_object" | "relationship" | "post" | "posts" | "relation" => (Some("post"), "a relation to other posts"),
        "user" => (Some("user"), ""),
        "repeater" | "group" | "fieldset_text" | "repeatable" | "cloneable" => {
            (Some("repeater"), if kind == "group" { "ACF stores group fields as name_sub meta: one box field per sub-field, or a repeater" } else { "" })
        }
        "flexible_content" => (None, "no flexible content in boxes: a repeater with a layout select, or blocks"),
        "taxonomy" | "taxonomy_select" | "taxonomy_advanced" => (None, "terms are set with the post's taxonomy box"),
        "message" | "tab" | "accordion" | "heading" | "divider" | "html_message" | "custom_html" | "title" => (None, "layout only: nothing stored"),
        _ => (None, "no direct equivalent: decide with the owner"),
    }
}

fn choices(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Array(m.iter().take(100).map(|(k, l)| json!({"value": k, "label": l.as_str().map(String::from).unwrap_or_else(|| l.to_string())})).collect()),
        Value::Array(a) => {
            Value::Array(
                a.iter()
                    .take(100)
                    .map(|x| {
                        if x.is_object() {
                            json!({"value": x.get("value").or(x.get("key")).cloned().unwrap_or(Value::Null), "label": x.get("label").cloned().unwrap_or(Value::Null)})
                        } else {
                            x.clone()
                        }
                    })
                    .collect(),
            )
        }
        Value::String(s) if s.contains('\n') || s.contains(':') => Value::Array(
            s.lines()
                .take(100)
                .map(|l| match l.split_once(':') {
                    Some((a, b)) => json!({"value": a.trim(), "label": b.trim()}),
                    None => json!({"value": l.trim(), "label": l.trim()}),
                })
                .collect(),
        ),
        _ => Value::Null,
    }
}

/// One normalised field: name, key, label, type, choices, sub-fields, and the RustPress mapping.
fn field(name: &str, key: &str, label: &str, kind: &str, choice_src: &Value, subs: Vec<Value>, related: &str) -> Value {
    let (rp, note) = map_type(kind);
    let mut f = json!({"name": name, "key": key, "label": cut(label, 120), "type": kind, "rustpress_type": rp, "note": note});
    let c = choices(choice_src);
    if !c.is_null() && c.as_array().is_some_and(|a| !a.is_empty()) {
        f["choices"] = c;
    }
    if !subs.is_empty() {
        f["sub_fields"] = Value::Array(subs);
    }
    if !related.is_empty() {
        f["related"] = json!(related);
    }
    f
}

/// A declared RustPress field (for a box) from a normalised field.
fn rp_field(f: &Value) -> Option<Value> {
    let kind = f["rustpress_type"].as_str()?;
    let mut out = json!({"key": f["name"], "label": f["label"], "type": kind});
    if let Some(c) = f["choices"].as_array() {
        out["options"] = Value::Array(c.iter().map(|x| if x.is_object() { json!({"value": x["value"], "label": x["label"]}) } else { x.clone() }).collect());
    }
    if kind == "post" {
        if let Some(r) = f["related"].as_str() {
            out["post_type"] = json!(r);
        }
    }
    if kind == "repeater" {
        let subs: Vec<Value> = f["sub_fields"].as_array().into_iter().flatten().filter_map(rp_field).filter(|s| s["type"] != "repeater").collect();
        out["fields"] = Value::Array(if subs.is_empty() && f["type"] == "gallery" { vec![json!({"key": "image", "label": "Image", "type": "image"})] } else { subs });
    }
    Some(out)
}

/// A RustPress declared box for a group (post types from its location rules).
fn rp_box(id: &str, title: &str, post_types: &[String], object: &str, taxonomies: &[String], fields: &[Value]) -> Value {
    let declared: Vec<Value> = fields.iter().filter_map(rp_field).collect();
    let mut b = json!({"id": crate::ai::workspace::slug(id), "title": title, "post_types": if post_types.is_empty() { vec!["post".to_string()] } else { post_types.to_vec() }, "fields": declared});
    if object != "post" {
        b["object"] = json!(object);
        b.as_object_mut().map(|m| m.remove("post_types"));
        if object == "term" {
            b["taxonomies"] = json!(taxonomies);
        }
    }
    b
}

/// Where an ACF group shows, from its location rules: (post types, object, taxonomies, options page).
fn acf_location(loc: &Value) -> (Vec<String>, String, Vec<String>, Vec<String>) {
    let (mut pts, mut object, mut tax, mut pages) = (Vec::new(), "post".to_string(), Vec::new(), Vec::new());
    for and in loc.as_array().into_iter().flatten() {
        for rule in and.as_array().into_iter().flatten() {
            let (param, op, val) = (rule["param"].as_str().unwrap_or(""), rule["operator"].as_str().unwrap_or("=="), rule["value"].as_str().unwrap_or(""));
            if op != "==" {
                continue;
            }
            match param {
                "post_type" => pts.push(val.to_string()),
                "page_template" | "page" | "page_type" | "page_parent" => pts.push("page".into()),
                "post_category" | "post_format" | "post_status" | "post_taxonomy" | "post" | "post_template" => pts.push("post".into()),
                "taxonomy" => {
                    object = "term".into();
                    tax.push(val.to_string());
                }
                "user_form" | "user_role" | "current_user_role" => object = "user".into(),
                "options_page" => {
                    object = "settings".into();
                    pages.push(val.to_string());
                }
                _ => {}
            }
        }
    }
    pts.sort();
    pts.dedup();
    (pts, object, tax, pages)
}

fn acf_field_json(f: &Value) -> Value {
    let subs: Vec<Value> = f["sub_fields"]
        .as_array()
        .into_iter()
        .flatten()
        .map(acf_field_json)
        .chain(
            f["layouts"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(f["layouts"].as_object().into_iter().flat_map(|m| m.values()))
                .map(|l| json!({"name": l["name"], "label": l["label"], "type": "layout", "sub_fields": l["sub_fields"].as_array().into_iter().flatten().map(acf_field_json).collect::<Vec<_>>()})),
        )
        .collect();
    let related = f["post_type"].as_array().and_then(|a| a.first()).and_then(|x| x.as_str()).unwrap_or("");
    field(f["name"].as_str().unwrap_or(""), f["key"].as_str().unwrap_or(""), f["label"].as_str().unwrap_or(""), f["type"].as_str().unwrap_or(""), &f["choices"], subs, related)
}

fn group_out(source: &str, name: &str, key: &str, loc_rules: Value, fields: Vec<Value>, pts: Vec<String>, object: &str, tax: Vec<String>, pages: Vec<String>) -> Value {
    let rp = rp_box(&format!("{source}-{key}"), name, &pts, object, &tax, &fields);
    let mut g = json!({"source": source, "name": name, "key": key, "location": loc_rules, "post_types": pts, "object": object, "fields": fields, "rustpress_box": rp});
    if !pages.is_empty() {
        g["options_pages"] = json!(pages);
        g["rustpress_note"] = json!("options-page fields: a settings page (admin_pages settings) reading the options_* values in place");
    }
    g
}

fn acf(app: &App, out: &mut Defs) {
    // Field groups and fields kept as posts (post_content: the PHP-serialized settings).
    let groups = app
        .db
        .rows("SELECT ID, post_title, post_name, post_content FROM {posts} WHERE post_type = 'acf-field-group' AND post_status IN ('publish', 'acf-disabled') ORDER BY menu_order, ID LIMIT 300", &[]);
    if !groups.is_empty() {
        let all = app.db.rows("SELECT ID, post_parent, post_title, post_excerpt, post_name, post_content FROM {posts} WHERE post_type = 'acf-field' AND post_status IN ('publish', 'acf-disabled') ORDER BY menu_order, ID LIMIT 5000", &[]);
        let mut kids: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for (i, r) in all.iter().enumerate() {
            kids.entry(r.i64(1)).or_default().push(i);
        }
        fn build(all: &[crate::db::Row], kids: &BTreeMap<i64, Vec<usize>>, parent: i64, depth: usize) -> Vec<Value> {
            kids.get(&parent)
                .into_iter()
                .flatten()
                .map(|&i| {
                    let r = &all[i];
                    let s = crate::util::maybe_unserialize(&r.str(5));
                    let subs = if depth < 6 { build(all, kids, r.i64(0), depth + 1) } else { Vec::new() };
                    let related = s["post_type"].as_array().and_then(|a| a.first()).and_then(|x| x.as_str()).unwrap_or("").to_string();
                    field(&r.str(3), &r.str(4), &r.str(2), s["type"].as_str().unwrap_or(""), &s["choices"], subs, &related)
                })
                .collect()
        }
        for g in groups {
            let s = crate::util::maybe_unserialize(&g.str(3));
            let (pts, object, tax, pages) = acf_location(&s["location"]);
            let fields = build(&all, &kids, g.i64(0), 0);
            out.groups.push(group_out("acf", &g.str(1), &g.str(2), s["location"].clone(), fields, pts, &object, tax, pages));
        }
    }
    // Local JSON in the theme (acf-json/), which ACF loads instead of or beside the posts.
    for dir in super::active_theme_dirs(app) {
        // (Definitions, not settings: read here although agents can't open .json files.)
        let json_dir = dir.join("acf-json");
        if !std::fs::symlink_metadata(&json_dir).map(|m| m.is_dir()).unwrap_or(false) {
            continue;
        }
        let mut files: Vec<String> = std::fs::read_dir(&json_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false) && e.metadata().map(|m| m.len() <= 400_000).unwrap_or(false))
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".json") && !n.starts_with('.'))
            .collect();
        files.sort();
        for f in files.into_iter().take(100) {
            let Ok(data) = crate::archive::read_listed(&dir, &format!("acf-json/{f}")) else { continue };
            let Ok(v) = serde_json::from_slice::<Value>(&data) else { continue };
            let key = v["key"].as_str().unwrap_or("");
            if key.starts_with("group_") && !out.groups.iter().any(|g| g["key"] == key) {
                let (pts, object, tax, pages) = acf_location(&v["location"]);
                let fields: Vec<Value> = v["fields"].as_array().into_iter().flatten().map(acf_field_json).collect();
                out.groups.push(group_out("acf (local JSON)", v["title"].as_str().unwrap_or(""), key, v["location"].clone(), fields, pts, &object, tax, pages));
            } else if key.starts_with("post_type_") {
                out.post_types.push(pt_out("acf", v["post_type"].as_str().unwrap_or(""), v["title"].as_str().unwrap_or(""), &v));
            } else if key.starts_with("taxonomy_") {
                out.taxonomies.push(tax_out("acf", v["taxonomy"].as_str().unwrap_or(""), v["title"].as_str().unwrap_or(""), &v["object_type"], &v));
            }
        }
    }
    for r in
        app.db.rows("SELECT post_type, post_content, post_title FROM {posts} WHERE post_type IN ('acf-post-type', 'acf-taxonomy', 'acf-ui-options-page') AND post_status = 'publish' LIMIT 200", &[])
    {
        let s = crate::util::maybe_unserialize(&r.str(1));
        match r.str(0).as_str() {
            "acf-post-type" => out.post_types.push(pt_out("acf", s["post_type"].as_str().unwrap_or(""), &r.str(2), &s)),
            "acf-taxonomy" => out.taxonomies.push(tax_out("acf", s["taxonomy"].as_str().unwrap_or(""), &r.str(2), &s["object_type"], &s)),
            _ => {
                out.options_pages.push(json!({"source": "acf", "title": r.str(2), "slug": s["menu_slug"], "rustpress": "a settings page (admin_pages settings) reading the options_* values in place"}))
            }
        }
    }
}

fn pt_out(source: &str, name: &str, label: &str, args: &Value) -> Value {
    let flag = |k: &str| args[k].as_bool().or_else(|| args[k].as_str().map(|s| s == "true" || s == "1")).or_else(|| args[k].as_i64().map(|n| n == 1));
    let public = flag("public").unwrap_or(true);
    let hier = flag("hierarchical").unwrap_or(false);
    let supports: Vec<Value> = args["supports"].as_array().cloned().or_else(|| args["supports"].as_object().map(|m| m.keys().map(|k| json!(k)).collect())).unwrap_or_default();
    json!({"source": source, "name": name, "label": label, "public": public, "hierarchical": hier, "supports": supports, "has_archive": args["has_archive"], "rewrite_slug": args["rewrite"]["slug"].as_str().or(args["rewrite_slug"].as_str()).or(args["slug"].as_str()),
        "rustpress": {"register_post_type": {"name": name, "label": label, "public": public, "hierarchical": hier, "supports": supports}}})
}

fn tax_out(source: &str, name: &str, label: &str, objects: &Value, args: &Value) -> Value {
    let objs: Vec<Value> = objects
        .as_array()
        .cloned()
        .or_else(|| {
            objects
                .as_object()
                .map(|m| m.iter().filter(|(_, v)| **v != json!(false) && **v != json!("0")).map(|(k, v)| v.as_str().filter(|s| *s != "1").map(|s| json!(s)).unwrap_or(json!(k))).collect())
        })
        .unwrap_or_default();
    let hier = args["hierarchical"].as_bool().or_else(|| args["hierarchical"].as_str().map(|s| s == "true" || s == "1")).unwrap_or(false);
    json!({"source": source, "name": name, "label": label, "object_types": objs, "hierarchical": hier, "rustpress": {"register_taxonomy": {"name": name, "label": label, "object_types": objs, "hierarchical": hier}}})
}

fn table_exists(app: &App, short: &str) -> bool {
    super::table_exists(app, short)
}

fn jet_fields(v: &Value) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(300)
        .map(|f| {
            let subs = jet_fields(&f["repeater-fields"]);
            let opts = if f["options"].is_array() { Value::Array(f["options"].as_array().unwrap().iter().map(|o| json!({"value": o["key"], "label": o["value"]})).collect()) } else { Value::Null };
            field(
                f["name"].as_str().unwrap_or(""),
                f["id"].as_str().map(String::from).unwrap_or_else(|| f["id"].to_string()).as_str(),
                f["title"].as_str().unwrap_or(""),
                f["type"].as_str().unwrap_or(""),
                &opts,
                subs,
                f["search_post_type"].as_array().and_then(|a| a.first()).and_then(|x| x.as_str()).unwrap_or(""),
            )
        })
        .collect()
}

fn jetengine(app: &App, out: &mut Defs) {
    for (table, kind) in [("jet_post_types", "pt"), ("jet_taxonomies", "tax")] {
        if !table_exists(app, table) {
            continue;
        }
        for r in app.db.rows(&format!("SELECT slug, status, labels, args, meta_fields FROM {} LIMIT 300", app.db.ident(&format!("{}{table}", app.db.prefix))), &[]) {
            let labels = crate::util::maybe_unserialize(&r.str(2));
            let args = crate::util::maybe_unserialize(&r.str(3));
            let label = labels["name"].as_str().unwrap_or(&r.str(0)).to_string();
            let fields = jet_fields(&crate::util::maybe_unserialize(&r.str(4)));
            match (kind, r.str(1).as_str()) {
                ("pt", "relation") => out.relations.push(json!({"source": "jetengine", "name": label, "args": super::compact(&args, 3000), "rustpress": "a post field (type post) on one side, or a small relation table plugin for many-to-many"})),
                ("pt", "query") => out.queries.push(json!({"source": "jetengine", "name": label, "args": super::compact(&args, 3000), "rustpress": "a theme template query (MiniJinja posts())"})),
                ("pt", _) => {
                    let mut p = pt_out("jetengine", &r.str(0), &label, &args);
                    if !fields.is_empty() {
                        p["rustpress_box"] = rp_box(&format!("jet-{}", r.str(0)), &label, &[r.str(0)], "post", &[], &fields);
                        p["fields"] = Value::Array(fields);
                    }
                    out.post_types.push(p);
                }
                _ => {
                    let mut t = tax_out("jetengine", &r.str(0), &label, &args["object_type"], &args);
                    if !fields.is_empty() {
                        t["rustpress_box"] = rp_box(&format!("jet-{}", r.str(0)), &label, &[], "term", &[r.str(0)], &fields);
                        t["fields"] = Value::Array(fields);
                    }
                    out.taxonomies.push(t);
                }
            }
        }
    }
    let boxes = crate::util::maybe_unserialize(&app.opt("jet_engine_meta_boxes"));
    for b in boxes.as_array().cloned().or_else(|| boxes.as_object().map(|m| m.values().cloned().collect())).unwrap_or_default().iter().take(200) {
        let a = &b["args"];
        let pts: Vec<String> = a["allowed_post_type"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
        let object = match a["object_type"].as_str().unwrap_or("post") {
            "taxonomy" => "term",
            "user" => "user",
            _ => "post",
        };
        let tax: Vec<String> = a["allowed_tax"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
        let fields = jet_fields(&b["meta_fields"]);
        let name = a["name"].as_str().unwrap_or("Meta box").to_string();
        out.groups.push(group_out("jetengine", &name, &b["id"].to_string(), json!({"object_type": a["object_type"], "post_types": pts}), fields, pts.clone(), object, tax, Vec::new()));
    }
    for (opt, list) in [("jet_engine_relations", 0), ("jet_engine_queries", 1)] {
        let v = crate::util::maybe_unserialize(&app.opt(opt));
        for x in v.as_array().cloned().or_else(|| v.as_object().map(|m| m.values().cloned().collect())).unwrap_or_default().iter().take(100) {
            let item = json!({"source": "jetengine", "name": x["name"].as_str().or(x["labels"]["name"].as_str()).unwrap_or(""), "args": super::compact(x, 3000)});
            if list == 0 {
                out.relations.push(item)
            } else {
                out.queries.push(item)
            }
        }
    }
    let listings = app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type = 'jet-engine' AND post_status = 'publish'", &[]);
    if listings > 0 {
        out.notes.push(format!("JetEngine: {listings} listing template(s) (jet-engine posts, Elementor data: read_builder_data) become theme templates."));
    }
}

fn mb_fields(v: &Value) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(300)
        .map(|f| {
            let id = f["id"].as_str().unwrap_or("");
            field(
                id,
                id,
                f["name"].as_str().unwrap_or(""),
                f["type"].as_str().unwrap_or(""),
                &f["options"],
                mb_fields(&f["fields"]),
                f["post_type"].as_str().or(f["post_type"].as_array().and_then(|a| a.first()).and_then(|x| x.as_str())).unwrap_or(""),
            )
        })
        .collect()
}

fn metabox(app: &App, out: &mut Defs) {
    for r in app.db.rows("SELECT ID, post_title, post_type, post_content FROM {posts} WHERE post_type IN ('meta-box', 'mb-post-type', 'mb-taxonomy', 'mb-relationship', 'mb-settings-page') AND post_status = 'publish' LIMIT 300", &[]) {
        let id = r.i64(0);
        let meta = |k: &str| crate::util::maybe_unserialize(&app.post_meta(id, k));
        let content: Value = serde_json::from_str(&r.str(3)).unwrap_or(Value::Null);
        match r.str(2).as_str() {
            "meta-box" => {
                let b = meta("meta_box");
                let pts: Vec<String> = b["post_types"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                let tax: Vec<String> = b["taxonomies"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                let object = if !tax.is_empty() { "term" } else if b["type"] == "user" { "user" } else { "post" };
                out.groups.push(group_out("meta-box", b["title"].as_str().unwrap_or(&r.str(1)), b["id"].as_str().unwrap_or(""), json!({"post_types": pts, "taxonomies": tax}), mb_fields(&b["fields"]), pts.clone(), object, tax, Vec::new()));
            }
            "mb-post-type" => {
                let a = if content.is_object() { content } else { meta("settings") };
                out.post_types.push(pt_out("meta-box", a["slug"].as_str().unwrap_or(""), a["name"].as_str().or(a["label"].as_str()).unwrap_or(&r.str(1)), &a));
            }
            "mb-taxonomy" => {
                let a = if content.is_object() { content } else { meta("settings") };
                out.taxonomies.push(tax_out("meta-box", a["slug"].as_str().unwrap_or(""), a["name"].as_str().or(a["label"].as_str()).unwrap_or(&r.str(1)), &a["types"], &a));
            }
            "mb-relationship" => out.relations.push(json!({"source": "meta-box", "name": r.str(1), "args": super::compact(&meta("relationship"), 2000), "rustpress": "a post field (type post), the mb_relationships rows read in place"})),
            _ => out.options_pages.push(json!({"source": "meta-box", "title": r.str(1), "args": super::compact(&meta("settings_page"), 2000)})),
        }
    }
}

fn pods(app: &App, out: &mut Defs) {
    let pods = app.db.rows("SELECT ID, post_name, post_title FROM {posts} WHERE post_type = '_pods_pod' LIMIT 200", &[]);
    for p in pods {
        let id = p.i64(0);
        let kind = app.post_meta(id, "type");
        let fields: Vec<Value> = app
            .db
            .rows("SELECT ID, post_name, post_title FROM {posts} WHERE post_type = '_pods_field' AND post_parent = ? ORDER BY menu_order, ID LIMIT 300", &params![id])
            .into_iter()
            .map(|f| {
                let fid = f.i64(0);
                let t = app.post_meta(fid, "type");
                let pick = app.post_meta(fid, "pick_val");
                let opts = app.post_meta(fid, "pick_custom");
                field(&f.str(1), &f.str(1), &f.str(2), if t == "pick" && !pick.is_empty() { "post_object" } else { &t }, &json!(opts), Vec::new(), &pick)
            })
            .collect();
        let name = p.str(1);
        let label = p.str(2);
        match kind.as_str() {
            "post_type" => {
                let mut pt = pt_out("pods", &name, &label, &json!({"public": app.post_meta(id, "public") != "0", "hierarchical": app.post_meta(id, "hierarchical") == "1"}));
                pt["rustpress_box"] = rp_box(&format!("pods-{name}"), &label, &[name.clone()], "post", &[], &fields);
                pt["fields"] = Value::Array(fields);
                out.post_types.push(pt);
            }
            "taxonomy" => {
                let mut t = tax_out("pods", &name, &label, &json!([]), &json!({}));
                t["rustpress_box"] = rp_box(&format!("pods-{name}"), &label, &[], "term", &[name.clone()], &fields);
                t["fields"] = Value::Array(fields);
                out.taxonomies.push(t);
            }
            "settings" => out.options_pages.push(json!({"source": "pods", "title": label, "name": name, "fields": fields})),
            _ => out.groups.push(group_out(
                "pods",
                &label,
                &name,
                json!({"extends": kind, "object": name}),
                fields,
                if kind == "user" { vec![] } else { vec![name.clone()] },
                if kind == "user" { "user" } else { "post" },
                vec![],
                vec![],
            )),
        }
    }
}

fn toolset(app: &App, out: &mut Defs) {
    let types = crate::util::maybe_unserialize(&app.opt("wpcf-custom-types"));
    for (slug, t) in types.as_object().into_iter().flatten().take(200) {
        out.post_types.push(pt_out("toolset", slug, t["labels"]["name"].as_str().unwrap_or(slug), t));
    }
    let taxes = crate::util::maybe_unserialize(&app.opt("wpcf-custom-taxonomies"));
    for (slug, t) in taxes.as_object().into_iter().flatten().take(200) {
        out.taxonomies.push(tax_out("toolset", slug, t["labels"]["name"].as_str().unwrap_or(slug), &t["supports"], t));
    }
    let defs = crate::util::maybe_unserialize(&app.opt("wpcf-fields"));
    let field_of = |slug: &str| -> Value {
        let f = &defs[slug];
        let opts =
            f["data"]["options"].as_object().map(|m| Value::Array(m.values().filter(|o| o.is_object()).map(|o| json!({"value": o["value"], "label": o["title"]})).collect())).unwrap_or(Value::Null);
        // Toolset stores values as wpcf-<slug> meta.
        field(&format!("wpcf-{slug}"), slug, f["name"].as_str().unwrap_or(slug), f["type"].as_str().unwrap_or(""), &opts, Vec::new(), "")
    };
    for g in app.db.rows("SELECT ID, post_title FROM {posts} WHERE post_type = 'wp-types-group' AND post_status = 'publish' LIMIT 200", &[]) {
        let id = g.i64(0);
        let slugs: Vec<String> = app.post_meta(id, "_wp_types_group_fields").split(',').filter(|s| !s.is_empty()).map(String::from).collect();
        let pts: Vec<String> = app.post_meta(id, "_wp_types_group_post_types").split(',').filter(|s| !s.is_empty() && *s != "all").map(String::from).collect();
        let fields: Vec<Value> = slugs.iter().map(|s| field_of(s)).collect();
        out.groups.push(group_out("toolset", &g.str(1), &id.to_string(), json!({"post_types": pts}), fields, pts.clone(), "post", vec![], vec![]));
    }
    if defs.is_object() && out.groups.iter().all(|g| g["source"] != "toolset") {
        let fields: Vec<Value> = defs.as_object().map(|m| m.keys().take(300).map(|s| field_of(s)).collect()).unwrap_or_default();
        if !fields.is_empty() {
            out.groups.push(group_out("toolset", "Toolset fields", "wpcf-fields", Value::Null, fields, vec![], "post", vec![], vec![]));
        }
    }
}

fn cptui(app: &App, out: &mut Defs) {
    let types = crate::util::maybe_unserialize(&app.opt("cptui_post_types"));
    for (slug, t) in types.as_object().into_iter().flatten().take(200) {
        out.post_types.push(pt_out("cptui", t["name"].as_str().unwrap_or(slug), t["label"].as_str().unwrap_or(slug), t));
    }
    let taxes = crate::util::maybe_unserialize(&app.opt("cptui_taxonomies"));
    for (slug, t) in taxes.as_object().into_iter().flatten().take(200) {
        out.taxonomies.push(tax_out("cptui", t["name"].as_str().unwrap_or(slug), t["label"].as_str().unwrap_or(slug), &t["object_types"], t));
    }
}

/// CMB2 and Carbon Fields declare fields in PHP: where to read them (file and line).
fn code_hints(app: &App, out: &mut Defs) {
    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"new_cmb2_box\s*\(|Container::make\s*\(|carbon_fields_register_fields|->add_field\s*\(\s*array|Field::make\s*\(").unwrap());
    let mut budget: u64 = 4 << 20;
    for (kind, slug, dir) in super::wp_source_dirs(app) {
        let Ok(files) = crate::ai::workspace::walk_visible(&dir, 3000) else { continue };
        for f in files.into_iter().filter(|f| f.ends_with(".php")).take(400) {
            if budget == 0 || out.code_hints.len() >= 40 {
                return;
            }
            let Ok((data, _)) = super::read_confined(&dir, &f, 300_000) else { continue };
            budget = budget.saturating_sub(data.len() as u64);
            let text = String::from_utf8_lossy(&data);
            if let Some(m) = RE.find(&text) {
                let line = text[..m.start()].lines().count().max(1);
                let lib = if m.as_str().contains("cmb2") || m.as_str().contains("add_field") { "CMB2" } else { "Carbon Fields" };
                out.code_hints.push(json!({"library": lib, "kind": kind, "slug": slug, "path": f, "line": line, "read": format!("read_wp_source kind={kind} slug={slug} path={f} from_line={line}")}));
            }
        }
    }
}

#[derive(Default)]
struct Defs {
    groups: Vec<Value>,
    post_types: Vec<Value>,
    taxonomies: Vec<Value>,
    relations: Vec<Value>,
    queries: Vec<Value>,
    options_pages: Vec<Value>,
    code_hints: Vec<Value>,
    notes: Vec<String>,
}

/// `read_field_definitions`: every field plugin's groups, post types, taxonomies, relations and
/// options pages, normalised, with the RustPress box / post type / taxonomy to declare.
pub fn definitions(app: &App, source: &str, page: usize) -> Result<String, String> {
    let mut d = Defs::default();
    let all = source.is_empty();
    let pick = |s: &str| all || source == s;
    if pick("acf") {
        acf(app, &mut d);
    }
    if pick("jetengine") {
        jetengine(app, &mut d);
    }
    if pick("meta-box") {
        metabox(app, &mut d);
    }
    if pick("pods") {
        pods(app, &mut d);
    }
    if pick("toolset") {
        toolset(app, &mut d);
    }
    if pick("cptui") {
        cptui(app, &mut d);
    }
    if pick("cmb2") || pick("carbon-fields") {
        code_hints(app, &mut d);
    }
    let per = 15;
    let page = page.max(1);
    let total = d.groups.len();
    let groups: Vec<Value> = d.groups.into_iter().skip((page - 1) * per).take(per).collect();
    let mut v = Map::new();
    v.insert("field_groups".into(), json!({"total": total, "page": page, "shown": groups.len(), "more": total > page * per, "items": groups}));
    for (k, list) in [("post_types", d.post_types), ("taxonomies", d.taxonomies), ("relations", d.relations), ("queries", d.queries), ("options_pages", d.options_pages), ("code_hints", d.code_hints)]
    {
        if !list.is_empty() {
            v.insert(k.into(), Value::Array(list.into_iter().take(100).collect()));
        }
    }
    if !d.notes.is_empty() {
        v.insert("notes".into(), json!(d.notes));
    }
    if total == 0 && v.len() == 1 {
        return Err("No field definitions found (ACF, JetEngine, Meta Box, Pods, Toolset, CPT UI, CMB2, Carbon Fields). wp_inventory section meta_keys shows the custom fields in use.".into());
    }
    let mut text = serde_json::to_string(&Value::Object(v)).unwrap_or_default();
    if text.len() > OUT_CAP {
        text = format!("{} …[cut: ask for the next page or one source]", cut(&text, OUT_CAP));
    }
    Ok(crate::ai::tools::untrusted("field_definitions", &format!("{SECRETS_NOTE}\nField definitions WordPress left (values stay in meta as they are). Declare each rustpress_box in a plugin's manifest (meta_boxes), each rustpress post type and taxonomy with register_post_type / register_taxonomy; never rename the meta keys.\n{text}")))
}
