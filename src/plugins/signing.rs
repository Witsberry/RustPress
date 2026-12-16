//! Signed plugin packages (optional), with publisher keys pinned on first use.
//!
//! A signed plugin carries `rp-signature.json` in its folder:
//! `{"format": "rustpress-plugin-signature-v1", "key": "<base64 Ed25519 public key>",
//!   "sig": "<base64 signature>", "files": {...}}`.
//! The signature covers a digest of every other file of the plugin folder: the line
//! `rustpress-plugin-signature-v1`, then one line `<sha-256 hex> <path>` per file, sorted by
//! path (`/` between folders). So the order of files in the zip doesn't matter, and nothing can be
//! added, removed or changed without breaking it. `files` repeats that list only to say which
//! file differs; it isn't trusted.
//!
//! Installing checks the unpacked folder, the exact files that are then moved into place. The
//! first signed install pins the key (option `rp_plugin_signers`); after that, updates must be
//! signed by the same key: another key, or no signature, is refused. Unsigned plugins stay
//! installable and updatable unsigned. Removing the plugin forgets its key.
//!
//! `rp plugin keygen FILE` makes a key (PKCS#8, owner-only file); `rp plugin sign FILE DIR|ZIP`
//! signs a plugin folder or zip (or each plugin of a package).

use crate::app::App;
use base64::Engine;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub const SIG_FILE: &str = "rp-signature.json";
const FORMAT: &str = "rustpress-plugin-signature-v1";
pub const PINS_OPTION: &str = "rp_plugin_signers";

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// Files an install leaves out (archive.rs and installer.rs skip them while unpacking).
fn skipped(rel: &str) -> bool {
    crate::archive::junk(Path::new(rel))
}

/// Every file of a plugin folder but its signature: (path, sha-256 hex), sorted by path. Links,
/// odd names (not UTF-8, line breaks), `..` or absolute parts, duplicates and folders over the
/// archive limits are refused.
pub fn file_list(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for e in rd {
            let e = e.map_err(|e| e.to_string())?;
            let path = e.path();
            let ft = e.file_type().map_err(|e| e.to_string())?;
            let rel_path = path.strip_prefix(root).map_err(|e| e.to_string())?.to_path_buf();
            let rel = rel_name(&rel_path)?;
            if ft.is_symlink() {
                return Err(format!("“{rel}” is a link; a signed plugin holds plain files only."));
            }
            if ft.is_dir() {
                stack.push(path);
                continue;
            }
            if rel == SIG_FILE || skipped(&rel) {
                continue;
            }
            if out.len() >= crate::archive::MAX_FILES {
                return Err(format!("The plugin has more than {} files.", crate::archive::MAX_FILES));
            }
            let data = std::fs::read(&path).map_err(|e| format!("{rel}: {e}"))?;
            total += data.len() as u64;
            if total > crate::archive::MAX_UNPACKED {
                return Err("The plugin is larger than 512 MB.".into());
            }
            if out.insert(rel.clone(), crate::util::sha256_hex(&data)).is_some() {
                return Err(format!("“{rel}” appears twice."));
            }
        }
    }
    Ok(out)
}

/// A file's path as signed: relative, `/` between folders, nothing but plain names.
fn rel_name(rel: &Path) -> Result<String, String> {
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(x) => parts.push(x.to_str().ok_or_else(|| format!("A file name isn't valid UTF-8: {}", rel.display()))?.to_string()),
            _ => return Err(format!("Unsafe path in the plugin: {}", rel.display())),
        }
    }
    let name = parts.join("/");
    if name.is_empty() || name.chars().any(|c| c.is_control()) {
        return Err(format!("Unsafe file name in the plugin: {:?}", name));
    }
    Ok(name)
}

/// What is signed.
pub fn message(files: &BTreeMap<String, String>) -> Vec<u8> {
    let mut m = format!("{FORMAT}\n");
    for (path, hash) in files {
        m.push_str(hash);
        m.push(' ');
        m.push_str(path);
        m.push('\n');
    }
    m.into_bytes()
}

/// A key's short fingerprint: the first 8 bytes of its SHA-256, as hex in groups of four.
pub fn fingerprint(key_b64: &str) -> String {
    let raw = b64().decode(key_b64).unwrap_or_default();
    let hex = crate::util::sha256_hex(&raw);
    hex[..16].as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(" ")
}

