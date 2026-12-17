//! Formatting helpers: the Rust side of formatting.php, kses.php and functions.php.

use chrono::{Datelike, NaiveDateTime, Timelike};
use regex::Regex;
use std::sync::LazyLock;

pub fn random_token(len: usize) -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    // A cryptographically secure generator, seeded from the system.
    let mut rng = rand::rng();
    (0..len).map(|_| CHARS[rand::RngExt::random_range(&mut rng, 0..CHARS.len())] as char).collect()
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(data))
}

pub fn hmac_hex(key: &str, data: &str) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes()).unwrap();
    mac.update(data.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn esc_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            _ => out.push(c),
        }
    }
    out
}

/// esc_html that doesn't escape an `&` already starting a valid entity (`&amp;`, `&#39;`,
/// `&rsquo;`), so text that is partly encoded isn't encoded twice. Like WordPress's
/// `_wp_specialchars` with double_encode off.
pub fn esc_html_keep_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for (i, c) in s.char_indices() {
        match c {
            '&' if is_entity_at(&s[i..]) => out.push('&'),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Does `s` (starting with `&`) start with a well-formed entity: `&name;`, `&#123;` or `&#x1F;`?
fn is_entity_at(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 1;
    let numeric = b.get(1) == Some(&b'#');
    let hex = numeric && matches!(b.get(2), Some(b'x' | b'X'));
    if numeric {
        i += if hex { 2 } else { 1 };
    }
    let start = i;
    while i < b.len() && i - start < 32 {
        let ch = b[i];
        let ok = if hex {
            ch.is_ascii_hexdigit()
        } else if numeric {
            ch.is_ascii_digit()
        } else {
            ch.is_ascii_alphanumeric()
        };
        if !ok {
            break;
        }
        i += 1;
    }
    i > start && b.get(i) == Some(&b';') && (numeric || b[start].is_ascii_alphabetic())
}

pub fn esc_attr(s: &str) -> String {
    esc_html(s)
}

/// Keep only safe URL schemes, like esc_url().
pub fn esc_url(s: &str) -> String {
    // Browsers ignore tabs, newlines and control characters inside URLs (java\tscript: runs), so
    // they are removed first; then only known-safe schemes, or no scheme at all, are allowed.
    let t: String = s.chars().filter(|c| !c.is_control() && !c.is_ascii_whitespace()).collect();
    if hidden_scheme(&t) {
        return String::new();
    }
    let end = t.find(['/', '?', '#']).unwrap_or(t.len());
    if let Some(colon) = t[..end].find(':') {
        let scheme = t[..colon].to_ascii_lowercase();
        if !["http", "https", "mailto", "tel", "ftp", "sms"].contains(&scheme.as_str()) {
            return String::new();
        }
    }
    esc_attr(&t)
}

/// An `&` before the path could be an entity a browser decodes into the scheme's colon
/// (`javascript&colon;…`, `javascript&#58;…`) once the URL is printed into an attribute: such
/// addresses are refused outright.
fn hidden_scheme(t: &str) -> bool {
    let end = t.find(['/', '?', '#']).unwrap_or(t.len());
    t[..end].contains('&')
}

/// A URL to store (not escaped for HTML): only http(s), mailto, tel or a relative address; else "".
pub fn esc_url_raw(s: &str) -> String {
    let t: String = s.chars().filter(|c| !c.is_control() && !c.is_ascii_whitespace()).collect();
    if hidden_scheme(&t) {
        return String::new();
    }
    let end = t.find(['/', '?', '#']).unwrap_or(t.len());
    if let Some(colon) = t[..end].find(':') {
        if !["http", "https", "mailto", "tel"].contains(&t[..colon].to_ascii_lowercase().as_str()) {
            return String::new();
        }
    }
    t
}

/// HTML a plugin draws inside an admin form (a meta box): kses plus form controls, still no
/// scripts, event handlers or nested forms.
pub fn kses_form(html: &str) -> String {
    static CLEANER: LazyLock<ammonia::Builder<'static>> = LazyLock::new(|| {
        let mut b = ammonia::Builder::default();
        b.add_tags(["input", "select", "option", "optgroup", "textarea", "label", "fieldset", "legend", "button", "details", "summary", "section", "figure", "figcaption", "output", "datalist"])
            .add_generic_attributes(["class", "id", "style", "title", "role", "hidden"])
            .add_generic_attribute_prefixes(["data-", "aria-"])
            .add_tag_attributes(
                "input",
                [
                    "type",
                    "name",
                    "value",
                    "checked",
                    "placeholder",
                    "min",
                    "max",
                    "step",
                    "required",
                    "maxlength",
                    "minlength",
                    "pattern",
                    "readonly",
                    "disabled",
                    "size",
                    "list",
                    "autocomplete",
                    "multiple",
                    "accept",
                ],
            )
            .add_tag_attributes("select", ["name", "multiple", "required", "disabled", "size"])
            .add_tag_attributes("option", ["value", "selected", "disabled", "label"])
            .add_tag_attributes("optgroup", ["label", "disabled"])
            .add_tag_attributes("textarea", ["name", "rows", "cols", "placeholder", "required", "readonly", "disabled", "maxlength"])
            .add_tag_attributes("label", ["for"])
            .add_tag_attributes("button", ["type", "name", "value", "disabled"])
            .add_tag_attributes("img", ["width", "height", "loading"])
            .add_tag_attributes("a", ["target"])
            .add_tag_attributes("td", ["colspan", "rowspan"])
            .add_tag_attributes("th", ["colspan", "rowspan", "scope"])
            .url_schemes(["http", "https", "mailto", "tel"].into_iter().collect())
            .attribute_filter(|el, attr, value| {
                // No submit-to-elsewhere tricks from inside the editor's form.
                if el == "button" && attr == "type" && value != "button" {
                    return Some("button".into());
                }
                if attr == "style" {
                    // CSS escapes (`u\72l(`) could spell any of these: no backslashes at all.
                    let v = value.to_ascii_lowercase().replace([' ', '\t', '\n'], "");
                    if v.contains('\\') || ["expression(", "url(", "javascript:", "behavior:", "-moz-binding", "@import"].iter().any(|bad| v.contains(bad)) {
                        return None;
                    }
                }
                Some(value.into())
            });
        b
    });
    CLEANER.clean(html).to_string()
}

