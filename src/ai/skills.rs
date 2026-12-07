//! Skills: instruction packs agents load when a task calls for them (design taste, accessibility,
//! SEO…). Built-in skills ship with RustPress; custom ones live in `rp-content/ai/skills/<name>/SKILL.md`
//! (the common SKILL.md format: frontmatter `name` + `description`, then Markdown). They work with
//! every provider, whether or not a command-line tool has its own skills installed.

use crate::app::App;
use std::path::PathBuf;

const BUILTIN: &[&str] = &[
    include_str!("../../bundled/skills/design-taste.md"),
    include_str!("../../bundled/skills/accessibility.md"),
    include_str!("../../bundled/skills/seo.md"),
    include_str!("../../bundled/skills/web-performance.md"),
    include_str!("../../bundled/skills/secure-plugins.md"),
    include_str!("../../bundled/skills/copywriting.md"),
    include_str!("../../bundled/skills/wordpress-migration.md"),
    include_str!("../../bundled/skills/site-rebuild.md"),
    include_str!("../../bundled/skills/responsive-layout.md"),
    include_str!("../../bundled/skills/theme-builder.md"),
    include_str!("../../bundled/skills/turbo.md"),
    include_str!("../../bundled/skills/memory-safety.md"),
    include_str!("../../bundled/skills/data-access.md"),
    include_str!("../../bundled/skills/plugin-builder.md"),
    include_str!("../../bundled/skills/api-builder.md"),
    include_str!("../../bundled/skills/security-audit/SKILL.md"),
    include_str!("../../bundled/skills/ai-tools.md"),
];

/// Reference files of built-in skills (skill, path, text): loaded one at a time with load_skill
/// `file`, so a skill stays a short index and only the part a task needs enters the context.
/// A new attack class or method is one file here and one row in its skill's index.
macro_rules! refs {
    ($skill:literal: $($path:literal),* $(,)?) => { &[$(($skill, $path, include_str!(concat!("../../bundled/skills/", $skill, "/", $path)))),*] };
}
const BUILTIN_REFS: &[(&str, &str, &str)] = refs!("security-audit":
    "attacks/access-control.md",
    "attacks/injection.md",
    "attacks/xss-output.md",
    "attacks/csrf-cors.md",
    "attacks/ssrf-outbound.md",
    "attacks/files-paths.md",
    "attacks/auth-tokens.md",
    "attacks/abuse-dos.md",
    "attacks/disclosure.md",
    "attacks/logic-races.md",
    "attacks/ai-agents.md",
    "attacks/realtime.md",
    "attacks/supply-chain.md","attacks/malware-backdoors.md",
);