/// "Signed by key …" or "Unsigned", for install messages.
pub fn label(fingerprint: &Option<String>) -> String {
    match fingerprint {
        Some(fp) => format!("Signed by key {fp}"),
        None => "Unsigned".into(),
    }
}

/// Check a plugin folder's signature: Ok(Some(base64 key)) when signed and every file matches,
/// Ok(None) when unsigned, Err when the signature is broken or doesn't match the files.
pub fn verify_dir(root: &Path) -> Result<Option<String>, String> {
    let sig_path = root.join(SIG_FILE);
    let meta = match std::fs::symlink_metadata(&sig_path) {
        Ok(m) => m,
        Err(_) => return Ok(None),
    };
    if !meta.is_file() || meta.len() > 4 << 20 {
        return Err(format!("{SIG_FILE} isn't a valid signature file."));
    }
    let text = std::fs::read_to_string(&sig_path).map_err(|e| format!("{SIG_FILE}: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{SIG_FILE} isn't valid JSON: {e}"))?;
    if v["format"].as_str().is_some_and(|f| f != FORMAT) {
        return Err(format!("{SIG_FILE} uses a signature format this RustPress doesn't know."));
    }
    let key_b64 = v["key"].as_str().ok_or(format!("{SIG_FILE} has no key."))?.trim().to_string();
    let key = b64().decode(&key_b64).map_err(|_| format!("{SIG_FILE}: the key isn't valid base64."))?;
    let sig = b64().decode(v["sig"].as_str().unwrap_or("").trim()).map_err(|_| format!("{SIG_FILE}: the signature isn't valid base64."))?;
    if key.len() != 32 || sig.len() != 64 {
        return Err(format!("{SIG_FILE}: the key or signature has the wrong length for Ed25519."));
    }
    let files = file_list(root)?;
    let ok = ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &key).verify(&message(&files), &sig).is_ok();
    if !ok {
        return Err(format!(
            "The plugin's signature (key {}) doesn't match its files{}. It was changed after it was signed; nothing was installed.",
            fingerprint(&key_b64),
            differences(&files, &v["files"])
        ));
    }
    Ok(Some(b64().encode(&key)))
}

/// Which files differ from the signer's list (a hint for the message; the list isn't trusted).
fn differences(files: &BTreeMap<String, String>, claimed: &Value) -> String {
    let Some(claimed) = claimed.as_object() else { return String::new() };
    let mut out = Vec::new();
    for (p, h) in files {
        match claimed.get(p).and_then(|c| c.as_str()) {
            None => out.push(format!("added: {p}")),
            Some(c) if c != h => out.push(format!("changed: {p}")),
            _ => {}
        }
    }
    for p in claimed.keys().filter(|p| !files.contains_key(*p)) {
        out.push(format!("missing: {p}"));
    }
    if out.is_empty() {
        return String::new();
    }
    let n = out.len();
    out.truncate(5);
    let list = crate::plugins::health::clean_error(&out.join(", "));
    format!(" ({list}{})", if n > 5 { format!(" and {} more", n - 5) } else { String::new() })
}

// ------------------------------------------------------------------ pinned keys

/// The key a plugin's installed version was signed with, if it was.
pub fn pinned(app: &App, slug: &str) -> Option<String> {
    app.opt_json(PINS_OPTION)[slug].as_str().filter(|k| !k.is_empty()).map(String::from)
}

/// Whether a plugin may be installed over the installed one (`installed`): a signed one only by
/// the same key. Unsigned over unsigned is allowed (most plugins aren't signed).
pub fn check_update(app: &App, slug: &str, installed: bool, new_key: Option<&str>) -> Result<(), String> {
    if !installed {
        return Ok(());
    }
    match (pinned(app, slug), new_key) {
        (None, _) => Ok(()),
        (Some(p), Some(k)) if crate::util::ct_eq(p.as_bytes(), k.as_bytes()) => Ok(()),
        (Some(p), Some(k)) => Err(format!(
            "“{slug}” was installed signed by key {}, but this one is signed by key {}. Only its publisher can update it, so the update was refused. If the publisher really changed keys, remove the plugin, then install the new one.",
            fingerprint(&p),
            fingerprint(k)
        )),
        (Some(p), None) => Err(format!(
            "“{slug}” was installed signed by key {}, but this one is unsigned. A signed plugin is only updated by a version signed with the same key, so the update was refused. If you trust this copy, remove the plugin, then install it.",
            fingerprint(&p)
        )),
    }
}

