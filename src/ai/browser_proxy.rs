//! The network boundary of the agents' browser: every request Chrome makes (pages, frames,
//! workers, WebSockets, redirects) goes through this proxy on 127.0.0.1, which checks the host
//! when it connects and connects to the address it checked (no DNS rebinding in between).
//!
//! Allowed: this site's own host and port; hosts on the allow-list (font and script CDNs), on
//! ports 80/443, only when every address they resolve to is public. Plain-HTTP requests must be
//! GET/HEAD/OPTIONS without `Upgrade` (no WebSocket over plain HTTP). HTTPS is a CONNECT tunnel:
//! the method inside is checked by the DevTools rules in browser.rs.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Who may be reached.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// This site: (host, port), any address (the site may be on this machine).
    pub site: Vec<(String, u16)>,
    /// Other hosts (lowercase), public addresses only, ports 80 and 443.
    pub allow: Vec<String>,
}

impl Rules {
    /// Where to connect for `host:port`, or why not.
    pub fn resolve(&self, host: &str, port: u16) -> Result<SocketAddr, String> {
        let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
        let site = self.site.iter().any(|(h, p)| *h == host && *p == port);
        if !site {
            if !self.allow.contains(&host) {
                return Err(format!("{host} isn't this site or an allowed font or script host"));
            }
            if port != 443 && port != 80 {
                return Err(format!("port {port} on {host}"));
            }
        }
        let addrs: Vec<SocketAddr> = (host.as_str(), port).to_socket_addrs().map_err(|_| format!("{host} doesn't resolve"))?.collect();
        if addrs.is_empty() {
            return Err(format!("{host} doesn't resolve"));
        }
        if !site && !addrs.iter().all(|a| crate::util::is_public_ip(a.ip())) {
            return Err(format!("{host} points into a private network"));
        }
        Ok(addrs[0])
    }
}

pub struct Proxy {
    pub port: u16,
    stop: Arc<AtomicBool>,
    /// Connections refused, for the visit's report.
    pub refused: Arc<Mutex<Vec<String>>>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop.
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(200));
    }
}

const MAX_CONNS: usize = 48;
const HEAD_MAX: usize = 32 * 1024;

