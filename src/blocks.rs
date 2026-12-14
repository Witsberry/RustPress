//! Block parsing and rendering (blocks.php, class-wp-block-parser.php).
//!
//! Content written by the block editor keeps block boundaries in HTML comments:
//! `<!-- wp:paragraph {"align":"center"} --> … <!-- /wp:paragraph -->`. Static blocks render
//! as their saved HTML; dynamic blocks are rendered by a registered callback (core or plugin).

use crate::app::App;
use crate::fields::Field;
use crate::hooks::{self, Callback};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

/// A block a plugin offers in the editor (register_block_type with metadata, `rp.registerBlockType`).
///
/// `attributes` is either WordPress's map (`{"title": {"type": "string", "default": "Hi"}}`, with
/// an optional `"control"` such as "color", "image", "textarea") or a list of fields like meta
/// boxes use. The editor shows them as a settings form with a live preview the plugin renders;
/// a plugin script can replace the form with its own editing UI (`rpBlocks.registerEdit`).
/// The block is saved as `<!-- wp:ns/name {attrs} /-->` and rendered on every page view.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BlockType {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// Inserter group: "text", "media", "design", "widgets", "embed" or the plugin's own word.
    #[serde(default)]
    pub category: String,
    /// One of the admin's icon names (image, list, quote, code, plugins…).
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub attributes: Value,
    /// Content types the block is offered on (empty: all).
    #[serde(default)]
    pub post_types: Vec<String>,
    /// Show the server-rendered preview under the form (default yes).
    #[serde(default)]
    pub preview: Option<bool>,
    /// WordPress block supports; `{"align": ["wide", "full"]}` (or `true`) offers Wide/Full width.
    #[serde(default)]
    pub supports: Value,
    #[serde(skip_deserializing)]
    pub fields: Vec<Field>,
    #[serde(skip_deserializing)]
    pub source: String,
}

impl BlockType {
    /// The widths the block offers besides the default: "wide" and/or "full".
    /// From `supports.align`, or (every SDK passes attributes) an `align` attribute: its `enum`
    /// when it has one, else both.
    pub fn aligns(&self) -> Vec<&'static str> {
        let from = |a: &Vec<Value>| ["wide", "full"].into_iter().filter(|w| a.iter().any(|v| v.as_str() == Some(w))).collect();
        match &self.supports["align"] {
            Value::Bool(true) => vec!["wide", "full"],
            Value::Array(a) => from(a),
            _ => match &self.attributes["align"] {
                Value::Object(o) => o.get("enum").and_then(|e| e.as_array()).map(from).unwrap_or_else(|| vec!["wide", "full"]),
                _ => vec![],
            },
        }
    }
}

/// Adds `class` to the first element of `html` (a block's wrapper), unless it has it already.
fn add_class_to_first(html: &str, class: &str) -> String {
    static ATTR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(?i)\sclass\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#).unwrap());
    let Some(start) = html.find('<').filter(|&i| html[..i].trim().is_empty() && html[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic())) else { return html.to_string() };
    let Some(end) = html[start..].find('>').map(|e| start + e) else { return html.to_string() };
    let tag = &html[start..end];
    if let Some(c) = ATTR.captures(tag) {
        let v = c.get(1).or(c.get(2)).or(c.get(3)).unwrap();
        if v.as_str().split_whitespace().any(|x| x == class) {
            return html.to_string();
        }
        let (vs, ve) = (start + v.start(), start + v.end());
        if c.get(3).is_some() {
            // Unquoted value: quote it with the new class.
            return format!("{}\"{} {class}\"{}", &html[..vs], &html[vs..ve], &html[ve..]);
        }
        return format!("{}{}{class}{}", &html[..ve], if ve > vs { " " } else { "" }, &html[ve..]);
    }
    let name_end = tag.find(|c: char| c.is_whitespace() || c == '/').map(|i| start + i).unwrap_or(end);
    format!("{} class=\"{class}\"{}", &html[..name_end], &html[name_end..])
}

/// Attribute controls a block can use (meta-box field types without repeaters, plus "json": kept
/// as sent, for values a plugin's own editing UI manages).
const ATTR_TYPES: &[&str] = &["text", "textarea", "html", "number", "url", "email", "date", "time", "datetime", "color", "checkbox", "select", "radio", "image", "file", "post", "user", "json"];

