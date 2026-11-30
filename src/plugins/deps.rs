//! What a plugin or theme needs to work: other plugins (`Requires Plugins: shop-core,
//! payments (>=1.2)`) and a RustPress version (`Requires RustPress: 0.1.4`).
//!
//! A package that needs something says so; it is not turned on until that is there, and what it
//! needs can't be turned off or deleted while it is on. Everything else between packages goes
//! through hooks, so optional integrations never need a hard requirement.

use crate::app::App;

/// `shop-core`, `shop-core (>=1.2)`, `shop-core>=1.2`: the slug and an optional minimum version.
pub fn parse(r: &str) -> (String, Option<String>) {
    let r = r.trim();
    let (slug, rest) = match r.find(['(', '>', '=', ' ']) {
        Some(i) => (&r[..i], &r[i..]),
        None => (r, ""),
    };
    let min = rest.trim_matches(|c: char| c == '(' || c == ')' || c == '>' || c == '=' || c.is_whitespace());
    let min = min.strip_prefix('v').unwrap_or(min);
    let numeric = min.split(['-', '+']).next().unwrap_or("");
    let min = (!numeric.is_empty() && numeric.chars().all(|c| c.is_ascii_digit() || c == '.') && !min.contains([',', '<', ' '])).then(|| min.to_string());
    (slug.trim().to_ascii_lowercase(), min)
}

/// Whether a requirement can be read: a slug, and if given a minimum like `1.2`, `v2`, `1.2-beta`.
/// Ranges and other operators (`<3`, `>=1, <2`) aren't supported; unreadable ones are never met.
pub fn readable(r: &str) -> bool {
    let r = r.trim();
    let (slug, min) = parse(r);
    if slug.is_empty() || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return false;
    }
    let rest = r[r.find(['(', '>', '=', ' ']).unwrap_or(r.len())..].trim();
    if rest.is_empty() {
        return true;
    }
    let inner = rest.trim_start_matches('(').trim_end_matches(')').trim();
    let ver = inner.strip_prefix(">=").unwrap_or(inner).trim();
    let ok = |v: &str| {
        let v = v.strip_prefix('v').unwrap_or(v);
        let (num, suffix) = match v.find(['-', '+']) {
            Some(i) => (&v[..i], &v[i + 1..]),
            None => (v, ""),
        };
        !num.is_empty() && num.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) && suffix.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
    };
    min.is_some() || ok(ver) && rest.starts_with(['(', '>'])
}

fn parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches('v').split(['.', '-', '+']).map_while(|p| p.parse::<u64>().ok()).collect()
}

/// Is version `have` at least `want` (numeric parts compared, missing parts are 0)?
pub fn at_least(have: &str, want: &str) -> bool {
    let (h, w) = (parts(have), parts(want));
    for i in 0..h.len().max(w.len()) {
        let (a, b) = (h.get(i).copied().unwrap_or(0), w.get(i).copied().unwrap_or(0));
        if a != b {
            return a > b;
        }
    }
    true
}

/// Why a package can't be turned on yet (empty: it can).
pub fn missing(app: &App, requires: &[String], requires_core: &str) -> Vec<String> {
    let mut out = Vec::new();
    let core = env!("CARGO_PKG_VERSION");
    if !requires_core.trim().is_empty() && (parts(requires_core).is_empty() || !at_least(core, requires_core)) {
        out.push(format!("RustPress {} or newer (this site runs {core})", requires_core.trim()));
    }
    for r in requires {
        let (slug, min) = parse(r);
        if slug.is_empty() {
            continue;
        }
        if !readable(r) {
            out.push(format!("“{}” (a requirement RustPress can't read; write it as slug or slug (>=1.2))", r.trim()));
            continue;
        }
        let want = |what: &str| match &min {
            Some(m) => format!("{slug} {m} or newer ({what})"),
            None => format!("{slug} ({what})"),
        };
        match app.plugins.find(app, &slug) {
            None => out.push(want("not installed")),
            Some(p) => {
                if let Some(m) = &min {
                    if !at_least(&p.manifest.version, m) {
                        out.push(want(&format!("version {} is installed", if p.manifest.version.is_empty() { "?" } else { &p.manifest.version })));
                        continue;
                    }
                }
                if !app.plugins.is_active(&slug) {
                    out.push(want("installed, not active"));
                }
            }
        }
    }
    out
}

/// Does this list need the plugin `slug`?
pub fn needs(requires: &[String], slug: &str) -> bool {
    requires.iter().any(|r| parse(r).0 == slug)
}

/// "Install and activate … first."
pub fn message(what: &str, missing: &[String]) -> String {
    format!("{what} requires {}. Install and activate {} first.", missing.join(", "), if missing.len() == 1 { "it" } else { "them" })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requirements() {
        assert_eq!(parse("Shop-Core"), ("shop-core".into(), None));
        assert_eq!(parse("shop-core (>=1.2)"), ("shop-core".into(), Some("1.2".into())));
        assert_eq!(parse("shop-core>=1.2.3"), ("shop-core".into(), Some("1.2.3".into())));
        assert_eq!(parse("shop-core (latest)"), ("shop-core".into(), None));
        assert!(at_least("1.10", "1.9") && at_least("1.2", "1.2.0") && !at_least("0.1.3", "0.1.4") && at_least("2.0.0-beta", "2"));
        assert!(needs(&["a (>=1)".into(), "b".into()], "a") && !needs(&["ab".into()], "a"));
        assert_eq!(parse("shop-core (>=1.2-beta)"), ("shop-core".into(), Some("1.2-beta".into())));
        for ok in ["shop-core", "shop-core (>=1.2)", "shop-core>=1.2", "shop-core (>=1.2-beta)", "shop-core (>=v2)"] {
            assert!(readable(ok), "{ok}");
        }
        for bad in ["shop-core (>=2, <3)", "shop-core (<3)", "shop-core (latest)", "shop core", "shop-core (~1.2)", "shop/core"] {
            assert!(!readable(bad), "{bad}");
        }
    }
}
