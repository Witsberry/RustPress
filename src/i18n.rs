//! Languages: the site's language and each user's admin language, right-to-left layout, and
//! translations from language packs.
//!
//! A language pack is any plugin or theme with `languages/<domain>-<locale>.json` files (or files
//! in `rp-content/languages/`): a JSON object from the English text to its translation. Text with
//! changing parts uses `%s` / `%d` (or `%1$s`, `%2$s` to reorder) on both sides.
//! * domain `rustpress`: the admin, sign-in and the core's own text on the site;
//! * a theme's or plugin's slug: its own text (`__('…')` in templates and the SDKs).
//!
//! `{"Posts": "المقالات", "Deleted “%s”.": "تم حذف “%s”."}`

use crate::app::App;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The core's text domain (admin, sign-in, the core's site text).
pub const CORE: &str = "rustpress";

/// Languages written right to left (language part of the locale).
const RTL: &[&str] = &["ar", "arc", "ckb", "dv", "fa", "he", "ku", "ps", "sd", "ug", "ur", "yi", "azb", "haz"];

/// Languages offered in Settings › General even without a pack (the site's own language and
/// direction work without translations): (locale, name in that language).
pub const COMMON: &[(&str, &str)] = &[
    ("en_US", "English (United States)"),
    ("en_GB", "English (UK)"),
    ("ar", "العربية"),
    ("he_IL", "עִבְרִית"),
    ("fa_IR", "فارسی"),
    ("ur", "اردو"),
    ("de_DE", "Deutsch"),
    ("es_ES", "Español"),
    ("fr_FR", "Français"),
    ("it_IT", "Italiano"),
    ("nl_NL", "Nederlands"),
    ("pt_BR", "Português do Brasil"),
    ("pt_PT", "Português"),
    ("ru_RU", "Русский"),
    ("tr_TR", "Türkçe"),
    ("hi_IN", "हिन्दी"),
    ("bn_BD", "বাংলা"),
    ("si_LK", "සිංහල"),
    ("ta_IN", "தமிழ்"),
    ("id_ID", "Bahasa Indonesia"),
    ("ms_MY", "Bahasa Melayu"),
    ("ja", "日本語"),
    ("ko_KR", "한국어"),
    ("zh_CN", "简体中文"),
    ("zh_TW", "繁體中文"),
];

/// A locale as stored: letters, digits and `_` only (`ar`, `en_US`, `pt_BR`).
pub fn clean(locale: &str) -> Option<String> {
    let l = locale.trim().replace('-', "_");
    (!l.is_empty() && l.len() <= 12 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some(l)
}

pub fn site_locale(app: &App) -> String {
    clean(&app.opt("WPLANG")).unwrap_or_else(|| "en_US".into())
}

/// The language a user reads the admin in: their own choice, or the site's.
pub fn user_locale(app: &App, uid: i64) -> String {
    if uid > 0 {
        if let Some(l) = clean(&app.user_meta(uid, "locale")) {
            return l;
        }
    }
    site_locale(app)
}

thread_local! {
    /// The language of what this request shows (the admin: the user's; the site: the site's).
    static CURRENT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// While the returned value lives, this thread works in `locale`; the previous language comes
/// back after (nested renders, a panic).
#[must_use]
pub fn scope(locale: String) -> Scope {
    Scope(CURRENT.with(|c| c.borrow_mut().replace(locale)))
}

pub struct Scope(Option<String>);

impl Drop for Scope {
    fn drop(&mut self) {
        let prev = self.0.take();
        CURRENT.with(|c| *c.borrow_mut() = prev);
    }
}

/// This request's language.
pub fn current(app: &App) -> String {
    CURRENT.with(|c| c.borrow().clone()).unwrap_or_else(|| site_locale(app))
}

/// `en_US` → `en-US` for `<html lang>`.
pub fn lang_attr(locale: &str) -> String {
    locale.replace('_', "-")
}

pub fn is_rtl(locale: &str) -> bool {
    let lang = locale.split('_').next().unwrap_or("").to_ascii_lowercase();
    RTL.contains(&lang.as_str())
}

pub fn dir(locale: &str) -> &'static str {
    if is_rtl(locale) {
        "rtl"
    } else {
        "ltr"
    }
}

// ------------------------------------------------------------------ translations

#[derive(Default)]
pub struct Dict {
    exact: HashMap<String, String>,
    /// Text with `%s`/`%d`: the English as a pattern, and the translation.
    patterns: Vec<(regex::Regex, String)>,
}

impl Dict {
    pub fn is_empty(&self) -> bool {
        self.exact.is_empty() && self.patterns.is_empty()
    }

    pub fn get(&self, text: &str) -> Option<String> {
        if let Some(t) = self.exact.get(text) {
            return Some(t.clone());
        }
        for (re, tr) in &self.patterns {
            if let Some(c) = re.captures(text) {
                let args: Vec<&str> = c.iter().skip(1).map(|m| m.map(|m| m.as_str()).unwrap_or("")).collect();
                return Some(fill(tr, &args));
            }
        }
        None
    }

    /// The pairs, for the browser and the SDKs.
    pub fn to_json(&self) -> Value {
        json!(self.exact)
    }
}

/// `%s`/`%d` (or `%1$s`) filled from `args`; text without arguments is left as it is.
pub fn fill_args(template: &str, args: &[String]) -> String {
    if args.is_empty() {
        return template.to_string();
    }
    fill(template, &args.iter().map(|a| a.as_str()).collect::<Vec<_>>())
}

/// `%s`, `%d` in order, or `%1$s` by position.
fn fill(template: &str, args: &[&str]) -> String {
    static POS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"%(?:(\d)\$)?[sd]").unwrap());
    let mut next = 0;
    POS.replace_all(template, |c: &regex::Captures| {
        let i = match c.get(1) {
            Some(n) => n.as_str().parse::<usize>().unwrap_or(1).saturating_sub(1),
            None => {
                next += 1;
                next - 1
            }
        };
        args.get(i).copied().unwrap_or("").to_string()
    })
    .into_owned()
}

