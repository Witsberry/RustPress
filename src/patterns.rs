//! Theme sections (block patterns): ready-made block markup a theme ships in `patterns/*.html`,
//! offered in the block editor's insert menu under "Sections".
//!
//! A file starts with a header comment, then block markup:
//!
//! ```html
//! <!--
//! Title: Hero with image
//! Keywords: hero, banner, intro
//! Category: Hero
//! Description: A large heading, a line of text and a button over an image.
//! -->
//! <!-- wp:group {"className":"hero"} --> … <!-- /wp:group -->
//! ```
//!
//! `{{ theme_url }}` / `{{ theme_uri }}` (the folder the file is in, for its images; with and
//! without the closing slash, as in templates), `{{ site.home }}` and
//! `{{ year }}` are filled in; nothing else runs. A child theme's file replaces its parent's
//! file of the same name. Inserted sections are ordinary blocks: saving them goes through the
//! same checks as anything typed into the editor.

use crate::app::App;
use serde::Serialize;
use std::path::Path;

/// Largest pattern file read.
pub const MAX_FILE: u64 = 64 * 1024;
/// Most patterns offered.
pub const MAX_COUNT: usize = 200;
/// All patterns together (they are sent with every editor page).
pub const MAX_TOTAL: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Pattern {
    /// File name without `.html`.
    pub name: String,
    pub title: String,
    pub keywords: String,
    pub category: String,
    pub description: String,
    pub markup: String,
}

/// The header comment and the markup after it. None: no header comment at the start.
pub fn split(text: &str) -> Option<(&str, &str)> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    let rest = t.strip_prefix("<!--")?;
    // A block comment is markup, not a header.
    if rest.trim_start().starts_with("wp:") || rest.trim_start().starts_with("/wp:") {
        return None;
    }
    let end = rest.find("-->")?;
    Some((&rest[..end], rest[end + 3..].trim()))
}

fn field(head: &str, name: &str) -> String {
    let v = crate::util::header_field(head, name).unwrap_or_default();
    v.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// Parse one pattern file. Err: why it is left out.
pub fn parse(name: &str, text: &str) -> Result<Pattern, String> {
    let (head, markup) = split(text).ok_or("no header comment (<!-- Title: … -->) at the start")?;
    let title = field(head, "Title");
    if title.is_empty() {
        return Err("no Title: in the header comment".into());
    }
    if markup.is_empty() {
        return Err("no block markup after the header".into());
    }
    unbalanced(markup).map_or(Ok(()), Err)?;
    Ok(Pattern { name: name.to_string(), title, keywords: field(head, "Keywords"), category: field(head, "Category"), description: field(head, "Description"), markup: markup.to_string() })
}

/// Block comments that don't pair up (`<!-- wp:x -->` without `<!-- /wp:x -->`, or the reverse).
pub fn unbalanced(markup: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"<!--\s+(/)?wp:([a-z][a-z0-9_-]*/)?([a-z][a-z0-9_-]*)\s+(?:\{(?:[^-]|-[^-]|--[^>])*?\}\s+)?(/)?-->").unwrap());
    let mut stack: Vec<String> = Vec::new();
    for c in RE.captures_iter(markup) {
        let name = format!("{}{}", c.get(2).map_or("core/", |m| m.as_str()), &c[3]);
        if c.get(4).is_some() {
            continue;
        }
        if c.get(1).is_some() {
            match stack.pop() {
                Some(open) if open == name => {}
                Some(open) => return Some(format!("<!-- wp:{open} --> is closed by <!-- /wp:{name} -->")),
                None => return Some(format!("<!-- /wp:{name} --> closes nothing")),
            }
        } else {
            stack.push(name);
        }
    }
    stack.pop().map(|open| format!("<!-- wp:{open} --> is never closed"))
}

/// The `.html` files in a theme's `patterns/` folder, sorted. Only regular files directly in
/// the folder: no links, no subfolders.
fn files(dir: &Path) -> Vec<(String, std::path::PathBuf)> {
    let pdir = dir.join("patterns");
    if !std::fs::symlink_metadata(&pdir).is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let mut out: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(&pdir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let f = e.file_name().to_string_lossy().to_string();
            let stem = f.strip_suffix(".html")?;
            (!stem.is_empty() && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then(|| (stem.to_string(), e.path()))
        })
        .collect();
    out.sort();
    out.truncate(MAX_COUNT);
    out
}

