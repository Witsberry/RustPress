//! A small synchronous request/response model. The async server (axum) hands each request
//! to a worker thread, where the WordPress-style code runs top to bottom like PHP would.

use std::collections::HashMap;

pub const MAX_FIELDS: usize = 10_000;

#[derive(Debug, Clone, Default)]
pub struct Params(pub Vec<(String, String)>);

impl Params {
    /// At most MAX_FIELDS pairs (PHP's max_input_vars is 1000): a body of "&&&…" was millions of
    /// empty fields, each looked up linearly.
    pub fn parse(qs: &str) -> Params {
        Params(form_urlencoded::parse(qs.as_bytes()).filter(|(k, _)| !k.is_empty()).take(MAX_FIELDS).map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str())
    }
    pub fn str(&self, k: &str) -> String {
        self.get(k).unwrap_or("").to_string()
    }
    pub fn i64(&self, k: &str) -> i64 {
        self.get(k).and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    }
    pub fn has(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    /// Values of `k[]` (or repeated `k`).
    pub fn all(&self, k: &str) -> Vec<String> {
        let arr = format!("{k}[]");
        self.0.iter().filter(|(key, _)| key == k || *key == arr).map(|(_, v)| v.clone()).collect()
    }
    pub fn all_i64(&self, k: &str) -> Vec<i64> {
        self.all(k).iter().filter_map(|v| v.parse().ok()).collect()
    }
}

#[derive(Debug, Clone)]
pub struct UploadedFile {
    pub field: String,
    pub filename: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub remote: String,
    pub get: Params,
    pub post: Params,
    pub files: Vec<UploadedFile>,
    cookies: HashMap<String, String>,
}

impl Req {
    pub fn new(method: &str, path_and_query: &str, headers: HashMap<String, String>, body: Vec<u8>, remote: &str) -> Req {
        let (path, query) = match path_and_query.split_once('?') {
            Some((p, q)) => (p.to_string(), q.to_string()),
            None => (path_and_query.to_string(), String::new()),
        };
        let path = percent_encoding::percent_decode_str(&path).decode_utf8_lossy().to_string();
        let mut r = Req { method: method.to_uppercase(), get: Params::parse(&query), path, query, headers, body, remote: remote.to_string(), ..Default::default() };
        if let Some(c) = r.headers.get("cookie") {
            for part in c.split(';') {
                if let Some((k, v)) = part.trim().split_once('=') {
                    r.cookies.insert(k.trim().to_string(), crate::util::url_decode(v.trim()));
                }
            }
        }
        let ct = r.header("content-type").to_string();
        if ct.starts_with("application/x-www-form-urlencoded") {
            r.post = Params::parse(&String::from_utf8_lossy(&r.body));
        } else if ct.starts_with("multipart/form-data") {
            if let Some(b) = ct.split("boundary=").nth(1) {
                let boundary = b.split(';').next().unwrap_or("").trim_matches('"').to_string();
                let (fields, files) = parse_multipart(&r.body, &boundary);
                r.post = Params(fields);
                r.files = files;
            }
        }
        r
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers.get(&name.to_ascii_lowercase()).map(|s| s.as_str()).unwrap_or("")
    }
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.cookies.get(name).cloned()
    }
    pub fn cookies(&self) -> &HashMap<String, String> {
        &self.cookies
    }
    pub fn is_post(&self) -> bool {
        self.method == "POST"
    }
    /// A request parameter from POST, then GET (like $_REQUEST).
    pub fn param(&self, k: &str) -> String {
        self.post.get(k).or_else(|| self.get.get(k)).unwrap_or("").to_string()
    }
    pub fn json(&self) -> Option<serde_json::Value> {
        if self.header("content-type").contains("json") {
            serde_json::from_slice(&self.body).ok()
        } else {
            None
        }
    }
    pub fn full_path(&self) -> String {
        if self.query.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, self.query)
        }
    }
    pub fn user_agent(&self) -> String {
        self.header("user-agent").chars().take(254).collect()
    }
}

/// Linear-time substring search (a naive search let a long boundary cost minutes of CPU).
fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > hay.len() {
        return None;
    }
    memchr::memmem::find(&hay[from..], needle).map(|i| i + from)
}

