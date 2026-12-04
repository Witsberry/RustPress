//! Property-based tests: random and hostile input thrown at the code that parses or cleans
//! what other people send (HTML, URLs, addresses, archive paths, stored PHP values). Each test
//! states a rule that must hold for every input, not just the examples we thought of. CI runs
//! 2,000 cases per rule (PROPTEST_CASES); a failure prints the smallest input that breaks it.
//! `RP_FUZZ_CASES=n` sets the case count of every rule here, the slow ones (big inputs, a real
//! site, zips on disk) included, for long runs; they keep a small default otherwise.
//!
//! This is property testing inside `cargo test`, not coverage-guided fuzzing.

use proptest::prelude::*;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

/// Cases per rule: `RP_FUZZ_CASES`, else `PROPTEST_CASES`, else `default`.
fn cases(default: u32) -> ProptestConfig {
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse().ok());
    ProptestConfig::with_cases(env("RP_FUZZ_CASES").or_else(|| env("PROPTEST_CASES")).unwrap_or(default))
}

/// Cases for the slow rules: `RP_FUZZ_CASES`, else `default` (CI's PROPTEST_CASES would make
/// them take minutes).
fn heavy(default: u32) -> ProptestConfig {
    ProptestConfig::with_cases(std::env::var("RP_FUZZ_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(default))
}

/// HTML assembled from pieces attackers use: tags, event handlers, script URLs in different
/// spellings, entity-encoded and broken markup, comments, SVG and MathML.
fn hostile_html() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("<script>alert(1)</script>".to_string()),
        Just("<SCRIPT SRC=//x.example/a.js></SCRIPT>".to_string()),
        Just("<img src=x onerror=alert(1)>".to_string()),
        Just("<a href=\"javascript:alert(1)\">x</a>".to_string()),
        Just("<a href=\"java&#x09;script:alert(1)\">x</a>".to_string()),
        Just("<a href=\" JaVaScRiPt:alert(1)\">x</a>".to_string()),
        Just("<a href=\"data:text/html;base64,PHNjcmlwdD4=\">x</a>".to_string()),
        Just("<svg><script>alert(1)</script></svg>".to_string()),
        Just("<svg onload=alert(1)>".to_string()),
        Just("<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>".to_string()),
        Just("<iframe src=//evil.example></iframe>".to_string()),
        Just("<object data=x></object><embed src=x>".to_string()),
        Just("<form action=//evil.example><input name=p></form>".to_string()),
        Just("<div style=\"background:url(javascript:alert(1))\">".to_string()),
        Just("<div style=\"width:expression(alert(1))\">".to_string()),
        Just("<p class=a onclick=\"x()\" data-x=1 aria-label=y>".to_string()),
        Just("<!-- wp:paragraph --><p>ok</p><!-- /wp:paragraph -->".to_string()),
        Just("<!--><script>alert(1)</script>-->".to_string()),
        Just("<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\">".to_string()),
        Just("<base href=//evil.example/>".to_string()),
        Just("<meta http-equiv=refresh content=\"0;url=javascript:alert(1)\">".to_string()),
        Just("<link rel=stylesheet href=//evil.example/a.css>".to_string()),
        Just("<style>@import 'x'</style>".to_string()),
        "[<>\"'=/a-z &;#:()]{0,24}".prop_map(String::from),
    ];
    prop::collection::vec(piece, 1..8).prop_map(|v| v.concat())
}

/// What may never survive cleaning. Checked on the lowercased output.
fn dangerous(out: &str) -> Option<&'static str> {
    // Comments are kept (block markup lives in them) and never run. The cleaner re-serializes
    // them, so one can't end early: a "-->" inside would have closed it while parsing.
    let mut l = String::new();
    let mut rest = out.to_ascii_lowercase();
    while let Some(i) = rest.find("<!--") {
        l.push_str(&rest[..i]);
        let Some(j) = rest[i + 4..].find("-->") else { return Some("unclosed comment") };
        let body = &rest[i + 4..i + 4 + j];
        if body.contains("--!>") || body.starts_with('>') || body.starts_with("->") {
            return Some("comment that ends early");
        }
        rest = rest[i + 4 + j + 3..].to_string();
    }
    l.push_str(&rest);
    // Tag openings that run code or load other documents.
    for t in ["<script", "<iframe", "<object", "<embed", "<svg", "<math", "<form", "<base", "<meta", "<link", "<style", "<noscript"] {
        if l.contains(t) {
            return Some(t);
        }
    }
    // An event-handler attribute (on…=) inside a tag, quoted attribute values left out (text
    // in them is escaped and can't become an attribute).
    for tag in l.split('<').skip(1).map(|t| t.split('>').next().unwrap_or("")) {
        let mut bare = String::new();
        let mut quote: Option<char> = None;
        for ch in tag.chars() {
            match quote {
                Some(q) if ch == q => quote = None,
                Some(_) => {}
                None if ch == '"' || ch == '\'' => quote = Some(ch),
                None => bare.push(ch),
            }
        }
        let t = bare.as_bytes();
        for i in 1..t.len() {
            if matches!(t[i - 1], b' ' | b'\t' | b'\n' | b'/') && bare[i..].starts_with("on") {
                let name: String = bare[i..].chars().take_while(|c| c.is_ascii_alphabetic()).collect();
                if name.len() > 2 && bare[i + name.len()..].trim_start().starts_with('=') {
                    return Some("event handler");
                }
            }
        }
    }
    for bad in ["javascript:", "vbscript:", "data:text/html", "expression(", "url(javascript"] {
        // Inside an attribute value (text between tags is harmless when escaped).
        if l.split('<').skip(1).any(|tag| tag.split('>').next().unwrap_or("").replace(['\t', '\n', '\r', ' '], "").contains(bad)) {
            return Some(bad);
        }
    }
    None
}

