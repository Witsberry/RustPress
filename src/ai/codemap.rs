//! Cheap code navigation for workspace projects, so agents find and change code without reading
//! or rewriting whole files: an outline per file (what it defines), a search with line numbers,
//! and exact in-place edits. Pattern-based (no parsers), computed fresh on every call: always
//! current, nothing to index or keep in sync.

use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

/// Files larger than this are listed but not outlined or searched.
const MAX_FILE: u64 = 1_000_000;

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap()
}

static JS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    vec![
        ("fn", re(r"(?m)^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)")),
        ("fn", re(r"(?m)^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s*)?(?:function|\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>)")),
        ("class", re(r"(?m)^\s*(?:export\s+)?(?:default\s+)?class\s+([A-Za-z_$][\w$]*)")),
        ("hook", re(r#"\b(?:addAction|addFilter|add_action|add_filter|doAction|applyFilters)\(\s*['"]([\w/.:-]+)['"]"#)),
        ("route", re(r#"\b(?:route|registerRoute|register_rest_route|addRoute|page|adminPage|shortcode|addShortcode)\(\s*['"]([^'"]{1,60})['"]"#)),
    ]
});
static PHP: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    vec![
        ("fn", re(r"(?m)^\s*(?:(?:public|private|protected|static|final|abstract)\s+)*function\s+&?\s*([A-Za-z_]\w*)")),
        ("class", re(r"(?m)^\s*(?:(?:final|abstract|readonly)\s+)*(?:class|interface|trait|enum)\s+([A-Za-z_]\w*)")),
        ("hook", re(r#"\b(?:add_action|add_filter|do_action|apply_filters)\(\s*['"]([\w/.:-]+)['"]"#)),
        ("route", re(r#"\b(?:register_rest_route|rp_route|add_shortcode|add_menu_page|add_submenu_page)\(\s*['"]([^'"]{1,60})['"]"#)),
        // Laravel: Route::get('/about', …), Route::resource('posts', …).
        ("route", re(r#"\bRoute::(?:get|post|put|patch|delete|any|match|view|redirect|resource|apiResource)\(\s*(?:\[[^\]]*\]\s*,\s*)?['"]([^'"]{1,60})['"]"#)),
    ]
});
/// Laravel Blade views (`*.blade.php`): layout, sections, includes and components.
static BLADE: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    vec![
        ("extends", re(r#"@extends\(\s*['"]([^'"]+)['"]"#)),
        ("section", re(r#"@(?:section|yield|push|stack)\(\s*['"]([\w.-]+)['"]"#)),
        ("includes", re(r#"@(?:include|includeIf|includeWhen|each|livewire)\(\s*(?:[^,'"]*,\s*)?['"]([\w.:/-]+)['"]"#)),
        ("components", re(r"<x-([\w.:-]+)")),
    ]
});
static PY: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    vec![
        ("fn", re(r"(?m)^\s*(?:async\s+)?def\s+([A-Za-z_]\w*)")),
        ("class", re(r"(?m)^\s*class\s+([A-Za-z_]\w*)")),
        ("hook", re(r#"(?m)^\s*@\w+(?:\.\w+)*\.(?:action|filter|on|hook)\(\s*['"]([\w/.:-]+)['"]"#)),
        ("route", re(r#"(?m)^\s*@\w+(?:\.\w+)*\.(?:route|get|post|page|shortcode)\(\s*['"]([^'"]{1,60})['"]"#)),
    ]
});
static TPL: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    vec![
        ("extends", re(r#"\{%-?\s*extends\s+['"]([^'"]+)['"]"#)),
        ("block", re(r"\{%-?\s*block\s+(\w+)")),
        ("macro", re(r"\{%-?\s*macro\s+(\w+)")),
        ("includes", re(r#"\{%-?\s*(?:include|import|from)\s+['"]([^'"]+)['"]"#)),
    ]
});
static CSS_SECTION: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^/\*+\s*([^*\n]{3,48}?)\s*\*+/"));
static CSS_MEDIA: LazyLock<Regex> = LazyLock::new(|| re(r"@media\s*([^{]{1,60})\{"));
static MD_HEAD: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^#{1,3}\s+(.{1,50})"));

fn ext(path: &str) -> String {
    path.rsplit('.').next().unwrap_or("").to_ascii_lowercase()
}

/// What a file defines, in one short line ("" when nothing stands out).
pub fn outline(path: &str, text: &str) -> String {
    let blade = path.to_ascii_lowercase().ends_with(".blade.php");
    let rules: Option<&Vec<(&str, Regex)>> = match ext(path).as_str() {
        _ if blade => Some(&BLADE),
        "js" | "mjs" | "cjs" | "ts" | "jsx" | "tsx" | "vue" | "svelte" | "astro" => Some(&JS),
        "php" => Some(&PHP),
        "py" => Some(&PY),
        "html" | "htm" | "twig" | "jinja" | "j2" => Some(&TPL),
        _ => None,
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some(rules) = rules {
        let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
        for (kind, r) in rules.iter() {
            for c in r.captures_iter(text) {
                let name = c[1].trim().to_string();
                // Blade's <x-slot> fills a component; it isn't one.
                if *kind == "components" && (name == "slot" || name.starts_with("slot:")) {
                    continue;
                }
                match groups.iter_mut().find(|(k, _)| k == kind) {
                    Some((_, v)) => {
                        if !v.contains(&name) {
                            v.push(name)
                        }
                    }
                    None => groups.push((kind, vec![name])),
                }
            }
        }
        for (kind, v) in groups {
            let shown: Vec<&str> = v.iter().take(12).map(String::as_str).collect();
            let more = if v.len() > 12 { format!(" +{}", v.len() - 12) } else { String::new() };
            parts.push(format!("{kind}: {}{more}", shown.join(", ")));
        }
    } else if ext(path) == "css" {
        let sections: Vec<String> = CSS_SECTION
            .captures_iter(text)
            .map(|c| c[1].trim_matches(|ch: char| ch == '-' || ch == '=' || ch == '#' || ch.is_whitespace()).to_string())
            .filter(|s| !s.is_empty())
            .filter(|s| !s.contains(':') || s.len() < 30)
            .take(10)
            .collect();
        if !sections.is_empty() {
            parts.push(format!("sections: {}", sections.join(", ")));
        }
        let rules = text.matches('{').count();
        let media: Vec<String> = CSS_MEDIA.captures_iter(text).map(|c| c[1].trim().to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().take(4).collect();
        parts.push(format!("{rules} rules{}", if media.is_empty() { String::new() } else { format!(", @media {}", media.join(" | ")) }));
    } else if ext(path) == "json" {
        if let Ok(serde_json::Value::Object(m)) = serde_json::from_str::<serde_json::Value>(text) {
            parts.push(format!("keys: {}", m.keys().take(12).cloned().collect::<Vec<_>>().join(", ")));
        }
    } else if ext(path) == "md" {
        let h: Vec<String> = MD_HEAD.captures_iter(text).map(|c| c[1].trim().to_string()).take(8).collect();
        if !h.is_empty() {
            parts.push(format!("headings: {}", h.join(" · ")));
        }
    }
    let line = parts.join("; ");
    if line.chars().count() > 300 {
        format!("{}…", line.chars().take(300).collect::<String>())
    } else {
        line
    }
}

fn is_text(path: &str) -> bool {
    !matches!(ext(path).as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "ico" | "woff" | "woff2" | "ttf" | "otf" | "eot" | "zip" | "wasm" | "mp4" | "webm" | "mp3" | "pdf")
}

/// The project's files with size, line count and outline: a map to choose what to read.
pub fn list(dir: &Path, files: &[(String, u64)]) -> String {
    list_with(dir, files, "Find code with search_files, read parts with read_file from_line, change it with edit_file.", usize::MAX)
}

/// An uploaded import's map: the import tools in the hint, and at most `MAX_IMPORT_MAP`
/// characters (a big site would otherwise send tens of thousands of tokens at once).
pub fn list_import(dir: &Path, files: &[(String, u64)]) -> String {
    list_with(dir, files, "Find code with search_import_files, read parts with read_import_file from_line. Pass under to map one folder.", MAX_IMPORT_MAP)
}
const MAX_IMPORT_MAP: usize = 40_000;

fn list_with(dir: &Path, files: &[(String, u64)], hint: &str, max: usize) -> String {
    let mut out = Vec::new();
    let (mut total, mut size, mut shown) = (0u64, 0usize, 0usize);
    for (f, n) in files {
        total += n;
        if size >= max {
            continue;
        }
        // Images, fonts and other binaries: listed, never read.
        let line = if !is_text(f) || *n > MAX_FILE {
            format!("{f} ({n} bytes)")
        } else {
            let text = std::fs::read_to_string(dir.join(f)).unwrap_or_default();
            let lines = text.lines().count();
            let o = outline(f, &text);
            if o.is_empty() {
                format!("{f} ({lines} lines)")
            } else {
                format!("{f} ({lines} lines) — {o}")
            }
        };
        size += line.len() + 1;
        shown += 1;
        out.push(line);
    }
    let more = if shown < files.len() { format!(" Showing {shown}; the rest are left out: pass under for a folder.") } else { String::new() };
    format!("{}\n[{} files, {total} bytes.{more} {hint}]", out.join("\n"), files.len())
}

/// Lines matching `query` (plain text, case-insensitive; or a regex), with line numbers.
pub fn search(dir: &Path, files: &[(String, u64)], query: &str, regex: bool, under: &str, context: usize) -> Result<String, String> {
    if query.trim().is_empty() {
        return Err("Give a query.".into());
    }
    let pat = if regex { query.to_string() } else { format!("(?i){}", regex::escape(query)) };
    let r = regex::RegexBuilder::new(&pat).size_limit(1 << 20).dfa_size_limit(1 << 20).build().map_err(|e| format!("Not a valid pattern: {e}"))?;
    let under = under.trim().trim_start_matches("./").trim_start_matches('/');
    const MAX_HITS: usize = 60;
    let context = context.min(3);
    let mut out: Vec<String> = Vec::new();
    let (mut hits, mut in_files, mut shown) = (0usize, 0usize, 0usize);
    for (f, n) in files {
        if !is_text(f) || *n > MAX_FILE || (!under.is_empty() && !f.starts_with(under) && !f.ends_with(under)) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join(f)) else { continue };
        let lines: Vec<&str> = text.lines().collect();
        let matched: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| r.is_match(l)).map(|(i, _)| i).collect();
        if matched.is_empty() {
            continue;
        }
        in_files += 1;
        hits += matched.len();
        if shown >= MAX_HITS {
            continue;
        }
        out.push(format!("{f}:"));
        let mut last_shown: Option<usize> = None;
        for &i in matched.iter().take(MAX_HITS - shown) {
            shown += 1;
            let lo = i.saturating_sub(context);
            let hi = (i + context).min(lines.len() - 1);
            if last_shown.is_some_and(|l| lo > l + 1) {
                out.push("   …".into());
            }
            for (j, line) in lines.iter().enumerate().take(hi + 1).skip(last_shown.map(|l| (l + 1).max(lo)).unwrap_or(lo)) {
                let t: String = line.chars().take(200).collect();
                out.push(format!("{:>5}{} {t}", j + 1, if j == i { ":" } else { " " }));
            }
            last_shown = Some(hi);
        }
    }
    if hits == 0 {
        return Ok(format!("No matches for “{query}”."));
    }
    Ok(format!(
        "{}\n[{hits} matching lines in {in_files} files{}]",
        out.join("\n"),
        if shown < hits { format!("; showed the first {shown}, narrow with `under` or a more exact query") } else { String::new() }
    ))
}

/// Apply exact replacements to `text`, all or nothing. Each `old` must occur once (or set
/// `all`). Returns the new text and the changed line numbers.
pub fn apply_edits(text: &str, edits: &[serde_json::Value]) -> Result<(String, Vec<usize>), String> {
    if edits.is_empty() || edits.len() > 50 {
        return Err("Give 1 to 50 edits: [{\"old\": exact text, \"new\": replacement}].".into());
    }
    let mut cur = text.to_string();
    let mut changed: Vec<usize> = Vec::new();
    for (n, e) in edits.iter().enumerate() {
        let old = e["old"].as_str().unwrap_or("");
        let new = e["new"].as_str().unwrap_or("");
        let all = e["all"].as_bool().unwrap_or(false);
        if old.is_empty() {
            return Err(format!("Edit {}: `old` is empty. To create a file or replace all of it, use write_file.", n + 1));
        }
        let count = cur.matches(old).count();
        if count == 0 {
            let hint = old.lines().map(str::trim).find(|l| l.len() > 3 && cur.contains(l)).map(|l| match cur.find(l) {
                Some(at) => format!(
                    " Its line “{}” is at line {}: read_file there and copy the text exactly (spaces, quotes, line breaks).",
                    l.chars().take(60).collect::<String>(),
                    cur[..at].lines().count().max(1)
                ),
                None => String::new(),
            });
            return Err(format!("Edit {}: `old` wasn't found (nothing was changed).{}", n + 1, hint.unwrap_or_else(|| " Search for it with search_files and copy it exactly.".into())));
        }
        if count > 1 && !all {
            return Err(format!("Edit {}: `old` occurs {count} times (nothing was changed). Include more surrounding text to make it unique, or set \"all\": true.", n + 1));
        }
        // Checked before building it: many matches times a long `new` could be gigabytes.
        let grows = if all { count } else { 1 }.saturating_mul(new.len().saturating_sub(old.len()));
        if cur.len().saturating_add(grows) > crate::ai::workspace::MAX_FILE {
            return Err(format!("Edit {}: the result would be larger than {} bytes (nothing was changed).", n + 1, crate::ai::workspace::MAX_FILE));
        }
        let mut at = 0;
        let mut next = String::with_capacity(cur.len() + grows);
        // Line numbers counted as the text is built (once over each part, not again per match).
        let mut lines = 1usize;
        let newlines = new.bytes().filter(|&b| b == b'\n').count();
        while let Some(i) = cur[at..].find(old) {
            let pos = at + i;
            lines += cur[at..pos].bytes().filter(|&b| b == b'\n').count();
            next.push_str(&cur[at..pos]);
            changed.push(lines);
            next.push_str(new);
            lines += newlines;
            at = pos + old.len();
            if !all {
                break;
            }
        }
        next.push_str(&cur[at..]);
        cur = next;
    }
    changed.sort_unstable();
    changed.dedup();
    Ok((cur, changed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn outlines() {
        let js = "const rp = require('rustpress')();\nfunction render(a) {}\nconst load = async (x) => 1;\nclass Cart {}\nrp.addAction('init', f);\nrp.route('/cart', h);\n";
        assert_eq!(outline("plugin.js", js), "fn: render, load; class: Cart; hook: init; route: /cart");
        let php = "<?php\nfunction ct_boot() {}\nclass Ct_Store {\n  public static function get() {}\n}\nadd_action( 'init', 'ct_boot' );\n";
        assert_eq!(outline("p.php", php), "fn: ct_boot, get; class: Ct_Store; hook: init");
        let tpl = "{% extends \"parts/base.html\" %}{% block content %}{% include 'parts/card.html' %}{% endblock %}";
        assert_eq!(outline("templates/index.html", tpl), "extends: parts/base.html; block: content; includes: parts/card.html");
        assert!(outline("style.css", "/* Header */\n.a{}\n@media (max-width: 600px){.b{}}").starts_with("sections: Header; 3 rules, @media (max-width: 600px)"));
        // Sites to convert: Laravel routes and Blade views, a Next.js page.
        let routes = "<?php\nRoute::get('/', [HomeController::class, 'index']);\nRoute::view('/about', 'about');\nRoute::resource('posts', PostController::class);\n";
        assert_eq!(outline("routes/web.php", routes), "route: /, /about, posts");
        let blade =
            "@extends('layouts.app')\n@section('content')\n@include('partials.hero', ['a' => 1])\n<x-card title=\"Hi\"><x-slot name=\"h\"/><x-slot:title>T</x-slot:title></x-card>\n@endsection";
        assert_eq!(outline("resources/views/home.blade.php", blade), "extends: layouts.app; section: content; includes: partials.hero; components: card");
        assert!(list_import(Path::new("/nonexistent"), &[("a.png".into(), 10)]).contains("read_import_file"), "the import map names the import tools");
        assert_eq!(outline("app/page.tsx", "export default function Home() { return <main/> }\nexport const metadata = {};"), "fn: Home");
    }

    #[test]
    fn edits_exact_and_atomic() {
        let t = "a\nb\nc\nb\n";
        let (n, lines) = apply_edits(t, &[json!({"old": "c", "new": "C"})]).unwrap();
        assert_eq!((n.as_str(), lines), ("a\nb\nC\nb\n", vec![3]));
        assert!(apply_edits(t, &[json!({"old": "b", "new": "B"})]).unwrap_err().contains("2 times"));
        let (n, lines) = apply_edits(t, &[json!({"old": "b", "new": "B", "all": true})]).unwrap();
        assert_eq!((n.as_str(), lines), ("a\nB\nc\nB\n", vec![2, 4]));
        // All or nothing: the second edit fails, the first isn't kept.
        assert!(apply_edits(t, &[json!({"old": "a", "new": "A"}), json!({"old": "zz", "new": ""})]).unwrap_err().starts_with("Edit 2"));
        assert!(apply_edits(t, &[json!({"old": "", "new": "x"})]).is_err());
        // Later edits see earlier ones.
        assert_eq!(apply_edits("x", &[json!({"old": "x", "new": "y"}), json!({"old": "y", "new": "z"})]).unwrap().0, "z");
        // Line numbers with multi-line replacements before later matches.
        let (_, lines) = apply_edits("b\nb\n", &[json!({"old": "b", "new": "x\ny", "all": true})]).unwrap();
        assert_eq!(lines, vec![1, 3]);
    }

    #[test]
    fn edits_bounded_and_linear() {
        // Many matches: fast (was quadratic).
        let big = "a\n".repeat(200_000);
        let t = std::time::Instant::now();
        let (n, lines) = apply_edits(&big, &[json!({"old": "a", "new": "b", "all": true})]).unwrap();
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
        assert_eq!((lines.len(), lines[199_999]), (200_000, 200_000));
        assert!(n.starts_with("b\nb\n"));
        // A result past the file limit is refused before it is built.
        let long = "x".repeat(10_000);
        assert!(apply_edits(&big, &[json!({"old": "a", "new": long, "all": true})]).unwrap_err().contains("larger than"));
    }

    #[test]
    fn search_lines() {
        let d = std::env::temp_dir().join(format!("rp-codemap-{}", std::process::id()));
        std::fs::create_dir_all(d.join("templates")).unwrap();
        std::fs::write(d.join("templates/index.html"), "<h1>Shop</h1>\n<p>cart</p>\n<a>Cart link</a>\n").unwrap();
        std::fs::write(d.join("style.css"), ".cart{color:red}\n").unwrap();
        let files = vec![("style.css".to_string(), 17), ("templates/index.html".to_string(), 40)];
        let r = search(&d, &files, "cart", false, "", 0).unwrap();
        assert!(r.contains("style.css:\n    1: .cart") && r.contains("    2: <p>cart</p>") && r.contains("    3: <a>Cart link</a>") && r.contains("[3 matching lines in 2 files]"), "{r}");
        let r = search(&d, &files, "cart", false, "templates/", 1).unwrap();
        assert!(!r.contains("style.css") && r.contains("    1  <h1>Shop</h1>"), "{r}");
        assert!(search(&d, &files, "(", true, "", 0).is_err());
        assert!(search(&d, &files, "nothing-here", false, "", 0).unwrap().starts_with("No matches"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
