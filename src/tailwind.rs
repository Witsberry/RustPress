//! Tailwind CSS for themes, compiled ahead of time — never a CDN script, never per request.
//!
//! A theme opts in with a `Tailwind: tailwind.css` header in style.css (the input file, usually
//! `@import "tailwindcss";` plus `@theme` tokens). RustPress compiles it with the official
//! standalone Tailwind CLI into `assets/build.css` (minified) whenever templates, parts or the
//! input change; pages link it as `{{ theme_css }}`.
//!
//! The CLI is `tailwindcss` on PATH, `tailwind_binary` in rp-config.toml, or downloaded once
//! from the Tailwind GitHub releases into `rp-content/tools/`, checked against the release's
//! SHA-256 sums before it is ever run.

use crate::app::App;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

pub const OUTPUT: &str = "assets/build.css";
/// The Tailwind CLI RustPress downloads, and its SHA-256 for each build: pinned here, so a
/// changed or compromised upstream release is never run (its own checksum file proves nothing).
const FALLBACK_VERSION: &str = "v4.3.5";
const PINNED_SHA256: [(&str, &str); 7] = [
    ("tailwindcss-linux-x64", "e47695cee3f0d90623a91f3939b08bdee610eb5ad99340adff9d4145b284d6cc"),
    ("tailwindcss-linux-x64-musl", "bb050edd13f15006d872a9bb1772b908618a8df6806d30bf095cba26a09e640b"),
    ("tailwindcss-linux-arm64", "ffcd0d21dbd7c605dc12743ff0c0b47debc963c86b399674084c1c8f2c96ecad"),
    ("tailwindcss-linux-arm64-musl", "564dad3028c029b0c69042c66a7a79873ed7289b73fcb7b37973fbf79cb9a32f"),
    ("tailwindcss-macos-arm64", "f3f4f5d1727e2b693b8f1c9a1492b5dd87008c86ea286bee1589cb458e6235fc"),
    ("tailwindcss-macos-x64", "a63702686a3ed048b3135d84a73be49ea9d47f880c9b20e54b3ef60934ad8cdf"),
    ("tailwindcss-windows-x64.exe", "2803583268c53f4713e89943e211081fddb186c0a4a7d07b5c342c6ae853ec95"),
];

static BUILD_LOCK: Mutex<()> = Mutex::new(());
static LAST_CHECK: LazyLock<Mutex<HashMap<PathBuf, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The theme's Tailwind input file, if it uses Tailwind.
pub fn input(dir: &Path) -> Option<PathBuf> {
    let css = std::fs::read_to_string(dir.join("style.css")).ok()?;
    // At a character boundary: a multibyte letter across byte 4096 would panic on every page.
    let mut cut = css.len().min(4096);
    while !css.is_char_boundary(cut) {
        cut -= 1;
    }
    let v = crate::util::header_field(&css[..cut], "Tailwind")?;
    let rel = if v.is_empty() || v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true") { "tailwind.css".to_string() } else { v };
    // Only a .css file inside the theme (every .css file is checked before a build).
    if !rel.to_ascii_lowercase().ends_with(".css") {
        return None;
    }
    let rel = crate::ai::workspace::clean_rel(&rel).ok()?;
    let p = dir.join(rel);
    p.is_file().then_some(p)
}

fn asset_name() -> Option<String> {
    let name = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "tailwindcss-linux-x64",
        ("linux", "aarch64") => "tailwindcss-linux-arm64",
        ("macos", "aarch64") => "tailwindcss-macos-arm64",
        ("macos", "x86_64") => "tailwindcss-macos-x64",
        ("windows", "x86_64") => "tailwindcss-windows-x64.exe",
        _ => return None,
    };
    // Alpine and other musl systems can't run the glibc build.
    let musl = std::env::consts::OS == "linux" && ["/lib/ld-musl-x86_64.so.1", "/lib/ld-musl-aarch64.so.1"].iter().any(|p| std::path::Path::new(p).exists());
    Some(if musl { format!("{name}-musl") } else { name.to_string() })
}

fn tools_dir(app: &App) -> PathBuf {
    app.cfg.content_path().join("tools")
}

