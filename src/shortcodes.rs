//! The Shortcode API (shortcodes.php): `[tag attr="x"]content[/tag]`.

use crate::app::App;
use crate::hooks::{Callback, HookKind};
use serde_json::{json, Map, Value};

#[derive(Debug, PartialEq)]
pub(crate) struct Found {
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

/// At most this many shortcodes are handled in one text; the rest stay as they are.
const MAX_SHORTCODES: usize = 1000;

/// Where `[/tag]`, `[tag]` and `[tag ` stand in the text, found once per tag.
struct TagIndex {
    closings: Vec<usize>,
    openings: Vec<usize>,
}

impl TagIndex {
    fn new(text: &str, tag: &str) -> Self {
        let closing = format!("[/{tag}]");
        let open = format!("[{tag}");
        let closings = text.match_indices(&closing).map(|(i, _)| i).collect();
        let bytes = text.as_bytes();
        let openings = text.match_indices(&open).map(|(i, _)| i).filter(|i| matches!(bytes.get(i + open.len()), Some(b']') | Some(b' '))).collect();
        TagIndex { closings, openings }
    }
}

/// The first value in a sorted list at or after `from`.
fn first_from(list: &[usize], from: usize) -> Option<usize> {
    list.get(list.partition_point(|&x| x < from)).copied()
}

pub(crate) fn find_all(text: &str, tags: &[String]) -> Vec<Found> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    // Each tag's positions are found in one pass over the text, so unclosed tags cost no rescans.
    let mut index: std::collections::HashMap<&str, TagIndex> = std::collections::HashMap::new();
    // The next `]]` (for `[[tag]]` escapes), searched for again only once it is passed.
    let mut next_escape_end: Option<Option<usize>> = None;
    let mut i = 0;
    while let Some(off) = text[i..].find('[') {
        if out.len() >= MAX_SHORTCODES {
            break;
        }
        let start = i + off;
        // [[tag]] escapes a shortcode.
        if bytes.get(start + 1) == Some(&b'[') {
            let close = match next_escape_end {
                Some(Some(c)) if c >= start => Some(c),
                Some(None) => None,
                _ => {
                    let c = text[start..].find("]]").map(|c| start + c);
                    next_escape_end = Some(c);
                    c
                }
            };
            if let Some(close) = close {
                i = close + 2;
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
        let closing_len = tag.len() + 3;
        if !self_closing {
            let ix = index.entry(tag).or_insert_with(|| TagIndex::new(text, tag));
            if let Some(cpos) = first_from(&ix.closings, open_end) {
                // Only treat as enclosing when no other opening of the same tag comes first.
                if first_from(&ix.openings, open_end).is_none_or(|o| o >= cpos) {
                    let content = &text[open_end..cpos];
                    out.push(Found { start, end: cpos + closing_len, tag: tag.into(), attrs, content: Some(content.to_string()) });
                    i = cpos + closing_len;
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

    #[test]
    fn nested_and_self_closing() {
        let tags = vec!["b".to_string(), "x".to_string()];
        // A second opening before the closing: the first stands alone.
        let f = find_all("[b]one [b]two[/b] [x/] [x a=1 /]", &tags);
        assert_eq!(f.len(), 4);
        assert_eq!(f[0].content, None);
        assert_eq!(f[1].content.as_deref(), Some("two"));
        assert_eq!((f[2].content.as_deref(), f[3].attrs["a"].as_str()), (None, Some("1")));
        // Another tag inside is content; `[bx]` is not an opening of `[b]`.
        let f = find_all("[b][x]in[bx][/b]", &tags);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].content.as_deref(), Some("[x]in[bx]"));
    }

    #[test]
    fn unclosed_shortcodes_are_linear() {
        // 200 KB of unclosed tags (and of unclosed `[[` escapes) used to take tens of seconds.
        let tags = vec!["caption".to_string()];
        let text = "[caption]".repeat(22_000) + &"[[".repeat(100_000);
        let t = std::time::Instant::now();
        assert_eq!(find_all(&text, &tags).len(), MAX_SHORTCODES);
        let tail = "[x]".repeat(1000) + &"[[".repeat(100_000);
        assert!(find_all(&tail, &tags).is_empty());
        let closed_at_end = "[caption]".repeat(20_000) + "[/caption]";
        assert_eq!(find_all(&closed_at_end, &tags).len(), MAX_SHORTCODES);
        assert!(t.elapsed() < std::time::Duration::from_millis(500), "{:?}", t.elapsed());
    }
}
