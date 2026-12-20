//! Plugin installation from an uploaded file (Plugin_Upgrader / unzip_file in WordPress).
//!
//! Accepts a `.zip` (one plugin folder inside, or the plugin's files at the top level) or a
//! single `.php` plugin file. Files are unpacked into a staging folder first, checked to be a
//! plugin RustPress can load, and only then moved into `rp-content/plugins/`.

use super::PluginManager;
use crate::app::App;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_FILES: usize = 20_000;
const MAX_UNPACKED: u64 = 512 << 20;

#[derive(Debug)]
pub struct Installed {
    pub slug: String,
    pub name: String,
    pub replaced: bool,
    /// A reason the plugin may not work here (e.g. a big WordPress plugin like WooCommerce).
    pub warning: Option<String>,
    /// The fingerprint of the key it is signed with (signing.rs), or None when unsigned.
    pub signer: Option<String>,
}

impl Installed {
    /// "Signed by key …" or "Unsigned".
    pub fn signed_label(&self) -> String {
        super::signing::label(&self.signer)
    }
}

/// Whether every file of the upload is already installed with the same contents (the same upload
/// sent twice: a double click, or a proxy retrying a slow request). Then it counts as installed.
pub fn same_files(upload: &Path, installed: &Path) -> bool {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(t) = e.file_type() else { return false };
            if t.is_dir() {
                if !walk(base, &p, out) {
                    return false;
                }
            } else if t.is_file() {
                out.push(p.strip_prefix(base).map(Path::to_path_buf).unwrap_or_default());
            }
            if out.len() > MAX_FILES {
                return false;
            }
        }
        true
    }
    let mut files = Vec::new();
    if !installed.is_dir() || !walk(upload, upload, &mut files) || files.is_empty() {
        return false;
    }
    files.iter().all(|rel| match (std::fs::read(upload.join(rel)), std::fs::read(installed.join(rel))) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    })
}

fn safe_slug(s: &str) -> String {
    let slug: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "plugin".into()
    } else {
        slug
    }
}