/// Find or fetch the Tailwind CLI.
pub fn cli(app: &App) -> Result<PathBuf, String> {
    if let Some(p) = crate::config::env("RP_TAILWIND", "RP_TAILWIND") {
        return Ok(PathBuf::from(p));
    }
    if let Some(p) = crate::ai::which("tailwindcss") {
        return Ok(PathBuf::from(p));
    }
    // Only the pinned version, written after its checksum matched (older downloads of "latest"
    // weren't checked against a pinned hash, so they aren't used).
    let pinned = tools_dir(app).join(format!("tailwindcss-{FALLBACK_VERSION}{}", if cfg!(windows) { ".exe" } else { "" }));
    if pinned.is_file() {
        return Ok(pinned);
    }
    download(app)
}

fn download(app: &App) -> Result<PathBuf, String> {
    let asset = asset_name().ok_or("Tailwind has no standalone build for this system; install `tailwindcss` and put it on PATH.")?;
    let agent = crate::util::http_config().timeout_global(Some(Duration::from_secs(120))).user_agent("rustpress").build().new_agent();
    // The version this build was tested with, checked against the hash pinned above.
    let tag = FALLBACK_VERSION;
    let base = format!("https://github.com/tailwindlabs/tailwindcss/releases/download/{tag}");
    let expected = PINNED_SHA256.iter().find(|(n, _)| *n == asset).map(|(_, h)| h.to_string());
    let expected = expected.ok_or("Tailwind has no pinned build for this system; install `tailwindcss` and put it on PATH.")?;
    let mut data = Vec::new();
    use std::io::Read;
    agent
        .get(&format!("{base}/{asset}"))
        .call()
        .map_err(|e| format!("Could not download Tailwind: {e}"))?
        .into_body()
        .into_reader()
        .take(300 << 20)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if crate::util::sha256_hex(&data) != expected {
        return Err("The downloaded Tailwind CLI failed its checksum and was discarded.".into());
    }
    std::fs::create_dir_all(tools_dir(app)).map_err(|e| e.to_string())?;
    let path = tools_dir(app).join(format!("tailwindcss-{tag}{}", if asset.ends_with(".exe") { ".exe" } else { "" }));
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    app.log(&format!("Tailwind CLI {tag} downloaded and verified"));
    Ok(path)
}

/// The newest modification time among the CSS sources, and the file that has it.
fn newest_source(dir: &Path, input: &Path) -> (SystemTime, PathBuf) {
    let mut newest = (std::fs::metadata(input).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), input.strip_prefix(dir).unwrap_or(input).to_path_buf());
    for rel in crate::archive::files(dir) {
        let r = rel.to_string_lossy();
        let relevant = r.ends_with(".html") || r.ends_with(".js") || r.ends_with(".json") || r == "style.css";
        if relevant {
            if let Ok(t) = std::fs::metadata(dir.join(&rel)).and_then(|m| m.modified()) {
                if t > newest.0 {
                    newest = (t, rel);
                }
            }
        }
    }
    newest
}

/// At-rules theme CSS may use. Anything else (`@plugin`, `@config`, `@reference`, unknown or
/// escaped names) is refused: Tailwind can load JavaScript or read files through those.
const ALLOWED_AT_RULES: &[&str] = &[
    "import",
    "source",
    "theme",
    "layer",
    "apply",
    "utility",
    "variant",
    "custom-variant",
    "media",
    "supports",
    "font-face",
    "keyframes",
    "-webkit-keyframes",
    "container",
    "property",
    "page",
    "charset",
    "starting-style",
    "scope",
    "counter-style",
    "font-feature-values",
    "font-palette-values",
    "view-transition",
    "position-try",
    "tailwind",
];