fn pattern_of(source: &str) -> Option<regex::Regex> {
    static PH: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"%(?:\d\$)?[sd]").unwrap());
    if !PH.is_match(source) {
        return None;
    }
    let mut re = String::from("^");
    let mut last = 0;
    for m in PH.find_iter(source) {
        re.push_str(&regex::escape(&source[last..m.start()]));
        re.push_str(if m.as_str().ends_with('d') { r"(\d+)" } else { "(.+?)" });
        last = m.end();
    }
    re.push_str(&regex::escape(&source[last..]));
    re.push('$');
    regex::Regex::new(&re).ok()
}

/// Folders language packs live in, with the text domains each may supply:
/// `rp-content/languages` (the owner's) and language-pack plugins (`"runtime": "none"`) any domain;
/// another plugin or the active theme only its own slug's, so one plugin can't relabel the
/// admin or put markup into another plugin's text.
fn pack_dirs(app: &App) -> Vec<(PathBuf, Option<String>)> {
    let mut dirs: Vec<(PathBuf, Option<String>)> = vec![(app.cfg.content_path().join("languages"), None)];
    for slug in app.plugins.active_list_slugs() {
        let dir = app.cfg.plugins_dir().join(&slug);
        let pack = crate::plugins::read_manifest(&dir).is_some_and(|m| m.runtime == "none");
        dirs.push((dir.join("languages"), if pack { None } else { Some(slug) }));
    }
    for t in [app.opt("stylesheet"), app.opt("template")] {
        if !t.is_empty() {
            dirs.push((app.cfg.themes_dir().join(&t).join("languages"), Some(t)));
        }
    }
    dirs.retain(|(d, _)| d.is_dir());
    dirs.dedup();
    dirs
}

/// A locale as language packs name them: `ar`, `fr_FR`, `pt_BR`, `zh_Hant_TW`.
fn valid_locale(l: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[a-z]{2,3}(_[A-Za-z0-9]{2,8}){0,2}$").unwrap());
    RE.is_match(l)
}

/// Every pack file: (domain, locale, path).
fn pack_files(app: &App) -> Vec<(String, String, PathBuf)> {
    let mut out = Vec::new();
    for (d, only) in pack_dirs(app) {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(stem) = name.strip_suffix(".json") else { continue };
            // <domain>-<locale>: the locale is the part after the last dash.
            let Some((domain, locale)) = stem.rsplit_once('-') else { continue };
            if domain.is_empty() || !valid_locale(locale) || only.as_deref().is_some_and(|o| o != domain) {
                continue;
            }
            out.push((domain.to_string(), locale.to_string(), e.path()));
        }
    }
    out
}

struct Cache {
    stamp: Vec<(PathBuf, std::time::SystemTime)>,
    checked: std::time::Instant,
    dicts: HashMap<(String, String), Arc<Dict>>,
}

static CACHE: std::sync::LazyLock<parking_lot::Mutex<Option<Cache>>> = std::sync::LazyLock::new(Default::default);

fn stamp(app: &App) -> Vec<(PathBuf, std::time::SystemTime)> {
    let mut s: Vec<_> = pack_files(app)
        .into_iter()
        .map(|(_, _, p)| {
            let t = std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            (p, t)
        })
        .collect();
    s.sort();
    s
}

