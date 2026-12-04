//! Conservative minification: only changes that can't alter how a page looks or behaves.
//! (Responses are also gzip/brotli-compressed, which saves far more.) JavaScript is left as it is:
//! shrinking it safely needs a full parser, and a regex minifier breaks code.

/// HTML: whitespace-only gaps between tags become one line break and comments go (conditional
/// comments stay). Text with words in it, attributes, and the insides of <pre>, <textarea>,
/// <script> and <style> are not touched.
pub fn html(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let raw_tags = ["pre", "textarea", "script", "style"];
    while i < b.len() {
        if b[i] == b'<' {
            // Comment
            if src[i..].starts_with("<!--") {
                let end = src[i + 4..].find("-->").map(|e| i + 4 + e + 3).unwrap_or(b.len());
                if src[i..].starts_with("<!--[") || src[i..end].contains("[endif]") {
                    out.push_str(&src[i..end]);
                }
                i = end;
                continue;
            }
            // A tag; copy it whole (attributes untouched, quotes respected).
            let mut j = i + 1;
            let mut quote = 0u8;
            while j < b.len() {
                let c = b[j];
                if quote != 0 {
                    if c == quote {
                        quote = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'>' {
                    break;
                }
                j += 1;
            }
            let end = (j + 1).min(b.len());
            let tag = &src[i..end];
            out.push_str(tag);
            i = end;
            // Raw-text elements: copy everything up to their closing tag as it is.
            let name: String = tag[1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            if raw_tags.contains(&name.as_str()) && !tag.ends_with("/>") {
                let close = format!("</{name}");
                let lower_rest = src[i..].to_ascii_lowercase();
                let stop = lower_rest.find(&close).map(|p| i + p).unwrap_or(b.len());
                out.push_str(&src[i..stop]);
                i = stop;
            }
            continue;
        }
        // Text up to the next tag.
        let next = src[i..].find('<').map(|p| i + p).unwrap_or(b.len());
        let text = &src[i..next];
        if text.chars().all(char::is_whitespace) {
            if !text.is_empty() {
                out.push(if text.contains('\n') { '\n' } else { ' ' });
            }
        } else {
            out.push_str(text);
        }
        i = next;
    }
    out
}

/// CSS: comments outside strings go (`/*!` licence comments stay), runs of whitespace become one
/// space, and spaces around `{`, `}` and `;` are dropped. Spaces that matter (`a :hover`, `calc(1px + 2px)`)
/// stay.
pub fn css(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let mut pending_space = false;
    while i < c.len() {
        let ch = c[i];
        if ch == '/' && c.get(i + 1) == Some(&'*') {
            let start = i;
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i = (i + 2).min(c.len());
            if c.get(start + 2) == Some(&'!') {
                out.extend(&c[start..i]);
                pending_space = false;
                while i < c.len() && c[i].is_whitespace() {
                    i += 1;
                }
            } else {
                pending_space = true;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            if pending_space && !out.is_empty() && !out.ends_with(['{', '}', ';', '(', ',']) {
                out.push(' ');
            }
            pending_space = false;
            let q = ch;
            out.push(ch);
            i += 1;
            while i < c.len() && c[i] != q {
                if c[i] == '\\' && i + 1 < c.len() {
                    out.push(c[i]);
                    i += 1;
                }
                out.push(c[i]);
                i += 1;
            }
            if i < c.len() {
                out.push(c[i]);
                i += 1;
            }
            continue;
        }
        if ch.is_whitespace() {
            pending_space = true;
            i += 1;
            continue;
        }
        if matches!(ch, '{' | '}' | ';') {
            pending_space = false;
            // `;}` → `}`
            if ch == '}' && out.ends_with(';') {
                out.pop();
            }
            out.push(ch);
            i += 1;
            continue;
        }
        if pending_space && !out.is_empty() && !out.ends_with(['{', '}', ';']) {
            out.push(' ');
        }
        pending_space = false;
        out.push(ch);
        i += 1;
    }
    out.trim().to_string()
}

/// Minify an HTML response (option `rp_minify` = 0 turns it off).
pub fn html_response(app: &crate::app::App, mut r: crate::http::Resp) -> crate::http::Resp {
    let is_html = r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.starts_with("text/html"));
    if is_html {
        if let Ok(text) = std::str::from_utf8(&r.body) {
            // Theme and plugin scripts and styles by content-hashed names (fingerprint.rs).
            let text = crate::fingerprint::rewrite(app, text);
            r.body = if app.opt("rp_minify") != "0" { html(&text) } else { text }.into_bytes();
        }
    }
    r
}

/// Minified CSS for a stylesheet file, cached until the file changes (`.min.css` files as they are).
pub fn css_file(path: &std::path::Path, data: Vec<u8>) -> Vec<u8> {
    static CACHE: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<std::path::PathBuf, (std::time::SystemTime, u64, std::sync::Arc<Vec<u8>>)>>> =
        std::sync::LazyLock::new(Default::default);
    if path.to_string_lossy().ends_with(".min.css") {
        return data;
    }
    let Ok(meta) = std::fs::metadata(path) else { return data };
    let stamp = (meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH), meta.len());
    if let Some((m, l, v)) = CACHE.lock().get(path) {
        if (*m, *l) == stamp {
            return (**v).clone();
        }
    }
    let Ok(text) = String::from_utf8(data.clone()) else { return data };
    let out = css(&text).into_bytes();
    let mut c = CACHE.lock();
    if c.len() > 256 {
        c.clear();
    }
    c.insert(path.to_path_buf(), (stamp.0, stamp.1, std::sync::Arc::new(out.clone())));
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn html_keeps_what_matters() {
        let src = "<div>\n    <p>Hello   <b>you</b> there</p>\n  <!-- note --><pre>  a\n    b  </pre>\n<textarea> x\n y </textarea><script>if (a < b) {\n  x();\n}</script><!--[if IE]>ie<![endif]--><a title=\"a  >  b\">x</a> <span>y</span></div>";
        let out = super::html(src);
        assert!(out.contains("<p>Hello   <b>you</b> there</p>"), "{out}");
        assert!(out.contains("<pre>  a\n    b  </pre>") && out.contains("<textarea> x\n y </textarea>"), "{out}");
        assert!(out.contains("if (a < b) {\n  x();\n}"), "{out}");
        assert!(!out.contains("note") && out.contains("<!--[if IE]>"), "{out}");
        assert!(out.contains("<a title=\"a  >  b\">x</a> <span>"), "{out}");
        assert!(out.starts_with("<div>\n<p>"), "{out}");
    }

    #[test]
    fn css_keeps_meaningful_spaces() {
        let src = "/* c */\na :hover , b {\n  width: calc(1px + 2px);\n  content: \"  /* x */  \";\n  font-family: \"A B\", serif;\n}\n/*! keep */\n@media (min-width: 600px) { .x { color: red; } }";
        let out = super::css(src);
        assert_eq!(out, "a :hover , b{width: calc(1px + 2px);content: \"  /* x */  \";font-family: \"A B\", serif}/*! keep */@media (min-width: 600px){.x{color: red}}");
    }
}