/// A relative path inside the archive with no `..`, root or drive parts (no "zip slip").
fn clean_path(p: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(x) => out.push(x),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

impl PluginManager {
    /// Install a package of several plugins together: every plugin in it is checked first, then
    /// all are put in place (an existing one only with `replace`); if one step fails, every plugin
    /// replaced so far is put back. Plugins that were active are turned on again, in order.
    /// Returns what was installed and which were active before.
    pub fn install_package(&self, app: &App, data: &[u8], replace: bool) -> Result<(Vec<Installed>, Vec<String>), String> {
        self.rediscover();
        crate::cgi::bump_state(app);
        if app.cfg.disallow_file_mods {
            return Err("Installing plugins is turned off on this site (disallow_file_mods in rp-config.toml).".into());
        }
        let plugins_dir = self.plugins_dir.clone();
        std::fs::create_dir_all(&plugins_dir).map_err(|e| e.to_string())?;
        let staging = plugins_dir.join(format!(".installing-{}", crate::util::random_token(10)));
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let result = (|| -> Result<(Vec<Installed>, Vec<String>), String> {
            let unpacked = staging.join("unpacked");
            let (tops, _) = unpack_zip(data, &unpacked)?;
            // A package's plugins sit in its top-level folders (or under plugins/, as exports have them).
            let base = if unpacked.join("plugins").is_dir() && super::read_manifest(&unpacked.join("plugins")).is_none() { unpacked.join("plugins") } else { unpacked.clone() };
            let names: Vec<String> = if base == unpacked {
                tops.into_iter().filter(|t| unpacked.join(t).is_dir()).collect()
            } else {
                std::fs::read_dir(&base).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect()
            };
            let mut found = Vec::new();
            for n in names {
                let dir = base.join(&n);
                match super::read_manifest(&dir) {
                    Some(m) => found.push((safe_slug(&n), dir, m)),
                    None => return Err(format!("“{n}” in the package isn't a plugin (no plugin.json, PHP plugin header or plugin.wasm). Nothing was installed.")),
                }
            }
            if found.is_empty() {
                return Err("The package has no plugins in it.".into());
            }
            if found.len() > 50 {
                return Err("A package can hold at most 50 plugins.".into());
            }
            // Everything is checked before anything moves.
            for (slug, _, _) in &found {
                if slug.is_empty() {
                    return Err("A plugin folder in the package has no usable name.".into());
                }
                if (plugins_dir.join(slug).exists() || plugins_dir.join(format!("{slug}.php")).exists()) && !replace {
                    return Err(format!("A plugin named “{slug}” is already installed. Tick “Replace existing plugins” to update the package's plugins. Nothing was installed."));
                }
            }
            let slugs: Vec<String> = found.iter().map(|(s, _, _)| s.clone()).collect();
            let mut seen = std::collections::HashSet::new();
            if let Some(dup) = slugs.iter().find(|s| !seen.insert(s.as_str())) {
                return Err(format!("Two folders in the package would both install as “{dup}”. Nothing was installed."));
            }
            // Plugins in one package come from one author (a shop and its add-ons): only plugins
            // already installed apart from the package count.
            let installed: Vec<String> = self.discover(app).into_iter().map(|p| p.slug).filter(|s| !slugs.contains(s)).collect();
            for s in &slugs {
                if let Some(other) = super::permissions::slug_clash(s, &installed) {
                    return Err(format!("{} Nothing was installed.", super::permissions::clash_message(s, &other)));
                }
            }
            if let Some(s) = slugs.iter().find(|s| plugins_dir.join(format!("{s}.php")).is_file()) {
                return Err(format!("“{s}” is installed as a single PHP file; remove it before installing the package's “{s}” folder. Nothing was installed."));
            }
            // Signatures: checked on the unpacked files (what is moved into place), and a plugin
            // installed signed is only replaced by one signed with the same key.
            let mut keys: std::collections::HashMap<String, (Option<String>, bool)> = std::collections::HashMap::new();
            for (slug, dir, _) in &found {
                let key = super::signing::verify_dir(dir).map_err(|e| format!("“{slug}”: {e}"))?;
                let existed = plugins_dir.join(slug).exists();
                super::signing::check_update(app, slug, existed, key.as_deref()).map_err(|e| format!("{e} Nothing was installed."))?;
                if existed {
                    super::signing::check_downgrade(app, slug, dir, &plugins_dir.join(slug)).map_err(|e| format!("{e} Nothing was installed."))?;
                }
                keys.insert(slug.clone(), (key, existed));
            }
            // Active plugins are updated in place: their code stops for the swap and loads again
            // after, without their deactivation or activation routines (their data stays).
            let was_active: Vec<String> = slugs.iter().filter(|s| self.is_active(s)).cloned().collect();
            // An active plugin keeps running through the swap, so it may not gain permissions the
            // owner never saw: deactivate it first, then activating it shows the new ones.
            // Listed as active counts too: a plugin that failed to load starts again with the new files.
            let listed = super::active_slugs(app);
            for (slug, _, m) in found.iter().filter(|(s, _, _)| was_active.contains(s) || listed.contains(s)) {
                let Some(old) = self.find(app, slug).map(|p| p.manifest) else { continue };
                // A name it no longer hands out that an active add-on took over: with both on,
                // neither could use it (both takeovers would clash). The owner decides first.
                let u = |s: &str| s.to_ascii_lowercase().replace('-', "_");
                let gone: Vec<String> = old.hands_out.iter().filter(|h| !m.hands_out.iter().any(|n| u(n) == u(h))).map(|h| u(h)).collect();
                if let Some((taker, name)) = self
                    .discover(app)
                    .into_iter()
                    .filter(|p| (p.active || listed.contains(&p.slug)) && &p.slug != slug)
                    .find_map(|p| p.manifest.takes_over.iter().find(|t| gone.contains(&u(t))).map(|t| (p.slug.clone(), t.clone())))
                {
                    return Err(format!(
                        "The new “{slug}” no longer hands out “{name}”, which the active plugin “{taker}” takes over. Deactivate “{taker}” first, then install it. Nothing was installed."
                    ));
                }
                let more = super::permissions::widened_manifest(&old, m);
                if !more.is_empty() {
                    return Err(format!(
                        "The new “{slug}” asks for more permissions ({}). Deactivate it, install the package, then activate it to accept them. Nothing was installed.",
                        more.join(", ")
                    ));
                }
            }
            for s in activation_order(app, &was_active).iter().rev() {
                self.suspend(app, s);
            }
            let backup = staging.join("previous");
            std::fs::create_dir_all(&backup).map_err(|e| e.to_string())?;
            let mut done: Vec<(String, bool)> = Vec::new();
            let mut installed = Vec::new();
            let mut failure = None;
            for (slug, dir, m) in &found {
                let target = plugins_dir.join(slug);
                let existed = target.exists();
                let step = (|| -> Result<(), String> {
                    if existed {
                        std::fs::rename(&target, backup.join(slug)).map_err(|e| format!("{slug}: {e}"))?;
                    }
                    std::fs::rename(dir, &target).map_err(|e| format!("{slug}: {e}"))
                })();
                match step {
                    Ok(()) => {
                        done.push((slug.clone(), existed));
                        let signer = keys.get(slug).and_then(|(k, _)| k.as_deref()).map(super::signing::fingerprint);
                        installed.push(Installed { slug: slug.clone(), name: m.name.clone(), replaced: existed, warning: compatibility_warning(&target, &m.runtime), signer });
                    }
                    Err(e) => {
                        failure = Some(e);
                        break;
                    }
                }
            }
            if let Some(e) = failure {
                // Put every plugin back as it was.
                for (slug, existed) in done.iter().rev() {
                    let target = plugins_dir.join(slug);
                    let _ = std::fs::remove_dir_all(&target);
                    if *existed {
                        let _ = std::fs::rename(backup.join(slug), &target);
                    }
                }
                // A plugin moved aside just before its step failed goes back too.
                for (slug, _, _) in &found {
                    if backup.join(slug).is_dir() && !plugins_dir.join(slug).exists() {
                        let _ = std::fs::rename(backup.join(slug), plugins_dir.join(slug));
                    }
                }
                self.rediscover();
                for s in activation_order(app, &was_active) {
                    let _ = self.reload(app, &s);
                }
                return Err(format!("The package couldn't be installed ({e}); every plugin was put back as it was."));
            }
            self.rediscover();
            for (slug, (key, existed)) in &keys {
                super::signing::record(app, slug, key.as_deref(), *existed);
                super::health::clear(app, slug);
            }
            Ok((installed, was_active))
        })();
        let _ = std::fs::remove_dir_all(&staging);
        if let Ok((list, _)) = &result {
            let slugs: Vec<&String> = list.iter().map(|i| &i.slug).collect();
            crate::hooks::do_action(app, "upgrader_process_complete", &[serde_json::json!({"type": "plugin", "action": "install", "plugins": slugs})]);
            app.log(&format!("plugin package installed: {}", slugs.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
        result
    }

    /// Install an uploaded plugin file. `replace` overwrites an existing, inactive plugin.
    pub fn install_upload(&self, app: &App, filename: &str, data: &[u8], replace: bool) -> Result<Installed, String> {
        let dir = self.plugins_dir.clone();
        self.install_upload_into(app, &dir, filename, data, replace)
    }

    /// The same, into another plugins folder (finishing a WordPress migration installs into the
    /// new content folder): the same checks; hooks fire only for this site's own folder.
    pub fn install_upload_into(&self, app: &App, plugins_dir: &Path, filename: &str, data: &[u8], replace: bool) -> Result<Installed, String> {
        let own = plugins_dir == self.plugins_dir.as_path();
        // Only this site's own folder changes what runs: installing into another folder (finishing
        // a migration) must not make FastCGI processes restart, the job's own among them.
        if own {
            self.rediscover();
            crate::cgi::bump_state(app);
        }
        if app.cfg.disallow_file_mods {
            return Err("Installing plugins is turned off on this site (disallow_file_mods in rp-config.toml).".into());
        }
        let plugins_dir = plugins_dir.to_path_buf();
        std::fs::create_dir_all(&plugins_dir).map_err(|e| e.to_string())?;
        let lower = filename.to_ascii_lowercase();
        let stem = Path::new(filename).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        // A version suffix like "my-plugin.1.2.3" or "my-plugin-1.2.3" is dropped from the folder name.
        let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').trim_end_matches(['-', '.']).to_string();
        let staging = plugins_dir.join(format!(".installing-{}", crate::util::random_token(10)));
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let result = (|| -> Result<Installed, String> {
            let root: PathBuf;
            let slug: String;
            if lower.ends_with(".php") {
                if super::php_header_manifest_from_bytes(data).is_none() {
                    return Err("This PHP file has no “Plugin Name:” header, so it isn't a plugin.".into());
                }
                slug = safe_slug(&stem);
                root = staging.join(&slug);
                std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
                std::fs::write(root.join(format!("{slug}.php")), data).map_err(|e| e.to_string())?;
            } else if lower.ends_with(".zip") || data.starts_with(b"PK\x03\x04") {
                let (tops, top_level_files) = unpack_zip(data, &staging.join("unpacked"))?;
                let unpacked = staging.join("unpacked");
                if tops.len() == 1 && !top_level_files {
                    let top = tops.into_iter().next().unwrap();
                    slug = safe_slug(&top);
                    root = unpacked.join(top);
                } else {
                    slug = safe_slug(&stem);
                    root = unpacked;
                }
            } else {
                return Err("Upload a plugin as a .zip file (or a single .php plugin file).".into());
            }
            let manifest = super::read_manifest(&root).ok_or("No plugin found in the upload: it needs a plugin.json, a PHP file with a “Plugin Name:” header, or a plugin.wasm.")?;
            let installed: Vec<String> = if own {
                self.discover(app).into_iter().map(|p| p.slug).collect()
            } else {
                std::fs::read_dir(&plugins_dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().trim_end_matches(".php").to_string()).filter(|n| !n.starts_with('.')).collect()
            };
            if let Some(other) = super::permissions::slug_clash(&slug, &installed) {
                return Err(super::permissions::clash_message(&slug, &other));
            }
            let target = plugins_dir.join(&slug);
            // The signature is checked on the unpacked files, the exact ones moved into place; a
            // plugin installed signed is only replaced by one signed with the same key.
            let key = super::signing::verify_dir(&root)?;
            let existed = target.exists() || plugins_dir.join(format!("{slug}.php")).exists();
            super::signing::check_update(app, &slug, existed, key.as_deref())?;
            if target.exists() {
                super::signing::check_downgrade(app, &slug, &root, &target)?;
            }
            let signer = key.as_deref().map(super::signing::fingerprint);
            let mut replaced = false;
            if target.exists() && same_files(&root, &target) {
                let warning = compatibility_warning(&target, &manifest.runtime);
                super::signing::record(app, &slug, key.as_deref(), true);
                return Ok(Installed { slug, name: manifest.name, replaced: false, warning, signer });
            }
            if target.exists() || plugins_dir.join(format!("{slug}.php")).exists() {
                if !replace {
                    return Err(format!("A plugin folder named “{slug}” already exists. Tick “Replace the existing plugin” to update it."));
                }
                if own && (self.is_active(&slug) || super::active_slugs(app).contains(&slug)) {
                    return Err(format!("“{slug}” is active. Deactivate it before replacing it."));
                }
                if target.exists() {
                    std::fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
                }
                replaced = true;
            }
            std::fs::rename(&root, &target).map_err(|e| format!("Could not move the plugin into place: {e}"))?;
            super::signing::record(app, &slug, key.as_deref(), existed);
            super::health::clear(app, &slug);
            let warning = compatibility_warning(&target, &manifest.runtime);
            Ok(Installed { slug, name: manifest.name, replaced, warning, signer })
        })();
        let _ = std::fs::remove_dir_all(&staging);
        if let (Ok(i), true) = (&result, own) {
            crate::hooks::do_action(app, "upgrader_process_complete", &[serde_json::json!({"type": "plugin", "action": if i.replaced { "update" } else { "install" }, "plugins": [i.slug]})]);
            app.log(&format!("plugin {} installed from upload", i.slug));
        }
        result
    }
}

/// Unpack an uploaded zip into `dest` (safe paths only, size and file limits): its top-level
/// names, and whether any file sits at the top level.
pub(crate) fn unpack_zip(data: &[u8], dest: &Path) -> Result<(std::collections::BTreeSet<String>, bool), String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| format!("The file is not a valid zip archive: {e}"))?;
    if zip.len() > MAX_FILES {
        return Err(format!("The archive has too many files ({}).", zip.len()));
    }
    // The zip reader keeps one entry per name (the last), so a name listed twice is found by
    // comparing with the count in the archive's end record.
    if central_entries(data).is_some_and(|n| n != zip.len() as u64) {
        return Err("The archive holds the same file twice.".into());
    }
    let mut total = 0u64;
    let mut tops = std::collections::BTreeSet::new();
    let mut top_level_files = false;
    let mut seen = std::collections::HashSet::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = f.enclosed_name().and_then(|p| clean_path(&p)) else {
            return Err(format!("The archive contains an unsafe path: {}", f.name().unwrap_or_default()));
        };
        let name = rel.to_string_lossy().to_string();
        if crate::archive::junk(&rel) {
            continue;
        }
        let mut comps = rel.components();
        let first = comps.next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default();
        if comps.next().is_none() && !f.is_dir() {
            top_level_files = true;
        }
        tops.insert(first);
        let to = dest.join(&rel);
        if f.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
            continue;
        }
        // The same file twice: which copy wins would depend on the order (and what was checked
        // might not be what runs).
        if !seen.insert(name.clone()) {
            return Err(format!("The archive holds “{name}” twice."));
        }
        if total + f.size() > MAX_UNPACKED {
            return Err("The archive unpacks to more than 512 MB.".into());
        }
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        // Links inside archives are written as plain files, never followed. What is actually
        // read counts, not what the archive claims.
        let mut buf = Vec::with_capacity(f.size().min(16 << 20) as usize);
        f.by_ref().take(MAX_UNPACKED - total + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        total += buf.len() as u64;
        if total > MAX_UNPACKED {
            return Err("The archive unpacks to more than 512 MB.".into());
        }
        std::fs::write(&to, &buf).map_err(|e| e.to_string())?;
    }
    Ok((tops, top_level_files))
}

/// How many entries the zip's end-of-central-directory record lists (None for zip64 archives,
/// whose count lives elsewhere, or when there is no record).
fn central_entries(data: &[u8]) -> Option<u64> {
    let at = data.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])?;
    let n = u16::from_le_bytes([*data.get(at + 10)?, *data.get(at + 11)?]);
    (n != 0xFFFF).then_some(n as u64)
}

