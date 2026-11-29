//! Brute-force protection: failed password attempts are counted per address and per account in
//! a 15-minute window; past the limit, attempts are refused until old failures age out.

use parking_lot::Mutex;
use std::collections::HashMap;

const WINDOW: u64 = 15 * 60;
const PER_ADDRESS: usize = 20;
const PER_ACCOUNT: usize = 8;

static FAILS: Mutex<Option<HashMap<String, Vec<u64>>>> = Mutex::new(None);

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn keys(kind: &str, ip: &str, login: &str) -> [(String, usize); 2] {
    [(format!("{kind}:ip:{ip}"), PER_ADDRESS), (format!("{kind}:user:{}", login.trim().to_lowercase()), PER_ACCOUNT)]
}

/// Seconds to wait when the address or account has failed too often; None to go ahead.
pub fn blocked(kind: &str, ip: &str, login: &str) -> Option<u64> {
    let mut g = FAILS.lock();
    let map = g.get_or_insert_with(HashMap::new);
    let t = now();
    keys(kind, ip, login).iter().filter_map(|(k, max)| {
        let v = map.get_mut(k)?;
        v.retain(|x| t - *x < WINDOW);
        (v.len() >= *max).then(|| WINDOW - (t - v[0]))
    }).max()
}

pub fn failed(kind: &str, ip: &str, login: &str) {
    let mut g = FAILS.lock();
    let map = g.get_or_insert_with(HashMap::new);
    let t = now();
    if map.len() > 50_000 {
        map.retain(|_, v| v.iter().any(|x| t - *x < WINDOW));
    }
    for (k, max) in keys(kind, ip, login) {
        let v = map.entry(k).or_default();
        v.retain(|x| t - *x < WINDOW);
        if v.len() < max * 2 {
            v.push(t);
        }
    }
}

pub fn succeeded(kind: &str, login: &str) {
    if let Some(map) = FAILS.lock().as_mut() {
        map.remove(&format!("{kind}:user:{}", login.trim().to_lowercase()));
    }
}

pub fn wait_message(secs: u64) -> String {
    format!("Too many failed attempts. Try again in {} minute{}.", secs.div_ceil(60), if secs.div_ceil(60) == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    #[test]
    fn blocks_after_repeated_failures() {
        let ip = "203.0.113.9";
        for _ in 0..super::PER_ACCOUNT {
            assert!(super::blocked("test", ip, "alice").is_none());
            super::failed("test", ip, "alice");
        }
        assert!(super::blocked("test", ip, "alice").is_some());
        assert!(super::blocked("test", "198.51.100.1", "bob").is_none());
        super::succeeded("test", "alice");
        assert!(super::blocked("test", "198.51.100.2", "alice").is_none());
    }
}
