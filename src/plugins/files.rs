//! Private files for plugins: invoices, digital downloads, exports, generated images, caches of
//! fetched data. Each plugin gets its own folder, `rp-content/plugin-files/<slug>/`, which is
//! never served directly; a plugin hands a file to a visitor from one of its pages or routes
//! (`{"file": "invoices/42.pdf"}`) after its own checks (bought it? signed in?).
//!
//! Host operations (no permission needed: a plugin only reaches its own folder):
//! `file_put {path, data | data_base64}`, `file_get {path, base64}`, `file_delete {path}`,
//! `file_list {prefix}`, `file_exists {path}`. Paths are relative, made of letters, digits,
//! `.`, `-` and `_` (folders with `/`), at most 8 levels deep. Limits: 50 MB a file, 2 GB a plugin
//! (`plugin_files_quota_mb` option), 10 MB read through the API at once.
//!
//! A plugin's own programs can write in this folder while the server works in it (swap a folder
//! for a link between a check and the use). On Unix every step is therefore opened relative to a
//! handle on the folder before it, never following a link (`O_NOFOLLOW`), and the file is read,
//! written and renamed through those handles. Windows checks each part of the path for links
//! before using it (no handle-relative opening there; plugin programs aren't sandboxed on Windows).

use crate::app::App;
use base64::Engine;
use serde_json::{json, Value};
use std::path::PathBuf;

const MAX_FILE: usize = 50 << 20;
const MAX_READ: u64 = 10 << 20;
/// A file handed to a visitor is read into memory: keep it to what the server can hold.
const MAX_SEND: u64 = 512 << 20;

pub fn root(app: &App) -> PathBuf {
    app.cfg.content_path().join("plugin-files")
}

fn slug_ok(slug: &str) -> bool {
    !slug.is_empty() && slug.len() <= 100 && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !slug.starts_with('-')
}

pub fn dir(app: &App, slug: &str) -> Option<PathBuf> {
    slug_ok(slug).then(|| root(app).join(slug))
}

/// A safe relative path inside the plugin's folder.
pub fn clean(path: &str) -> Result<String, String> {
    let p = path.trim().trim_matches('/');
    if p.is_empty() || p.len() > 300 {
        return Err("Give a file path (up to 300 characters).".into());
    }
    let segs: Vec<&str> = p.split('/').collect();
    if segs.len() > 8 {
        return Err("At most 8 folders deep.".into());
    }
    for s in &segs {
        if s.is_empty() || s.starts_with('.') || s.len() > 120 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
            return Err(format!("“{path}” isn't a valid file path: use letters, digits, . - and _, with / between folders."));
        }
    }
    Ok(segs.join("/"))
}

fn quota(app: &App) -> u64 {
    (app.opt_i64("plugin_files_quota_mb", 2048).max(1) as u64) << 20
}

/// Total size of a folder (files only, no symlinks followed).
pub fn size_of(dir: &std::path::Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                total += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    total
}

const NOT_ALLOWED: &str = "That path isn't allowed.";

/// A plugin's private file to attach to an email (at most 10 MB; never through a link).
pub fn attachment(app: &App, slug: &str, path: &str) -> Result<(String, String, Vec<u8>), String> {
    let rel = clean(path)?;
    let bytes = read_file(app, slug, &rel, MAX_READ).map_err(|e| match e {
        ReadErr::Missing => format!("The attachment {rel} doesn't exist."),
        ReadErr::TooBig => format!("The attachment {rel} is larger than 10 MB."),
        ReadErr::Other(e) => e,
    })?;
    let ctype = mime_guess::from_path(&rel).first_or_octet_stream().to_string();
    let name: String = rel.rsplit('/').next().unwrap_or("file").chars().take(150).collect();
    Ok((name, ctype, bytes))
}

/// What a plugin may publish: styles, fonts and images (never scripts, pages or SVG).
pub const PUBLIC_TYPES: &[&str] = &["css", "woff", "woff2", "ttf", "otf", "png", "jpg", "jpeg", "gif", "webp", "avif"];