#[derive(Clone, Debug)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    /// "built-in", "custom", or "custom (replaces built-in)".
    pub source: String,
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
    let mut out: Vec<Skill> = BUILTIN.iter().filter_map(|t| parse(t)).map(|(name, description, body)| Skill { name, description, body, source: "built-in".into() }).collect();
    if let Ok(rd) = std::fs::read_dir(dir(app)) {
        for e in rd.flatten() {
            let Ok(text) = std::fs::read_to_string(e.path().join("SKILL.md")) else { continue };
            let Some((name, description, body)) = parse(&text) else { continue };
            let replaces = out.iter().position(|s| s.name == name);
            let s = Skill { name, description, body, source: if replaces.is_some() { "custom (replaces built-in)".into() } else { "custom".into() } };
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

/// A skill's description goes into every agent's system prompt: one short line of plain text,
/// shown in full when approving.
pub fn check_description(description: &str) -> Result<(), String> {
    let d = description.trim();
    if d.is_empty() {
        return Err("Describe when agents should use this skill.".into());
    }
    if d.chars().count() > 300 || d.contains(['\n', '\r']) {
        return Err("A skill's description is one line of at most 300 characters.".into());
    }
    if d.chars().any(crate::util::hidden_char) {
        return Err("A skill's description can't contain invisible or direction-changing characters.".into());
    }
    Ok(())
}

/// Create or replace a custom skill. Returns the previous custom text, if any (for undo).
pub fn save(app: &App, name: &str, description: &str, body: &str) -> Result<Option<String>, String> {
    let n = slug(name);
    if n.is_empty() {
        return Err("A skill needs a name (letters, digits, dashes).".into());
    }
    check_description(description)?;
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
    let resp = crate::util::public_http(30).get(&url).call().map_err(|e| format!("Could not download it: {e}"))?;
    let mut data = Vec::new();
    use std::io::Read;
    resp.into_body().into_reader().take(5 << 20).read_to_end(&mut data).map_err(|e| e.to_string())?;
    from_bytes(&url, &data)
}

const MAX_REFS: usize = 150;

/// Reference files a skill may carry: text only, never scripts that could be mistaken for code
/// to run.
fn is_ref(p: &str) -> bool {
    let ext = p.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    ["md", "txt", "json", "csv", "yaml", "yml", "css", "html"].contains(&ext.as_str()) && !p.ends_with("README.md") && crate::ai::workspace::clean_rel(p).is_ok()
}

/// A skill's reference files (relative paths), for listing and load_skill.
pub fn ref_files(app: &App, name: &str) -> Vec<String> {
    let base = dir(app).join(slug(name));
    let mut out: Vec<String> = crate::ai::workspace::walk(&base, 500).into_iter().map(|(f, _)| f).filter(|f| f != "SKILL.md" && is_ref(f)).collect();
    for (s, path, _) in BUILTIN_REFS {
        if *s == slug(name) && !out.iter().any(|f| f == path) {
            out.push(path.to_string());
        }
    }
    out
}

pub fn read_ref(app: &App, name: &str, file: &str) -> Result<String, String> {
    let base = dir(app).join(slug(name));
    let rel = crate::ai::workspace::clean_rel(file).map_err(|_| "Give a file path from the skill's list.".to_string())?;
    if !is_ref(&rel.to_string_lossy()) {
        return Err("That isn't one of the skill's reference files.".into());
    }
    // A custom copy of the skill may replace a built-in file.
    std::fs::read_to_string(base.join(&rel))
        .ok()
        .or_else(|| BUILTIN_REFS.iter().find(|(s, p, _)| *s == slug(name) && rel.to_string_lossy() == *p).map(|(_, _, t)| t.to_string()))
        .ok_or_else(|| format!("The skill has no file “{file}”. Its files: {}", ref_files(app, name).join(", ")))
}

/// Fetched reference files wait here between "review" and "install" (the form carries a token).
pub fn stash(app: &App, files: &[(String, String)]) -> String {
    if files.is_empty() {
        return String::new();
    }
    let token = crate::util::random_token(16).to_ascii_lowercase();
    let pd = crate::ai::ai_dir(app).join("skills-pending");
    // Reviews never finished: gone after a day.
    for e in std::fs::read_dir(&pd).into_iter().flatten().flatten() {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 86_400) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let p = pd.join(format!("{token}.json"));
    let _ = crate::ai::write_atomic(&p, serde_json::to_vec(&files).unwrap_or_default().as_slice());
    token
}

/// Install stashed reference files into a saved skill's folder (replacing earlier ones).
pub fn install_refs(app: &App, name: &str, token: &str) -> usize {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return 0;
    }
    let p = crate::ai::ai_dir(app).join("skills-pending").join(format!("{token}.json"));
    let files: Vec<(String, String)> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let _ = std::fs::remove_file(&p);
    let base = dir(app).join(slug(name));
    for f in ref_files(app, name) {
        let _ = std::fs::remove_file(base.join(f));
    }
    let mut n = 0;
    for (rel, text) in files.iter().take(MAX_REFS) {
        if !is_ref(rel) {
            continue;
        }
        if crate::ai::write_atomic(&base.join(rel), text.as_bytes()).is_ok() {
            n += 1;
        }
    }
    n
}

/// What the installer found at an address.
pub enum Found {
    One {
        name: String,
        description: String,
        body: String,
        source: String,
        files: Vec<(String, String)>,
    },
    /// A repository with several skills: (name, description, path), to pick from.
    Many {
        repo: String,
        skills: Vec<(String, String, String)>,
    },
}

/// Read what people paste: `npx skills add <repo> --skill <name>`, `https://github.com/o/r`,
/// `o/r`, `o/r@skill`, a `…/tree/<branch>/<folder>` link, or any SKILL.md/.zip address.
/// Returns (repo "o/r", branch or "", folder or "", skill or "") for GitHub repositories.
pub fn parse_source(input: &str, skill: &str) -> Option<(String, String, String, String)> {
    let mut words: Vec<&str> = input.split_whitespace().collect();
    let mut skill = skill.trim().to_string();
    if let Some(i) = words.iter().position(|w| *w == "--skill" || *w == "-s") {
        if let Some(v) = words.get(i + 1) {
            if skill.is_empty() {
                skill = v.to_string();
            }
        }
        words.truncate(i);
    }
    // Drop the command: npx / pnpm dlx / bunx … skills add
    let target = words.iter().rev().find(|w| !w.starts_with('-') && !["npx", "skills", "add", "install", "pnpm", "dlx", "bunx", "-y"].contains(w))?.to_string();
    let t = target.trim_end_matches('/').trim_end_matches(".git");
    let path = if let Some(rest) = t.strip_prefix("https://github.com/").or_else(|| t.strip_prefix("http://github.com/")).or_else(|| t.strip_prefix("github.com/")) {
        rest.to_string()
    } else if !t.contains("://") && t.matches('/').count() >= 1 && !t.ends_with(".md") && !t.ends_with(".zip") {
        t.to_string()
    } else {
        return None;
    };
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 2 || parts[1].contains('.') && parts.len() == 2 && parts[1].ends_with(".md") {
        return None;
    }
    let ok = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    let (owner, mut repo) = (parts[0], parts[1].to_string());
    if let Some((r, sk)) = repo.clone().split_once('@') {
        repo = r.to_string();
        if skill.is_empty() {
            skill = sk.to_string();
        }
    }
    if !ok(owner) || !ok(&repo) {
        return None;
    }
    // …/tree/<branch>/<folder> or …/blob/… (a single file is handled by fetch()).
    if parts.get(2) == Some(&"blob") {
        return None;
    }
    let (branch, folder) =
        if parts.get(2) == Some(&"tree") { (parts.get(3).copied().unwrap_or("").to_string(), parts.get(4..).map(|p| p.join("/")).unwrap_or_default()) } else { (String::new(), String::new()) };
    Some((format!("{owner}/{repo}"), branch, folder, skill))
}

fn github_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(404) => "Not found on GitHub (a private repository, or a typo?).".to_string(),
        ureq::Error::StatusCode(403) => "GitHub refused the request (its rate limit for anonymous requests is 60 an hour). Try again later.".to_string(),
        e => format!("Could not download it: {e}"),
    }
}