fn valid_block_name(n: &str) -> bool {
    let Some((ns, name)) = n.split_once('/') else { return false };
    let part = |p: &str| !p.is_empty() && p.len() <= 60 && p.starts_with(|c: char| c.is_ascii_lowercase()) && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    ns != "core" && part(ns) && part(name)
}

fn ucfirst(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn valid_attr_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Fields from WordPress's attribute map or a field list.
fn attr_fields(attrs: &Value) -> Vec<Field> {
    match attrs {
        Value::Array(list) => list.iter().filter_map(|v| serde_json::from_value::<Field>(v.clone()).ok()).collect(),
        Value::Object(map) => map
            .iter()
            .filter(|(key, _)| !["align", "className", "anchor"].contains(&key.as_str()))
            .map(|(key, spec)| {
                let ty = spec["type"].as_str().unwrap_or("string");
                let mut spec_obj = spec.as_object().cloned().unwrap_or_default();
                spec_obj.insert("key".into(), json!(key));
                spec_obj.remove("type");
                let mut f: Field = serde_json::from_value(Value::Object(spec_obj)).unwrap_or_else(|_| Field { key: key.clone(), ..Default::default() });
                let options: Vec<Value> = spec["enum"].as_array().cloned().unwrap_or_default();
                f.kind = match spec["control"].as_str() {
                    Some(c) => c.to_string(),
                    None if !options.is_empty() => "select".into(),
                    None => match ty {
                        "number" | "integer" => "number".into(),
                        "boolean" => "checkbox".into(),
                        "array" | "object" => "json".into(),
                        _ => "text".into(),
                    },
                };
                if f.options.is_empty() {
                    f.options = options;
                }
                if f.min.is_none() {
                    f.min = spec["minimum"].as_f64();
                }
                if f.max.is_none() {
                    f.max = spec["maximum"].as_f64();
                }
                if ty == "integer" && f.step.is_none() {
                    f.step = Some(1.0);
                }
                f
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Check a block type from a plugin; None (with a log line) if it can't be used.
pub fn check_type(slug: &str, mut b: BlockType) -> Option<BlockType> {
    let warn = |m: String| crate::logs::warning(&format!("plugin:{slug}"), &m);
    if !valid_block_name(&b.name) {
        warn(format!("block “{}” needs a name like “my-plugin/card” (lower-case, not core/); ignored", b.name));
        return None;
    }
    let mut fields = attr_fields(&b.attributes);
    fields.retain(|f| {
        let ok = valid_attr_key(&f.key) && (f.kind.is_empty() || ATTR_TYPES.contains(&f.kind.as_str()));
        if !ok {
            warn(format!("block {}: attribute “{}” of type “{}” isn't valid; skipped", b.name, f.key, f.kind));
        }
        ok
    });
    fields.truncate(60);
    for f in fields.iter_mut() {
        if f.kind.is_empty() {
            f.kind = "text".into();
        }
        if f.label.is_empty() {
            f.label = ucfirst(&f.key.replace(['_', '-'], " "));
        }
    }
    b.fields = fields;
    if b.title.trim().is_empty() {
        b.title = ucfirst(&b.name.split('/').nth(1).unwrap_or("").replace(['-', '_'], " "));
    }
    b.title = b.title.chars().take(80).collect();
    b.description = b.description.chars().take(300).collect();
    b.category = b.category.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(30).collect();
    b.icon = b.icon.chars().filter(|c| c.is_ascii_lowercase() || *c == '-').take(30).collect();
    b.keywords.truncate(10);
    b.source = slug.to_string();
    Some(b)
}

/// The declared type of a block, if a plugin declared one.
pub fn block_type(app: &App, name: &str) -> Option<BlockType> {
    app.registry.read().block_types.iter().find(|b| b.name == name).cloned()
}

/// Block types offered on the editor of this content type.
pub fn types_for(app: &App, post_type: &str) -> Vec<BlockType> {
    app.registry
        .read()
        .block_types
        .iter()
        .filter(|b| b.post_types.is_empty() || b.post_types.iter().any(|t| t == post_type))
        .filter(|b| crate::plugins::scope::allows(app, &b.source))
        .cloned()
        .collect()
}

/// Attributes as the block's render gets them: declared ones with their defaults and the right
/// types (anything that doesn't fit falls back to the default), undeclared ones left out
/// (except `className`, `align` and `anchor`, which every block has).
pub fn prepare_attrs(bt: &BlockType, attrs: &Value) -> Value {
    let mut out = Map::new();
    for f in &bt.fields {
        let v = &attrs[&f.key];
        let fallback = || f.default.clone();
        let val = match f.kind.as_str() {
            _ if v.is_null() => fallback(),
            "json" => v.clone(),
            "number" => {
                let n = v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
                match n {
                    Some(n) if f.min.is_none_or(|m| n >= m) && f.max.is_none_or(|m| n <= m) => {
                        if n.fract() == 0.0 && n.abs() < 9e15 {
                            json!(n as i64)
                        } else {
                            json!(n)
                        }
                    }
                    _ => fallback(),
                }
            }
            "checkbox" => json!(v.as_bool().unwrap_or_else(|| matches!(v.as_str(), Some("1" | "true" | "on" | "yes")) || v.as_i64() == Some(1))),
            "image" | "file" | "post" | "user" => v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|n| *n >= 0).map(Value::from).unwrap_or_else(fallback),
            "select" | "radio" => {
                let s = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                if is_option(f, &s) {
                    if v.is_string() {
                        json!(s)
                    } else {
                        v.clone()
                    }
                } else {
                    fallback()
                }
            }
            "color" => v.as_str().filter(|s| s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())).map(|s| json!(s.to_ascii_lowercase())).unwrap_or_else(fallback),
            "url" => v.as_str().map(crate::util::esc_url_raw).filter(|u| !u.is_empty()).map(Value::from).unwrap_or_else(fallback),
            "email" => v.as_str().filter(|s| crate::util::is_email(s)).map(Value::from).unwrap_or_else(fallback),
            "html" => v.as_str().map(|s| json!(crate::util::kses(s))).unwrap_or_else(fallback),
            "textarea" => v.as_str().map(|s| json!(crate::util::strip_tags(s))).unwrap_or_else(fallback),
            _ => v.as_str().map(|s| json!(crate::util::strip_tags(s).replace(['\n', '\r'], " "))).or_else(|| v.is_number().then(|| json!(v.to_string()))).unwrap_or_else(fallback),
        };
        out.insert(f.key.clone(), val);
    }
    for k in ["className", "align", "anchor"] {
        if let Some(s) = attrs[k].as_str() {
            let clean: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ')).take(200).collect();
            out.insert(k.into(), json!(clean));
        }
    }
    Value::Object(out)
}

/// Whether `s` is one of a select/radio field's values.
fn is_option(f: &Field, s: &str) -> bool {
    f.options.iter().any(|o| {
        o.as_str()
            .map(String::from)
            .or_else(|| o["value"].as_str().map(String::from))
            .or_else(|| (!o["value"].is_null()).then(|| o["value"].to_string()))
            .or_else(|| (!o.is_object()).then(|| o.to_string()))
            .as_deref()
            == Some(s)
    })
}

/// Attributes a theme template passes to `block()`, checked strictly: where content quietly
/// falls back to the default, a template gets an error naming the attribute. Blocks without a
/// declared type (core's dynamic blocks) take plain values only. `prepare_attrs` then cleans
/// them exactly as for content.
pub fn check_attrs(bt: Option<&BlockType>, attrs: &Map<String, Value>) -> Result<(), String> {
    for (k, v) in attrs {
        if !valid_attr_key(k) {
            return Err("an attribute name may use only letters, digits, _ and -".into());
        }
        if ["className", "align", "anchor"].contains(&k.as_str()) {
            if !v.is_string() {
                return Err(format!("attribute '{k}' must be text"));
            }
            continue;
        }
        // Core's dynamic blocks declare no types: their callbacks read what they know
        // (`core/latest-posts` takes `categories` as a list).
        let Some(bt) = bt else { continue };
        let Some(f) = bt.fields.iter().find(|f| f.key == *k) else {
            let has: Vec<&str> = bt.fields.iter().map(|f| f.key.as_str()).collect();
            return Err(format!("unknown attribute '{k}' (has: {})", if has.is_empty() { "none".into() } else { has.join(", ") }));
        };
        let bad = |want: &str| Err(format!("attribute '{k}' must be {want}"));
        match f.kind.as_str() {
            "json" => {}
            "number" => {
                let Some(n) = v.as_f64() else { return bad("a number") };
                if f.min.is_some_and(|m| n < m) || f.max.is_some_and(|m| n > m) {
                    return bad(&format!("between {} and {}", f.min.map(|m| m.to_string()).unwrap_or("-∞".into()), f.max.map(|m| m.to_string()).unwrap_or("∞".into())));
                }
                if f.step == Some(1.0) && n.fract() != 0.0 {
                    return bad("a whole number");
                }
            }
            "checkbox" if !v.is_boolean() => return bad("true or false"),
            "image" | "file" | "post" | "user" if v.as_u64().is_none() => return bad("an id (a whole number, 0 or more)"),
            "select" | "radio" => {
                let s = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                if !is_option(f, &s) {
                    return bad("one of its listed values");
                }
            }
            "color" if !v.as_str().is_some_and(|s| s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())) => return bad("a colour like #1a2b3c"),
            "url" if !v.as_str().is_some_and(|s| !crate::util::esc_url_raw(s).is_empty()) => return bad("a web address"),
            "email" if !v.as_str().is_some_and(crate::util::is_email) => return bad("an email address"),
            "checkbox" | "image" | "file" | "post" | "user" | "color" | "url" | "email" => {}
            _ if !(v.is_string() || v.is_number()) => return bad("text"),
            _ => {}
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Block {
    #[serde(rename = "blockName")]
    pub name: Option<String>,
    pub attrs: Value,
    #[serde(rename = "innerBlocks")]
    pub inner_blocks: Vec<Block>,
    #[serde(rename = "innerHTML")]
    pub inner_html: String,
    /// Text pieces with `None` where an inner block goes.
    #[serde(skip)]
    pub inner_content: Vec<Option<String>>,
}

// Attributes never contain `-->` (the editor escapes `--` in them as `\u002d\u002d`). Letting them would keep an
// unclosed `<!-- wp:x {` alive to the end of the text on every search: quadratic time.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--\s+(/)?wp:([a-z][a-z0-9_-]*/)?([a-z][a-z0-9_-]*)\s+(\{(?:[^-]|-[^-]|--[^>])*?\}\s+)?(/)?-->").unwrap());

/// parse_blocks()
pub fn parse_blocks(content: &str) -> Vec<Block> {
    struct Frame {
        block: Block,
        start_html: usize,
    }
    let mut out: Vec<Block> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut last = 0;
    // Deeper nesting stays text: rendering and dropping nested blocks recurses, and a post of
    // thousands of openers would overflow the stack and stop the server.
    const MAX_DEPTH: usize = 64;
    let mut too_deep = 0usize;

    fn push_text(stack: &mut [Frame], out: &mut Vec<Block>, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(top) = stack.last_mut() {
            top.block.inner_html.push_str(text);
            top.block.inner_content.push(Some(text.to_string()));
        } else {
            out.push(Block { name: None, attrs: json!({}), inner_html: text.to_string(), inner_content: vec![Some(text.to_string())], ..Default::default() });
        }
    }

    for cap in TOKEN.captures_iter(content) {
        let m = cap.get(0).unwrap();
        push_text(&mut stack, &mut out, &content[last..m.start()]);
        last = m.end();
        let closer = cap.get(1).is_some();
        let ns = cap.get(2).map(|x| x.as_str()).unwrap_or("core/");
        let name = format!("{ns}{}", &cap[3]);
        let attrs = cap.get(4).and_then(|a| serde_json::from_str(a.as_str().trim()).ok()).unwrap_or(json!({}));
        let void = cap.get(5).is_some();
        // A void block at the cap would be one level too deep: it stays text too (no closer follows).
        if (closer && too_deep > 0) || (!closer && stack.len() >= MAX_DEPTH) {
            if closer {
                too_deep -= 1;
            } else if !void {
                too_deep += 1;
            }
            push_text(&mut stack, &mut out, m.as_str());
            continue;
        }
        if closer {
            if let Some(frame) = stack.pop() {
                let _ = frame.start_html;
                let b = frame.block;
                if let Some(parent) = stack.last_mut() {
                    parent.block.inner_blocks.push(b);
                    parent.block.inner_content.push(None);
                } else {
                    out.push(b);
                }
            }
            continue;
        }
        let block = Block { name: Some(name), attrs, ..Default::default() };
        if void {
            if let Some(parent) = stack.last_mut() {
                parent.block.inner_blocks.push(block);
                parent.block.inner_content.push(None);
            } else {
                out.push(block);
            }
        } else {
            stack.push(Frame { block, start_html: m.end() });
        }
    }
    push_text(&mut stack, &mut out, &content[last..]);
    // Unclosed blocks: treat what we have as complete.
    while let Some(frame) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            parent.block.inner_blocks.push(frame.block);
            parent.block.inner_content.push(None);
        } else {
            out.push(frame.block);
        }
    }
    out
}

pub fn has_blocks(content: &str) -> bool {
    content.contains("<!-- wp:")
}

/// render_block()
pub fn render_block(app: &App, b: &Block) -> String {
    let mut children = b.inner_blocks.iter();
    let mut html = String::new();
    for piece in &b.inner_content {
        match piece {
            Some(t) => html.push_str(t),
            None => {
                if let Some(c) = children.next() {
                    html.push_str(&render_block(app, c));
                }
            }
        }
    }
    let Some(name) = &b.name else { return html };
    let cb = app.registry.read().blocks.get(name).cloned();
    if let Some(cb) = cb {
        let bt = block_type(app, name);
        let attrs = match &bt {
            Some(bt) => prepare_attrs(bt, &b.attrs),
            None => b.attrs.clone(),
        };
        // A block that offers wide/full width gets the class on its wrapper, as WordPress' does.
        let align = bt.as_ref().and_then(|bt| attrs["align"].as_str().filter(|a| bt.aligns().contains(a)).map(|a| format!("align{a}")));
        let args = [attrs, Value::String(html.clone()), json!(name)];
        html = match cb {
            Callback::Native(f) => f(app, &args).as_str().unwrap_or_default().to_string(),
            Callback::Plugin(slug) => match app.plugins.call(app, &slug, "block", name, &args) {
                Ok(r) => r.result.and_then(|v| v.as_str().map(String::from)).or(r.output).unwrap_or_default(),
                Err(e) => {
                    app.log(&format!("block {name} in plugin {slug}: {e}"));
                    String::new()
                }
            },
        };
        if let Some(class) = align {
            html = add_class_to_first(&html, &class);
        }
    }
    if app.hooks.has("render_block") {
        html = hooks::filter_str(app, "render_block", &html, &[serde_json::to_value(b).unwrap_or(Value::Null)]);
    }
    html
}

/// do_blocks(): runs on `the_content` before wpautop.
pub fn do_blocks(app: &App, content: &str) -> String {
    if !has_blocks(content) {
        return content.to_string();
    }
    parse_blocks(content).iter().map(|b| render_block(app, b)).collect()
}

pub fn strip_block_comments(content: &str) -> String {
    TOKEN.replace_all(content, "").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_and_full_blocks_get_the_class() {
        assert_eq!(add_class_to_first("<section class=\"hero\">x</section>", "alignfull"), "<section class=\"hero alignfull\">x</section>");
        assert_eq!(add_class_to_first("\n<div>x</div>", "alignwide"), "\n<div class=\"alignwide\">x</div>");
        assert_eq!(add_class_to_first("<div class=\"a alignfull\">x</div>", "alignfull"), "<div class=\"a alignfull\">x</div>");
        assert_eq!(add_class_to_first("text <b>x</b>", "alignfull"), "text <b>x</b>");
        assert_eq!(add_class_to_first("<!-- c --><div>x</div>", "alignfull"), "<!-- c --><div>x</div>");
        assert_eq!(add_class_to_first("<div class='hero'>x</div>", "alignfull"), "<div class='hero alignfull'>x</div>");
        assert_eq!(add_class_to_first("<div\n CLASS=hero id=a>x</div>", "alignfull"), "<div\n CLASS=\"hero alignfull\" id=a>x</div>");
        assert_eq!(add_class_to_first("<div data-class=\"x\">y</div>", "alignwide"), "<div class=\"alignwide\" data-class=\"x\">y</div>");
        let bt = |s: Value| BlockType { name: "a/b".into(), supports: s, ..serde_json::from_value(json!({"name": "a/b"})).unwrap() };
        assert_eq!(bt(json!({"align": true})).aligns(), vec!["wide", "full"]);
        assert_eq!(bt(json!({"align": ["full", "left"]})).aligns(), vec!["full"]);
        assert!(bt(Value::Null).aligns().is_empty());
        let with_attr = BlockType { attributes: json!({"align": {"type": "string", "enum": ["full"]}}), ..bt(Value::Null) };
        assert_eq!(with_attr.aligns(), vec!["full"]);
    }

    #[test]
    fn block_types() {
        assert!(valid_block_name("shop/product-card"));
        assert!(!valid_block_name("core/paragraph"));
        assert!(!valid_block_name("Shop/x"));
        assert!(!valid_block_name("noslash"));
        let bt = check_type(
            "shop",
            BlockType {
                name: "shop/card".into(),
                attributes: json!({
                    "title": {"type": "string", "default": "Hi"},
                    "count": {"type": "integer", "default": 3, "minimum": 1},
                    "size": {"type": "string", "enum": ["s", "m"], "default": "m"},
                    "dark": {"type": "boolean"},
                    "tint": {"type": "string", "control": "color", "default": "#000000"},
                    "items": {"type": "array", "default": []}
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(bt.title, "Card");
        let a = prepare_attrs(&bt, &json!({"title": "<b>Yo</b>", "count": "5", "size": "xl", "dark": 1, "tint": "red", "items": [1, 2], "evil": "x", "className": "a\"b"}));
        assert_eq!(a["title"], "Yo");
        assert_eq!(a["count"], 5);
        assert_eq!(a["size"], "m");
        assert_eq!(a["dark"], true);
        assert_eq!(a["tint"], "#000000");
        assert_eq!(a["items"], json!([1, 2]));
        assert!(a.get("evil").is_none());
        assert_eq!(a["className"], "ab");
        assert_eq!(prepare_attrs(&bt, &json!({}))["title"], "Hi");
    }
    #[test]
    fn parse_nested() {
        let c = "<!-- wp:group --><div><!-- wp:paragraph {\"x\":1} --><p>Hi</p><!-- /wp:paragraph --><!-- wp:spacer /--></div><!-- /wp:group -->tail";
        let b = parse_blocks(c);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].name.as_deref(), Some("core/group"));
        assert_eq!(b[0].inner_blocks.len(), 2);
        assert_eq!(b[0].inner_blocks[0].attrs["x"], 1);
        assert_eq!(b[1].name, None);
    }
}

#[cfg(test)]
mod depth_tests {
    /// 100k nested openers parse and render without overflowing the stack (audit 2026-12).
    #[test]
    fn deep_nesting_is_capped() {
        let content = "<!-- wp:group -->".repeat(100_000) + &"<!-- /wp:group -->".repeat(100_000);
        let blocks = super::parse_blocks(&content);
        fn depth(b: &[super::Block]) -> usize {
            b.iter().map(|x| 1 + depth(&x.inner_blocks)).max().unwrap_or(0)
        }
        assert!(depth(&blocks) <= 64);
        // A void block at the cap stays text too (found by proptests::blocks_never_panic_and_stay_shallow).
        let content = "<!-- wp:group -->".repeat(64) + "<!-- wp:image {\"id\":1} /-->" + &"<!-- /wp:group -->".repeat(64);
        let blocks = super::parse_blocks(&content);
        assert_eq!(depth(&blocks), 64);
        let mut b = &blocks[0];
        while let Some(x) = b.inner_blocks.first() {
            b = x;
        }
        assert!(b.inner_html.contains("<!-- wp:image"), "{:?}", b.inner_html);
    }

    /// Unclosed `<!-- wp:x {` before every block took quadratic time: 400 KB took 5 s (found by
    /// proptests::blocks_are_linear).
    #[test]
    fn unclosed_attributes_are_linear() {
        let text = "<!-- wp:p {<!-- wp:image /-->".repeat(14_000);
        let t = std::time::Instant::now();
        assert_eq!(super::parse_blocks(&text).iter().filter(|b| b.name.as_deref() == Some("core/image")).count(), 14_000);
        assert!(t.elapsed() < std::time::Duration::from_millis(500), "{:?}", t.elapsed());
        // Dashes in attributes still parse.
        let b = super::parse_blocks("<!-- wp:a/b {\"c\":\"is-style--x-\",\"d\":-1,\"e\":\"---\"} /-->");
        assert_eq!(b[0].attrs["c"], "is-style--x-");
        assert_eq!(b[0].attrs["e"], "---");
    }
}