/// The patterns in one theme folder, with what was left out and why. `theme_uri` fills
/// `{{ theme_uri }}`; `home` fills `{{ site.home }}`.
pub fn read_dir(dir: &Path, theme_uri: &str, home: &str, year: &str) -> (Vec<Pattern>, Vec<String>) {
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let mut total = 0;
    for (name, path) in files(dir) {
        // Read at most one byte past the limit, whatever the file's size says.
        let mut bytes = Vec::new();
        let read = std::fs::File::open(&path).and_then(|f| std::io::Read::read_to_end(&mut std::io::Read::take(f, MAX_FILE + 1), &mut bytes));
        if read.is_err() || bytes.len() as u64 > MAX_FILE {
            skipped.push(format!("patterns/{name}.html: larger than {} KB", MAX_FILE / 1024));
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            skipped.push(format!("patterns/{name}.html: not UTF-8 text"));
            continue;
        };
        match parse(&name, &text) {
            Ok(mut p) => {
                p.markup = fill(&p.markup, theme_uri, home, year);
                if total + p.markup.len() > MAX_TOTAL {
                    skipped.push(format!("patterns/{name}.html: the theme's sections pass {} KB together", MAX_TOTAL / 1024));
                    continue;
                }
                total += p.markup.len();
                out.push(p);
            }
            Err(e) => skipped.push(format!("patterns/{name}.html: {e}")),
        }
    }
    (out, skipped)
}

fn fill(markup: &str, theme_uri: &str, home: &str, year: &str) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\{\{\s*(theme_uri|theme_url|site\.home|year)\s*\}\}").unwrap());
    RE.replace_all(markup, |c: &regex::Captures| match &c[1] {
        "theme_uri" => theme_uri.trim_end_matches('/').to_string(),
        // As in templates: the folder with a slash at the end.
        "theme_url" => format!("{}/", theme_uri.trim_end_matches('/')),
        "site.home" => home.trim_end_matches('/').to_string(),
        _ => year.to_string(),
    })
    .to_string()
}

/// Child first, then parent; a child's file hides the parent's of the same name. Within the
/// count and total limits.
pub fn merge(lists: Vec<Vec<Pattern>>) -> Vec<Pattern> {
    let mut out: Vec<Pattern> = Vec::new();
    let mut total = 0;
    for p in lists.into_iter().flatten() {
        if out.len() >= MAX_COUNT {
            break;
        }
        if out.iter().any(|o| o.name == p.name) || total + p.markup.len() > MAX_TOTAL {
            continue;
        }
        total += p.markup.len();
        out.push(p);
    }
    out
}