fn load(path: &Path, into: &mut Dict) {
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) else {
        crate::logs::warning("languages", &format!("{} isn't a JSON object of text → translation; ignored", path.display()));
        return;
    };
    for (k, v) in m.into_iter().take(50_000) {
        let Some(v) = v.as_str().filter(|v| !v.is_empty()) else { continue };
        // A pattern needs words around its placeholders: "%s" alone would match everything.
        match pattern_of(&k).filter(|_| k.chars().filter(|c| c.is_alphabetic()).count() >= 2) {
            Some(re) => into.patterns.push((re, v.to_string())),
            None if !k.contains('%') => {
                into.exact.insert(k, v.to_string());
            }
            None => {}
        }
    }
}

/// The translations of `domain` into `locale` (`ar_SA` falls back to `ar` files). Empty for
/// English or without a pack. Files are looked at again every few seconds; reading them happens
/// outside the lock, so other requests keep going meanwhile.
pub fn dict(app: &App, domain: &str, locale: &str) -> Arc<Dict> {
    static EMPTY: std::sync::LazyLock<Arc<Dict>> = std::sync::LazyLock::new(|| Arc::new(Dict::default()));
    if locale.starts_with("en_US") || locale == "en" || !valid_locale(locale) {
        return EMPTY.clone();
    }
    let key = (domain.to_string(), locale.to_string());
    let stale = {
        let cache = CACHE.lock();
        match cache.as_ref() {
            Some(c) if c.checked.elapsed() < std::time::Duration::from_secs(5) => {
                if let Some(d) = c.dicts.get(&key) {
                    return d.clone();
                }
                false
            }
            _ => true,
        }
    };
    if stale {
        let s = stamp(app);
        let mut cache = CACHE.lock();
        match cache.as_mut() {
            Some(c) if c.stamp == s => c.checked = std::time::Instant::now(),
            _ => *cache = Some(Cache { stamp: s, checked: std::time::Instant::now(), dicts: HashMap::new() }),
        }
        if let Some(d) = cache.as_ref().and_then(|c| c.dicts.get(&key)) {
            return d.clone();
        }
    }
    let mut d = Dict::default();
    let lang = locale.split('_').next().unwrap_or(locale);
    let files = pack_files(app);
    // The language's general file first, then the exact locale's on top.
    for want in [lang, locale] {
        for (dom, loc, path) in &files {
            if dom == domain && loc == want {
                load(path, &mut d);
            }
        }
        if lang == locale {
            break;
        }
    }
    let d = Arc::new(d);
    let mut cache = CACHE.lock();
    if let Some(c) = cache.as_mut() {
        if c.dicts.len() > 200 {
            c.dicts.clear();
        }
        c.dicts.insert(key, d.clone());
    }
    d
}

/// Locales there are packs for (any domain), plus the common list: for the language menus.
pub fn available(app: &App) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = COMMON.iter().map(|(l, n)| (l.to_string(), n.to_string())).collect();
    for (_, locale, _) in pack_files(app) {
        if !out.iter().any(|(l, _)| *l == locale) {
            out.push((locale.clone(), locale));
        }
    }
    out
}

/// Installed packs, for agents: domain, locale, entries, where.
pub fn packs(app: &App) -> Vec<Value> {
    let content = app.cfg.content_path();
    pack_files(app)
        .into_iter()
        .map(|(domain, locale, path)| {
            let entries = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().map(|o| o.len())).unwrap_or(0);
            let at = path.strip_prefix(&content).map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            json!({"domain": domain, "locale": locale, "entries": entries, "file": at})
        })
        .collect()
}

// ------------------------------------------------------------------ admin pages

/// Where the tag starting at `i` ends: the first `>` outside quoted attribute values.
fn tag_end(html: &str, i: usize) -> usize {
    let bytes = html.as_bytes();
    let mut quote: Option<u8> = None;
    let mut j = i + 1;
    while j < bytes.len() {
        let c = bytes[j];
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'"' || c == b'\'' => quote = Some(c),
            None if c == b'>' => return j + 1,
            // A stray `<` before any `>`: this wasn't a tag; let it be text.
            None if c == b'<' => return j,
            None => {}
        }
        j += 1;
    }
    html.len()
}

/// The first bytes of a tag, lowercased (enough to know which tag it is).
fn tag_head(tag: &str) -> String {
    tag.bytes().take(12).map(|b| b.to_ascii_lowercase() as char).collect()
}

