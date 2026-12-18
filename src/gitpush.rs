//! Push a folder to a branch of a Git repository over HTTPS (smart HTTP, receive-pack), with no
//! `git` program and no Git library: enough of Git to publish a static site.
//!
//! Each push makes one commit holding the folder exactly (the branch belongs to the publisher)
//! on top of the branch's current head. Objects the remote got from our last push are not sent
//! again; when someone else moved the branch, everything is sent (the server keeps what it
//! lacks). The pack is written to a file next to the state, so memory stays small whatever the
//! size of the site. The token travels only in the Authorization header: never in the URL, a
//! file, a log line or an error.

use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub struct Remote {
    /// `https://host/owner/repo(.git)`, checked with `check_url`.
    pub url: String,
    pub user: String,
    pub token: String,
    pub branch: String,
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// The new commit, None when the branch already held exactly this folder.
    pub commit: Option<String>,
    pub objects_sent: usize,
    pub bytes_sent: u64,
}

/// Largest file most hosts take (GitHub refuses files over 100 MB).
const MAX_FILE: u64 = 100 << 20;
const ZERO: &str = "0000000000000000000000000000000000000000";

/// A repository address a token may be sent to: `https://host/path`, no user, query or fragment.
/// Where it resolves is checked again when connecting (public addresses only).
pub fn check_url(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/');
    let bad = |why: &str| Err(format!("“{u}” can't be used: {why}"));
    let Ok(p) = url::Url::parse(u) else { return bad("not a web address") };
    if p.scheme() != "https" {
        return bad("only https:// addresses (the token must not travel unencrypted)");
    }
    let Some(host) = p.host_str().filter(|h| !h.is_empty()) else { return bad("no host") };
    if !p.username().is_empty() || p.password().is_some() {
        return bad("put the token in its own field, not in the address");
    }
    if p.query().is_some() || p.fragment().is_some() || p.path().trim_matches('/').is_empty() {
        return bad("give the repository's address, like https://github.com/me/site.git");
    }
    if host.parse::<std::net::IpAddr>().is_ok()
        || host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>().is_ok()
        || host == "localhost"
        || host.ends_with(".localhost")
        || !host.contains('.')
    {
        return bad("use the Git host's public name");
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return bad("spaces or control characters");
    }
    Ok(p.as_str().trim_end_matches('/').to_string())
}

/// A branch name Git and every host accept.
pub fn check_branch(b: &str) -> Result<(), String> {
    let ok = !b.is_empty()
        && b.len() <= 100
        && b.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
        && !b.starts_with(['-', '/', '.'])
        && !b.ends_with(['/', '.'])
        && !b.ends_with(".lock")
        && !b.contains("..")
        && !b.contains("//")
        && !b.contains("/.");
    if ok {
        Ok(())
    } else {
        Err(format!("“{b}” isn't a usable branch name (letters, digits, . _ - /)"))
    }
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct State {
    url: String,
    branch: String,
    commit: String,
    tree: String,
    /// Every object of the last pushed commit's tree.
    objects: BTreeSet<String>,
}

enum Obj {
    /// A file: its path (read again when packing) and size.
    Blob(PathBuf, u64),
    /// A tree's bytes.
    Tree(Vec<u8>),
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn object_id(kind: &str, data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(format!("{kind} {}\0", data.len()).as_bytes());
    h.update(data);
    hex(&h.finalize())
}

fn blob_id(path: &Path, size: u64) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha1::new();
    h.update(format!("blob {size}\0").as_bytes());
    let mut buf = vec![0u8; 64 * 1024];
    let mut n_total = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        n_total += n as u64;
        h.update(&buf[..n]);
    }
    if n_total != size {
        return Err(format!("{} changed while publishing; try again", path.display()));
    }
    Ok(hex(&h.finalize()))
}

