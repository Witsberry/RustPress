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
    if is_rtl(locale) { "rtl" } else { "ltr" }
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

/// Folders language packs live in: active plugins', the active theme's (and its parent's), and
/// `rp-content/languages`.
fn pack_dirs(app: &App) -> Vec<PathBuf> {
    let mut dirs = vec![app.cfg.content_path().join("languages")];
    for slug in app.plugins.active_list_slugs() {
        dirs.push(app.cfg.plugins_dir().join(&slug).join("languages"));
    }
    for t in [app.opt("stylesheet"), app.opt("template")] {
        if !t.is_empty() {
            dirs.push(app.cfg.themes_dir().join(&t).join("languages"));
        }
    }
    dirs.retain(|d| d.is_dir());
    dirs.dedup();
    dirs
}

/// Every pack file: (domain, locale, path).
fn pack_files(app: &App) -> Vec<(String, String, PathBuf)> {
    let mut out = Vec::new();
    for d in pack_dirs(app) {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(stem) = name.strip_suffix(".json") else { continue };
            // <domain>-<locale>: the locale is the part after the last dash.
            let Some((domain, locale)) = stem.rsplit_once('-') else { continue };
            if let Some(locale) = clean(locale) {
                if !domain.is_empty() {
                    out.push((domain.to_string(), locale, e.path()));
                }
            }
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
    let mut s: Vec<_> = pack_files(app).into_iter().map(|(_, _, p)| {
        let t = std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        (p, t)
    }).collect();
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
        match pattern_of(&k) {
            Some(re) => into.patterns.push((re, v.to_string())),
            None => {
                into.exact.insert(k, v.to_string());
            }
        }
    }
}

