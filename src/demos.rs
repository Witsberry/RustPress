//! Theme demos: sample sites a theme ships, so an owner can make their site look like the theme's
//! screenshot in one step (Appearance › Demos).
//!
//! A demo is a folder `demos/<name>/` in the theme (or its parent):
//!
//! * `demo.json`: `{"title", "description", "requires": ["shop-core"], "front_page": "home",
//!   "posts_page": "blog", "menus": {"primary": "Main menu"}, "options": {"hero_title": "…",
//!   "hero_image": {"media": "hero.jpg"}, "about": {"page": "about"}}, "widgets": {"sidebar-1":
//!   ["<!-- wp:search /-->"]}, "settings": {"blogname": "…", "posts_per_page": 6}}` (settings: only
//!   those in `SETTINGS`);
//! * `content.xml`: a WordPress export (WXR) of its pages, posts, menus and media;
//! * `media/`: the media files the export names, by file name (nothing is downloaded);
//! * `screenshot.webp` (or .png / .jpg): its card picture.
//!
//! Importing runs the WordPress importer with the files from `media/`, marks every item it makes
//! (`_rp_demo`), and sets the front page, posts page, menu locations, theme options, widgets and
//! settings it names:
//! only those the owner hasn't set, unless the owner asks to replace them. Running it again adds
//! nothing twice. It runs in the request, within the limits below, so it works on every host.

use crate::app::App;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// Most demos a theme offers.
pub const MAX_DEMOS: usize = 12;
/// Largest content.xml.
pub const MAX_XML: u64 = 8 * 1024 * 1024;
/// Most items (pages, posts, menu items, media) in one demo.
pub const MAX_ITEMS: usize = 500;
/// Most media files, and their size together.
pub const MAX_MEDIA_FILES: usize = 150;
pub const MAX_MEDIA_BYTES: u64 = 60 * 1024 * 1024;
const MAX_JSON: u64 = 256 * 1024;
/// Settings a demo may set: how the site reads, never how it works (addresses, sign-up, mail…).
pub const SETTINGS: &[(&str, &str)] =
    &[("blogname", "Site title"), ("blogdescription", "Tagline"), ("posts_per_page", "Posts per page"), ("date_format", "Date format"), ("time_format", "Time format")];
const SHOTS: &[&str] = &["screenshot.webp", "screenshot.png", "screenshot.jpg"];

#[derive(Debug, Clone)]
pub struct Demo {
    /// Folder name.
    pub slug: String,
    pub title: String,
    pub description: String,
    /// Address of its screenshot ("" when it has none).
    pub screenshot: String,
    pub requires: Vec<String>,
    pub front_page: String,
    pub posts_page: String,
    /// Theme location → menu name.
    pub menus: Vec<(String, String)>,
    pub options: Map<String, Value>,
    /// Sidebar → its widgets' block markup.
    pub widgets: Vec<(String, Vec<String>)>,
    /// Option name (one of `SETTINGS`) → value.
    pub settings: Vec<(String, String)>,
    pub dir: PathBuf,
}

fn plain(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn regular(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

fn text(v: &Value, max: usize) -> String {
    v.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(max).collect()
}

/// Files in a demo's media folder (folders like `2026/02/` allowed, 3 deep): plain media files
/// only, no links. (count, bytes)
fn media_files(dir: &Path, depth: usize) -> Result<(usize, u64), String> {
    let (mut n, mut bytes) = (0, 0);
    for e in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let t = e.file_type().map_err(|e| e.to_string())?;
        if t.is_dir() && depth < 3 && !name.starts_with('.') {
            let (a, b) = media_files(&e.path(), depth + 1)?;
            n += a;
            bytes += b;
            if n > MAX_MEDIA_FILES {
                break;
            }
            continue;
        }
        let ext = name.rsplit_once('.').map(|(_, x)| x.to_ascii_lowercase()).unwrap_or_default();
        if !t.is_file() || name.starts_with('.') || !crate::media::ALLOWED.contains(&ext.as_str()) || ext == "svg" {
            return Err(format!("media/…/{name}: only plain media files (no links, SVG or code)"));
        }
        n += 1;
        bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
    }
    Ok((n, bytes))
}

/// One demo folder, checked. `base_url`: the address of the theme folder it is in.
pub fn read(theme_dir: &Path, base_url: &str, slug: &str) -> Result<Demo, String> {
    if !plain(slug, 60) {
        return Err("the folder name may only have letters, digits, - and _".into());
    }
    let dir = theme_dir.join("demos").join(slug);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Err("not a folder".into());
    }
    let json = dir.join("demo.json");
    if !regular(&json) || std::fs::metadata(&json).map(|m| m.len()).unwrap_or(0) > MAX_JSON {
        return Err("demo.json is missing (or larger than 256 KB)".into());
    }
    let j: Value = serde_json::from_str(&std::fs::read_to_string(&json).map_err(|e| e.to_string())?).map_err(|e| format!("demo.json: {e}"))?;
    let title = text(&j["title"], 100);
    if title.is_empty() {
        return Err("demo.json has no title".into());
    }
    let xml = dir.join("content.xml");
    if !regular(&xml) {
        return Err("content.xml is missing".into());
    }
    if std::fs::metadata(&xml).map(|m| m.len()).unwrap_or(0) > MAX_XML {
        return Err(format!("content.xml is larger than {} MB", MAX_XML / 1024 / 1024));
    }
    let media = dir.join("media");
    if std::fs::symlink_metadata(&media).is_ok_and(|m| m.is_dir()) {
        let (n, bytes) = media_files(&media, 0)?;
        if n > MAX_MEDIA_FILES || bytes > MAX_MEDIA_BYTES {
            return Err(format!("media/ has more than {MAX_MEDIA_FILES} files or {} MB", MAX_MEDIA_BYTES / 1024 / 1024));
        }
    } else if media.exists() {
        return Err("media must be a folder".into());
    }
    let screenshot = SHOTS.iter().find(|f| regular(&dir.join(f))).map(|f| format!("{}/demos/{slug}/{f}", base_url.trim_end_matches('/'))).unwrap_or_default();
    let page = |k: &str| Some(text(&j[k], 200)).filter(|s| s.is_empty() || plain(s, 200)).unwrap_or_default();
    Ok(Demo {
        slug: slug.to_string(),
        title,
        description: text(&j["description"], 500),
        screenshot,
        requires: j["requires"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).take(20).map(String::from).collect(),
        front_page: page("front_page"),
        posts_page: page("posts_page"),
        menus: j["menus"].as_object().into_iter().flatten().filter(|(k, _)| plain(k, 60)).map(|(k, v)| (k.clone(), text(v, 100))).filter(|(_, v)| !v.is_empty()).take(20).collect(),
        options: j["options"].as_object().cloned().unwrap_or_default(),
        widgets: j["widgets"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| plain(k, 60))
            .take(20)
            .map(|(k, v)| (k.clone(), v.as_array().into_iter().flatten().filter_map(|w| w.as_str()).filter(|w| !w.trim().is_empty()).take(30).map(String::from).collect()))
            .collect(),
        settings: j["settings"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| SETTINGS.iter().any(|(n, _)| n == k))
            .map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string()).chars().filter(|c| !c.is_control()).take(200).collect()))
            .filter(|(k, v): &(String, String)| k != "posts_per_page" || v.parse::<u32>().is_ok_and(|n| (1..=100).contains(&n)))
            .collect(),
        dir,
    })
}

/// The demos in a theme folder, and the ones left out with why (for check_project).
pub fn list(theme_dir: &Path, base_url: &str) -> (Vec<Demo>, Vec<(String, String)>) {
    let root = theme_dir.join("demos");
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    if !std::fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir()) {
        return (ok, bad);
    }
    let mut names: Vec<String> = std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect();
    names.sort();
    for n in names {
        match read(theme_dir, base_url, &n) {
            Ok(d) if ok.len() < MAX_DEMOS => ok.push(d),
            Ok(_) => bad.push((format!("demos/{n}"), format!("a theme offers at most {MAX_DEMOS} demos"))),
            Err(e) => bad.push((format!("demos/{n}"), e)),
        }
    }
    (ok, bad)
}

/// The active theme's demos (a child theme's, then its parent's; a child's folder of the same
/// name wins). None while a workspace theme is previewed: its files aren't approved yet.
pub fn for_active(app: &App) -> Vec<Demo> {
    if crate::themes::previewing(app) {
        return Vec::new();
    }
    let Some(t) = crate::themes::active(app) else { return Vec::new() };
    let mut out: Vec<Demo> = Vec::new();
    for (i, dir) in crate::themes::dirs(app).into_iter().enumerate() {
        let base = app.content_url(&format!("themes/{}", if i == 0 { &t.slug } else { &t.template }));
        for d in list(&dir, &base).0 {
            if out.len() < MAX_DEMOS && !out.iter().any(|o| o.slug == d.slug) {
                out.push(d);
            }
        }
    }
    out
}

pub fn find(app: &App, slug: &str) -> Option<Demo> {
    for_active(app).into_iter().find(|d| d.slug == slug)
}

/// A setting the demo sets, as it is and as the demo has it.
#[derive(Debug, Clone)]
pub struct Change {
    pub what: String,
    pub now: String,
    pub demo: String,
    /// Not chosen by the owner (unset, or as an earlier demo set it): the demo sets it even
    /// without "replace".
    pub unset: bool,
}

#[derive(Debug, Default)]
pub struct Plan {
    /// Items by kind ("pages", "posts", "media", "menus").
    pub counts: Vec<(String, usize)>,
    /// Of those, already here from an earlier import of this demo (kept as they are).
    pub already: usize,
    /// Media the export names that aren't in media/.
    pub missing_media: Vec<String>,
    pub changes: Vec<Change>,
    /// Plugins it needs that aren't installed and on.
    pub missing_plugins: Vec<String>,
    /// Other demos imported here: (mark, title, items still here).
    pub previous: Vec<(String, String, usize)>,
}

/// What each import set, so a later demo can tell a value a demo chose from the owner's:
/// option `rp_theme_demos` = {mark: {"title", "at", "menus": [names], "set": {key: value}}}.
const STATE: &str = "rp_theme_demos";

fn state(app: &App) -> Map<String, Value> {
    app.opt_json(STATE).as_object().cloned().unwrap_or_default()
}

/// The mark of this theme's demo `slug` (the `_rp_demo` meta is `<mark>#<id in the export>`).
pub fn mark(theme: &str, slug: &str) -> String {
    format!("{theme}/{slug}")
}

