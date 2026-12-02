//! Property-based tests: random and hostile input thrown at the code that parses or cleans
//! what other people send (HTML, URLs, addresses, archive paths, stored PHP values). Each test
//! states a rule that must hold for every input, not just the examples we thought of. CI runs
//! 2,000 cases per rule (PROPTEST_CASES); a failure prints the smallest input that breaks it.
//!
//! This is property testing inside `cargo test`, not coverage-guided fuzzing.

use proptest::prelude::*;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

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
