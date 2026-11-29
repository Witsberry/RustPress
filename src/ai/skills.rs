//! Skills: instruction packs agents load when a task calls for them (design taste, accessibility,
//! SEO…). Built-in skills ship with RustPress; custom ones live in `rp-content/ai/skills/<name>/SKILL.md`
//! (the common SKILL.md format: frontmatter `name` + `description`, then Markdown). They work with
//! every provider, whether or not a command-line tool has its own skills installed.

use crate::app::App;
use serde_json::{json, Value};
use std::path::PathBuf;

const BUILTIN: &[&str] = &[
    include_str!("../../bundled/skills/design-taste.md"),
    include_str!("../../bundled/skills/accessibility.md"),
    include_str!("../../bundled/skills/seo.md"),
    include_str!("../../bundled/skills/web-performance.md"),
    include_str!("../../bundled/skills/secure-plugins.md"),
    include_str!("../../bundled/skills/copywriting.md"),
    include_str!("../../bundled/skills/wordpress-migration.md"),
    include_str!("../../bundled/skills/responsive-layout.md"),
    include_str!("../../bundled/skills/theme-builder.md"),
];

#[derive(Clone, Debug)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    /// "built-in", "custom", or "custom (replaces built-in)".
    pub source: String,
    pub dir: Option<PathBuf>,
}

/// Split `---\nname: x\ndescription: y\n---\nbody`.
pub fn parse(text: &str) -> Option<(String, String, String)> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    let rest = t.strip_prefix("---")?;
    let end = rest.find("\n---")?;
    let (front, body) = (&rest[..end], &rest[end + 4..]);
    let field = |k: &str| front.lines().find_map(|l| l.trim().strip_prefix(&format!("{k}:")).map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string())).unwrap_or_default();
    let name = slug(&field("name"));
    if name.is_empty() {
        return None;
    }
    Some((name, field("description"), body.trim_start_matches(['\r', '\n']).to_string()))
}

pub fn slug(s: &str) -> String {
    crate::ai::workspace::slug(s)
}

fn dir(app: &App) -> PathBuf {
    crate::ai::ai_dir(app).join("skills")
}

pub fn list(app: &App) -> Vec<Skill> {
    let mut out: Vec<Skill> = BUILTIN.iter().filter_map(|t| parse(t)).map(|(name, description, body)| Skill { name, description, body, source: "built-in".into(), dir: None }).collect();
    if let Ok(rd) = std::fs::read_dir(dir(app)) {
        for e in rd.flatten() {
            let Ok(text) = std::fs::read_to_string(e.path().join("SKILL.md")) else { continue };
            let Some((name, description, body)) = parse(&text) else { continue };
            let replaces = out.iter().position(|s| s.name == name);
            let s = Skill { name, description, body, source: if replaces.is_some() { "custom (replaces built-in)".into() } else { "custom".into() }, dir: Some(e.path()) };
            match replaces {
                Some(i) => out[i] = s,
                None => out.push(s),
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn get(app: &App, name: &str) -> Option<Skill> {
    let n = slug(name);
    list(app).into_iter().find(|s| s.name == n)
}

pub fn render(name: &str, description: &str, body: &str) -> String {
    format!("---\nname: {}\ndescription: {}\n---\n{}\n", slug(name), description.replace('\n', " ").trim(), body.trim())
}

/// Create or replace a custom skill. Returns the previous custom text, if any (for undo).
pub fn save(app: &App, name: &str, description: &str, body: &str) -> Result<Option<String>, String> {
    let n = slug(name);
    if n.is_empty() {
        return Err("A skill needs a name (letters, digits, dashes).".into());
    }
    if description.trim().is_empty() {
        return Err("Describe when agents should use this skill.".into());
    }
    if body.trim().is_empty() || body.len() > 100_000 {
        return Err("The skill text must be between 1 and 100,000 characters.".into());
    }
    let p = dir(app).join(&n).join("SKILL.md");
    let prev = std::fs::read_to_string(&p).ok();
    crate::ai::write_atomic(&p, render(&n, description, body).as_bytes())?;
    Ok(prev)
}

pub fn delete(app: &App, name: &str) -> bool {
    let n = slug(name);
    if n.is_empty() {
        return false;
    }
    std::fs::remove_dir_all(dir(app).join(n)).is_ok()
}

/// Fetch a SKILL.md (or a .zip containing one) from a URL, without saving it.
pub fn fetch(url: &str) -> Result<(String, String, String), String> {
    let url = url.trim();
    // GitHub page links → raw file.
    let url = if url.contains("github.com/") && url.contains("/blob/") { url.replace("github.com/", "raw.githubusercontent.com/").replace("/blob/", "/") } else { url.to_string() };
    if !url.starts_with("https://") {
        return Err("Use an https:// address.".into());
    }
    let resp = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(30)).build().get(&url).call().map_err(|e| format!("Could not download it: {e}"))?;
    let mut data = Vec::new();
    use std::io::Read;
    resp.into_reader().take(5 << 20).read_to_end(&mut data).map_err(|e| e.to_string())?;
    from_bytes(&url, &data)
}

/// A SKILL.md, a .md file, or a .zip with a SKILL.md inside.
pub fn from_bytes(name_hint: &str, data: &[u8]) -> Result<(String, String, String), String> {
    let text = if data.starts_with(b"PK\x03\x04") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
        let names: Vec<String> = z.file_names().filter(|n| n.ends_with("SKILL.md") || n.ends_with("skill.md")).map(String::from).collect();
        let n = names.iter().min_by_key(|n| n.len()).ok_or("No SKILL.md in the zip.")?.clone();
        let mut s = String::new();
        use std::io::Read;
        z.by_name(&n).map_err(|e| e.to_string())?.take(1 << 20).read_to_string(&mut s).map_err(|e| e.to_string())?;
        s
    } else {
        String::from_utf8(data.to_vec()).map_err(|_| "Not a text file.".to_string())?
    };
    match parse(&text) {
        Some(p) => Ok(p),
        None => {
            // A plain Markdown file: name it after the file.
            let stem = name_hint.rsplit('/').next().unwrap_or("skill").trim_end_matches(".md").trim_end_matches(".MD");
            let n = slug(stem);
            if n.is_empty() || text.trim().is_empty() {
                return Err("This doesn't look like a skill (no name/description header).".into());
            }
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim_start_matches('#').trim().to_string();
            Ok((n, first, text))
        }
    }
}

/// The lines agents see in their system prompt, plus the full text of pinned skills.
pub fn prompt_section(app: &App, pinned: &[String]) -> String {
    let all = list(app);
    if all.is_empty() {
        return String::new();
    }
    let mut s = String::from("Skills you can load with load_skill when a task matches (load before starting that work):\n");
    for k in &all {
        s.push_str(&format!("- {}: {}\n", k.name, k.description));
    }
    for p in pinned {
        if let Some(k) = all.iter().find(|k| &k.name == p) {
            s.push_str(&format!("\n<skill name=\"{}\" pinned=\"true\">\n{}\n</skill>\n", k.name, k.body.trim()));
        }
    }
    s
}

pub fn summary(app: &App) -> Value {
    json!(list(app).iter().map(|s| json!({"name": s.name, "description": s.description, "source": s.source})).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    #[test]
    fn builtins_parse() {
        for t in super::BUILTIN {
            let (n, d, b) = super::parse(t).expect("frontmatter");
            assert!(!n.is_empty() && !d.is_empty() && b.len() > 100, "{n}");
        }
    }
}
