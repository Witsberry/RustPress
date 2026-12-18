//! WordPress theme → RustPress theme.
//!
//! * Block themes (theme.json + block templates) are converted fully: theme.json becomes CSS,
//!   templates, template parts and patterns become RustPress templates.
//! * Classic PHP themes keep their stylesheet, fonts and images on top of the starter templates
//!   (PHP templates can't run); an agent can refine the markup afterwards.
//!
//! Every conversion writes `CONVERSION.md` listing what was left out.

pub mod blocks;
pub mod css;

use crate::archive;
use regex::Regex;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

thread_local! {
    static ROOT_PADDING: Cell<bool> = const { Cell::new(false) };
}

pub fn is_root_padding() -> bool {
    ROOT_PADDING.with(|c| c.get())
}

/// Placeholders survive the literal-escaping of static HTML and become template code at the end.
const THEME_URI: &str = "\u{E000}THEME_URI\u{E000}";
const HOME: &str = "\u{E000}HOME\u{E000}";
const YEAR: &str = "\u{E000}YEAR\u{E000}";

fn finish(s: &str) -> String {
    s.replace(THEME_URI, "{{ theme_uri }}").replace(HOME, "{{ site.home }}").replace(YEAR, "{{ year }}")
}

pub struct Report {
    pub kind: &'static str,
    pub name: String,
    pub notes: Vec<String>,
    pub templates: Vec<String>,
}

fn header(text: &str, name: &str) -> String {
    let re = Regex::new(&format!(r"(?mi)^[ \t/*#@]*{}:(.*)$", regex::escape(name))).unwrap();
    re.captures(text).map(|c| c[1].trim().to_string()).unwrap_or_default()
}