/// multipart/form-data → (fields, files).
pub fn parse_multipart(body: &[u8], boundary: &str) -> (Vec<(String, String)>, Vec<UploadedFile>) {
    let mut fields = Vec::new();
    let mut files = Vec::new();
    // RFC 2046: 1-70 characters from a small set.
    let boundary_ok = !boundary.is_empty() && boundary.len() <= 70 && boundary.bytes().all(|b| b.is_ascii_alphanumeric() || b"'()+_,-./:=? ".contains(&b));
    if !boundary_ok {
        return (fields, files);
    }
    let delim = format!("--{boundary}");
    let next_delim = format!("\r\n{delim}");
    let mut parts = 0;
    let mut pos = match find(body, delim.as_bytes(), 0) {
        Some(p) => p + delim.len(),
        None => return (fields, files),
    };
    loop {
        if body.get(pos..pos + 2) == Some(b"--") {
            break;
        }
        pos += 2; // CRLF after the boundary
        let Some(head_end) = find(body, b"\r\n\r\n", pos) else { break };
        let head = String::from_utf8_lossy(&body[pos..head_end]).to_string();
        let data_start = head_end + 4;
        let Some(next) = find(body, next_delim.as_bytes(), data_start) else { break };
        parts += 1;
        if parts > 1000 {
            break;
        }
        let data = &body[data_start..next];
        let mut name = String::new();
        let mut filename = None;
        for line in head.lines() {
            let lower = line.to_ascii_lowercase();
            if lower.starts_with("content-disposition:") {
                for part in line.split(';') {
                    let part = part.trim();
                    if let Some(v) = part.strip_prefix("name=") {
                        name = v.trim_matches('"').to_string();
                    } else if let Some(v) = part.strip_prefix("filename=") {
                        filename = Some(v.trim_matches('"').to_string());
                    }
                }
            }
        }
        match filename {
            Some(f) if !f.is_empty() => files.push(UploadedFile { field: name, filename: f, data: data.to_vec() }),
            Some(_) => {}
            None => fields.push((name, String::from_utf8_lossy(data).to_string())),
        }
        pos = next + 2 + delim.len();
    }
    (fields, files)
}

#[derive(Debug, Clone)]
pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Resp {
        Resp { status, headers: vec![("Content-Type".into(), content_type.into())], body: body.into() }
    }
    pub fn html(body: impl Into<String>) -> Resp {
        Resp::new(200, "text/html; charset=UTF-8", body.into())
    }
    pub fn text(status: u16, body: &str) -> Resp {
        Resp::new(status, "text/plain; charset=UTF-8", body.to_string())
    }
    /// Compact, as WordPress sends it: no spaces or line breaks to write, send and parse.
    pub fn json(status: u16, v: &serde_json::Value) -> Resp {
        Resp::new(status, "application/json; charset=UTF-8", serde_json::to_vec(v).unwrap_or_default())
    }
    pub fn redirect(url: &str) -> Resp {
        let mut r = Resp::new(302, "text/html; charset=UTF-8", Vec::new());
        r.headers.push(("Location".into(), encode_location(url)));
        r
    }
    pub fn with_status(mut self, s: u16) -> Resp {
        self.status = s;
        self
    }
    pub fn header(mut self, k: &str, v: &str) -> Resp {
        self.headers.push((k.into(), v.into()));
        self
    }
    pub fn cookie(self, c: &str) -> Resp {
        self.header("Set-Cookie", c)
    }
}

/// A Location header value: non-ASCII (UTF-8 slugs, search words) and control characters
/// percent-encoded, as browsers do; what is already encoded stays as it is.
pub fn encode_location(url: &str) -> String {
    if url.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return url.to_string();
    }
    let mut out = String::with_capacity(url.len() + 16);
    for b in url.bytes() {
        if (0x21..0x7f).contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirect_location_is_encoded() {
        let r = Resp::redirect("http://localhost/café/日本?q=ü s\r\nX: y");
        let loc = &r.headers.iter().find(|(k, _)| k == "Location").unwrap().1;
        assert_eq!(loc, "http://localhost/caf%C3%A9/%E6%97%A5%E6%9C%AC?q=%C3%BC%20s%0D%0AX:%20y");
        assert!(axum::http::HeaderValue::from_str(loc).is_ok());
        assert_eq!(encode_location("/a%20b?x=1"), "/a%20b?x=1");
    }
    #[test]
    fn multipart() {
        let body = b"--XX\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nhello\r\n--XX\r\nContent-Disposition: form-data; name=\"f\"; filename=\"x.txt\"\r\nContent-Type: text/plain\r\n\r\nfile\r\nbody\r\n--XX--\r\n";
        let (f, files) = parse_multipart(body, "XX");
        assert_eq!(f, vec![("a".to_string(), "hello".to_string())]);
        assert_eq!(files[0].filename, "x.txt");
        assert_eq!(files[0].data, b"file\r\nbody");
    }
}
