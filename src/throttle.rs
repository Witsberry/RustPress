//! Brute-force protection: failed password attempts are counted in a 15-minute window per
//! address, per account from one address, and per account overall (guessing spread over many
//! addresses); past a limit, attempts are refused until old failures age out.
//!
//! The account-wide limit can't lock the owner out: an address that signed in to the account
//! before (in this run) is not held back by it, only by its own counts.

use parking_lot::Mutex;
use std::collections::HashMap;

const WINDOW: u64 = 15 * 60;
const PER_ADDRESS: usize = 20;
const PER_ACCOUNT: usize = 8;
const PER_ACCOUNT_ALL: usize = 60;

static FAILS: Mutex<Option<HashMap<String, Vec<u64>>>> = Mutex::new(None);
/// Addresses that signed in to an account: "kind:login" to the last few.
static KNOWN: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn account(kind: &str, login: &str) -> String {
    format!("{kind}:{}", login.trim().to_lowercase())
}

fn keys(kind: &str, ip: &str, login: &str) -> [(String, usize); 3] {
    let a = account(kind, login);
    [(format!("{kind}:ip:{ip}"), PER_ADDRESS), (format!("{a}:from:{ip}"), PER_ACCOUNT), (format!("{a}:all"), PER_ACCOUNT_ALL)]
}

fn known(kind: &str, ip: &str, login: &str) -> bool {
    KNOWN.lock().as_ref().and_then(|m| m.get(&account(kind, login))).is_some_and(|v| v.iter().any(|x| x == ip))
}

/// Seconds to wait when the address or account has failed too often; None to go ahead.
pub fn blocked(kind: &str, ip: &str, login: &str) -> Option<u64> {
    let mut g = FAILS.lock();
    let map = g.get_or_insert_with(HashMap::new);
    let t = now();
    let trusted = known(kind, ip, login);
    keys(kind, ip, login).iter().filter(|(k, _)| !(trusted && k.ends_with(":all"))).filter_map(|(k, max)| {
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

pub fn succeeded(kind: &str, ip: &str, login: &str) {
    let a = account(kind, login);
    if let Some(map) = FAILS.lock().as_mut() {
        map.remove(&format!("{a}:from:{ip}"));
    }
    let mut g = KNOWN.lock();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 50_000 {
        m.clear();
    }
    let v = m.entry(a).or_default();
    v.retain(|x| x != ip);
    v.push(ip.to_string());
    if v.len() > 5 {
        v.remove(0);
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
        // Another address isn't held back by this one's failures.
        assert!(super::blocked("test", "198.51.100.2", "alice").is_none());
        super::succeeded("test", ip, "alice");
        assert!(super::blocked("test", ip, "alice").is_none());
    }

    #[test]
    fn guessing_from_many_addresses_cant_lock_the_owner_out() {
        super::succeeded("test2", "192.0.2.7", "owner");
        for i in 0..super::PER_ACCOUNT_ALL {
            let ip = format!("203.0.113.{}", i % 250);
            super::failed("test2", &ip, "owner");
        }
        assert!(super::blocked("test2", "198.51.100.9", "owner").is_some(), "a new address waits");
        assert!(super::blocked("test2", "192.0.2.7", "owner").is_none(), "the owner's address doesn't");
    }
}
