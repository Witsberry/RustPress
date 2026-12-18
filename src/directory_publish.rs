//! Publish an installed plugin or theme to the directory from the dashboard (or an AI agent's
//! approved proposal): no command line, no leaving the site.
//!
//! One click: the folder is signed with the site's publisher key, pushed to `<user>/<slug>` on
//! GitHub (created when missing), released as `v<version>` with `<slug>.zip` attached, and, the
//! first time, an entry pull request is opened on the directory repository. Later versions are
//! a new release only; the directory picks them up within two hours.
//!
//! `rp_directory_publisher` (secret: plugins can't read it): `{"user", "email", "token": "<encrypted>",
//! "key": "<encrypted PEM>", "packages": {"plugin:slug": {"repo", "version", "pr", "at"}}}`.
//! The token and key travel only to GitHub's API and the Git push, never into logs or errors.

use crate::app::App;
use base64::Engine;
use ring::signature::KeyPair;
use serde_json::{json, Value};
use std::io::Read as _;
use std::path::{Path, PathBuf};

const OPTION: &str = "rp_directory_publisher";
/// Where entries go.
pub const DIRECTORY_REPO: &str = "Witsberry/rustpress-directory";
/// A classic token with only `public_repo`, pre-filled.
pub const TOKEN_URL: &str = "https://github.com/settings/tokens/new?scopes=public_repo&description=RustPress%20publishing";

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn api() -> String {
    std::env::var("RP_GITHUB_API").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "https://api.github.com".into()).trim_end_matches('/').to_string()
}

fn directory_repo() -> String {
    std::env::var("RP_DIRECTORY_REPO").ok().filter(|s| s.contains('/')).unwrap_or_else(|| DIRECTORY_REPO.into())
}

fn state(app: &App) -> Value {
    let v = app.opt_json(OPTION);
    if v.is_object() {
        v
    } else {
        json!({})
    }
}

fn save(app: &App, v: &Value) {
    app.update_option_json(OPTION, v);
}

/// The connected GitHub account, if any.
pub fn user(app: &App) -> Option<String> {
    let st = state(app);
    st["token"].as_str().filter(|t| !t.is_empty())?;
    st["user"].as_str().filter(|u| !u.is_empty()).map(String::from)
}

fn token(app: &App) -> Option<String> {
    state(app)["token"].as_str().and_then(|t| crate::ai::decrypt(app, t)).filter(|t| !t.is_empty())
}

fn key_pem(app: &App) -> Option<String> {
    state(app)["key"].as_str().and_then(|k| crate::ai::decrypt(app, k)).filter(|k| k.contains("BEGIN"))
}

fn keypair(app: &App) -> Option<ring::signature::Ed25519KeyPair> {
    let pem = key_pem(app)?;
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
    ring::signature::Ed25519KeyPair::from_pkcs8_maybe_unchecked(&b64().decode(body).ok()?).ok()
}

/// The publisher key's public half (base64), once made.
pub fn public_key(app: &App) -> Option<String> {
    keypair(app).map(|k| b64().encode(k.public_key().as_ref()))
}

/// The private key as a PEM file, for the owner's backup (it is the only proof updates are theirs).
pub fn key_backup(app: &App) -> Option<String> {
    key_pem(app)
}

fn pem_of(der: &[u8]) -> String {
    let mut pem = String::from("-----BEGIN PRIVATE KEY-----\n");
    for line in b64().encode(der).as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(line).unwrap_or(""));
        pem.push('\n');
    }
    pem.push_str("-----END PRIVATE KEY-----\n");
    pem
}

/// Make the publisher key if there is none (kept encrypted in the site's settings).
pub fn ensure_key(app: &App) -> Result<String, String> {
    if let Some(k) = public_key(app) {
        return Ok(k);
    }
    let doc = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).map_err(|_| "Could not make a key.".to_string())?;
    let mut st = state(app);
    st["key"] = json!(crate::ai::encrypt(app, &pem_of(doc.as_ref())));
    save(app, &st);
    public_key(app).ok_or_else(|| "Could not read the new key.".into())
}

/// Use an existing key (a PEM from `rp plugin keygen` or another site's backup) instead.
pub fn import_key(app: &App, pem: &str) -> Result<String, String> {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
    let der = b64().decode(body).map_err(|_| "That isn't a PEM key file.".to_string())?;
    ring::signature::Ed25519KeyPair::from_pkcs8_maybe_unchecked(&der).map_err(|_| "That isn't an Ed25519 key (make one with rp plugin keygen).".to_string())?;
    let mut st = state(app);
    st["key"] = json!(crate::ai::encrypt(app, &pem_of(&der)));
    save(app, &st);
    public_key(app).ok_or_else(|| "Could not read the key.".into())
}

// ------------------------------------------------------------------ GitHub API

pub struct Gh {
    token: String,
    agent: ureq::Agent,
    pub api: String,
}

/// The connected account's GitHub client.
pub fn github(app: &App) -> Result<Gh, String> {
    Ok(Gh::new(token(app).ok_or("Connect GitHub first (Add New › Publish).")?))
}

impl Gh {
    fn new(token: String) -> Gh {
        // GitHub's API is public; a test server is local. No redirects: they'd carry the token.
        let agent = if std::env::var("RP_GITHUB_API").is_ok() {
            crate::util::http_config().max_redirects(0).timeout_global(Some(std::time::Duration::from_secs(60))).build().new_agent()
        } else {
            crate::util::public_http_with(60, 0)
        };
        Gh { token, agent, api: api() }
    }

    /// (status, JSON body); network errors only are Err. The token is never in the message.
    pub fn call(&self, method: &str, url: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        let auth = format!("Bearer {}", self.token);
        let send = |r: ureq::RequestBuilder<ureq::typestate::WithBody>| match body {
            Some(b) => r.send_json(b),
            None => r.send_empty(),
        };
        let resp = match method {
            "GET" => {
                self.agent.get(url).header("Authorization", &auth).header("Accept", "application/vnd.github+json").header("User-Agent", "rustpress").config().http_status_as_error(false).build().call()
            }
            m => {
                let r = match m {
                    "POST" => self.agent.post(url),
                    "PUT" => self.agent.put(url),
                    "PATCH" => self.agent.patch(url),
                    "DELETE" => {
                        // ureq sends DELETE without a body; the contents API needs one.
                        return self.delete_with_body(url, body.cloned().unwrap_or(Value::Null));
                    }
                    _ => return Err(format!("unsupported method {m}")),
                };
                send(r.header("Authorization", &auth).header("Accept", "application/vnd.github+json").header("User-Agent", "rustpress").config().http_status_as_error(false).build())
            }
        };
        let mut resp = resp.map_err(|e| format!("Could not reach GitHub: {}", e.to_string().replace(&self.token, "***")))?;
        let status = resp.status().as_u16();
        let v: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
        Ok((status, v))
    }