fn get_text(url: &str, limit: u64) -> Result<String, String> {
    let resp = crate::util::public_http(30).get(url).header("Accept", "application/vnd.github+json").header("User-Agent", "RustPress-skills").call().map_err(github_error)?;
    let mut s = String::new();
    use std::io::Read;
    resp.into_body().into_reader().take(limit).read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

/// Install from a GitHub repository: find its SKILL.md files, pick the one asked for (by folder
/// or by its `name`), and add the other Markdown files of that skill's folder as references.
pub fn fetch_github(repo: &str, branch: &str, folder: &str, skill: &str) -> Result<Found, String> {
    let r = if branch.is_empty() { "HEAD".to_string() } else { branch.to_string() };
    let tree: serde_json::Value = serde_json::from_str(&get_text(&format!("https://api.github.com/repos/{repo}/git/trees/{}?recursive=1", crate::util::url_encode(&r)), 8 << 20)?)
        .map_err(|_| "GitHub sent something unexpected.".to_string())?;
    let paths: Vec<String> = tree["tree"].as_array().into_iter().flatten().filter(|e| e["type"] == "blob").filter_map(|e| e["path"].as_str().map(String::from)).collect();
    let folder = folder.trim_matches('/');
    let skill_files: Vec<&String> = paths
        .iter()
        .filter(|p| (p.ends_with("/SKILL.md") || p.as_str() == "SKILL.md") && (folder.is_empty() || p.starts_with(&format!("{folder}/")) || p.as_str() == format!("{folder}/SKILL.md")))
        .take(200)
        .collect();
    if skill_files.is_empty() {
        return Err(format!("No SKILL.md found in {repo}{}.", if folder.is_empty() { String::new() } else { format!("/{folder}") }));
    }
    let raw = |p: &str| format!("https://raw.githubusercontent.com/{repo}/{r}/{}", p.split('/').map(crate::util::url_encode).collect::<Vec<_>>().join("/"));
    let dir_of = |p: &str| p.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let want = slug(skill);
    // By folder name first (cheap), then by reading each header.
    let mut chosen = skill_files.iter().find(|p| !want.is_empty() && slug(dir_of(p).rsplit('/').next().unwrap_or("")) == want).map(|p| p.to_string());
    let mut listed = Vec::new();
    if chosen.is_none() {
        if skill_files.len() == 1 && want.is_empty() {
            chosen = Some(skill_files[0].clone());
        } else {
            for p in skill_files.iter().take(40) {
                let Ok(t) = get_text(&raw(p), 1 << 20) else { continue };
                let (n, d, _) = parse(&t).unwrap_or_else(|| (slug(dir_of(p).rsplit('/').next().unwrap_or("skill")), String::new(), String::new()));
                if !want.is_empty() && slug(&n) == want {
                    chosen = Some(p.to_string());
                    break;
                }
                listed.push((n, d, p.to_string()));
            }
        }
    }
    let Some(path) = chosen else {
        if !want.is_empty() {
            return Err(format!("{repo} has no skill named “{skill}”. It has: {}.", listed.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(", ")));
        }
        return Ok(Found::Many { repo: repo.to_string(), skills: listed });
    };
    let text = get_text(&raw(&path), 1 << 20)?;
    let (name, description, mut body) = from_bytes(&path, text.as_bytes())?;
    // The skill's other text files (references it loads when needed): kept as separate files
    // agents open with load_skill(name, file), not pasted into the skill.
    let dir = dir_of(&path);
    let mut files = Vec::new();
    let mut budget: usize = 2 << 20;
    // Markdown first (the references skills point to), then other text files.
    let mut cands: Vec<&String> = paths.iter().filter(|p| **p != path && !dir.is_empty() && p.starts_with(&format!("{dir}/")) && is_ref(p)).collect();
    cands.sort_by_key(|p| (!p.ends_with(".md"), p.matches('/').count(), p.to_string()));
    for p in cands.into_iter().take(MAX_REFS) {
        let Ok(t) = get_text(&raw(p), 256 * 1024) else { continue };
        if t.len() > budget {
            break;
        }
        budget -= t.len();
        files.push((p[dir.len() + 1..].to_string(), t));
    }
    let _ = &mut body;
    Ok(Found::One { name, description, body, source: format!("github.com/{repo}/{path}"), files })
}

/// A SKILL.md, a .md file, or a .zip with a SKILL.md inside.
pub fn from_bytes(name_hint: &str, data: &[u8]) -> Result<(String, String, String), String> {
    let text = if data.starts_with(b"PK\x03\x04") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
        let names: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|n| n.to_string())).filter(|n| n.ends_with("SKILL.md") || n.ends_with("skill.md")).map(String::from).collect();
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