/// The address of a public file, changing with its content: `style.3fa9c1d2e0.css`, or `?v=` for
/// other types.
pub fn public_url(app: &App, slug: &str, rel: &str) -> String {
    let file = dir(app, slug).map(|d| d.join("_public").join(rel));
    let h = file.as_deref().and_then(crate::fingerprint::hash);
    let base = format!("/rp-content/plugin-public/{slug}/");
    match h {
        Some(h) if rel.ends_with(".css") => app.home_url(&format!("{base}{}.{h}.css", rel.trim_end_matches(".css"))),
        Some(h) => app.home_url(&format!("{base}{rel}?v={h}")),
        None => app.home_url(&format!("{base}{rel}")),
    }
}

/// Why a file couldn't be read.
enum ReadErr {
    Missing,
    TooBig,
    Other(String),
}

/// Handle-relative file operations that never follow a link (Unix).
#[cfg(unix)]
pub(crate) mod at {
    use std::ffi::CString;
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::path::Path;

    const DIR: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

    fn name(s: &str) -> io::Result<CString> {
        CString::new(s).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    fn owned(r: libc::c_int) -> io::Result<OwnedFd> {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: a new descriptor the kernel just returned, owned by nobody else.
            Ok(unsafe { OwnedFd::from_raw_fd(r) })
        }
    }

    fn done(r: libc::c_int) -> io::Result<()> {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// A link where a folder or file should be (or a file where a folder should be).
    pub fn is_link_error(e: &io::Error) -> bool {
        matches!(e.raw_os_error(), Some(libc::ELOOP) | Some(libc::ENOTDIR) | Some(libc::EMLINK))
    }

    pub fn open_root(p: &Path) -> io::Result<OwnedFd> {
        use std::os::unix::ffi::OsStrExt;
        let c = CString::new(p.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: a valid C string; the result is checked.
        owned(unsafe { libc::open(c.as_ptr(), DIR) })
    }

    pub fn subdir(parent: &OwnedFd, seg: &str, create: bool) -> io::Result<OwnedFd> {
        let c = name(seg)?;
        if create {
            // SAFETY: a valid descriptor and C string.
            let r = unsafe { libc::mkdirat(parent.as_raw_fd(), c.as_ptr(), 0o755) };
            if r < 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(libc::EEXIST) {
                    return Err(e);
                }
            }
        }
        // SAFETY: as above.
        owned(unsafe { libc::openat(parent.as_raw_fd(), c.as_ptr(), DIR) })
    }

    pub fn open(dir: &OwnedFd, seg: &str, flags: libc::c_int) -> io::Result<File> {
        let c = name(seg)?;
        // SAFETY: as above; the mode is only read with O_CREAT.
        let fd = owned(unsafe { libc::openat(dir.as_raw_fd(), c.as_ptr(), flags | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o644 as libc::c_uint) })?;
        Ok(File::from(fd))
    }

    /// Size of a regular file (None: missing, a link, a folder or anything else).
    pub fn file_size(dir: &OwnedFd, seg: &str) -> Option<u64> {
        let c = name(seg).ok()?;
        let mut st = std::mem::MaybeUninit::<libc::stat>::zeroed();
        // SAFETY: a valid descriptor, C string and buffer for one stat.
        if unsafe { libc::fstatat(dir.as_raw_fd(), c.as_ptr(), st.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return None;
        }
        // SAFETY: fstatat filled it.
        let st = unsafe { st.assume_init() };
        ((st.st_mode & libc::S_IFMT) == libc::S_IFREG).then_some(st.st_size as u64)
    }

    pub fn rename(dir: &OwnedFd, from: &str, to: &str) -> io::Result<()> {
        let (a, b) = (name(from)?, name(to)?);
        // SAFETY: valid descriptors and C strings.
        done(unsafe { libc::renameat(dir.as_raw_fd(), a.as_ptr(), dir.as_raw_fd(), b.as_ptr()) })
    }

    /// The parts of a relative path (`a/b/c`); refuses empty, `..` and absolute paths.
    fn segments(rel: &str) -> io::Result<Vec<&str>> {
        let segs: Vec<&str> = rel.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".").collect();
        if segs.is_empty() || segs.contains(&"..") || rel.starts_with('/') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a relative path"));
        }
        Ok(segs)
    }