/// A plugin's admin screen from a plugin without the "admin" permission: kses plus forms and
/// their controls (posting back to this site only), still no scripts or event handlers.
pub fn kses_admin_page(html: &str) -> String {
    static CLEANER: LazyLock<ammonia::Builder<'static>> = LazyLock::new(|| {
        let mut b = ammonia::Builder::default();
        b.add_tags([
            "form",
            "input",
            "select",
            "option",
            "optgroup",
            "textarea",
            "label",
            "fieldset",
            "legend",
            "button",
            "details",
            "summary",
            "section",
            "figure",
            "figcaption",
            "output",
            "datalist",
            "main",
            "nav",
            "header",
            "footer",
        ])
        .add_generic_attributes(["class", "id", "style", "title", "role", "hidden"])
        .add_generic_attribute_prefixes(["data-", "aria-"])
        .add_tag_attributes("form", ["method", "action", "enctype"])
        .add_tag_attributes(
            "input",
            [
                "type",
                "name",
                "value",
                "checked",
                "placeholder",
                "min",
                "max",
                "step",
                "required",
                "maxlength",
                "minlength",
                "pattern",
                "readonly",
                "disabled",
                "size",
                "list",
                "autocomplete",
                "multiple",
                "accept",
            ],
        )
        .add_tag_attributes("select", ["name", "multiple", "required", "disabled", "size"])
        .add_tag_attributes("option", ["value", "selected", "disabled", "label"])
        .add_tag_attributes("optgroup", ["label", "disabled"])
        .add_tag_attributes("textarea", ["name", "rows", "cols", "placeholder", "required", "readonly", "disabled", "maxlength"])
        .add_tag_attributes("label", ["for"])
        .add_tag_attributes("button", ["type", "name", "value", "disabled"])
        .add_tag_attributes("img", ["width", "height", "loading"])
        .add_tag_attributes("a", ["target"])
        .add_tag_attributes("td", ["colspan", "rowspan"])
        .add_tag_attributes("th", ["colspan", "rowspan", "scope"])
        .url_schemes(["http", "https", "mailto", "tel"].into_iter().collect())
        .attribute_filter(|el, attr, value| {
            // Forms post to this site only; no per-button redirects.
            // Browsers trim spaces and control characters and read `\` as `/`: judge it as they do.
            if el == "form" && attr == "action" {
                let v = value.trim_matches(|c: char| c.is_whitespace() || c.is_control());
                let ok = !v.contains(':')
                    && !v.contains('\\')
                    && !v.chars().any(|c| c.is_control())
                    && (v.is_empty() || v.starts_with('?') || v.starts_with('#') || (v.starts_with('/') && !v[1..].starts_with('/')));
                if !ok {
                    return None;
                }
            }
            if matches!(attr, "formaction" | "formtarget") {
                return None;
            }
            if attr == "style" {
                // CSS escapes (`u\72l(`) could spell any of these: no backslashes at all.
                let v = value.to_ascii_lowercase().replace([' ', '\t', '\n'], "");
                if v.contains('\\') || ["expression(", "url(", "javascript:", "behavior:", "-moz-binding", "@import"].iter().any(|bad| v.contains(bad)) {
                    return None;
                }
            }
            Some(value.into())
        });
        b
    });
    CLEANER.clean(html).to_string()
}

pub fn strip_tags(s: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<script.*?</script>|<style.*?</style>|<[^>]*>").unwrap());
    RE.replace_all(s, "").to_string()
}

/// Decode HTML entities: numeric (`&#39;`, `&#x27;`) and the named ones WordPress and editors
/// commonly produce. Unknown names are left as they are. One pass, so `&amp;lt;` becomes `&lt;`.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace()).map(|e| e + 1).filter(|&e| e <= 33 && rest.as_bytes().get(e) == Some(&b';'));
        let decoded = end.and_then(|e| entity_char(&rest[1..e]).map(|c| (c, e)));
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity_char(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let n = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse::<u32>().ok()?,
        };
        return char::from_u32(n).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "hellip" => '…',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "times" => '×',
        "divide" => '÷',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "para" => '¶',
        "laquo" => '«',
        "raquo" => '»',
        "lsaquo" => '‹',
        "rsaquo" => '›',
        "prime" => '′',
        "Prime" => '″',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "plusmn" => '±',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "iexcl" => '¡',
        "iquest" => '¿',
        "shy" => '\u{ad}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "zwj" => '\u{200d}',
        "zwnj" => '\u{200c}',
        "hearts" => '♥',
        "check" => '✓',
        "star" => '☆',
        _ => return None,
    })
}

/// sanitize_title_with_dashes(): lower-case, accents removed, anything else becomes a dash.
pub fn sanitize_title(s: &str) -> String {
    // Entities are characters, not text: "Men&#39;s" is "Men's", which becomes "mens".
    let s = decode_entities(&strip_tags(s));
    let mut out = String::new();
    for c in s.chars() {
        // Apostrophes and quotes vanish (WordPress does the same) instead of splitting the word.
        if matches!(c, '\'' | '’' | '‘' | '"' | '“' | '”' | '`') {
            continue;
        }
        let c = remove_accent(c);
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if c == '_' {
            out.push('_');
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(200).collect()
}

fn remove_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ñ' | 'Ñ' => 'n',
        'ç' | 'Ç' => 'c',
        'ý' | 'ÿ' | 'Ý' => 'y',
        'ß' => 's',
        other => other,
    }
}

/// sanitize_user(): letters, digits, space, `_ . - @`.
pub fn sanitize_user(s: &str) -> String {
    strip_tags(s).chars().filter(|c| c.is_ascii_alphanumeric() || " _.-@".contains(*c)).collect::<String>().trim().to_string()
}

pub fn is_email(s: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^@\s]+@[^@\s]+\.[^@\s]+$").unwrap());
    RE.is_match(s)
}

/// wp_trim_words(): the first `n` words of text with tags removed.
pub fn trim_words(text: &str, n: usize, more: &str) -> String {
    // Tags become spaces so words in neighbouring elements (list items, table cells) stay apart.
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<script.*?</script>|<style.*?</style>|<[^>]*>").unwrap());
    let plain = decode_entities(&TAG.replace_all(text, " "));
    let words: Vec<&str> = plain.split_whitespace().collect();
    if words.len() > n {
        format!("{}{}", words[..n].join(" "), more)
    } else {
        words.join(" ")
    }
}