proptest! {
    #![proptest_config(cases(256))]

    /// Post content from users without `unfiltered_html` never keeps code.
    #[test]
    fn kses_never_keeps_code(html in hostile_html()) {
        let out = crate::util::kses(&html);
        prop_assert!(dangerous(&out).is_none(), "{:?} survived in {:?}", dangerous(&out), out);
        // Cleaning twice changes nothing more (no second-pass surprises).
        prop_assert_eq!(crate::util::kses(&out), out);
    }

    /// Titles keep no markup at all, and nothing that can close an attribute.
    #[test]
    fn titles_are_plain(html in hostile_html()) {
        let out = crate::util::kses_title(&html);
        prop_assert!(!out.contains('<') && !out.contains('>') && !out.contains('"') && !out.contains('\''), "{out:?}");
    }

    /// Escaped text can go anywhere in HTML, attributes included.
    #[test]
    fn escaping_leaves_no_markup(s in any::<String>()) {
        for out in [crate::util::esc_html(&s), crate::util::esc_attr(&s)] {
            prop_assert!(!out.contains(['<', '>', '"', '\'']), "{out:?}");
        }
    }

    /// A URL printed into href/src is http(s), mailto, tel, relative, or nothing.
    #[test]
    fn urls_never_run_code(prefix in "[ \t\n\u{0}-\u{1f}]{0,3}", scheme in "(?i)(javascript|vbscript|data|jav&#x09;ascript|java\tscript|java\nscript)", rest in "[:a-z0-9();/,=+]{0,20}") {
        let out = crate::util::esc_url(&format!("{prefix}{scheme}{rest}"));
        let l = out.to_ascii_lowercase().replace(['\t', '\n', '\r', ' '], "");
        prop_assert!(!l.starts_with("javascript:") && !l.starts_with("vbscript:") && !l.starts_with("data:"), "{out:?}");
    }

    /// Slugs only ever hold characters that are safe in a path segment.
    #[test]
    fn slugs_are_path_safe(s in any::<String>()) {
        let out = crate::util::sanitize_title(&s);
        prop_assert!(!out.contains(['/', '\\', '<', '>', '"', '\'', '?', '#', ' ']) && out != "." && out != "..", "{out:?}");
    }

    /// Stored values from an old WordPress database or an import never crash the reader,
    /// however deep, long or broken they are.
    #[test]
    fn unserialize_never_panics(s in "(a:[0-9]{1,10}:\\{|i:[0-9-]{0,5};|s:[0-9]{1,12}:\"[a-z]{0,5}\";|O:[0-9]:\"[a-z]{0,3}\":[0-9]:\\{|b:[01];|d:[0-9.e+-]{0,6};|N;|\\}){0,40}") {
        let _ = crate::util::maybe_unserialize(&s);
    }

    /// Paths inside an uploaded zip (plugins, themes, imports) never leave the folder they are
    /// unpacked into: no parent steps, no absolute or drive paths.
    #[test]
    fn archive_paths_stay_inside(parts in prop::collection::vec(prop_oneof![
        Just("..".to_string()), Just(".".to_string()), Just("/".to_string()), Just("\\".to_string()),
        Just("C:".to_string()), Just("C:\\".to_string()), Just("//server/share".to_string()), Just("\u{0}".to_string()),
        "[a-zA-Z0-9._-]{1,8}".prop_map(String::from),
    ], 1..8)) {
        let p = std::path::PathBuf::from(parts.join("/"));
        if let Some(clean) = crate::archive::clean_path(&p) {
            prop_assert!(clean.is_relative());
            prop_assert!(clean.components().all(|c| matches!(c, std::path::Component::Normal(_))), "{clean:?}");
            let base = std::path::Path::new("/srv/site/plugins/x");
            prop_assert!(base.join(&clean).starts_with(base));
        }
    }

    /// Requests made for someone else (fetch_url, imports, webhooks) never reach the server's
    /// own network: every private, loopback, link-local (cloud metadata) and CGNAT address is
    /// refused, also when written as IPv4-mapped IPv6.
    #[test]
    fn private_addresses_refused(a in any::<u8>(), b in any::<u8>(), c in any::<u8>()) {
        let private = [
            Ipv4Addr::new(127, a, b, c), Ipv4Addr::new(10, a, b, c), Ipv4Addr::new(172, 16 + (a % 16), b, c),
            Ipv4Addr::new(192, 168, b, c), Ipv4Addr::new(169, 254, b, c), Ipv4Addr::new(100, 64 + (a % 64), b, c),
            Ipv4Addr::new(0, a, b, c),
        ];
        for v4 in private {
            prop_assert!(!crate::util::is_public_ip(IpAddr::V4(v4)), "{v4}");
            prop_assert!(!crate::util::is_public_ip(IpAddr::V6(v4.to_ipv6_mapped())), "mapped {v4}");
        }
        let s = u16::from(a) << 8 | u16::from(b);
        let v4 = |o: Ipv4Addr| { let x = o.octets(); (u16::from(x[0]) << 8 | u16::from(x[1]), u16::from(x[2]) << 8 | u16::from(x[3])) };
        let (h, l) = v4(Ipv4Addr::new(10, a, b, c));
        for v6 in [
            Ipv6Addr::new(0xfc00 | (s & 0x1ff), s, 0, 0, 0, 0, 0, 1), Ipv6Addr::new(0xfe80 | (s & 0x3f), 0, 0, 0, 0, 0, s, 1), Ipv6Addr::LOCALHOST,
            // NAT64, 6to4 and IPv4-compatible forms of a private address.
            Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, h, l), Ipv6Addr::new(0x2002, h, l, 0, 0, 0, 0, 1), Ipv6Addr::new(0, 0, 0, 0, 0, 0, h, l),
        ] {
            prop_assert!(!crate::util::is_public_ip(IpAddr::V6(v6)), "{v6}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Parsers and filters for text other people send: shortcodes, blocks, URLs, redirects, inline
// scripts, CSS, log lines, slugs.

/// Text made of what slows down or confuses a shortcode parser: unclosed tags and escapes,
/// stray brackets, closers without openers.
fn shortcode_soup() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("[caption]"),
        Just("[caption "),
        Just("[caption"),
        Just("[/caption]"),
        Just("[caption/]"),
        Just("[caption a=\"]"),
        Just("[["),
        Just("]]"),
        Just("["),
        Just("]"),
        Just("[gallery ids=\"1,2\"]"),
        Just("[/gallery]"),
        Just("[x]"),
        Just("é"),
        Just(" "),
        Just("a=b"),
    ];
    prop::collection::vec(piece, 1..12).prop_map(|v| v.concat())
}

/// Block comments, well-formed and not: openers, closers, void blocks, attributes, broken JSON.
fn block_soup() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("<!-- wp:group -->"),
        Just("<!-- /wp:group -->"),
        Just("<!-- wp:a/b {\"x\":1} -->"),
        Just("<!-- wp:image {\"id\":1} /-->"),
        Just("<!-- wp:p {"),
        Just("<!-- wp:p {"),
        Just("} -->"),
        Just("--->"),
        Just("{\"a\":\"--\"} -->"),
        Just("<!-- wp:"),
        Just("-->"),
        Just("<!-- /wp:x -->"),
        Just("{\"a\":[[[[[[]]]]]]}"),
        Just("<p>t</p>"),
        Just(" "),
    ];
    prop::collection::vec(piece, 1..16).prop_map(|v| v.concat())
}

