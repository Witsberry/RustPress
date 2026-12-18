//! Search and replace across stored content: `rp search-replace OLD NEW`, and the "links still
//! point at the old address" notice after the site address changes (Settings › General).
//!
//! One pass over each value: a replacement is never searched again, so moving `example.com` to
//! `example.com.au` can't turn into `example.com.au.au`. Addresses match only as whole addresses
//! (`https://old.com` never inside `https://old.community`), and a link already at the new address
//! is left alone (moving `a.com` to `a.com/blog` doesn't make `a.com/blog/blog`). PHP-serialized
//! values are rewritten in place with their string lengths fixed, so objects and nesting stay as
//! they are; one that can't be read is left as it is and reported.
//!
//! The tables are worked through in small batches, each read and written in one short
//! transaction, and a row is only written if it still holds what was read: a post saved meanwhile
//! is never put back.

use crate::app::App;
use crate::db::Val;
use serde_json::{json, Value};
use std::cell::Cell;

/// Address moves not yet applied to content: `[[old, new], …]` (JSON). Never rewritten itself.
pub const PENDING: &str = "rp_address_moved";

/// Rows read (and written) per transaction.
const BATCH: i64 = 500;

/// What to replace, longest first.
pub struct Replacer {
    pairs: Vec<(String, String)>,
    /// Addresses: whole matches only, and a link already at the new address is kept.
    whole: bool,
}

impl Replacer {
    /// Plain text, as given (and its JSON-escaped `\/` form).
    pub fn text(old: &str, new: &str) -> Replacer {
        let mut pairs = vec![(old.to_string(), new.to_string())];
        if old.contains('/') {
            pairs.push((old.replace('/', "\\/"), new.replace('/', "\\/")));
        }
        Replacer::new(pairs, false)
    }

    /// One site address to another, in every form content stores it: http and https, without a
    /// scheme (`//old.com`), JSON-escaped (`https:\/\/old.com`) and URL-encoded (`https%3A%2F%2F…`).
    pub fn addresses(moves: &[(String, String)]) -> Replacer {
        let mut plain = Vec::new();
        for (old, new) in moves {
            let (old, new) = (old.trim().trim_end_matches('/'), new.trim().trim_end_matches('/'));
            let (Some(old_rest), Some(new_rest)) = (strip_scheme(old), strip_scheme(new)) else { continue };
            if old_rest.is_empty() || new_rest.is_empty() {
                continue;
            }
            plain.push((format!("https://{old_rest}"), new.to_string()));
            plain.push((format!("http://{old_rest}"), new.to_string()));
            plain.push((format!("//{old_rest}"), format!("//{new_rest}")));
        }
        let mut pairs = Vec::new();
        for (o, n) in plain {
            pairs.push((o.replace('/', "\\/"), n.replace('/', "\\/")));
            pairs.push((o.replace(':', "%3A").replace('/', "%2F"), n.replace(':', "%3A").replace('/', "%2F")));
            pairs.push((o, n));
        }
        Replacer::new(pairs, true)
    }

