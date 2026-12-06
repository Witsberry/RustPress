//! Brute-force protection: failed password attempts are counted in a 15-minute window per
//! address, per account from one address, and per account overall (guessing spread over many
//! addresses); past a limit, attempts are refused until old failures age out.
//!
//! The account-wide limit can't lock the owner out: an address that signed in to the account
//! before is not held back by it, only by its own counts.
//!
//! Under CGI and FastCGI every request or worker is its own process: counts then live in the
//! shared cache (files or a cache server), in 15-minute slots (this one and the last). IPv6
//! addresses count per /64, the block one visitor usually holds.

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

/// An IPv6 address as its /64; IPv4 as it is.
pub fn net(ip: &str) -> String {
    match ip.parse::<std::net::Ipv6Addr>() {
        Ok(v6) if v6.to_ipv4_mapped().is_none() => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        _ => ip.to_string(),
    }
}

fn shared() -> bool {
    crate::cache::get().shared()
}

/// Failures counted in the shared cache: this slot plus the one before (between 15 and 30
/// minutes of history), and the seconds until the older slot drops out.
fn shared_count(k: &str) -> (usize, u64) {
    let t = now();
    let slot = t / WINDOW;
    let c = crate::cache::get();
    let n = |s: u64| c.incr_ttl(&format!("throttle:{k}:{s}"), 0, 2 * WINDOW + 5).unwrap_or(0).max(0) as usize;
    (n(slot) + n(slot.saturating_sub(1)), (slot + 1) * WINDOW - t)
}

fn keys(kind: &str, ip: &str, login: &str) -> [(String, usize); 3] {
    let ip = &net(ip);
    let a = account(kind, login);
    [(format!("{kind}:ip:{ip}"), PER_ADDRESS), (format!("{a}:from:{ip}"), PER_ACCOUNT), (format!("{a}:all"), PER_ACCOUNT_ALL)]
}

fn known(kind: &str, ip: &str, login: &str) -> bool {
    let ip = &net(ip);
    if shared() {
        return crate::cache::get().incr_ttl(&format!("throttle:known:{}:{ip}", account(kind, login)), 0, 30 * 86_400).unwrap_or(0) > 0;
    }
    KNOWN.lock().as_ref().and_then(|m| m.get(&account(kind, login))).is_some_and(|v| v.iter().any(|x| x == ip))
}

/// Each limit that is reached, as (an account limit?, seconds to wait).
fn reached(kind: &str, ip: &str, login: &str) -> Vec<(bool, u64)> {
    let trusted = known(kind, ip, login);
    let ks = keys(kind, ip, login);
    let ks = ks.iter().enumerate().filter(|(_, (k, _))| !(trusted && k.ends_with(":all")));
    if shared() {
        return ks
            .filter_map(|(i, (k, max))| {
                let (n, wait) = shared_count(k);
                (n >= *max).then_some((i > 0, wait))
            })
            .collect();
    }
    let mut g = FAILS.lock();
    let map = g.get_or_insert_with(HashMap::new);
    let t = now();
    ks.filter_map(|(i, (k, max))| {
        let v = map.get_mut(k)?;
        v.retain(|x| t - *x < WINDOW);
        (v.len() >= *max).then(|| (i > 0, WINDOW - (t - v[0])))
    })
    .collect()
}

/// Seconds to wait when the address or account has failed too often; None to go ahead.
pub fn blocked(kind: &str, ip: &str, login: &str) -> Option<u64> {
    reached(kind, ip, login).into_iter().map(|(_, w)| w).max()
}

/// What a sign-in form does before checking a password.
#[derive(Debug, PartialEq)]
pub enum Gate {
    Go,
    /// This address failed too often: say so, with the wait.
    Wait(u64),
    /// This account failed too often: answer as for a wrong password. A distinct answer would
    /// tell that two spellings (a login and an email) are one account.
    Hold,
}

pub fn gate(kind: &str, ip: &str, login: &str) -> Gate {
    let r = reached(kind, ip, login);
    if let Some(w) = r.iter().filter(|(account, _)| !account).map(|(_, w)| *w).max() {
        Gate::Wait(w)
    } else if r.is_empty() {
        Gate::Go
    } else {
        Gate::Hold
    }
}

pub fn failed(kind: &str, ip: &str, login: &str) {
    if shared() {
        let slot = now() / WINDOW;
        for (k, _) in keys(kind, ip, login) {
            crate::cache::get().incr_ttl(&format!("throttle:{k}:{slot}"), 1, 2 * WINDOW + 5);
        }
        return;
    }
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
    if shared() {
        let c = crate::cache::get();
        let ip = net(ip);
        let k = format!("{}:from:{ip}", account(kind, login));
        let slot = now() / WINDOW;
        for s in [slot, slot.saturating_sub(1)] {
            let key = format!("throttle:{k}:{s}");
            let n = c.incr_ttl(&key, 0, 2 * WINDOW + 5).unwrap_or(0);
            c.incr_ttl(&key, -n, 2 * WINDOW + 5);
        }
        let known = format!("throttle:known:{}:{ip}", account(kind, login));
        if c.incr_ttl(&known, 0, 30 * 86_400).unwrap_or(0) == 0 {
            c.incr_ttl(&known, 1, 30 * 86_400);
        }
        return;
    }
    let ip = &net(ip);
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
    fn ipv6_counts_per_64() {
        assert_eq!(super::net("2001:db8:1:2:aaaa::1"), super::net("2001:db8:1:2:bbbb::9"));
        assert_ne!(super::net("2001:db8:1:2::1"), super::net("2001:db8:1:3::1"));
        assert_eq!(super::net("203.0.113.9"), "203.0.113.9");
    }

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