/// A package of several plugins: a `.package.zip`, or a zip with a `package.json` of type
/// `rustpress-package` at its root.
pub fn is_package(filename: &str, data: &[u8]) -> bool {
    if filename.to_ascii_lowercase().ends_with(".package.zip") {
        return true;
    }
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(data)) else { return false };
    let Ok(mut f) = zip.by_name("package.json") else { return false };
    let mut text = String::new();
    f.by_ref().take(64 << 10).read_to_string(&mut text).is_ok() && serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|v| v["type"] == "rustpress-package")
}

/// After a package install: turn plugins on in order (all of them with `activate_all`, else
/// those that were active before). Returns (turned on, errors).
pub fn activate_package(app: &App, installed: &[Installed], was_active: &[String], activate_all: bool) -> (Vec<String>, Vec<String>) {
    let want: Vec<String> = if activate_all { installed.iter().map(|i| i.slug.clone()).collect() } else { was_active.to_vec() };
    let (mut on, mut errors) = (Vec::new(), Vec::new());
    for s in activation_order(app, &want) {
        // An update of an active plugin reloads it; a new one is activated (its routine runs).
        let r = if was_active.contains(&s) { app.plugins.reload(app, &s) } else { app.plugins.activate_with(app, &s, false) };
        match r {
            Ok(()) => on.push(s),
            Err(e) => errors.push(format!("{s}: {e}")),
        }
    }
    // Active plugins outside the package that need one of these load again, once each.
    let package: Vec<String> = installed.iter().map(|i| i.slug.clone()).collect();
    for (d, e) in app.plugins.reload_dependents(app, &on, &package) {
        errors.push(format!("{d}: {e}"));
    }
    (on, errors)
}