    fn new(pairs: Vec<(String, String)>, whole: bool) -> Replacer {
        let mut seen = std::collections::HashSet::new();
        let mut pairs: Vec<(String, String)> = pairs.into_iter().filter(|(o, n)| !o.is_empty() && o != n && seen.insert(o.clone())).collect();
        pairs.sort_by_key(|(o, _)| std::cmp::Reverse(o.len()));
        Replacer { pairs, whole }
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// What the database searches for first: the fewest texts that still find every row
    /// (`//old.com` also finds `https://old.com`).
    fn needles(&self) -> Vec<&str> {
        let all: Vec<&str> = self.pairs.iter().map(|(o, _)| o.as_str()).collect();
        all.iter().copied().filter(|n| !all.iter().any(|m| m != n && n.contains(m))).collect()
    }

    /// `text` with every match replaced, in one pass.
    pub fn apply(&self, text: &str) -> String {
        if !self.pairs.iter().any(|(o, _)| text.contains(o.as_str())) {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        let mut copied = 0;
        let b = text.as_bytes();
        'scan: while i < b.len() {
            for (o, n) in &self.pairs {
                if !b[i..].starts_with(o.as_bytes()) {
                    continue;
                }
                if self.whole {
                    // Already the new address (it starts with the old one): kept as it is.
                    if n.len() > o.len() && n.starts_with(o.as_str()) && b[i..].starts_with(n.as_bytes()) && ends_whole(&text[i + n.len()..]) {
                        i += n.len();
                        continue 'scan;
                    }
                    if !ends_whole(&text[i + o.len()..]) {
                        continue;
                    }
                }
                out.push_str(&text[copied..i]);
                out.push_str(n);
                i += o.len();
                copied = i;
                continue 'scan;
            }
            i += 1;
        }
        out.push_str(&text[copied..]);
        out
    }

    /// A stored value with the matches replaced: `Ok(None)` when nothing changes, `Err` when it
    /// is PHP-serialized data that can't be read (left as it is rather than broken).
    pub fn value(&self, v: &str) -> Result<Option<String>, ()> {
        if !self.pairs.iter().any(|(o, _)| v.contains(o.as_str())) {
            return Ok(None);
        }
        let new = if looks_serialized(v) { self.serialized(v).ok_or(())? } else { self.apply(v) };
        Ok((new != v).then_some(new))
    }

    /// Serialized data with the strings it holds (values, not keys) rewritten and their lengths
    /// fixed. Spaces around it are kept, as WordPress reads it with them.
    fn serialized(&self, v: &str) -> Option<String> {
        let t = v.trim();
        let lead = v.len() - v.trim_start().len();
        let mut out = String::with_capacity(v.len());
        out.push_str(&v[..lead]);
        let mut i = 0;
        walk(self, t, &mut i, &mut out, true, 0)?;
        (i == t.len()).then(|| out + &v[lead + t.len()..])
    }
}

fn strip_scheme(u: &str) -> Option<&str> {
    u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).filter(|r| !r.contains(char::is_whitespace))
}

/// What follows a match leaves it a whole address: not more of a host name, path segment or port.
fn ends_whole(rest: &str) -> bool {
    let mut c = rest.chars();
    match c.next() {
        None => true,
        Some(x) if x.is_alphanumeric() || x == '-' || x == '_' => false,
        // `old.com.au`, but not "… old.com." at the end of a sentence.
        Some('.') => !c.next().is_some_and(|y| y.is_alphanumeric()),
        // A different port: `old.com:8080`.
        Some(':') => !c.next().is_some_and(|y| y.is_ascii_digit()),
        _ => true,
    }
}

/// PHP-serialized (`a:2:{…}`, `s:5:"…";`, `O:…`, `C:…`, `S:…`, `E:…`), not JSON or text.
fn looks_serialized(v: &str) -> bool {
    let t = v.trim();
    let b = t.as_bytes();
    b.len() > 3 && b"aOsCSE".contains(&b[0]) && b[1] == b':' && b[2].is_ascii_digit() && (t.ends_with('}') || t.ends_with(';'))
}

/// One serialized value at `*i`, copied to `out`; strings rewritten when `rewrite` (values).
/// None: not data this can read (`S:` escaped strings, enums, broken lengths).
fn walk(r: &Replacer, v: &str, i: &mut usize, out: &mut String, rewrite: bool, depth: u32) -> Option<()> {
    if depth > 64 {
        return None;
    }
    let b = v.as_bytes();
    let start = *i;
    match *b.get(*i)? {
        b'N' => {
            expect(v, i, "N;")?;
            out.push_str("N;");
        }
        b'b' | b'i' | b'd' | b'r' | b'R' => {
            if b.get(*i + 1) != Some(&b':') {
                return None;
            }
            let end = *i + v[*i..].find(';')?;
            *i = end + 1;
            out.push_str(&v[start..*i]);
        }
        b's' => {
            *i += 2;
            let n = number(v, i)?;
            expect(v, i, ":\"")?;
            let s = take(v, i, n)?;
            expect(v, i, "\";")?;
            let new = if !rewrite {
                s.to_string()
            } else if looks_serialized(s) {
                // Serialized inside a string (some plugins do this): rewritten as data too; if
                // it can't be read, the whole value is left as it is.
                r.serialized(s)?
            } else {
                r.apply(s)
            };
            out.push_str(&format!("s:{}:\"{new}\";", new.len()));
        }
        b'a' => {
            *i += 2;
            let n = number(v, i)?;
            expect(v, i, ":{")?;
            out.push_str(&v[start..*i]);
            entries(r, v, i, out, n, depth)?;
        }
        b'O' => {
            // O:8:"stdClass":2:{…}: the class name kept as it is.
            *i += 2;
            let len = number(v, i)?;
            expect(v, i, ":\"")?;
            take(v, i, len)?;
            expect(v, i, "\":")?;
            let n = number(v, i)?;
            expect(v, i, ":{")?;
            out.push_str(&v[start..*i]);
            entries(r, v, i, out, n, depth)?;
        }
        b'C' => {
            // A class's own format (Serializable): copied as it is.
            *i += 2;
            let len = number(v, i)?;
            expect(v, i, ":\"")?;
            take(v, i, len)?;
            expect(v, i, "\":")?;
            let n = number(v, i)?;
            expect(v, i, ":{")?;
            let data = take(v, i, n)?;
            expect(v, i, "}")?;
            // Holding a link: can't be edited safely, so the whole value is reported instead.
            if r.pairs.iter().any(|(o, _)| data.contains(o.as_str())) {
                return None;
            }
            out.push_str(&v[start..*i]);
        }
        _ => return None,
    }
    Some(())
}

