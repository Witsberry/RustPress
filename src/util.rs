//! Formatting helpers: the Rust side of formatting.php, kses.php and functions.php.

use chrono::{Datelike, NaiveDateTime, Timelike};
use rand::Rng;
use regex::Regex;
use std::sync::LazyLock;

pub fn random_token(len: usize) -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut rng = rand::thread_rng();
    (0..len).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(data))
}

pub fn hmac_hex(key: &str, data: &str) -> String {
    use hmac::{Hmac, Mac};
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

pub fn esc_attr(s: &str) -> String {
    esc_html(s)
}

/// Keep only safe URL schemes, like esc_url().
pub fn esc_url(s: &str) -> String {
    let t = s.trim();
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("javascript:") || lower.starts_with("data:") || lower.starts_with("vbscript:") {
        return String::new();
    }
    esc_attr(t)
}

pub fn strip_tags(s: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<script.*?</script>|<style.*?</style>|<[^>]*>").unwrap());
    RE.replace_all(s, "").to_string()
}

/// Decode the handful of entities WordPress commonly produces.
pub fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#8217;", "’")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// sanitize_title_with_dashes(): lower-case, accents removed, anything else becomes a dash.
pub fn sanitize_title(s: &str) -> String {
    let s = strip_tags(s);
    let mut out = String::new();
    for c in s.chars() {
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
    strip_tags(s)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " _.-@".contains(*c))
        .collect::<String>()
        .trim()
        .to_string()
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
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let fix = |s: &str| -> String {
        let s = s.replace("---", "—").replace(" -- ", " — ").replace("--", "–").replace("...", "…");
        let mut r = String::new();
        let chars: Vec<char> = s.chars().collect();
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
    // The regex crate has no back-references, so match tags generically.
    static SIMPLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<pre[\s>].*?</pre>|<code[\s>].*?</code>|<script[\s>].*?</script>|<style[\s>].*?</style>|<[^>]*>|\[[^\]]*\]").unwrap());
    for m in SIMPLE.find_iter(text) {
        out.push_str(&fix(&text[last..m.start()]));
        out.push_str(m.as_str());
        last = m.end();
    }
    out.push_str(&fix(&text[last..]));
    out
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
                    let v = value.to_ascii_lowercase().replace(['\\', ' ', '\t', '\n'], "");
                    if ["expression(", "url(", "javascript:", "behavior:", "-moz-binding", "@import"].iter().any(|bad| v.contains(bad)) {
                        return None;
                    }
                }
                Some(value.into())
            });
        b
    });
    CLEANER.clean(html).to_string()
}

/// Plain text for titles: tags removed (templates escape titles when they print them).
pub fn kses_title(text: &str) -> String {
    let cleaned = ammonia::Builder::empty().clean(text).to_string();
    cleaned.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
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
                let next = if dt.month() == 12 {
                    chrono::NaiveDate::from_ymd_opt(dt.year() + 1, 1, 1)
                } else {
                    chrono::NaiveDate::from_ymd_opt(dt.year(), dt.month() + 1, 1)
                };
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
    let h = sha256_hex(email.trim().to_lowercase().as_bytes());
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
    php_value(bytes, &mut pos).unwrap_or_else(|| serde_json::Value::String(s.to_string()))
}

fn php_value(b: &[u8], pos: &mut usize) -> Option<serde_json::Value> {
    use serde_json::{Map, Value};
    let read_until = |b: &[u8], pos: &mut usize, end: u8| -> Option<String> {
        let start = *pos;
        while *pos < b.len() && b[*pos] != end {
            *pos += 1;
        }
        let s = String::from_utf8_lossy(&b[start..*pos]).to_string();
        *pos += 1;
        Some(s)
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
            let s = String::from_utf8_lossy(b.get(*pos..*pos + len)?).to_string();
            *pos += len + 2; // closing quote and ;
            Some(Value::String(s))
        }
        b'a' | b'O' => {
            if kind == b'O' {
                let _class_len = read_until(b, pos, b':')?;
                let _class = read_until(b, pos, b':')?;
            }
            let n: usize = read_until(b, pos, b':')?.parse().ok()?;
            *pos += 1; // {
            let mut map = Map::new();
            let mut is_list = true;
            for i in 0..n {
                let k = php_value(b, pos)?;
                let v = php_value(b, pos)?;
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
            assert!(!out.contains("javascript") && !out.contains("onload") && !out.contains("onerror") && !out.contains("onclick") && !out.contains("<script") && !out.contains("<svg") && !out.contains("<iframe") && !out.contains("formaction"), "{bad} -> {out}");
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
    }
}