/// Hash a folder as Git trees and blobs; returns the root tree's id.
fn build_tree(dir: &Path, objs: &mut BTreeMap<String, Obj>, depth: usize) -> Result<String, String> {
    if depth > 64 {
        return Err("folders nested too deep".into());
    }
    // Git orders entries by name, a folder as if its name ended in '/'.
    let mut entries: Vec<(Vec<u8>, &str, String)> = Vec::new();
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name == ".git" || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
        if meta.is_dir() {
            let id = build_tree(&e.path(), objs, depth + 1)?;
            entries.push((format!("{name}/").into_bytes(), "40000", format!("{name}\0{id}")));
        } else if meta.is_file() {
            if meta.len() > MAX_FILE {
                return Err(format!("{} is over 100 MB, more than Git hosts take", e.path().display()));
            }
            let id = blob_id(&e.path(), meta.len())?;
            objs.entry(id.clone()).or_insert(Obj::Blob(e.path(), meta.len()));
            entries.push((name.clone().into_bytes(), "100644", format!("{name}\0{id}")));
        }
        // Links and anything else: never followed, never published.
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut data = Vec::new();
    for (_, mode, rest) in &entries {
        let (name, id) = rest.split_once('\0').unwrap_or_default();
        data.extend_from_slice(format!("{mode} {name}\0").as_bytes());
        data.extend_from_slice(&unhex(id));
    }
    let id = object_id("tree", &data);
    objs.entry(id.clone()).or_insert(Obj::Tree(data));
    Ok(id)
}

fn pkt(s: &str) -> Vec<u8> {
    let mut v = format!("{:04x}", s.len() + 4).into_bytes();
    v.extend_from_slice(s.as_bytes());
    v
}

/// pkt-lines of a response (flushes skipped).
fn pkt_lines(mut b: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    while b.len() >= 4 {
        let Ok(n) = usize::from_str_radix(std::str::from_utf8(&b[..4]).unwrap_or("x"), 16) else { break };
        if n == 0 {
            b = &b[4..];
            continue;
        }
        if n < 4 || n > b.len() {
            break;
        }
        out.push(String::from_utf8_lossy(&b[4..n]).trim_end_matches('\n').to_string());
        b = &b[n..];
    }
    out
}

fn auth(r: &Remote) -> String {
    use base64::Engine;
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", r.user, r.token)))
}

/// Text from the server or the network, with the token taken out.
fn clean(r: &Remote, s: &str) -> String {
    // The token out first, then shortened: cut first, a token at the cut kept its first part.
    let mut s = s.to_string();
    if r.token.len() >= 4 {
        s = s.replace(&r.token, "••••");
        s = s.replace(auth(r).trim_start_matches("Basic "), "••••");
    }
    s.chars().filter(|c| !c.is_control() || *c == '\n').take(300).collect()
}

fn status_error(r: &Remote, status: u16) -> String {
    match status {
        401 => "The Git host refused the token: check it is right and hasn't expired.".into(),
        // GitHub answers 403 to a valid token without access to the files.
        403 => "The Git host refused the token: it can't write to this repository. GitHub: edit the token, add this repository and give it Contents: Read and write.".into(),
        404 => "Repository not found: check the address, and that the token can see it.".into(),
        s => clean(r, &format!("The Git host answered HTTP {s}.")),
    }
}

fn http_error(r: &Remote, e: ureq::Error, what: &str) -> String {
    match e {
        ureq::Error::StatusCode(c) => status_error(r, c),
        e => clean(r, &format!("{what}: {e}")),
    }
}