/// Where `</name` next appears (any case) from `from`, or the end.
fn find_close(html: &str, from: usize, name: &str) -> usize {
    let bytes = html.as_bytes();
    let pat = format!("</{name}");
    let pat = pat.as_bytes();
    let mut i = from;
    while i + pat.len() <= bytes.len() {
        match memchr_lt(&bytes[i..]) {
            Some(off) => {
                i += off;
                if i + pat.len() <= bytes.len() && bytes[i..i + pat.len()].eq_ignore_ascii_case(pat) {
                    return i;
                }
                i += 1;
            }
            None => break,
        }
    }
    html.len()
}

/// The `</name` that closes an element opened just before `from`, counting nested `<name`.
fn matching_close(html: &str, from: usize, name: &str) -> usize {
    let bytes = html.as_bytes();
    let (open, close) = (format!("<{name}"), format!("</{name}"));
    let (open, close) = (open.as_bytes(), close.as_bytes());
    let mut depth = 1usize;
    let mut i = from;
    while let Some(off) = memchr_lt(&bytes[i..]) {
        i += off;
        let rest = &bytes[i..];
        let boundary = |n: usize| rest.get(n).is_none_or(|c| !c.is_ascii_alphanumeric());
        if rest.len() >= close.len() && rest[..close.len()].eq_ignore_ascii_case(close) && boundary(close.len()) {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        } else if rest.len() >= open.len() && rest[..open.len()].eq_ignore_ascii_case(open) && boundary(open.len()) {
            depth += 1;
        }
        i += 1;
        if i >= bytes.len() {
            break;
        }
    }
    html.len()
}

fn memchr_lt(b: &[u8]) -> Option<usize> {
    b.iter().position(|&c| c == b'<')
}

/// An admin page in the user's language: `<html lang dir>`, the text between tags and the
/// placeholder, title, aria-label, alt and button labels translated, and for right-to-left
/// languages every inline style mirrored. Scripts, styles, code, text areas and editable areas
/// are left alone, and the scan is linear in the page's size.
pub fn localize_admin_html(app: &App, html: &str, locale: &str) -> String {
    let rtl = is_rtl(locale);
    let d = dict(app, CORE, locale);
    if !rtl && d.is_empty() && locale == "en_US" {
        return html.to_string();
    }
    static ATTR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\s(placeholder|title|aria-label|alt|value|style)="([^"]*)""#).unwrap());
    static LANG_DIR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(?i)\s(lang|dir)="[^"]*""#).unwrap());
    let english = locale.starts_with("en");
    let mut out = String::with_capacity(html.len() + 64);
    let mut i = 0;
    // Inside list tables and other places showing people's content (names, comments, titles):
    // translated when a translation exists, but never collected as "untranslated".
    let mut content_depth = 0usize;
    while i < html.len() {
        if html.as_bytes()[i] != b'<' {
            let end = html[i..].find('<').map(|e| i + e).unwrap_or(html.len());
            let text = &html[i..end];
            if english {
                out.push_str(text);
            } else {
                out.push_str(&translate_text_in(&d, text, (content_depth == 0).then_some(locale)));
            }
            i = end;
            continue;
        }
        // A comment runs to its own end.
        if html[i..].starts_with("<!--") {
            let end = html[i..].find("-->").map(|e| i + e + 3).unwrap_or(html.len());
            out.push_str(&html[i..end]);
            i = end;
            continue;
        }
        let end = tag_end(html, i);
        let tag = &html[i..end];
        let head = tag_head(tag);
        // Raw-text elements: copied as they are up to their closing tag.
        if let Some(name) = ["script", "style", "textarea", "pre", "code"]
            .into_iter()
            .find(|n| head.starts_with(&format!("<{n}")) && head.as_bytes().get(n.len() + 1).is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'-'))
        {
            let close = find_close(html, end, name);
            let close_end = html[close..].find('>').map(|e| close + e + 1).unwrap_or(html.len());
            let open = if rtl && name != "script" { mirror_style_attr(tag) } else { tag.to_string() };
            out.push_str(&open);
            if rtl && name == "style" {
                out.push_str(&mirror_cached(&html[end..close]));
            } else {
                out.push_str(&html[end..close]);
            }
            out.push_str(&html[close..close_end]);
            i = close_end;
            continue;
        }
        // An editable area (the editor's content): copied as it is, to its matching end, so
        // nothing a person wrote is translated and saved that way.
        if tag.contains("contenteditable") && !tag.contains("contenteditable=\"false\"") && !head.starts_with("</") {
            let name: String = head.trim_start_matches('<').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if !name.is_empty() && !tag.ends_with("/>") {
                let close = matching_close(html, end, &name);
                let close_end = html[close..].find('>').map(|e| close + e + 1).unwrap_or(html.len());
                out.push_str(&if rtl { mirror_style_attr(tag) } else { tag.to_string() });
                out.push_str(&html[end..close]);
                out.push_str(&html[close..close_end]);
                i = close_end;
                continue;
            }
        }
        if head.starts_with("<td") || head.starts_with("<th ") || head.starts_with("<th>") {
            content_depth += 1;
        } else if (head.starts_with("</td") || head.starts_with("</th")) && content_depth > 0 {
            content_depth -= 1;
        }
        // A plugin's or theme's stylesheet on a right-to-left page: its mirrored version.
        let rtl_link = if rtl && head.starts_with("<link") && tag.contains("stylesheet") { rtl_stylesheet(app, tag) } else { None };
        let tag = if let Some(t) = rtl_link {
            t
        } else if head.starts_with("<html") {
            let rest = &tag[5..];
            let rest = LANG_DIR.replace_all(rest, "").into_owned();
            format!("<html lang=\"{}\" dir=\"{}\"{rest}", lang_attr(locale), dir(locale))
        } else if head.starts_with("</") || head.starts_with("<!") {
            tag.to_string()
        } else {
            let is_button = head.starts_with("<input") && (tag.contains("type=\"submit\"") || tag.contains("type=\"button\""));
            ATTR.replace_all(tag, |c: &regex::Captures| {
                let (name, val) = (&c[1], &c[2]);
                let new = match name {
                    "style" if rtl => mirror_declarations(val),
                    "style" => val.to_string(),
                    // A button's value is what the form sends: shown, so translated, only when
                    // nothing on the server reads it (no name).
                    "value" if !is_button || tag.contains(" name=") => val.to_string(),
                    _ if english => val.to_string(),
                    _ => translate_text_in(&d, val, None),
                };
                format!(" {name}=\"{new}\"")
            })
            .into_owned()
        };
        out.push_str(&tag);
        i = end;
    }
    out
}