/// The translations of `domain` into `locale` (`ar_SA` falls back to `ar` files). Empty for
/// English or without a pack. Files are looked at again every few seconds.
pub fn dict(app: &App, domain: &str, locale: &str) -> Arc<Dict> {
    if locale.starts_with("en_US") || locale == "en" {
        return Arc::new(Dict::default());
    }
    let mut cache = CACHE.lock();
    let fresh = cache.as_ref().is_some_and(|c| c.checked.elapsed() < std::time::Duration::from_secs(5));
    if !fresh {
        let s = stamp(app);
        match cache.as_mut() {
            Some(c) if c.stamp == s => c.checked = std::time::Instant::now(),
            _ => *cache = Some(Cache { stamp: s, checked: std::time::Instant::now(), dicts: HashMap::new() }),
        }
    }
    let c = cache.as_mut().expect("cache");
    let key = (domain.to_string(), locale.to_string());
    if let Some(d) = c.dicts.get(&key) {
        return d.clone();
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
    if c.dicts.len() > 200 {
        c.dicts.clear();
    }
    c.dicts.insert(key, d.clone());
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

/// An admin page in the user's language: `<html lang dir>`, the text between tags and the
/// placeholder, title, aria-label, alt and button labels translated, and for right-to-left
/// languages every inline style mirrored. Scripts, styles, code and text areas are left alone.
pub fn localize_admin_html(app: &App, html: &str, locale: &str) -> String {
    let rtl = is_rtl(locale);
    let d = dict(app, CORE, locale);
    if !rtl && d.is_empty() && locale == "en_US" {
        return html.to_string();
    }
    static ATTR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\s(placeholder|title|aria-label|alt|value|style)="([^"]*)""#).unwrap());
    let mut out = String::with_capacity(html.len() + 64);
    let mut i = 0;
    let bytes = html.as_bytes();
    let mut skip_until: Option<&str> = None;
    while i < html.len() {
        if bytes[i] == b'<' {
            let end = html[i..].find('>').map(|e| i + e + 1).unwrap_or(html.len());
            let tag = &html[i..end];
            let lower = tag.to_ascii_lowercase();
            if let Some(close) = skip_until {
                if lower.starts_with(close) {
                    skip_until = None;
                }
                out.push_str(tag);
                i = end;
                continue;
            }
            for (open, close) in [("<script", "</script"), ("<style", "</style"), ("<textarea", "</textarea"), ("<pre", "</pre"), ("<code", "</code")] {
                if lower.starts_with(open) && !lower.ends_with("/>") {
                    skip_until = Some(close);
                }
            }
            let tag = if lower.starts_with("<html") {
                let rest = tag.trim_start_matches("<html").trim_start_matches("<HTML");
                let rest = regex::Regex::new(r#"\s(lang|dir)="[^"]*""#).unwrap().replace_all(rest, "").into_owned();
                format!("<html lang=\"{}\" dir=\"{}\"{rest}", lang_attr(locale), dir(locale))
            } else if lower.starts_with("</") || lower.starts_with("<!") {
                tag.to_string()
            } else {
                let is_button = lower.starts_with("<input") && (lower.contains("type=\"submit\"") || lower.contains("type=\"button\""));
                ATTR.replace_all(tag, |c: &regex::Captures| {
                    let (name, val) = (&c[1], &c[2]);
                    let new = match name {
                        "style" if rtl => mirror_declarations(val),
                        "style" => val.to_string(),
                        "value" if !is_button => val.to_string(),
                        _ => translate_text_in(&d, val, Some(locale)),
                    };
                    format!(" {name}=\"{new}\"")
                })
                .into_owned()
            };
            out.push_str(&tag);
            i = end;
        } else {
            let end = html[i..].find('<').map(|e| i + e).unwrap_or(html.len());
            let text = &html[i..end];
            if skip_until.is_some() || locale.starts_with("en") {
                out.push_str(text);
            } else {
                out.push_str(&translate_text_in(&d, text, Some(locale)));
            }
            i = end;
        }
    }
    out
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

/// Admin text shown in a language without a translation for it yet (from pages people viewed),
/// for agents filling in a language pack. Words only, not numbers, dates or symbols alone.
static MISSING: std::sync::LazyLock<parking_lot::Mutex<HashMap<String, std::collections::BTreeSet<String>>>> = std::sync::LazyLock::new(Default::default);

fn note_missing(locale: &str, text: &str) {
    if text.len() > 300 || text.chars().filter(|c| c.is_alphabetic()).count() < 2 || !text.is_ascii() {
        return;
    }
    let mut m = MISSING.lock();
    let set = m.entry(locale.to_string()).or_default();
    if set.len() < 5000 {
        set.insert(text.to_string());
    }
}

/// Admin text seen untranslated in `locale` since the server started.
pub fn missing(locale: &str) -> Vec<String> {
    MISSING.lock().get(locale).map(|s| s.iter().cloned().collect()).unwrap_or_default()
}

/// An admin or sign-in response in `locale`: HTML pages are translated, mirrored for right-to-left
/// languages (every `<style>` block and inline style), and get the script that translates text
/// added later. Other responses pass through.
pub fn localize_resp(app: &App, mut r: crate::http::Resp, locale: &str) -> crate::http::Resp {
    let html = r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.starts_with("text/html"));
    if !html || (locale == "en_US" && !is_rtl(locale)) {
        return r;
    }
    let Ok(body) = String::from_utf8(std::mem::take(&mut r.body)) else { return r };
    let body = if is_rtl(locale) { mirror_style_blocks(&body) } else { body };
    let mut body = localize_admin_html(app, &body, locale);
    let script = admin_script(app, locale);
    if !script.is_empty() {
        match body.rfind("</body>") {
            Some(i) => body.insert_str(i, &script),
            None => body.push_str(&script),
        }
    }
    r.body = body.into_bytes();
    r
}

/// Every `<style>` block of a page mirrored (the admin's stylesheet is cached once mirrored).
fn mirror_style_blocks(html: &str) -> String {
    static BLOCK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?s)(<style[^>]*>)(.*?)(</style>)").unwrap());
    static CACHE: std::sync::LazyLock<parking_lot::Mutex<HashMap<u64, Arc<String>>>> = std::sync::LazyLock::new(Default::default);
    BLOCK.replace_all(html, |c: &regex::Captures| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        c[2].hash(&mut h);
        let key = h.finish();
        let cached = CACHE.lock().get(&key).cloned();
        let m = match cached {
            Some(m) => m,
            None => {
                let m = Arc::new(mirror_css(&c[2]));
                let mut cache = CACHE.lock();
                if cache.len() > 64 {
                    cache.clear();
                }
                cache.insert(key, m.clone());
                m
            }
        };
        format!("{}{}{}", &c[1], m, &c[3])
    })
    .into_owned()
}