/// A small CSS lexer: the at-rules in `css`, each with its prelude (the text up to `{` or `;`),
/// skipping comments and strings the way CSS does (a `/*` inside a string is not a comment).
fn at_rules(css: &str) -> Vec<(String, String)> {
    let b: Vec<char> = css.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            '/' if b.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            q @ ('"' | '\'') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    if b[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            '\\' => i += 2,
            '@' => {
                // The name, with CSS escapes decoded (`\70lugin` is `plugin`).
                i += 1;
                let mut name = String::new();
                while i < b.len() {
                    let c = b[i];
                    if c == '\\' {
                        let mut hex = String::new();
                        i += 1;
                        while i < b.len() && hex.len() < 6 && b[i].is_ascii_hexdigit() {
                            hex.push(b[i]);
                            i += 1;
                        }
                        if hex.is_empty() {
                            if let Some(c) = b.get(i) {
                                name.push(*c);
                            }
                            i += 1;
                        } else {
                            name.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
                            if b.get(i).is_some_and(|c| c.is_whitespace()) {
                                i += 1;
                            }
                        }
                    } else if c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() {
                        name.push(c);
                        i += 1;
                    } else {
                        break;
                    }
                }
                // The prelude, with strings kept and comments removed.
                let mut prelude = String::new();
                while i < b.len() && b[i] != '{' && b[i] != ';' && b[i] != '}' {
                    if b[i] == '/' && b.get(i + 1) == Some(&'*') {
                        i += 2;
                        while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                            i += 1;
                        }
                        i += 2;
                        prelude.push(' ');
                        continue;
                    }
                    if b[i] == '"' || b[i] == '\'' {
                        let q = b[i];
                        prelude.push(q);
                        i += 1;
                        while i < b.len() && b[i] != q {
                            if b[i] == '\\' {
                                prelude.push(b[i]);
                                i += 1;
                            }
                            if let Some(c) = b.get(i) {
                                prelude.push(*c);
                            }
                            i += 1;
                        }
                        prelude.push(q);
                        i += 1;
                        continue;
                    }
                    prelude.push(b[i]);
                    i += 1;
                }
                out.push((name.to_lowercase(), prelude.trim().to_string()));
            }
            _ => i += 1,
        }
    }
    out
}

/// The first quoted string or url(…) target in a prelude.
/// A glob's brace alternatives ("a/{b,c/{d,e}}" is a/b, a/c/d, a/c/e); None for a range, an
/// unbalanced brace or more than 256 paths.
fn expand_braces(t: &str) -> Option<Vec<String>> {
    // A handful of groups at most: deep nesting would recurse once per level.
    if t.matches('{').count() > 8 {
        return None;
    }
    let Some(open) = t.find('{') else {
        return (!t.contains('}')).then(|| vec![t.to_string()]);
    };
    // The matching close and the top-level commas between.
    let (mut depth, mut close, mut cuts) = (0, None, vec![open]);
    for (i, c) in t.char_indices().skip_while(|(i, _)| *i < open) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => cuts.push(i),
            _ => {}
        }
    }
    let close = close?;
    cuts.push(close);
    let inner = &t[open + 1..close];
    if inner.contains("..") && cuts.len() == 2 {
        return None;
    }
    let (head, tail) = (&t[..open], &t[close + 1..]);
    let mut out = Vec::new();
    for w in cuts.windows(2) {
        for rest in expand_braces(&format!("{head}{}{tail}", &t[w[0] + 1..w[1]]))? {
            out.push(rest);
            if out.len() > 256 {
                return None;
            }
        }
    }
    Some(out)
}

fn first_target(prelude: &str) -> Option<String> {
    let p = prelude.trim_start();
    let p = p.strip_prefix("url(").map(str::trim_start).unwrap_or(p);
    let q = p.chars().next()?;
    if q == '"' || q == '\'' {
        let rest = &p[1..];
        return rest.find(q).map(|e| rest[..e].to_string());
    }
    let end = p.find(|c: char| c == ')' || c.is_whitespace() || c == ';').unwrap_or(p.len());
    (end > 0).then(|| p[..end].to_string())
}