/// A signed plugin isn't replaced by an older version, even one its publisher signed: an old
/// release may have the hole a newer one fixed. Removing the plugin first still allows it.
pub fn check_downgrade(app: &App, slug: &str, new_dir: &Path, old_dir: &Path) -> Result<(), String> {
    if pinned(app, slug).is_none() {
        return Ok(());
    }
    let version = |d: &Path| super::read_manifest(d).map(|m| m.version).unwrap_or_default();
    let (new, old) = (version(new_dir), version(old_dir));
    if !new.is_empty() && !old.is_empty() && crate::update::is_newer(&old, &new) {
        return Err(format!("“{slug}” {old} is installed and this is the older {new}. Signed plugins aren't downgraded by an update (an older version may have a fixed security hole); remove the plugin first if you really want {new}."));
    }
    Ok(())
}

/// After an install: pin the key it was signed with. An unsigned fresh install forgets a key
/// left from a plugin of that name removed by hand.
pub fn record(app: &App, slug: &str, key: Option<&str>, was_installed: bool) {
    match key {
        Some(k) if pinned(app, slug).as_deref() != Some(k) => {
            let mut all = app.opt_json(PINS_OPTION);
            if !all.is_object() {
                all = json!({});
            }
            all[slug] = json!(k);
            app.update_option_json(PINS_OPTION, &all);
        }
        None if !was_installed => unpin(app, slug),
        _ => {}
    }
}

/// Forget a plugin's key (it was removed).
pub fn unpin(app: &App, slug: &str) {
    // The untouched directory copy goes with the key: the folder is no longer that package.
    match slug.strip_prefix("theme:") {
        Some(t) => crate::directory_custom::forget(app, "theme", t),
        None => crate::directory_custom::forget(app, "plugin", slug),
    }
    let mut all = app.opt_json(PINS_OPTION);
    if let Some(m) = all.as_object_mut() {
        if m.remove(slug).is_some() {
            app.update_option_json(PINS_OPTION, &all);
        }
    }
}

// ------------------------------------------------------------------ keys and signing (CLI)

/// Make a signing key and write it to `out` (PKCS#8 in PEM, readable by the owner only).
/// Returns the public key (base64). An existing file is never overwritten.
pub fn keygen(out: &Path) -> Result<String, String> {
    if std::fs::symlink_metadata(out).is_ok() {
        return Err(format!("{} already exists; choose another file name.", out.display()));
    }
    let rng = ring::rand::SystemRandom::new();
    let doc = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| "Could not make a key.".to_string())?;
    let pair = Ed25519KeyPair::from_pkcs8(doc.as_ref()).map_err(|_| "Could not read the new key.".to_string())?;
    let body = b64().encode(doc.as_ref());
    let mut pem = String::from("-----BEGIN PRIVATE KEY-----\n");
    for line in body.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(line).unwrap_or(""));
        pem.push('\n');
    }
    pem.push_str("-----END PRIVATE KEY-----\n");
    crate::config::write_private(out, pem.as_bytes()).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(b64().encode(pair.public_key().as_ref()))
}

/// Read a key file (PEM or DER PKCS#8).
pub fn load_key(path: &Path) -> Result<Ed25519KeyPair, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let der = match std::str::from_utf8(&data) {
        Ok(text) if text.contains("-----BEGIN") => {
            let body: String = text.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
            b64().decode(body).map_err(|_| "The key file isn't valid PEM.".to_string())?
        }
        _ => data,
    };
    Ed25519KeyPair::from_pkcs8_maybe_unchecked(&der).map_err(|_| "The key file isn't an Ed25519 PKCS#8 key (make one with `rp plugin keygen FILE`).".to_string())
}

/// Sign one plugin folder: writes its `rp-signature.json`. Returns the key's fingerprint.
pub fn sign_dir(key: &Ed25519KeyPair, root: &Path) -> Result<String, String> {
    let files = file_list(root)?;
    let sig = key.sign(&message(&files));
    let key_b64 = b64().encode(key.public_key().as_ref());
    let v = json!({"format": FORMAT, "key": key_b64, "sig": b64().encode(sig.as_ref()), "files": files});
    std::fs::write(root.join(SIG_FILE), serde_json::to_string_pretty(&v).unwrap_or_default()).map_err(|e| format!("{SIG_FILE}: {e}"))?;
    Ok(fingerprint(&key_b64))
}