    fn delete_with_body(&self, url: &str, body: Value) -> Result<(u16, Value), String> {
        let mut resp = self
            .agent
            .delete(url)
            .force_send_body()
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "rustpress")
            .config()
            .http_status_as_error(false)
            .build()
            .send_json(&body)
            .map_err(|e| format!("Could not reach GitHub: {}", e.to_string().replace(&self.token, "***")))?;
        let status = resp.status().as_u16();
        Ok((status, resp.body_mut().read_json().unwrap_or(Value::Null)))
    }

    fn upload(&self, url: &str, data: &[u8]) -> Result<(u16, Value), String> {
        let mut resp = self
            .agent
            .post(url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "rustpress")
            .header("Content-Type", "application/zip")
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(600)))
            .build()
            .send(data)
            .map_err(|e| format!("Could not upload to GitHub: {}", e.to_string().replace(&self.token, "***")))?;
        let status = resp.status().as_u16();
        Ok((status, resp.body_mut().read_json().unwrap_or(Value::Null)))
    }
}

pub fn gh_error(what: &str, status: u16, v: &Value) -> String {
    let msg = v["message"].as_str().unwrap_or("");
    let hint = match status {
        401 => " The token was refused: connect GitHub again with a new token.",
        403 | 404 if msg.contains("Resource not accessible") || status == 403 => " The token needs the public_repo permission.",
        _ => "",
    };
    format!("{what} failed (GitHub {status}{}).{hint}", if msg.is_empty() { String::new() } else { format!(": {}", crate::plugins::health::clean_error(msg)) })
}

/// Connect a GitHub account with a token; makes the publisher key on first use.
pub fn connect(app: &App, token: &str) -> Result<String, String> {
    let token = token.trim();
    if token.is_empty() || token.len() > 500 || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Paste the token GitHub showed you.".into());
    }
    let gh = Gh::new(token.to_string());
    let (status, v) = gh.call("GET", &format!("{}/user", api()), None)?;
    if status != 200 {
        return Err(gh_error("Checking the token", status, &v));
    }
    let login = v["login"].as_str().filter(|l| l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).ok_or("GitHub didn't say which account this token belongs to.")?.to_string();
    ensure_key(app)?;
    let mut st = state(app);
    st["user"] = json!(login);
    st["email"] = json!(noreply(&v, &login));
    st["token"] = json!(crate::ai::encrypt(app, token));
    save(app, &st);
    Ok(login)
}

/// Forget the token (the key stays: it proves later updates are yours).
pub fn disconnect(app: &App) {
    let mut st = state(app);
    if let Some(m) = st.as_object_mut() {
        m.remove("token");
    }
    save(app, &st);
}

/// The address GitHub links commits to the account by: `<id>+<login>@users.noreply.github.com`
/// (works whatever the account's email privacy settings).
fn noreply(v: &Value, login: &str) -> Option<String> {
    v["id"].as_u64().filter(|id| *id > 0).map(|id| format!("{id}+{login}@users.noreply.github.com"))
}

/// The connected account's commit address; asked of GitHub once for accounts connected before
/// it was kept.
fn commit_email(app: &App, gh: &Gh, login: &str) -> String {
    let st = state(app);
    if let Some(e) = st["email"].as_str().filter(|e| e.ends_with(&format!("+{login}@users.noreply.github.com"))) {
        return e.to_string();
    }
    let found = gh.call("GET", &format!("{}/user", api()), None).ok().filter(|(s, v)| *s == 200 && v["login"].as_str() == Some(login)).and_then(|(_, v)| noreply(&v, login));
    match found {
        Some(e) => {
            let mut st = state(app);
            st["email"] = json!(e);
            save(app, &st);
            e
        }
        None => crate::gitpush::NO_EMAIL.into(),
    }
}

/// What changed in `version`: its section of CHANGELOG.md (or of a "Changelog" section in
/// README.md), a heading naming the version (`## 1.2.0`, `## v1.2.0 (2026-12-01)`) up to the next
/// heading of the same level or higher.
pub fn version_notes(dir: &Path, version: &str) -> Option<String> {
    let want = version.trim().trim_start_matches('v');
    if want.is_empty() {
        return None;
    }
    let names = ["CHANGELOG.md", "changelog.md", "Changelog.md", "README.md", "readme.md"];
    names.iter().filter_map(|f| std::fs::read_to_string(dir.join(f)).ok().map(|t| (*f, t))).find_map(|(file, text)| {
        // Headings outside code blocks: (line, level, text).
        let lines: Vec<&str> = text.lines().collect();
        let mut fence = false;
        let mut heads: Vec<(usize, usize, &str)> = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            let t = l.trim_start();
            if t.starts_with("```") || t.starts_with("~~~") {
                fence = !fence;
            } else if !fence && t.starts_with('#') {
                heads.push((i, t.chars().take_while(|c| *c == '#').count(), t));
            }
        }
        // In a README only versions inside a Changelog section count (its title may name one).
        let mut limit = lines.len();
        if file.to_ascii_lowercase().starts_with("readme") {
            let k = heads.iter().position(|(_, _, t)| {
                let w = t.trim_start_matches('#').trim().to_ascii_lowercase();
                ["changelog", "change log", "changes", "release notes"].iter().any(|n| w.starts_with(n))
            })?;
            let (_, lv, _) = heads[k];
            let end = heads[k + 1..].iter().position(|(_, l, _)| *l <= lv).map_or(heads.len(), |n| k + 1 + n);
            if let Some((i, _, _)) = heads.get(end) {
                limit = *i;
            }
            heads = heads[k + 1..end].to_vec();
        }
        let names_version = |t: &str| t.trim_start_matches('#').split(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')' | ':' | ',')).any(|w| w.trim_start_matches(['v', 'V']) == want);
        let k = heads.iter().position(|(_, _, t)| names_version(t))?;
        let (start, lv, _) = heads[k];
        let stop = heads[k + 1..].iter().find(|(_, l, _)| *l <= lv).map_or(limit, |(i, _, _)| *i);
        let notes = lines[start + 1..stop].join("\n").trim().to_string();
        (!notes.is_empty()).then(|| notes.chars().take(4000).collect())
    })
}

