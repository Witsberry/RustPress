//! WordPress importer (WXR — the file Tools › Export in WordPress makes): authors, categories,
//! tags, custom terms, posts, pages, custom post types, attachments (optionally downloaded),
//! custom fields, featured images, comments, sticky posts and navigation menus. Like the
//! WordPress importer it skips items already imported (same title, date and type), remaps every
//! ID, and reports what it could not import.

use crate::app::App;
use crate::posts::PostInput;
use quick_xml::events::Event;

use std::collections::HashMap;
use std::io::BufRead;

#[derive(Debug, Default, Clone)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn get(&self, name: &str) -> String {
        self.children.iter().find(|c| c.name == name).map(|c| c.text.trim().to_string()).unwrap_or_default()
    }
    pub fn raw(&self, name: &str) -> String {
        self.children.iter().find(|c| c.name == name).map(|c| c.text.clone()).unwrap_or_default()
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    pub fn attr(&self, name: &str) -> String {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default()
    }
}

/// Parse a WXR file into the channel's children (authors, terms, items) and the base URL.
pub fn parse<R: BufRead>(input: R) -> Result<(Vec<Node>, String), String> {
    let mut reader = quick_xml::Reader::from_reader(input);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut stack: Vec<Node> = Vec::new();
    let mut out = Vec::new();
    let mut in_channel = false;
    let mut base = String::new();
    let mut wxr = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.name().as_ref().to_string();
                if name == "channel" {
                    in_channel = true;
                } else if in_channel {
                    // Export files nest a few levels; a deeper one is crafted, and freeing a very
                    // deep tree would overflow the stack and abort the server.
                    if stack.len() >= 64 {
                        return Err("This is not a valid WordPress export file (elements nested too deeply).".into());
                    }
                    let attrs =
                        e.attributes().flatten().map(|a| (a.key.as_ref().to_string(), a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default())).collect();
                    stack.push(Node { name, attrs, ..Default::default() });
                }
            }
            Ok(Event::Empty(e)) => {
                if in_channel {
                    let name = e.name().as_ref().to_string();
                    let attrs =
                        e.attributes().flatten().map(|a| (a.key.as_ref().to_string(), a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default())).collect();
                    let n = Node { name, attrs, ..Default::default() };
                    match stack.last_mut() {
                        Some(top) => top.children.push(n),
                        None => out.push(n),
                    }
                }
            }
            // Text comes in pieces: plain text, and each `&amp;` / `&#39;` reference on its own.
            Ok(Event::Text(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.into_inner());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let Some(top) = stack.last_mut() {
                    match r.resolve_char_ref() {
                        Ok(Some(c)) => top.text.push(c),
                        _ => {
                            let name = r.into_inner();
                            // Only XML's own entities: an export file declares no others.
                            match quick_xml::escape::resolve_xml_entity(&name) {
                                Some(v) => top.text.push_str(v),
                                None => {
                                    top.text.push('&');
                                    top.text.push_str(&name);
                                    top.text.push(';');
                                }
                            }
                        }
                    }
                }
            }
            Ok(Event::CData(c)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&c.into_inner());
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name().as_ref().to_string();
                if name == "channel" {
                    in_channel = false;
                    continue;
                }
                if let Some(n) = stack.pop() {
                    if n.name == "wp:wxr_version" {
                        wxr = true;
                    }
                    if n.name == "wp:base_site_url" || (n.name == "wp:base_blog_url" && base.is_empty()) {
                        base = n.text.trim().to_string();
                    }
                    match stack.last_mut() {
                        Some(top) => top.children.push(n),
                        None => out.push(n),
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("This is not a valid WordPress export file (XML error at byte {}: {e}).", reader.buffer_position())),
            _ => {}
        }
        buf.clear();
    }
    if !wxr && !out.iter().any(|n| n.name == "item") {
        return Err("This file is not a WordPress export (WXR) file.".into());
    }
    Ok((out, base))
}

#[derive(Default)]
pub struct Options {
    /// Assign every post to this user instead of matching/creating the original authors.
    pub assign_to: Option<i64>,
    pub create_users: bool,
    pub fetch_attachments: bool,
    /// Also download attachments from private or local addresses (an old site on this machine or
    /// network). The command line and the import screen offer it (admins, an explicit checkbox).
    pub allow_local: bool,
    /// Media files from this folder (a theme demo's `media/`), by file name, instead of
    /// downloading them; a file not there is left out with a note. Nothing is downloaded.
    pub media_dir: Option<std::path::PathBuf>,
    /// Every item made gets `_rp_demo` = this (a theme demo's name), so it can be found later.
    pub mark: Option<String>,
    /// With `mark`: whether an item an earlier import of it made may take this file's version
    /// (the owner hasn't changed it). Text and fields are updated in place; a media file whose
    /// bytes changed comes in as a new attachment (`Report::replaced`). Otherwise it is kept.
    pub refresh: Option<fn(&App, i64) -> bool>,
}

/// Where a media URL's file sits under a demo's media folder: its path below `uploads/`
/// (`2026/02/logo.png`, so two `logo.png` of different months stay apart), else its name;
/// percent-decoded.
pub fn media_key(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let rel = path.split_once("/uploads/").map(|(_, r)| r).unwrap_or_else(|| path.rsplit('/').next().unwrap_or(""));
    crate::util::url_decode(rel)
}

/// A relative path that stays inside its folder: plain parts, no `..`, hidden names or controls.
fn plain_rel(rel: &str) -> bool {
    !rel.is_empty() && rel.len() <= 300 && rel.split('/').count() <= 4 && rel.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.contains(['\\', ':']) && !p.chars().any(char::is_control))
}