/// The opening tag of a raw-text element with its style attribute mirrored.
fn mirror_style_attr(tag: &str) -> String {
    static STYLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\sstyle="([^"]*)""#).unwrap());
    STYLE.replace_all(tag, |c: &regex::Captures| format!(" style=\"{}\"", mirror_declarations(&c[1]))).into_owned()
}

/// A text node or attribute in translation, keeping the whitespace around it. Entities in the
/// page (`&amp;`, `&#8217;`) are matched as the characters they stand for.
#[cfg(test)]
fn translate_text(d: &Dict, text: &str) -> String {
    translate_text_in(d, text, None)
}

fn translate_text_in(d: &Dict, text: &str, locale: Option<&str>) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return text.to_string();
    }
    let plain = crate::util::decode_entities(trimmed);
    match d.get(&plain) {
        Some(t) => {
            let lead = &text[..text.len() - text.trim_start().len()];
            let trail = &text[text.trim_end().len()..];
            format!("{lead}{}{trail}", crate::util::esc_html(&t))
        }
        None => {
            if let Some(l) = locale {
                note_missing(l, &plain);
            }
            text.to_string()
        }
    }
}

/// Admin interface text shown in a language without a translation for it yet (headings, labels,
/// buttons of pages people viewed), for agents filling in a language pack. Never table contents
/// or editable areas (people's content), and nothing with digits, @ or addresses.
static MISSING: std::sync::LazyLock<parking_lot::Mutex<HashMap<String, std::collections::BTreeSet<String>>>> = std::sync::LazyLock::new(Default::default);

fn note_missing(locale: &str, text: &str) {
    if text.len() > 200
        || text.chars().filter(|c| c.is_alphabetic()).count() < 2
        || !text.is_ascii()
        || text.chars().any(|c| c.is_ascii_digit() || c == '@')
        || text.contains("://")
        || text.contains("www.")
    {
        return;
    }
    let mut m = MISSING.lock();
    if !m.contains_key(locale) && m.len() >= 20 {
        return;
    }
    let set = m.entry(locale.to_string()).or_default();
    if set.len() < 3000 {
        set.insert(text.to_string());
    }
}

/// Admin text seen untranslated in `locale` since the server started.
pub fn missing(locale: &str) -> Vec<String> {
    MISSING.lock().get(locale).map(|s| s.iter().cloned().collect()).unwrap_or_default()
}