/// The branch's current commit on the remote (None: the branch doesn't exist yet).
fn remote_head(agent: &ureq::Agent, r: &Remote) -> Result<Option<String>, String> {
    let resp = agent
        .get(&format!("{}/info/refs?service=git-receive-pack", r.url))
        .header("Authorization", &auth(r))
        .header("User-Agent", "git/2.0 (RustPress)")
        .header("Git-Protocol", "version=0")
        .call()
        .map_err(|e| http_error(r, e, "Couldn't reach the Git host"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(status_error(r, status));
    }
    let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let body = resp.into_body().with_config().limit(8 << 20).read_to_vec().map_err(|e| clean(r, &e.to_string()))?;
    if ct != "application/x-git-receive-pack-advertisement" {
        return Err("That address isn't a Git repository the host lets us push to (no smart HTTP answer).".into());
    }
    let want = format!("refs/heads/{}", r.branch);
    let mut caps_ok = false;
    let mut head = None;
    for (i, line) in pkt_lines(&body).iter().enumerate() {
        if line.starts_with('#') {
            continue;
        }
        let (refpart, caps) = line.split_once('\0').unwrap_or((line.as_str(), ""));
        if !caps.is_empty() || i <= 1 {
            caps_ok |= caps.split(' ').any(|c| c == "report-status");
        }
        if let Some((id, name)) = refpart.split_once(' ') {
            if name == want && id.len() == 40 && id != ZERO {
                head = Some(id.to_string());
            }
        }
    }
    if !caps_ok {
        return Err("The Git host doesn't report push results; it can't be used.".into());
    }
    Ok(head)
}

/// Write the pack of `ids` (plus the commit) to `path`; returns its size.
fn write_pack(path: &Path, ids: &[String], objs: &BTreeMap<String, Obj>, commit: &[u8]) -> Result<u64, String> {
    use flate2::write::ZlibEncoder;
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    struct HashWriter<W: Write> {
        inner: W,
        h: Sha1,
        n: u64,
    }
    impl<W: Write> Write for HashWriter<W> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let n = self.inner.write(b)?;
            self.h.update(&b[..n]);
            self.n += n as u64;
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.inner.flush()
        }
    }
    let mut w = HashWriter { inner: std::io::BufWriter::new(f), h: Sha1::new(), n: 0 };
    let io = |e: std::io::Error| e.to_string();
    w.write_all(b"PACK").map_err(io)?;
    w.write_all(&2u32.to_be_bytes()).map_err(io)?;
    w.write_all(&((ids.len() + 1) as u32).to_be_bytes()).map_err(io)?;
    let header = |w: &mut HashWriter<_>, kind: u8, size: u64| -> std::io::Result<()> {
        let mut b = vec![(kind << 4) | (size & 0x0f) as u8];
        let mut rest = size >> 4;
        while rest > 0 {
            *b.last_mut().unwrap() |= 0x80;
            b.push((rest & 0x7f) as u8);
            rest >>= 7;
        }
        w.write_all(&b)
    };
    for id in ids {
        match &objs[id] {
            Obj::Tree(data) => {
                header(&mut w, 2, data.len() as u64).map_err(io)?;
                let mut z = ZlibEncoder::new(&mut w, flate2::Compression::default());
                z.write_all(data).map_err(io)?;
                z.finish().map_err(io)?;
            }
            Obj::Blob(p, size) => {
                header(&mut w, 3, *size).map_err(io)?;
                let mut f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
                let mut z = ZlibEncoder::new(&mut w, flate2::Compression::default());
                let copied = std::io::copy(&mut f, &mut z).map_err(io)?;
                z.finish().map_err(io)?;
                if copied != *size {
                    return Err(format!("{} changed while publishing; try again", p.display()));
                }
            }
        }
    }
    header(&mut w, 1, commit.len() as u64).map_err(io)?;
    let mut z = ZlibEncoder::new(&mut w, flate2::Compression::default());
    z.write_all(commit).map_err(io)?;
    z.finish().map_err(io)?;
    let sum = w.h.clone().finalize();
    w.inner.write_all(&sum).map_err(io)?;
    w.inner.flush().map_err(io)?;
    Ok(w.n + 20)
}

/// The address commits carry when the publisher's own isn't known.
pub const NO_EMAIL: &str = "publish@rustpress.invalid";