/// wpautop(): turn double line breaks into paragraphs and single ones into <br />.
pub fn wpautop(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    const BLOCKS: &str = "table|thead|tfoot|caption|col|colgroup|tbody|tr|td|th|div|dl|dd|dt|ul|ol|li|pre|form|map|area|blockquote|address|math|style|p|h[1-6]|hr|fieldset|legend|section|article|aside|hgroup|header|footer|nav|figure|figcaption|details|menu|summary|script|iframe|video|audio|picture|svg";
    static OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)(<(?:{BLOCKS})[\s/>])")).unwrap());
    static CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)(</(?:{BLOCKS})>)")).unwrap());
    static PRE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<pre[\s>].*?</pre>").unwrap());
    static STARTS_BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^</?(?:{BLOCKS})[\s/>]")).unwrap());

    // Protect <pre> blocks from line-break handling.
    let mut pres = Vec::new();
    let text = PRE
        .replace_all(&text.replace("\r\n", "\n"), |c: &regex::Captures| {
            pres.push(c[0].to_string());
            format!("<pre wp-pre-tag-{}></pre>", pres.len() - 1)
        })
        .to_string();
    let text = OPEN.replace_all(&text, "\n\n$1");
    let text = CLOSE.replace_all(&text, "$1\n\n");
    static MULTI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n").unwrap());
    let mut out = String::new();
    for chunk in MULTI.split(&text) {
        let chunk = chunk.trim();
        if chunk.is_empty() {
            continue;
        }
        if STARTS_BLOCK.is_match(chunk) {
            out.push_str(chunk);
        } else {
            out.push_str("<p>");
            out.push_str(&chunk.replace('\n', "<br />\n"));
            out.push_str("</p>");
        }
        out.push('\n');
    }
    for (i, p) in pres.iter().enumerate() {
        out = out.replace(&format!("<pre wp-pre-tag-{i}></pre>"), p);
    }
    out
}

/// A light wptexturize(): typographic dashes, ellipses and quotes outside tags.
pub fn wptexturize(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut last = 0;
    // The regex crate has no back-references, so match tags generically.
    static SIMPLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<pre[\s>].*?</pre>|<code[\s>].*?</code>|<script[\s>].*?</script>|<style[\s>].*?</style>|<[^>]*>|\[[^\]]*\]").unwrap());
    for m in SIMPLE.find_iter(text) {
        texturize_into(&mut out, &text[last..m.start()]);
        out.push_str(m.as_str());
        last = m.end();
    }
    texturize_into(&mut out, &text[last..]);
    out
}

/// Dashes, ellipses and curly quotes in a run of text (no tags). Text with none of them is
/// copied as it is.
fn texturize_into(out: &mut String, s: &str) {
    let dashes = s.contains("--") || s.contains("...");
    if !dashes && !s.contains(['\'', '"']) {
        out.push_str(s);
        return;
    }
    let s = if dashes { std::borrow::Cow::Owned(s.replace("---", "—").replace(" -- ", " — ").replace("--", "–").replace("...", "…")) } else { std::borrow::Cow::Borrowed(s) };
    let mut prev = ' ';
    for (i, c) in s.chars().enumerate() {
        match c {
            '\'' if prev.is_alphanumeric() => out.push('’'),
            '\'' => out.push('‘'),
            '"' if prev.is_whitespace() || prev == '(' || i == 0 => out.push('“'),
            '"' => out.push('”'),
            _ => out.push(c),
        }
        prev = c;
    }
}

/// A small kses: remove scripts, event handlers and dangerous URLs for users without
/// the `unfiltered_html` capability.
pub fn kses(html: &str) -> String {
    // An allow-list sanitizer that parses HTML like a browser does (no regex blocklist): only the
    // tags and attributes below survive, URLs must be http(s), mailto, tel or relative, and
    // event handlers, scripts, SVG/MathML and javascript: links never get through. HTML comments
    // stay, because block markup (<!-- wp:paragraph -->) lives in them.
    static CLEANER: LazyLock<ammonia::Builder<'static>> = LazyLock::new(|| {
        let mut b = ammonia::Builder::default();
        b.add_tags(["audio", "video", "source", "track", "picture", "figure", "figcaption", "section", "main", "address", "cite", "details", "summary", "mark", "time"])
            .add_generic_attributes(["class", "id", "style", "title", "lang", "dir", "role"])
            .add_generic_attribute_prefixes(["data-", "aria-"])
            .add_tag_attributes("a", ["target", "rel", "download"])
            .add_tag_attributes("img", ["srcset", "sizes", "loading", "decoding", "width", "height"])
            .add_tag_attributes("source", ["src", "srcset", "sizes", "type", "media"])
            .add_tag_attributes("track", ["src", "kind", "srclang", "label", "default"])
            .add_tag_attributes("audio", ["src", "controls", "loop", "muted", "preload"])
            .add_tag_attributes("video", ["src", "controls", "loop", "muted", "preload", "poster", "width", "height", "playsinline"])
            .add_tag_attributes("time", ["datetime"])
            .add_tag_attributes("ol", ["start", "reversed", "type"])
            .add_tag_attributes("td", ["colspan", "rowspan"])
            .add_tag_attributes("th", ["colspan", "rowspan", "scope"])
            .url_schemes(["http", "https", "mailto", "tel"].into_iter().collect())
            .link_rel(None)
            .strip_comments(false)
            .attribute_filter(|_, attr, value| {
                if attr == "style" {
                    // CSS escapes (`u\72l(`) could spell any of these: no backslashes at all.
                    let v = value.to_ascii_lowercase().replace([' ', '\t', '\n'], "");
                    if v.contains('\\') || ["expression(", "url(", "javascript:", "behavior:", "-moz-binding", "@import"].iter().any(|bad| v.contains(bad)) {
                        return None;
                    }
                }
                Some(value.into())
            });
        b
    });
    CLEANER.clean(html).to_string()
}

/// Titles and names: no tags, and `<`, `>` and quotes stay escaped, so the result is safe even
/// where a theme prints it unescaped (`|safe`, attributes). Only `&amp;` is turned back into `&`,
/// which can't start a tag or close an attribute.
pub fn kses_title(text: &str) -> String {
    // Quotes stay encoded: themes print titles into attributes, single-quoted ones too. Slugs and
    // plain-text contexts decode them (sanitize_title, plain_text).
    ammonia::Builder::empty().clean(text).to_string().replace("&amp;", "&").replace('"', "&quot;").replace('\'', "&#39;")
}

pub fn now_local(gmt_offset_hours: f64) -> NaiveDateTime {
    let utc = chrono::Utc::now().naive_utc();
    utc + chrono::Duration::seconds((gmt_offset_hours * 3600.0) as i64)
}

pub fn now_gmt() -> NaiveDateTime {
    chrono::Utc::now().naive_utc()
}

pub const MYSQL_FMT: &str = "%Y-%m-%d %H:%M:%S";

pub fn mysql(dt: &NaiveDateTime) -> String {
    dt.format(MYSQL_FMT).to_string()
}

pub fn parse_mysql(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, MYSQL_FMT)
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
        .or_else(|_| NaiveDateTime::parse_from_str(&format!("{s}:00"), "%Y-%m-%dT%H:%M:%S"))
        .ok()
}

/// ISO-8601 as the REST API prints dates (no timezone).
pub fn rest_date(s: &str) -> String {
    parse_mysql(s).map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string()).unwrap_or_default()
}

