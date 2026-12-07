//! Zip packages of themes and plugins: export (download, backup, move to another site) and the
//! safe unpacking used when installing them.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

/// Files every unpack leaves out: macOS archive litter. A whole path component, never a prefix,
/// so `__MACOSXevil.php` is kept (and signed); the plugin signature skips exactly the same paths.
pub fn junk(rel: &std::path::Path) -> bool {
    rel.components().any(|c| c.as_os_str() == "__MACOSX") || rel.file_name().is_some_and(|n| n == ".DS_Store")
}

pub const MAX_FILES: usize = 20_000;
pub const MAX_UNPACKED: u64 = 512 << 20;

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
    let stamp =
        zip::DateTime::from_date_and_time(now.year().clamp(1980, 2107) as u16, now.month() as u8, now.day() as u8, now.hour() as u8, now.minute() as u8, now.second() as u8).unwrap_or_default();
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).unix_permissions(0o644).last_modified_time(stamp);
    for (name, dir) in items {
        if dir.is_file() {
            let fname = dir.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let data = read_listed(dir.parent().ok_or("no folder")?, &fname)?;
            // An empty name puts the file at the top of the archive.
            zip.start_file(if name.is_empty() { fname } else { format!("{name}/{fname}") }, opts).map_err(|e| e.to_string())?;
            zip.write_all(&data).map_err(|e| e.to_string())?;
            continue;
        }
        // The package's own folder may be a link the owner made; nothing inside it is followed.
        let root = crate::config::real_path(dir).map_err(|e| e.to_string())?;
        for rel in files(&root) {
            let data = read_listed(&root, &rel.to_string_lossy())?;
            zip.start_file(format!("{name}/{}", rel.to_string_lossy().replace('\\', "/")), opts).map_err(|e| e.to_string())?;
            zip.write_all(&data).map_err(|e| e.to_string())?;
        }
    }
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

/// A file listed earlier, read without following a link anywhere under `root` (a folder swapped
/// for a link after listing is refused) and without blocking on a FIFO.
pub fn read_listed(root: &Path, rel: &str) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    {
        crate::plugins::files::at::read_under(root, rel).map_err(|e| format!("{rel}: {e} (links are not followed)"))
    }
    #[cfg(not(unix))]
    {
        let mut cur = root.to_path_buf();
        for c in Path::new(rel).components() {
            cur.push(c);
            if std::fs::symlink_metadata(&cur).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
                return Err(format!("{rel}: links are not followed"));
            }
        }
        std::fs::read(root.join(rel)).map_err(|e| format!("{rel}: {e}"))
    }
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
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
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
            return Err(format!("The archive contains an unsafe path: {}", f.name().unwrap_or_default()));
        };
        let name = rel.to_string_lossy().to_string();
        if junk(std::path::Path::new(&name)) {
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
        if total + f.size() > MAX_UNPACKED {
            return Err("The archive unpacks to more than 512 MB.".into());
        }
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        // Links inside archives are written as plain files, never followed. What is actually
        // read counts, not the size the archive claims (a zip bomb can claim 0 bytes).
        let mut buf = Vec::with_capacity(f.size().min(16 << 20) as usize);
        f.by_ref().take(MAX_UNPACKED - total + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        total += buf.len() as u64;
        if total > MAX_UNPACKED {
            return Err("The archive unpacks to more than 512 MB.".into());
        }
        std::fs::write(&out, &buf).map_err(|e| e.to_string())?;
    }
    if tops.len() == 1 && !top_level_files {
        let top = tops.into_iter().next().unwrap();
        Ok((dest.join(&top), Some(top)))
    } else {
        Ok((dest.to_path_buf(), None))
    }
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

#[cfg(test)]
mod bomb_tests {
    use std::io::Write;

    /// A zip whose entry claims 0 bytes but holds more: the real size counts.
    fn lying_zip(real: usize) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file("pkg/big.bin", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        w.write_all(&vec![0u8; real]).unwrap();
        let mut data = w.finish().unwrap().into_inner();
        // Rewrite the uncompressed size to 0 in the local header (offset 22) and the central
        // directory entry (offset 24 after its signature).
        data[22..26].copy_from_slice(&0u32.to_le_bytes());
        let cd = data.windows(4).rposition(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap();
        data[cd + 24..cd + 28].copy_from_slice(&0u32.to_le_bytes());
        data
    }

    #[test]
    fn real_size_counts_not_the_claimed_one() {
        let dir = std::env::temp_dir().join(format!("rp-bomb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data = lying_zip((super::MAX_UNPACKED + 1024) as usize);
        assert!(data.len() < 2 << 20, "the test zip itself stays small");
        let r = super::unpack(&data, &dir);
        assert!(r.is_err(), "{r:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
