//! Content-hashed file names for theme and plugin scripts and styles, like a Vite build.
//!
//! Pages never point at `style.css` or `app.js?ver=1.2`: every address of a `.css`, `.js` or
//! `.mjs` file in a theme or plugin is rewritten to `style.3fa9c1d2e0.css`, where the hash comes
//! from the file's content. Those addresses are served with a one-year `immutable` cache, so
//! browsers and CDNs never ask again, and a changed file gets a new name the moment it changes:
//! no stale styles, no version numbers to bump, nothing to build. Nothing is written to disk; the
//! hashed name is served from the file itself.
//!
//! An old hash (a page cached somewhere before the file changed) still gets the current file, but
//! only with a short cache, so it can't pin an old copy.

use crate::app::App;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

type Stamp = (SystemTime, u64);
static HASHES: LazyLock<parking_lot::Mutex<HashMap<PathBuf, (Stamp, String)>>> = LazyLock::new(Default::default);

const LEN: usize = 10;

/// A content address with escaped slashes, as templates print it in attributes.
static ESC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(?:https?:&#x2f;&#x2f;[^"'\s<>&]*)?&#x2f;(?:rp|wp)-content&#x2f;[^"'\s<>]*"#).unwrap());

/// The content hash of a file (cached until it changes).
/// Forget every file's hash (they are worked out again on use).
pub fn forget() {
    HASHES.lock().clear();
}

pub fn hash(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let stamp = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
    if let Some((s, h)) = HASHES.lock().get(path) {
        if *s == stamp {
            return Some(h.clone());
        }
    }
    let data = std::fs::read(path).ok()?;
    let h = hex::encode(Sha256::digest(&data))[..LEN].to_string();
    let mut c = HASHES.lock();
    if c.len() > 2000 {
        c.clear();
    }
    c.insert(path.to_path_buf(), (stamp, h.clone()));
    Some(h)
}

/// `themes/x/style.3fa9c1d2e0.css` → (`themes/x/style.css`, `3fa9c1d2e0`).
pub fn split(rel: &str) -> Option<(String, String)> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.+)\.([0-9a-f]{10})\.(css|js|mjs)$").unwrap());
    let c = RE.captures(rel)?;
    Some((format!("{}.{}", &c[1], &c[3]), c[2].to_string()))
}

/// Rewrite theme and plugin script and style addresses in a page to their hashed names.
pub fn rewrite(app: &App, html: &str) -> String {
    // Templates escape "/" in attributes ({{ stylesheet_url }} → http:&#x2f;&#x2f;…); content
    // addresses are plain again first ("/" never needs escaping in HTML).
    let unescaped;
    let html = if html.contains("&#x2f;") {
        unescaped = ESC.replace_all(html, |c: &regex::Captures| c[0].replace("&#x2f;", "/").replace("&#X2F;", "/")).into_owned();
        unescaped.as_str()
    } else {
        html
    };
    if !html.contains("/rp-content/") && !html.contains("/wp-content/") {
        return html.to_string();
    }
    // This site's content address, absolute or from the root; other sites and CDNs are left alone.
    let base = app.content_url("");
    let base = base.trim_end_matches('/');
    let path_base = url_path(base);
    static CACHE: LazyLock<parking_lot::Mutex<Option<(String, Regex)>>> = LazyLock::new(Default::default);
    let re = {
        let mut c = CACHE.lock();
        match c.as_ref() {
            Some((b, re)) if b == base => re.clone(),
            _ => {
                let mut prefixes = vec![regex::escape(base)];
                if path_base != base {
                    prefixes.push(regex::escape(&path_base));
                }
                let re = Regex::new(&format!(r#"(?:{})/((?:themes|plugins)/[A-Za-z0-9._~/-]+?\.(?:css|js|mjs))(?:\?(?:ver|v)=[A-Za-z0-9._-]*)?(["'\s)>])"#, prefixes.join("|"))).unwrap();
                *c = Some((base.to_string(), re.clone()));
                re
            }
        }
    };
    let root = app.cfg.content_path();
    re.replace_all(html, |c: &regex::Captures| {
        let whole = &c[0];
        let rel = &c[1];
        let end = &c[2];
        if rel.contains("..") || split(rel).is_some() {
            return whole.to_string();
        }
        match hash(&root.join(rel)) {
            Some(h) => {
                let (stem, ext) = rel.rsplit_once('.').unwrap_or((rel, ""));
                let prefix = &whole[..whole.find(rel).unwrap_or(0)];
                format!("{prefix}{stem}.{h}.{ext}{end}")
            }
            None => whole.to_string(),
        }
    })
    .into_owned()
}

/// The path part of an address (`https://x.com/rp-content` → `/rp-content`).
fn url_path(u: &str) -> String {
    match u.split_once("://") {
        Some((_, rest)) => rest.find('/').map(|i| rest[i..].to_string()).unwrap_or_default(),
        None => u.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_hashed_names() {
        assert_eq!(split("themes/t/css/app.0123456789.css"), Some(("themes/t/css/app.css".into(), "0123456789".into())));
        assert_eq!(split("plugins/p/a/b.min.abcdefabcd.js"), Some(("plugins/p/a/b.min.js".into(), "abcdefabcd".into())));
        assert_eq!(split("themes/t/style.css"), None);
        assert_eq!(split("themes/t/x.ABCDEF0123.css"), None);
        assert_eq!(url_path("https://x.com/rp-content"), "/rp-content");
    }
    #[test]
    fn unescapes_template_addresses() {
        let h = r#"<link href="http:&#x2f;&#x2f;a.b:1&#x2f;rp-content&#x2f;themes&#x2f;t&#x2f;style.css"><p>1&#x2f;2</p>"#;
        let out = ESC.replace_all(h, |c: &regex::Captures| c[0].replace("&#x2f;", "/")).into_owned();
        assert_eq!(out, r#"<link href="http://a.b:1/rp-content/themes/t/style.css"><p>1&#x2f;2</p>"#);
    }
}