/// mysql2date(): format a date with PHP's date() letters.
pub fn php_date(format: &str, dt: &NaiveDateTime) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    let mut out = String::new();
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        let wd = dt.weekday().num_days_from_sunday() as usize;
        match c {
            'd' => out.push_str(&format!("{:02}", dt.day())),
            'D' => out.push_str(&DAYS[wd][..3]),
            'j' => out.push_str(&dt.day().to_string()),
            'l' => out.push_str(DAYS[wd]),
            'N' => out.push_str(&dt.weekday().number_from_monday().to_string()),
            'S' => out.push_str(match dt.day() {
                1 | 21 | 31 => "st",
                2 | 22 => "nd",
                3 | 23 => "rd",
                _ => "th",
            }),
            'w' => out.push_str(&wd.to_string()),
            'z' => out.push_str(&(dt.ordinal0()).to_string()),
            'W' => out.push_str(&format!("{:02}", dt.iso_week().week())),
            'F' => out.push_str(MONTHS[dt.month0() as usize]),
            'M' => out.push_str(&MONTHS[dt.month0() as usize][..3]),
            'm' => out.push_str(&format!("{:02}", dt.month())),
            'n' => out.push_str(&dt.month().to_string()),
            't' => {
                let next = if dt.month() == 12 { chrono::NaiveDate::from_ymd_opt(dt.year() + 1, 1, 1) } else { chrono::NaiveDate::from_ymd_opt(dt.year(), dt.month() + 1, 1) };
                out.push_str(&next.map(|n| n.pred_opt().unwrap().day()).unwrap_or(30).to_string())
            }
            'L' => out.push_str(if chrono::NaiveDate::from_ymd_opt(dt.year(), 2, 29).is_some() { "1" } else { "0" }),
            'Y' | 'o' => out.push_str(&dt.year().to_string()),
            'y' => out.push_str(&format!("{:02}", dt.year() % 100)),
            'a' => out.push_str(if dt.hour() < 12 { "am" } else { "pm" }),
            'A' => out.push_str(if dt.hour() < 12 { "AM" } else { "PM" }),
            'g' => out.push_str(&((dt.hour() + 11) % 12 + 1).to_string()),
            'G' => out.push_str(&dt.hour().to_string()),
            'h' => out.push_str(&format!("{:02}", (dt.hour() + 11) % 12 + 1)),
            'H' => out.push_str(&format!("{:02}", dt.hour())),
            'i' => out.push_str(&format!("{:02}", dt.minute())),
            's' => out.push_str(&format!("{:02}", dt.second())),
            'U' => out.push_str(&dt.and_utc().timestamp().to_string()),
            'c' => out.push_str(&dt.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()),
            'r' => out.push_str(&dt.format("%a, %d %b %Y %H:%M:%S +0000").to_string()),
            'e' | 'T' => out.push_str("UTC"),
            'P' => out.push_str("+00:00"),
            'O' => out.push_str("+0000"),
            '\\' => {
                if let Some(n) = chars.next() {
                    out.push(n)
                }
            }
            other => out.push(other),
        }
    }
    out
}

pub fn url_encode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

pub fn url_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(&s.replace('+', " ")).decode_utf8_lossy().to_string()
}

/// add_query_arg() for a single key.
pub fn add_query_arg(url: &str, key: &str, value: &str) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}{}={}", url_encode(key), url_encode(value))
}

pub fn size_format(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MB", bytes as f64 / (1u64 << 20) as f64)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// get_avatar_url() without a remote service: a deterministic colour per email.
pub fn avatar_color(email: &str) -> String {
    // Keyed with the site's secret: a plain hash would let anyone confirm a guessed email.
    let key = crate::ai::app_ref().map(|a| a.cfg.secret_key.clone()).unwrap_or_default();
    let h = hmac_hex(&key, &format!("avatar|{}", email.trim().to_lowercase()));
    format!("#{}", &h[..6])
}

/// Truthiness the way PHP sees `true`, `1`, `"1"`.
pub fn truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        serde_json::Value::String(s) => !s.is_empty() && s != "0",
        serde_json::Value::Null => false,
        _ => true,
    }
}