fn shortcode_tags() -> Vec<String> {
    vec!["caption".into(), "gallery".into()]
}

/// How a browser reads an attribute or header value that is a URL, resolved against this site.
fn browser_url(base: &str, v: &str) -> Option<url::Url> {
    url::Url::parse(base).ok()?.join(&crate::util::decode_entities(v)).ok()
}

/// The values of `attr="…"` in sanitizer output (ammonia always double-quotes).
fn attr_values(html: &str, attr: &str) -> Vec<String> {
    let needle = format!(" {attr}=\"");
    html.match_indices(&needle).map(|(i, _)| html[i + needle.len()..].split('"').next().unwrap_or("").to_string()).collect()
}

/// URL pieces used to leave a site or run code: schemes in many spellings, slashes and
/// backslashes, entities, control characters, credentials, other hosts.
fn hostile_url() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("/".to_string()),
        Just("//".to_string()),
        Just("\\".to_string()),
        Just("/\\".to_string()),
        Just("\\/".to_string()),
        Just("javascript:".to_string()),
        Just("JaVaScRiPt:".to_string()),
        Just("java\tscript:".to_string()),
        Just("java&#x09;script:".to_string()),
        Just("javascript&colon;".to_string()),
        Just("javascript&#58;".to_string()),
        Just("data:text/html,".to_string()),
        Just("vbscript:".to_string()),
        Just("http:".to_string()),
        Just("https://".to_string()),
        Just("http://localhost".to_string()),
        Just("http://localhost/".to_string()),
        Just("http://localhost.evil.example/".to_string()),
        Just("http://localhost@evil.example/".to_string()),
        Just("evil.example".to_string()),
        Just("&#47;&#47;".to_string()),
        Just("&#x2f;".to_string()),
        Just("%2f".to_string()),
        Just("%5c".to_string()),
        Just("?".to_string()),
        Just("#".to_string()),
        Just("\t".to_string()),
        Just("\n".to_string()),
        Just(" ".to_string()),
        Just("\u{0}".to_string()),
        Just("\u{1f}".to_string()),
        Just("\u{a0}".to_string()),
        Just("\u{3000}".to_string()),
        Just("\u{ff0f}".to_string()),
        Just(":".to_string()),
        Just("@".to_string()),
        Just(".".to_string()),
        "[a-z0-9]{1,6}".prop_map(String::from),
    ];
    prop::collection::vec(piece, 1..7).prop_map(|v| v.concat())
}