/// Where a media file is in a demo's `dir` (`media_key` path, else the bare name): a regular
/// file reached through no links. The import and `check_project` share this rule.
pub fn media_path(dir: &std::path::Path, key: &str) -> Option<std::path::PathBuf> {
    let name = key.rsplit('/').next().unwrap_or("");
    for rel in [key, name] {
        if !plain_rel(rel) {
            continue;
        }
        // Every part a real folder or file, never a link.
        let mut path = dir.to_path_buf();
        let mut ok = true;
        for part in rel.split('/') {
            path.push(part);
            ok = std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink());
            if !ok {
                break;
            }
        }
        if ok && std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Some(path);
        }
    }
    None
}

fn local_media(dir: &std::path::Path, key: &str) -> Result<Vec<u8>, String> {
    let path = media_path(dir, key).ok_or("it isn't in the demo's media folder")?;
    std::fs::read(&path).map_err(|e| e.to_string())
}

fn ensure_term(app: &App, terms: &mut HashMap<(String, String), i64>, tax: &str, name: &str, slug: &str, desc: &str, parent: i64, r: &mut Report) -> Option<i64> {
    if let Some(id) = terms.get(&(tax.to_string(), slug.to_string())) {
        return Some(*id);
    }
    // Slugs in export files are often percent-encoded (non-Latin names).
    let decoded = crate::util::url_decode(slug);
    let found = app.get_term_by("slug", slug, tax).or_else(|| app.get_term_by("slug", &decoded, tax)).or_else(|| app.get_term_by("name", name, tax));
    let id = match found {
        Some(t) => t.term_id,
        None => match app.insert_term(name, tax, slug, desc, parent) {
            Ok(t) => {
                r.terms += 1;
                t.term_id
            }
            // “already exists…|<id>”: use the existing term.
            Err(e) if e.rsplit_once('|').and_then(|(_, id)| id.trim().parse::<i64>().ok()).is_some() => e.rsplit_once('|').and_then(|(_, id)| id.trim().parse::<i64>().ok()).unwrap(),
            Err(e) => {
                r.note(format!("Term “{name}” ({tax}) could not be created: {e}"));
                return None;
            }
        },
    };
    terms.insert((tax.to_string(), slug.to_string()), id);
    Some(id)
}

/// Whether an item in the file shows one of these media (by their ids in the file): its featured
/// image, an image or block in its content.
fn shows_any(it: &Node, media: &std::collections::HashSet<i64>) -> bool {
    if media.is_empty() {
        return false;
    }
    let content = it.raw("content:encoded");
    it.all("wp:postmeta").any(|m| m.get("wp:meta_key") == "_thumbnail_id" && m.raw("wp:meta_value").trim().parse::<i64>().is_ok_and(|n| media.contains(&n)))
        || media.iter().any(|n| {
            content.contains(&format!("wp-image-{n}\"")) || content.contains(&format!("wp-image-{n} ")) || content.contains(&format!("\"id\":{n},")) || content.contains(&format!("\"id\":{n}}}"))
        })
}

/// A demo item's own version in its file (text, place, fields, terms): a later import tells a
/// changed version from the same one (`_rp_demo_src`).
fn item_hash(it: &Node) -> String {
    let mut meta: Vec<(String, String)> = it.all("wp:postmeta").map(|m| (m.get("wp:meta_key"), m.raw("wp:meta_value"))).filter(|(k, _)| !SKIP_META.contains(&k.as_str())).collect();
    meta.sort();
    let mut terms: Vec<String> = it.all("category").map(|c| format!("{}:{}", c.attr("domain"), c.attr("nicename"))).collect();
    terms.sort();
    crate::util::sha256_hex(
        format!(
            "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{:?}\0{:?}",
            it.raw("title"),
            it.raw("content:encoded"),
            it.raw("excerpt:encoded"),
            it.get("wp:status"),
            it.get("wp:post_name"),
            it.get("wp:post_parent"),
            it.get("wp:menu_order"),
            it.get("wp:is_sticky"),
            meta,
            terms
        )
        .as_bytes(),
    )[..24]
        .to_string()
}

/// A demo's menu: its own (term meta `_rp_demo` = mark), never the owner's or another demo's of
/// the same name; a clash gets the demo's name added (“Main (cafe)”).
fn demo_menu(app: &App, terms: &mut HashMap<(String, String), i64>, mark: &str, name: &str, slug: &str, r: &mut Report) -> Option<i64> {
    let key = ("nav_menu".to_string(), slug.to_string());
    if let Some(id) = terms.get(&key) {
        return Some(*id);
    }
    // Its own from an earlier import, even renamed since.
    let mine = app.db.query_i64(
        "SELECT tm.term_id FROM {termmeta} tm JOIN {term_taxonomy} tt ON tt.term_id=tm.term_id AND tt.taxonomy='nav_menu' WHERE tm.meta_key='_rp_demo' AND tm.meta_value=?1 LIMIT 1",
        &crate::db::params![format!("{mark}#{slug}")],
    );
    let id = if mine > 0 {
        mine
    } else {
        let label = if app.get_term_by("name", name, "nav_menu").is_some() { format!("{name} ({})", mark.rsplit('/').next().unwrap_or(mark)) } else { name.to_string() };
        match app.insert_term(&label, "nav_menu", "", "", 0) {
            Ok(t) => {
                r.terms += 1;
                app.db.update_meta(crate::db::MetaType::Term, t.term_id, "_rp_demo", &format!("{mark}#{slug}"));
                r.menus.insert(name.to_string(), t.term_id);
                t.term_id
            }
            Err(e) => {
                r.note(format!("Menu “{name}” could not be created: {e}"));
                return None;
            }
        }
    };
    r.menus.insert(name.to_string(), id);
    terms.insert(key, id);
    Some(id)
}

