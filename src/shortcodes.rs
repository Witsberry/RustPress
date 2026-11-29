//! The Shortcode API (shortcodes.php): `[tag attr="x"]content[/tag]`.

use crate::app::App;
use crate::hooks::{Callback, HookKind};
use serde_json::{json, Map, Value};

#[derive(Debug, PartialEq)]
struct Found {
    start: usize,
    end: usize,
    tag: String,
    attrs: Map<String, Value>,
    content: Option<String>,
}

/// shortcode_parse_atts()
pub fn parse_atts(text: &str) -> Map<String, Value> {
    let mut out = Map::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut positional = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '=' {
            i += 1;
        }
        let key: String = chars[start..i].iter().collect();
        if i < chars.len() && chars[i] == '=' {
            i += 1;
            let value = if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                let q = chars[i];
                i += 1;
                let s = i;
                while i < chars.len() && chars[i] != q {
                    i += 1;
                }
                let v: String = chars[s..i].iter().collect();
                i += 1;
                v
            } else {
                let s = i;
                while i < chars.len() && !chars[i].is_whitespace() {
                    i += 1;
                }
                chars[s..i].iter().collect()
            };
            out.insert(key.to_lowercase(), Value::String(value));
        } else {
            let k = key.trim_matches(|c| c == '"' || c == '\'').to_string();
            out.insert(positional.to_string(), Value::String(k));
            positional += 1;
        }
    }
    out
}

fn find_all(text: &str, tags: &[String]) -> Vec<Found> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(off) = text[i..].find('[') {
        let start = i + off;
        // [[tag]] escapes a shortcode.
        if bytes.get(start + 1) == Some(&b'[') {
            if let Some(close) = text[start..].find("]]") {
                i = start + close + 2;
                continue;
            }
        }
        let rest = &text[start + 1..];
        let name_len = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-')).unwrap_or(rest.len());
        let tag = &rest[..name_len];
        if tag.is_empty() || !tags.iter().any(|t| t == tag) {
            i = start + 1;
            continue;
        }
        let Some(close_rel) = rest.find(']') else { break };
        let mut inner = &rest[name_len..close_rel];
        let self_closing = inner.trim_end().ends_with('/');
        if self_closing {
            inner = inner.trim_end().trim_end_matches('/');
        }
        let attrs = parse_atts(inner);
        let open_end = start + 1 + close_rel + 1;
        let closing = format!("[/{tag}]");
        if !self_closing {
            if let Some(cpos) = text[open_end..].find(&closing) {
                // Only treat as enclosing when no other opening of the same tag comes first.
                let content = &text[open_end..open_end + cpos];
                if !content.contains(&format!("[{tag}]")) && !content.contains(&format!("[{tag} ")) {
                    out.push(Found { start, end: open_end + cpos + closing.len(), tag: tag.into(), attrs, content: Some(content.to_string()) });
                    i = open_end + cpos + closing.len();
                    continue;
                }
            }
        }
        out.push(Found { start, end: open_end, tag: tag.into(), attrs, content: None });
        i = open_end;
    }
    out
}

/// do_shortcode()
pub fn do_shortcode(app: &App, text: &str) -> String {
    if !text.contains('[') {
        return text.to_string();
    }
    let reg: Vec<(String, Callback)> = app.registry.read().shortcodes.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    if reg.is_empty() {
        return text.to_string();
    }
    let tags: Vec<String> = reg.iter().map(|(k, _)| k.clone()).collect();
    let found = find_all(text, &tags);
    if found.is_empty() {
        return text.replace("[[", "[").replace("]]", "]");
    }
    let mut out = String::new();
    let mut last = 0;
    for f in found {
        out.push_str(&text[last..f.start]);
        let cb = reg.iter().find(|(k, _)| *k == f.tag).map(|(_, c)| c.clone()).unwrap();
        let content = f.content.clone().map(Value::String).unwrap_or(Value::Null);
        let rendered = match cb {
            Callback::Native(func) => func(app, &[Value::Object(f.attrs.clone()), content, json!(f.tag)]),
            Callback::Plugin(slug) => {
                match app.plugins.call(app, &slug, "shortcode", &f.tag, &[Value::Object(f.attrs.clone()), content, json!(f.tag)]) {
                    Ok(r) => r.result.or(r.output.map(Value::String)).unwrap_or(Value::Null),
                    Err(e) => {
                        app.log(&format!("shortcode [{}] in plugin {slug}: {e}", f.tag));
                        Value::String(String::new())
                    }
                }
            }
        };
        match rendered {
            Value::String(s) => out.push_str(&s),
            Value::Null => {}
            other => out.push_str(&other.to_string()),
        }
        last = f.end;
    }
    out.push_str(&text[last..]);
    let _ = HookKind::Filter;
    out
}

/// strip_shortcodes()
pub fn strip_shortcodes(app: &App, text: &str) -> String {
    let tags: Vec<String> = app.registry.read().shortcodes.keys().cloned().collect();
    let found = find_all(text, &tags);
    let mut out = String::new();
    let mut last = 0;
    for f in found {
        out.push_str(&text[last..f.start]);
        last = f.end;
    }
    out.push_str(&text[last..]);
    out
}

/// shortcode_atts(): merge defaults with given attributes.
pub fn atts(defaults: &[(&str, &str)], given: &Value) -> Map<String, Value> {
    let mut m = Map::new();
    for (k, v) in defaults {
        let val = given.get(*k).and_then(|x| x.as_str()).unwrap_or(v);
        m.insert(k.to_string(), Value::String(val.to_string()));
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses() {
        let tags = vec!["gallery".to_string(), "b".to_string()];
        let f = find_all(r#"x [gallery ids="1,2" size=large] y [b]bold[/b] [[b]]"#, &tags);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].attrs["ids"], "1,2");
        assert_eq!(f[0].attrs["size"], "large");
        assert_eq!(f[1].content.as_deref(), Some("bold"));
    }
}