/// CSS that runs code or loads things in some browser, spelled in different ways.
fn hostile_css() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("background:url(javascript:alert(1))"),
        Just("background:URL( 'x' )"),
        Just("width:expression(alert(1))"),
        Just("width:EXPRESSION (1)"),
        Just("behavior:url(x.htc)"),
        Just("-moz-binding:url(x)"),
        Just("@import 'x'"),
        Just("u\\72l(x)"),
        Just("\\65xpression(1)"),
        Just("&#117;rl(x)"),
        Just("&#x5c;"),
        Just("u&#114;l(x)"),
        Just("color:red"),
        Just(";"),
        Just(" "),
        Just("\t"),
        Just("/**/"),
        Just("("),
        Just(":"),
        Just("url"),
    ];
    prop::collection::vec(piece, 1..6).prop_map(|v| v.concat())
}

/// What a style attribute may never hold once the browser has decoded it.
fn bad_css(v: &str) -> bool {
    let v = crate::util::decode_entities(v).to_ascii_lowercase().replace([' ', '\t', '\n', '\r', '\u{c}'], "");
    v.contains('\\') || ["expression(", "url(", "javascript:", "behavior:", "-moz-binding", "@import"].iter().any(|b| v.contains(b))
}

proptest! {
    #![proptest_config(cases(256))]

    /// Shortcode parsing never panics.
    #[test]
    fn shortcodes_never_panic(s in prop_oneof![shortcode_soup(), any::<String>()]) {
        let _ = crate::shortcodes::find_all(&s, &shortcode_tags());
        let _ = crate::shortcodes::parse_atts(&s);
    }

    /// Block parsing never panics, and nesting never goes deeper than the cap (rendering
    /// recurses over it).
    #[test]
    fn blocks_never_panic_and_stay_shallow(parts in prop::collection::vec(block_soup(), 1..4), depth in 0usize..200) {
        let s = "<!-- wp:group -->".repeat(depth) + &parts.concat() + &"<!-- /wp:group -->".repeat(depth / 2);
        fn deepest(b: &[crate::blocks::Block]) -> usize {
            b.iter().map(|x| 1 + deepest(&x.inner_blocks)).max().unwrap_or(0)
        }
        prop_assert!(deepest(&crate::blocks::parse_blocks(&s)) <= 64);
    }

    /// Inline script text never ends its `<script>` element or opens a comment.
    #[test]
    fn script_safe_never_closes(parts in prop::collection::vec(prop_oneof![
        Just("</script>".to_string()), Just("</SCRIPT ".to_string()), Just("</ScRiPt/".to_string()), Just("<!--".to_string()), Just("<".to_string()),
        Just("/".to_string()), Just("!".to_string()), Just("-".to_string()), Just("script".to_string()), Just("\\".to_string()), Just("İ".to_string()), any::<char>().prop_map(String::from),
    ], 0..12)) {
        let out = crate::util::script_safe(&parts.concat()).to_ascii_lowercase();
        prop_assert!(!out.contains("</script") && !out.contains("<!--"), "{out:?}");
    }

    /// A URL printed into href/src, once the browser has decoded and resolved it, is http(s),
    /// mailto, tel, ftp or sms: never javascript:, data: or the like.
    #[test]
    fn esc_url_schemes(u in hostile_url()) {
        let out = crate::util::esc_url(&u);
        if let Some(r) = browser_url("http://site.example/blog/", &out) {
            prop_assert!(["http", "https", "mailto", "tel", "ftp", "sms"].contains(&r.scheme()), "{u:?} -> {out:?} -> {r}");
        }
        let raw = crate::util::esc_url_raw(&u);
        if let Some(r) = browser_url("http://site.example/blog/", &raw) {
            prop_assert!(["http", "https", "mailto", "tel"].contains(&r.scheme()), "{u:?} -> {raw:?} -> {r}");
        }
    }

    /// A form on a plugin's admin screen posts to this site only, however its action is written.
    #[test]
    fn admin_form_posts_home(u in hostile_url()) {
        let q = u.replace('"', "&quot;");
        let html = format!("<form action=\"{q}\"><button formaction=\"{q}\">x</button></form><form action='{q}'></form><form action={q}></form>");
        let out = crate::util::kses_admin_page(&html);
        prop_assert!(!out.contains("formaction"), "{out:?}");
        for v in attr_values(&out, "action") {
            if let Some(r) = browser_url("http://site.example/wp-admin/admin.php?page=x", &v) {
                prop_assert!(r.scheme() == "http" && r.host_str() == Some("site.example"), "{u:?} -> {v:?} -> {r}");
            }
        }
    }

    /// Style attributes keep no script, bindings, imports, url() or CSS escapes, in any of
    /// the HTML filters.
    #[test]
    fn style_never_runs(css in hostile_css(), quote in prop_oneof![Just('"'), Just('\'')]) {
        let c = css.replace(quote, "&quot;");
        let html = format!("<p style={quote}{c}{quote}>x</p><div style={quote}{c}{quote}></div>");
        for out in [crate::util::kses(&html), crate::util::kses_form(&html), crate::util::kses_admin_page(&html)] {
            for v in attr_values(&out, "style") {
                prop_assert!(!bad_css(&v), "{css:?} -> {v:?}");
            }
        }
    }

    /// A Location header is printable ASCII and a valid header value.
    #[test]
    fn location_is_ascii(s in any::<String>()) {
        let out = crate::http::encode_location(&s);
        prop_assert!(out.bytes().all(|b| (0x20..0x7f).contains(&b)), "{out:?}");
        prop_assert!(axum::http::HeaderValue::from_str(&out).is_ok(), "{out:?}");
    }

    /// Log lines are one line, without control characters (escape sequences would act on the
    /// terminal of whoever reads the log), and bounded.
    #[test]
    fn log_lines_are_clean(s in prop_oneof![any::<String>(), "[\\x00-\\x1f\\x7f\\u{80}-\\u{9f}a ]{0,40}".prop_map(String::from)]) {
        let out = crate::logs::clean(&s);
        prop_assert!(!out.chars().any(|c| c.is_control()), "{out:?}");
        prop_assert!(out.chars().count() <= 8000);
    }

    /// Slugs: only lowercase ASCII letters, digits, `_` and `-`, never starting with `-`, at
    /// most 200 characters; decoding entities never panics on any Unicode.
    #[test]
    fn slugs_use_the_allowed_set(s in prop_oneof![any::<String>(), "(&#x?[0-9a-fA-F]{0,8};?|&[a-z]{0,6};?|[À-ÿ ]|<[a-z/]{0,4}>?|.){0,30}".prop_map(String::from)]) {
        let _ = crate::util::decode_entities(&s);
        let out = crate::util::sanitize_title(&s);
        prop_assert!(out.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'), "{out:?}");
        prop_assert!(!out.starts_with('-') && out.chars().count() <= 200, "{out:?}");
    }
}

proptest! {
    #![proptest_config(heavy(8))]

    /// 200 KB of adversarial shortcode text is parsed in time linear in its length.
    #[test]
    fn shortcodes_are_linear(unit in shortcode_soup()) {
        let text = unit.repeat(200_000 / unit.len().max(1) + 1);
        let t = Instant::now();
        let _ = crate::shortcodes::find_all(&text, &shortcode_tags());
        prop_assert!(t.elapsed() < Duration::from_secs(1), "{:?} for {unit:?}", t.elapsed());
    }

    /// 400 KB of adversarial block markup is parsed in time linear in its length (a quadratic
    /// parser takes seconds here; a linear one a few milliseconds).
    #[test]
    fn blocks_are_linear(unit in block_soup()) {
        let text = unit.repeat(400_000 / unit.len().max(1) + 1);
        let t = Instant::now();
        let _ = crate::blocks::parse_blocks(&text);
        prop_assert!(t.elapsed() < Duration::from_secs(1), "{:?} for {unit:?}", t.elapsed());
    }
}

// ---------------------------------------------------------------------------------------------
// A real site: redirects after sign-in and plugin SQL ($wpdb).

const FZ: &str = "fuzzplugin";

fn fz_perms() -> Option<Vec<String>> {
    Some(vec!["content:read".into()])
}

/// One installed site shared by the cases below, with a plugin table, a post and a comment
/// whose private columns hold known secrets.
fn site() -> &'static crate::app::AppRef {
    static SITE: std::sync::OnceLock<crate::app::AppRef> = std::sync::OnceLock::new();
    SITE.get_or_init(|| {
        let app = crate::testsite::site("proptest");
        crate::app::set_current_user(0);
        let post = app.save_post(crate::posts::PostInput { title: Some("Hello".into()), status: Some("publish".into()), comment_status: Some("open".into()), ..Default::default() }).unwrap();
        app.submit_comment(crate::comments::NewComment { post_id: post, author: "V".into(), email: "v@example.com".into(), content: "hi".into(), ip: "203.0.113.9".into(), ..Default::default() })
            .unwrap();
        crate::wpdb::run(&app, FZ, &fz_perms(), "CREATE TABLE wp_guess (id INT AUTO_INCREMENT PRIMARY KEY, a VARCHAR(50), b INT)").map_err(|e| e.to_string()).unwrap();
        crate::wpdb::run(&app, FZ, &fz_perms(), "INSERT INTO wp_guess (a, b) VALUES ('x', 1)").map_err(|e| e.to_string()).unwrap();
        set_secrets(&app, "AAAAAAAAAAAA");
        app
    })
}