/// A name that looks like it holds something private (a key, an address, a person): never in a
/// demo that ships with a theme. By whole words (`ip_address`, `stripe_sk`, `notify_to`).
pub fn private_name(k: &str) -> bool {
    const WORDS: &[&str] = &[
        "key",
        "keys",
        "sk",
        "pk",
        "secret",
        "token",
        "pass",
        "password",
        "pwd",
        "auth",
        "oauth",
        "webhook",
        "callback",
        "recipient",
        "recipients",
        "to",
        "cc",
        "bcc",
        "from",
        "email",
        "mail",
        "phone",
        "tel",
        "mobile",
        "address",
        "ip",
        "user",
        "users",
        "author",
        "customer",
        "order",
        "orders",
        "download",
        "downloads",
        "license",
        "licence",
        "api",
        "private",
        "session",
        "nonce",
        "hash",
        "salt",
        "account",
        "billing",
        "shipping",
        "card",
        "iban",
        "tax",
        "vat",
        "ssn",
        "dob",
        "credentials",
        "login",
    ];
    let l = k.to_ascii_lowercase();
    l.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| WORDS.contains(&w)) || ["apikey", "secret", "token", "password", "webhook", "@"].iter().any(|w| l.contains(w))
}

/// `current` is what some demo import set `key` to: not the owner's choice.
fn demo_set(st: &Map<String, Value>, key: &str, current: &str) -> bool {
    st.values().any(|e| e["set"][key].as_str() == Some(current))
}

fn like_mark(m: &str) -> String {
    format!("{}#%", m.replace('!', "!!").replace('%', "!%").replace('_', "!_"))
}

/// Items of a demo import still here.
fn marked(app: &App, mark: &str) -> Vec<i64> {
    app.db
        .rows(
            "SELECT pm.post_id FROM {postmeta} pm JOIN {posts} p ON p.ID=pm.post_id WHERE pm.meta_key='_rp_demo' AND pm.meta_value LIKE ?1 ESCAPE '!' AND p.post_status<>'trash'",
            &crate::db::params![like_mark(mark)],
        )
        .iter()
        .map(|r| r.i64(0))
        .collect()
}

/// Demos imported on this site: (mark, title, items still here).
pub fn imported(app: &App) -> Vec<(String, String, usize)> {
    state(app).iter().map(|(m, e)| (m.clone(), e["title"].as_str().unwrap_or(m).to_string(), marked(app, m).len())).collect()
}

fn nodes(d: &Demo) -> Result<Vec<crate::importer::Node>, String> {
    let f = std::fs::File::open(d.dir.join("content.xml")).map_err(|e| e.to_string())?;
    let (nodes, _) = crate::importer::parse(std::io::BufReader::new(std::io::Read::take(f, MAX_XML + 1)))?;
    let items = nodes.iter().filter(|n| n.name == "item").count();
    if items > MAX_ITEMS {
        return Err(format!("The demo has {items} items; at most {MAX_ITEMS}."));
    }
    Ok(nodes)
}

fn short(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Null => "(none)".into(),
        Value::Object(o) if o.len() == 1 => o.iter().map(|(k, v)| format!("{k} {}", v.as_str().unwrap_or(""))).collect(),
        other => other.to_string(),
    };
    if s.chars().count() > 60 {
        format!("{}…", s.chars().take(59).collect::<String>())
    } else {
        s
    }
}

/// Whether the demo ships the media file this URL names (by its uploads path, else its name), as
/// the importer looks for it.
pub fn has_media(d: &Demo, url: &str) -> bool {
    crate::importer::media_path(&d.dir.join("media"), &crate::importer::media_key(url)).is_some()
}

/// What importing would add and change. Reads the files; writes nothing.
pub fn plan(app: &App, d: &Demo) -> Result<Plan, String> {
    let nodes = nodes(d)?;
    let theme = crate::themes::active(app).ok_or("No active theme.")?;
    let mine = mark(&theme.slug, &d.slug);
    let st = state(app);
    let mut p = Plan { missing_plugins: crate::plugins::deps::missing(app, &d.requires, ""), ..Default::default() };
    p.previous = imported(app).into_iter().filter(|(m, _, n)| *m != mine && *n > 0).collect();
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    let mut menus = std::collections::BTreeSet::new();
    let mut page_titles = std::collections::HashMap::new();
    for it in nodes.iter().filter(|n| n.name == "item") {
        let ty = it.get("wp:post_type");
        if ty == "nav_menu_item" {
            for c in it.all("category").filter(|c| c.attr("domain") == "nav_menu") {
                menus.insert(c.text.trim().to_string());
            }
            continue;
        }
        if ty == "page" {
            page_titles.insert(it.get("wp:post_name"), it.raw("title").trim().to_string());
        }
        if ty == "attachment" {
            let url = it.get("wp:attachment_url");
            let url = if url.is_empty() { it.get("guid") } else { url };
            if !has_media(d, &url) {
                p.missing_media.push(crate::importer::media_key(&url));
            }
        }
        if app.db.query_i64("SELECT post_id FROM {postmeta} WHERE meta_key='_rp_demo' AND meta_value=?1 LIMIT 1", &crate::db::params![format!("{mine}#{}", it.get("wp:post_id"))]) > 0 {
            p.already += 1;
        }
        let kind = match ty.as_str() {
            "attachment" => "media".to_string(),
            "page" => "pages".to_string(),
            "post" => "posts".to_string(),
            other => app.post_type(other).map(|t| t.label.to_lowercase()).unwrap_or_else(|| other.to_string()),
        };
        *counts.entry(kind).or_default() += 1;
    }
    if !menus.is_empty() {
        counts.insert("menus".into(), menus.len());
    }
    p.counts = counts.into_iter().collect();
    let page_title = |id: i64| app.get_post(id).map(|x| x.title).filter(|t| !t.is_empty()).unwrap_or_else(|| "(none)".into());
    let demo_page = |slug: &str| page_titles.get(slug).cloned().unwrap_or_else(|| format!("“{slug}” (not in the demo)"));
    if !d.front_page.is_empty() {
        let set = app.opt("show_on_front") == "page";
        p.changes.push(Change {
            what: "Front page".into(),
            now: if set { page_title(app.opt("page_on_front").parse().unwrap_or(0)) } else { "Latest posts".into() },
            demo: demo_page(&d.front_page),
            unset: !set || demo_set(&st, "page_on_front", &app.opt("page_on_front")),
        });
    }
    if !d.posts_page.is_empty() {
        let id: i64 = app.opt("page_for_posts").parse().unwrap_or(0);
        p.changes.push(Change { what: "Posts page".into(), now: page_title(id), demo: demo_page(&d.posts_page), unset: id == 0 || demo_set(&st, "page_for_posts", &id.to_string()) });
    }
    let assigned = crate::menus::assigned(app);
    let names: std::collections::HashMap<String, String> = crate::menus::locations(app).into_iter().collect();
    for (loc, menu) in &d.menus {
        let id = assigned.iter().find(|(l, _)| l == loc).map(|(_, id)| *id);
        let now = id.and_then(|id| app.get_term(id)).map(|t| t.name);
        p.changes.push(Change {
            what: format!("Menu: {}", names.get(loc).cloned().unwrap_or_else(|| loc.clone())),
            unset: now.is_none() || demo_set(&st, &format!("menu:{loc}"), &id.unwrap_or(0).to_string()),
            now: now.unwrap_or_else(|| "(none)".into()),
            demo: menu.clone(),
        });
    }
    let sidebars: std::collections::HashMap<String, String> = crate::widgets::sidebars(app).into_iter().collect();
    for (side, list) in &d.widgets {
        let chosen = !widgets_unchosen(app, &st, side);
        let now = crate::widgets::widgets(app, side).len();
        p.changes.push(Change {
            what: format!("Widgets: {}", sidebars.get(side).cloned().unwrap_or_else(|| side.clone())),
            now: if crate::widgets::unchosen(app, side) { "(theme default)".into() } else { format!("{now} widgets") },
            demo: format!("{} widgets", list.len()),
            unset: !chosen,
        });
    }
    for (k, v) in &d.settings {
        let label = SETTINGS.iter().find(|(n, _)| n == k).map(|(_, l)| *l).unwrap_or("");
        p.changes.push(Change { what: label.into(), now: app.opt(k), demo: v.clone(), unset: demo_set(&st, &format!("setting:{k}"), &app.opt(k)) });
    }
    let stored = crate::theme_options::stored(app, &theme.slug);
    for (k, v) in d.options.iter().filter(|(k, _)| !RESERVED_MODS.contains(&k.as_str())) {
        let now = stored.get(k);
        p.changes.push(Change {
            what: format!("Theme option: {k}"),
            now: now.map(short).unwrap_or_else(|| "(default)".into()),
            demo: short(v),
            unset: now.is_none_or(|n| demo_set(&st, &format!("option:{k}"), &n.to_string())),
        });
    }
    Ok(p)
}

/// Theme mods that aren't theme options (menu locations, the custom CSS post): never from a demo.
const RESERVED_MODS: &[&str] = &["nav_menu_locations", "custom_css_post_id", "sidebars_widgets"];

fn widgets_json(app: &App, side: &str) -> String {
    serde_json::to_string(&crate::widgets::widgets(app, side).into_iter().map(|(_, c)| c).collect::<Vec<_>>()).unwrap_or_default()
}

fn widgets_unchosen(app: &App, st: &Map<String, Value>, side: &str) -> bool {
    crate::widgets::unchosen(app, side) || demo_set(st, &format!("widgets:{side}"), &widgets_json(app, side))
}

/// The outcome of an import, for the screen and the log.
pub struct Done {
    pub summary: String,
    pub notes: Vec<String>,
    pub changed: Vec<String>,
}

/// A demo's option value with its media and page names turned into this site's ids (anywhere
/// in it: a repeater's images too). None: something it names isn't in the demo.
fn resolve(app: &App, v: &Value, r: &crate::importer::Report, missing: &mut Vec<String>) -> Value {
    match v {
        // A link option's target by name (`option_out`): its id here.
        Value::Object(o) if o.contains_key("target_ref") => {
            let mut out = o.clone();
            let named = out.remove("target_ref").unwrap_or(Value::Null);
            let target = match named.get("term").and_then(|t| t.as_str()) {
                Some(t) => {
                    let found = t.split_once('/').and_then(|(tax, slug)| app.get_term_by("slug", slug, tax));
                    if found.is_none() {
                        missing.push(format!("term “{t}”"));
                    }
                    found.map(|t| format!("term:{}", t.term_id))
                }
                None => resolve(app, &named, r, missing).as_i64().map(|id| format!("{}:{id}", if named.get("media").is_some() { "media" } else { "post" })),
            };
            out.insert("target".into(), Value::from(target.unwrap_or_else(|| "custom".into())));
            Value::Object(out)
        }
        Value::Object(o)
            if o.len() == 1 && (o.contains_key("media") || o.contains_key("page") || o.contains_key("post"))
                || o.len() == 2 && o.contains_key("post") && o.get("type").is_some_and(|t| t.is_string()) =>
        {
            let (kind, name) = o.iter().find(|(k, _)| *k != "type").unwrap();
            let name = name.as_str().unwrap_or("");
            // Another type than post or page names itself (a shop's products).
            let kind = o.get("type").and_then(|t| t.as_str()).unwrap_or(kind.as_str());
            let id = if kind == "media" {
                r.files.get(name).or_else(|| r.files.iter().find(|(k, _)| k.rsplit('/').next() == Some(name)).map(|(_, id)| id)).copied()
            } else {
                r.ids.iter().find(|(t, s, _)| t == kind && s == name).map(|(_, _, id)| *id)
            };
            match id {
                Some(id) => Value::from(id),
                None => {
                    missing.push(format!("{kind} “{name}”"));
                    Value::Null
                }
            }
        }
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), resolve(app, v, r, missing))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(|v| resolve(app, v, r, missing)).collect()),
        other => other.clone(),
    }
}