/// An admin or sign-in page in `locale`: whole HTML documents only (never AJAX answers or
/// fragments) are translated, mirrored for right-to-left languages (every `<style>` block and
/// inline style), and get the script that translates text added later.
pub fn localize_resp(app: &App, mut r: crate::http::Resp, locale: &str) -> crate::http::Resp {
    let html = r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.starts_with("text/html"));
    if !html || (locale == "en_US" && !is_rtl(locale)) {
        return r;
    }
    let head: String = r.body.iter().copied().skip_while(|b| b.is_ascii_whitespace()).take(15).map(|b| b.to_ascii_lowercase() as char).collect();
    if !(head.starts_with("<!doctype html") || head.starts_with("<html")) {
        return r;
    }
    let body = match String::from_utf8(std::mem::take(&mut r.body)) {
        Ok(b) => b,
        Err(e) => {
            r.body = e.into_bytes();
            return r;
        }
    };
    let mut body = localize_admin_html(app, &body, locale);
    let script = admin_script(app, locale);
    if !script.is_empty() {
        if let Some(i) = body.rfind("</body>") {
            body.insert_str(i, &script);
        }
    }
    r.body = body.into_bytes();
    r
}

/// `<link rel=stylesheet href=…>` of a file under rp-content (plugins, themes) pointed at its
/// right-to-left version: the `-rtl.css` file next to it when there is one, else the core's
/// mirrored copy (`/rp-admin/css-rtl`).
fn rtl_stylesheet(app: &App, tag: &str) -> Option<String> {
    static HREF: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\shref="([^"]+)""#).unwrap());
    let href = HREF.captures(tag)?.get(1)?.as_str().to_string();
    let plain = crate::util::decode_entities(&href);
    let base = app.content_url("");
    let rel = plain.strip_prefix(base.trim_end_matches('/'))?.trim_start_matches('/').split(['?', '#']).next()?.to_string();
    let file = rtl_css_file(app, &rel)?;
    let target = match file.1 {
        true => app.content_url(&file.0),
        false => {
            let v = std::fs::metadata(app.cfg.content_path().join(&rel)).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            format!("{}?f={}&v={v}", app.admin_url("css-rtl"), crate::util::url_encode(&rel))
        }
    };
    Some(tag.replacen(&href, &crate::util::esc_attr(&target), 1))
}

/// For a stylesheet under rp-content (`plugins/x/a.css`): (path to use, whether it's the plugin's
/// own `-rtl.css`). Only `.css` files of plugins and themes, inside the content folder, no links.
pub fn rtl_css_file(app: &App, rel: &str) -> Option<(String, bool)> {
    let rel = rel.trim_start_matches('/');
    if !(rel.starts_with("plugins/") || rel.starts_with("themes/")) || !rel.ends_with(".css") || rel.ends_with("-rtl.css") || rel.split('/').any(|s| s.is_empty() || s == ".." || s.starts_with('.')) {
        return None;
    }
    let root = app.cfg.content_path();
    let full = root.join(rel);
    let safe = |p: &Path| p.is_file() && p.ancestors().take_while(|a| *a != root).all(|a| std::fs::symlink_metadata(a).is_ok_and(|m| !m.file_type().is_symlink()));
    if !safe(&full) {
        return None;
    }
    let own = format!("{}-rtl.css", rel.trim_end_matches(".css"));
    Some(if safe(&root.join(&own)) { (own, true) } else { (rel.to_string(), false) })
}

/// The body of `/rp-admin/css-rtl?f=…`: the stylesheet mirrored (cached while it is unchanged).
pub fn rtl_css_body(app: &App, rel: &str) -> Option<Arc<String>> {
    let (path, own) = rtl_css_file(app, rel)?;
    if own {
        return None;
    }
    let css = std::fs::read_to_string(app.cfg.content_path().join(&path)).ok().filter(|c| c.len() <= 4 << 20)?;
    Some(mirror_cached(&css))
}

/// A stylesheet mirrored, kept for the next page (the admin's own is the same on every page).
fn mirror_cached(css: &str) -> Arc<String> {
    static CACHE: std::sync::LazyLock<parking_lot::Mutex<HashMap<String, Arc<String>>>> = std::sync::LazyLock::new(Default::default);
    if let Some(m) = CACHE.lock().get(css) {
        return m.clone();
    }
    let m = Arc::new(mirror_css(css));
    let mut cache = CACHE.lock();
    if cache.len() > 64 {
        cache.clear();
    }
    cache.insert(css.to_string(), m.clone());
    m
}

/// The admin's translations for text added after the page loaded (chat, AJAX screens), as a
/// script the browser caches: its address carries the dictionary's fingerprint.
pub fn admin_script(app: &App, locale: &str) -> String {
    let d = dict(app, CORE, locale);
    if d.is_empty() {
        return String::new();
    }
    let (hash, _) = admin_script_body(app, locale);
    format!("<script src=\"{}?l={}&amp;v={hash}\" defer></script>", crate::util::esc_attr(&app.admin_url("js/i18n.js")), lang_attr(locale))
}

