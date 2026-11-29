//! Plugin installation from an uploaded file (Plugin_Upgrader / unzip_file in WordPress).
//!
//! Accepts a `.zip` (one plugin folder inside, or the plugin's files at the top level) or a
//! single `.php` plugin file. Files are unpacked into a staging folder first, checked to be a
//! plugin RustPress can load, and only then moved into `rp-content/plugins/`.

use super::{PluginInfo, PluginManager};
use crate::app::App;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_FILES: usize = 20_000;
const MAX_UNPACKED: u64 = 512 << 20;

pub struct Installed {
    pub slug: String,
    pub name: String,
    pub replaced: bool,
    /// A reason the plugin may not work here (e.g. a big WordPress plugin like WooCommerce).
    pub warning: Option<String>,
}

fn safe_slug(s: &str) -> String {
    let slug: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() { "plugin".into() } else { slug }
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
    if out.as_os_str().is_empty() { None } else { Some(out) }
}

impl PluginManager {
    /// Install an uploaded plugin file. `replace` overwrites an existing, inactive plugin.
    pub fn install_upload(&self, app: &App, filename: &str, data: &[u8], replace: bool) -> Result<Installed, String> {
        if app.cfg.disallow_file_mods {
            return Err("Installing plugins is turned off on this site (disallow_file_mods in rp-config.toml).".into());
        }
        let plugins_dir = self.plugins_dir.clone();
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
                let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| format!("The file is not a valid zip archive: {e}"))?;
                if zip.len() > MAX_FILES {
                    return Err(format!("The archive has too many files ({}).", zip.len()));
                }
                let mut total = 0u64;
                let mut tops = std::collections::BTreeSet::new();
                let mut top_level_files = false;
                for i in 0..zip.len() {
                    let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
                    let Some(rel) = f.enclosed_name().and_then(|p| clean_path(&p)) else {
                        return Err(format!("The archive contains an unsafe path: {}", f.name()));
                    };
                    let name = rel.to_string_lossy().to_string();
                    if name.starts_with("__MACOSX") || name.ends_with(".DS_Store") {
                        continue;
                    }
                    let mut comps = rel.components();
                    let first = comps.next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default();
                    if comps.next().is_none() && !f.is_dir() {
                        top_level_files = true;
                    }
                    tops.insert(first);
                    let dest = staging.join("unpacked").join(&rel);
                    if f.is_dir() {
                        std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
                        continue;
                    }
                    total += f.size();
                    if total > MAX_UNPACKED {
                        return Err("The archive unpacks to more than 512 MB.".into());
                    }
                    if let Some(d) = dest.parent() {
                        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                    }
                    // Links inside archives are written as plain files, never followed.
                    let mut buf = Vec::with_capacity(f.size().min(MAX_UNPACKED) as usize);
                    f.by_ref().take(MAX_UNPACKED).read_to_end(&mut buf).map_err(|e| e.to_string())?;
                    std::fs::write(&dest, &buf).map_err(|e| e.to_string())?;
                }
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
            let target = plugins_dir.join(&slug);
            let mut replaced = false;
            if target.exists() || plugins_dir.join(format!("{slug}.php")).exists() {
                if !replace {
                    return Err(format!("A plugin folder named “{slug}” already exists. Tick “Replace the existing plugin” to update it."));
                }
                if self.is_active(&slug) {
                    return Err(format!("“{slug}” is active. Deactivate it before replacing it."));
                }
                if target.exists() {
                    std::fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
                }
                replaced = true;
            }
            std::fs::rename(&root, &target).map_err(|e| format!("Could not move the plugin into place: {e}"))?;
            let warning = compatibility_warning(&target, &manifest.runtime);
            Ok(Installed { slug, name: manifest.name, replaced, warning })
        })();
        let _ = std::fs::remove_dir_all(&staging);
        if let Ok(i) = &result {
            crate::hooks::do_action(app, "upgrader_process_complete", &[serde_json::json!({"type": "plugin", "action": if i.replaced { "update" } else { "install" }, "plugins": [i.slug]})]);
            app.log(&format!("plugin {} installed from upload", i.slug));
        }
        result
    }

    pub fn info(&self, app: &App, slug: &str) -> Option<PluginInfo> {
        self.find(app, slug)
    }
}

/// PHP plugins that lean on WordPress internals beyond the SDK won't run; say so up front.
fn compatibility_warning(dir: &Path, runtime: &str) -> Option<String> {
    if runtime != "stdio" && !runtime.is_empty() {
        return None;
    }
    let mut php_files = 0usize;
    let mut internals = Vec::new();
    let markers = ["$wpdb", "WP_Query", "dbDelta(", "WC_", "WP_List_Table", "register_block_type_from_metadata", "wp_enqueue_script"];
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