    /// The folder holding `rel` under `root`, opened one folder at a time without following a
    /// link (`create` makes missing folders), and the file's name.
    pub fn parent_under(root: &Path, rel: &str, create: bool) -> io::Result<(OwnedFd, String)> {
        let segs = segments(rel)?;
        let mut dir = open_root(root)?;
        for s in &segs[..segs.len() - 1] {
            dir = subdir(&dir, s, create)?;
        }
        Ok((dir, segs[segs.len() - 1].to_string()))
    }

    /// Open the regular file `rel` under `root` for reading, never through a link anywhere on
    /// the way (each folder is opened from the one before), and without blocking on a FIFO.
    pub fn open_file_under(root: &Path, rel: &str) -> io::Result<File> {
        let (dir, file) = parent_under(root, rel, false)?;
        let f = open(&dir, &file, libc::O_RDONLY | libc::O_NONBLOCK)?;
        if !f.metadata()?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"));
        }
        Ok(f)
    }

    /// A regular file's bytes, read as `open_file_under` opens it.
    pub fn read_under(root: &Path, rel: &str) -> io::Result<Vec<u8>> {
        use std::io::Read;
        let mut buf = Vec::new();
        open_file_under(root, rel)?.read_to_end(&mut buf)?;
        Ok(buf)
    }

    pub fn unlink(dir: &OwnedFd, seg: &str, folder: bool) -> io::Result<()> {
        let c = name(seg)?;
        // SAFETY: as above.
        done(unsafe { libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), if folder { libc::AT_REMOVEDIR } else { 0 }) })
    }
}

/// A file's place in the plugin's folder: a handle on each folder on the way (`dirs[i]` holds
/// `segs[i]`), so the last one holds the file.
#[cfg(unix)]
struct Place {
    dirs: Vec<std::os::fd::OwnedFd>,
    segs: Vec<String>,
}

#[cfg(unix)]
impl Place {
    fn parent(&self) -> &std::os::fd::OwnedFd {
        self.dirs.last().expect("the plugin's folder")
    }
    fn name(&self) -> &str {
        self.segs.last().map(|s| s.as_str()).unwrap_or("")
    }
}

/// Open the folders down to the file, refusing links; `create` makes missing folders.
/// Err(None): something on the way doesn't exist.
#[cfg(unix)]
fn place(app: &App, slug: &str, path: &str, create: bool) -> Result<Place, Option<String>> {
    let base = dir(app, slug).ok_or_else(|| Some("Bad plugin.".to_string()))?;
    let rel = clean(path).map_err(Some)?;
    if create {
        std::fs::create_dir_all(&base).map_err(|e| Some(e.to_string()))?;
    }
    let why = |e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::NotFound {
            None
        } else if at::is_link_error(&e) {
            Some(NOT_ALLOWED.to_string())
        } else {
            Some(e.to_string())
        }
    };
    let segs: Vec<String> = rel.split('/').map(String::from).collect();
    let mut dirs = vec![at::open_root(&base).map_err(why)?];
    for seg in &segs[..segs.len() - 1] {
        let next = at::subdir(dirs.last().expect("root"), seg, create).map_err(why)?;
        dirs.push(next);
    }
    Ok(Place { dirs, segs })
}

/// The file's path on disk, refusing anything that resolves outside the folder (symlinks).
#[cfg(not(unix))]
fn resolve(app: &App, slug: &str, path: &str) -> Result<PathBuf, String> {
    let base = dir(app, slug).ok_or("Bad plugin.")?;
    let rel = clean(path)?;
    let full = base.join(&rel);
    // Every existing part must be a real folder or file, never a link.
    let mut cur = base.clone();
    for seg in rel.split('/') {
        cur = cur.join(seg);
        if let Ok(m) = std::fs::symlink_metadata(&cur) {
            if m.file_type().is_symlink() {
                return Err(NOT_ALLOWED.into());
            }
        }
    }
    Ok(full)
}

