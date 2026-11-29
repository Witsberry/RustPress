//! Safe mode: the site without plugins and with the default theme, to recover from a broken
//! plugin or theme.
//!
//! * For one administrator: `/rp-admin/safe-mode?on=1` (a cookie; only they are affected).
//! * For the whole site: `rp serve --safe-mode`, `RP_SAFE_MODE=1`, or `safe_mode = true` in
//!   `rp-config.toml`.

use std::sync::atomic::{AtomicBool, Ordering};

static GLOBAL: AtomicBool = AtomicBool::new(false);
pub const COOKIE: &str = "rp_safe_mode";

pub fn enable_global() {
    GLOBAL.store(true, Ordering::SeqCst);
}

pub fn global() -> bool {
    GLOBAL.load(Ordering::SeqCst)
}

/// True when plugins should be skipped and the default theme used for this request.
pub fn active() -> bool {
    global() || crate::app::ctx().safe
}