/// maybe_serialize(): write structured data the way PHP's serialize() does, so a database
/// shared with PHP WordPress stays readable by both.
pub fn php_serialize(v: &serde_json::Value) -> String {
    use serde_json::Value;
    fn key(k: &str) -> String {
        // PHP turns integer-like array keys into integers.
        match k.parse::<i64>() {
            Ok(i) if i.to_string() == k => format!("i:{i};"),
            _ => format!("s:{}:\"{}\";", k.len(), k),
        }
    }
    match v {
        Value::Null => "N;".into(),
        Value::Bool(b) => format!("b:{};", *b as u8),
        Value::Number(n) => match n.as_i64() {
            Some(i) => format!("i:{i};"),
            None => format!("d:{};", n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => format!("s:{}:\"{}\";", s.len(), s),
        Value::Array(a) => format!("a:{}:{{{}}}", a.len(), a.iter().enumerate().map(|(i, x)| format!("i:{i};{}", php_serialize(x))).collect::<String>()),
        Value::Object(m) => format!("a:{}:{{{}}}", m.len(), m.iter().map(|(k, x)| format!("{}{}", key(k), php_serialize(x))).collect::<String>()),
    }
}

/// maybe_unserialize(): read a stored value that is JSON (RustPress) or PHP-serialized (an
/// existing WordPress database: roles, capabilities, sticky posts…) into JSON.
pub fn maybe_unserialize(s: &str) -> serde_json::Value {
    let t = s.trim();
    if t.is_empty() {
        return serde_json::Value::Null;
    }
    if let Ok(v) = serde_json::from_str(t) {
        return v;
    }
    let bytes = t.as_bytes();
    let mut pos = 0;
    php_value(bytes, &mut pos, 0).unwrap_or_else(|| serde_json::Value::String(s.to_string()))
}

/// Values nest at most this deep: a deeper one (crafted, from an import or an old database) is
/// treated as plain text instead of overflowing the stack and taking the whole server down.
const PHP_MAX_DEPTH: usize = 64;

fn php_value(b: &[u8], pos: &mut usize, depth: usize) -> Option<serde_json::Value> {
    use serde_json::{Map, Value};
    if depth > PHP_MAX_DEPTH {
        return None;
    }
    // A value cut short (truncated in the database, a hand-edited option) has no terminator, or
    // leaves `pos` past the end: that is "not serialized", never a slice out of range.
    let read_until = |b: &[u8], pos: &mut usize, end: u8| -> Option<String> {
        let rest = b.get(*pos..)?;
        let n = rest.iter().position(|&c| c == end)?;
        *pos += n + 1;
        Some(String::from_utf8_lossy(&rest[..n]).into_owned())
    };
    let kind = *b.get(*pos)?;
    *pos += 2; // "x:"
    match kind {
        // "N;" has no ":", so the two bytes just skipped were "N;" itself.
        b'N' => Some(Value::Null),
        b'b' => Some(Value::Bool(read_until(b, pos, b';')? == "1")),
        b'i' => Some(serde_json::json!(read_until(b, pos, b';')?.parse::<i64>().ok()?)),
        b'd' => Some(serde_json::json!(read_until(b, pos, b';')?.parse::<f64>().ok()?)),
        b's' => {
            let len: usize = read_until(b, pos, b':')?.parse().ok()?;
            *pos += 1; // opening quote
            let end = pos.checked_add(len)?;
            let s = String::from_utf8_lossy(b.get(*pos..end)?).to_string();
            *pos = end.checked_add(2)?; // closing quote and ;
            Some(Value::String(s))
        }
        b'a' | b'O' => {
            if kind == b'O' {
                let _class_len = read_until(b, pos, b':')?;
                let _class = read_until(b, pos, b':')?;
            }
            let n: usize = read_until(b, pos, b':')?.parse().ok()?;
            // Each element takes at least 4 bytes, so a count beyond that is a lie.
            if n > b.len() / 4 {
                return None;
            }
            *pos += 1; // {
            let mut map = Map::new();
            let mut is_list = true;
            for i in 0..n {
                let k = php_value(b, pos, depth + 1)?;
                let v = php_value(b, pos, depth + 1)?;
                let key = match &k {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                if key != i.to_string() {
                    is_list = false;
                }
                map.insert(key, v);
            }
            *pos += 1; // }
            if is_list && kind == b'a' && n > 0 {
                Some(Value::Array(map.into_iter().map(|(_, v)| v).collect()))
            } else if n == 0 {
                Some(Value::Array(vec![]))
            } else {
                Some(Value::Object(map))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod admin_page_tests {
    #[test]
    fn plugin_admin_html_cleaned() {
        let h = super::kses_admin_page(
            r#"<form method="post" action="https://evil.test/"><input name="a" onfocus="x()"><button formaction="//evil">Go</button></form><script>steal()</script><img src=x onerror=alert(1)>"#,
        );
        assert!(h.contains("<form method=\"post\">") && h.contains("<input name=\"a\">") && !h.contains("script") && !h.contains("onerror") && !h.contains("evil"), "{h}");
        assert!(super::kses_admin_page(r#"<form action="?page=x"></form>"#).contains("action=\"?page=x\""));
        for bad in [" //evil.test/x", "\t//evil.test/x", "/\\evil.test/", "/\\/evil.test"] {
            let h = super::kses_admin_page(&format!("<form action=\"{bad}\"></form>"));
            assert!(!h.contains("evil"), "{bad:?}: {h}");
        }
        assert_eq!(super::script_safe("a</SCRIPT>b<!--c"), "a<\\/SCRIPT>b<\\!--c");
    }
}

#[cfg(test)]
mod entity_tests {
    #[test]
    fn entities_and_slugs() {
        use super::*;
        assert_eq!(decode_entities("Men&#39;s &amp; Women&#x27;s &rsquo;x&rsquo; &bogus; a&b &lt;b&gt;"), "Men's & Women's ’x’ &bogus; a&b <b>");
        assert_eq!(decode_entities("&amp;lt;"), "&lt;");
        assert_eq!(esc_url("javascript&colon;alert(1)"), "");
        assert_eq!(esc_url_raw("javascript&#58;alert(1)"), "");
        assert_eq!(esc_url_raw("https://x.test/?a=1&b=2"), "https://x.test/?a=1&b=2");
        assert_eq!(sanitize_title("Men&#39;s Perfume"), "mens-perfume");
        assert_eq!(sanitize_title("Women’s Perfume"), "womens-perfume");
        assert_eq!(sanitize_title("Salt &amp; Pepper"), "salt-pepper");
        assert_eq!(esc_html_keep_entities("Men&#39;s & <b> &amp; &x &#x2F; \"q\" '"), "Men&#39;s &amp; &lt;b&gt; &amp; &amp;x &#x2F; &quot;q&quot; &#39;");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn php_null_inside_array() {
        let v = serde_json::json!([{"a": null, "b": "“x”"}, {"a": 1}]);
        assert_eq!(maybe_unserialize(&php_serialize(&v)), v);
        assert_eq!(maybe_unserialize("a:2:{i:0;N;i:1;s:1:\"x\";}"), serde_json::json!([null, "x"]));
    }

    #[test]
    fn php_serialized() {
        let v = maybe_unserialize(r#"a:1:{s:13:"administrator";b:1;}"#);
        assert_eq!(v["administrator"], serde_json::json!(true));
        let v = maybe_unserialize(r#"a:2:{i:0;s:19:"akismet/akismet.php";i:1;s:9:"hello.php";}"#);
        assert_eq!(v, serde_json::json!(["akismet/akismet.php", "hello.php"]));
        assert_eq!(maybe_unserialize("a:0:{}"), serde_json::json!([]));
        assert_eq!(maybe_unserialize("[1,2]"), serde_json::json!([1, 2]));
    }
    #[test]
    fn titles() {
        assert_eq!(sanitize_title("Hello World!"), "hello-world");
        assert_eq!(sanitize_title("Ça va – très bien"), "ca-va-tres-bien");
    }
    #[test]
    fn autop() {
        let out = wpautop("one\ntwo\n\nthree");
        assert_eq!(out, "<p>one<br />\ntwo</p>\n<p>three</p>\n");
        assert!(wpautop("<h2>T</h2>\n\ntext").starts_with("<h2>T</h2>"));
    }
    #[test]
    fn dates() {
        let d = parse_mysql("2026-11-03 14:05:09").unwrap();
        assert_eq!(php_date("F j, Y g:i a", &d), "November 3, 2026 2:05 pm");
        assert_eq!(php_date("jS \\o\\f M", &d), "3rd of Nov");
    }
}

#[cfg(test)]
mod kses_tests {
    #[test]
    fn strips_every_script_vector() {
        for bad in [
            "<svg/onload=alert(1)>",
            "<img src=\"x\"/onerror=alert(1)>",
            "<scr<script>ipt>alert(1)</script>",
            "<a href=\"&#106;avascript:alert(1)\">x</a>",
            "<a href=\"JaVaScRiPt:alert(1)\">x</a>",
            "<svg><a xlink:href=\"javascript:alert(1)\">x</a></svg>",
            "<form><button formaction=\"javascript:alert(1)\">x</button></form>",
            "<math><mi xlink:href=\"javascript:alert(1)\">x</mi></math>",
            "<iframe src=\"https://evil\"></iframe>",
            "<p style=\"background:url(javascript:alert(1))\">x</p>",
            "<div onclick=\"alert(1)\">x</div>",
        ] {
            let out = super::kses(bad).to_lowercase();
            assert!(
                !out.contains("javascript")
                    && !out.contains("onload")
                    && !out.contains("onerror")
                    && !out.contains("onclick")
                    && !out.contains("<script")
                    && !out.contains("<svg")
                    && !out.contains("<iframe")
                    && !out.contains("formaction"),
                "{bad} -> {out}"
            );
        }
    }

    #[test]
    fn keeps_normal_content_and_blocks() {
        let html = "<!-- wp:paragraph --><p class=\"has-text\" style=\"color:red\">Hi <a href=\"/about\" target=\"_blank\" rel=\"nofollow\">there</a> &amp; <strong>you</strong></p><!-- /wp:paragraph --><figure><img src=\"https://x/a.jpg\" alt=\"A\" srcset=\"a.jpg 1x\"><figcaption>Cap</figcaption></figure>";
        let out = super::kses(html);
        for keep in ["<!-- wp:paragraph -->", "style=\"color:red\"", "href=\"/about\"", "rel=\"nofollow\"", "srcset=", "<figcaption>", "&amp;"] {
            assert!(out.contains(keep), "lost {keep}: {out}");
        }
        assert_eq!(super::kses_title("A & B <script>x</script>"), "A & B ");
        // Encoded markup must not turn back into tags, and quotes can't break out of attributes.
        for bad in ["&lt;img src=x onerror=alert(1)&gt;", "x\" onerror=\"alert(1)", "&amp;lt;script&amp;gt;"] {
            let t = super::kses_title(bad);
            assert!(!t.contains('<') && !t.contains('"'), "{bad} -> {t}");
        }
    }
}

#[cfg(test)]
mod url_tests {
    #[test]
    fn refuses_script_urls() {
        for bad in ["javascript:alert(1)", "java\tscript:alert(1)", "\u{1}javascript:x", " JaVaScRiPt:x", "java\nscript:x", "data:text/html,x", "vbscript:x"] {
            assert_eq!(super::esc_url(bad), "", "{bad:?}");
        }
        // An encoded scheme stays encoded (the & is escaped), so a browser never decodes it.
        assert!(!super::esc_url("&#106;avascript:x").contains("&#"));
        assert_eq!(super::esc_url("https://example.com/a?b=c"), "https://example.com/a?b=c");
        assert_eq!(super::esc_url("/about/"), "/about/");
        assert_eq!(super::esc_url("mailto:a@b.co"), "mailto:a@b.co");
        assert_eq!(super::esc_url("page?x=a:b"), "page?x=a:b");
    }
}

/// Whether an address is on the public internet (not loopback, private, link-local, CGNAT,
/// multicast, reserved or unspecified), for outgoing requests to addresses someone else chose.
pub fn is_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_broadcast()
                || v.is_unspecified()
                || v.is_multicast()
                || v.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || o[0] >= 240
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19)))
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let s = v.segments();
            // Forms that carry an IPv4 address: NAT64 (64:ff9b::/96 and 64:ff9b:1::/48), 6to4
            // (2002::/16) and the old IPv4-compatible ::a.b.c.d.
            let embedded = |hi: u16, lo: u16| std::net::Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
            // NAT64 is refused outright: the gateway may reach the server's own network.
            if s[0] == 0x64 && s[1] == 0xff9b {
                return false;
            }
            if s[0] == 0x2002 {
                return is_public_ip(IpAddr::V4(embedded(s[1], s[2])));
            }
            if s[..6] == [0, 0, 0, 0, 0, 0] && (s[6] != 0 || s[7] > 1) {
                return false;
            }
            !(v.is_loopback() || v.is_unspecified() || v.is_multicast() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 || (s[0] == 0x2001 && s[1] == 0x0db8))
        }
    }
}

/// The settings every outgoing HTTP client starts from:
/// - never a proxy from the environment (under CGI a request's `Proxy:` header arrives as
///   HTTP_PROXY: "httpoxy");
/// - 4 redirects followed, 30 s to connect, and idle connections kept (100, 1 per host), as
///   RustPress always had.
pub fn http_config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder().proxy(None).max_redirects(4).timeout_connect(Some(std::time::Duration::from_secs(30))).max_idle_connections(100).max_idle_connections_per_host(1)
}

/// An HTTP client for addresses RustPress itself chose (GitHub releases, a service it
/// started): `timeout_secs` for the whole request, the body included.
pub fn http_agent(timeout_secs: u64) -> ureq::Agent {
    http_config().timeout_global(Some(std::time::Duration::from_secs(timeout_secs))).build().new_agent()
}

/// An HTTP client that only connects to public addresses: the check happens when each
/// connection (redirects included) resolves its host, so DNS tricks can't reach the server's
/// own network.
pub fn public_http(timeout_secs: u64) -> ureq::Agent {
    public_http_with(timeout_secs, 4)
}

/// The same, following at most `redirects` redirects (0 for calls that carry credentials, so a
/// redirect can't hand them to another host: the 3xx answer comes back as it is).
pub fn public_http_with(timeout_secs: u64, redirects: u32) -> ureq::Agent {
    guarded_http(http_config().timeout_global(Some(std::time::Duration::from_secs(timeout_secs))).max_redirects(redirects).build(), is_public_ip)
}

fn guarded_http(config: ureq::config::Config, allow: fn(std::net::IpAddr) -> bool) -> ureq::Agent {
    ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), GuardedResolver { inner: Default::default(), allow })
}

/// Resolves as usual, then keeps only the addresses `allow` accepts. ureq resolves through this
/// for every connection it opens (each redirect hop too) and connects only to what it returns.
#[derive(Debug)]
struct GuardedResolver {
    inner: ureq::unversioned::resolver::DefaultResolver,
    allow: fn(std::net::IpAddr) -> bool,
}

impl ureq::unversioned::resolver::Resolver for GuardedResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let all = self.inner.resolve(uri, config, timeout)?;
        let mut kept = self.empty();
        for a in all.iter().filter(|a| (self.allow)(a.ip())) {
            kept.push(*a);
        }
        if kept.is_empty() {
            return Err(ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "that address is on a private or local network")));
        }
        Ok(kept)
    }
}