/// A regular file's bytes, at most `max`.
fn read_file(app: &App, slug: &str, path: &str, max: u64) -> Result<Vec<u8>, ReadErr> {
    #[cfg(unix)]
    {
        use std::io::Read;
        let p = place(app, slug, path, false).map_err(|e| e.map(ReadErr::Other).unwrap_or(ReadErr::Missing))?;
        // Non-blocking, so a pipe planted under the name can't hold the server up.
        let f = at::open(p.parent(), p.name(), libc::O_RDONLY | libc::O_NONBLOCK).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ReadErr::Missing
            } else if at::is_link_error(&e) {
                ReadErr::Other(NOT_ALLOWED.into())
            } else {
                ReadErr::Other(e.to_string())
            }
        })?;
        let m = f.metadata().map_err(|_| ReadErr::Missing)?;
        if !m.is_file() {
            return Err(ReadErr::Missing);
        }
        if m.len() > max {
            return Err(ReadErr::TooBig);
        }
        let mut bytes = Vec::with_capacity(m.len() as usize);
        f.take(max + 1).read_to_end(&mut bytes).map_err(|e| ReadErr::Other(e.to_string()))?;
        if bytes.len() as u64 > max {
            return Err(ReadErr::TooBig);
        }
        Ok(bytes)
    }
    #[cfg(not(unix))]
    {
        let full = resolve(app, slug, path).map_err(ReadErr::Other)?;
        let m = std::fs::metadata(&full).map_err(|_| ReadErr::Missing)?;
        if !m.is_file() {
            return Err(ReadErr::Missing);
        }
        if m.len() > max {
            return Err(ReadErr::TooBig);
        }
        std::fs::read(&full).map_err(|e| ReadErr::Other(e.to_string()))
    }
}

fn exists(app: &App, slug: &str, path: &str) -> bool {
    #[cfg(unix)]
    {
        place(app, slug, path, false).is_ok_and(|p| at::file_size(p.parent(), p.name()).is_some())
    }
    #[cfg(not(unix))]
    {
        resolve(app, slug, path).map(|f| f.is_file()).unwrap_or(false)
    }
}

fn delete(app: &App, slug: &str, path: &str) -> Result<bool, String> {
    if app.read_only() {
        return Err(crate::db::READ_ONLY_ERROR.into());
    }
    #[cfg(unix)]
    {
        let p = match place(app, slug, path, false) {
            Ok(p) => p,
            Err(None) => return Ok(false),
            Err(Some(e)) => return Err(e),
        };
        let existed = at::file_size(p.parent(), p.name()).is_some() && at::unlink(p.parent(), p.name(), false).is_ok();
        // Empty folders left behind go too (never the plugin's folder itself).
        for i in (1..p.dirs.len()).rev() {
            if at::unlink(&p.dirs[i - 1], &p.segs[i - 1], true).is_err() {
                break;
            }
        }
        Ok(existed)
    }
    #[cfg(not(unix))]
    {
        let full = resolve(app, slug, path)?;
        let existed = full.is_file() && std::fs::remove_file(&full).is_ok();
        let base = dir(app, slug).ok_or("Bad plugin.")?;
        let mut d = full.parent().map(|p| p.to_path_buf());
        while let Some(p) = d {
            if p == base || std::fs::remove_dir(&p).is_err() {
                break;
            }
            d = p.parent().map(|x| x.to_path_buf());
        }
        Ok(existed)
    }
}

fn put(app: &App, slug: &str, path: &str, data: &[u8]) -> Result<(), String> {
    if app.read_only() {
        return Err(crate::db::READ_ONLY_ERROR.into());
    }
    let base = dir(app, slug).ok_or("Bad plugin.")?;
    let over = |old: u64| size_of(&base).saturating_sub(old) + data.len() as u64 > quota(app);
    let too_much = || format!("The plugin's files would pass its quota of {}.", crate::util::size_format(quota(app)));
    #[cfg(unix)]
    {
        use std::io::Write;
        let p = place(app, slug, path, true).map_err(|e| e.unwrap_or_else(|| "No such folder.".into()))?;
        if over(at::file_size(p.parent(), p.name()).unwrap_or(0)) {
            return Err(too_much());
        }
        // Write beside it and rename, so a reader never sees half a file.
        let tmp = std::path::Path::new(p.name()).with_extension(format!("tmp-{}", crate::util::random_token(8))).to_string_lossy().to_string();
        let written = at::open(p.parent(), &tmp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL).and_then(|mut f| f.write_all(data)).and_then(|_| at::rename(p.parent(), &tmp, p.name()));
        if let Err(e) = written {
            let _ = at::unlink(p.parent(), &tmp, false);
            return Err(e.to_string());
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let full = resolve(app, slug, path)?;
        if over(std::fs::metadata(&full).map(|m| m.len()).unwrap_or(0)) {
            return Err(too_much());
        }
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = full.with_extension(format!("tmp-{}", crate::util::random_token(8)));
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &full).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }
}