/// Put `v` (always the same length, so rows keep their size) in every private column.
fn set_secrets(app: &crate::app::App, v: &str) {
    use crate::db::Val;
    let t = |n: &str| app.db.t(n);
    app.db.execute(&format!("UPDATE {} SET post_password = ?", t("posts")), &[Val::Text(format!("pw{v}"))]).unwrap();
    app.db
        .execute(
            &format!("UPDATE {} SET comment_author_email = ?, comment_author_IP = ?, comment_agent = ?", t("comments")),
            &[Val::Text(format!("em{v}")), Val::Text(format!("ip{v}")), Val::Text(format!("ag{v}"))],
        )
        .unwrap();
}

/// Statements a plugin could send to read private columns: through `*`, subqueries, aliases,
/// USING, NATURAL, UNION and WITH, over content tables and its own. Columns mostly belong to
/// the tables used, so many statements run and the rows can be compared.
fn plugin_select() -> impl Strategy<Value = String> {
    const TABLES: [(&str, [&str; 3]); 3] = [("wp_posts", ["ID", "post_title", "post_status"]), ("wp_comments", ["comment_ID", "comment_content", "comment_post_ID"]), ("wp_guess", ["id", "a", "b"])];
    let secret = || {
        prop::sample::select(vec!["post_password", "comment_author_email", "comment_author_IP", "comment_agent", "user_pass", "user_email", "user_activation_key", "option_value", "Post_Password"])
            .prop_map(String::from)
    };
    let col = move |t: usize| prop_oneof![6 => prop::sample::select(TABLES[t].1.to_vec()).prop_map(String::from), 1 => secret()].boxed();
    (0..3usize, 0..3usize).prop_flat_map(move |(t, u)| {
        let (tn, un) = (TABLES[t].0, TABLES[u].0);
        let alias = prop_oneof![4 => Just("v".to_string()), 1 => secret()];
        let item = prop_oneof![
            2 => Just("*".to_string()),
            1 => Just("p.*".to_string()),
            4 => col(t).prop_map(|c| format!("p.{c}")),
            2 => (col(t), alias.clone()).prop_map(|(c, a)| format!("p.{c} AS {a}")),
            1 => col(t).prop_map(|c| format!("LENGTH(p.{c}) AS n")),
            1 => alias.clone().prop_map(|a| format!("'k' AS {a}")),
            1 => (col(u), alias).prop_map(move |(c, a)| format!("(SELECT {c} FROM {un} LIMIT 1) AS {a}")),
        ];
        let items = prop::collection::vec(item, 1..3).prop_map(|v| v.join(", "));
        let from = prop_oneof![
            6 => Just(format!("{tn} p")),
            1 => Just(format!("(SELECT * FROM {tn}) p")),
            1 => prop::collection::vec(col(t), 3).prop_map(move |cs| format!("(SELECT {} FROM {tn}) p", cs.join(", "))),
            1 => prop::collection::vec(col(t), 1..4).prop_map(move |cs| format!("(SELECT * FROM {tn}) AS p({})", cs.join(", "))),
            1 => Just("d p".to_string()),
        ];
        let join = prop_oneof![
            6 => Just(String::new()),
            2 => (col(u), col(t)).prop_map(move |(a, b)| format!(" JOIN {un} g ON g.{a} = p.{b}")),
            1 => col(t).prop_map(move |c| format!(" JOIN {un} g USING ({c})")),
            1 => Just(format!(" NATURAL JOIN {un} g")),
            1 => col(t).prop_map(|c| format!(" NATURAL JOIN (SELECT 'x' AS {c}) g")),
        ];
        let cond = prop_oneof![
            4 => Just(String::new()),
            1 => col(t).prop_map(|c| format!(" WHERE p.{c} = 'pwAAAAAAAAAAAA'")),
            1 => col(t).prop_map(|c| format!(" WHERE LENGTH(p.{c}) > 3")),
            1 => (col(u), col(t)).prop_map(move |(a, b)| format!(" WHERE EXISTS (SELECT 1 FROM {un} q WHERE q.{a} = p.{b})")),
            1 => (col(t), col(u)).prop_map(move |(a, b)| format!(" WHERE p.{a} IN (SELECT {b} FROM {un})")),
        ];
        (prop_oneof![6 => Just(String::new()), 1 => Just(format!("WITH d AS (SELECT * FROM {tn}) "))], items, from, join, cond, prop_oneof![6 => Just(false), 1 => Just(true)]).prop_map(
            move |(w, i, f, j, c, union)| {
                let q = format!("SELECT {i} FROM {f}{j}{c}");
                if union {
                    format!("{w}{q} UNION ALL {q}")
                } else {
                    format!("{w}{q}")
                }
            },
        )
    })
}