/// The plugin folders in `dir`: itself when it is one, else the plugins in it (a package, or
/// its `plugins/` folder).
fn plugin_roots(dir: &Path) -> Vec<PathBuf> {
    // A theme folder signs the same way (its publisher's key is pinned as `theme:<slug>`).
    let is_theme = std::fs::read_to_string(dir.join("style.css")).is_ok_and(|css| css.lines().take(40).any(|l| l.trim_start_matches([' ', '*', '/']).starts_with("Theme Name:")));
    if super::read_manifest(dir).is_some() || is_theme {
        return vec![dir.to_path_buf()];
    }
    let base = if dir.join("plugins").is_dir() { dir.join("plugins") } else { dir.to_path_buf() };
    let mut out: Vec<PathBuf> = std::fs::read_dir(&base).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir() && super::read_manifest(p).is_some()).collect()).unwrap_or_default();
    out.sort();
    out
}

/// Sign a plugin folder or zip (or each plugin of a package). A zip is unpacked as an install
/// would, signed, and written back in place. Returns (plugin folder, fingerprint) per plugin.
pub fn sign_package(key: &Ed25519KeyPair, target: &Path) -> Result<Vec<(String, String)>, String> {
    let name_of = |p: &Path, base: &Path| {
        p.strip_prefix(base).ok().map(|r| r.to_string_lossy().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())
    };
    if target.is_dir() {
        let roots = plugin_roots(target);
        if roots.is_empty() {
            return Err(format!("No plugin or theme in {} (it needs a plugin.json, a PHP plugin header, a plugin.wasm or a theme style.css).", target.display()));
        }
        return roots.iter().map(|r| sign_dir(key, r).map(|fp| (name_of(r, target), fp))).collect();
    }
    let data = std::fs::read(target).map_err(|e| format!("{}: {e}", target.display()))?;
    let work = std::env::temp_dir().join(format!("rp-sign-{}", crate::util::random_token(10)));
    let result = (|| -> Result<Vec<(String, String)>, String> {
        let unpacked = work.join("unpacked");
        let (tops, top_level_files) = super::installer::unpack_zip(&data, &unpacked)?;
        let filename = target.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let roots = if !super::installer::is_package(&filename, &data) && tops.len() == 1 && !top_level_files { vec![unpacked.join(tops.iter().next().unwrap())] } else { plugin_roots(&unpacked) };
        if roots.is_empty() {
            return Err("No plugin in the zip (it needs a plugin.json, a PHP plugin header or a plugin.wasm).".into());
        }
        let mut signed = Vec::new();
        for r in &roots {
            signed.push((name_of(r, &unpacked), sign_dir(key, r)?));
        }
        // Written back from the unpacked files: exactly what an install will see.
        let all = file_list_all(&unpacked)?;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).unix_permissions(0o644);
        for rel in all {
            use std::io::Write;
            zip.start_file(rel.as_str(), opts).map_err(|e| e.to_string())?;
            zip.write_all(&std::fs::read(unpacked.join(&rel)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        }
        let bytes = zip.finish().map_err(|e| e.to_string())?.into_inner();
        let tmp = target.with_extension("zip.signing");
        std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, target).map_err(|e| format!("{}: {e}", target.display()))?;
        Ok(signed)
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Every file under `dir`, signature files included (for writing a zip back).
fn file_list_all(dir: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(rel_name(p.strip_prefix(dir).map_err(|e| e.to_string())?)?);
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rp-signing-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn plugin(dir: &Path) {
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(dir.join("plugin.json"), r#"{"name": "Signed", "runtime": "none"}"#).unwrap();
        std::fs::write(dir.join("lib/a.js"), "a").unwrap();
        std::fs::write(dir.join(".hidden"), "h").unwrap();
    }

    #[test]
    fn valid_tampered_and_added_files() {
        let base = tmp("verify");
        let keyfile = base.join("key.pem");
        let public = keygen(&keyfile).unwrap();
        let key = load_key(&keyfile).unwrap();
        let dir = base.join("p");
        plugin(&dir);
        assert_eq!(verify_dir(&dir).unwrap(), None, "no signature: unsigned");
        let fp = sign_dir(&key, &dir).unwrap();
        assert_eq!(fp, fingerprint(&public));
        assert_eq!(verify_dir(&dir).unwrap().as_deref(), Some(public.as_str()));
        // Changed after signing.
        std::fs::write(dir.join("lib/a.js"), "evil").unwrap();
        let e = verify_dir(&dir).unwrap_err();
        assert!(e.contains("doesn't match") && e.contains("changed: lib/a.js"), "{e}");
        std::fs::write(dir.join("lib/a.js"), "a").unwrap();
        assert!(verify_dir(&dir).is_ok());
        // Added after signing (hidden files count too).
        std::fs::write(dir.join("lib/.extra.js"), "x").unwrap();
        let e = verify_dir(&dir).unwrap_err();
        assert!(e.contains("added: lib/.extra.js"), "{e}");
        std::fs::remove_file(dir.join("lib/.extra.js")).unwrap();
        // Removed after signing.
        std::fs::remove_file(dir.join(".hidden")).unwrap();
        assert!(verify_dir(&dir).unwrap_err().contains("missing: .hidden"));
        std::fs::write(dir.join(".hidden"), "h").unwrap();
        // A forged list of files doesn't help: the signature is over the real files.
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(SIG_FILE)).unwrap()).unwrap();
        v["files"] = json!({});
        std::fs::write(dir.join(SIG_FILE), v.to_string()).unwrap();
        assert!(verify_dir(&dir).is_ok(), "the hint list isn't signed or trusted");
        // Another key's signature over the same files, claiming the first key: refused.
        let other = Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap().as_ref()).unwrap();
        let sig = other.sign(&message(&file_list(&dir).unwrap()));
        v["sig"] = json!(b64().encode(sig.as_ref()));
        std::fs::write(dir.join(SIG_FILE), v.to_string()).unwrap();
        assert!(verify_dir(&dir).is_err());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn digest_is_independent_of_order_and_refuses_odd_paths() {
        let base = tmp("digest");
        let a = base.join("a");
        plugin(&a);
        let files = file_list(&a).unwrap();
        assert_eq!(files.keys().cloned().collect::<Vec<_>>(), vec![".hidden", "lib/a.js", "plugin.json"]);
        let m = String::from_utf8(message(&files)).unwrap();
        assert!(m.starts_with("rustpress-plugin-signature-v1\n") && m.lines().count() == 4);
        // A zip with the same files in another order, or with a stale signature file in it,
        // digests the same once unpacked.
        assert!(rel_name(Path::new("../x")).is_err());
        assert!(rel_name(Path::new("/etc/passwd")).is_err());
        assert!(rel_name(Path::new("a\nb")).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/passwd", a.join("link")).unwrap();
            assert!(file_list(&a).unwrap_err().contains("link"));
        }
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn keygen_writes_an_owner_only_key_and_never_overwrites() {
        let base = tmp("keygen");
        let f = base.join("publisher.key");
        let public = keygen(&f).unwrap();
        assert_eq!(b64().decode(&public).unwrap().len(), 32);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(std::fs::read_to_string(&f).unwrap().starts_with("-----BEGIN PRIVATE KEY-----"));
        assert!(keygen(&f).is_err(), "an existing key is never overwritten");
        assert!(load_key(&f).is_ok());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn signing_a_zip_signs_what_an_install_unpacks() {
        let base = tmp("zip");
        let keyfile = base.join("k.pem");
        keygen(&keyfile).unwrap();
        let key = load_key(&keyfile).unwrap();
        let src = base.join("src");
        plugin(&src);
        let zip_path = base.join("signed-plugin.zip");
        // pack skips hidden files: the zip holds what it holds, and that is what gets signed.
        std::fs::write(&zip_path, crate::archive::pack(&[("signed-plugin".into(), src.clone())]).unwrap()).unwrap();
        let out = sign_package(&key, &zip_path).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, "signed-plugin");
        let data = std::fs::read(&zip_path).unwrap();
        let un = base.join("un");
        super::super::installer::unpack_zip(&data, &un).unwrap();
        assert!(verify_dir(&un.join("signed-plugin")).unwrap().is_some());
        let _ = std::fs::remove_dir_all(base);
    }
}
