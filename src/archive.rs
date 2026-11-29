//! Zip packages of themes and plugins: export (download, backup, move to another site) and the
//! safe unpacking used when installing them.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_FILES: usize = 20_000;
const MAX_UNPACKED: u64 = 512 << 20;

/// Files under `dir` (relative, sorted), skipping hidden files, links, and folders that are
/// build leftovers rather than part of the package.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == "target" {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(e.path());
            } else if let Ok(rel) = e.path().strip_prefix(dir) {
                out.push(rel.to_path_buf());
            }
        }
    }
    out.sort();
    out
}

/// Zip several folders, each under its own top-level name: `[(name, dir)]`. A `dir` that is a
/// file (a single-file plugin) goes in as `name/<file name>`.
pub fn pack(items: &[(String, PathBuf)]) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    let stamp = zip::DateTime::from_date_and_time(now.year().clamp(1980, 2107) as u16, now.month() as u8, now.day() as u8, now.hour() as u8, now.minute() as u8, now.second() as u8).unwrap_or_default();
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).unix_permissions(0o644).last_modified_time(stamp);
    for (name, dir) in items {
        if dir.is_file() {
            let fname = dir.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            zip.start_file(format!("{name}/{fname}"), opts).map_err(|e| e.to_string())?;
            zip.write_all(&std::fs::read(dir).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            continue;
        }
        for rel in files(dir) {
            let data = std::fs::read(dir.join(&rel)).map_err(|e| e.to_string())?;
            zip.start_file(format!("{name}/{}", rel.to_string_lossy().replace('\\', "/")), opts).map_err(|e| e.to_string())?;
            zip.write_all(&data).map_err(|e| e.to_string())?;
        }
    }
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

/// A relative path inside an archive with no `..`, root or drive parts (no "zip slip").
pub fn clean_path(p: &Path) -> Option<PathBuf> {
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

/// Unpack a zip into `dest` safely. Returns the folder holding the package: the single top
/// folder if there is one, else `dest` itself, plus that folder's name.
pub fn unpack(data: &[u8], dest: &Path) -> Result<(PathBuf, Option<String>), String> {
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
        let out = dest.join(&rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        total += f.size();
        if total > MAX_UNPACKED {
            return Err("The archive unpacks to more than 512 MB.".into());
        }
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        // Links inside archives are written as plain files, never followed.
        let mut buf = Vec::with_capacity(f.size().min(MAX_UNPACKED) as usize);
        f.by_ref().take(MAX_UNPACKED).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        std::fs::write(&out, &buf).map_err(|e| e.to_string())?;
    }
    if tops.len() == 1 && !top_level_files {
        let top = tops.into_iter().next().unwrap();
        Ok((dest.join(&top), Some(top)))
    } else {
        Ok((dest.to_path_buf(), None))
    }
}

/// Copy a folder (skipping hidden files and links).
pub fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for rel in files(from) {
        let dest = to.join(&rel);
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::copy(from.join(&rel), &dest).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn download(filename: &str, data: Vec<u8>) -> crate::http::Resp {
    crate::http::Resp::new(200, "application/zip", data)
        .header("Content-Disposition", &format!("attachment; filename=\"{}\"", filename.replace(['"', '\\', '\r', '\n'], "")))
        .header("Cache-Control", "no-store")
}

#[cfg(test)]
mod tests {
    #[test]
    fn pack_and_unpack() {
        let base = std::env::temp_dir().join(format!("rp-archive-test-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(src.join("templates")).unwrap();
        std::fs::write(src.join("style.css"), "/* Theme Name: T */").unwrap();
        std::fs::write(src.join("templates/index.html"), "hi").unwrap();
        std::fs::write(src.join(".secret"), "x").unwrap();
        let zip = super::pack(&[("mytheme".into(), src.clone())]).unwrap();
        let (root, top) = super::unpack(&zip, &base.join("out")).unwrap();
        assert_eq!(top.as_deref(), Some("mytheme"));
        assert!(root.join("templates/index.html").is_file());
        assert!(!root.join(".secret").exists());
        let _ = std::fs::remove_dir_all(base);
    }
}