/// A response's media type without parameters, `text/plain` when it names none.
pub fn content_type(resp: &ureq::http::Response<ureq::Body>) -> String {
    header(resp, "content-type").map(|h| h.split(';').next().unwrap_or("").trim().to_string()).unwrap_or_else(|| "text/plain".into())
}

/// A response header's first value, when it is plain text.
pub fn header<'a>(resp: &'a ureq::http::Response<ureq::Body>, name: &str) -> Option<&'a str> {
    resp.headers().get(name).and_then(|v| v.to_str().ok())
}

/// What went wrong with a request, without the address (addresses can hold keys).
pub fn http_error(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("it answered {code}"),
        ureq::Error::BadUri(_) => "the address isn't valid".into(),
        ureq::Error::RequireHttpsOnly(_) => "the address must use https".into(),
        e => e.to_string(),
    }
}

/// For tests: an HTTP server on `ip` answering request number n (with its head, the request
/// line and headers) with `reply(n, head)`. Returns its port and how many requests it got.
#[cfg(test)]
pub(crate) fn test_server(ip: &str, reply: impl Fn(usize, &str) -> String + Send + 'static) -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind((ip, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let h = hits.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let n = h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let mut got = Vec::new();
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(k) => got.extend_from_slice(&buf[..k]),
                }
            }
            let _ = s.write_all(reply(n, &String::from_utf8_lossy(&got)).as_bytes());
        }
    });
    (port, hits)
}