/// Import the demo as the current user. `replace`: also change settings the owner chose.
/// `remove_previous`: first remove other demos' content the owner hasn't changed.
pub fn import(app: &App, d: &Demo, replace: bool, remove_previous: bool) -> Result<Done, String> {
    let missing = crate::plugins::deps::missing(app, &d.requires, "");
    if !missing.is_empty() {
        return Err(crate::plugins::deps::message(&format!("The demo “{}”", d.title), &missing));
    }
    let theme = crate::themes::active(app).ok_or("No active theme.")?;
    let nodes = nodes(d)?;
    let mine = mark(&theme.slug, &d.slug);
    let mut notes = Vec::new();
    if remove_previous {
        for (m, title, _) in imported(app).into_iter().filter(|(m, _, _)| *m != mine) {
            let (gone, kept) = remove(app, &m);
            notes.push(format!("Removed {gone} items of the demo “{title}”."));
            if !kept.is_empty() {
                notes.push(format!("Kept because you changed or use them: {}.", kept.iter().take(20).cloned().collect::<Vec<_>>().join(", ")));
            }
        }
    }
    let st = state(app);
    let user = crate::app::current_user_id();
    // Imported again (the theme updated its demo): what the owner hasn't changed takes the new
    // version; what they changed stays theirs.
    let opts = crate::importer::Options { assign_to: Some(user), media_dir: Some(d.dir.join("media")), mark: Some(mine.clone()), refresh: Some(unchanged), ..Default::default() };
    let r = crate::importer::import(app, &nodes, &opts);
    // As imported: a later change (title, text) is the owner's, and removal keeps it.
    for id in r.created.iter().chain(&r.refreshed) {
        if let Some(p) = app.get_post(*id) {
            let f = fingerprint(app, &p);
            app.set_post_meta(*id, "_rp_demo_modified", &f);
        }
    }
    notes.extend(r.notes.clone());
    let mut changed = Vec::new();
    let mut set = Map::new();
    let page_id = |slug: &str| r.ids.iter().find(|(t, s, _)| t == "page" && s == slug).map(|(_, _, id)| *id);
    if !d.front_page.is_empty() {
        let free = replace || app.opt("show_on_front") != "page" || demo_set(&st, "page_on_front", &app.opt("page_on_front"));
        match page_id(&d.front_page) {
            Some(id) if free => {
                app.update_option("show_on_front", "page");
                app.update_option("page_on_front", &id.to_string());
                set.insert("page_on_front".into(), Value::from(id.to_string()));
                changed.push("front page".to_string());
            }
            Some(_) => {}
            None => notes.push(format!("The front page “{}” isn't in the demo's content.", d.front_page)),
        }
    }
    if !d.posts_page.is_empty() {
        let now = app.opt("page_for_posts");
        let free = replace || now.parse::<i64>().unwrap_or(0) == 0 || demo_set(&st, "page_for_posts", &now);
        match page_id(&d.posts_page) {
            Some(id) if free => {
                app.update_option("page_for_posts", &id.to_string());
                set.insert("page_for_posts".into(), Value::from(id.to_string()));
                changed.push("posts page".to_string());
            }
            Some(_) => {}
            None => notes.push(format!("The posts page “{}” isn't in the demo's content.", d.posts_page)),
        }
    }
    if !d.menus.is_empty() {
        let mut assigned = crate::menus::assigned(app);
        for (loc, name) in &d.menus {
            // The demo's own menu of that name (never the owner's).
            let Some(menu) = r.menus.get(name).copied() else {
                notes.push(format!("The menu “{name}” isn't in the demo's content."));
                continue;
            };
            let now = assigned.iter().find(|(l, id)| l == loc && *id > 0).map(|(_, id)| *id);
            if replace || now.is_none_or(|id| demo_set(&st, &format!("menu:{loc}"), &id.to_string())) {
                assigned.retain(|(l, _)| l != loc);
                assigned.push((loc.clone(), menu));
                set.insert(format!("menu:{loc}"), Value::from(menu.to_string()));
                changed.push(format!("menu location {loc}"));
            }
        }
        crate::menus::set_locations(app, &assigned);
    }
    if !d.options.is_empty() {
        let stored = crate::theme_options::stored(app, &theme.slug);
        let mut values = Map::new();
        for (k, v) in d.options.iter().filter(|(k, _)| !RESERVED_MODS.contains(&k.as_str())) {
            if !replace && stored.get(k).is_some_and(|n| !demo_set(&st, &format!("option:{k}"), &n.to_string())) {
                continue;
            }
            let mut missing = Vec::new();
            let v = resolve(app, v, &r, &mut missing);
            if !missing.is_empty() {
                notes.push(format!("Theme option {k}: {} isn't in the demo.", missing.join(", ")));
                if v.is_null() {
                    continue;
                }
            }
            set.insert(format!("option:{k}"), Value::from(v.to_string()));
            values.insert(k.clone(), v);
            changed.push(format!("theme option {k}"));
        }
        if !values.is_empty() {
            crate::theme_options::save(app, &theme.slug, values);
        }
    }
    for (side, list) in &d.widgets {
        if replace || widgets_unchosen(app, &st, side) {
            crate::widgets::save(app, side, list);
            set.insert(format!("widgets:{side}"), Value::from(widgets_json(app, side)));
            changed.push(format!("widgets {side}"));
        }
    }
    for (k, v) in &d.settings {
        // The owner's own: only when asked to replace (or an earlier demo set it).
        if replace || demo_set(&st, &format!("setting:{k}"), &app.opt(k)) {
            app.update_option(k, v);
            set.insert(format!("setting:{k}"), Value::from(app.opt(k)));
            changed.push(k.clone());
        }
    }
    // After the options and widgets moved to the new files.
    // A media file the new version replaced: the old one goes when nothing uses it any more.
    let mut kept_media = Vec::new();
    for (old, _) in &r.replaced {
        let Some(p) = app.get_post(*old) else { continue };
        if !media_used(app, &p) && app.current_user_can_for("delete_post", *old) {
            app.delete_post(*old, true);
        } else {
            kept_media.push(crate::util::strip_tags(&p.title));
        }
    }
    if !kept_media.is_empty() {
        notes.push(format!(
            "The demo has new versions of these images; the earlier ones stay because something uses them (or you may not delete them), and are now yours: removing the demo leaves them. {}.",
            kept_media.join(", ")
        ));
    }
    let mut st = state(app);
    let mut entry = st.get(&mine).cloned().unwrap_or_else(|| serde_json::json!({}));
    entry["title"] = Value::from(d.title.clone());
    entry["at"] = Value::from(chrono::Utc::now().timestamp());
    entry["menus"] = Value::from(d.menus.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>());
    let mut all_set = entry["set"].as_object().cloned().unwrap_or_default();
    all_set.extend(set);
    entry["set"] = Value::Object(all_set);
    st.insert(mine.clone(), entry);
    app.update_option_json(STATE, &Value::Object(st));
    crate::pagecache::content_changed_by(&format!("theme demo {} imported", d.slug));
    let summary = r.summary().replace(" downloaded", " added");
    crate::ai::audit(
        app,
        serde_json::json!({"event": "import_theme_demo", "user": user, "theme": theme.slug, "demo": d.slug, "summary": summary, "changed": changed, "replace": replace, "remove_previous": remove_previous}),
    );
    crate::logs::write(crate::logs::Level::Info, "import", &format!("Theme demo “{}” imported: {summary}", d.title));
    Ok(Done { summary, notes, changed })
}

/// An item a demo import made that the owner hasn't changed since (as `fingerprint` saw it then).
fn unchanged(app: &App, id: i64) -> bool {
    let at = app.post_meta(id, "_rp_demo_modified");
    // Only what the importing user may edit.
    !at.is_empty() && app.current_user_can_for("edit_post", id) && app.get_post(id).is_some_and(|p| fingerprint(app, &p) == at)
}

/// What the owner would change in an item: its text, place, date, terms, custom fields (alt
/// text, featured image, template…) and whether anyone commented. A time stamp could miss an
/// edit in the same second.
fn fingerprint(app: &App, p: &crate::posts::Post) -> String {
    let mut meta: Vec<(String, String)> =
        app.db.get_all_meta(crate::db::MetaType::Post, p.id).into_iter().filter(|(k, _)| !k.starts_with("_rp_demo") && !k.starts_with("_edit_") && k != "_wp_old_slug").collect();
    meta.sort();
    let mut terms: Vec<i64> = app.db.rows("SELECT term_taxonomy_id FROM {term_relationships} WHERE object_id=?1", &crate::db::params![p.id]).iter().map(|r| r.i64(0)).collect();
    terms.sort();
    let comments = app.db.query_i64("SELECT COUNT(*) FROM {comments} WHERE comment_post_ID=?1", &crate::db::params![p.id]);
    // Who may see and answer it too: a password, another author or closed comments are the
    // owner's choice, and a refresh must never undo them.
    crate::util::sha256_hex(
        format!(
            "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{:?}\0{:?}\0{comments}\0{}\0{}\0{}\0{}\0{}",
            p.title,
            p.content,
            p.excerpt,
            p.status,
            p.name,
            p.parent,
            p.date,
            p.menu_order,
            terms,
            meta,
            p.password,
            p.author,
            p.comment_status,
            p.ping_status,
            app.is_sticky(p.id)
        )
        .as_bytes(),
    )[..24]
        .to_string()
}