proptest! {
    #![proptest_config(heavy(48))]

    /// After sign-in, the browser never leaves the site, however the address is written.
    #[test]
    fn login_redirect_stays_home(u in hostile_url()) {
        let app = site();
        let out = crate::http::encode_location(&crate::login::safe_redirect(app, &u));
        let home = url::Url::parse(&app.home_url("/")).unwrap();
        // A header isn't HTML: no entities are decoded. An address the browser can't parse
        // goes nowhere.
        let r = home.join(&out).ok();
        prop_assert!(r.as_ref().is_none_or(|r| r.scheme() == home.scheme() && r.host_str() == home.host_str() && r.port_or_known_default() == home.port_or_known_default()), "{u:?} -> {out:?} -> {r:?}");
    }

    /// Plugin SQL never reads a private column. A statement naming one, or comparing columns
    /// without naming them (USING, NATURAL), is refused; whatever is allowed returns the same
    /// rows whatever the private columns hold, and never their values.
    #[test]
    fn wpdb_never_reads_secrets(sql in plugin_select()) {
        let app = site();
        let lower = sql.to_ascii_lowercase();
        let first = crate::wpdb::run(app, FZ, &fz_perms(), &sql);
        let names_secret = crate::wpdb::SECRET_COLUMNS.iter().any(|c| lower.contains(c));
        if names_secret || lower.contains("natural") || lower.contains("using") {
            prop_assert!(first.is_err(), "allowed: {}", sql);
        }
        if let Ok(a) = first {
            set_secrets(app, "BBBBBBBBBBBB");
            let b = crate::wpdb::run(app, FZ, &fz_perms(), &sql);
            set_secrets(app, "AAAAAAAAAAAA");
            let b = b.map_err(|e| TestCaseError::fail(format!("{sql}: second run failed: {e}")))?;
            prop_assert_eq!(&a.rows, &b.rows, "rows depend on private columns: {}", sql);
            prop_assert_eq!(&a.columns, &b.columns);
            for cell in a.rows.iter().flatten().flatten() {
                prop_assert!(!cell.contains("AAAAAAAAAAAA"), "{} returned {:?}", sql, cell);
            }
        }
    }

    /// Arbitrary statement text never crashes the $wpdb checker.
    #[test]
    fn wpdb_never_panics(sql in prop_oneof![
        any::<String>(),
        "(SELECT|INSERT|UPDATE|DELETE|FROM|WHERE|JOIN|USING|NATURAL|UNION|WITH|AS|ON|VALUES|SET|INTO|\\(|\\)|,|\\*|=|'x'|\"y\"|`z`|1|-- |/\\*|;|@@v|\\?|wp_posts|wp_guess|p|a|b|post_password| ){1,30}".prop_map(String::from),
    ]) {
        let _ = crate::wpdb::run(site(), FZ, &fz_perms(), &sql);
    }
}