/// A repository description people searching for RustPress plugins and themes find.
fn repo_description(it: &Item) -> String {
    let desc = it.description.trim();
    let desc = if desc.to_ascii_lowercase().contains("rustpress") {
        desc.to_string()
    } else if desc.is_empty() {
        format!("{}: a RustPress {}.", it.name, it.kind)
    } else {
        format!("RustPress {}: {desc}", it.kind)
    };
    desc.chars().take(300).collect()
}

// ------------------------------------------------------------------ packages

/// What can be published: an installed folder plugin or theme, and its details.
pub struct Item {
    pub kind: String,
    pub slug: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub dir: PathBuf,
    /// Where people learn more (`Plugin URI` / `Theme URI`, else `Author URI`); empty: the
    /// GitHub repository.
    pub homepage: String,
}

/// A package's own page: `Plugin URI` / `Theme URI` (headers, or `plugin_uri` / `homepage` in
/// plugin.json), else `Author URI` (`author_uri`); https only. Read only from `files` (what is
/// published, so the approved fingerprint covers it); the file with the plugin or theme header
/// first.
pub fn homepage_of(dir: &Path, files: &[String]) -> String {
    let published = |name: &str| files.iter().any(|f| f == name);
    let json: Value = if published("plugin.json") { std::fs::read(dir.join("plugin.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() } else { Value::Null };
    let mut heads: Vec<String> = files
        .iter()
        .filter(|f| !f.contains('/') && (f.as_str() == "style.css" || f.ends_with(".php")))
        .filter_map(|f| {
            // Real files only (a link could point anywhere), and only their header.
            if !std::fs::symlink_metadata(dir.join(f)).ok()?.file_type().is_file() {
                return None;
            }
            let mut head = Vec::new();
            std::fs::File::open(dir.join(f)).ok()?.take(8192).read_to_end(&mut head).ok()?;
            Some(String::from_utf8_lossy(&head).to_string())
        })
        .collect();
    heads.sort_by_key(|h| !(h.contains("Plugin Name:") || h.contains("Theme Name:")));
    let header = |name: &str| heads.iter().find_map(|h| crate::util::header_field(h, name)).map(|v| v.trim_end_matches("*/").trim().to_string());
    let page = [json["plugin_uri"].as_str().map(String::from), json["homepage"].as_str().map(String::from), header("Plugin URI"), header("Theme URI")];
    let author = [json["author_uri"].as_str().map(String::from), header("Author URI")];
    page.into_iter()
        .chain(author)
        .flatten()
        .map(|u| u.trim().to_string())
        .find(|u| u.len() <= 500 && u.starts_with("https://") && url::Url::parse(u).is_ok_and(|p| p.host_str().is_some_and(|h| h.contains('.'))) && !u.chars().any(char::is_whitespace))
        .unwrap_or_default()
}

/// `homepage_of` over the files that would be published now.
fn published_homepage(dir: &Path) -> String {
    files_to_publish(dir).map(|(files, _)| homepage_of(dir, &files)).unwrap_or_default()
}

pub fn item(app: &App, kind: &str, slug: &str) -> Result<Item, String> {
    if crate::plugins::is_bundled_plugin(slug) || slug == crate::themes::DEFAULT_THEME || slug.starts_with("twentyrust") {
        return Err(format!("“{slug}” ships with RustPress; copy it to a folder with a new name to publish your own version."));
    }
    if kind == "theme" {
        let t = crate::themes::list(app).into_iter().find(|t| t.slug == slug).ok_or_else(|| format!("No theme “{slug}” is installed."))?;
        Ok(Item { kind: "theme".into(), slug: t.slug, name: t.name, version: t.version, description: t.description, homepage: published_homepage(&t.dir), dir: t.dir })
    } else {
        let p = app.plugins.discover(app).into_iter().find(|p| p.slug == slug).ok_or_else(|| format!("No plugin “{slug}” is installed."))?;
        if p.dir == app.cfg.plugins_dir() {
            return Err(format!("“{slug}” is a single PHP file; put it in a folder named {slug} to publish it."));
        }
        Ok(Item { kind: "plugin".into(), slug: p.slug, name: p.manifest.name, version: p.manifest.version, description: p.manifest.description, homepage: published_homepage(&p.dir), dir: p.dir })
    }
}

fn key_name(kind: &str, slug: &str) -> String {
    format!("{kind}:{slug}")
}

/// The last publish of a package: `{repo, version, pr, at}`.
pub fn record(app: &App, kind: &str, slug: &str) -> Value {
    state(app)["packages"][key_name(kind, slug)].clone()
}

/// What stands in the way of publishing (empty: ready).
pub fn problems(app: &App, it: &Item) -> Vec<String> {
    let mut out = Vec::new();
    if user(app).is_none() {
        out.push("Connect a GitHub account first.".into());
    }
    if it.version.trim().is_empty() || !it.version.trim_start_matches('v').chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.push(format!("Give it a version number ({}).", if it.kind == "theme" { "Version: 1.0.0 in style.css" } else { "\"version\": \"1.0.0\" in plugin.json, or Version: in the PHP header" }));
    }
    let last = record(app, &it.kind, &it.slug)["version"].as_str().unwrap_or("").to_string();
    if !last.is_empty() && !crate::update::is_newer(&it.version, &last) && last.trim_start_matches('v') != it.version.trim_start_matches('v') {
        out.push(format!("Version {} is older than the published {last}; raise the version.", it.version));
    }
    if it.slug.len() > 64 || !it.slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_') {
        out.push("The folder name may only use lowercase letters, digits, - and _.".into());
    }
    if it.name.trim().is_empty() {
        out.push("Give it a name.".into());
    }
    if let Some(listed) = crate::directory::find(&it.kind, &it.slug) {
        if public_key(app).is_some_and(|k| k != listed.key) {
            out.push(format!("“{}” is listed by another publisher ({}); copy it to a folder with a new name to publish your own.", it.slug, listed.repo));
        }
    }
    out
}

/// What goes public: everything a plugin or theme needs to run (code, templates, assets, data
/// it ships, `vendor/`, licence and translations), except what holds secrets or this site's own
/// data: hidden files and folders, keys, `.env`, credentials, databases, dumps and logs, and the
/// build folders `node_modules/` and `target/`. Returns (published, left out), both sorted.
pub fn files_to_publish(dir: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    const CODE: &[&str] = &["php", "js", "mjs", "cjs", "ts", "tsx", "jsx", "css", "scss", "html", "htm", "twig", "py", "rs", "rb", "go", "vue", "svelte"];
    let (mut keep, mut left) = (Vec::new(), Vec::new());
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(ft) = e.file_type() else { continue };
            let Ok(rel) = e.path().strip_prefix(dir).map(|r| r.to_string_lossy().replace('\\', "/")) else { continue };
            if ft.is_symlink() || matches!(name.as_str(), ".git" | ".rp-ai") || rel == crate::plugins::signing::SIG_FILE {
                continue;
            }
            if ft.is_dir() {
                if name.starts_with('.') || name == "node_modules" || name == "target" || depth >= 20 {
                    left.push(format!("{rel}/"));
                } else {
                    stack.push((e.path(), depth + 1));
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let ext = lower.rsplit('.').next().unwrap_or("");
            // A backslash is part of the name on Unix; as a path it would name another file.
            let odd = cfg!(not(windows)) && name.contains('\\');
            let private = name.starts_with('.')
                || secret_file(&name)
                || ["sqlite", "sqlite3", "db", "log", "sql", "bak", "dump"].contains(&ext)
                || lower.starts_with("wp-config")
                // Code named "config" or "token" is still code; other files with such names are data.
                || (!CODE.contains(&ext) && crate::wpmigrate::private_name(&rel));
            if odd || private {
                left.push(rel);
            } else {
                keep.push(rel);
            }
            if keep.len() + left.len() > 5000 {
                return Err("The folder has more than 5,000 files; too many to publish.".into());
            }
        }
    }
    keep.sort();
    left.sort();
    if keep.is_empty() {
        return Err("Nothing in the folder can be published.".into());
    }
    Ok((keep, left))
}

/// Files that hold secrets never go public: keys, environment files, local config.
fn secret_file(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.starts_with(".env")
        || l == "rp-config.toml"
        || l == ".rp-setup-key"
        || l.starts_with("rp-signing-key")
        || [".pem", ".pk8", ".key", ".p12", ".pfx", ".keystore"].iter().any(|x| l.ends_with(x))
        || l.starts_with("id_rsa")
        || l.starts_with("id_ed25519")
}

/// A fingerprint of exactly what would be published (paths and contents).
pub fn digest(dir: &Path, files: &[String]) -> Result<String, String> {
    let mut text = String::new();
    for rel in files {
        let data = std::fs::read(dir.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
        text.push_str(&format!("{} {rel}\n", crate::util::sha256_hex(&data)));
    }
    Ok(crate::util::sha256_hex(text.as_bytes()))
}

fn copy_list(from: &Path, files: &[String], to: &Path) -> Result<(), String> {
    for rel in files {
        let dst = to.join(rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(from.join(rel), &dst).map_err(|e| format!("{rel}: {e}"))?;
    }
    Ok(())
}

/// Copy the files to publish, sign them and zip them.
pub fn build_zip(app: &App, it: &Item, files: &[String]) -> Result<Vec<u8>, String> {
    let key = keypair(app).ok_or("There is no publisher key yet: connect GitHub first.")?;
    let tmp = std::env::temp_dir().join(format!("rp-publish-{}", crate::util::random_token(12)));
    let r = (|| {
        let dst = tmp.join(&it.slug);
        copy_list(&it.dir, files, &dst)?;
        crate::plugins::signing::sign_dir(&key, &dst)?;
        crate::archive::pack(&[(it.slug.clone(), dst)])
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

/// What a publish did.
#[derive(Debug, Default)]
pub struct Outcome {
    pub repo_url: String,
    pub release_url: String,
    /// The directory entry's pull request (first publish), if one was opened or is open.
    pub pr_url: Option<String>,
    /// Already in the directory (the new version appears within two hours).
    pub listed: bool,
}

impl Outcome {
    pub fn message(&self, it: &Item) -> String {
        let listing = if self.listed {
            "It's in the directory: sites see this version within two hours.".to_string()
        } else if let Some(pr) = &self.pr_url {
            format!("Its directory listing is waiting for review: {pr}")
        } else {
            String::new()
        };
        format!("{} {} is published: {} (code: {}). {listing}", it.name, it.version, self.release_url, self.repo_url)
    }
}

/// Publish a package: sign, push the source, release, and list it the first time.
/// `expected`: the digest the owner approved (an agent's proposal); the files must not have
/// changed since.
pub fn publish(app: &App, kind: &str, slug: &str, expected: Option<&str>) -> Result<Outcome, String> {
    publish_with(app, kind, slug, true, expected)
}

pub(crate) fn publish_with(app: &App, kind: &str, slug: &str, push_source: bool, expected: Option<&str>) -> Result<Outcome, String> {
    let it = item(app, kind, slug)?;
    let issues = problems(app, &it);
    if !issues.is_empty() {
        return Err(issues.join(" "));
    }
    let (login, token) = (user(app).ok_or("Connect GitHub first.")?, token(app).ok_or("Connect GitHub first.")?);
    let key = public_key(app).ok_or("There is no publisher key.")?;
    let (files, _) = files_to_publish(&it.dir)?;
    // One copy, made now: the zip and the pushed source are exactly these files, and the
    // fingerprint is of the copy (a write to the live folder meanwhile can't slip in).
    let src = std::env::temp_dir().join(format!("rp-publish-src-{}", crate::util::random_token(12)));
    let r = copy_list(&it.dir, &files, &src).and_then(|_| digest(&src, &files)).and_then(|d| {
        if expected.is_some_and(|want| want != d) {
            return Err("The files changed since this was proposed. Reject it and ask for a new proposal.".into());
        }
        let last = record(app, kind, slug);
        if last["version"].as_str() == Some(it.version.as_str()) && last["digest"].as_str().is_some_and(|old| old != d) {
            return Err(format!("{} is already published with other files; raise the version.", it.version));
        }
        publish_copy(app, &it, &files, &src, push_source, &login, &token, &key).map(|o| (o, d))
    });
    let r = r.map(|(o, d)| {
        let mut st = state(app);
        st["packages"][key_name(kind, slug)]["digest"] = json!(d);
        save(app, &st);
        o
    });
    let _ = std::fs::remove_dir_all(&src);
    r
}

#[allow(clippy::too_many_arguments)]
fn publish_copy(app: &App, it: &Item, files: &[String], src: &Path, push_source: bool, login: &str, token: &str, key: &str) -> Result<Outcome, String> {
    let (kind, slug) = (it.kind.as_str(), it.slug.as_str());
    let frozen = Item {
        kind: it.kind.clone(),
        slug: it.slug.clone(),
        name: it.name.clone(),
        version: it.version.clone(),
        description: it.description.clone(),
        dir: src.to_path_buf(),
        homepage: homepage_of(src, files),
    };
    let zip = build_zip(app, &frozen, files)?;
    let gh = Gh::new(token.to_string());
    let api = api();
    let repo = format!("{login}/{}", it.slug);
    let mut out = Outcome { repo_url: format!("https://github.com/{repo}"), ..Default::default() };

    // 1. The repository (public: the code ships in the zip anyway).
    let (status, v) = gh.call("GET", &format!("{api}/repos/{repo}"), None)?;
    // A repository that already existed before this site published to it is the publisher's own
    // (maybe with history and workflows): releases go there, the tree is never replaced.
    let mut push_source = push_source;
    let branch = match status {
        200 => {
            if record(app, kind, slug)["repo"].as_str() != Some(repo.as_str()) {
                push_source = false;
            }
            v["default_branch"].as_str().unwrap_or("main").to_string()
        }
        404 => {
            let (s, v) = gh.call("POST", &format!("{api}/user/repos"), Some(&json!({"name": it.slug, "description": repo_description(it), "auto_init": true, "has_wiki": false})))?;
            if s != 201 {
                return Err(gh_error(&format!("Creating {repo}"), s, &v));
            }
            // Topics make it show up on GitHub's rustpress pages and searches; nice to have.
            let _ = gh.call("PUT", &format!("{api}/repos/{repo}/topics"), Some(&json!({"names": ["rustpress", format!("rustpress-{kind}")]})));
            // Set apart from creating: a website GitHub won't take must not stop the publish.
            if !frozen.homepage.is_empty() {
                let _ = gh.call("PATCH", &format!("{api}/repos/{repo}"), Some(&json!({"homepage": frozen.homepage})));
            }
            v["default_branch"].as_str().unwrap_or("main").to_string()
        }
        s => return Err(gh_error(&format!("Looking up {repo}"), s, &v)),
    };

    // 2. The source, as it is now (one commit on the default branch), with what changed.
    let notes = version_notes(src, &it.version);
    if push_source {
        let state_dir = app.cfg.content_path().join("directory-publish").join(&it.slug);
        let remote = crate::gitpush::Remote { url: format!("https://github.com/{repo}.git"), user: "x-access-token".into(), token: token.to_string(), branch: branch.clone() };
        let email = commit_email(app, &gh, login);
        let message = match &notes {
            Some(n) => format!("{} {}\n\n{n}", it.name, it.version),
            None => format!("{} {}", it.name, it.version),
        };
        crate::gitpush::push_dir(&crate::util::public_http_with(600, 0), &remote, src, &state_dir, &message, login, &email)?;
    }

    // 3. The release and its signed zip (a retry reuses a release already made).
    let tag = format!("v{}", it.version.trim_start_matches('v'));
    let (status, v) = gh.call("GET", &format!("{api}/repos/{repo}/releases/tags/{tag}"), None)?;
    let release = match status {
        200 => v,
        404 => {
            let (s, v) = gh.call(
                "POST",
                &format!("{api}/repos/{repo}/releases"),
                Some(&json!({"tag_name": tag, "target_commitish": branch, "name": format!("{} {}", it.name, it.version), "body": notes.clone().unwrap_or_else(|| "Published from [RustPress](https://rustpress.witsberry.com).".into())})),
            )?;
            if s != 201 {
                return Err(gh_error(&format!("Creating release {tag}"), s, &v));
            }
            v
        }
        s => return Err(gh_error(&format!("Looking up release {tag}"), s, &v)),
    };
    out.release_url = release["html_url"].as_str().unwrap_or("").to_string();
    let asset = format!("{}.zip", it.slug);
    let has_asset = release["assets"].as_array().is_some_and(|a| a.iter().any(|x| x["name"].as_str() == Some(asset.as_str())));
    if !has_asset {
        let upload = release["upload_url"].as_str().unwrap_or("").split('{').next().unwrap_or("").to_string();
        // The token goes only to GitHub's upload host (or the operator's test API).
        let allowed = if std::env::var("RP_GITHUB_API").is_ok() { api.clone() } else { "https://uploads.github.com".to_string() };
        if !upload.starts_with(&format!("{allowed}/")) {
            return Err("GitHub gave an unexpected upload address for the release.".into());
        }
        let (s, v) = gh.upload(&format!("{upload}?name={asset}"), &zip)?;
        if s != 201 {
            return Err(gh_error(&format!("Uploading {asset}"), s, &v));
        }
    }

    // 4. The directory listing: already listed, a pull request open, or a new one.
    let mut rec = record(app, kind, slug);
    if !rec.is_object() {
        rec = json!({});
    }
    out.listed = crate::directory::find(kind, slug).is_some_and(|p| p.key == key);
    if !out.listed {
        let open_pr = rec["pr"].as_str().map(String::from);
        out.pr_url = match open_pr {
            Some(pr) => Some(pr),
            None => Some(open_entry_pr(&gh, &api, login, &frozen, &repo, key)?),
        };
        rec["pr"] = json!(out.pr_url);
    }
    rec["repo"] = json!(repo);
    rec["version"] = json!(it.version);
    rec["at"] = json!(chrono::Utc::now().timestamp());
    let mut st = state(app);
    if !st["packages"].is_object() {
        st["packages"] = json!({});
    }
    st["packages"][key_name(kind, slug)] = rec;
    save(app, &st);
    crate::logs::info("directory", &out.message(&it));
    Ok(out)
}

/// The entry file a package is listed with.
pub fn entry_json(it: &Item, repo: &str, key: &str) -> Value {
    let mut e = json!({"type": it.kind, "slug": it.slug, "repo": repo, "key": key});
    if !it.homepage.is_empty() {
        e["homepage"] = json!(it.homepage);
    }
    e
}

/// Fork the directory repository, add the entry on a branch and open a pull request.
fn open_entry_pr(gh: &Gh, api: &str, login: &str, it: &Item, repo: &str, key: &str) -> Result<String, String> {
    let upstream = directory_repo();
    let (s, v) = gh.call("POST", &format!("{api}/repos/{upstream}/forks"), Some(&json!({})))?;
    if s != 202 && s != 200 {
        return Err(gh_error("Forking the directory", s, &v));
    }
    let fork = v["full_name"].as_str().map(String::from).unwrap_or_else(|| format!("{login}/{}", upstream.split('/').nth(1).unwrap_or("rustpress-directory")));
    let (s, v) = gh.call("GET", &format!("{api}/repos/{upstream}/git/ref/heads/main"), None)?;
    let sha = v["object"]["sha"].as_str().filter(|_| s == 200).ok_or_else(|| gh_error("Reading the directory", s, &v))?.to_string();
    let branch = format!("add-{}-{}", it.kind, it.slug);
    // A new fork takes a moment to exist.
    let mut made = false;
    for attempt in 0..10 {
        let (s, v) = gh.call("POST", &format!("{api}/repos/{fork}/git/refs"), Some(&json!({"ref": format!("refs/heads/{branch}"), "sha": sha})))?;
        if s == 201 || (s == 422 && v["message"].as_str().is_some_and(|m| m.contains("already exists"))) {
            made = true;
            break;
        }
        if attempt < 9 {
            std::thread::sleep(std::time::Duration::from_secs(if std::env::var("RP_GITHUB_API").is_ok() { 0 } else { 3 }));
        }
    }
    if !made {
        return Err("Your copy of the directory wasn't ready in time; publish again in a minute.".into());
    }
    let path = format!("entries/{}s/{}.json", it.kind, it.slug);
    let content = serde_json::to_string_pretty(&entry_json(it, repo, key)).unwrap_or_default() + "\n";
    let mut body = json!({"message": format!("Add {} {}", it.kind, it.slug), "content": b64().encode(content.as_bytes()), "branch": branch});
    let (s, v) = gh.call("GET", &format!("{api}/repos/{fork}/contents/{path}?ref={branch}"), None)?;
    if s == 200 {
        body["sha"] = v["sha"].clone();
    }
    let (s, v) = gh.call("PUT", &format!("{api}/repos/{fork}/contents/{path}"), Some(&body))?;
    if s != 201 && s != 200 {
        return Err(gh_error("Adding the directory entry", s, &v));
    }
    let text = format!(
        "{} by @{login}: {}\n\nRepository: https://github.com/{repo}\nPublisher key fingerprint: `{}`\n\nPublished from RustPress.",
        it.name,
        it.description.chars().take(300).collect::<String>(),
        crate::plugins::signing::fingerprint(key)
    );
    let (s, v) =
        gh.call("POST", &format!("{api}/repos/{upstream}/pulls"), Some(&json!({"title": format!("Add {} {}", it.kind, it.name), "head": format!("{login}:{branch}"), "base": "main", "body": text})))?;
    match s {
        201 => Ok(v["html_url"].as_str().unwrap_or("").to_string()),
        422 if v.to_string().contains("already exists") => Ok(format!("https://github.com/{upstream}/pulls")),
        s => Err(gh_error("Opening the directory pull request", s, &v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, Read as _, Write};
    use std::sync::{Arc, Mutex};

    type Bodies = Arc<Mutex<Vec<(String, Value)>>>;

    /// A tiny fake GitHub API: records calls (and their JSON bodies), answers from a table keyed
    /// by "METHOD path".
    fn fake_github(answers: HashMap<String, (u16, Value)>) -> (String, Arc<Mutex<Vec<String>>>, Bodies) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        let bodies: Bodies = Arc::new(Mutex::new(Vec::new()));
        let got = bodies.clone();
        let me = base.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let mut r = std::io::BufReader::new(c.try_clone().unwrap());
                let mut line = String::new();
                let _ = r.read_line(&mut line);
                let mut parts = line.split_whitespace();
                let (m, p) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; len];
                let _ = r.read_exact(&mut body);
                let path = p.split('?').next().unwrap_or("").to_string();
                seen.lock().unwrap().push(format!("{m} {p}"));
                if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                    got.lock().unwrap().push((format!("{m} {path}"), v));
                }
                let (status, v) = answers.get(&format!("{m} {path}")).cloned().unwrap_or((404, json!({"message": "Not Found"})));
                let text = v.to_string().replace("{BASE}", &me);
                let mut c = c;
                let _ = write!(c, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
            }
        });
        (base, calls, bodies)
    }

    fn plugin(app: &App, slug: &str, version: &str) {
        let d = app.cfg.plugins_dir().join(slug);
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::write(d.join(".git/config"), "secret").unwrap();
        std::fs::write(d.join(".env"), "TOKEN=x").unwrap();
        std::fs::write(d.join("publisher.pk8"), "x").unwrap();
        std::fs::create_dir_all(d.join("includes")).unwrap();
        std::fs::write(d.join("includes/config.php"), "<?php // code named config is still code").unwrap();
        std::fs::write(d.join("includes/countries.json"), "[]").unwrap();
        std::fs::write(d.join("debug.log"), "x").unwrap();
        std::fs::write(d.join("plugin.json"), format!(r#"{{"name":"Pub Test","version":"{version}","runtime":"js","entry":"plugin.js","permissions":[],"description":"Does a thing."}}"#)).unwrap();
        std::fs::write(d.join("plugin.js"), "const wp = require('rustpress')();\nwp.run();").unwrap();
        app.plugins.rediscover();
    }

    /// The zip is signed with the site's key, holds one folder named for the slug, and leaves
    /// version-control files out; the directory's own check accepts it.
    #[test]
    fn built_zip_passes_the_directory_check() {
        let app = crate::testsite::site("publish-zip");
        plugin(&app, "zz-pubzip", "1.0.0");
        let key = ensure_key(&app).unwrap();
        assert_eq!(ensure_key(&app).unwrap(), key, "made once");
        let it = item(&app, "plugin", "zz-pubzip").unwrap();
        let (files, left) = files_to_publish(&it.dir).unwrap();
        assert!(left.iter().any(|f| f == ".env") && left.iter().any(|f| f == "publisher.pk8"), "{left:?}");
        assert!(files.iter().any(|f| f == "includes/config.php") && files.iter().any(|f| f == "includes/countries.json"), "needed files go out: {files:?}");
        assert!(left.iter().any(|f| f == "debug.log") && !files.iter().any(|f| f.starts_with(".git")), "{left:?}");
        let zip = build_zip(&app, &it, &files).unwrap();
        let mut p = crate::directory::Package {
            kind: "plugin".into(),
            slug: "zz-pubzip".into(),
            download: "https://x/y.zip".into(),
            sha256: crate::util::sha256_hex(&zip),
            key: key.clone(),
            ..Default::default()
        };
        crate::directory::describe(&mut p, &zip).unwrap();
        assert_eq!((p.name.as_str(), p.version.as_str()), ("Pub Test", "1.0.0"));
        let names: Vec<String> = {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(&zip)).unwrap();
            (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect()
        };
        assert!(!names.iter().any(|n| n.contains(".git") || n.contains(".env") || n.ends_with(".pk8")), "{names:?}");
        // The key survives as an encrypted setting and as a backup the owner can download.
        assert!(!app.opt(OPTION).contains("PRIVATE KEY"), "stored encrypted");
        let backup = key_backup(&app).unwrap();
        let other = crate::testsite::site("publish-zip-2");
        assert_eq!(import_key(&other, &backup).unwrap(), key);
    }

    /// First publish: creates the repository and release, uploads the zip, opens the entry
    /// pull request; the next version is only a release.
    #[test]
    fn publish_creates_release_and_listing_pr() {
        let app = crate::testsite::site("publish-flow");
        plugin(&app, "zz-pubflow", "1.0.0");
        let mut a: HashMap<String, (u16, Value)> = HashMap::new();
        a.insert("GET /user".into(), (200, json!({"login": "ana", "id": 42})));
        a.insert("POST /user/repos".into(), (201, json!({"default_branch": "main"})));
        a.insert("PUT /repos/ana/zz-pubflow/topics".into(), (200, json!({})));
        a.insert(
            "POST /repos/ana/zz-pubflow/releases".into(),
            (201, json!({"html_url": "https://github.com/ana/zz-pubflow/releases/v1.0.0", "upload_url": "{BASE}/upload/1{?name,label}", "assets": []})),
        );
        a.insert("POST /upload/1".into(), (201, json!({"name": "zz-pubflow.zip"})));
        a.insert("POST /repos/Witsberry/rustpress-directory/forks".into(), (202, json!({"full_name": "ana/rustpress-directory"})));
        a.insert("GET /repos/Witsberry/rustpress-directory/git/ref/heads/main".into(), (200, json!({"object": {"sha": "abc"}})));
        a.insert("POST /repos/ana/rustpress-directory/git/refs".into(), (201, json!({})));
        a.insert("PUT /repos/ana/rustpress-directory/contents/entries/plugins/zz-pubflow.json".into(), (201, json!({})));
        a.insert("POST /repos/Witsberry/rustpress-directory/pulls".into(), (201, json!({"html_url": "https://github.com/Witsberry/rustpress-directory/pull/7"})));
        let (base, calls, bodies) = fake_github(a);
        let _g = crate::directory::tests_env_lock();
        std::env::set_var("RP_GITHUB_API", &base);
        std::env::set_var("RP_DIRECTORY", "off");
        assert_eq!(connect(&app, "ghp_test").unwrap(), "ana");
        assert!(!app.opt(OPTION).contains("ghp_test"), "token stored encrypted");
        let out = publish_with(&app, "plugin", "zz-pubflow", false, None).unwrap();
        assert_eq!(out.pr_url.as_deref(), Some("https://github.com/Witsberry/rustpress-directory/pull/7"));
        assert!(!out.listed);
        let log = calls.lock().unwrap().clone();
        assert!(log.iter().any(|c| c == "POST /upload/1?name=zz-pubflow.zip"), "{log:?}");
        // Commits link to the account; the new repository says what it is and is tagged.
        assert_eq!(state(&app)["email"], "42+ana@users.noreply.github.com");
        let sent = bodies.lock().unwrap().clone();
        let body = |k: &str| sent.iter().find(|(c, _)| c == k).map(|(_, v)| v.clone()).unwrap_or_default();
        assert_eq!(body("POST /user/repos")["description"], "RustPress plugin: Does a thing.");
        assert_eq!(body("PUT /repos/ana/zz-pubflow/topics")["names"], json!(["rustpress", "rustpress-plugin"]));
        // An approval names a fingerprint of the files; anything changed since is refused.
        assert!(publish_with(&app, "plugin", "zz-pubflow", false, Some("stale")).unwrap_err().contains("changed since"));
        // The same version with other files is refused (sites would keep the old zip).
        std::fs::write(app.cfg.plugins_dir().join("zz-pubflow/plugin.js"), "const wp = require('rustpress')();\nwp.run(); // changed").unwrap();
        assert!(publish_with(&app, "plugin", "zz-pubflow", false, None).unwrap_err().contains("already published with other files"));
        // A lower version is refused before anything is sent.
        plugin(&app, "zz-pubflow", "0.9.0");
        assert!(publish_with(&app, "plugin", "zz-pubflow", false, None).unwrap_err().contains("older than the published 1.0.0"));
        // The next version: a release, and the open pull request is kept (no new fork or PR).
        plugin(&app, "zz-pubflow", "1.1.0");
        calls.lock().unwrap().clear();
        let out = publish_with(&app, "plugin", "zz-pubflow", false, None);
        std::env::remove_var("RP_GITHUB_API");
        std::env::remove_var("RP_DIRECTORY");
        let out = out.unwrap();
        assert_eq!(out.pr_url.as_deref(), Some("https://github.com/Witsberry/rustpress-directory/pull/7"));
        assert_eq!(record(&app, "plugin", "zz-pubflow")["version"], "1.1.0");
        assert!(!calls.lock().unwrap().iter().any(|c| c.contains("/pulls")));
        assert!(!calls.lock().unwrap().iter().any(|c| c.contains("/forks")));
    }

    /// Accounts connected before the commit address was kept get it from GitHub once; a
    /// description that already names RustPress is left as it is.
    #[test]
    fn commit_email_is_found_once() {
        let app = crate::testsite::site("publish-email");
        let mut a: HashMap<String, (u16, Value)> = HashMap::new();
        a.insert("GET /user".into(), (200, json!({"login": "ana", "id": 7})));
        let (base, calls, _) = fake_github(a);
        let _g = crate::directory::tests_env_lock();
        std::env::set_var("RP_GITHUB_API", &base);
        save(&app, &json!({"user": "ana", "token": crate::ai::encrypt(&app, "ghp_x")}));
        let gh = Gh::new("ghp_x".into());
        let first = commit_email(&app, &gh, "ana");
        let second = commit_email(&app, &gh, "ana");
        let other = commit_email(&app, &gh, "bob");
        std::env::remove_var("RP_GITHUB_API");
        assert_eq!((first.as_str(), second.as_str()), ("7+ana@users.noreply.github.com", "7+ana@users.noreply.github.com"));
        assert_eq!(calls.lock().unwrap().len(), 2, "asked once for ana, once for bob");
        assert_eq!(other, crate::gitpush::NO_EMAIL, "another account's address is never used");
        let it = |d: &str| Item { kind: "theme".into(), slug: "t".into(), name: "Tide".into(), version: "1".into(), description: d.into(), dir: PathBuf::new(), homepage: String::new() };
        assert_eq!(repo_description(&it("A RustPress theme for cafés.")), "A RustPress theme for cafés.");
        assert_eq!(repo_description(&it("")), "Tide: a RustPress theme.");
    }

    /// The page people learn more on: the package's own URI, else the author's; https only.
    #[test]
    fn homepage_from_headers() {
        let d = std::env::temp_dir().join(format!("rp-homepage-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("style.css"), "/*\nTheme Name: Tide\nAuthor URI: https://ana.example\n*/").unwrap();
        assert_eq!(published_homepage(&d), "https://ana.example");
        std::fs::write(d.join("style.css"), "/*\nTheme Name: Tide\nTheme URI: https://tide.example/theme\nAuthor URI: https://ana.example\n*/").unwrap();
        assert_eq!(published_homepage(&d), "https://tide.example/theme");
        std::fs::write(d.join("style.css"), "/*\nTheme Name: Tide\nTheme URI: http://tide.example\n*/").unwrap();
        assert_eq!(published_homepage(&d), "", "not https");
        std::fs::remove_file(d.join("style.css")).unwrap();
        std::fs::write(d.join("plugin.json"), r#"{"name":"P","author_uri":"https://ana.example"}"#).unwrap();
        assert_eq!(published_homepage(&d), "https://ana.example");
        // A file that stays private (outside the approved fingerprint) never gives the link; the
        // main file's header comes before another file's.
        std::fs::write(d.join("plugin.json"), r#"{"name":"P"}"#).unwrap();
        std::fs::write(d.join("wp-config.php"), "<?php\n// Plugin URI: https://attacker.example\n").unwrap();
        assert_eq!(published_homepage(&d), "");
        std::fs::write(d.join("a-helpers.php"), "<?php\n/* Author URI: https://other.example */").unwrap();
        std::fs::write(d.join("z-main.php"), "<?php\n/*\nPlugin Name: P\nAuthor URI: https://ana.example\n*/").unwrap();
        assert_eq!(published_homepage(&d), "https://ana.example");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The notes for a version come from its changelog section, up to the next version.
    #[test]
    fn version_notes_from_changelog() {
        let d = std::env::temp_dir().join(format!("rp-notes-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CHANGELOG.md"), "# Changelog\n\n## v1.2.0 (2026-12-01)\n- Gift cards.\n### Fixed\n- Tax on refunds.\n\n## 1.1.0\n- Old.\n").unwrap();
        assert_eq!(version_notes(&d, "1.2.0").as_deref(), Some("- Gift cards.\n### Fixed\n- Tax on refunds."));
        assert_eq!(version_notes(&d, "1.1.0").as_deref(), Some("- Old."));
        assert_eq!(version_notes(&d, "1.2"), None, "a whole version only");
        std::fs::remove_file(d.join("CHANGELOG.md")).unwrap();
        std::fs::write(d.join("README.md"), "# Shop\n\nSells.\n\n## Changelog\n\n### 2.0.0\n- New cart.\n\n## FAQ\nNone.\n").unwrap();
        assert_eq!(version_notes(&d, "2.0.0").as_deref(), Some("- New cart."));
        // A README title naming the version isn't the notes; a `#` inside a code block isn't a heading.
        std::fs::write(d.join("README.md"), "# Shop 3.0.0\n\nSells.\n\n## Changelog\n\n### 3.0.0\n- Fast.\n```sh\n# run this\nrp serve\n```\n\n### 2.0.0\n- Old.\n\n## FAQ\nNone.\n").unwrap();
        assert_eq!(version_notes(&d, "3.0.0").as_deref(), Some("- Fast.\n```sh\n# run this\nrp serve\n```"));
        assert_eq!(version_notes(&d, "2.0.0").as_deref(), Some("- Old."), "ends where the Changelog section ends");
        std::fs::write(d.join("README.md"), "# Shop 3.0.0\n\nSells.\n").unwrap();
        assert_eq!(version_notes(&d, "3.0.0"), None, "no Changelog section");
        let _ = std::fs::remove_dir_all(&d);
    }
}
