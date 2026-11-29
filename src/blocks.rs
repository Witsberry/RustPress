//! Block parsing and rendering (blocks.php, class-wp-block-parser.php).
//!
//! Content written by the block editor keeps block boundaries in HTML comments:
//! `<!-- wp:paragraph {"align":"center"} --> … <!-- /wp:paragraph -->`. Static blocks render
//! as their saved HTML; dynamic blocks are rendered by a registered callback (core or plugin).

use crate::app::App;
use crate::hooks::{self, Callback};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::LazyLock;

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

static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--\s+(/)?wp:([a-z][a-z0-9_-]*/)?([a-z][a-z0-9_-]*)\s+(\{.*?\}\s+)?(/)?-->").unwrap());

/// parse_blocks()
pub fn parse_blocks(content: &str) -> Vec<Block> {
    struct Frame {
        block: Block,
        start_html: usize,
    }
    let mut out: Vec<Block> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut last = 0;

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
        let args = [b.attrs.clone(), Value::String(html.clone()), json!(name)];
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