fn entries(r: &Replacer, v: &str, i: &mut usize, out: &mut String, n: usize, depth: u32) -> Option<()> {
    for _ in 0..n {
        walk(r, v, i, out, false, depth + 1)?;
        walk(r, v, i, out, true, depth + 1)?;
    }
    expect(v, i, "}")?;
    out.push('}');
    Some(())
}

/// The next `n` bytes (whole characters), or None past the end.
fn take<'a>(v: &'a str, i: &mut usize, n: usize) -> Option<&'a str> {
    let end = i.checked_add(n)?;
    let s = v.get(*i..end)?;
    *i = end;
    Some(s)
}

fn expect(v: &str, i: &mut usize, s: &str) -> Option<()> {
    v[*i..].starts_with(s).then(|| *i += s.len())
}

fn number(v: &str, i: &mut usize) -> Option<usize> {
    let digits = v[*i..].bytes().take_while(u8::is_ascii_digit).count();
    let n = v.get(*i..*i + digits)?.parse().ok()?;
    *i += digits;
    Some(n)
}

// ------------------------------------------------------------------ the database

/// What changed (or would), per place.
#[derive(Default, Debug)]
pub struct Report {
    pub counts: Vec<(&'static str, usize)>,
    /// Serialized values that couldn't be read, left as they were: "where id".
    pub skipped: Vec<String>,
    /// Rows changed by someone else while this ran: left with their new content.
    pub changed_meanwhile: usize,
}

impl Report {
    #[cfg(test)]
    pub fn total(&self) -> usize {
        self.counts.iter().map(|(_, n)| n).sum()
    }