/// Convert the WordPress theme in `src` into a RustPress theme in `dest` (created).
/// `starter` is an installed RustPress theme folder used for shared pieces (comments, classic base).
pub fn convert_theme(src: &Path, dest: &Path, starter: &Path) -> Result<Report, String> {
    let css_text = std::fs::read_to_string(src.join("style.css")).map_err(|_| "No style.css: this is not a WordPress theme.".to_string())?;
    let name = header(&css_text, "Theme Name");
    if name.is_empty() {
        return Err("style.css has no “Theme Name:” header.".into());
    }
    let tdir = ["templates", "block-templates"].iter().map(|d| src.join(d)).find(|d| d.join("index.html").is_file());
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    // Assets: everything but PHP and the old template folders.
    for rel in archive::files(src) {
        let r = rel.to_string_lossy();
        // The project is the agent's to read: only what `read_import_file` would show it, never
        // settings or credentials files.
        if !crate::ai::tools::import_visible(&r)
            || r.ends_with(".php")
            || r.starts_with("templates/")
            || r.starts_with("block-templates/")
            || r.starts_with("parts/")
            || r.starts_with("block-template-parts/")
            || r.starts_with("patterns/")
            || r == "style.css"
            || r.ends_with(".map")
            || r.starts_with("package")
        {
            continue;
        }
        let to = dest.join(&rel);
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::copy(src.join(&rel), &to).map_err(|e| e.to_string())?;
    }
    let body = match (css_text.find("/*"), css_text.find("*/")) {
        (Some(s), Some(e)) if s < 10 => css_text[e + 2..].to_string(),
        _ => css_text.clone(),
    };
    let head_comment = format!(
        "/*\nTheme Name: {name}\nDescription: {}\nVersion: {}\nAuthor: {}\nRustPress Converted: {}\n*/\n",
        header(&css_text, "Description").replace("*/", ""),
        header(&css_text, "Version"),
        header(&css_text, "Author"),
        if tdir.is_some() { "block" } else { "classic" }
    );
    let comments = std::fs::read_to_string(starter.join("parts/comments.html")).unwrap_or_default();
    let write = |rel: &str, text: &str| -> Result<(), String> {
        let p = dest.join(rel);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(p, text).map_err(|e| e.to_string())
    };
    let mut notes = Vec::new();
    let mut templates = Vec::new();
    let kind;
    if let Some(tdir) = tdir {
        kind = "block";
        let tj: serde_json::Value = std::fs::read_to_string(src.join("theme.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::json!({}));
        ROOT_PADDING.with(|c| c.set(tj.pointer("/settings/useRootPaddingAwareAlignments").and_then(|v| v.as_bool()).unwrap_or(false)));
        let mut sections = Vec::new();
        let patterns = load_patterns(src, &mut notes, &mut sections);
        // Patterns people pick in the editor's insert menu: Sections.
        for (rel, body) in &sections {
            write(rel, body)?;
        }
        let pdir = ["parts", "block-template-parts"].iter().map(|d| src.join(d)).find(|d| d.is_dir());
        let part_files: Vec<PathBuf> = pdir.as_ref().map(|d| archive::files(d).into_iter().filter(|f| f.extension().is_some_and(|e| e == "html")).collect()).unwrap_or_default();
        let parts: Vec<String> = part_files.iter().map(|f| f.with_extension("").to_string_lossy().to_string()).collect();
        let mut areas = HashMap::new();
        for p in tj["templateParts"].as_array().into_iter().flatten() {
            if let (Some(n), Some(a)) = (p["name"].as_str(), p["area"].as_str()) {
                areas.insert(n.to_string(), a.to_string());
            }
        }
        let mut cx = blocks::Ctx::new(patterns, areas, parts.clone());
        if let Some(pdir) = &pdir {
            for f in &part_files {
                let markup = std::fs::read_to_string(pdir.join(f)).unwrap_or_default();
                let out = finish(&blocks::convert(&markup, &mut cx));
                write(&format!("parts/{}", f.to_string_lossy()), &out)?;
            }
        }
        for f in archive::files(&tdir) {
            if f.extension().is_none_or(|e| e != "html") {
                continue;
            }
            let markup = std::fs::read_to_string(tdir.join(&f)).unwrap_or_default();
            let inner = finish(&blocks::convert(&markup, &mut cx));
            let t = format!(
                "{{% extends \"parts/rp-base.html\" %}}{{% block main %}}{{% set loop_posts = posts if posts is defined else ([post] if post is defined else []) %}}\n{inner}\n{{% endblock %}}\n"
            );
            write(&format!("templates/{}", f.to_string_lossy()), &t)?;
            templates.push(f.with_extension("").to_string_lossy().to_string());
        }
        notes.extend(cx.notes.clone());
        let stylesheet = format!(
            "{head_comment}\n/* Block styles */\n{}\n/* From theme.json */\n{}\n/* Theme stylesheet */\n{}\n/* Layout containers */\n{}",
            css::CORE_BLOCKS_SOURCE.trim(),
            css::theme_json_css(&tj),
            body.trim(),
            cx.css
        );
        write("style.css", &stylesheet)?;
        write("parts/rp-base.html", BASE)?;
        write("parts/rp-comments.html", &comments)?;
        if src.join("styles").is_dir() {
            notes.push("Style variations (styles/*.json) are not offered; the default style is used.".into());
        }
        if src.join("functions.php").is_file() {
            notes.push("functions.php (custom block styles, scripts and settings it registers) does not run.".into());
        }
    } else {
        kind = "classic";
        // Classic PHP theme: its CSS and assets on the starter templates.
        for rel in archive::files(starter) {
            let r = rel.to_string_lossy();
            if r == "style.css" || !(r.starts_with("templates/") || r.starts_with("parts/")) {
                continue;
            }
            let text = std::fs::read_to_string(starter.join(&rel)).unwrap_or_default();
            write(&r, &text)?;
        }
        let extra = enqueued_styles(src);
        let base = std::fs::read_to_string(dest.join("parts/base.html")).unwrap_or_default();
        if !extra.is_empty() {
            let links: String = extra.iter().map(|e| format!("<link rel=\"stylesheet\" href=\"{{{{ theme_uri }}}}/{e}\">\n")).collect();
            write("parts/base.html", &base.replacen("{{ wp_head|safe }}", &format!("{links}{{{{ wp_head|safe }}}}"), 1))?;
        }
        write("style.css", &format!("{head_comment}{}", body))?;
        notes.push("This is a classic PHP theme. Its PHP templates can't run, so its stylesheet, fonts and images were put on RustPress starter templates. Header, footer and widget markup may differ — ask an agent to match the original markup more closely.".into());
        templates = archive::files(&dest.join("templates")).iter().map(|f| f.with_extension("").to_string_lossy().to_string()).collect();
    }
    let report = Report { kind, name: name.clone(), notes, templates };
    let md = format!(
        "# Conversion of “{name}”\n\nKind: {} theme.\n\nTemplates: {}\n\n## Notes\n\n{}\n",
        report.kind,
        report.templates.join(", "),
        if report.notes.is_empty() { "Nothing was left out.".to_string() } else { report.notes.iter().map(|n| format!("- {n}")).collect::<Vec<_>>().join("\n") }
    );
    write("CONVERSION.md", &md)?;
    write(
        "AGENTS.md",
        &format!(
            "# {name} — converted from WordPress ({} theme)\n\n## Files\n- `style.css` — header, block styles, theme.json styles, original CSS, layout containers (`.rp-c*`)\n- `templates/` — {}\n- `parts/` — template parts; `rp-base.html` = page shell; `rp-comments.html` = comments\n- `CONVERSION.md` — what was left out\n\n## Templates\nContext: `loop_posts` (set at top of each template), `latest_posts` (fixed queries), `sidebar`, `theme_uri`, `nav`.\n\n## Decisions\nGenerated by the converter; editing by hand is fine. Re-converting overwrites edits.\n\n## Changelog\n- converted\n",
            report.kind,
            report.templates.join(", ")
        ),
    )?;
    Ok(report)
}

/// Stylesheets a classic theme loads from functions.php (best effort).
fn enqueued_styles(src: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let re = Regex::new(r#"['"]/?([A-Za-z0-9_./-]+\.css)['"]"#).unwrap();
    for f in ["functions.php", "inc/enqueue.php", "inc/scripts.php"] {
        let text = std::fs::read_to_string(src.join(f)).unwrap_or_default();
        for c in re.captures_iter(&text) {
            let p = c[1].trim_start_matches('/').to_string();
            if p != "style.css" && !p.contains("rtl") && src.join(&p).is_file() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

fn load_patterns(src: &Path, notes: &mut Vec<String>, sections: &mut Vec<(String, String)>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut files = Vec::new();
    let dir = src.join("patterns");
    for f in archive::files(&dir) {
        if f.extension().is_none_or(|e| e != "php") {
            continue;
        }
        let text = std::fs::read_to_string(dir.join(&f)).unwrap_or_default();
        let slug = header(&text, "Slug");
        if slug.is_empty() {
            continue;
        }
        let (markup, dropped) = php_to_html(&text);
        if dropped > 0 {
            notes.push(format!("Pattern “{slug}”: {dropped} piece(s) of PHP could not be translated and were left out."));
        }
        out.insert(slug.clone(), markup.clone());
        files.push((f, text, slug, markup, dropped));
    }
    // Sections, once every pattern is known (they may include each other). Top-level files
    // first, then by path, so names that clash get the same suffix on every conversion.
    files.sort_by(|a, b| (a.0.components().count(), &a.0).cmp(&(b.0.components().count(), &b.0)));
    let mut names = std::collections::HashSet::new();
    for (f, text, slug, markup, dropped) in files {
        let markup = match nested(&markup, &out, 0) {
            Ok(m) => m,
            Err(why) => {
                notes.push(format!("Pattern “{slug}” is not offered in the editor's Sections: {why}."));
                continue;
            }
        };
        match section(&f, &text, &markup, dropped, &mut names) {
            Some(Ok(file)) => sections.push(file),
            Some(Err(why)) => notes.push(format!("Pattern “{slug}” is not offered in the editor's Sections: {why}.")),
            None => {}
        }
    }
    out
}

/// A pattern's `<!-- wp:pattern {"slug":…} /-->` replaced by that pattern's markup: posts don't
/// render pattern references, templates do (blocks.rs).
fn nested(markup: &str, patterns: &HashMap<String, String>, depth: usize) -> Result<String, String> {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"<!--\s+wp:(?:core/)?pattern\s+(\{.*?\})\s*/-->").unwrap());
    if !RE.is_match(markup) {
        return Ok(markup.to_string());
    }
    if depth >= 4 {
        return Err("its patterns include each other too deeply".into());
    }
    let mut err = None;
    let out = RE.replace_all(markup, |c: &regex::Captures| {
        let slug = serde_json::from_str::<serde_json::Value>(&c[1]).ok().and_then(|v| v["slug"].as_str().map(String::from)).unwrap_or_default();
        match patterns.get(&slug).map(|m| nested(m, patterns, depth + 1)) {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                err.get_or_insert(e);
                String::new()
            }
            None => {
                err.get_or_insert(format!("it includes pattern “{slug}”, which the theme doesn't have"));
                String::new()
            }
        }
    });
    err.map_or(Ok(out.to_string()), Err)
}

/// A WordPress pattern as a RustPress section file (`patterns/<name>.html`): its Title,
/// Keywords, Categories and Description in the header comment, then its markup. None: hidden
/// from the inserter in WordPress too (`Inserter: no`), used only by templates.
fn section(f: &Path, text: &str, markup: &str, dropped: usize, names: &mut std::collections::HashSet<String>) -> Option<Result<(String, String), String>> {
    if matches!(header(text, "Inserter").to_ascii_lowercase().as_str(), "no" | "false") {
        return None;
    }
    // Site-editor patterns (for templates and template parts) aren't offered in the post editor.
    let post_types = header(text, "Post Types");
    if !header(text, "Template Types").is_empty()
        || header(text, "Block Types").contains("core/template-part")
        || (!post_types.is_empty() && post_types.split(',').all(|t| matches!(t.trim(), "wp_template" | "wp_template_part")))
    {
        return None;
    }
    let base: String = f.file_stem()?.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    // Two files with the same name (in subfolders, or differing in case): number the later ones.
    let mut name = base.clone();
    let mut n = 2;
    while !base.is_empty() && !names.insert(name.clone()) {
        name = format!("{base}-{n}");
        n += 1;
    }
    let clean = |v: String| v.replace("-->", "").replace('\n', " ");
    let title = clean(header(text, "Title"));
    if name.is_empty() || title.is_empty() {
        return Some(Err("it has no title".into()));
    }
    if dropped > 0 {
        return Some(Err("part of its PHP could not be translated".into()));
    }
    let mut head = format!("<!--\nTitle: {title}\n");
    for (k, from) in [("Keywords", "Keywords"), ("Category", "Categories"), ("Description", "Description")] {
        let v = clean(header(text, from));
        if !v.is_empty() {
            head.push_str(&format!("{k}: {v}\n"));
        }
    }
    let body = format!("{head}-->\n{}\n", finish(markup));
    if body.len() as u64 > crate::patterns::MAX_FILE {
        return Some(Err(format!("larger than {} KB", crate::patterns::MAX_FILE / 1024)));
    }
    if let Some(e) = crate::patterns::unbalanced(markup) {
        return Some(Err(e));
    }
    Some(Ok((format!("patterns/{name}.html"), body)))
}

// ------------------------------------------------------------------ PHP in patterns

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Str(String),
    Ident(String),
    Punct(char),
}

fn lex(code: &str) -> Vec<Tok> {
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if (c == '/' && chars.get(i + 1) == Some(&'/')) || c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '\'' || c == '"' {
            let q = c;
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != q {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    let n = chars[i + 1];
                    if n == q || n == '\\' {
                        s.push(n);
                        i += 2;
                        continue;
                    }
                }
                s.push(chars[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let mut s = String::new();
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$') {
                s.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Ident(s));
        } else {
            out.push(Tok::Punct(c));
            i += 1;
        }
    }
    out
}

struct P {
    t: Vec<Tok>,
    i: usize,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(&Tok::Punct(c)) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    /// expr := term ('.' term)*
    fn expr(&mut self) -> Option<String> {
        let mut s = self.term()?;
        while self.eat('.') {
            s.push_str(&self.term()?);
        }
        Some(s)
    }
    fn args(&mut self) -> Option<Vec<Option<String>>> {
        let mut out = Vec::new();
        if self.eat(')') {
            return Some(out);
        }
        loop {
            let start = self.i;
            let v = self.expr();
            if v.is_none() {
                // Skip an argument we can't read (e.g. an array), keeping the parenthesis balance.
                self.i = start;
                let mut depth = 0;
                while let Some(t) = self.peek().cloned() {
                    match t {
                        Tok::Punct('(') | Tok::Punct('[') => depth += 1,
                        Tok::Punct(')') | Tok::Punct(']') if depth > 0 => depth -= 1,
                        Tok::Punct(',') | Tok::Punct(')') if depth == 0 => break,
                        _ => {}
                    }
                    self.i += 1;
                }
            }
            out.push(v);
            if self.eat(',') {
                continue;
            }
            if self.eat(')') {
                return Some(out);
            }
            return None;
        }
    }
    fn term(&mut self) -> Option<String> {
        match self.peek()?.clone() {
            Tok::Str(s) => {
                self.i += 1;
                Some(s)
            }
            Tok::Punct('(') => {
                self.i += 1;
                let v = self.expr();
                self.eat(')');
                v
            }
            Tok::Ident(name) => {
                self.i += 1;
                if !self.eat('(') {
                    return None;
                }
                let a = self.args()?;
                let first = a.first().cloned().flatten();
                let lname = name.to_ascii_lowercase();
                match lname.as_str() {
                    "__" | "_x" | "esc_html__" | "esc_attr__" | "esc_html_x" | "esc_attr_x" | "translate" => first,
                    "esc_html" | "esc_attr" | "esc_url" | "esc_url_raw" | "wp_kses_post" | "wp_kses" | "trim" | "esc_textarea" => first,
                    "get_template_directory_uri" | "get_stylesheet_directory_uri" => Some(THEME_URI.into()),
                    "get_theme_file_uri" | "get_parent_theme_file_uri" => Some(format!("{THEME_URI}/{}", first.unwrap_or_default().trim_start_matches('/'))),
                    "home_url" | "site_url" => Some(format!("{HOME}{}", first.unwrap_or_default().trim_start_matches('/'))),
                    "date" | "wp_date" if first.as_deref() == Some("Y") => Some(YEAR.into()),
                    "sprintf" => Some(sprintf(&first?, &a[1..])),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

fn sprintf(fmt: &str, args: &[Option<String>]) -> String {
    let re = Regex::new(r"%(?:(\d+)\$)?([sd])|%%").unwrap();
    let mut n = 0;
    re.replace_all(fmt, |c: &regex::Captures| {
        if &c[0] == "%%" {
            return "%".to_string();
        }
        let idx = c.get(1).and_then(|m| m.as_str().parse::<usize>().ok()).map(|x| x - 1).unwrap_or_else(|| {
            n += 1;
            n - 1
        });
        args.get(idx).cloned().flatten().unwrap_or_default()
    })
    .to_string()
}

/// One `<?php … ?>` piece → its output (None when it can't be translated).
fn php_chunk(code: &str) -> Option<String> {
    let toks = lex(code);
    let mut p = P { t: toks, i: 0 };
    let mut out = String::new();
    let mut understood = true;
    while p.peek().is_some() {
        let start = p.i;
        let res = match p.peek().cloned() {
            Some(Tok::Ident(w)) if w == "echo" || w == "print" => {
                p.i += 1;
                p.expr()
            }
            Some(Tok::Ident(w)) if matches!(w.as_str(), "_e" | "esc_html_e" | "esc_attr_e" | "_ex") => {
                p.i += 1;
                p.eat('(');
                p.args().and_then(|a| a.first().cloned().flatten())
            }
            Some(Tok::Ident(w)) if w == "printf" => {
                p.i += 1;
                p.eat('(');
                p.args().and_then(|a| Some(sprintf(&a.first().cloned().flatten()?, &a[1..])))
            }
            Some(Tok::Punct(';')) => {
                p.i += 1;
                continue;
            }
            _ => None,
        };
        match res {
            Some(s) => out.push_str(&s),
            None => {
                understood = false;
                // Skip to the next statement.
                p.i = start;
                while let Some(t) = p.peek().cloned() {
                    p.i += 1;
                    if t == Tok::Punct(';') {
                        break;
                    }
                }
            }
        }
        p.eat(';');
    }
    if understood || !out.is_empty() {
        Some(out)
    } else {
        None
    }
}

/// A pattern file: drop the header, translate the PHP pieces. Returns (markup, untranslated count).
pub fn php_to_html(text: &str) -> (String, usize) {
    let re = Regex::new(r"(?s)<\?php(.*?)(\?>|\z)").unwrap();
    let mut dropped = 0;
    let out = re
        .replace_all(text, |c: &regex::Captures| {
            let code = &c[1];
            let trimmed = code.trim();
            // The header comment block (and empty blocks).
            if trimmed.is_empty() || (trimmed.starts_with("/*") && trimmed.ends_with("*/")) {
                return String::new();
            }
            match php_chunk(code) {
                Some(s) => s,
                None => {
                    dropped += 1;
                    String::new()
                }
            }
        })
        .to_string();
    (out.trim().to_string(), dropped)
}

const BASE: &str = r#"<!DOCTYPE html>
<html lang="{{ site.lang }}">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{{ page_title }}</title>
<link rel="stylesheet" href="{{ stylesheet_url }}">
{{ wp_head|safe }}
</head>
<body class="{{ body_class }} wp-site">
{{ admin_bar|safe }}
{{ wp_body_open|safe }}
<div class="wp-site-blocks">
{% block main %}{% endblock %}
</div>
{{ wp_footer|safe }}
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn php_patterns() {
        let (h, d) = php_to_html("<?php\n/**\n * Slug: x\n */\n?>\n<p><?php esc_html_e( 'Hello it\\'s me', 'tt' ); ?></p><img src=\"<?php echo esc_url( get_template_directory_uri() ); ?>/a.png\"><?php printf( esc_html__( 'Made with %s', 'tt' ), '<a href=\"' . esc_url( __( 'https://x.org', 'tt' ) ) . '\">X</a>' ); ?><?php do_thing(); ?>");
        assert!(h.contains("<p>Hello it's me</p>"), "{h}");
        assert!(h.contains(&format!("{THEME_URI}/a.png")));
        assert!(h.contains("Made with <a href=\"https://x.org\">X</a>"), "{h}");
        assert_eq!(d, 1);
    }

    /// A block theme's patterns become editor sections; hidden or half-translated ones don't.
    #[test]
    fn patterns_become_sections() {
        let base = std::env::temp_dir().join(format!("rp-convert-sections-{}", std::process::id()));
        let (src, dest) = (base.join("wp"), base.join("rp"));
        std::fs::create_dir_all(src.join("templates")).unwrap();
        std::fs::create_dir_all(src.join("patterns")).unwrap();
        std::fs::write(src.join("style.css"), "/*\nTheme Name: Blocky\n*/\n").unwrap();
        std::fs::write(src.join("templates/index.html"), "<!-- wp:pattern {\"slug\":\"blocky/hidden\"} /-->").unwrap();
        let pat = |slug: &str, extra: &str, body: &str| format!("<?php\n/**\n * Title: {slug} title\n * Slug: blocky/{slug}\n * Categories: banner\n * Keywords: hero, intro\n{extra} */\n?>\n{body}");
        let img = "<!-- wp:image -->\n<figure class=\"wp-block-image\"><img src=\"<?php echo esc_url( get_template_directory_uri() ); ?>/assets/a.png\" alt=\"\"/></figure>\n<!-- /wp:image -->";
        std::fs::write(src.join("patterns/Banner Hero.php"), pat("hero", "", img)).unwrap();
        std::fs::write(src.join("patterns/hidden.php"), pat("hidden", " * Inserter: no\n", "<!-- wp:spacer /-->")).unwrap();
        std::fs::write(src.join("patterns/odd.php"), pat("odd", "", "<!-- wp:paragraph --><p><?php do_thing(); ?></p><!-- /wp:paragraph -->")).unwrap();
        std::fs::write(src.join("patterns/page.php"), pat("page", "", "<!-- wp:pattern {\"slug\":\"blocky/hero\"} /-->\n<!-- wp:spacer /-->")).unwrap();
        std::fs::write(src.join("patterns/missing.php"), pat("missing", "", "<!-- wp:pattern {\"slug\":\"blocky/nope\"} /-->")).unwrap();
        std::fs::write(src.join("patterns/header.php"), pat("header", " * Block Types: core/template-part/header\n", "<!-- wp:spacer /-->")).unwrap();
        std::fs::create_dir_all(src.join("patterns/more")).unwrap();
        std::fs::write(src.join("patterns/more/page.php"), pat("page2", "", "<!-- wp:spacer /-->")).unwrap();
        let report = convert_theme(&src, &dest, &base).unwrap();
        let hero = std::fs::read_to_string(dest.join("patterns/banner-hero.html")).unwrap();
        let p = crate::patterns::parse("banner-hero", &hero).unwrap();
        assert_eq!((p.title.as_str(), p.keywords.as_str(), p.category.as_str()), ("hero title", "hero, intro", "banner"));
        assert!(p.markup.contains("src=\"{{ theme_uri }}/assets/a.png\""), "{hero}");
        assert!(!dest.join("patterns/hidden.html").exists() && !dest.join("patterns/odd.html").exists() && !dest.join("patterns/header.html").exists());
        let page = std::fs::read_to_string(dest.join("patterns/page.html")).unwrap();
        assert!(!page.contains("wp:pattern") && page.contains("{{ theme_uri }}/assets/a.png") && page.contains("wp:spacer"), "{page}");
        assert!(dest.join("patterns/page-2.html").exists(), "a clashing name is numbered, not overwritten");
        assert!(!dest.join("patterns/missing.html").exists() && report.notes.iter().any(|n| n.contains("blocky/nope")), "{:?}", report.notes);
        assert!(report.notes.iter().any(|n| n.contains("blocky/odd") && n.contains("Sections")), "{:?}", report.notes);
        let (list, skipped) = crate::patterns::read_dir(&dest, "https://ex.test/t", "https://ex.test/", "2026");
        assert!(list.len() == 3 && skipped.is_empty() && list[0].markup.contains("https://ex.test/t/assets/a.png"), "{list:?} {skipped:?}");
        let _ = std::fs::remove_dir_all(base);
    }
}