/// Tailwind can load JavaScript (`@plugin`, `@config`) and read files named in the CSS
/// (`@import`, `@source`, `@reference`, `source(…)`). Theme CSS is written by agents and uploaders,
/// so only an allow-list of at-rules and paths inside the theme are accepted.
pub fn check_css(dir: &Path) -> Result<(), String> {
    // Bare imports (`tailwindcss`, `tailwindcss/…`) resolve through node_modules folders, whose
    // package.json can point them at any file, of any extension, that then isn't checked here. The
    // CLI has Tailwind built in: a theme (or a workspace project beside it) never needs one.
    if let Some(n) = node_modules_in(dir).or_else(|| dir.parent().map(|p| p.join("node_modules")).filter(|p| p.symlink_metadata().is_ok())) {
        return Err(format!("{}: a node_modules folder can't be part of a Tailwind theme (the CLI has Tailwind built in). Remove it.", n.strip_prefix(dir).unwrap_or(&n).display()));
    }
    // Tailwind expands braces ("{..,x}" is "..", "{/,x}" an absolute path) before reading: each
    // alternative is checked, so every path scanned is a path checked. Ranges ("{a..z}" could make
    // "/" and "."), character classes and negation are refused. `*` and `?` stay in it.
    let plain = |t: &str| {
        crate::ai::workspace::clean_rel(t).is_ok() && !t.contains(['{', '}', '[', ']', '!', ':', '\\']) && !t.starts_with('/') && !t.split('/').any(|s| s == "node_modules")
    };
    let inside = |t: &str| expand_braces(t).is_some_and(|all| all.iter().all(|a| plain(a)));
    // Every .css file, also in node_modules/ and target/ (the package walker skips those, and the
    // input or an import could point there).
    for rel in css_files(dir) {
        let r = rel.to_string_lossy().replace('\\', "/");
        if !r.to_ascii_lowercase().ends_with(".css") || r == OUTPUT {
            continue;
        }
        let text = std::fs::read_to_string(dir.join(&rel)).unwrap_or_default();
        for (name, prelude) in at_rules(&text) {
            let bad = |why: &str| Err(format!("{r}: `@{name} {}` isn't allowed: {why}", prelude.chars().take(80).collect::<String>()));
            if !ALLOWED_AT_RULES.contains(&name.as_str()) {
                return bad("theme CSS can't use this at-rule (@plugin, @config and @reference would run code or read files on the server)");
            }
            let lower = prelude.to_ascii_lowercase();
            if name == "import" {
                let Some(t) = first_target(&prelude) else { return bad("give the file to import") };
                // A theme file must exist next to the importing file: a bare name that doesn't would be
                // looked up as a package in node_modules folders above the theme.
                let here = dir.join(&rel).parent().map(|p| p.join(t.trim_start_matches("./"))).unwrap_or_default();
                let own = inside(&t) && t.to_ascii_lowercase().ends_with(".css") && here.is_file() && here.starts_with(dir);
                let ok = matches!(t.as_str(), "tailwindcss" | "tailwindcss/index.css" | "tailwindcss/theme.css" | "tailwindcss/preflight.css" | "tailwindcss/utilities.css") || own;
                if !ok {
                    return bad("only Tailwind and the theme's own .css files can be imported");
                }
            }
            // `source("…")` (on @import, @tailwind or any other at-rule) may only point inside the
            // theme (or none).
            let mut from = 0;
            while let Some(pos) = lower[from..].find("source(").map(|p| p + from) {
                let arg = first_target(&prelude[pos + 7..]).unwrap_or_default();
                if arg != "none" && !inside(&arg) {
                    return bad("source() may only point at the theme's own files");
                }
                from = pos + 7;
            }
            if name == "source" {
                let rest = lower.strip_prefix("not").map(str::trim_start).unwrap_or(&lower);
                if !rest.starts_with("inline(") {
                    let Some(t) = first_target(&prelude[prelude.len() - rest.len()..]) else { return bad("give the files to scan") };
                    if !inside(&t) {
                        return bad("@source may only point at the theme's own files");
                    }
                }
            }
        }
    }
    Ok(())
}

/// Every `.css` file under `dir` (relative): hidden files and links skipped, nothing else.
/// The first `node_modules` anywhere in the folder (hidden folders and links included).
fn node_modules_in(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if e.file_name().eq_ignore_ascii_case("node_modules") {
                return Some(e.path());
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(e.path());
            }
        }
    }
    None
}