/// Push `dir` as the whole content of the branch. `state_dir` keeps what was pushed last (and
/// the pack while it is sent); it must be private to the site. `email` is the author's: a host
/// links the commit to the account that has it (GitHub: `<id>+<login>@users.noreply.github.com`).
pub fn push_dir(agent: &ureq::Agent, r: &Remote, dir: &Path, state_dir: &Path, message: &str, author: &str, email: &str) -> Result<Outcome, String> {
    if !(r.url.starts_with("https://") || cfg!(test) && r.url.starts_with("http://127.0.0.1:")) {
        return Err("Only https:// repository addresses.".into());
    }
    check_branch(&r.branch)?;
    std::fs::create_dir_all(state_dir).map_err(|e| e.to_string())?;
    let state_file = state_dir.join("state.json");
    let state: State = std::fs::read(&state_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut objs = BTreeMap::new();
    let tree = build_tree(dir, &mut objs, 0)?;
    let head = remote_head(agent, r)?;
    let ours = state.url == r.url && state.branch == r.branch && head.as_deref() == Some(state.commit.as_str()) && !state.commit.is_empty();
    if ours && state.tree == tree {
        return Ok(Outcome::default());
    }
    let have: &BTreeSet<String> = if ours { &state.objects } else { &BTreeSet::new() };
    let send: Vec<String> = objs.keys().filter(|id| !have.contains(*id)).cloned().collect();
    let now = chrono::Utc::now().timestamp();
    let author = author.replace(['<', '>', '\n', '\r'], "");
    let email = Some(email.trim()).filter(|e| e.contains('@') && !e.chars().any(|c| matches!(c, '<' | '>') || c.is_whitespace() || c.is_control())).unwrap_or(NO_EMAIL);
    let mut commit = format!("tree {tree}\n");
    if let Some(p) = &head {
        commit.push_str(&format!("parent {p}\n"));
    }
    let message: String = message.chars().filter(|c| !c.is_control() || *c == '\n').collect();
    commit.push_str(&format!("author {author} <{email}> {now} +0000\ncommitter {author} <{email}> {now} +0000\n\n{}\n", message.trim()));
    let commit_id = object_id("commit", commit.as_bytes());
    let pack_path = state_dir.join("push.pack");
    let pack_size = write_pack(&pack_path, &send, &objs, commit.as_bytes());
    let pack_size = match pack_size {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&pack_path);
            return Err(e);
        }
    };
    let mut body = pkt(&format!("{} {commit_id} refs/heads/{}\0report-status agent=rustpress\n", head.as_deref().unwrap_or(ZERO), r.branch));
    body.extend_from_slice(b"0000");
    let file = std::fs::File::open(&pack_path).map_err(|e| e.to_string())?;
    let mut reader = std::io::Cursor::new(body).chain(file);
    let sent = agent
        .post(&format!("{}/git-receive-pack", r.url))
        .header("Authorization", &auth(r))
        .header("User-Agent", "git/2.0 (RustPress)")
        .header("Content-Type", "application/x-git-receive-pack-request")
        .header("Accept", "application/x-git-receive-pack-result")
        .send(ureq::SendBody::from_reader(&mut reader));
    let _ = std::fs::remove_file(&pack_path);
    let resp = sent.map_err(|e| http_error(r, e, "Couldn't send to the Git host"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(status_error(r, status));
    }
    let answer = resp.into_body().with_config().limit(1 << 20).read_to_vec().map_err(|e| clean(r, &e.to_string()))?;
    let lines = pkt_lines(&answer);
    let unpack_ok = lines.iter().any(|l| l == "unpack ok");
    let ref_ok = lines.iter().any(|l| *l == format!("ok refs/heads/{}", r.branch));
    if !unpack_ok || !ref_ok {
        let why = lines.iter().find(|l| l.starts_with("ng ") || l.starts_with("unpack ") && *l != "unpack ok").cloned().unwrap_or_else(|| "no answer".into());
        return Err(clean(r, &format!("The Git host didn't take the push: {why}")));
    }
    let new = State { url: r.url.clone(), branch: r.branch.clone(), commit: commit_id.clone(), tree, objects: objs.keys().cloned().collect() };
    let tmp = state_dir.join("state.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&new).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &state_file).map_err(|e| e.to_string())?;
    Ok(Outcome { commit: Some(commit_id), objects_sent: send.len() + 1, bytes_sent: pack_size })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A token where the message is cut never shows its first part.
    #[test]
    fn errors_never_keep_part_of_the_token() {
        let r = Remote { url: String::new(), user: "x".into(), token: "ghp_SECRETSECRETSECRET".into(), branch: String::new() };
        let msg = format!("{}{}", "e".repeat(290), r.token);
        let out = clean(&r, &msg);
        assert!(!out.contains("ghp_"), "{out}");
    }

    #[test]
    fn object_ids_match_git() {
        assert_eq!(object_id("blob", b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
        assert_eq!(object_id("tree", b""), "4b825dc642cb6eb9a060e54bf8d69288fbee4904");
        assert_eq!(object_id("blob", b"hello\n"), "ce013625030ba8dba906f756967f9e9ca394464a");
    }

    #[test]
    fn addresses_and_branches_are_checked() {
        for bad in [
            "http://github.com/a/b",
            "https://u:p@github.com/a/b",
            "https://tok@github.com/a/b",
            "file:///etc",
            "https://127.0.0.1/a",
            "https://[::1]/a",
            "https://10.0.0.1/a",
            "https://localhost/a",
            "https://intranet/a",
            "https://github.com",
            "https://github.com/a/b?x=1",
            "git@github.com:a/b.git",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
        assert_eq!(check_url("https://github.com/me/site.git/").unwrap(), "https://github.com/me/site.git");
        for bad in ["", "-x", "a..b", "a/", "a.lock", "a b", "a//b", "/a", ".a", "a/.b", "a\nb"] {
            assert!(check_branch(bad).is_err(), "{bad:?}");
        }
        for ok in ["gh-pages", "main", "site/live", "v1.2"] {
            assert!(check_branch(ok).is_ok(), "{ok}");
        }
    }

    /// A Git server for the test: `git receive-pack --stateless-rpc` behind a tiny HTTP front
    /// that also checks the token. Returns the address and the bare repository.
    fn git_server(token: &'static str, served: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Option<(String, PathBuf)> {
        let git_ok = std::process::Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success());
        if !git_ok {
            eprintln!("git not installed: push test skipped");
            return None;
        }
        let repo = std::env::temp_dir().join(format!("rp-gitpush-{}-{}.git", std::process::id(), served.load(std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&repo);
        let st = std::process::Command::new("git").args(["init", "--bare", "-q"]).arg(&repo).status().ok()?;
        assert!(st.success());
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://127.0.0.1:{}/me/site.git", l.local_addr().unwrap().port());
        let repo2 = repo.clone();
        std::thread::spawn(move || {
            use base64::Engine;
            let want = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}")));
            for s in l.incoming().flatten() {
                let mut s = s;
                let mut r = std::io::BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                if std::io::BufRead::read_line(&mut r, &mut first).is_err() {
                    continue;
                }
                let (mut len, mut authed, mut chunked) = (0usize, false, false);
                loop {
                    let mut h = String::new();
                    std::io::BufRead::read_line(&mut r, &mut h).unwrap();
                    let h = h.trim_end();
                    if h.is_empty() {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap_or((h, ""));
                    match k.to_ascii_lowercase().as_str() {
                        "content-length" => len = v.trim().parse().unwrap_or(0),
                        "authorization" => authed = v.trim() == want,
                        "transfer-encoding" => chunked = v.trim().eq_ignore_ascii_case("chunked"),
                        _ => {}
                    }
                }
                let mut body = Vec::new();
                if chunked {
                    loop {
                        let mut sz = String::new();
                        std::io::BufRead::read_line(&mut r, &mut sz).unwrap();
                        let n = usize::from_str_radix(sz.trim(), 16).unwrap_or(0);
                        let mut c = vec![0; n + 2];
                        r.read_exact(&mut c).unwrap();
                        if n == 0 {
                            break;
                        }
                        body.extend_from_slice(&c[..n]);
                    }
                } else {
                    let mut c = vec![0; len];
                    r.read_exact(&mut c).unwrap();
                    body = c;
                }
                served.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if !authed {
                    let _ = s.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let (ct, out) = if first.starts_with("GET ") {
                    let o = std::process::Command::new("git").args(["receive-pack", "--stateless-rpc", "--advertise-refs"]).arg(&repo2).output().unwrap();
                    let mut b = pkt("# service=git-receive-pack\n");
                    b.extend_from_slice(b"0000");
                    b.extend_from_slice(&o.stdout);
                    ("application/x-git-receive-pack-advertisement", b)
                } else {
                    let mut c = std::process::Command::new("git")
                        .args(["receive-pack", "--stateless-rpc"])
                        .arg(&repo2)
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::piped())
                        .spawn()
                        .unwrap();
                    c.stdin.take().unwrap().write_all(&body).unwrap();
                    ("application/x-git-receive-pack-result", c.wait_with_output().unwrap().stdout)
                };
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len()).as_bytes());
                let _ = s.write_all(&out);
            }
        });
        Some((addr, repo))
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        // A fixed identity: CI machines have none set, and commit-tree needs one.
        let o = std::process::Command::new("git")
            .envs([("GIT_AUTHOR_NAME", "Test"), ("GIT_AUTHOR_EMAIL", "test@example.com"), ("GIT_COMMITTER_NAME", "Test"), ("GIT_COMMITTER_EMAIL", "test@example.com")])
            .arg("--git-dir")
            .arg(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).to_string()
    }

    /// Real `git` takes the pushes: full first push, nothing when unchanged, only changes after,
    /// a full tree when someone else moved the branch; the token stays out of files and errors.
    #[test]
    fn pushes_are_accepted_by_git() {
        const TOKEN: &str = "tok_SECRET_123456";
        let served = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let Some((url, repo)) = git_server(TOKEN, served.clone()) else { return };
        let agent: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).build().into();
        let base = std::env::temp_dir().join(format!("rp-gitpush-work-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (site, state) = (base.join("site"), base.join("state"));
        std::fs::create_dir_all(site.join("a/b")).unwrap();
        std::fs::write(site.join("index.html"), "<h1>home</h1>").unwrap();
        std::fs::write(site.join("a/b/page.html"), "deep").unwrap();
        std::fs::write(site.join("a-file.txt"), "sorts before a/").unwrap();
        std::fs::write(site.join(".nojekyll"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", site.join("leak.txt")).unwrap();
        let remote = Remote { url: url.clone(), user: "x-access-token".into(), token: TOKEN.into(), branch: "gh-pages".into() };
        let first = push_dir(&agent, &remote, &site, &state, "Publish", "My Site", "42+ana@users.noreply.github.com").unwrap();
        let c1 = first.commit.clone().unwrap();
        assert_eq!(git(&repo, &["rev-parse", "refs/heads/gh-pages"]).trim(), c1);
        // The commit carries the publisher's address (the host links it to their account).
        assert_eq!(git(&repo, &["log", "-1", "--format=%an <%ae> / %cn <%ce>", "gh-pages"]).trim(), "My Site <42+ana@users.noreply.github.com> / My Site <42+ana@users.noreply.github.com>");
        git(&repo, &["fsck", "--strict", "--no-dangling"]);
        let files = git(&repo, &["ls-tree", "-r", "--name-only", "gh-pages"]);
        assert_eq!(files.lines().collect::<Vec<_>>(), vec![".nojekyll", "a-file.txt", "a/b/page.html", "index.html"], "links are never published");
        // Unchanged: no commit.
        assert!(push_dir(&agent, &remote, &site, &state, "Publish", "My Site", NO_EMAIL).unwrap().commit.is_none());
        // One file changed: the blob, its trees and the commit.
        std::fs::write(site.join("a/b/page.html"), "deeper").unwrap();
        let third = push_dir(&agent, &remote, &site, &state, "Publish", "My Site", "a <evil>\nb@c").unwrap();
        assert_eq!(git(&repo, &["log", "-1", "--format=%ae", "gh-pages"]).trim(), NO_EMAIL, "an unusable address falls back");
        assert_eq!(third.objects_sent, 5, "blob + 3 trees + commit");
        assert_eq!(git(&repo, &["show", "gh-pages:a/b/page.html"]), "deeper");
        assert_eq!(git(&repo, &["rev-parse", "gh-pages^"]).trim(), c1);
        // Someone else moved the branch: everything is sent, on top of their commit.
        let other = git(&repo, &["commit-tree", "-m", "theirs", &git(&repo, &["rev-parse", "gh-pages^{tree}"]).trim().to_string(), "-p", "gh-pages"]);
        git(&repo, &["update-ref", "refs/heads/gh-pages", other.trim()]);
        std::fs::write(site.join("index.html"), "<h1>home 2</h1>").unwrap();
        let fourth = push_dir(&agent, &remote, &site, &state, "Publish", "My Site", NO_EMAIL).unwrap();
        assert_eq!(fourth.objects_sent, 8, "every object of the tree + commit");
        assert_eq!(git(&repo, &["rev-parse", "gh-pages^"]).trim(), other.trim());
        git(&repo, &["fsck", "--strict", "--no-dangling"]);
        // A wrong token: a clear error without the token.
        let bad = Remote { token: "wrong_TOKEN_999".into(), ..remote };
        let e = push_dir(&agent, &bad, &site, &state, "Publish", "x", NO_EMAIL).unwrap_err();
        assert!(e.contains("refused the token") && !e.contains("wrong_TOKEN_999"), "{e}");
        // The token is in no file we keep.
        for e in walk(&state) {
            assert!(!std::fs::read_to_string(&e).unwrap_or_default().contains(TOKEN), "{}", e.display());
        }
        assert!(!state.join("push.pack").exists());
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&repo);
    }

    fn walk(d: &Path) -> Vec<PathBuf> {
        let mut v = Vec::new();
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                v.extend(walk(&e.path()));
            } else {
                v.push(e.path());
            }
        }
        v
    }
}
