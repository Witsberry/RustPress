//! Dashboard › Updates: check for a new RustPress release and install it from the admin. The
//! server switches to the new version without refusing requests (see `server::restart_soon`).

use super::{die_forbidden, expired, notice, page, Screen};
use crate::app::VERSION;
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

/// Whether this server may replace its own program file (owned by it, folder writable).
fn can_replace() -> Result<(), String> {
    let exe = crate::update::current_exe();
    let dir = exe.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    let probe = dir.join(format!(".rp-write-test-{}", std::process::id()));
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(_) => Err(format!(
            "The program file ({}) belongs to another user, so the site can't replace it. Update on the server with <code>sudo rp update</code>; the site switches over the same way.",
            esc_html(&exe.display().to_string())
        )),
    }
}

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-update") {
            return expired(app);
        }
        // Installing or switching versions is update_core, not only settings access.
        if matches!(s.req.post.str("do").as_str(), "update" | "switch") && !s.can("update_core") {
            return die_forbidden(app);
        }
        match s.req.post.str("do").as_str() {
            // A plugin or theme from the directory.
            "package" => {
                let kind = if s.req.post.str("kind") == "theme" { "theme" } else { "plugin" };
                let allowed = if kind == "theme" { s.can("switch_themes") && s.can("manage_options") } else { s.can("install_plugins") };
                if !allowed {
                    return die_forbidden(app);
                }
                msg = match crate::directory::install(app, kind, &s.req.post.str("slug"), false) {
                    Ok(m) => notice("success", &esc_html(&m)),
                    Err(e) => notice("error", &esc_html(&e)),
                };
            }
            "check" => {
                let _ = crate::directory::packages(true);
                msg = match crate::update::check(app) {
                    Ok(r) if crate::update::is_newer(&r.version, VERSION) => notice("info", &format!("RustPress {} is available.", esc_html(&r.version))),
                    Ok(_) => notice("success", "You have the latest version of RustPress."),
                    Err(e) => notice("error", &esc_html(&e)),
                }
            }
            "update" if app.cfg.disallow_file_mods => msg = notice("error", "Updates are turned off on this site (disallow_file_mods in rp-config.toml)."),
            "update" => {
                let result = can_replace().and_then(|_| crate::update::install_latest(Some(app)).map_err(|e| esc_html(&e)));
                match result {
                    Ok(Some(v)) => {
                        app.log(&format!("Updated to RustPress {v} from the admin"));
                        if cfg!(windows) {
                            msg = notice("success", &format!("RustPress {} is installed. Restart the RustPress service to start using it.", esc_html(&v)));
                        } else {
                            // Other sites run from the same program file switch too; this one after the response.
                            crate::update::signal_servers(&app.cfg.root, &crate::update::current_exe());
                            crate::server::restart_soon();
                            let body = format!(
                                "<div class=\"wrap\"><h1>Updating RustPress</h1><p>RustPress {} is installed. The site is switching over to it now; visitors keep being served, and running AI agents finish first.</p><p id=\"rp-upd\">Waiting for the new version…</p></div>\
                                 <script>(function t(n){{setTimeout(()=>fetch(location.href,{{cache:'no-store'}}).then(r=>r.text()).then(h=>{{if(h.includes('data-version=\"{}\"'))location.reload();else t(n+1);}}).catch(()=>t(n+1)),n<3?1500:3000);}})(0);</script>",
                                esc_html(&v),
                                esc_attr(&v)
                            );
                            return page(s, "Updates", "update-core.php", &body);
                        }
                    }
                    Ok(None) => msg = notice("success", "You already have the latest version."),
                    Err(e) => msg = notice("error", &e),
                }
            }
            // The new program is already on disk (updated from the command line or by another
            // site): switch this site over now.
            "switch" if !cfg!(windows) => {
                crate::server::restart_soon();
                return page(s, "Updates", "update-core.php", "<div class=\"wrap\"><h1>Switching to the new version</h1><p>Visitors keep being served. Running AI agents finish first (at most 10 minutes).</p><p><a class=\"button\" href=\"\">Reload</a></p></div>");
            }
            _ => {}
        }
    }
    // Running an older program than the one now installed (/proc/self/exe was replaced).
    let behind = std::fs::read_link("/proc/self/exe").map(|l| l.to_string_lossy().ends_with(" (deleted)")).unwrap_or(false);
    let switch_note = if behind {
        let why = crate::update::switch_wait();
        format!(
            "<div class=\"notice notice-warning\"><p><b>A newer RustPress is installed on this server, but this site is still running {VERSION}.</b> {}</p>{}</div>",
            match &why {
                Some(w) => format!("It is {}; it switches by itself after that.", esc_html(w)),
                None => "It wasn't told to switch (it may be run by supervisor or another service).".to_string(),
            },
            if why.as_deref() == Some("switching now") {
                String::new()
            } else {
                format!("<form method=\"post\">{}<input type=\"hidden\" name=\"do\" value=\"switch\"><p><button class=\"button button-primary\">Switch to the new version now</button> <span class=\"description\">No downtime. On the server, <code>sudo rp update</code> does the same for every site and tells you about each one.</span></p></form>", s.nonce_field("rp-update"))
            }
        )
    } else {
        String::new()
    };
    let cached = app.opt_json("rp_update");
    let checked = cached["checked"].as_i64().map(|t| chrono::DateTime::from_timestamp(t, 0).map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_default());
    let nonce = s.nonce_field("rp-update");
    let check_form = format!("<form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"check\"><button class=\"button\">Check again</button></form>");
    let status = match crate::update::available(app) {
        Some((v, url)) => {
            let button = match (app.cfg.disallow_file_mods, can_replace()) {
                (true, _) => "<p>Updates from the admin are turned off (<code>disallow_file_mods</code>). Run <code>rp update</code> on the server.</p>".to_string(),
                (false, Err(e)) => format!("<p>{e}</p>"),
                (false, Ok(())) => format!(
                    "<form method=\"post\">{nonce}<input type=\"hidden\" name=\"do\" value=\"update\"><p><button class=\"button button-primary\">Update to {}</button></p></form>",
                    esc_html(&v)
                ),
            };
            format!(
                "<h2>A new version of RustPress is available</h2><p>RustPress {} is out (you have {VERSION}). <a href=\"{}\" target=\"_blank\" rel=\"noopener\">What's new</a>.</p>\
                 <p class=\"description\">The download is checked against the release's checksums and test-run before it replaces this version. Visitors keep being served during the switch, and AI agents finish their current run first. Back up the site folder before big updates (see HOSTING.md).</p>{button}",
                esc_html(&v),
                esc_attr(&crate::util::esc_url(&url))
            )
        }
        None => "<h2>You have the latest version of RustPress</h2>".to_string(),
    };
    let body = format!(
        "<div class=\"wrap\" data-version=\"{ver}\"><h1>RustPress Updates</h1>{msg}{switch_note}<p>Installed version: <b>{ver}</b> ({os}-{arch}). Last checked: {checked}. {check_form}</p>{status}{packages}\
         <h2>From the command line</h2><p><code>rp update --check</code> shows whether an update is available; <code>rp update</code> installs it, and every running server switches over without downtime.</p></div>",
        ver = esc_html(VERSION),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        checked = esc_html(&checked.unwrap_or_else(|| "never".into())),
        packages = super::directory_screen::updates_section(s),
    );
    page(s, "Updates", "update-core.php", &body)
}