/// Plugins in the order they can be turned on: each after the plugins it requires.
pub fn activation_order(app: &App, slugs: &[String]) -> Vec<String> {
    let requires: std::collections::HashMap<String, Vec<String>> =
        slugs.iter().map(|s| (s.clone(), app.plugins.find(app, s).map(|p| p.manifest.requires.iter().map(|r| super::deps::parse(r).0).collect()).unwrap_or_default())).collect();
    let mut out: Vec<String> = Vec::new();
    fn visit(s: &str, req: &std::collections::HashMap<String, Vec<String>>, out: &mut Vec<String>, depth: usize) {
        if out.iter().any(|x| x == s) || depth > 20 {
            return;
        }
        for r in req.get(s).into_iter().flatten() {
            if req.contains_key(r) {
                visit(r, req, out, depth + 1);
            }
        }
        if !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    }
    let mut sorted = slugs.to_vec();
    sorted.sort();
    for s in &sorted {
        visit(s, &requires, &mut out, 0);
    }
    out
}

/// PHP plugins that lean on WordPress internals beyond the SDK won't run; say so up front.
fn compatibility_warning(dir: &Path, runtime: &str) -> Option<String> {
    if runtime != "stdio" && !runtime.is_empty() {
        return None;
    }
    let mut php_files = 0usize;
    let mut internals = Vec::new();
    let markers = ["$wpdb", "WP_Query", "dbDelta(", "WC_", "WP_List_Table", "register_block_type_from_metadata"];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().map(|x| x == "php").unwrap_or(false) {
                php_files += 1;
                if php_files > 400 {
                    break;
                }
                if let Ok(text) = std::fs::read_to_string(&p) {
                    for m in markers {
                        if text.contains(m) && !internals.contains(&m) {
                            internals.push(m);
                        }
                    }
                }
            }
        }
    }
    if php_files > 60 || internals.len() >= 3 {
        Some(format!(
            "This looks like a large WordPress plugin ({php_files} PHP files, uses {}). RustPress runs PHP plugins through a compatibility SDK that covers filters, actions, shortcodes, settings, REST routes and content types, so plugins built on WordPress internals (like WooCommerce) will likely fail to activate.",
            if internals.is_empty() { "many WordPress internals".to_string() } else { internals.join(", ") }
        ))
    } else {
        None
    }
}