#[derive(Default)]
pub struct Report {
    pub authors: usize,
    pub terms: usize,
    pub posts: HashMap<String, usize>,
    pub comments: usize,
    pub attachments: usize,
    pub skipped_existing: usize,
    pub notes: Vec<String>,
    /// Every item imported or found already there: (post type, slug, id).
    pub ids: Vec<(String, String, i64)>,
    /// Media by `media_key` → attachment id.
    pub files: HashMap<String, i64>,
    /// The ids this import made (not those found already there).
    pub created: Vec<i64>,
    /// A demo's menus: name in the file → menu id here.
    pub menus: HashMap<String, i64>,
    /// Items an earlier import made, updated to this file's version (`Options::refresh`).
    pub refreshed: Vec<i64>,
    /// Media whose file changed: (the earlier attachment, the new one).
    pub replaced: Vec<(i64, i64)>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut types: Vec<String> = self.posts.iter().map(|(t, n)| format!("{n} {t}")).collect();
        types.sort();
        let refreshed =
            if self.refreshed.is_empty() && self.replaced.is_empty() { String::new() } else { format!(" {} updated to the demo's new version.", self.refreshed.len() + self.replaced.len()) };
        format!(
            "Imported {} ({} attachments downloaded), {} comments, {} terms, {} new authors. {} already existed and were skipped.{refreshed}",
            if types.is_empty() { "no items".to_string() } else { types.join(", ") },
            self.attachments,
            self.comments,
            self.terms,
            self.authors,
            self.skipped_existing
        )
    }
    fn note(&mut self, n: String) {
        if self.notes.len() < 200 && !self.notes.contains(&n) {
            self.notes.push(n);
        }
    }
}

const SKIP_META: &[&str] = &[
    "_edit_lock",
    "_edit_last",
    "_wp_old_slug",
    "_wp_old_date",
    "_encloseme",
    "_pingme",
    "_wp_attachment_metadata",
    "_wp_attached_file",
    "_wp_trash_meta_status",
    "_wp_trash_meta_time",
    "_rp_demo",
    "_rp_demo_modified",
    "_rp_demo_src",
];

fn download(url: &str, allow_local: bool) -> Result<Vec<u8>, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("not a web address".into());
    }
    // Only public addresses: an export file can name any URL, including the server's own network.
    let agent = if allow_local { crate::util::http_agent(60) } else { crate::util::public_http(60) };
    let resp = agent.get(url).call().map_err(|e| if allow_local { e.to_string() } else { format!("{e} (for a site on this machine or network: rp import --allow-local-attachments)") })?;
    let mut data = Vec::new();
    use std::io::Read;
    resp.into_body().into_reader().take(64 << 20).read_to_end(&mut data).map_err(|e| e.to_string())?;
    Ok(data)
}