#[cfg(test)]
mod net_tests {
    use super::test_server as serve;
    use std::net::{IpAddr, TcpListener};
    use std::sync::atomic::Ordering;

    #[test]
    fn private_addresses_are_not_public() {
        for ip in ["127.0.0.1", "10.0.0.5", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1"] {
            assert!(!super::is_public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "2606:4700::1111"] {
            assert!(super::is_public_ip(ip.parse().unwrap()), "{ip}");
        }
        assert!(super::public_http(5).get("http://127.0.0.1:9/").call().is_err());
    }

    /// Refused by the resolver check itself (not a failed connection).
    fn refused(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> bool {
        matches!(r, Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied)
    }

    #[test]
    fn public_http_refuses_local_and_private_hosts() {
        let agent = super::public_http(5);
        // 2130706433 and 0x7f.1 are 127.0.0.1 written as one number and in hex.
        for url in [
            "http://127.0.0.1/",
            "http://localhost/",
            "http://10.1.2.3/",
            "http://192.168.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://0.0.0.0/",
            "http://2130706433/",
            "http://0x7f.1/",
            "https://127.0.0.1/",
        ] {
            assert!(refused(agent.get(url).call()), "{url}");
        }
        assert!(refused(super::public_http_with(5, 0).post("http://172.16.0.1/").send("x")));
    }

    #[test]
    fn clients_ignore_proxies_from_the_environment() {
        for agent in [super::public_http(5), super::public_http_with(5, 0), super::http_agent(5)] {
            assert!(agent.config().proxy().is_none());
            assert!(agent.config().http_status_as_error());
            assert_eq!(agent.config().timeouts().global, Some(std::time::Duration::from_secs(5)));
        }
        assert_eq!(super::public_http(5).config().max_redirects(), 4);
        assert_eq!(super::public_http_with(5, 0).config().max_redirects(), 0);
        assert_eq!(super::http_agent(5).config().max_redirects(), 4);
    }

    fn redirect_to(to: String) -> impl Fn(usize, &str) -> String + Send + 'static {
        move |_, _| format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    /// Only 127.0.0.1 passes here, so a server on it stands in for a public site and 127.0.0.2
    /// for the private network behind it.
    fn only_127_0_0_1(ip: IpAddr) -> bool {
        ip == IpAddr::from([127, 0, 0, 1])
    }

    fn test_agent(redirects: u32) -> ureq::Agent {
        super::guarded_http(super::http_config().timeout_global(Some(std::time::Duration::from_secs(5))).max_redirects(redirects).build(), only_127_0_0_1)
    }

    #[test]
    fn redirect_to_a_private_address_is_refused() {
        // The private target exists and would answer, so only the resolver check stops the hop.
        let Ok(probe) = TcpListener::bind(("127.0.0.2", 0)) else { return }; // no 127.0.0.2 on this system
        drop(probe);
        let (inner, inner_hits) = serve("127.0.0.2", |_, _| "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nsecret".into());
        let (outer, outer_hits) = serve("127.0.0.1", redirect_to(format!("http://127.0.0.2:{inner}/")));
        assert!(refused(test_agent(4).get(&format!("http://127.0.0.1:{outer}/")).call()));
        assert_eq!(outer_hits.load(Ordering::SeqCst), 1, "the first hop was made");
        assert_eq!(inner_hits.load(Ordering::SeqCst), 0, "the private address was never reached");
    }

    #[test]
    fn redirects_are_followed_up_to_the_limit() {
        let (ok, _) = serve("127.0.0.1", |_, _| "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi".into());
        let (hop, _) = serve("127.0.0.1", redirect_to(format!("http://127.0.0.1:{ok}/")));
        let mut resp = test_agent(4).get(&format!("http://127.0.0.1:{hop}/")).call().unwrap();
        assert_eq!(resp.body_mut().read_to_string().unwrap(), "hi");
        // With no redirects allowed, the 3xx answer itself comes back.
        let resp = test_agent(0).get(&format!("http://127.0.0.1:{hop}/")).call().unwrap();
        assert_eq!(resp.status(), 302);
        assert_eq!(super::header(&resp, "location"), Some(format!("http://127.0.0.1:{ok}/").as_str()));
        // A redirect loop stops with an error after 4 redirects (5 requests).
        let (looped, hits) = serve("127.0.0.1", redirect_to("/again".into()));
        assert!(matches!(test_agent(4).get(&format!("http://127.0.0.1:{looped}/")).call(), Err(ureq::Error::TooManyRedirects)));
        assert_eq!(hits.load(Ordering::SeqCst), 5);
    }

    #[test]
    fn error_statuses_are_errors_and_bodies_are_capped() {
        let big = (10 << 20) + 1;
        let (p, _) = serve("127.0.0.1", move |n, _| {
            if n == 0 {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope".into()
            } else {
                format!("HTTP/1.1 200 OK\r\nContent-Length: {big}\r\nConnection: close\r\n\r\n{}", "a".repeat(big))
            }
        });
        let agent = test_agent(4);
        assert!(matches!(agent.get(&format!("http://127.0.0.1:{p}/")).call(), Err(ureq::Error::StatusCode(404))));
        let mut resp = agent.get(&format!("http://127.0.0.1:{p}/")).call().unwrap();
        assert_eq!(super::content_type(&resp), "text/plain");
        assert!(resp.body_mut().read_to_string().is_err(), "more than 10 MB is refused");
    }
}

#[cfg(test)]
mod unserialize_tests {
    #[test]
    fn deep_or_lying_values_dont_crash() {
        let deep = "a:1:{i:0;".repeat(20_000) + &"}".repeat(20_000);
        let v = super::maybe_unserialize(&deep);
        assert!(v.is_string());
        assert!(super::maybe_unserialize("a:999999999999:{}").is_string());
        assert!(super::maybe_unserialize("s:18446744073709551615:\"x\";").is_string());
        assert_eq!(super::maybe_unserialize("a:1:{i:0;s:1:\"x\";}"), serde_json::json!(["x"]));
    }

    /// Issue #41: a value cut short ("b:1", "a:1:{s:3:\"abc\"") left the parser past the end and
    /// sliced out of range, panicking the request. Every prefix of a real value must be safe.
    #[test]
    fn truncated_values_dont_panic() {
        let full = r#"a:3:{s:13:"administrator";b:1;i:7;d:1.5;s:4:"list";a:2:{i:0;N;i:1;O:8:"stdClass":1:{s:1:"k";i:2;}}}"#;
        assert!(super::maybe_unserialize(full).is_object());
        for end in 1..full.len() {
            let _ = super::maybe_unserialize(&full[..end]);
        }
        for s in ["b", "b:", "b:1", "i:5", "s:3:", "s:3:\"ab", "a:1:{s:3:\"abc\"", "O:8:\"stdC", "a:1:{i:0;i:1"] {
            assert!(super::maybe_unserialize(s).is_string(), "{s}");
        }
    }
}

/// Constant-time comparison for secrets (MACs, nonces, keys).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A `Name: value` field in a file header (style.css, a plugin's PHP file), like WordPress's
/// get_file_data(): case-insensitive, after leading spaces, `*`, `/`, `#` or `@`. A plain scan,
/// no regex, because it runs for every installed theme on every page.
pub fn header_field(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let l = line.trim_start_matches([' ', '\t', '/', '*', '#', '@']);
        if l.len() > name.len() && l.as_bytes()[name.len()] == b':' && l[..name.len()].eq_ignore_ascii_case(name) {
            return Some(l[name.len() + 1..].trim().to_string());
        }
    }
    None
}

/// Whether `ip` is in a `trusted_proxies` list: exact addresses (`127.0.0.1`), ranges
/// (`10.0.0.0/8`, `fd00::/8`), or `private` (loopback and private networks: what platforms like
/// Render, Railway, Fly.io and DigitalOcean put their load balancers on).
pub fn ip_trusted(list: &[String], ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    let ip = ip.to_canonical();
    list.iter().any(|entry| {
        let e = entry.trim();
        if e.eq_ignore_ascii_case("private") {
            return match ip {
                IpAddr::V4(v) => v.is_loopback() || v.is_private() || (v.octets()[0] == 100 && (v.octets()[1] & 0xc0) == 64), // + 100.64/10
                IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00,
            };
        }
        match e.split_once('/') {
            None => e.parse::<IpAddr>().is_ok_and(|t| t.to_canonical() == ip),
            Some((net, bits)) => {
                let (Ok(net), Ok(bits)) = (net.parse::<IpAddr>(), bits.parse::<u32>()) else { return false };
                match (net, ip) {
                    (IpAddr::V4(n), IpAddr::V4(a)) if bits <= 32 => {
                        let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
                        u32::from(n) & mask == u32::from(a) & mask
                    }
                    (IpAddr::V6(n), IpAddr::V6(a)) if bits <= 128 => {
                        let mask = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
                        u128::from(n) & mask == u128::from(a) & mask
                    }
                    _ => false,
                }
            }
        }
    })
}

#[cfg(test)]
mod ip_tests {
    #[test]
    fn trusted_ranges() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ip = |s: &str| s.parse().unwrap();
        assert!(super::ip_trusted(&l(&["10.0.0.0/8"]), ip("10.20.30.40")));
        assert!(!super::ip_trusted(&l(&["10.0.0.0/8"]), ip("11.0.0.1")));
        assert!(super::ip_trusted(&l(&["private"]), ip("172.16.5.4")));
        assert!(super::ip_trusted(&l(&["private"]), ip("fd12::1")));
        assert!(!super::ip_trusted(&l(&["private"]), ip("8.8.8.8")));
        assert!(super::ip_trusted(&l(&["127.0.0.1"]), ip("::ffff:127.0.0.1")));
    }
}