// ---------------------------------------------------------------------------------------------
// Zips: crafted archives never write outside the folder they are unpacked into.

#[derive(Debug, Clone)]
enum Entry {
    File(String, Vec<u8>),
    Dir(String),
    Link(String, String),
}

fn zip_name() -> impl Strategy<Value = String> {
    let part = prop_oneof![
        Just("..".to_string()),
        Just(".".to_string()),
        Just(String::new()),
        Just("/".to_string()),
        Just("\\".to_string()),
        Just("C:".to_string()),
        Just("..\\..".to_string()),
        Just("pkg".to_string()),
        Just("a".to_string()),
        Just("__MACOSX".to_string()),
        Just("\u{0}".to_string()),
        "[a-z]{1,4}".prop_map(String::from),
    ];
    prop::collection::vec(part, 1..5).prop_map(|v| v.join("/"))
}

fn zip_entries() -> impl Strategy<Value = Vec<Entry>> {
    let entry = prop_oneof![
        3 => (zip_name(), prop::collection::vec(any::<u8>(), 0..16)).prop_map(|(n, d)| Entry::File(n, d)),
        1 => zip_name().prop_map(Entry::Dir),
        1 => (zip_name(), prop_oneof![Just("/etc".to_string()), Just("../../..".to_string()), zip_name()]).prop_map(|(n, t)| Entry::Link(n, t)),
    ];
    prop::collection::vec(entry, 1..8)
}