pub fn start(rules: Rules) -> Result<Proxy, String> {
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Couldn't start the browser's network guard: {e}"))?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let refused = Arc::new(Mutex::new(Vec::new()));
    let rules = Arc::new(rules);
    let live = Arc::new(AtomicUsize::new(0));
    let (st, rf) = (stop.clone(), refused.clone());
    std::thread::spawn(move || {
        for conn in l.incoming() {
            if st.load(Ordering::SeqCst) {
                break;
            }
            let Ok(c) = conn else { continue };
            // Only Chrome on this machine talks to us; anything else is dropped.
            if !c.peer_addr().is_ok_and(|a| a.ip().is_loopback()) || live.load(Ordering::SeqCst) >= MAX_CONNS {
                continue;
            }
            live.fetch_add(1, Ordering::SeqCst);
            let (rules, rf, live, st) = (rules.clone(), rf.clone(), live.clone(), st.clone());
            std::thread::spawn(move || {
                if let Err(why) = serve(c, &rules, &st) {
                    if let Ok(mut v) = rf.lock() {
                        if v.len() < 30 && !v.contains(&why) {
                            v.push(why);
                        }
                    }
                }
                live.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Ok(Proxy { port, stop, refused })
}

fn refuse(c: &mut TcpStream, why: String) -> Result<(), String> {
    let _ = c.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    Err(why)
}

/// Split `host:port` (IPv6 in brackets).
fn host_port(s: &str, default: u16) -> Option<(String, u16)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (h, p) = rest.split_once(']')?;
        let port = match p.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None => default,
        };
        return Some((h.to_string(), port));
    }
    match s.rsplit_once(':') {
        Some((h, p)) => Some((h.to_string(), p.parse().ok()?)),
        None => Some((s.to_string(), default)),
    }
}

fn serve(mut c: TcpStream, rules: &Rules, stop: &AtomicBool) -> Result<(), String> {
    let _ = c.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = c.set_write_timeout(Some(Duration::from_secs(20)));
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    let end = loop {
        let n = c.read(&mut chunk).map_err(|_| String::new())?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > HEAD_MAX {
            return refuse(&mut c, "a request with oversized headers".into());
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let (method, target, version) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or("HTTP/1.1"));
    if method == "CONNECT" {
        let Some((host, port)) = host_port(target, 443) else { return refuse(&mut c, format!("CONNECT {target}")) };
        let addr = match rules.resolve(&host, port) {
            Ok(a) => a,
            Err(why) => return refuse(&mut c, why),
        };
        let up = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| format!("{host}: {e}"))?;
        c.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").map_err(|e| e.to_string())?;
        // Bytes the client sent after the CONNECT head (TLS hello) go through too.
        let mut up_w = up.try_clone().map_err(|e| e.to_string())?;
        if buf.len() > end {
            up_w.write_all(&buf[end..]).map_err(|e| e.to_string())?;
        }
        return tunnel(c, up, stop);
    }
    // Plain HTTP through a proxy: `GET http://host[:port]/path HTTP/1.1`.
    let Ok(url) = url::Url::parse(target) else { return refuse(&mut c, format!("{method} {target}")) };
    if url.scheme() != "http" || !url.username().is_empty() || url.password().is_some() {
        return refuse(&mut c, format!("{method} {target}"));
    }
    if !matches!(method, "GET" | "HEAD" | "OPTIONS") {
        return refuse(&mut c, format!("{method} {} (sending data is blocked)", url.as_str()));
    }
    let headers: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    if headers.iter().any(|h| h.split(':').next().is_some_and(|k| k.trim().eq_ignore_ascii_case("upgrade"))) {
        return refuse(&mut c, format!("WebSocket {}", url.as_str()));
    }
    let host = url.host_str().unwrap_or("").to_string();
    let port = url.port_or_known_default().unwrap_or(80);
    let addr = match rules.resolve(&host, port) {
        Ok(a) => a,
        Err(why) => return refuse(&mut c, why),
    };
    let mut path = url.path().to_string();
    if let Some(q) = url.query() {
        path.push('?');
        path.push_str(q);
    }
    let mut out = format!("{method} {path} {version}\r\n");
    for h in headers {
        let k = h.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        // Forwarding headers from page scripts would set the visitor's address in this site's logs
        // and limits (the proxy is on 127.0.0.1, a trusted proxy).
        if !matches!(k.as_str(), "proxy-connection" | "connection" | "keep-alive" | "proxy-authorization" | "x-forwarded-for" | "x-forwarded-host" | "x-forwarded-proto" | "forwarded" | "x-real-ip") {
            out.push_str(h);
            out.push_str("\r\n");
        }
    }
    // One request per connection: every request passes the checks above.
    out.push_str("Connection: close\r\n\r\n");
    let mut up = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| format!("{host}: {e}"))?;
    let _ = up.set_read_timeout(Some(Duration::from_secs(30)));
    up.write_all(out.as_bytes()).map_err(|e| e.to_string())?;
    let mut data = [0u8; 16384];
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match up.read(&mut data) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if c.write_all(&data[..n]).is_err() {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// Copy both ways until either side closes (or the browser is done).
fn tunnel(c: TcpStream, up: TcpStream, stop: &AtomicBool) -> Result<(), String> {
    let pairs = [(c.try_clone().map_err(|e| e.to_string())?, up.try_clone().map_err(|e| e.to_string())?), (up, c)];
    let mut handles = Vec::new();
    for (mut from, mut to) in pairs {
        let _ = from.set_read_timeout(Some(Duration::from_secs(60)));
        handles.push(std::thread::spawn(move || {
            let mut b = [0u8; 16384];
            loop {
                match from.read(&mut b) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if to.write_all(&b[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = to.shutdown(std::net::Shutdown::Write);
        }));
    }
    let _ = stop;
    for h in handles {
        let _ = h.join();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_checked_at_connect() {
        let r = Rules { site: vec![("localhost".into(), 8080)], allow: vec!["localhost".into(), "127.0.0.1".into()] };
        assert!(r.resolve("localhost", 8080).is_ok(), "the site itself, even on this machine");
        assert!(r.resolve("localhost", 8081).is_err(), "another port on the site's host");
        assert!(r.resolve("127.0.0.1", 443).unwrap_err().contains("private"), "allow-listed but private");
        assert!(r.resolve("169.254.169.254", 80).is_err());
        assert!(r.resolve("evil.example", 443).unwrap_err().contains("allowed"));
        assert_eq!(host_port("[::1]:9000", 443), Some(("::1".into(), 9000)));
        assert_eq!(host_port("a.b:443", 80), Some(("a.b".into(), 443)));
    }

    /// End to end: a plain-HTTP POST, a WebSocket upgrade and a private host are refused; a GET to
    /// the site goes through.
    #[test]
    fn proxy_refuses_and_forwards() {
        let site = TcpListener::bind("127.0.0.1:0").unwrap();
        let sport = site.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in site.incoming().flatten().take(1) {
                let mut c = c;
                let mut b = [0u8; 2048];
                let _ = c.read(&mut b);
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        });
        let p = start(Rules { site: vec![("127.0.0.1".into(), sport)], allow: vec![] }).unwrap();
        let ask = |req: String| {
            let mut s = TcpStream::connect(("127.0.0.1", p.port)).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        };
        assert!(ask(format!("POST http://127.0.0.1:{sport}/c HTTP/1.1\r\nHost: x\r\n\r\n")).starts_with("HTTP/1.1 403"));
        assert!(ask(format!("GET http://127.0.0.1:{sport}/ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\n\r\n")).starts_with("HTTP/1.1 403"));
        assert!(ask("GET http://10.0.0.1/ HTTP/1.1\r\nHost: x\r\n\r\n".into()).starts_with("HTTP/1.1 403"));
        assert!(ask("CONNECT 169.254.169.254:443 HTTP/1.1\r\n\r\n".into()).starts_with("HTTP/1.1 403"));
        assert!(ask(format!("GET http://user@127.0.0.1:{sport}/ HTTP/1.1\r\nHost: x\r\n\r\n")).starts_with("HTTP/1.1 403"));
        assert!(ask(format!("GET http://127.0.0.1:{sport}/ HTTP/1.1\r\nHost: x\r\n\r\n")).ends_with("ok"));
    }
}