/// Whether something still uses this attachment: a featured image, an image or block in content
/// (by id, class or file, its sizes too), the site icon or logo, any theme's option values,
/// widgets.
fn media_used(app: &App, p: &crate::posts::Post) -> bool {
    let id = p.id.to_string();
    let url = crate::media::attachment_url(app, p);
    let file = url.split_once("/uploads/").map(|(_, r)| r.to_string()).unwrap_or_else(|| url.rsplit('/').next().unwrap_or("").to_string());
    let (stem, ext) = file.rsplit_once('.').unwrap_or((&file, ""));
    let like = |s: &str| s.replace('!', "!!").replace('%', "!%").replace('_', "!_");
    let in_content = app.db.query_i64(
        "SELECT COUNT(*) FROM {posts} WHERE post_type NOT IN ('revision','attachment') AND post_status<>'trash' AND (post_content LIKE ?1 ESCAPE '!' OR post_content LIKE ?2 ESCAPE '!' OR post_content LIKE ?3 ESCAPE '!' OR post_content LIKE ?4 ESCAPE '!' OR post_content LIKE ?5 ESCAPE '!')",
        &crate::db::params![format!("%wp-image-{id}\"%"), format!("%\"id\":{id},%"), format!("%\"id\":{id}}}%"), format!("%{}%", like(&file)), format!("%{}-%x%.{}%", like(stem), like(ext))],
    ) > 0;
    // An option value naming it: the number itself, anywhere in a theme's values (repeaters too).
    fn names(v: &Value, id: &str) -> bool {
        match v {
            Value::Number(n) => n.to_string() == id,
            // A link option to it (`media:<id>`) too.
            Value::String(s) => s == id || s.strip_prefix("media:") == Some(id),
            Value::Array(a) => a.iter().any(|x| names(x, id)),
            Value::Object(o) => o.iter().any(|(k, x)| !RESERVED_MODS.contains(&k.as_str()) && names(x, id)),
            _ => false,
        }
    }
    let in_options = app.db.rows("SELECT option_value FROM {options} WHERE option_name LIKE 'theme!_mods!_%' ESCAPE '!'", &[]).iter().any(|r| names(&crate::util::maybe_unserialize(&r.str(0)), &id));
    let widgets = app.opt("widget_block");
    app.db.query_i64(
        // A featured image or any other field naming it (a gallery, a plugin's image field).
        "SELECT COUNT(*) FROM {postmeta} pm JOIN {posts} p ON p.ID=pm.post_id WHERE pm.meta_value=?1 AND pm.meta_key NOT LIKE '!_rp!_demo%' ESCAPE '!' AND pm.meta_key<>'_wp_attached_file' AND p.ID<>?2 AND p.post_status<>'trash'",
        &crate::db::params![id.clone(), p.id],
    ) > 0
        || in_content
        // The site's logo and icon, the default share image (Settings › SEO).
        || ["site_icon", "custom_logo", "site_logo"].iter().any(|o| app.opt(o) == id)
        || crate::seo::settings(app)["og_image"].as_i64().is_some_and(|i| i.to_string() == id)
        // A category's or a person's picture (a shop's category image, an avatar).
        || ["termmeta", "usermeta"].iter().any(|t| {
            app.db.query_i64(
                &format!("SELECT COUNT(*) FROM {{{t}}} WHERE meta_value=?1 AND (meta_key LIKE '%image%' OR meta_key LIKE '%thumbnail%' OR meta_key LIKE '%logo%' OR meta_key LIKE '%icon%' OR meta_key LIKE '%photo%' OR meta_key LIKE '%avatar%' OR meta_key LIKE '%picture%')"),
                &crate::db::params![id.clone()],
            ) > 0
        })
        || in_options
        || widgets.contains(&file)
        || widgets.contains(&format!("wp-image-{id}\\\""))
        || widgets.contains(&format!("\\\"id\\\":{id}"))
}

/// Remove what a demo import added and the owner hasn't changed since (to the trash, as far as the
/// current user may delete each), with the theme options it set and its empty menus; settings
/// pointing at what went are cleared. (removed, titles kept because they were changed or are used)
pub fn remove(app: &App, mark: &str) -> (usize, Vec<String>) {
    let ids = marked(app, mark);
    let untouched = |p: &crate::posts::Post| app.post_meta(p.id, "_rp_demo_modified") == fingerprint(app, p);
    let may = |id: i64| app.current_user_can_for("delete_post", id);
    let (mut gone, mut kept) = (0, Vec::new());
    let mut media = Vec::new();
    for id in ids {
        let Some(p) = app.get_post(id) else { continue };
        if p.post_type == "attachment" {
            media.push(p);
        } else if untouched(&p) && may(id) {
            // Menu items have no trash.
            if app.delete_post(id, p.post_type == "nav_menu_item") {
                gone += 1;
            }
        } else if p.post_type != "nav_menu_item" {
            kept.push(p.title.clone());
        }
    }
    // The theme options this demo set and the owner left as they were: in the theme it was
    // imported for, which may no longer be the active one.
    let st = state(app);
    let theme = mark.split('/').next().unwrap_or("").to_string();
    let mut options = crate::theme_options::stored(app, &theme);
    let set_here = |k: &str, v: &Value| st.get(mark).and_then(|e| e["set"][format!("option:{k}")].as_str()) == Some(v.to_string().as_str());
    let before = options.len();
    options.retain(|k, v| !set_here(k, v));
    if options.len() != before && !theme.is_empty() {
        crate::theme_options::replace(app, &theme, options);
    }
    // Media: unchanged and used by nothing that stays.
    for p in media {
        if untouched(&p) && may(p.id) && !media_used(app, &p) {
            if app.delete_post(p.id, true) {
                gone += 1;
            }
        } else {
            kept.push(p.title.clone());
        }
    }
    // Its menus, once empty.
    let menus: Vec<i64> =
        app.db.rows("SELECT term_id FROM {termmeta} WHERE meta_key='_rp_demo' AND meta_value LIKE ?1 ESCAPE '!'", &crate::db::params![like_mark(mark)]).iter().map(|r| r.i64(0)).collect();
    for m in menus {
        if crate::menus::items(app, m).is_empty() {
            let _ = crate::menus::remove(app, m);
        }
    }
    let exists = |opt: &str| app.opt(opt).parse::<i64>().ok().filter(|id| *id > 0).and_then(|id| app.get_post(id)).is_some_and(|p| p.status != "trash");
    if app.opt("show_on_front") == "page" && !exists("page_on_front") {
        app.update_option("show_on_front", "posts");
        app.update_option("page_on_front", "0");
    }
    if !app.opt("page_for_posts").is_empty() && app.opt("page_for_posts") != "0" && !exists("page_for_posts") {
        app.update_option("page_for_posts", "0");
    }
    let menus: Vec<(String, i64)> = crate::menus::assigned(app).into_iter().filter(|(_, id)| app.get_term(*id).is_some()).collect();
    crate::menus::set_locations(app, &menus);
    let mut st = st;
    if kept.is_empty() {
        st.remove(mark);
    }
    app.update_option_json(STATE, &Value::Object(st));
    crate::pagecache::content_changed_by(&format!("theme demo {mark} removed"));
    crate::logs::write(crate::logs::Level::Info, "import", &format!("Theme demo {mark} removed: {gone} items; kept {}", kept.len()));
    (gone, kept)
}

/// The media ids an option value names, and the value with them written as `{"media": path}`
/// (and pages and posts as `{"page": slug}`), by its theme-options.json field (repeaters too).
/// A post or page in demo.json by name; another type says which (`resolve` finds it by both).
fn post_name(p: &crate::posts::Post) -> Value {
    match p.post_type.as_str() {
        "page" => serde_json::json!({"page": p.name}),
        "post" => serde_json::json!({"post": p.name}),
        t => serde_json::json!({"post": p.name, "type": t}),
    }
}

fn option_out(app: &App, field: &Value, v: &Value, files: &std::collections::HashMap<i64, String>, ids: &mut Vec<i64>, exported: &std::collections::HashSet<i64>) -> Option<Value> {
    let id = v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
    match field["type"].as_str().unwrap_or("") {
        "image" | "file" => {
            ids.push(id);
            files.get(&id).map(|f| serde_json::json!({"media": f}))
        }
        "page" | "post" if id > 0 => app.get_post(id).filter(|p| exported.contains(&p.id)).map(|p| post_name(&p)),
        "page" | "post" => Some(v.clone()),
        // A link to a page, file or category here: by name (`target_ref`), as the import finds it
        // there; its address here means nothing there (#53). One that doesn't come along is cleared.
        "link" => {
            let Some(o) = v.as_object() else { return Some(v.clone()) };
            let mut o = o.clone();
            let target = o.get("target").and_then(|t| t.as_str()).unwrap_or("").to_string();
            if let Some((kind, id)) = target.split_once(':') {
                let id: i64 = id.parse().unwrap_or(0);
                let named = match kind {
                    "post" => app.get_post(id).filter(|p| exported.contains(&p.id)).map(|p| post_name(&p)),
                    "media" => {
                        ids.push(id);
                        files.get(&id).map(|f| serde_json::json!({"media": f}))
                    }
                    "term" => app.get_term(id).map(|t| serde_json::json!({"term": format!("{}/{}", t.taxonomy, t.slug)})),
                    _ => None,
                };
                o.insert("url".into(), Value::from(""));
                match named {
                    Some(n) => {
                        o.insert("target".into(), Value::from(""));
                        o.insert("target_ref".into(), n);
                    }
                    None => {
                        o.insert("target".into(), Value::from("custom"));
                    }
                }
            }
            Some(Value::Object(o))
        }
        "repeater" => {
            let subs: Vec<&Value> = field["fields"].as_array().into_iter().flatten().collect();
            Some(Value::Array(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|row| match row.as_object() {
                        Some(o) => Value::Object(
                            o.iter()
                                .filter_map(|(k, x)| match subs.iter().find(|f| f["id"] == *k) {
                                    Some(f) => option_out(app, f, x, files, ids, exported).map(|x| (k.clone(), x)),
                                    None => Some((k.clone(), x.clone())),
                                })
                                .collect(),
                        ),
                        None => row.clone(),
                    })
                    .collect(),
            ))
        }
        _ => Some(v.clone()),
    }
}

/// Types that aren't public but are part of a public one, and come along with its items in a
/// demo: (part, the type it belongs to).
const PART_OF: &[(&str, &str)] = &[("product_variation", "product")];