pub fn plugin_op(app: &App, slug: &str, op: &Value) -> Value {
    match run(app, slug, op) {
        Ok(v) => v,
        Err(e) => json!({"error": e}),
    }
}

fn run(app: &App, slug: &str, op: &Value) -> Result<Value, String> {
    let path = op["path"].as_str().unwrap_or("");
    match op["op"].as_str().unwrap_or("") {
        "file_put" => {
            let data: Vec<u8> = match (op["data_base64"].as_str(), &op["data"]) {
                (Some(b), _) => base64::engine::general_purpose::STANDARD.decode(b.trim()).map_err(|_| "data_base64 isn't valid base64.".to_string())?,
                (None, Value::String(s)) => s.as_bytes().to_vec(),
                (None, Value::Null) => return Err("Give data or data_base64.".into()),
                (None, other) => other.to_string().into_bytes(),
            };
            if data.len() > MAX_FILE {
                return Err("A file can be at most 50 MB.".into());
            }
            put(app, slug, path, &data)?;
            Ok(json!({"ok": true, "size": data.len()}))
        }
        "file_get" => {
            let bytes = read_file(app, slug, path, MAX_READ).map_err(|e| match e {
                ReadErr::Missing => "No such file.".to_string(),
                ReadErr::TooBig => "The file is larger than 10 MB; send it to the visitor with {\"file\": …} instead of reading it.".to_string(),
                ReadErr::Other(e) => e,
            })?;
            if op["base64"] == true {
                Ok(json!({"data_base64": base64::engine::general_purpose::STANDARD.encode(&bytes), "size": bytes.len()}))
            } else {
                let size = bytes.len();
                match String::from_utf8(bytes) {
                    Ok(s) => Ok(json!({"data": s, "size": size})),
                    Err(_) => Err("The file isn't text; read it with base64: true.".into()),
                }
            }
        }
        "file_exists" => Ok(json!({"value": exists(app, slug, path)})),
        "file_delete" => Ok(json!({"deleted": delete(app, slug, path)?})),
        // Public files (a builder's generated CSS, self-hosted fonts, images): kept in the private
        // folder's `_public/` and served at /rp-content/plugin-public/<slug>/<path>, only these
        // types. The answer's `url` changes with the content (CSS gets a hashed name).
        "public_file_put" => {
            let rel = clean(path)?;
            let ext = rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if !PUBLIC_TYPES.contains(&ext.as_str()) || !rel.contains('.') {
                return Err(format!("Public files are {}; keep anything else private.", PUBLIC_TYPES.join(", ")));
            }
            let data: Vec<u8> = match (op["data_base64"].as_str(), &op["data"]) {
                (Some(b), _) => base64::engine::general_purpose::STANDARD.decode(b.trim()).map_err(|_| "data_base64 isn't valid base64.".to_string())?,
                (None, Value::String(s)) => s.as_bytes().to_vec(),
                _ => return Err("Give data or data_base64.".into()),
            };
            if data.len() > 10 << 20 {
                return Err("A public file can be at most 10 MB.".into());
            }
            put(app, slug, &format!("_public/{rel}"), &data)?;
            Ok(json!({"ok": true, "size": data.len(), "url": public_url(app, slug, &rel)}))
        }
        "public_file_delete" => Ok(json!({"deleted": delete(app, slug, &format!("_public/{}", clean(path)?))?})),
        "public_file_url" => {
            let rel = clean(path)?;
            Ok(json!({"url": public_url(app, slug, &rel), "exists": exists(app, slug, &format!("_public/{rel}"))}))
        }
        "file_list" => {
            let base = dir(app, slug).ok_or("Bad plugin.")?;
            let prefix = op["prefix"].as_str().unwrap_or("").trim_matches('/').to_string();
            let mut out = Vec::new();
            let mut stack = vec![base.clone()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let Ok(ft) = e.file_type() else { continue };
                    let p = e.path();
                    if ft.is_dir() {
                        stack.push(p);
                    } else if ft.is_file() {
                        let rel = p.strip_prefix(&base).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                        if rel.contains(".tmp-") || !rel.starts_with(&prefix) {
                            continue;
                        }
                        let m = e.metadata().ok();
                        out.push(json!({"path": rel, "size": m.as_ref().map(|m| m.len()).unwrap_or(0), "modified": m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)}));
                        if out.len() >= 5000 {
                            return Ok(json!({"files": out, "truncated": true}));
                        }
                    }
                }
            }
            out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
            Ok(json!({"files": out}))
        }
        other => Err(format!("Unknown operation {other}.")),
    }
}