/// The script's text and its fingerprint (for `/rp-admin/js/i18n.js`).
pub fn admin_script_body(app: &App, locale: &str) -> (String, Arc<String>) {
    static BUILT: std::sync::LazyLock<parking_lot::Mutex<HashMap<String, (usize, String, Arc<String>)>>> = std::sync::LazyLock::new(Default::default);
    let d = dict(app, CORE, locale);
    let id = Arc::as_ptr(&d) as usize;
    if let Some((i, h, b)) = BUILT.lock().get(locale) {
        if *i == id {
            return (h.clone(), b.clone());
        }
    }
    let pats: Vec<Value> = d.patterns.iter().map(|(re, t)| json!([re.as_str(), t])).collect();
    // `<` written as \u003c, so nothing in a translation can end or confuse the script.
    let data = json!({"exact": d.to_json(), "patterns": pats}).to_string().replace('<', "\\u003c").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029");
    let body = format!(
        r#"(function(){{var D={data},P=D.patterns.map(function(p){{return [new RegExp(p[0]),p[1]]}});
function tr(s){{var k=s.trim();if(!k)return null;if(Object.prototype.hasOwnProperty.call(D.exact,k)){{var v=D.exact[k];return s.replace(k,function(){{return v}})}}for(var i=0;i<P.length;i++){{var m=k.match(P[i][0]);if(m){{var n=0,out=P[i][1].replace(/%(?:(\d)\$)?[sd]/g,function(_,p){{return m[p?+p:++n]||''}});return s.replace(k,function(){{return out}})}}}}return null}}
var SKIP='[contenteditable],script,style,textarea,pre,code,[data-no-i18n],input,select';
function walk(root){{if(!root)return;if(root.nodeType===3){{var p=root.parentElement;if(!p||p.closest(SKIP))return;var t=tr(root.nodeValue);if(t!==null&&t!==root.nodeValue)root.nodeValue=t;return}}if(root.nodeType!==1||root.closest(SKIP))return;['placeholder','title','aria-label','alt'].forEach(function(a){{var v=root.getAttribute&&root.getAttribute(a);if(v){{var t=tr(v);if(t!==null&&t!==v)root.setAttribute(a,t)}}}});for(var c=root.firstChild;c;c=c.nextSibling)walk(c)}}
new MutationObserver(function(ms){{ms.forEach(function(m){{if(m.type==='characterData')walk(m.target);else m.addedNodes.forEach(walk)}})}}).observe(document.documentElement,{{childList:true,subtree:true,characterData:true}});
}})();"#
    );
    let hash = crate::util::sha256_hex(body.as_bytes())[..10].to_string();
    let body = Arc::new(body);
    BUILT.lock().insert(locale.to_string(), (id, hash.clone(), body.clone()));
    (hash, body)
}

// ------------------------------------------------------------------ mirroring CSS

/// A stylesheet for right-to-left pages: left and right swapped in every declaration (margins,
/// padding, borders, positions, floats, text alignment, four-value shorthands, corner radii).
/// Selectors are left alone.
pub fn mirror_css(css: &str) -> String {
    static DECL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?P<prop>[-a-zA-Z]+)(?P<sep>\s*:\s*)(?P<val>[^;{}]*)(?P<end>[;}])").unwrap());
    DECL.replace_all(css, |c: &regex::Captures| {
        let (prop, val) = mirror_one(&c["prop"], &c["val"]);
        format!("{prop}{}{val}{}", &c["sep"], &c["end"])
    })
    .into_owned()
}

/// `style="…"` contents mirrored.
pub fn mirror_declarations(style: &str) -> String {
    let m = mirror_css(&format!("{style};"));
    m.strip_suffix(';').unwrap_or(&m).to_string()
}

fn swap_words(s: &str) -> String {
    static LR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\b(left|right|ltr|rtl)\b").unwrap());
    LR.replace_all(s, |c: &regex::Captures| {
        match &c[1] {
            "left" => "right",
            "right" => "left",
            "ltr" => "rtl",
            _ => "ltr",
        }
        .to_string()
    })
    .into_owned()
}