/// Save this site's published content as a demo in a theme folder (`demos/<slug>/`): the items
/// of `types` (and the menus in theme locations, and the media they use) as content.xml, their
/// media files, and demo.json with the front page, posts page, menu locations, `theme`'s option
/// values, widgets and settings. Written aside and swapped in whole, so a failure leaves the
/// old demo as it was. The screenshot is taken separately (take_listing_screenshot with `demo`).
#[allow(clippy::too_many_arguments)]
pub fn save(app: &App, theme_dir: &Path, theme: &str, slug: &str, title: &str, description: &str, types: &[String], requires: &[String]) -> Result<String, String> {
    if !plain(slug, 60) {
        return Err("The demo name may only have letters, digits, - and _.".into());
    }
    if title.trim().is_empty() {
        return Err("Give the demo a title.".into());
    }
    let asked: Vec<String> = types.iter().filter(|t| *t != "attachment" && *t != "nav_menu_item" && app.post_type(t).is_some()).cloned().collect();
    // Public types; of the rest only a known part of one (a shop's product variations), with the
    // items it belongs to. Anything else that isn't public stays out, whatever its parent: a form
    // plugin's entries hang under the page with the form and hold what visitors sent.
    let types: Vec<String> = if types.is_empty() { vec!["page".into(), "post".into()] } else { asked.iter().filter(|t| app.post_type(t).is_some_and(|pt| pt.public)).cloned().collect() };
    let (children, refused): (Vec<String>, Vec<String>) = asked.iter().filter(|t| !types.contains(t)).cloned().partition(|t| PART_OF.iter().any(|(c, p)| c == t && types.iter().any(|x| x == p)));
    if !refused.is_empty() {
        return Err(format!(
            "{} isn't public, so it can hold private records (form entries, orders) and never goes into a demo. Only {} come along, with the items they belong to.",
            refused.join(", "),
            PART_OF.iter().map(|(c, p)| format!("{c} (with {p})")).collect::<Vec<_>>().join(", ")
        ));
    }
    if types.is_empty() {
        return Err("None of those is a public content type.".into());
    }
    let (mut posts, _) = app.query_posts(&crate::posts::PostQuery {
        post_type: types.clone(),
        status: vec!["publish".into()],
        per_page: MAX_ITEMS as i64 + 1,
        orderby: "ID".into(),
        order: "ASC".into(),
        ..Default::default()
    });
    if posts.len() > MAX_ITEMS {
        return Err(format!("More than {MAX_ITEMS} items of {}; a demo holds at most {MAX_ITEMS}. Pass fewer types.", types.join(", ")));
    }
    posts.retain(|p| p.password.is_empty());
    if !children.is_empty() {
        // Asked for by parent, so a site with many more of them elsewhere can't push these out;
        // each part only under the type it belongs to.
        let parents: Vec<(i64, Vec<String>)> = posts
            .iter()
            .map(|p| (p.id, children.iter().filter(|c| PART_OF.iter().any(|(pc, pp)| pc == *c && *pp == p.post_type)).cloned().collect::<Vec<_>>()))
            .filter(|(_, kinds)| !kinds.is_empty())
            .collect();
        for (parent, kinds) in parents {
            let (kids, _) = app.query_posts(&crate::posts::PostQuery {
                post_type: kinds,
                status: vec!["publish".into()],
                parent: Some(parent),
                per_page: MAX_ITEMS as i64 + 1,
                orderby: "ID".into(),
                order: "ASC".into(),
                ..Default::default()
            });
            posts.extend(kids.into_iter().filter(|k| k.password.is_empty()));
            if posts.len() > MAX_ITEMS {
                break;
            }
        }
        if posts.len() > MAX_ITEMS {
            return Err(format!("More than {MAX_ITEMS} items with {}; a demo holds at most {MAX_ITEMS}. Pass fewer types.", children.join(", ")));
        }
    }
    let exported: std::collections::HashSet<i64> = posts.iter().map(|p| p.id).collect();
    // Categories that come along (menu links to them can be kept).
    let cats: std::collections::HashSet<i64> = posts.iter().flat_map(|p| app.object_terms(p.id, "category")).map(|t| t.term_id).collect();
    // Menu items of the menus in theme locations; links to what doesn't come along are left out.
    let locations = crate::menus::assigned(app);
    let mut dropped = 0;
    for (_, menu) in &locations {
        let ids: Vec<i64> = app
            .db
            .rows(
                "SELECT tr.object_id FROM {term_relationships} tr JOIN {term_taxonomy} tt ON tt.term_taxonomy_id=tr.term_taxonomy_id WHERE tt.term_id=?1 AND tt.taxonomy='nav_menu'",
                &crate::db::params![*menu],
            )
            .iter()
            .map(|r| r.i64(0))
            .collect();
        for p in ids.into_iter().filter_map(|id| app.get_post(id)).filter(|p| p.post_type == "nav_menu_item") {
            let target: i64 = app.post_meta(p.id, "_menu_item_object_id").parse().unwrap_or(0);
            let keep = match app.post_meta(p.id, "_menu_item_type").as_str() {
                "post_type" => exported.contains(&target),
                "taxonomy" => cats.contains(&target),
                _ => true,
            };
            if !keep {
                dropped += 1;
            } else if !posts.iter().any(|x| x.id == p.id) {
                posts.push(p);
            }
        }
    }
    // The media they use: featured images, images in content, image and file theme options.
    let schema = crate::theme_options::schema(theme_dir).unwrap_or_default();
    let field =
        |id: &str| -> Value { schema["sections"].as_array().into_iter().flatten().flat_map(|s| s["fields"].as_array().into_iter().flatten()).find(|f| f["id"] == id).cloned().unwrap_or(Value::Null) };
    // Never a value that looks private (an API key or an address in a text option).
    let stored: Map<String, Value> = crate::theme_options::stored(app, theme).into_iter().filter(|(k, _)| !RESERVED_MODS.contains(&k.as_str()) && !private_name(k)).collect();
    let mut media: Vec<i64> = Vec::new();
    let re = regex::Regex::new(r"wp-image-(\d+)").unwrap();
    for p in &posts {
        media.extend(app.post_meta(p.id, "_thumbnail_id").parse::<i64>().ok());
        media.extend(re.captures_iter(&p.content).filter_map(|c| c[1].parse::<i64>().ok()));
    }
    let no_files = Default::default();
    for (k, v) in &stored {
        option_out(app, &field(k), v, &no_files, &mut media, &exported);
    }
    media.sort();
    media.dedup();
    let root = theme_dir.join("demos");
    let tmp = root.join(format!(".{slug}.new"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("media")).map_err(|e| e.to_string())?;
    let mut write = || -> Result<String, String> {
        let mut notes = Vec::new();
        let mut files: std::collections::HashMap<i64, String> = Default::default();
        let mut bytes = 0u64;
        for id in media.iter().copied().filter(|id| *id > 0) {
            let Some(p) = app.get_post(id).filter(|p| p.post_type == "attachment") else { continue };
            // Kept under its uploads path (2026/02/logo.png): files of the same name stay apart.
            let rel = app.post_meta(id, "_wp_attached_file");
            let name = rel.rsplit('/').next().unwrap_or("").to_string();
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            let from = app.cfg.uploads_dir().join(&rel);
            if !crate::media::safe_rel(&rel) || rel.split('/').count() > 4 || !regular(&from) || !crate::media::ALLOWED.contains(&ext.as_str()) || ext == "svg" {
                notes.push(format!("“{}” left out: no local file of a plain media type.", p.title));
                continue;
            }
            let size = std::fs::metadata(&from).map(|m| m.len()).unwrap_or(0);
            if files.len() >= MAX_MEDIA_FILES || bytes + size > MAX_MEDIA_BYTES {
                notes.push(format!("“{name}” left out: the demo would pass {MAX_MEDIA_FILES} files or {} MB.", MAX_MEDIA_BYTES / 1024 / 1024));
                continue;
            }
            let to = tmp.join("media").join(&rel);
            if let Some(d) = to.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            std::fs::copy(&from, &to).map_err(|e| e.to_string())?;
            bytes += size;
            files.insert(id, rel);
            posts.push(p);
        }
        if posts.len() > MAX_ITEMS {
            return Err(format!("{} items with media and menus; a demo holds at most {MAX_ITEMS}. Pass fewer types.", posts.len()));
        }
        // Attachments first, as the importer wants them.
        posts.sort_by_key(|p| (p.post_type != "attachment", p.post_type == "nav_menu_item"));
        std::fs::write(tmp.join("content.xml"), crate::wxr::export_demo(app, &posts)).map_err(|e| e.to_string())?;
        let slug_of = |id: i64| app.get_post(id).map(|p| p.name).unwrap_or_default();
        let mut options = Map::new();
        for (k, v) in &stored {
            if let Some(v) = option_out(app, &field(k), v, &files, &mut Vec::new(), &exported) {
                options.insert(k.clone(), v);
            }
        }
        let front: i64 = if app.opt("show_on_front") == "page" { app.opt("page_on_front").parse().unwrap_or(0) } else { 0 };
        let front = if exported.contains(&front) { front } else { 0 };
        let posts_page: i64 = app.opt("page_for_posts").parse().unwrap_or(0);
        let posts_page = if exported.contains(&posts_page) { posts_page } else { 0 };
        let menus: Map<String, Value> = locations.iter().filter_map(|(l, id)| app.get_term(*id).map(|t| (l.clone(), Value::from(t.name)))).collect();
        let json = serde_json::json!({
            "title": title.trim(),
            "description": description.trim(),
            "requires": requires,
            "front_page": if front > 0 { slug_of(front) } else { String::new() },
            "posts_page": if posts_page > 0 { slug_of(posts_page) } else { String::new() },
            "menus": menus,
            "options": options,
            "widgets": crate::widgets::sidebars(app).into_iter().filter(|(id, _)| crate::widgets::is_configured(app, id)).map(|(id, _)| (id.clone(), Value::from(crate::widgets::widgets(app, &id).into_iter().map(|(_, c)| c).collect::<Vec<_>>()))).collect::<Map<String, Value>>(),
            "settings": SETTINGS.iter().map(|(k, _)| (k.to_string(), Value::from(app.opt(k)))).filter(|(_, v)| v.as_str().is_some_and(|s| !s.is_empty())).collect::<Map<String, Value>>(),
        });
        let text = serde_json::to_string_pretty(&json).unwrap_or_default();
        if text.len() as u64 > MAX_JSON {
            return Err("demo.json would pass 256 KB (theme options or widgets too large).".into());
        }
        std::fs::write(tmp.join("demo.json"), text).map_err(|e| e.to_string())?;
        if dropped > 0 {
            notes.push(format!("{dropped} menu links to content not in the demo."));
        }
        let count = |t: &str| posts.iter().filter(|p| p.post_type == t).count();
        let kinds: Vec<String> = types.iter().chain(children.iter()).map(|t| format!("{} {t}", count(t))).collect();
        Ok(format!(
            "Saved demos/{slug}/: {}, {} menu items, {} media files ({} KB), {} theme options{}.{}",
            kinds.join(", "),
            count("nav_menu_item"),
            files.len(),
            bytes / 1024,
            json["options"].as_object().map(|o| o.len()).unwrap_or(0),
            if front > 0 { ", the front page" } else { "" },
            if notes.is_empty() { String::new() } else { format!(" Left out: {}", notes.join(" ")) }
        ))
    };
    match write() {
        Ok(msg) => {
            // The old demo's screenshot stays with the new content.
            let dir = root.join(slug);
            for f in SHOTS {
                if regular(&dir.join(f)) {
                    let _ = std::fs::rename(dir.join(f), tmp.join(f));
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())?;
            Ok(msg)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small demo, as save_demo writes it.
    pub fn write_demo(dir: &Path, slug: &str) {
        let d = dir.join("demos").join(slug);
        std::fs::create_dir_all(d.join("media")).unwrap();
        std::fs::write(
            d.join("demo.json"),
            r#"{"title": "Café", "description": "A small café.", "front_page": "home", "posts_page": "news", "menus": {"primary": "Main"}, "options": {"tagline": "Fresh daily", "hero": {"media": "hero.jpg"}, "about": {"page": "home"}}, "widgets": {"sidebar-1": ["<!-- wp:search /-->"]}, "settings": {"blogname": "Café Aroma", "posts_per_page": "6", "admin_email": "x@evil.test"}}"#,
        )
        .unwrap();
        std::fs::write(d.join("screenshot.webp"), b"RIFF").unwrap();
        let mut img = Vec::new();
        image::RgbImage::new(4, 3).write_to(&mut std::io::Cursor::new(&mut img), image::ImageFormat::Jpeg).unwrap();
        std::fs::write(d.join("media/hero.jpg"), img).unwrap();
        std::fs::write(
            d.join("content.xml"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:excerpt="http://wordpress.org/export/1.2/excerpt/" xmlns:wp="http://wordpress.org/export/1.2/" xmlns:dc="http://purl.org/dc/elements/1.1/"><channel><wp:wxr_version>1.2</wp:wxr_version><wp:base_site_url>https://demo.example</wp:base_site_url>
<item><title>hero</title><wp:post_id>10</wp:post_id><wp:post_date>2026-01-01 10:00:00</wp:post_date><wp:post_name>hero</wp:post_name><wp:status>inherit</wp:status><wp:post_type>attachment</wp:post_type><wp:attachment_url>https://demo.example/rp-content/uploads/2026/01/hero.jpg</wp:attachment_url></item>
<item><title>gone</title><wp:post_id>11</wp:post_id><wp:post_date>2026-01-01 10:00:00</wp:post_date><wp:post_name>gone</wp:post_name><wp:status>inherit</wp:status><wp:post_type>attachment</wp:post_type><wp:attachment_url>https://demo.example/rp-content/uploads/2026/01/gone.png</wp:attachment_url></item>
<item><title>Home</title><content:encoded><![CDATA[<!-- wp:image {"id":10} --><figure class="wp-block-image"><img src="https://demo.example/rp-content/uploads/2026/01/hero-1024x768.jpg" class="wp-image-10"/></figure><!-- /wp:image -->]]></content:encoded><wp:post_id>20</wp:post_id><wp:post_date>2026-01-01 10:00:00</wp:post_date><wp:post_name>home</wp:post_name><wp:status>publish</wp:status><wp:post_type>page</wp:post_type><wp:postmeta><wp:meta_key>_thumbnail_id</wp:meta_key><wp:meta_value>10</wp:meta_value></wp:postmeta></item>
<item><title>News</title><wp:post_id>21</wp:post_id><wp:post_date>2026-01-01 10:00:00</wp:post_date><wp:post_name>news</wp:post_name><wp:status>publish</wp:status><wp:post_type>page</wp:post_type></item>
<item><title>Opening day</title><content:encoded><![CDATA[<p>We open soon.</p>]]></content:encoded><wp:post_id>22</wp:post_id><wp:post_date>2026-01-02 10:00:00</wp:post_date><wp:post_name>opening-day</wp:post_name><wp:status>publish</wp:status><wp:post_type>post</wp:post_type></item>
<item><title>Home</title><wp:post_id>30</wp:post_id><wp:post_date>2026-01-01 10:00:00</wp:post_date><wp:post_name>30</wp:post_name><wp:status>publish</wp:status><wp:post_type>nav_menu_item</wp:post_type><category domain="nav_menu" nicename="main"><![CDATA[Main]]></category><wp:postmeta><wp:meta_key>_menu_item_type</wp:meta_key><wp:meta_value>post_type</wp:meta_value></wp:postmeta><wp:postmeta><wp:meta_key>_menu_item_object</wp:meta_key><wp:meta_value>page</wp:meta_value></wp:postmeta><wp:postmeta><wp:meta_key>_menu_item_object_id</wp:meta_key><wp:meta_value>20</wp:meta_value></wp:postmeta><wp:postmeta><wp:meta_key>_menu_item_menu_item_parent</wp:meta_key><wp:meta_value>0</wp:meta_value></wp:postmeta></item>
</channel></rss>"#,
        )
        .unwrap();
    }

    #[test]
    fn plan_then_import_once() {
        let app = crate::testsite::site("theme-demos");
        crate::app::set_current_user(1);
        let theme = crate::themes::active(&app).unwrap();
        write_demo(&theme.dir, "cafe");
        let demos = for_active(&app);
        assert_eq!(demos.len(), 1);
        let d = &demos[0];
        assert!(d.screenshot.ends_with(&format!("/themes/{}/demos/cafe/screenshot.webp", theme.slug)), "{}", d.screenshot);
        let p = plan(&app, d).unwrap();
        let counts: std::collections::HashMap<_, _> = p.counts.iter().cloned().collect();
        assert_eq!((counts["pages"], counts["posts"], counts["media"], counts["menus"]), (2, 1, 2, 1), "{:?}", p.counts);
        assert_eq!(p.missing_media, vec!["2026/01/gone.png"]);
        assert!(p.changes.iter().any(|c| c.what == "Front page" && c.demo == "Home" && c.unset));
        // The owner already chose a tagline: kept unless asked to replace.
        crate::theme_options::save(&app, &theme.slug, [("tagline".to_string(), Value::from("Mine"))].into_iter().collect());
        let done = import(&app, d, false, false).unwrap();
        assert!(done.notes.iter().any(|n| n.contains("gone.png")), "{:?}", done.notes);
        let front: i64 = app.opt("page_on_front").parse().unwrap();
        let home = app.get_post(front).unwrap();
        assert_eq!((app.opt("show_on_front").as_str(), home.title.as_str()), ("page", "Home"));
        assert_eq!(app.post_meta(front, "_rp_demo"), format!("{}/cafe#20", theme.slug), "marked with its demo and its number in the export");
        let hero = app.post_meta(front, "_thumbnail_id").parse::<i64>().unwrap();
        assert!(home.content.contains(&format!("wp-image-{hero}")) && home.content.contains(&format!("{{\"id\":{hero}}}")) && !home.content.contains("demo.example"), "{}", home.content);
        let stored = crate::theme_options::stored(&app, &theme.slug);
        assert_eq!((stored["tagline"].clone(), stored["hero"].clone(), stored["about"].clone()), (Value::from("Mine"), Value::from(hero), Value::from(front)));
        let menu = crate::menus::assigned(&app).into_iter().find(|(l, _)| l == "primary").map(|(_, id)| id).unwrap();
        assert_eq!(app.get_term(menu).unwrap().name, "Main");
        assert_eq!(crate::widgets::widgets(&app, "sidebar-1").into_iter().map(|(_, c)| c).collect::<Vec<_>>(), vec!["<!-- wp:search /-->"]);
        assert_ne!(app.opt("blogname"), "Café Aroma", "the site title only with replace");
        let admin_email = app.opt("admin_email");
        // Again: nothing twice; with replace, the owner's tagline goes.
        let pages = app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='page'", &[]);
        import(&app, d, true, false).unwrap();
        assert_eq!(app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='page'", &[]), pages);
        assert_eq!(crate::theme_options::stored(&app, &theme.slug)["tagline"], Value::from("Fresh daily"));
        assert_eq!((app.opt("blogname").as_str(), app.opt("posts_per_page").as_str()), ("Café Aroma", "6"));
        assert_eq!(app.opt("admin_email"), admin_email, "only the settings a demo may set");
        assert_eq!(plan(&app, d).unwrap().already, 4, "hero, Home, News and the post (gone.png never came)");
        // Not offered while a workspace theme is previewed.
        let kid = crate::ai::workspace::project_dir(&app, "kid").unwrap();
        std::fs::create_dir_all(kid.join("templates")).unwrap();
        std::fs::write(kid.join("style.css"), "/*\nTheme Name: Kid\n*/\n").unwrap();
        std::fs::write(kid.join("templates/index.html"), "x").unwrap();
        write_demo(&kid, "cafe");
        assert!(crate::themes::with_preview("kid", || for_active(&app)).is_empty());
        crate::app::set_current_user(0);
    }

    /// save_demo, then import on a fresh site: the site comes back the same; nothing private goes
    /// along (authors, comments, passwords, private fields, unpublished content).
    #[test]
    fn save_then_import_elsewhere() {
        let a = crate::testsite::site("demo-save");
        crate::app::set_current_user(1);
        let mut img = Vec::new();
        image::RgbImage::new(8, 6).write_to(&mut std::io::Cursor::new(&mut img), image::ImageFormat::Png).unwrap();
        let pic = crate::media::upload(&a, "beans.png", &img, Some("Beans"), 0).unwrap();
        let page = |title: &str, content: &str, status: &str, password: &str| {
            a.save_post(crate::posts::PostInput {
                post_type: Some("page".into()),
                title: Some(title.into()),
                content: Some(content.into()),
                status: Some(status.into()),
                password: Some(password.into()),
                ..Default::default()
            })
            .unwrap()
        };
        let pic_url = crate::media::attachment_url(&a, &a.get_post(pic).unwrap());
        let home =
            page("Welcome", &format!("<!-- wp:image {{\"id\":{pic}}} --><figure class=\"wp-block-image\"><img src=\"{pic_url}\" class=\"wp-image-{pic}\"/></figure><!-- /wp:image -->"), "publish", "");
        a.set_post_meta(home, "_thumbnail_id", &pic.to_string());
        a.set_post_meta(home, "price", "4.50");
        a.set_post_meta(home, "stripe_secret", "sk_live_x");
        a.set_post_meta(home, "webhook_url", "https://hooks.example/x");
        a.set_post_meta(home, "ip_address", "203.0.113.9");
        let draft = page("Draft plans", "", "draft", "");
        page("Members", "", "publish", "hunter2");
        a.update_option("show_on_front", "page");
        a.update_option("page_on_front", &home.to_string());
        let menu = crate::menus::create(&a, "Main").unwrap();
        crate::menus::save(&a, menu, "Main", &[crate::menus::MenuItem { kind: "post_type".into(), object: "page".into(), object_id: home, title: "Home".into(), ..Default::default() }]).unwrap();
        crate::menus::set_locations(&a, &[("primary".into(), menu)]);
        let theme = crate::themes::active(&a).unwrap();
        let dir = std::env::temp_dir().join(format!("rp-demo-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("theme-options.json"), r#"{"sections":[{"id":"s","title":"S","fields":[{"id":"hero","type":"image","label":"Hero"},{"id":"line","type":"text","label":"Line"},{"id":"cta","type":"link","label":"CTA"},{"id":"away","type":"link","label":"Away"}]}]}"#)
            .unwrap();
        let link = |id: i64| serde_json::json!({"text": "Go", "url": format!("https://a.test/?p={id}"), "target": format!("post:{id}")});
        crate::theme_options::save(
            &a,
            &theme.slug,
            [("hero".to_string(), Value::from(pic)), ("line".to_string(), Value::from("Hi")), ("cta".to_string(), link(home)), ("away".to_string(), link(draft))].into_iter().collect(),
        );
        let said = save(&a, &dir, &theme.slug, "cafe", "Café", "A café.", &[], &[]).unwrap();
        assert!(said.contains("1 page") && said.contains("1 media"), "{said}");
        let xml = std::fs::read_to_string(dir.join("demos/cafe/content.xml")).unwrap();
        assert!(
            !xml.contains("Draft plans")
                && !xml.contains("Members")
                && !xml.contains("hunter2")
                && !xml.contains("sk_live_x")
                && !xml.contains("hooks.example")
                && !xml.contains("203.0.113.9")
                && !xml.contains("admin@")
                && !xml.contains("<wp:author>"),
            "{xml}"
        );
        let rel = a.post_meta(pic, "_wp_attached_file");
        assert!(xml.contains("4.50") && rel.ends_with("beans.png") && dir.join("demos/cafe/media").join(&rel).is_file(), "{rel}");
        let (demos, bad) = list(&dir, "https://b.test/t");
        assert!(bad.is_empty(), "{bad:?}");
        // What save_demo writes passes check_project (#52): media under media/<year>/<month>/.
        std::fs::write(dir.join("style.css"), "/*\nTheme Name: T\nTemplate: twentyrust\n*/\n").unwrap();
        let t = crate::ai::check::check_dir(&dir, "theme").text();
        assert!(!t.contains("not in media/") && !t.contains("leaves this demo out"), "{t}");
        let j: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("demos/cafe/demo.json")).unwrap()).unwrap();
        assert_eq!((j["front_page"].clone(), j["menus"]["primary"].clone(), j["options"]["hero"].clone()), (Value::from("welcome"), Value::from("Main"), serde_json::json!({"media": rel})));
        crate::app::set_current_user(0);
        // A fresh site.
        let b = crate::testsite::site("demo-load");
        crate::app::set_current_user(1);
        let bt = crate::themes::active(&b).unwrap();
        import(&b, &demos[0], false, false).unwrap();
        let front: i64 = b.opt("page_on_front").parse().unwrap();
        let p = b.get_post(front).unwrap();
        let hero = b.post_meta(front, "_thumbnail_id").parse::<i64>().unwrap();
        assert_eq!((p.title.as_str(), b.post_meta(front, "price").as_str()), ("Welcome", "4.50"));
        assert!(p.content.contains(&format!("wp-image-{hero}")), "{}", p.content);
        let opts = crate::theme_options::stored(&b, &bt.slug);
        assert_eq!(opts["hero"], Value::from(hero));
        // Links to pages by what they are there, not this site's ids (#53); one to a page that
        // didn't come along is cleared, never left pointing at another site's id.
        assert_eq!((opts["cta"]["target"].as_str(), opts["cta"]["text"].as_str()), (Some(format!("post:{front}").as_str()), Some("Go")), "{opts:?}");
        assert_eq!((opts["away"]["target"].as_str(), opts["away"]["url"].as_str()), (Some("custom"), Some("")), "{opts:?}");
        // The theme updates its demo (#54): imported again, what the owner left alone takes the new
        // version in place; a changed image comes in new and the old one goes once unused.
        let xml_path = dir.join("demos/cafe/content.xml");
        let edit_xml = |from: &str, to: &str| std::fs::write(&xml_path, std::fs::read_to_string(&xml_path).unwrap().replace(from, to)).unwrap();
        let png = |w: u32| {
            let mut out = Vec::new();
            image::RgbImage::new(w, 6).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
            out
        };
        let again = || import(&b, &list(&dir, "https://b.test/t").0[0], false, false).unwrap();
        // Nothing changed in the demo: nothing is touched (no revision, no new copies).
        let same = again();
        assert!(!same.summary.contains("updated") && b.post_meta(front, "_thumbnail_id") == hero.to_string(), "{}", same.summary);
        edit_xml("4.50", "5.00");
        std::fs::write(dir.join("demos/cafe/media").join(&rel), png(9)).unwrap();
        let done = again();
        let front2: i64 = b.opt("page_on_front").parse().unwrap();
        let hero2 = b.post_meta(front, "_thumbnail_id").parse::<i64>().unwrap();
        assert_eq!((front2, b.post_meta(front, "price").as_str()), (front, "5.00"), "{}", done.summary);
        assert!(hero2 != hero && b.get_post(hero).is_none(), "new image, old one gone: {}", done.summary);
        let content = b.get_post(front).unwrap().content;
        assert!(content.contains(&format!("wp-image-{hero2}")), "{content}");
        assert_eq!(crate::theme_options::stored(&b, &bt.slug)["hero"], Value::from(hero2));
        // Text only: the unchanged image keeps this site's address in the refreshed page.
        edit_xml("5.00", "5.50");
        again();
        let content = b.get_post(front).unwrap().content;
        let here = crate::media::attachment_url(&b, &b.get_post(hero2).unwrap());
        assert!(b.post_meta(front, "price") == "5.50" && content.contains(&here) && !content.contains("a.test") && !content.contains(&pic_url), "{content}");
        // An image the owner uses elsewhere (a field, a link option) is kept when the demo's changes.
        let mine = b.save_post(crate::posts::PostInput { title: Some("Mine".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        b.set_post_meta(mine, "hero_image", &hero2.to_string());
        std::fs::write(dir.join("demos/cafe/media").join(&rel), png(10)).unwrap();
        let kept = again();
        assert!(b.get_post(hero2).is_some() && kept.notes.iter().any(|n| n.contains("are now yours")), "{:?}", kept.notes);
        // The site logo (Settings › General) too.
        let hero3 = b.post_meta(front, "_thumbnail_id").parse::<i64>().unwrap();
        b.update_option("site_logo", &hero3.to_string());
        std::fs::write(dir.join("demos/cafe/media").join(&rel), png(11)).unwrap();
        again();
        assert!(hero3 != hero2 && b.get_post(hero3).is_some(), "the logo's image stays");
        // What the owner changed stays theirs: text, and who may see it (a password, its author).
        b.save_post(crate::posts::PostInput { id: front, password: Some("s3cret".into()), ..Default::default() }).unwrap();
        edit_xml("5.50", "6.00");
        again();
        let p = b.get_post(front).unwrap();
        assert_eq!((p.password.as_str(), b.post_meta(front, "price").as_str()), ("s3cret", "5.50"), "a protected page stays protected");
        b.save_post(crate::posts::PostInput { id: front, title: Some("Our welcome".into()), ..Default::default() }).unwrap();
        edit_xml("6.00", "7.00");
        again();
        assert_eq!((b.get_post(front).unwrap().title.as_str(), b.post_meta(front, "price").as_str()), ("Our welcome", "5.50"));
        crate::app::set_current_user(0);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Again after the owner changed things, and then another demo: nothing twice, the owner's
    /// changes kept, what a demo set replaced by the next one, the first one's untouched content
    /// removed when asked.
    #[test]
    fn again_and_switching() {
        let app = crate::testsite::site("theme-demos-switch");
        crate::app::set_current_user(1);
        let theme = crate::themes::active(&app).unwrap();
        // A page of the owner's already has the slug the demo's front page wants.
        let mine = app
            .save_post(crate::posts::PostInput { post_type: Some("page".into()), title: Some("My home".into()), name: Some("home".into()), status: Some("publish".into()), ..Default::default() })
            .unwrap();
        write_demo(&theme.dir, "cafe");
        // A menu link to something the demo doesn't bring, and a menu-locations mod in its options.
        let xml = theme.dir.join("demos/cafe/content.xml");
        let stray = r#"<item><title>Lost</title><wp:post_id>31</wp:post_id><wp:post_date>2026-01-01 10:00:00</wp:post_date><wp:post_name>31</wp:post_name><wp:status>publish</wp:status><wp:post_type>nav_menu_item</wp:post_type><category domain="nav_menu" nicename="main"><![CDATA[Main]]></category><wp:postmeta><wp:meta_key>_menu_item_type</wp:meta_key><wp:meta_value>post_type</wp:meta_value></wp:postmeta><wp:postmeta><wp:meta_key>_menu_item_object</wp:meta_key><wp:meta_value>page</wp:meta_value></wp:postmeta><wp:postmeta><wp:meta_key>_menu_item_object_id</wp:meta_key><wp:meta_value>999</wp:meta_value></wp:postmeta></item>
</channel>"#;
        std::fs::write(&xml, std::fs::read_to_string(&xml).unwrap().replace("</channel>", stray)).unwrap();
        let json = theme.dir.join("demos/cafe/demo.json");
        std::fs::write(&json, std::fs::read_to_string(&json).unwrap().replace("\"tagline\": \"Fresh daily\"", "\"tagline\": \"Fresh daily\", \"nav_menu_locations\": {\"primary\": 4242}")).unwrap();
        let d = find(&app, "cafe").unwrap();
        import(&app, &d, false, false).unwrap();
        let front: i64 = app.opt("page_on_front").parse().unwrap();
        assert!(front != mine && app.get_post(front).unwrap().title == "Home", "the demo's home, though “home” was taken");
        let menu = crate::menus::assigned(&app).into_iter().find(|(l, _)| l == "primary").map(|(_, id)| id).unwrap();
        assert_ne!(menu, 4242, "options never set menu locations");
        assert_eq!(crate::menus::items(&app, menu).len(), 1, "the link to what didn't come is left out");
        // The owner renames the imported home page; again: no second copy, the rename stays.
        app.save_post(crate::posts::PostInput { id: front, title: Some("Our café".into()), ..Default::default() }).unwrap();
        let pages = || app.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_type='page'", &[]);
        let before = pages();
        import(&app, &d, false, false).unwrap();
        assert_eq!(pages(), before);
        assert_eq!((app.opt("page_on_front").parse::<i64>().unwrap(), app.get_post(front).unwrap().title.as_str()), (front, "Our café"));
        // The owner chooses a tagline; then another demo.
        crate::theme_options::save(&app, &theme.slug, [("tagline".to_string(), Value::from("Mine"))].into_iter().collect());
        write_demo(&theme.dir, "bakery");
        let bj = theme.dir.join("demos/bakery/demo.json");
        std::fs::write(&bj, std::fs::read_to_string(&bj).unwrap().replace("\"title\": \"Café\"", "\"title\": \"Bakery\"").replace("\"Main\"", "\"Main\"")).unwrap();
        let b = find(&app, "bakery").unwrap();
        let p = plan(&app, &b).unwrap();
        assert_eq!(p.previous.iter().map(|(_, t, _)| t.as_str()).collect::<Vec<_>>(), vec!["Café"]);
        assert!(p.changes.iter().any(|c| c.what == "Front page" && c.unset), "a demo's front page isn't the owner's choice: {:?}", p.changes);
        let done = import(&app, &b, false, true).unwrap();
        assert!(done.notes.iter().any(|n| n.contains("Our café")), "the page the owner changed stays: {:?}", done.notes);
        let new_front: i64 = app.opt("page_on_front").parse().unwrap();
        assert!(new_front != front && app.post_meta(new_front, "_rp_demo").starts_with(&format!("{}/bakery#", theme.slug)), "the second demo's front page");
        assert!(app.get_post(front).is_some() && app.get_post(mine).is_some());
        let left = marked(&app, &mark(&theme.slug, "cafe"));
        assert!(left.len() == 2 && left.contains(&front), "of the first demo only the changed page and the image it shows are left: {left:?}");
        assert_eq!(crate::theme_options::stored(&app, &theme.slug)["tagline"], Value::from("Mine"), "the owner's tagline stays");
        // Remove the second one: its front page goes, so the front page falls back to posts.
        let (gone, kept) = remove(&app, &mark(&theme.slug, "bakery"));
        assert!(gone >= 4 && kept.is_empty(), "{gone} {kept:?}");
        assert_eq!(app.opt("show_on_front"), "posts");
        crate::app::set_current_user(0);
    }

    /// Removal keeps what the owner touched or still uses, works for another theme's import, and a
    /// re-import never reuses a trashed item; a demo's menu never takes the owner's menu's place.
    #[test]
    fn removal_keeps_what_is_used() {
        let app = crate::testsite::site("theme-demos-remove");
        crate::app::set_current_user(1);
        let theme = crate::themes::active(&app).unwrap();
        // The owner's own menu called "Main".
        let owners = crate::menus::create(&app, "Main").unwrap();
        write_demo(&theme.dir, "cafe");
        let d = find(&app, "cafe").unwrap();
        import(&app, &d, false, false).unwrap();
        let m = mark(&theme.slug, "cafe");
        let demo_menu = crate::menus::assigned(&app).into_iter().find(|(l, _)| l == "primary").map(|(_, id)| id).unwrap();
        assert!(demo_menu != owners && app.get_term(demo_menu).unwrap().name == "Main (cafe)" && crate::menus::items(&app, owners).is_empty(), "the demo's own menu");
        let front: i64 = app.opt("page_on_front").parse().unwrap();
        let hero = app.post_meta(front, "_thumbnail_id").parse::<i64>().unwrap();
        // A visitor comments on the demo post; the owner makes the demo image the site icon.
        let post = app.db.query_i64("SELECT ID FROM {posts} WHERE post_title='Opening day'", &[]);
        app.db.execute("INSERT INTO {comments} (comment_post_ID, comment_author, comment_content, comment_approved, comment_date, comment_date_gmt) VALUES (?1, 'Ann', 'Nice', '1', '2026-01-03 10:00:00', '2026-01-03 10:00:00')", &crate::db::params![post]).unwrap();
        app.update_option("site_icon", &hero.to_string());
        // The theme changes before the demo is removed.
        app.update_option("stylesheet", "twentyrust-dark");
        app.update_option("template", "twentyrust-dark");
        let (_, kept) = remove(&app, &m);
        assert!(app.get_post(post).is_some_and(|p| p.status != "trash") && kept.contains(&"Opening day".to_string()), "commented: kept {kept:?}");
        assert!(app.get_post(hero).is_some(), "the site icon stays");
        assert!(app.get_post(front).is_some_and(|p| p.status == "trash"), "untouched: to the trash");
        let stored = crate::theme_options::stored(&app, &theme.slug);
        assert!(!stored.contains_key("tagline") && !stored.contains_key("about"), "the demo's options in its own theme go: {stored:?}");
        assert!(app.get_term(owners).is_some(), "the owner's menu stays");
        // Back to the theme; again: the trashed front page isn't reused.
        app.update_option("stylesheet", &theme.slug);
        app.update_option("template", &theme.slug);
        import(&app, &d, false, false).unwrap();
        let again: i64 = app.opt("page_on_front").parse().unwrap();
        assert!(again != front && app.get_post(again).is_some_and(|p| p.status == "publish"), "{again} {front}");
        crate::app::set_current_user(0);
    }

    /// A type that isn't public (a shop's product variations) comes along with the items it belongs
    /// to; one on its own (a form plugin's stored forms) never does (#51).
    #[test]
    fn child_types_come_with_their_parents() {
        let app = crate::testsite::site("demo-variations");
        crate::app::set_current_user(1);
        for (name, public) in [("product", true), ("product_variation", false), ("zz_form", false)] {
            let ty: crate::app::PostType = serde_json::from_value(serde_json::json!({"name": name, "label": name, "public": public})).unwrap();
            app.registry.write().register_post_type(ty);
        }
        let add = |ty: &str, title: &str, parent: i64| {
            app.save_post(crate::posts::PostInput { post_type: Some(ty.into()), title: Some(title.into()), status: Some("publish".into()), parent: Some(parent), ..Default::default() }).unwrap()
        };
        // Many variations of a product that doesn't come along, older than the mug's: they
        // mustn't push the mug's out.
        let filler = add("product", "Filler", 0);
        app.save_post(crate::posts::PostInput { id: filler, status: Some("draft".into()), ..Default::default() }).unwrap();
        for i in 0..502 {
            add("product_variation", &format!("Filler {i}"), filler);
        }
        let mug = add("product", "Mug", 0);
        add("product_variation", "Mug – blue", mug);
        add("product_variation", "Orphan variation", 999_999);
        add("zz_form", "Contact form", 0);
        // A form's entries hang under the page with the form: what visitors sent never ships.
        let contact = add("page", "Contact", 0);
        add("zz_form", "jane@example.com: call me at home", contact);
        add("product_variation", "Variation under a page", contact);
        let theme = crate::themes::active(&app).unwrap();
        let dir = std::env::temp_dir().join(format!("rp-demo-variations-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let said = save_demo_for(&app, &dir, &theme.slug, &["product", "product_variation", "page"]);
        let xml = std::fs::read_to_string(dir.join("demos/shop/content.xml")).unwrap();
        assert!(xml.contains("Mug – blue") && said.contains("1 product_variation"), "{said}");
        assert!(xml.contains("Contact") && !xml.contains("Variation under a page"), "only under a product: {xml}");
        assert!(!xml.contains("Orphan variation") && !xml.contains("Contact form") && !xml.contains("jane@") && !xml.contains("Filler"), "{xml}");
        let types = |t: &[&str]| t.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        for asked in [&["page", "zz_form"][..], &["zz_form"], &["product_variation"], &["page", "product_variation"]] {
            let e = save(&app, &dir, &theme.slug, "x", "X", "", &types(asked), &[]).unwrap_err();
            assert!(e.contains("never goes into a demo") || e.contains("public content type"), "{asked:?}: {e}");
        }
        assert!(!dir.join("demos/x").exists());
        crate::app::set_current_user(0);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn save_demo_for(app: &App, dir: &Path, theme: &str, types: &[&str]) -> String {
        save(app, dir, theme, "shop", "Shop", "", &types.iter().map(|t| t.to_string()).collect::<Vec<_>>(), &[]).unwrap()
    }

    /// A link or field naming another type's item (a product) finds it by type and name.
    #[test]
    fn other_types_resolve_by_type() {
        let app = crate::testsite::site("demo-resolve");
        let mut r = crate::importer::Report::default();
        r.ids.push(("product".into(), "mug".into(), 7));
        r.ids.push(("post".into(), "mug".into(), 8));
        let mut missing = Vec::new();
        assert_eq!(resolve(&app, &serde_json::json!({"post": "mug", "type": "product"}), &r, &mut missing), Value::from(7));
        assert_eq!(resolve(&app, &serde_json::json!({"post": "mug"}), &r, &mut missing), Value::from(8));
        let link = resolve(&app, &serde_json::json!({"text": "Buy", "url": "", "target": "", "target_ref": {"post": "mug", "type": "product"}}), &r, &mut missing);
        assert_eq!(link["target"], Value::from("post:7"));
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn private_names() {
        for k in ["webhook_url", "ip_address", "author_id", "stripe_sk", "notify_to", "form_recipients", "zapier_key", "home_address", "Billing Phone", "api"] {
            assert!(private_name(k), "{k}");
        }
        for k in ["price", "photo", "subtitle", "hero_title", "tagline", "color", "location_label", "button_text"] {
            assert!(!private_name(k), "{k}");
        }
    }

    #[test]
    fn folders_are_checked() {
        let base = std::env::temp_dir().join(format!("rp-demos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for n in ["ok", "nojson", "bad name", "svg", "big"] {
            write_demo(&base, n);
        }
        std::fs::remove_file(base.join("demos/nojson/demo.json")).unwrap();
        std::fs::write(base.join("demos/svg/media/x.svg"), "<svg/>").unwrap();
        let f = std::fs::File::create(base.join("demos/big/content.xml")).unwrap();
        f.set_len(MAX_XML + 1).unwrap();
        #[cfg(unix)]
        {
            write_demo(&base, "linked");
            std::os::unix::fs::symlink("/etc/hosts", base.join("demos/linked/media/hosts.jpg")).unwrap();
        }
        let (ok, bad) = list(&base, "https://ex.test/t");
        assert_eq!(ok.iter().map(|d| d.slug.as_str()).collect::<Vec<_>>(), vec!["ok"]);
        let why = |n: &str| bad.iter().find(|(p, _)| p == &format!("demos/{n}")).map(|(_, w)| w.clone()).unwrap_or_default();
        assert!(why("nojson").contains("demo.json") && why("bad name").contains("letters") && why("svg").contains("SVG") && why("big").contains("MB"), "{bad:?}");
        #[cfg(unix)]
        assert!(why("linked").contains("links"), "{bad:?}");
        let _ = std::fs::remove_dir_all(base);
    }
}