/// Pinned skills small enough to sit in the system prompt (the rest are loaded when needed).
const INLINE_ONE: usize = 2_600;
const INLINE_ALL: usize = 5_200;

/// The pinned skills whose full text is in the system prompt: the short ones, within a budget.
pub fn inlined(app: &App, pinned: &[String]) -> Vec<Skill> {
    let all = list(app);
    let mut used = 0;
    let mut v = Vec::new();
    for p in pinned {
        if let Some(k) = all.iter().find(|k| &k.name == p) {
            let n = k.body.trim().len();
            if n <= INLINE_ONE && used + n <= INLINE_ALL {
                used += n;
                v.push(k.clone());
            }
        }
    }
    v
}

/// The skills index agents see in their system prompt: pinned ones first (short ones in full),
/// then the others. Long skills cost thousands of tokens on every step, so they are loaded with
/// load_skill at the step that needs them and stay in the chat from then on.
pub fn prompt_section(app: &App, pinned: &[String]) -> String {
    let all = list(app);
    if all.is_empty() {
        return String::new();
    }
    let inline = inlined(app, pinned);
    let core: Vec<&Skill> = pinned.iter().filter_map(|p| all.iter().find(|k| &k.name == p)).filter(|k| !inline.iter().any(|i| i.name == k.name)).collect();
    let mut s = String::new();
    if !core.is_empty() {
        s.push_str("Your core skills: load each with load_skill at the step that needs it (once per chat):\n");
        for k in &core {
            s.push_str(&format!("- {}: {}\n", k.name, k.description));
        }
    }
    let rest: Vec<&Skill> = all.iter().filter(|k| !pinned.contains(&k.name)).collect();
    if !rest.is_empty() {
        s.push_str("Other skills you can load when a task matches:\n");
        for k in rest {
            s.push_str(&format!("- {}: {}\n", k.name, k.description));
        }
    }
    for k in &inline {
        s.push_str(&format!("\n<skill name=\"{}\" pinned=\"true\">\n{}\n</skill>\n", k.name, k.body.trim()));
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn github_errors_are_explained() {
        let (port, _) = crate::util::test_server("127.0.0.1", |n, _| format!("HTTP/1.1 {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", if n == 0 { "404 Not Found" } else { "403 Forbidden" }));
        let get = || crate::util::http_agent(5).get(&format!("http://127.0.0.1:{port}/")).call().map_err(super::github_error).map(|_| ());
        assert!(get().unwrap_err().starts_with("Not found on GitHub"));
        assert!(get().unwrap_err().starts_with("GitHub refused the request"));
        assert!(super::github_error(ureq::Error::ConnectionFailed).starts_with("Could not download it: "));
    }

    #[test]
    fn builtins_parse() {
        for t in super::BUILTIN {
            let (n, d, b) = super::parse(t).expect("frontmatter");
            assert!(!n.is_empty() && !d.is_empty() && b.len() > 100, "{n}");
        }
    }

    /// Every file a built-in skill points to is bundled, and every bundled file is pointed to.
    #[test]
    fn builtin_refs_match_their_skill() {
        for (skill, path, text) in super::BUILTIN_REFS {
            assert!(text.len() > 200, "{skill}/{path} too short");
            let body = super::BUILTIN.iter().find_map(|t| super::parse(t).filter(|p| p.0 == *skill)).expect("skill").2;
            assert!(body.contains(path), "{skill} SKILL.md doesn't name {path}");
        }
        let audit = super::BUILTIN.iter().find_map(|t| super::parse(t).filter(|p| p.0 == "security-audit")).unwrap().2;
        for path in audit.split('|').map(str::trim).filter(|c| c.starts_with("attacks/")) {
            assert!(super::BUILTIN_REFS.iter().any(|r| r.1 == path), "{path} not in BUILTIN_REFS");
        }
    }
}

#[cfg(test)]
mod source_tests {
    use super::parse_source;
    #[test]
    fn sources() {
        assert_eq!(
            parse_source("npx skills add https://github.com/leonxlnx/taste-skill --skill design-taste-frontend", ""),
            Some(("leonxlnx/taste-skill".into(), String::new(), String::new(), "design-taste-frontend".into()))
        );
        assert_eq!(parse_source("vercel-labs/agent-skills", "").unwrap().0, "vercel-labs/agent-skills");
        assert_eq!(parse_source("owner/repo@x", "").unwrap().3, "x");
        let t = parse_source("https://github.com/o/r/tree/main/skills/web", "").unwrap();
        assert_eq!((t.1.as_str(), t.2.as_str()), ("main", "skills/web"));
        assert!(parse_source("https://github.com/o/r/blob/main/SKILL.md", "").is_none());
        assert!(parse_source("https://example.com/skill.zip", "").is_none());
    }
}