pub fn import(app: &App, nodes: &[Node], opts: &Options) -> Report {
    let mut r = Report::default();
    let me = crate::app::current_user_id();
    // ---- authors
    let mut authors: HashMap<String, i64> = HashMap::new();
    for a in nodes.iter().filter(|n| n.name == "wp:author") {
        let login = a.get("wp:author_login");
        if login.is_empty() {
            continue;
        }
        let id = if let Some(u) = opts.assign_to {
            u
        } else if let Some(u) = app.get_user_by("login", &login) {
            u.id
        } else if opts.create_users {
            let email = a.get("wp:author_email");
            let email = if email.is_empty() || app.get_user_by("email", &email).is_some() { format!("{}@imported.invalid", crate::util::sanitize_user(&login)) } else { email };
            // The site's default role, not Author: a file can't hand out publishing rights (and the
            // email in it may be the file author's, who could then reset the password).
            let role = app.opt("default_role");
            let role = if role.is_empty() || role == "administrator" { "subscriber".to_string() } else { role };
            match app.insert_user(&login, &email, &crate::util::random_token(24), &role, &a.get("wp:author_display_name")) {
                Ok(id) => {
                    r.authors += 1;
                    id
                }
                Err(e) => {
                    r.note(format!("Author “{login}” could not be created ({e}); their posts are assigned to you."));
                    me
                }
            }
        } else {
            me
        };
        authors.insert(login, id);
    }
    // ---- terms
    let mut terms: HashMap<(String, String), i64> = HashMap::new(); // (taxonomy, slug) → term_id
    let mut term_ids: HashMap<i64, i64> = HashMap::new(); // old term_id → new
                                                          // Parents first: repeat until no category can be placed any more.
    let mut cats: Vec<&Node> = nodes.iter().filter(|n| n.name == "wp:category").collect();
    for _ in 0..10 {
        let before = cats.len();
        let mut rest = Vec::new();
        for c in cats {
            let parent_slug = c.get("wp:category_parent");
            let parent = if parent_slug.is_empty() {
                Some(0)
            } else {
                terms.get(&("category".to_string(), parent_slug.clone())).copied().or_else(|| app.get_term_by("slug", &parent_slug, "category").map(|t| t.term_id))
            };
            let Some(parent) = parent else {
                rest.push(c);
                continue;
            };
            let slug = c.get("wp:category_nicename");
            if let Some(id) = ensure_term(app, &mut terms, "category", &c.get("wp:cat_name"), &slug, &c.get("wp:category_description"), parent, &mut r) {
                if let Ok(old) = c.get("wp:term_id").parse::<i64>() {
                    term_ids.insert(old, id);
                }
            }
        }
        cats = rest;
        if cats.is_empty() || cats.len() == before {
            break;
        }
    }
    for t in nodes.iter().filter(|n| n.name == "wp:tag") {
        if let Some(id) = ensure_term(app, &mut terms, "post_tag", &t.get("wp:tag_name"), &t.get("wp:tag_slug"), &t.get("wp:tag_description"), 0, &mut r) {
            if let Ok(old) = t.get("wp:term_id").parse::<i64>() {
                term_ids.insert(old, id);
            }
        }
    }
    for t in nodes.iter().filter(|n| n.name == "wp:term") {
        let tax = t.get("wp:term_taxonomy");
        if app.taxonomy(&tax).is_none() {
            r.note(format!("Terms of the taxonomy “{tax}” were skipped: no plugin on this site provides it."));
            continue;
        }
        let parent = terms.get(&(tax.clone(), t.get("wp:term_parent"))).copied().unwrap_or(0);
        if let Some(id) = ensure_term(app, &mut terms, &tax, &t.get("wp:term_name"), &t.get("wp:term_slug"), &t.get("wp:term_description"), parent, &mut r) {
            if let Ok(old) = t.get("wp:term_id").parse::<i64>() {
                term_ids.insert(old, id);
            }
        }
    }
    // ---- items
    let mut posts: HashMap<i64, i64> = HashMap::new(); // old ID → new
    let mut parents: Vec<(i64, i64)> = Vec::new(); // (new id, old parent)
    let mut old_slugs: Vec<(i64, String)> = Vec::new(); // (new id, an earlier slug): becomes a redirect
    let mut thumbs: Vec<(i64, i64)> = Vec::new(); // (new post, old attachment)
    let mut urls: Vec<(String, String)> = Vec::new(); // old attachment URL → new
    let mut menu_items: Vec<(i64, Vec<(String, String)>)> = Vec::new();
    let mut comment_map: HashMap<i64, i64> = HashMap::new();
    let mut comment_parents: Vec<(i64, i64)> = Vec::new();
    let mut touched: Vec<i64> = Vec::new();
    let items: Vec<&Node> = nodes.iter().filter(|n| n.name == "item").collect();
    // Attachments first, so content and featured images can point at them.
    let mut ordered: Vec<&Node> = items.iter().filter(|i| i.get("wp:post_type") == "attachment").copied().collect();
    ordered.extend(items.iter().filter(|i| i.get("wp:post_type") != "attachment" && i.get("wp:post_type") != "nav_menu_item"));
    ordered.extend(items.iter().filter(|i| i.get("wp:post_type") == "nav_menu_item"));
    let total = ordered.len();
    // Media the demo replaced, by their ids in the file.
    let mut replaced_in_file: std::collections::HashSet<i64> = Default::default();
    for (i, it) in ordered.into_iter().enumerate() {
        let ptype = it.get("wp:post_type");
        step(if ptype == "attachment" { "Importing media" } else { "Importing content" }, i, total);
        let old_id: i64 = it.get("wp:post_id").parse().unwrap_or(0);
        let title = it.raw("title");
        let date = it.get("wp:post_date");
        let status = match it.get("wp:status").as_str() {
            "auto-draft" => continue,
            "" => "publish".to_string(),
            s => s.to_string(),
        };
        if ptype.is_empty() {
            continue;
        }
        if ptype != "attachment" && app.post_type(&ptype).is_none() {
            r.note(format!("“{}” was skipped: the post type “{ptype}” is not available on this site (it usually comes from a plugin).", title.trim()));
            continue;
        }
        // Already imported? A demo's items by their mark (title and slug may have changed since).
        // Menu items have no titles to tell them apart; their slug (the original ID) does.
        let existing = if let Some(m) = &opts.mark {
            app.db.query_i64(
                "SELECT pm.post_id FROM {postmeta} pm JOIN {posts} p ON p.ID=pm.post_id WHERE pm.meta_key='_rp_demo' AND pm.meta_value=?1 AND p.post_status<>'trash' LIMIT 1",
                &crate::db::params![format!("{m}#{old_id}")],
            )
        } else if ptype == "nav_menu_item" {
            app.db.query_i64("SELECT ID FROM {posts} WHERE post_name=?1 AND post_date=?2 AND post_type=?3 LIMIT 1", &crate::db::params![it.get("wp:post_name"), date, ptype])
        } else {
            app.db.query_i64("SELECT ID FROM {posts} WHERE post_title=?1 AND post_date=?2 AND post_type=?3 LIMIT 1", &crate::db::params![title, date, ptype])
        };
        // A demo's item as the file has it (`_rp_demo_src`): imported again, an earlier import's
        // item takes the file's version only when that version changed and the owner hasn't
        // changed theirs (text in place; a changed media file as a new attachment).
        let url = {
            let u = it.get("wp:attachment_url");
            if u.is_empty() {
                it.get("guid")
            } else {
                u
            }
        };
        let mut media_bytes: Option<Result<Vec<u8>, String>> = None;
        let src_hash = match (&opts.mark, ptype == "attachment") {
            (None, _) => None,
            (Some(_), true) => {
                let got = opts.media_dir.as_ref().map(|d| local_media(d, &media_key(&url)));
                let h = got.as_ref().and_then(|g| g.as_ref().ok()).map(|d| crate::util::sha256_hex(d));
                media_bytes = got;
                h
            }
            (Some(_), false) => Some(item_hash(it)),
        };
        let refresh_of = match (existing > 0, &src_hash, opts.refresh) {
            (true, Some(h), Some(may)) => {
                let had = app.post_meta(existing, "_rp_demo_src");
                if had.is_empty() && ptype == "attachment" {
                    // Imported before files were remembered: taken as this version.
                    app.set_post_meta(existing, "_rp_demo_src", h);
                    None
                } else {
                    // An item showing an image the demo replaced takes it too.
                    ((had != *h || shows_any(it, &replaced_in_file)) && may(app, existing)).then_some(existing)
                }
            }
            _ => None,
        };
        if existing > 0 && refresh_of.is_none() {
            posts.insert(old_id, existing);
            r.skipped_existing += 1;
            r.ids.push((ptype.clone(), it.get("wp:post_name"), existing));
            if ptype == "attachment" {
                r.files.insert(media_key(&url), existing);
                // Content that links the file at the old site's address gets this site's.
                if let Some(p) = app.get_post(existing) {
                    urls.push((url.clone(), crate::media::attachment_url(app, &p)));
                }
            }
            continue;
        }
        let author = authors.get(&it.get("dc:creator")).copied().or(opts.assign_to).unwrap_or(me);
        let meta: Vec<(String, String)> = it.all("wp:postmeta").map(|m| (m.get("wp:meta_key"), m.raw("wp:meta_value"))).filter(|(k, _)| !k.is_empty() && !SKIP_META.contains(&k.as_str())).collect();
        if ptype == "attachment" {
            if !opts.fetch_attachments && opts.media_dir.is_none() {
                continue;
            }
            let fname = url.split('?').next().unwrap_or("").rsplit('/').next().unwrap_or("file").to_string();
            // Imported files get the normal upload rules, whoever runs the import.
            let ext = fname.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            let allowed = crate::media::ALLOWED.contains(&ext.as_str()) && ext != "svg";
            match (if allowed { Ok(()) } else { Err(format!("file type .{ext} isn't imported")) })
                .and_then(|_| match (media_bytes.take(), &opts.media_dir) {
                    (Some(got), _) => got,
                    (None, Some(dir)) => local_media(dir, &media_key(&url)),
                    (None, None) => download(&url, opts.allow_local),
                })
                .and_then(|data| crate::media::upload(app, &fname, &data, Some(title.trim()), 0))
            {
                Ok(id) => {
                    if let Some(m) = &opts.mark {
                        // The earlier one gives up the mark: this is the demo's file now.
                        if let Some(old) = refresh_of {
                            app.delete_post_meta(old, "_rp_demo");
                            r.replaced.push((old, id));
                            replaced_in_file.insert(old_id);
                        }
                        app.set_post_meta(id, "_rp_demo", &format!("{m}#{old_id}"));
                    }
                    if let Some(h) = &src_hash {
                        app.set_post_meta(id, "_rp_demo_src", h);
                    }
                    r.files.insert(media_key(&url), id);
                    r.created.push(id);
                    r.ids.push(("attachment".into(), it.get("wp:post_name"), id));
                    let _ = app.save_post(PostInput {
                        id,
                        author: Some(author),
                        date: Some(date.clone()),
                        excerpt: Some(it.raw("excerpt:encoded")),
                        content: Some(it.raw("content:encoded")),
                        ..Default::default()
                    });
                    for (k, v) in &meta {
                        if k != "_wp_attachment_image_alt" && k.starts_with('_') {
                            continue;
                        }
                        app.set_post_meta(id, k, v);
                    }
                    if let Some(p) = app.get_post(id) {
                        urls.push((url.clone(), crate::media::attachment_url(app, &p)));
                    }
                    posts.insert(old_id, id);
                    if let Ok(par) = it.get("wp:post_parent").parse::<i64>() {
                        if par > 0 {
                            parents.push((id, par));
                        }
                    }
                    if refresh_of.is_none() {
                        r.attachments += 1;
                        *r.posts.entry("attachments".into()).or_default() += 1;
                    }
                }
                Err(e) => {
                    r.note(format!("Media “{fname}” could not be {}: {e}", if opts.media_dir.is_some() { "added" } else { "downloaded" }));
                    // The new version failed: the earlier file stays in use.
                    if let Some(old) = refresh_of {
                        posts.insert(old_id, old);
                        r.files.insert(media_key(&url), old);
                        r.ids.push(("attachment".into(), it.get("wp:post_name"), old));
                        if let Some(p) = app.get_post(old) {
                            urls.push((url.clone(), crate::media::attachment_url(app, &p)));
                        }
                    }
                }
            }
            continue;
        }
        // Terms of this item.
        let mut by_tax: HashMap<String, Vec<i64>> = HashMap::new();
        for c in it.all("category") {
            let domain = c.attr("domain");
            let slug = c.attr("nicename");
            let domain = if domain.is_empty() { "category".to_string() } else { domain };
            if app.taxonomy(&domain).is_none() {
                continue;
            }
            let name = c.text.trim().to_string();
            let id = if domain == "nav_menu" && opts.mark.is_some() {
                demo_menu(app, &mut terms, opts.mark.as_deref().unwrap_or(""), if name.is_empty() { &slug } else { &name }, &slug, &mut r)
            } else {
                ensure_term(app, &mut terms, &domain, if name.is_empty() { &slug } else { &name }, &slug, "", 0, &mut r)
            };
            if let Some(id) = id {
                by_tax.entry(domain).or_default().push(id);
            }
        }
        let is_menu = ptype == "nav_menu_item";
        let input = PostInput {
            id: refresh_of.unwrap_or(0),
            post_type: Some(ptype.clone()),
            title: Some(title.clone()),
            content: Some(it.raw("content:encoded")),
            excerpt: Some(it.raw("excerpt:encoded")),
            status: Some(status),
            name: Some(it.get("wp:post_name")).filter(|n| !n.is_empty()),
            author: if refresh_of.is_some() { None } else { Some(author) },
            menu_order: it.get("wp:menu_order").parse().ok(),
            comment_status: Some(it.get("wp:comment_status")).filter(|s| !s.is_empty() && refresh_of.is_none()),
            ping_status: Some(it.get("wp:ping_status")).filter(|s| !s.is_empty() && refresh_of.is_none()),
            password: if refresh_of.is_some() { None } else { Some(it.get("wp:post_password")) },
            date: Some(date.clone()).filter(|d| !d.is_empty() && !d.starts_with("0000")),
            terms: by_tax.into_iter().collect(),
            meta: if is_menu { vec![] } else { meta.iter().filter(|(k, _)| k != "_thumbnail_id").cloned().collect() },
            // A refresh leaves who may see and answer it as the owner has it.
            sticky: if refresh_of.is_some() {
                None
            } else if it.get("wp:is_sticky") == "1" {
                Some(true)
            } else {
                None
            },
            ..Default::default()
        };
        let earlier: Vec<String> = it.all("wp:postmeta").filter(|m| m.get("wp:meta_key") == "_wp_old_slug").map(|m| m.get("wp:meta_value")).filter(|v| !v.is_empty()).take(20).collect();
        match app.save_post(input) {
            Ok(id) => {
                if let Some(m) = &opts.mark {
                    app.set_post_meta(id, "_rp_demo", &format!("{m}#{old_id}"));
                }
                if let Some(h) = &src_hash {
                    app.set_post_meta(id, "_rp_demo_src", h);
                }
                if refresh_of.is_some() {
                    r.refreshed.push(id);
                    // What the new version took away goes too (parent, featured image).
                    if it.get("wp:post_parent").parse::<i64>().unwrap_or(0) <= 0 {
                        let _ = app.db.execute("UPDATE {posts} SET post_parent=0 WHERE ID=?1", &crate::db::params![id]);
                    }
                    if !meta.iter().any(|(k, _)| k == "_thumbnail_id") {
                        app.delete_post_meta(id, "_thumbnail_id");
                    }
                } else {
                    r.created.push(id);
                }
                // The slug it had in the export (here it may have become `home-2`).
                r.ids.push((ptype.clone(), it.get("wp:post_name"), id));
                posts.insert(old_id, id);
                touched.push(id);
                old_slugs.extend(earlier.into_iter().map(|s| (id, s)));
                if refresh_of.is_none() {
                    *r.posts.entry(format!("{ptype}s")).or_default() += 1;
                }
                if let Ok(par) = it.get("wp:post_parent").parse::<i64>() {
                    if par > 0 {
                        parents.push((id, par));
                    }
                }
                if let Some((_, t)) = meta.iter().find(|(k, _)| k == "_thumbnail_id") {
                    if let Ok(t) = t.parse::<i64>() {
                        thumbs.push((id, t));
                    }
                }
                if is_menu {
                    menu_items.push((id, meta.clone()));
                }
                // Comments (an item refreshed from an earlier import has them already).
                for c in it.all("wp:comment").filter(|_| refresh_of.is_none()) {
                    let approved = c.get("wp:comment_approved");
                    if approved == "spam" || approved == "trash" {
                        continue;
                    }
                    let user = c.get("wp:comment_user_id").parse::<i64>().ok().filter(|u| *u > 0).and(Some(0));
                    // Filtered like the posts around them: an untrusted file can't put scripts in
                    // comments for someone who may not post unfiltered HTML.
                    let filter = {
                        let plugin = crate::app::ctx().plugin.is_some();
                        let uid = crate::app::current_user_id();
                        (plugin && crate::plugins::current_plugin_lacks(app, "site")) || (!plugin && uid > 0 && !app.user_can(uid, "unfiltered_html", None))
                    };
                    let (content, author_url) = if filter {
                        (crate::util::kses(&c.raw("wp:comment_content")), crate::util::esc_url_raw(&c.get("wp:comment_author_url")))
                    } else {
                        (c.raw("wp:comment_content"), c.get("wp:comment_author_url"))
                    };
                    let cid = app.db.insert(
                        "INSERT INTO {comments} (comment_post_ID, comment_author, comment_author_email, comment_author_url, comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_approved, comment_type, comment_parent, user_id) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,0,?11)",
                        &crate::db::params![id, c.raw("wp:comment_author"), c.get("wp:comment_author_email"), author_url, c.get("wp:comment_author_IP"), c.get("wp:comment_date"), c.get("wp:comment_date_gmt"), content, if approved.is_empty() { "1".to_string() } else { approved }, { let t = c.get("wp:comment_type"); if t.is_empty() { "comment".to_string() } else { t } }, user.unwrap_or(0)],
                    );
                    if let Ok(cid) = cid {
                        r.comments += 1;
                        if let Ok(old) = c.get("wp:comment_id").parse::<i64>() {
                            comment_map.insert(old, cid);
                        }
                        if let Ok(p) = c.get("wp:comment_parent").parse::<i64>() {
                            if p > 0 {
                                comment_parents.push((cid, p));
                            }
                        }
                    }
                }
                if it.all("wp:comment").next().is_some() {
                    app.update_comment_count(id);
                }
            }
            Err(e) => r.note(format!("“{}” could not be imported: {e}", title.trim())),
        }
    }
    step("Linking pages, images, comments and menus", total, total);
    // ---- fix-ups: parents, featured images, comment threads, menus, media URLs
    for (id, old_parent) in parents {
        if let Some(p) = posts.get(&old_parent) {
            // Never a loop (a post its own ancestor): reading it would never end.
            if !app.parent_loops(id, *p) {
                let _ = app.db.execute("UPDATE {posts} SET post_parent=?1 WHERE ID=?2", &crate::db::params![*p, id]);
            }
        }
    }
    for (id, old_thumb) in thumbs {
        if let Some(t) = posts.get(&old_thumb) {
            app.set_post_meta(id, "_thumbnail_id", &t.to_string());
        }
    }
    // WordPress kept a page's earlier addresses (_wp_old_slug): keep them working here too.
    for (id, slug) in old_slugs {
        if let Some(p) = app.get_post(id).filter(|p| p.status == "publish" && !p.name.is_empty()) {
            let now = app.permalink(&p);
            let trimmed = now.trim_end_matches('/');
            if let Some(cut) = trimmed.strip_suffix(&p.name) {
                let old = format!("{cut}{slug}{}", if now.ends_with('/') { "/" } else { "" });
                crate::redirects::on_slug_change(app, &old, &now);
            }
        }
    }
    for (cid, old_parent) in comment_parents {
        if let Some(p) = comment_map.get(&old_parent) {
            let _ = app.db.execute("UPDATE {comments} SET comment_parent=?1 WHERE comment_ID=?2", &crate::db::params![*p, cid]);
        }
    }
    for (id, meta) in &menu_items {
        let kind = meta.iter().find(|(k, _)| k == "_menu_item_type").map(|(_, v)| v.clone()).unwrap_or_default();
        // A link to something the file doesn't bring would point at whatever has that number here.
        let target: i64 = meta.iter().find(|(k, _)| k == "_menu_item_object_id").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
        let mapped = match kind.as_str() {
            "post_type" => posts.contains_key(&target),
            "taxonomy" => term_ids.contains_key(&target),
            _ => true,
        };
        if !mapped {
            let _ = app.delete_post(*id, true);
            if let Some(n) = r.posts.get_mut("nav_menu_items") {
                *n = n.saturating_sub(1);
            }
            r.created.retain(|c| c != id);
            r.ids.retain(|(_, _, c)| c != id);
            r.note(format!("A menu item linking to something not in the file was left out ({kind} {target})."));
            continue;
        }
        for (k, v) in meta {
            let v = match k.as_str() {
                "_menu_item_object_id" => {
                    let old: i64 = v.parse().unwrap_or(0);
                    match kind.as_str() {
                        "post_type" => posts.get(&old).map(|n| n.to_string()).unwrap_or_else(|| v.clone()),
                        "taxonomy" => term_ids.get(&old).map(|n| n.to_string()).unwrap_or_else(|| v.clone()),
                        _ => posts.get(id).map(|_| id.to_string()).unwrap_or_else(|| v.clone()),
                    }
                }
                "_menu_item_menu_item_parent" => posts.get(&v.parse().unwrap_or(0)).map(|n| n.to_string()).unwrap_or_else(|| "0".into()),
                _ => v.clone(),
            };
            app.set_post_meta(*id, k, &v);
        }
    }
    // Image classes (wp-image-123) and media blocks' own data (`<!-- wp:image {"id":123} -->`)
    // carry attachment IDs: point them at the new IDs.
    if !posts.is_empty() {
        let re = regex::Regex::new(r"wp-image-(\d+)").unwrap();
        let block = regex::Regex::new(r#"(<!-- wp:(?:image|cover|media-text|file|video|audio)\s+\{[^>]*?"(?:id|mediaId)":)(\d+)"#).unwrap();
        for id in &touched {
            let Some(p) = app.get_post(*id) else { continue };
            if !p.content.contains("wp-image-") && !p.content.contains("<!-- wp:") {
                continue;
            }
            let content = re.replace_all(&p.content, |c: &regex::Captures| match c[1].parse::<i64>().ok().and_then(|o| posts.get(&o)) {
                Some(n) => format!("wp-image-{n}"),
                None => c[0].to_string(),
            });
            let content = block.replace_all(&content, |c: &regex::Captures| match c[2].parse::<i64>().ok().and_then(|o| posts.get(&o)) {
                Some(n) => format!("{}{n}", &c[1]),
                None => c[0].to_string(),
            });
            if content != p.content {
                let _ = app.db.execute("UPDATE {posts} SET post_content=?1 WHERE ID=?2", &crate::db::params![content.to_string(), *id]);
            }
        }
    }
    if !urls.is_empty() {
        // Longest first so “a.jpg” doesn't break “a.jpg-1.jpg”; sized variants map to the original.
        urls.sort_by_key(|(o, _)| std::cmp::Reverse(o.len()));
        for id in &touched {
            let Some(p) = app.get_post(*id) else { continue };
            let mut content = p.content.clone();
            for (old, new) in &urls {
                if let Some((stem, ext)) = old.rsplit_once('.') {
                    // WordPress's big-image copy is `photo-scaled.jpg`; its sizes are `photo-1024x683.jpg`.
                    for stem in [stem, stem.strip_suffix("-scaled").unwrap_or(stem)] {
                        let re = regex::Regex::new(&format!(r"{}-\d+x\d+\.{}", regex::escape(stem), regex::escape(ext))).unwrap();
                        content = re.replace_all(&content, new.as_str()).to_string();
                    }
                }
                content = content.replace(old, new);
            }
            if content != p.content {
                let _ = app.db.execute("UPDATE {posts} SET post_content=?1 WHERE ID=?2", &crate::db::params![content, *id]);
            }
        }
    }
    app.recount_all_terms();
    let _ = crate::dbtools::analyze(app);
    crate::hooks::do_action(app, "import_end", &[]);
    if !opts.fetch_attachments && opts.media_dir.is_none() && items.iter().any(|i| i.get("wp:post_type") == "attachment") {
        r.note("Media files were not downloaded (the option was off); posts still link to the old site's files.".into());
    }
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_wxr() {
        let xml = r#"<?xml version="1.0"?><rss xmlns:wp="http://wordpress.org/export/1.2/" xmlns:content="http://purl.org/rss/1.0/modules/content/"><channel><wp:wxr_version>1.2</wp:wxr_version><wp:base_site_url>https://old.example</wp:base_site_url>
<wp:author><wp:author_login><![CDATA[ada]]></wp:author_login></wp:author>
<item><title>Hi &amp; bye</title><content:encoded><![CDATA[<p>x</p>]]></content:encoded><category domain="category" nicename="news"><![CDATA[News]]></category><wp:post_type>post</wp:post_type></item></channel></rss>"#;
        let (nodes, base) = super::parse(std::io::Cursor::new(xml)).unwrap();
        assert_eq!(base, "https://old.example");
        let item = nodes.iter().find(|n| n.name == "item").unwrap();
        assert_eq!(item.raw("title"), "Hi & bye");
        assert_eq!(item.raw("content:encoded"), "<p>x</p>");
        assert_eq!(item.all("category").next().unwrap().attr("nicename"), "news");
    }

    #[test]
    fn references_and_nesting() {
        let xml = r#"<rss><channel><item><title>Men&#39;s &lt;b&gt; &#x2014; &amp;amp; &nbsp;x</title><category domain="category" nicename="a&amp;b">C</category></item></channel></rss>"#;
        let (nodes, _) = super::parse(std::io::Cursor::new(xml)).unwrap();
        let item = nodes.iter().find(|n| n.name == "item").unwrap();
        // XML's own entities and numeric references are decoded; others are left as written.
        assert_eq!(item.raw("title"), "Men's <b> \u{2014} &amp; &nbsp;x");
        assert_eq!(item.all("category").next().unwrap().attr("nicename"), "a&b");
        // Deeply nested input is refused instead of crashing the server.
        let deep = format!("<rss><channel>{}{}</channel></rss>", "<a>".repeat(10_000), "</a>".repeat(10_000));
        assert!(super::parse(std::io::Cursor::new(deep)).is_err());
    }
}

// ------------------------------------------------------------------ background imports

/// What the import running in the background (or the last one) is doing, for Tools › Import.
#[derive(Clone, Default, serde::Serialize)]
pub struct Progress {
    pub running: bool,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub started: i64,
    pub finished: i64,
    pub summary: String,
    pub notes: Vec<String>,
    pub error: String,
}

static PROGRESS: parking_lot::Mutex<Option<Progress>> = parking_lot::Mutex::new(None);

fn step(phase: &str, done: usize, total: usize) {
    if let Some(p) = PROGRESS.lock().as_mut().filter(|p| p.running) {
        p.phase = phase.to_string();
        p.done = done;
        p.total = total;
    }
}

pub fn progress() -> Option<Progress> {
    PROGRESS.lock().clone()
}

/// Whether an import is running (an update waits for it before switching over).
pub fn running() -> bool {
    PROGRESS.lock().as_ref().is_some_and(|p| p.running)
}

/// Start an import in the background as `user`; one at a time. The page polls `progress()`.
pub fn start_background(app: crate::app::AppRef, nodes: Vec<Node>, base: String, opts: Options, user: i64) -> Result<(), String> {
    {
        let mut g = PROGRESS.lock();
        if g.as_ref().is_some_and(|p| p.running) {
            return Err("An import is already running; wait for it to finish.".into());
        }
        *g = Some(Progress { running: true, phase: "Starting".into(), started: chrono::Utc::now().timestamp(), ..Default::default() });
    }
    std::thread::Builder::new()
        .name("rp-import".into())
        .spawn(move || {
            crate::app::set_ctx(crate::app::RequestCtx { user_id: user, is_admin: true, ..Default::default() });
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| import(&app, &nodes, &opts)));
            let mut g = PROGRESS.lock();
            let p = g.get_or_insert_with(Progress::default);
            p.running = false;
            p.finished = chrono::Utc::now().timestamp();
            match result {
                Ok(r) => {
                    p.phase = "Done".into();
                    p.done = p.total;
                    p.summary = format!("{}{}", r.summary(), if base.is_empty() { String::new() } else { format!(" From {base}.") });
                    p.notes = r.notes.clone();
                    crate::ai::audit(&app, serde_json::json!({"event": "import_wxr", "user": user, "summary": r.summary(), "from": base}));
                    crate::logs::write(crate::logs::Level::Info, "import", &format!("Import finished: {}", p.summary));
                    for n in r.notes.iter().take(200) {
                        crate::logs::write(crate::logs::Level::Warning, "import", n);
                    }
                }
                Err(_) => {
                    p.phase = "Stopped".into();
                    p.error = "The import stopped with an error (details in Tools › Logs). Running it again is safe: items already imported are skipped.".into();
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}
