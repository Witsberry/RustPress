//! Build: rustup target add wasm32-unknown-unknown
//!        cargo build --release --target wasm32-unknown-unknown
//!        cp target/wasm32-unknown-unknown/release/reading_time_wasm.wasm plugin.wasm
//! Then copy this folder (plugin.json + plugin.wasm) to wp-content/plugins/reading-time-wasm/.

use wp_plugin::{plugin, Plugin, Registration, Reply, Request};

struct ReadingTime;

fn words(html: &str) -> usize {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    text.split_whitespace().count()
}

impl Plugin for ReadingTime {
    fn register(&self, r: &mut Registration) {
        r.filter("the_content", 5).shortcode("word_total");
    }

    fn handle(&self, req: &Request) -> Reply {
        match (req.kind.as_str(), req.hook.as_str()) {
            ("filter", "the_content") => {
                let content = req.arg_str(0);
                let minutes = (words(&content) as f64 / 220.0).ceil().max(1.0);
                Reply::result(format!("<p class=\"wasm-reading-time\">⏱ {minutes} min read (computed in WebAssembly)</p>{content}"))
            }
            ("shortcode", "word_total") => {
                let posts = wp_plugin::rest("GET", "/wp/v2/posts?per_page=100", wp_plugin::Value::Null);
                let total: usize = posts.as_array().map(|a| a.iter().map(|p| words(p["content"]["rendered"].as_str().unwrap_or(""))).sum()).unwrap_or(0);
                Reply::result(format!("<strong>{total}</strong> words published"))
            }
            _ => Reply::none(),
        }
    }
}

plugin!(ReadingTime);