fn css_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() || e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if ft.is_dir() {
                stack.push(e.path());
            } else if e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("css")) {
                if let Ok(rel) = e.path().strip_prefix(dir) {
                    out.push(rel.to_path_buf());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod css_tests {
    /// CSS hidden in folders the package walker skips is still checked (audit 2026-12).
    #[test]
    fn checks_css_in_skipped_folders() {
        let base = std::env::temp_dir().join(format!("rp-css-skip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (sub, file, css) in [("node_modules", "in.css", "@plugin \"../evil.js\";"), ("target", "a.css", "@config \"./t.js\";")] {
            let dir = base.join(sub);
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            std::fs::write(dir.join("style.css"), format!("/*\nTheme Name: X\nTailwind: {sub}/{file}\n*/")).unwrap();
            std::fs::write(dir.join(sub).join(file), css).unwrap();
            assert!(super::check_css(&dir).is_err(), "{sub}");
        }
        let _ = std::fs::remove_dir_all(base.join("node_modules"));
        // A package's non-.css file reached through `tailwindcss/…` (the CLI resolves it from the
        // theme's own node_modules) and any node_modules at all.
        let dir = base.join("subpath");
        std::fs::create_dir_all(dir.join("node_modules/tailwindcss")).unwrap();
        std::fs::write(dir.join("node_modules/tailwindcss/README"), "@plugin \"../../x.js\";").unwrap();
        std::fs::write(dir.join("tailwind.css"), "@import \"tailwindcss\";\n@import \"tailwindcss/README\";").unwrap();
        assert!(super::check_css(&dir).is_err());
        let _ = std::fs::remove_dir_all(dir.join("node_modules"));
        assert!(super::check_css(&dir).is_err(), "tailwindcss/README isn't a Tailwind stylesheet");
        std::fs::write(dir.join("tailwind.css"), "@import \"tailwindcss/theme.css\";").unwrap();
        assert!(super::check_css(&dir).is_ok());
        std::fs::create_dir_all(dir.join(".x/node_modules")).unwrap();
        assert!(super::check_css(&dir).is_err(), "hidden node_modules");
        let _ = std::fs::remove_dir_all(&dir);
        // Paths Tailwind expands before reading (braces), and source() on any at-rule (audit 2026-12).
        let dir = base.join("braces");
        std::fs::create_dir_all(&dir).unwrap();
        for css in [
            "@tailwind utilities source(\"/etc\");",
            "@source \"{..,x}/secret\";",
            "@import \"tailwindcss\" source(\"{..,x}/secret\");",
            "@source \"{/,x}etc/passwd\";",
            "@source \"[.][.]/x\";",
        ] {
            std::fs::write(dir.join("tailwind.css"), css).unwrap();
            assert!(super::check_css(&dir).is_err(), "{css}");
        }
        std::fs::write(dir.join("tailwind.css"), "@import \"tailwindcss\" source(\"./templates\");\n@source \"./parts/**/*.html\";").unwrap();
        assert!(super::check_css(&dir).is_ok(), "the theme's own files, with globs");
        assert!(super::expand_braces(&format!("{}{}", "{".repeat(100_000), "}".repeat(100_000))).is_none());
        for css in ["@source \"{a..z}/x\";", "@source \"./{parts,{a,..}}/x\";", "@source \"./{parts\";"] {
            std::fs::write(dir.join("tailwind.css"), css).unwrap();
            assert!(super::check_css(&dir).is_err(), "{css}");
        }
        std::fs::write(dir.join("tailwind.css"), "@source \"./{parts,templates}/**/*.{html,j2}\";").unwrap();
        assert!(super::check_css(&dir).is_ok(), "braces whose every path is the theme's own");
        let _ = std::fs::remove_dir_all(&dir);
        // A bare import that isn't a theme file would be looked up as a package.
        let dir = base.join("bare");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tailwind.css"), "@import \"tailwindcss\";\n@import \"evil-pkg.css\";").unwrap();
        assert!(super::check_css(&dir).is_err());
        std::fs::write(dir.join("evil-pkg.css"), ".a{color:red}").unwrap();
        assert!(super::check_css(&dir).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn header_cut_at_a_character_boundary() {
        let dir = std::env::temp_dir().join(format!("rp-tw-utf8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut css = String::from("/*\nTheme Name: X\n");
        css.push_str(&"a".repeat(4095 - css.len()));
        css.push_str("é more */");
        std::fs::write(dir.join("style.css"), css).unwrap();
        assert!(super::input(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_hidden_at_rules() {
        let names = |css: &str| super::at_rules(css).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert!(names(r#".a{content:"/*"} @plugin "./evil.js"; .b{content:"*/"}"#).contains(&"plugin".to_string()));
        assert!(names(r"@\70lugin './x.js';").contains(&"plugin".to_string()));
        assert!(names("@PLUGIN './x.js';").contains(&"plugin".to_string()));
        assert!(!names(r#".a{content:"@plugin x"}"#).contains(&"plugin".to_string()));
        assert_eq!(super::first_target(r#"url("a.css") layer(x)"#).as_deref(), Some("a.css"));
        assert_eq!(super::first_target("'tailwindcss' source('../..')").as_deref(), Some("tailwindcss"));
    }

    #[test]
    fn the_starter_theme_passes() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled/starters/tailwind");
        super::check_css(&dir).unwrap();
    }

    #[test]
    fn refuses_escapes_out_of_the_theme() {
        let d = std::env::temp_dir().join(format!("rp-css-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for bad in [
            r#".a{content:"/*"} @plugin "./x.js"; .b{content:"*/"}"#,
            r"@\70lugin './x.js';",
            "@import 'tailwindcss' source('/');",
            "@import 'tailwindcss/../../x.css';",
            "@source '../../';",
            "@config './t.js';",
            "@import url(https://x.y/a.css);",
        ] {
            std::fs::write(d.join("t.css"), bad).unwrap();
            assert!(super::check_css(&d).is_err(), "not caught: {bad}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Compile the theme's CSS now.
pub fn build(app: &App, dir: &Path) -> Result<String, String> {
    let input = input(dir).ok_or("This theme doesn't use Tailwind (no “Tailwind:” header in style.css).")?;
    check_css(dir)?;
    build_with(&cli(app)?, dir, &input)
}

fn build_with(cli: &Path, dir: &Path, input: &Path) -> Result<String, String> {
    let _g = BUILD_LOCK.lock();
    let out = dir.join(OUTPUT);
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let before = std::fs::read(&out).ok().map(|b| crate::util::sha256_hex(&b));
    // In the bubblewrap sandbox when the server has it (no network, the theme read-only, only the
    // output folder writable): check_css keeps code out of the CSS, this keeps a miss harmless.
    // Without bubblewrap (most shared hosting) the check alone stands.
    // Whether bubblewrap works here is found out once, with a harmless program: never by running
    // the CLI unsandboxed after it ran (or failed) in the sandbox, which code inside could force.
    let output = match sandbox(cli, dir, &out) {
        Some(c) => run_cli(c, dir, input, &out)?,
        None => {
            crate::logs::warning(
                "tailwind",
                &format!("Building {} without the bubblewrap sandbox (not installed in a system folder, or not allowed on this host): only RustPress's CSS check protects this build.", dir.display()),
            );
            run_cli(std::process::Command::new(cli), dir, input, &out)?
        }
    };
    finish(output, dir, input, &out, before)
}

/// bubblewrap around the Tailwind CLI, or None where it isn't available.
fn sandbox(cli: &Path, dir: &Path, out: &Path) -> Option<std::process::Command> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let bwrap = crate::ai::agent::system_bwrap()?;
    let base = |c: &mut std::process::Command| {
        c.args(["--die-with-parent", "--unshare-all", "--new-session", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
        for sys in ["/usr", "/bin", "/sbin", "/lib", "/lib64", "/lib32", "/etc/ld.so.cache", "/etc/passwd", "/etc/group"] {
            c.args(["--ro-bind-try", sys, sys]);
        }
    };
    // Some hosts forbid the namespaces bubblewrap needs: probe once with `true`.
    static WORKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let works = *WORKS.get_or_init(|| {
        let mut p = std::process::Command::new(&bwrap);
        base(&mut p);
        p.arg("true").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        p.status().is_ok_and(|s| s.success())
    });
    if !works {
        return None;
    }
    let mut c = std::process::Command::new(bwrap);
    base(&mut c);
    let cli_dir = cli.parent()?;
    c.arg("--ro-bind").arg(cli_dir).arg(cli_dir);
    c.arg("--ro-bind").arg(dir).arg(dir);
    let out_dir = out.parent()?;
    c.arg("--bind").arg(out_dir).arg(out_dir);
    c.arg("--chdir").arg(dir);
    c.arg(cli);
    Some(c)
}

fn run_cli(mut cmd: std::process::Command, dir: &Path, input: &Path, out: &Path) -> Result<std::process::Output, String> {
    // No settings or secrets from the server's environment.
    cmd.env_clear();
    for k in ["PATH", "HOME", "USERPROFILE", "SYSTEMROOT", "TEMP", "TMP", "TMPDIR"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let mut child = cmd
        .current_dir(dir)
        .arg("-i")
        .arg(input)
        .arg("-o")
        .arg(out)
        .arg("--minify")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run Tailwind: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > Duration::from_secs(90) => {
                let _ = child.kill();
                return Err("Tailwind took too long and was stopped.".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
    child.wait_with_output().map_err(|e| e.to_string())
}

fn finish(output: std::process::Output, dir: &Path, input: &Path, out: &Path, before: Option<String>) -> Result<String, String> {
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Tailwind failed: {}", err.lines().filter(|l| !l.trim().is_empty()).take(6).collect::<Vec<_>>().join(" ")));
    }
    // The Tailwind CLI leaves the output untouched when the CSS comes out the same, so its
    // mtime would stay older than the sources and every check would build again. Mark it as
    // up to date (not before the newest source, in case a source's clock is ahead).
    let newest = newest_source(dir, input).0;
    if let Ok(f) = std::fs::File::options().write(true).open(&out) {
        let _ = f.set_modified(SystemTime::now().max(newest));
    }
    let after = std::fs::read(&out).ok().map(|b| crate::util::sha256_hex(&b));
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    if before == after {
        return Ok(format!("{OUTPUT} is up to date ({}).", crate::util::size_format(size)));
    }
    crate::pagecache::content_changed_by("theme CSS rebuilt"); // pages link the new CSS
    Ok(format!("Built {OUTPUT} ({}).", crate::util::size_format(size)))
}

/// Rebuild when a source is newer than the output. Cheap to call per request: it looks at
/// the files at most every few seconds per theme.
pub fn ensure_built(app: &App, dir: &Path) {
    if app.read_only() {
        return; // read-only mode: the theme's CSS as built (nothing is written to the theme)
    }
    let Some(input) = input(dir) else { return };
    {
        let mut last = LAST_CHECK.lock();
        if last.get(dir).is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        last.insert(dir.to_path_buf(), Instant::now());
    }
    let out = dir.join(OUTPUT);
    let built = std::fs::metadata(&out).and_then(|m| m.modified()).ok();
    let (newest, file) = newest_source(dir, &input);
    if built.is_some_and(|b| b >= newest) {
        return;
    }
    let why = if built.is_some() { format!("{} changed", file.display()) } else { format!("{OUTPUT} missing") };
    match build(app, dir) {
        Ok(msg) => app.log(&format!("tailwind: {} — {why}: {msg}", dir.display())),
        Err(e) => app.log(&format!("tailwind: {} — {why}: {e}", dir.display())),
    }
}

#[cfg(all(test, unix))]
mod build_tests {
    use std::time::{Duration, SystemTime};

    /// The Tailwind CLI skips writing identical output; a build must still mark the output
    /// current and must not empty the page cache (issue #1).
    #[test]
    fn unchanged_output_is_marked_current_and_keeps_the_cache() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("rp-tw-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("assets")).unwrap();
        std::fs::write(d.join("tailwind.css"), "@import \"tailwindcss\";").unwrap();
        std::fs::write(d.join("index.html"), "<p class=\"p-4\"></p>").unwrap();
        std::fs::write(d.join(super::OUTPUT), "p{padding:1rem}").unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options().write(true).open(d.join(super::OUTPUT)).unwrap().set_modified(old).unwrap();
        // A CLI that, like Tailwind on identical CSS, leaves the output alone.
        let cli = d.join("fake-tailwind");
        std::fs::write(&cli, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();

        // Other tests running at the same time empty the cache for their own reasons: count ours.
        let ours = || crate::pagecache::recent_reasons().iter().filter(|(_, r)| r == "theme CSS rebuilt").count();
        let reasons = ours();
        let msg = super::build_with(&cli, &d, &d.join("tailwind.css")).unwrap();
        assert!(msg.contains("up to date"), "{msg}");
        let built = std::fs::metadata(d.join(super::OUTPUT)).unwrap().modified().unwrap();
        assert!(built >= super::newest_source(&d, &d.join("tailwind.css")).0, "output still older than its sources");
        assert!(ours() <= reasons, "page cache emptied for identical CSS");

        // A real change still empties it.
        std::fs::write(&cli, "#!/bin/sh\necho 'p{padding:2rem}' > assets/build.css\n").unwrap();
        let msg = super::build_with(&cli, &d, &d.join("tailwind.css")).unwrap();
        assert!(msg.starts_with("Built"), "{msg}");
        assert!(crate::pagecache::recent_reasons().iter().any(|(_, r)| r == "theme CSS rebuilt"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