fn mirror_one(prop: &str, val: &str) -> (String, String) {
    let p = prop.to_ascii_lowercase();
    // Variables and the direction property itself stay as written.
    if p.starts_with("--") || p == "direction" || p == "unicode-bidi" {
        return (prop.to_string(), val.to_string());
    }
    let new_prop = swap_words(prop);
    let important = val.trim_end().ends_with("!important");
    let core = val.trim_end().trim_end_matches("!important").trim_end();
    let parts: Vec<&str> = split_values(core);
    let new_val = match p.as_str() {
        "margin" | "padding" | "border-width" | "border-style" | "border-color" | "inset" if parts.len() == 4 => format!("{} {} {} {}", parts[0], parts[3], parts[2], parts[1]),
        "border-radius" if parts.len() == 4 && !core.contains('/') => format!("{} {} {} {}", parts[1], parts[0], parts[3], parts[2]),
        "border-radius" if parts.len() == 3 && !core.contains('/') => format!("{} {} {} {}", parts[1], parts[0], parts[1], parts[2]),
        "border-radius" if parts.len() == 2 && !core.contains('/') => format!("{} {}", parts[1], parts[0]),
        "float"
        | "clear"
        | "text-align"
        | "left"
        | "right"
        | "background-position"
        | "background-position-x"
        | "transform-origin"
        | "caption-side"
        | "justify-content"
        | "justify-self"
        | "justify-items" => swap_words(core),
        "transition" | "transition-property" | "will-change" => swap_words(core),
        // Horizontal moves go the other way: `left:50%;transform:translateX(-50%)` stays centred.
        "transform" | "translate" => flip_translate_x(core, p == "translate"),
        _ if new_prop != prop => core.to_string(),
        _ => core.to_string(),
    };
    let new_val = if important { format!("{new_val} !important") } else { new_val };
    // Keep the original spacing style of the value's start.
    let lead = &val[..val.len() - val.trim_start().len()];
    (new_prop, format!("{lead}{}", new_val.trim_start()))
}

/// `translateX(a)` → `translateX(-a)`, `translate(a, b)` → `translate(-a, b)` (and the `translate`
/// property's first value).
fn flip_translate_x(v: &str, property: bool) -> String {
    static FN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\b(translateX|translate3d|translate)\(\s*([^,)]+)").unwrap());
    let neg = |x: &str| -> String {
        let x = x.trim();
        if x == "0" || x.starts_with("var(") || x.starts_with("calc(") {
            x.to_string()
        } else if let Some(rest) = x.strip_prefix('-') {
            rest.to_string()
        } else {
            format!("-{x}")
        }
    };
    if property {
        let parts = split_values(v);
        return match parts.split_first() {
            Some((first, rest)) => std::iter::once(neg(first)).chain(rest.iter().map(|x| x.to_string())).collect::<Vec<_>>().join(" "),
            None => v.to_string(),
        };
    }
    FN.replace_all(v, |c: &regex::Captures| format!("{}({}", &c[1], neg(&c[2]))).into_owned()
}

/// Space-separated values, not splitting inside parentheses (`calc(1px + 2px)`).
fn split_values(v: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, None);
    for (i, ch) in v.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    out.push(&v[s..i]);
                }
                continue;
            }
            _ => {}
        }
        if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push(&v[s..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrors_css() {
        let css =
            ".a:hover{margin-left:4px;padding:1px 2px 3px 4px;float:left;text-align:right}.b{border-radius:1px 2px 3px 4px;left:0;--x:left}@media (max-width:600px){.c{border-right:1px solid red}}";
        let m = mirror_css(css);
        assert_eq!(
            m,
            ".a:hover{margin-right:4px;padding:1px 4px 3px 2px;float:right;text-align:left}.b{border-radius:2px 1px 4px 3px;right:0;--x:left}@media (max-width:600px){.c{border-left:1px solid red}}"
        );
        assert_eq!(mirror_declarations("margin-left: 8px; color: red"), "margin-right: 8px; color: red");
        assert_eq!(mirror_css(".m{left:50%;transform:translateX(-50%)}"), ".m{right:50%;transform:translateX(50%)}");
        assert_eq!(mirror_declarations("transform: translate(10px, 2px) rotate(3deg)"), "transform: translate(-10px, 2px) rotate(3deg)");
        // Class names that contain left/right are selectors, not declarations.
        assert_eq!(mirror_css(".alignleft,.float-left{color:red}"), ".alignleft,.float-left{color:red}");
    }

    #[test]
    fn translates_with_placeholders() {
        let mut d = Dict::default();
        d.exact.insert("Posts".into(), "المقالات".into());
        d.patterns.push((pattern_of("Deleted “%s” from %s.").unwrap(), "حذف %2$s: “%1$s”.".into()));
        assert_eq!(d.get("Posts").as_deref(), Some("المقالات"));
        assert_eq!(d.get("Deleted “x” from y.").as_deref(), Some("حذف y: “x”."));
        assert_eq!(translate_text(&d, "  Posts\n"), "  المقالات\n");
        assert!(is_rtl("ar") && is_rtl("he_IL") && !is_rtl("en_US"));
    }
}