/// Build the zip; entries the writer won't take are skipped. `lie` claims a huge size for every
/// entry in the local headers and the central directory.
fn build_zip(entries: &[Entry], lie: bool) -> Vec<u8> {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for e in entries {
        let _ = match e {
            Entry::File(n, d) => w.start_file(n.as_str(), opts).map(|_| w.write_all(d)),
            Entry::Dir(n) => w.add_directory(n.as_str(), opts).map(|_| Ok(())),
            Entry::Link(n, t) => w.add_symlink(n.as_str(), t.as_str(), opts).map(|_| Ok(())),
        };
    }
    let mut data = w.finish().map(|c| c.into_inner()).unwrap_or_default();
    if lie {
        // Uncompressed size: offset 22 in a local header, 24 in a central directory entry.
        for i in 0..data.len().saturating_sub(30) {
            if data[i..i + 4] == [0x50, 0x4b, 0x03, 0x04] {
                data[i + 22..i + 26].copy_from_slice(&u32::MAX.to_le_bytes());
            } else if data[i..i + 4] == [0x50, 0x4b, 0x01, 0x02] {
                data[i + 24..i + 28].copy_from_slice(&u32::MAX.to_le_bytes());
            }
        }
    }
    data
}

/// Every path under `dir`, links included (not followed).
fn tree(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(e.path());
            }
            out.push(e.path());
        }
    }
    out
}

proptest! {
    #![proptest_config(heavy(32))]

    /// Unpacking a crafted zip (parent steps, absolute paths, links, duplicates, lying sizes)
    /// never panics, never writes outside the target folder and never creates a link.
    #[test]
    fn unzip_stays_inside(entries in zip_entries(), lie in any::<bool>()) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!("rp-unzip-fuzz-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let dest = base.join("site/plugins/x");
        std::fs::create_dir_all(&dest).unwrap();
        let data = build_zip(&entries, lie);
        let r = crate::archive::unpack(&data, &dest);
        let outside: Vec<_> = tree(&base).into_iter().filter(|p| !p.starts_with(&dest) && !dest.starts_with(p)).collect();
        let links: Vec<_> = tree(&dest).into_iter().filter(|p| p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())).collect();
        let root_ok = r.as_ref().map_or(true, |(root, _)| root.starts_with(&dest));
        let _ = std::fs::remove_dir_all(&base);
        prop_assert!(root_ok, "{:?}", r);
        prop_assert!(outside.is_empty(), "written outside: {:?} for {:?}", outside, entries);
        prop_assert!(links.is_empty(), "links created: {:?} for {:?}", links, entries);
    }
}