    pub fn summary(&self) -> String {
        let parts: Vec<String> = self.counts.iter().filter(|(_, n)| *n > 0).map(|(w, n)| format!("{w}: {n}")).collect();
        if parts.is_empty() {
            "nothing".into()
        } else {
            parts.join(", ")
        }
    }
}

/// (label, table, key column, text columns, serialized/JSON values?). guid stays: it's an ID, not a link.
const PLACES: &[(&str, &str, &str, &[&str], bool)] = &[
    ("posts", "posts", "ID", &["post_content", "post_excerpt", "post_content_filtered"], false),
    ("post meta", "postmeta", "meta_id", &["meta_value"], true),
    ("terms", "term_taxonomy", "term_taxonomy_id", &["description"], false),
    ("term meta", "termmeta", "meta_id", &["meta_value"], true),
    ("comments", "comments", "comment_ID", &["comment_content", "comment_author_url"], false),
    ("comment meta", "commentmeta", "meta_id", &["meta_value"], true),
    ("users", "users", "ID", &["user_url"], false),
    ("user meta", "usermeta", "umeta_id", &["meta_value"], true),
    ("settings", "options", "option_name", &["option_value"], true),
];

/// Settings never rewritten: the site's own addresses (set on purpose, and moving them would
/// move the admin and sign-in), headless mode's saved address, keys and other secrets.
fn kept_option(name: &str) -> bool {
    name == "siteurl" || name == "home" || name == PENDING || crate::plugins::permissions::secret_option(name)
}

/// Replace across the site's tables (posts, meta, terms, comments, users, settings). `dry`:
/// count only. Plugins' own tables aren't touched.
pub fn run(app: &App, r: &Replacer, dry: bool) -> Result<Report, String> {
    if r.is_empty() {
        return Ok(Report::default());
    }
    if !dry && app.read_only() {
        return Err(crate::db::READ_ONLY_ERROR.into());
    }
    let patterns: Vec<Val> = r.needles().iter().map(|n| Val::Text(format!("%{}%", crate::dbtools::like_escape(n)))).collect();
    let mut report = Report::default();
    let mut wrote = false;
    for (label, table, key, cols, structured) in PLACES {
        if !app.db.table_exists(table) {
            continue;
        }
        let text_key = *key == "option_name";
        // `ESCAPE '!'`: the same on SQLite, MySQL and PostgreSQL (a backslash isn't). ?1 is the
        // batch's starting key, the patterns follow.
        let any = cols.iter().flat_map(|c| (2..patterns.len() + 2).map(move |n| format!("{c} LIKE ?{n} ESCAPE '!'"))).collect::<Vec<_>>().join(" OR ");
        let skip = if text_key {
            format!(" AND option_name NOT LIKE '!_transient!_%' ESCAPE '!' AND option_name NOT LIKE '!_site!_transient!_%' ESCAPE '!' AND option_name <> '{PENDING}'")
        } else {
            String::new()
        };
        let select = format!("SELECT {key}, {} FROM {{{table}}} WHERE {key} > ?1{skip} AND ({any}) ORDER BY {key} LIMIT {BATCH}", cols.join(", "));
        let mut after = if text_key { Val::Text(String::new()) } else { Val::Int(i64::MIN) };
        let mut n = 0;
        loop {
            let mut params = vec![after.clone()];
            params.extend(patterns.iter().cloned());
            // One batch: read and written together, so the write lock is held briefly.
            let batch = |report: &mut Report| -> Result<(usize, Option<Val>, usize), String> {
                let rows = app.db.try_rows(&select, &params)?;
                let mut last = None;
                let mut changed = 0;
                let count = rows.len();
                for row in rows {
                    let id = if text_key { Val::Text(row.str(0)) } else { Val::Int(row.i64(0)) };
                    last = Some(id.clone());
                    if text_key && kept_option(&row.str(0)) {
                        continue;
                    }
                    let (mut sets, mut wheres, mut vals) = (Vec::new(), Vec::new(), Vec::new());
                    for (k, col) in cols.iter().enumerate() {
                        let old = row.str(k + 1);
                        let new = if *structured {
                            r.value(&old).unwrap_or_else(|()| {
                                report.skipped.push(format!("{label} {}", row.str(0)));
                                None
                            })
                        } else {
                            Some(r.apply(&old)).filter(|v| *v != old)
                        };
                        if let Some(v) = new {
                            sets.push((col, v));
                            wheres.push((col, old));
                        }
                    }
                    if sets.is_empty() {
                        continue;
                    }
                    if dry {
                        changed += 1;
                        continue;
                    }
                    // Written only if it still holds what was read.
                    let mut q = format!("UPDATE {{{table}}} SET ");
                    for (j, (col, v)) in sets.into_iter().enumerate() {
                        vals.push(Val::Text(v));
                        q.push_str(&format!("{}{col}=?{}", if j > 0 { ", " } else { "" }, vals.len()));
                    }
                    vals.push(id);
                    q.push_str(&format!(" WHERE {key}=?{}", vals.len()));
                    for (col, old) in wheres {
                        vals.push(Val::Text(old));
                        q.push_str(&format!(" AND {col}=?{}", vals.len()));
                    }
                    if app.db.execute(&q, &vals)? > 0 {
                        changed += 1;
                    } else {
                        report.changed_meanwhile += 1;
                    }
                }
                Ok((count, last, changed))
            };
            let (count, last, changed) = if dry { batch(&mut report)? } else { app.db.transaction(|| batch(&mut report))? };
            n += changed;
            wrote |= changed > 0 && !dry;
            match last {
                Some(l) if count as i64 == BATCH => after = l,
                _ => break,
            }
        }
        report.counts.push((label, n));
    }
    if wrote {
        app.reload_options();
        crate::cache::flush_objects();
        crate::pagecache::content_changed_by("links updated by search and replace");
    }
    Ok(report)
}

// ------------------------------------------------------------------ the site address moved

thread_local! {
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// Run `f` without remembering an address change it makes (headless mode points `home` at the
/// front end on purpose: content must keep its links here).
pub fn quietly<T>(f: impl FnOnce() -> T) -> T {
    let was = QUIET.with(|q| q.replace(true));
    let out = f();
    QUIET.with(|q| q.set(was));
    out
}

/// `https://host:port` of an address, lower-cased.
fn origin(u: &str) -> Option<String> {
    let rest = strip_scheme(u)?;
    let scheme = if u.starts_with("https://") { "https" } else { "http" };
    Some(format!("{scheme}://{}", rest.split('/').next().unwrap_or("").to_ascii_lowercase()))
}

/// The site address (`siteurl` or `home`, named by `option`) changed: remember it, so Settings ›
/// General can offer to update links in content. Only a move of the whole site counts:
/// - to another scheme, host or port (a new folder on the same host, like software in its own
///   folder, isn't where content moved);
/// - `home` only when it ends up with the software (`siteurl`): a home elsewhere on purpose
///   (another host, headless mode) leaves the content's links and files where they are.
///
/// Moves chain (A→B then B→C is A→C); for one old address, the first new one is kept.
pub fn address_changed(app: &App, option: &str, old: &str, new: &str) {
    if QUIET.with(Cell::get) {
        return;
    }
    let (old, new) = (old.trim().trim_end_matches('/'), new.trim().trim_end_matches('/'));
    let (Some(o), Some(n)) = (origin(old), origin(new)) else { return };
    if o == n || o.ends_with("://") || n.ends_with("://") {
        return;
    }
    if option == "home" && origin(&app.opt("siteurl")).as_deref() != Some(n.as_str()) {
        return;
    }
    let mut moves = pending(app);
    for m in moves.iter_mut() {
        if m.1 == old {
            m.1 = new.to_string();
        }
    }
    if !moves.iter().any(|(o, _)| o == old) {
        moves.push((old.to_string(), new.to_string()));
    }
    moves.retain(|(o, n)| origin(o) != origin(n));
    let keep = moves.len().saturating_sub(6);
    moves.drain(..keep);
    save(app, &moves);
}

/// Moves waiting: (old, new).
pub fn pending(app: &App) -> Vec<(String, String)> {
    let v: Value = serde_json::from_str(&app.opt(PENDING)).unwrap_or(Value::Null);
    v.as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string()))).collect()
}