/// The active theme's sections (and its parent's), for the block editor. None while a
/// workspace theme is previewed: its files aren't approved, and their signed preview URLs would
/// end up in published posts.
pub fn for_editor(app: &App) -> Vec<Pattern> {
    if crate::themes::previewing(app) {
        return Vec::new();
    }
    let Some(t) = crate::themes::active(app) else { return Vec::new() };
    let home = app.home_url("/");
    let year = crate::util::now_local(app.gmt_offset()).format("%Y").to_string();
    let mut lists = Vec::new();
    for (i, dir) in crate::themes::dirs(app).into_iter().enumerate() {
        // Each file's images from the folder it is in: the theme's, then its parent's.
        let uri = app.content_url(&format!("themes/{}", if i == 0 { &t.slug } else { &t.template }));
        // What is left out, and why, is for check_project to report.
        lists.push(read_dir(&dir, &uri, &home, &year).0);
    }
    merge(lists)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERO: &str = "<!--\nTitle: Hero\nKeywords: banner, intro\nCategory: Hero\n-->\n<!-- wp:group {\"className\":\"hero\"} -->\n<div class=\"wp-block-group hero\"><!-- wp:image -->\n<figure class=\"wp-block-image\"><img src=\"{{ theme_uri }}/assets/a.png\" alt=\"\"/></figure>\n<!-- /wp:image --></div>\n<!-- /wp:group -->\n";

    #[test]
    fn parses_header_and_markup() {
        let p = parse("hero", HERO).unwrap();
        assert_eq!((p.title.as_str(), p.keywords.as_str(), p.category.as_str()), ("Hero", "banner, intro", "Hero"));
        assert!(p.markup.starts_with("<!-- wp:group") && p.markup.ends_with("<!-- /wp:group -->"));
        assert!(parse("x", "<!-- wp:paragraph --><p>a</p><!-- /wp:paragraph -->").is_err(), "a block comment is not a header");
        assert!(parse("x", "<!--\nKeywords: a\n-->\n<!-- wp:spacer /-->").unwrap_err().contains("Title"));
        assert!(parse("x", "<!--\nTitle: A\n-->\n<!-- wp:group --><div></div>").unwrap_err().contains("never closed"));
        assert!(parse("x", "<!--\nTitle: A\n-->\n<!-- wp:group --><!-- /wp:columns -->").unwrap_err().contains("closed by"));
        assert!(parse("x", "<!--\nTitle: A\n-->\n<!-- wp:spacer /--><!-- wp:acme/box --><!-- /wp:acme/box -->").is_ok());
        // Only the header comment is read for fields.
        assert_eq!(parse("x", "<!--\nTitle: A\n-->\n<p>Title: B</p>").unwrap().title, "A");
    }

    #[test]
    fn child_first_limits_and_placeholders() {
        let base = std::env::temp_dir().join(format!("rp-patterns-{}", std::process::id()));
        let (child, parent) = (base.join("child"), base.join("parent"));
        for d in [&child, &parent] {
            std::fs::create_dir_all(d.join("patterns/sub")).unwrap();
        }
        std::fs::write(parent.join("patterns/hero.html"), HERO).unwrap();
        std::fs::write(
            parent.join("patterns/cta.html"),
            "<!--\nTitle: Call to action\n-->\n<!-- wp:buttons --><div class=\"wp-block-buttons\"><a href=\"{{site.home}}/contact\">{{ year }}</a><img src=\"{{ theme_url }}b.png\"></div><!-- /wp:buttons -->",
        )
        .unwrap();
        std::fs::write(child.join("patterns/hero.html"), HERO.replace("Title: Hero", "Title: Child hero")).unwrap();
        std::fs::write(child.join("patterns/big.html"), format!("<!--\nTitle: Big\n-->\n<p>{}</p>", "x".repeat(MAX_FILE as usize))).unwrap();
        std::fs::write(child.join("patterns/notes.txt"), "ignored").unwrap();
        std::fs::write(child.join("patterns/sub/deep.html"), HERO).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(parent.join("patterns/cta.html"), child.join("patterns/linked.html")).unwrap();
        let (c, skipped) = read_dir(&child, "https://ex.test/c/themes/kid/", "https://ex.test/", "2026");
        let (p, _) = read_dir(&parent, "https://ex.test/c/themes/base", "https://ex.test/", "2026");
        assert!(skipped.iter().any(|s| s.contains("big.html") && s.contains("64 KB")), "{skipped:?}");
        let all = merge(vec![c, p]);
        let names: Vec<_> = all.iter().map(|p| (p.name.as_str(), p.title.as_str())).collect();
        assert_eq!(names, vec![("hero", "Child hero"), ("cta", "Call to action")]);
        assert!(all[0].markup.contains("src=\"https://ex.test/c/themes/kid/assets/a.png\""), "{}", all[0].markup);
        assert!(all[1].markup.contains("href=\"https://ex.test/contact\">2026<") && all[1].markup.contains("src=\"https://ex.test/c/themes/base/b.png\""), "{}", all[1].markup);
        let _ = std::fs::remove_dir_all(base);
    }

    /// While a workspace theme is previewed, its unapproved sections (and their signed preview
    /// URLs) are not offered; the installed theme's are, with their public URL.
    #[test]
    fn no_sections_while_previewing() {
        let app = crate::testsite::site("patterns-preview");
        let active = crate::themes::active(&app).unwrap();
        std::fs::create_dir_all(active.dir.join("patterns")).unwrap();
        std::fs::write(active.dir.join("patterns/hero.html"), HERO).unwrap();
        let kid = crate::ai::workspace::project_dir(&app, "kid").unwrap();
        std::fs::create_dir_all(kid.join("patterns")).unwrap();
        std::fs::create_dir_all(kid.join("templates")).unwrap();
        std::fs::write(kid.join("style.css"), "/*\nTheme Name: Kid\n*/\n").unwrap();
        std::fs::write(kid.join("templates/index.html"), "x").unwrap();
        std::fs::write(kid.join("patterns/hero.html"), HERO).unwrap();
        let installed = for_editor(&app);
        assert!(installed.len() == 1 && installed[0].markup.contains(&format!("/themes/{}/assets/a.png", active.slug)), "{installed:?}");
        assert!(crate::themes::with_preview("kid", || crate::themes::previewing(&app)), "the test previews the workspace theme");
        assert!(crate::themes::with_preview("kid", || for_editor(&app)).is_empty());
    }

    #[test]
    fn read_dir_holds_no_more_than_the_caps() {
        let d = std::env::temp_dir().join(format!("rp-patterns-many-{}", std::process::id()));
        std::fs::create_dir_all(d.join("patterns")).unwrap();
        let body = format!("<!--\nTitle: T\n-->\n<p>{}</p>", "x".repeat(60 * 1024));
        for i in 0..MAX_COUNT + 50 {
            std::fs::write(d.join(format!("patterns/p{i:04}.html")), &body).unwrap();
        }
        let (list, skipped) = read_dir(&d, "", "", "");
        assert!(list.len() <= MAX_COUNT && list.iter().map(|p| p.markup.len()).sum::<usize>() <= MAX_TOTAL, "{}", list.len());
        assert!(skipped.iter().any(|s| s.contains("together")), "{skipped:?}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn merge_caps_count_and_size() {
        let p = |i: usize, n: usize| Pattern { name: format!("p{i}"), title: "T".into(), keywords: String::new(), category: String::new(), description: String::new(), markup: "x".repeat(n) };
        assert_eq!(merge(vec![(0..MAX_COUNT + 5).map(|i| p(i, 1)).collect()]).len(), MAX_COUNT);
        let big = MAX_TOTAL / 2 + 1;
        assert_eq!(merge(vec![vec![p(0, big), p(1, big), p(2, 10)]]).len(), 2, "the one that doesn't fit is left out, smaller ones still fit");
    }
}