/// The admin's script for text added after the page loaded (chat, AJAX screens): the same
/// translations, applied to new text as it appears.
pub fn admin_script(app: &App, locale: &str) -> String {
    let d = dict(app, CORE, locale);
    if d.is_empty() {
        return String::new();
    }
    let pats: Vec<Value> = d.patterns.iter().map(|(re, t)| json!([re.as_str(), t])).collect();
    let data = json!({"exact": d.to_json(), "patterns": pats}).to_string().replace("</", "<\\/");
    format!(
        r#"<script>(function(){{var D={data},P=D.patterns.map(function(p){{return [new RegExp(p[0]),p[1]]}});
function tr(s){{var k=s.trim();if(!k)return null;if(Object.prototype.hasOwnProperty.call(D.exact,k))return s.replace(k,D.exact[k]);for(var i=0;i<P.length;i++){{var m=k.match(P[i][0]);if(m){{var n=0,out=P[i][1].replace(/%(?:(\d)\$)?[sd]/g,function(_,p){{return m[p?+p:++n]||''}});return s.replace(k,out)}}}}return null}}
function walk(root){{if(!root)return;if(root.nodeType===3){{var t=tr(root.nodeValue);if(t!==null&&t!==root.nodeValue)root.nodeValue=t;return}}if(root.nodeType!==1||/^(SCRIPT|STYLE|TEXTAREA|PRE|CODE)$/.test(root.nodeName)||root.isContentEditable)return;['placeholder','title','aria-label','alt'].forEach(function(a){{var v=root.getAttribute&&root.getAttribute(a);if(v){{var t=tr(v);if(t!==null&&t!==v)root.setAttribute(a,t)}}}});for(var c=root.firstChild;c;c=c.nextSibling)walk(c)}}
new MutationObserver(function(ms){{ms.forEach(function(m){{if(m.type==='characterData')walk(m.target);else m.addedNodes.forEach(walk)}})}}).observe(document.documentElement,{{childList:true,subtree:true,characterData:true}});
}})();</script>"#
    )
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
    LR.replace_all(s, |c: &regex::Captures| match &c[1] {
        "left" => "right",
        "right" => "left",
        "ltr" => "rtl",
        _ => "ltr",
    }
    .to_string())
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
        "float" | "clear" | "text-align" | "left" | "right" | "background-position" | "background-position-x" | "transform-origin" | "caption-side" | "justify-content" | "justify-self" | "justify-items" => swap_words(core),
        "transition" | "transition-property" | "will-change" => swap_words(core),
        _ if new_prop != prop => core.to_string(),
        _ => core.to_string(),
    };
    let new_val = if important { format!("{new_val} !important") } else { new_val };
    // Keep the original spacing style of the value's start.
    let lead = &val[..val.len() - val.trim_start().len()];
    (new_prop, format!("{lead}{}", new_val.trim_start()))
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
        let css = ".a:hover{margin-left:4px;padding:1px 2px 3px 4px;float:left;text-align:right}.b{border-radius:1px 2px 3px 4px;left:0;--x:left}@media (max-width:600px){.c{border-right:1px solid red}}";
        let m = mirror_css(css);
        assert_eq!(m, ".a:hover{margin-right:4px;padding:1px 4px 3px 2px;float:right;text-align:left}.b{border-radius:2px 1px 4px 3px;right:0;--x:left}@media (max-width:600px){.c{border-left:1px solid red}}");
        assert_eq!(mirror_declarations("margin-left: 8px; color: red"), "margin-right: 8px; color: red");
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