/// Characters that are invisible or change text direction (Trojan Source, CVE-2021-42574).
pub fn hidden_char(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{2060}')
}

/// Text with those characters shown as visible marks (`⟨U+202E⟩`), for diffs people approve.
pub fn show_hidden(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.chars().any(hidden_char) {
        return std::borrow::Cow::Borrowed(s);
    }
    std::borrow::Cow::Owned(s.chars().map(|c| if hidden_char(c) { format!("⟨U+{:04X}⟩", c as u32) } else { c.to_string() }).collect())
}

#[cfg(test)]
mod hidden_tests {
    #[test]
    fn trojan_source_marked() {
        assert_eq!(super::show_hidden("a\u{202E}b\u{2066}"), "a⟨U+202E⟩b⟨U+2066⟩");
        assert!(matches!(super::show_hidden("plain ünïcode"), std::borrow::Cow::Borrowed(_)));
    }
}

/// Inline script text that can't end its `<script>` element early (`</script` in any case) or
/// start an HTML comment the parser treats specially.
pub fn script_safe(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let lower = code.to_ascii_lowercase();
    let mut i = 0;
    while i < code.len() {
        if lower[i..].starts_with("</script") {
            out.push_str("<\\/");
            i += 2;
        } else if lower[i..].starts_with("<!--") {
            out.push_str("<\\!--");
            i += 4;
        } else {
            let c = code[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

#[cfg(test)]
mod texturize_tests {
    /// The one-pass version gives what the earlier one did (dashes, then quotes looking at the
    /// character before), and leaves tags, shortcodes and code alone.
    #[test]
    fn texturize_matches_the_reference() {
        fn reference(text: &str) -> String {
            let fix = |s: &str| -> String {
                let s = s.replace("---", "—").replace(" -- ", " — ").replace("--", "–").replace("...", "…");
                let chars: Vec<char> = s.chars().collect();
                let mut r = String::new();
                for (i, &c) in chars.iter().enumerate() {
                    let prev = if i == 0 { ' ' } else { chars[i - 1] };
                    match c {
                        '\'' if prev.is_alphanumeric() => r.push('’'),
                        '\'' => r.push('‘'),
                        '"' if prev.is_whitespace() || prev == '(' || i == 0 => r.push('“'),
                        '"' => r.push('”'),
                        _ => r.push(c),
                    }
                }
                r
            };
            let re = regex::Regex::new(r"(?s)<pre[\s>].*?</pre>|<code[\s>].*?</code>|<script[\s>].*?</script>|<style[\s>].*?</style>|<[^>]*>|\[[^\]]*\]").unwrap();
            let (mut out, mut last) = (String::new(), 0);
            for m in re.find_iter(text) {
                out.push_str(&fix(&text[last..m.start()]));
                out.push_str(m.as_str());
                last = m.end();
            }
            out.push_str(&fix(&text[last..]));
            out
        }
        for t in [
            "",
            "plain words only",
            "<p>It's \"quoted\" -- and --- dashes... (\"x\")</p>",
            "\"start\" and 'single' and don't",
            "a--b ---c ... d....",
            "<code>it's \"raw\" -- here</code> but it's not",
            "[gallery ids=\"1,2\"] it's [b]x[/b]",
            "<script>var a = \"x\" -- 1;</script>'tail'",
            "émigré's café \"naïve\" — ok",
            "x'\"(\"y\")",
        ] {
            assert_eq!(super::wptexturize(t), reference(t), "{t}");
        }
    }
}