fn save(app: &App, moves: &[(String, String)]) {
    if moves.is_empty() {
        app.delete_option(PENDING);
    } else {
        app.update_option(PENDING, &json!(moves).to_string());
    }
}

/// Forget the waiting moves (applied or dismissed).
pub fn clear_pending(app: &App) {
    save(app, &[]);
}

/// Forget one waiting move, done by hand (`rp search-replace OLD NEW`).
pub fn forget(app: &App, old: &str, new: &str) {
    let (old, new) = (old.trim().trim_end_matches('/'), new.trim().trim_end_matches('/'));
    let mut moves = pending(app);
    let before = moves.len();
    moves.retain(|(o, n)| !(o == old && n == new));
    if moves.len() != before {
        save(app, &moves);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(o: &str, n: &str) -> Replacer {
        Replacer::addresses(&[(o.into(), n.into())])
    }

    #[test]
    fn addresses_in_every_form() {
        let r = addr("https://old.com", "https://new.org");
        assert_eq!(r.apply(r#"<a href="https://old.com/x">"#), r#"<a href="https://new.org/x">"#);
        assert_eq!(r.apply("http://old.com/y"), "https://new.org/y");
        assert_eq!(r.apply(r#"<img src="//old.com/a.jpg">"#), r#"<img src="//new.org/a.jpg">"#);
        assert_eq!(r.apply(r#"{"url":"https:\/\/old.com\/a.jpg"}"#), r#"{"url":"https:\/\/new.org\/a.jpg"}"#);
        assert_eq!(r.apply("share?u=https%3A%2F%2Fold.com%2Fp"), "share?u=https%3A%2F%2Fnew.org%2Fp");
        assert_eq!(r.apply("Visit https://old.com."), "Visit https://new.org.");
        // The database searches for the fewest texts that still find every form.
        assert_eq!(r.needles().len(), 3, "{:?}", r.needles());
    }

    #[test]
    fn whole_addresses_only() {
        let r = addr("https://old.com", "https://new.org");
        for s in ["https://old.community/", "https://old.com.au/", "https://old.com-shop.net", "https://old.com:8080/", "https://sub.old.com/"] {
            assert_eq!(r.apply(s), s);
        }
        let r = addr("https://old.com/blog", "https://new.org");
        assert_eq!(r.apply("https://old.com/blogging https://old.com/blog/a"), "https://old.com/blogging https://new.org/a");
    }

    #[test]
    fn never_replaces_twice() {
        // The new address holds the old one.
        let r = addr("https://example.com", "https://example.com.au");
        assert_eq!(r.apply("https://example.com/a //example.com/b"), "https://example.com.au/a //example.com.au/b");
        // A move into a folder: links already there stay, run once or twice.
        let r = addr("https://a.com", "https://a.com/blog");
        let once = r.apply("https://a.com/x https://a.com/blog/y https:\\/\\/a.com\\/blog\\/z");
        assert_eq!(once, "https://a.com/blog/x https://a.com/blog/y https:\\/\\/a.com\\/blog\\/z");
        assert_eq!(r.apply(&once), once);
        // Plain text is replaced as WP-CLI does.
        let r = Replacer::text("a", "aa");
        assert_eq!(r.apply("aXa"), "aaXaa");
    }

    #[test]
    fn serialized_lengths_fixed_objects_kept() {
        let r = addr("http://old.com", "https://new.example.org");
        let v = r#"a:2:{s:3:"url";s:18:"http://old.com/a/b";s:3:"obj";O:8:"stdClass":1:{s:3:"img";s:20:"http://old.com/x.jpg";}}"#;
        let new = r.value(v).unwrap().unwrap();
        assert_eq!(new, r#"a:2:{s:3:"url";s:27:"https://new.example.org/a/b";s:3:"obj";O:8:"stdClass":1:{s:3:"img";s:29:"https://new.example.org/x.jpg";}}"#);
        // Nested serialized text inside a string.
        let inner = r#"a:1:{i:0;s:14:"http://old.com";}"#;
        let outer = format!(r#"a:1:{{s:1:"k";s:{}:"{inner}";}}"#, inner.len());
        let new = r.value(&outer).unwrap().unwrap();
        let inner2 = r#"a:1:{i:0;s:23:"https://new.example.org";}"#;
        assert_eq!(new, format!(r#"a:1:{{s:1:"k";s:{}:"{inner2}";}}"#, inner2.len()));
        assert_eq!(crate::util::maybe_unserialize(&new)["k"], inner2);
        // Keys stay; multibyte text counts bytes.
        let v = r#"a:1:{s:14:"http://old.com";s:20:"café http://old.com";}"#;
        assert_eq!(r.value(v).unwrap().unwrap(), r#"a:1:{s:14:"http://old.com";s:29:"café https://new.example.org";}"#);
        // Spaces around it are kept.
        assert_eq!(r.value(" a:1:{i:0;s:14:\"http://old.com\";}\n").unwrap().unwrap(), " a:1:{i:0;s:23:\"https://new.example.org\";}\n");
        // Text that only looks a little like serialized data is text.
        assert_eq!(r.value(r#"a:1:{i:0;s:22:"s: see http://old.com;";}"#).unwrap().unwrap(), r#"a:1:{i:0;s:31:"s: see https://new.example.org;";}"#);
        // Not readable: left alone and reported, never edited as text.
        for bad in [
            r#"a:1:{s:99:"http://old.com";}"#.to_string(),
            r#"C:11:"ArrayObject":21:{s:14:"http://old.com";}"#.to_string(),
            r#"a:1:{i:0;s:18446744073709551615:"http://old.com";}"#.to_string(),
            r#"S:14:"http://old.com";"#.to_string(),
            // Unreadable serialized data inside a string.
            format!(r#"a:1:{{i:0;s:22:"S:14:"http://old.com";";}}"#),
        ] {
            assert!(r.value(&bad).is_err(), "{bad}");
        }
        // Not serialized: plain text.
        assert_eq!(r.value("see http://old.com").unwrap().unwrap(), "see https://new.example.org");
        assert_eq!(r.value("nothing here").unwrap(), None);
    }

    #[test]
    fn site_tables_updated() {
        let app = crate::testsite::site("search-replace");
        let content = r#"<img src="https://old.com/wp-content/uploads/a.jpg"> https://old.community"#.to_string();
        let pid =
            app.save_post(crate::posts::PostInput { post_type: Some("page".into()), title: Some("Hi".into()), status: Some("publish".into()), content: Some(content), ..Default::default() }).unwrap();
        app.set_post_meta(pid, "_builder", r#"[{"url":"https:\/\/old.com\/p"}]"#);
        app.set_post_meta(pid, "_ser", r#"a:1:{s:3:"url";s:16:"https://old.com/";}"#);
        app.update_option("my_theme_opts", r#"a:1:{s:4:"logo";s:21:"https://old.com/l.png";}"#);
        app.update_option("_transient_zz", "https://old.com/");
        let r = addr("https://old.com", "https://new.example");
        let dry = run(&app, &r, true).unwrap();
        assert_eq!(dry.total(), 4, "{dry:?}");
        assert!(app.get_post(pid).unwrap().content.contains("old.com/wp-content"));
        let done = run(&app, &r, false).unwrap();
        assert_eq!(done.total(), 4);
        crate::reqcache::invalidate();
        let p = app.get_post(pid).unwrap();
        assert_eq!(p.content, r#"<img src="https://new.example/wp-content/uploads/a.jpg"> https://old.community"#);
        assert_eq!(app.post_meta(pid, "_builder"), r#"[{"url":"https:\/\/new.example\/p"}]"#);
        assert_eq!(crate::util::maybe_unserialize(&app.post_meta(pid, "_ser"))["url"], "https://new.example/");
        assert_eq!(crate::util::maybe_unserialize(&app.opt("my_theme_opts"))["logo"], "https://new.example/l.png");
        assert_eq!(app.opt("_transient_zz"), "https://old.com/", "transients are left to expire");
        assert_eq!(run(&app, &r, true).unwrap().total(), 0);
    }

    /// More rows than one batch: every one is reached.
    #[test]
    fn works_through_batches() {
        let app = crate::testsite::site("search-replace-batches");
        let pid = app.save_post(crate::posts::PostInput { post_type: Some("page".into()), title: Some("B".into()), status: Some("publish".into()), ..Default::default() }).unwrap();
        for k in 0..(BATCH + 20) {
            app.db.insert("INSERT INTO {postmeta} (post_id, meta_key, meta_value) VALUES (?1, ?2, ?3)", &crate::db::params![pid, format!("_k{k}"), "https://old.com/x"]).unwrap();
        }
        let r = addr("https://old.com", "https://new.example");
        assert_eq!(run(&app, &r, true).unwrap().total() as i64, BATCH + 20);
        assert_eq!(run(&app, &r, false).unwrap().total() as i64, BATCH + 20);
        assert_eq!(app.db.query_i64("SELECT COUNT(*) FROM {postmeta} WHERE meta_value='https://new.example/x'", &[]), BATCH + 20);
    }

    #[test]
    fn address_moves_remembered_and_chained() {
        let app = crate::testsite::site("address-moves");
        clear_pending(&app);
        address_changed(&app, "siteurl", "https://a.com", "https://b.com");
        address_changed(&app, "siteurl", "https://b.com/", "https://c.com");
        assert_eq!(pending(&app), vec![("https://a.com".to_string(), "https://c.com".to_string()), ("https://b.com".to_string(), "https://c.com".to_string())]);
        // Not addresses, or only a new folder on the same host: nothing remembered.
        address_changed(&app, "siteurl", "", "https://d.com");
        address_changed(&app, "siteurl", "https://c.com", "https://c.com/wp");
        assert_eq!(pending(&app).len(), 2);
        // Done by hand: that move is forgotten, the other stays.
        forget(&app, "https://b.com", "https://c.com/");
        assert_eq!(pending(&app).len(), 1);
        // Moved back to the first address: that move is gone, links to the last one move back.
        address_changed(&app, "siteurl", "https://c.com", "https://a.com");
        assert_eq!(pending(&app), vec![("https://c.com".to_string(), "https://a.com".to_string())]);
        quietly(|| address_changed(&app, "siteurl", "https://a.com", "https://e.com"));
        assert_eq!(pending(&app).len(), 1);
    }
}

#[cfg(test)]
mod screen_tests {
    use crate::posts::PostInput;

    fn form(body: String) -> crate::http::Req {
        let mut h = std::collections::HashMap::new();
        h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
        h.insert("sec-fetch-site".to_string(), "same-origin".to_string());
        h.insert("host".to_string(), "localhost".to_string());
        crate::http::Req::new("POST", "/rp-admin/options-general.php", h, body.into_bytes(), "127.0.0.1")
    }

    /// Changing the site address in Settings › General: the notice offers to count and update
    /// links to the old one, and the addresses come from the site, not the form.
    #[test]
    fn settings_offer_to_update_links_after_a_move() {
        let app = crate::testsite::site("address-links-screen");
        crate::app::set_current_user(1);
        let old = app.opt("home");
        let post = app
            .save_post(PostInput {
                post_type: Some("page".into()),
                title: Some("P".into()),
                status: Some("publish".into()),
                content: Some(format!("<a href=\"{old}/about\">About</a> https://google.com/x")),
                ..Default::default()
            })
            .unwrap();
        // Home alone on another host is on purpose: not a move.
        app.update_option("home", "https://moved.example");
        assert!(super::pending(&app).is_empty());
        app.update_option("home", &old);
        // The whole site moved (Settings saves the software address, then home).
        let old_site = app.opt("siteurl");
        app.update_option("siteurl", "https://moved.example");
        app.update_option("home", "https://moved.example");
        assert_eq!(super::pending(&app), vec![(old.trim_end_matches('/').to_string(), "https://moved.example".to_string())]);
        let get = || String::from_utf8_lossy(&crate::admin::handle(&app, &crate::http::Req::new("GET", "/rp-admin/options-general.php", Default::default(), Vec::new(), "127.0.0.1")).body).to_string();
        assert!(get().contains("may still link to the old address"));

        // A bad nonce changes nothing.
        crate::admin::handle(&app, &form("_wpnonce=x&rp_address_links=update".into()));
        crate::reqcache::invalidate();
        assert!(app.get_post(post).unwrap().content.contains(&old));

        // Counting first changes nothing.
        let n = app.create_nonce("rp-address-links", 1, &crate::app::session_token());
        let r = crate::admin::handle(&app, &form(format!("_wpnonce={n}&rp_address_links=count")));
        assert!(String::from_utf8_lossy(&r.body).contains("posts: 1"), "{}", String::from_utf8_lossy(&r.body));
        crate::reqcache::invalidate();
        assert!(app.get_post(post).unwrap().content.contains(&old));

        // Fields in the form are ignored: only the recorded move is applied.
        crate::admin::handle(&app, &form(format!("_wpnonce={n}&rp_address_links=update&old=https%3A%2F%2Fgoogle.com")));
        crate::reqcache::invalidate();
        let c = app.get_post(post).unwrap().content;
        assert_eq!(c, "<a href=\"https://moved.example/about\">About</a> https://google.com/x");
        assert!(super::pending(&app).is_empty());
        assert!(!get().contains("may still link to the old address"));
        // The addresses themselves are never rewritten (they were set on purpose).
        app.update_option("siteurl", &old_site);
        app.update_option("rp_headless", &format!("{{\"previous_home\":\"{old}\"}}"));
        let r = super::Replacer::addresses(&[(old.clone(), "https://elsewhere.example".into())]);
        super::run(&app, &r, false).unwrap();
        assert_eq!(app.opt("siteurl"), old_site);
        assert!(app.opt("rp_headless").contains(&old));
    }

    /// Headless mode points `home` at the front end on purpose: no move is recorded.
    #[test]
    fn headless_mode_is_not_a_move() {
        let app = crate::testsite::site("address-headless");
        super::clear_pending(&app);
        let mut s = crate::headless::settings(&app);
        s.frontend_url = "https://front.example".into();
        crate::headless::set_enabled(&app, &mut s, true).unwrap();
        assert!(super::pending(&app).is_empty());
        crate::headless::set_enabled(&app, &mut s, false).unwrap();
        assert!(super::pending(&app).is_empty());
    }
}