/// A plugin page or route answered `{"file": "…"}`: the file from the plugin's folder, with a
/// content type from its name (or the plugin's), downloaded under `download_name` unless `inline`.
pub fn response(app: &App, slug: &str, res: &serde_json::Map<String, Value>, status: u16) -> Result<crate::http::Resp, String> {
    let path = res.get("file").and_then(|f| f.as_str()).unwrap_or("");
    let rel = clean(path)?;
    let bytes = read_file(app, slug, &rel, MAX_SEND).map_err(|e| match e {
        ReadErr::Missing => format!("The plugin's file {path} doesn't exist."),
        ReadErr::TooBig => format!("The plugin's file {path} can't be sent."),
        ReadErr::Other(e) => e,
    })?;
    let ctype = mime_guess::from_path(&rel).first_or_octet_stream().to_string();
    // Never let a stored file run as a page on the site's address.
    let ctype = if ctype.contains("html") || ctype.contains("xml") || ctype.contains("javascript") || ctype.contains("svg") { "application/octet-stream".to_string() } else { ctype };
    let file_name = rel.rsplit('/').next().unwrap_or("download").to_string();
    let name = res.get("download_name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).map(String::from).unwrap_or(file_name);
    let ascii: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).take(150).collect();
    let inline = res.get("inline") == Some(&json!(true)) && (ctype.starts_with("image/") || ctype == "application/pdf" || ctype.starts_with("video/") || ctype.starts_with("audio/"));
    let disposition = format!("{}; filename=\"{ascii}\"; filename*=UTF-8''{}", if inline { "inline" } else { "attachment" }, crate::util::url_encode(&name.chars().take(150).collect::<String>()));
    Ok(crate::http::Resp::new(status, &ctype, bytes).header("Content-Disposition", &disposition).header("X-Content-Type-Options", "nosniff").header("Cache-Control", "private, no-store"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn paths() {
        assert_eq!(super::clean("invoices/2026/42.pdf").unwrap(), "invoices/2026/42.pdf");
        assert_eq!(super::clean("/a.txt/").unwrap(), "a.txt");
        for bad in ["", "../x", "a/../b", ".env", "a/.git/x", "a b", "a//b", "a\\b", "x\0y"] {
            assert!(super::clean(bad).is_err(), "{bad:?}");
        }
    }

    /// A link anywhere in a plugin file's path is never followed, for reading, writing, sending
    /// or deleting: a plugin program could swap a folder for one between a check and the use
    /// (audit 2026-12). Opening goes step by step from the plugin's folder with O_NOFOLLOW.
    #[cfg(unix)]
    #[test]
    fn links_in_plugin_files_are_refused() {
        use serde_json::json;
        let root = std::env::temp_dir().join(format!("rp-pfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = crate::config::Config::load_or_create(&root).unwrap();
        crate::testsite::database(&mut cfg);
        let app = crate::app::App::new(cfg).unwrap();
        let app: &crate::app::App = &app;
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "s3cret").unwrap();
        let mine = super::dir(app, "pf").unwrap();
        std::fs::create_dir_all(mine.join("real")).unwrap();
        std::os::unix::fs::symlink(&outside, mine.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), mine.join("file.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, mine.join("real/deeper")).unwrap();
        let op = |v: serde_json::Value| super::plugin_op(app, "pf", &v);
        // Normal use still works.
        assert_eq!(op(json!({"op": "file_put", "path": "real/a/b.txt", "data": "hi"}))["ok"], true);
        assert_eq!(op(json!({"op": "file_get", "path": "real/a/b.txt"}))["data"], "hi");
        assert_eq!(op(json!({"op": "file_exists", "path": "real/a/b.txt"}))["value"], true);
        // A link as a folder, as the file, or deeper down: refused.
        for p in ["link/secret.txt", "file.txt", "real/deeper/secret.txt"] {
            let got = op(json!({"op": "file_get", "path": p}));
            assert!(got["error"].is_string() && got.get("data").is_none(), "get {p}: {got}");
            assert_eq!(op(json!({"op": "file_exists", "path": p}))["value"], false, "{p}");
            let res = serde_json::Map::from_iter([("file".to_string(), json!(p))]);
            assert!(super::response(app, "pf", &res, 200).is_err(), "send {p}");
        }
        for p in ["link/new.txt", "real/deeper/new.txt", "link/x/new.txt"] {
            let got = op(json!({"op": "file_put", "path": p, "data": "pwned"}));
            assert!(got["error"].is_string(), "put {p}: {got}");
        }
        assert_ne!(op(json!({"op": "file_delete", "path": "link/secret.txt"}))["deleted"], true);
        assert!(std::fs::read_dir(&outside).unwrap().count() == 1, "nothing written or removed outside");
        assert_eq!(std::fs::read_to_string(outside.join("secret.txt")).unwrap(), "s3cret");
        // Writing over a link replaces the link, never the file it points to.
        assert_eq!(op(json!({"op": "file_put", "path": "file.txt", "data": "mine"}))["ok"], true);
        assert_eq!(std::fs::read_to_string(outside.join("secret.txt")).unwrap(), "s3cret");
        assert!(!std::fs::symlink_metadata(mine.join("file.txt")).unwrap().file_type().is_symlink());
        // Deleting removes empty folders up to (not including) the plugin's folder.
        assert_eq!(op(json!({"op": "file_delete", "path": "real/a/b.txt"}))["deleted"], true);
        assert!(!mine.join("real/a").exists() && mine.join("real").is_dir() && mine.is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod public_tests {
    use serde_json::json;

    /// Public files: only styles, fonts and images; served at plugin-public/ with a hashed CSS name
    /// and a year's cache; the private folder never becomes reachable through it.
    #[test]
    fn public_files_are_served_private_ones_never() {
        let app = crate::testsite::site("plugin-public");
        let op = |v: serde_json::Value| super::plugin_op(&app, "zz-builder", &v);
        let put = op(json!({"op": "public_file_put", "path": "css/post-7.css", "data": "body{color:red}"}));
        let url = put["url"].as_str().expect("url").to_string();
        assert!(url.contains("/rp-content/plugin-public/zz-builder/css/post-7.") && url.ends_with(".css") && !url.ends_with("post-7.css"), "{url}");
        for bad in ["x.html", "x.svg", "x.js", "x.php", "noext"] {
            assert!(op(json!({"op": "public_file_put", "path": bad, "data": "x"}))["error"].is_string(), "{bad}");
        }
        op(json!({"op": "file_put", "path": "invoices/7.pdf", "data": "secret"}));
        op(json!({"op": "file_put", "path": "_public/leak.html", "data": "<script>1</script>"}));
        let path = url.split("://").nth(1).and_then(|u| u.find('/').map(|i| u[i..].to_string())).unwrap();
        let r = crate::media::serve_static(&app, &path).expect("served");
        assert_eq!(r.status, 200);
        assert!(r.headers.iter().any(|(k, v)| k == "Cache-Control" && v.contains("immutable")));
        assert!(r.headers.iter().any(|(k, v)| k == "X-Content-Type-Options" && v == "nosniff"));
        assert!(crate::media::serve_static(&app, "/rp-content/plugin-public/zz-builder/css/post-7.css").is_some());
        for never in [
            "/rp-content/plugin-files/zz-builder/invoices/7.pdf",
            "/rp-content/plugin-files/zz-builder/_public/css/post-7.css",
            "/rp-content/plugin-public/zz-builder/invoices/7.pdf",
            "/rp-content/plugin-public/zz-builder/leak.html",
            "/rp-content/plugin-public/zz-builder/../zz-builder/invoices/7.pdf",
        ] {
            assert!(crate::media::serve_static(&app, never).is_none(), "{never}");
        }
        assert_eq!(op(json!({"op": "public_file_delete", "path": "css/post-7.css"}))["deleted"], true);
        assert!(crate::media::serve_static(&app, "/rp-content/plugin-public/zz-builder/css/post-7.css").is_none());
    }
}
