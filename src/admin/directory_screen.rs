//! Plugins › Add New and Themes › Add New: browse the directory (directory.rs), install and
//! update in one click. Server-rendered; works without JavaScript.

use super::{notice, Screen};
use crate::directory::{Package, State};
use crate::util::{esc_attr, esc_html};

pub const NONCE: &str = "rp-directory";

/// Handle an Install/Update press on a directory card; returns the notice to show.
pub fn handle_post(s: &Screen, kind: &str) -> Option<String> {
    if !s.req.is_post() || s.req.post.str("directory") != "1" {
        return None;
    }
    if !s.check(NONCE) {
        return Some(notice("error", "The page expired. Please try again."));
    }
    let slug = s.req.post.str("slug");
    Some(match crate::directory::install(s.app, kind, &slug, s.req.post.has("activate")) {
        Ok(m) => {
            let mut out = notice("success", &esc_html(&m));
            if kind == "plugin" && !s.req.post.has("activate") && crate::directory::find(kind, &slug).is_some_and(|p| matches!(crate::directory::state(s.app, &p), State::Installed(_))) {
                out.push_str(&format!(
                    "<p><a class=\"button button-primary\" href=\"{}\">Activate</a></p>",
                    esc_attr(&s.action_url(&format!("plugins.php?action=activate&plugin={slug}"), &format!("activate-plugin_{slug}")))
                ));
            }
            out
        }
        Err(e) => notice("error", &format!("<strong>Not installed:</strong> {}", esc_html(&e))),
    })
}

fn pill(class: &str, text: &str) -> String {
    format!("<span class=\"rp-pill {class}\">{}</span>", esc_html(text))
}

fn card(s: &Screen, p: &Package, page: &str) -> String {
    let state = crate::directory::state(s.app, p);
    let trust = match p.trust.as_str() {
        "official" => pill("rp-pill-success", "Official"),
        "reviewed" => pill("rp-pill-info", "Reviewed"),
        _ => pill("", "Community"),
    };
    let access = if p.sandboxed() { pill("rp-pill-success", &p.access_label()) } else { pill("rp-pill-warning", &p.access_label()) };
    let form = |label: &str, primary: bool, activate: bool| {
        format!(
            "<form method=\"post\" action=\"{action}\">{nonce}<input type=\"hidden\" name=\"directory\" value=\"1\"><input type=\"hidden\" name=\"slug\" value=\"{slug}\">{act}<button class=\"button{cls}\">{label}</button></form>",
            action = esc_attr(&s.url(page)),
            nonce = s.nonce_field(NONCE),
            slug = esc_attr(&p.slug),
            act = if activate { "<input type=\"hidden\" name=\"activate\" value=\"1\">" } else { "" },
            cls = if primary { " button-primary" } else { "" },
            label = esc_html(label),
        )
    };
    let action = if !p.fits_this_version() {
        format!("<span class=\"description\">Needs RustPress {}</span>", esc_html(&p.requires_rustpress))
    } else {
        match &state {
            State::NotInstalled => format!("{}{}", form("Install & activate", true, true), form("Install", false, false)),
            State::Update(v) => format!("<span class=\"description\">{} installed</span>{}", esc_html(v), form(&format!("Update to {}", p.version), true, false)),
            State::Installed(_) => pill("rp-pill-success", "Installed"),
            State::Other => "<span class=\"description\">Another one with this name is installed</span>".to_string(),
        }
    };
    let requires = if p.requires.is_empty() { String::new() } else { format!("<p class=\"description\">Needs: {}</p>", esc_html(&p.requires.join(", "))) };
    format!(
        "<div class=\"rp-dir-card\"><div class=\"rp-dir-head\"><div class=\"rp-dir-icon\" aria-hidden=\"true\">{initial}</div><div><h3>{name}</h3><p class=\"description\">{version} · by {author}</p></div></div>\
         <p>{desc}</p>{requires}<p class=\"rp-dir-pills\">{trust} {access}</p>\
         <p class=\"description\">Signed by publisher key {fp}{license}. <a href=\"{home}\" target=\"_blank\" rel=\"noopener noreferrer\">Details<span class=\"screen-reader-text\"> about {name}</span></a></p>\
         <div class=\"rp-dir-actions\">{action}</div></div>",
        initial = esc_html(&p.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()),
        name = esc_html(&p.name),
        version = esc_html(&p.version),
        author = esc_html(if p.author.is_empty() { &p.repo } else { &p.author }),
        desc = esc_html(&p.description),
        fp = esc_html(&p.fingerprint()),
        license = if p.license.is_empty() { String::new() } else { format!(" · {}", esc_html(&p.license)) },
        home = esc_attr(&crate::util::esc_url(&p.homepage)),
    )
}

/// The Browse tab: search, then cards. `page` is plugin-install.php or theme-install.php.
pub fn browse(s: &Screen, kind: &str, page: &str) -> String {
    crate::directory::with_installed(s.app, || browse_inner(s, kind, page))
}

fn browse_inner(s: &Screen, kind: &str, page: &str) -> String {
    let q = s.req.get.str("q");
    let search = format!(
        "<form method=\"get\" action=\"{}\" class=\"search-box\" role=\"search\"><label class=\"screen-reader-text\" for=\"dir-q\">Search the directory</label><input type=\"search\" id=\"dir-q\" name=\"q\" value=\"{}\" placeholder=\"Search {}s\"> <button class=\"button\">Search</button></form>",
        esc_attr(&s.url(page)),
        esc_attr(&q),
        kind
    );
    let list = match crate::directory::search(kind, &q) {
        Err(e) => return format!("{search}{}", notice("warning", &format!("The directory can't be shown right now: {}. You can still upload a .zip.", esc_html(&e)))),
        Ok(l) => l,
    };
    if list.is_empty() {
        let msg = if q.is_empty() { format!("No {kind}s are listed yet.") } else { format!("No {kind}s match “{}”.", esc_html(&q)) };
        return format!("{search}<div class=\"rp-empty\"><p>{msg}</p></div>");
    }
    let cards: String = list.iter().map(|p| card(s, p, page)).collect();
    format!(
        "{search}<p class=\"description\">From the RustPress directory: every download is checked against the directory's signed list and its publisher's key. <b>Sandboxed</b> plugins can only do what their permissions say; <b>full access</b> ones run on the server like any program, so install those only from publishers you trust.</p><div class=\"rp-dir-grid\">{cards}</div>"
    )
}

/// The tabs above Add New: Browse (when the directory is on) and Upload.
/// Which tab of Add New: "browse", "upload" or "publish".
pub fn current_tab(s: &Screen) -> &'static str {
    match s.req.get.str("tab").as_str() {
        "publish" if s.can("manage_options") => "publish",
        _ if crate::directory::source().is_none() => "upload",
        "upload" => "upload",
        _ => "browse",
    }
}

pub fn tabs(s: &Screen, page: &str, current: &str) -> String {
    let tab = |label: &str, href: String, on: bool| {
        format!("<a href=\"{}\" class=\"nav-tab{}\"{}>{label}</a>", esc_attr(&href), if on { " nav-tab-active" } else { "" }, if on { " aria-current=\"page\"" } else { "" })
    };
    let browse = if crate::directory::source().is_some() { tab("Browse", s.url(page), current == "browse") } else { String::new() };
    let publish = if s.can("manage_options") { tab("Publish", s.url(&format!("{page}?tab=publish")), current == "publish") } else { String::new() };
    format!("<nav class=\"nav-tab-wrapper\" aria-label=\"Add New\">{browse}{}{publish}</nav>", tab("Upload", s.url(&format!("{page}?tab=upload")), current == "upload"))
}

/// Plugin and theme updates on Dashboard › Updates.
pub fn updates_section(s: &Screen) -> String {
    if crate::directory::source().is_none() {
        return String::new();
    }
    if let Err(e) = crate::directory::packages(false) {
        return format!("<h2>Plugins and themes</h2>{}", notice("warning", &format!("Couldn't check the directory for updates: {}", esc_html(&e))));
    }
    let list = crate::directory::with_installed(s.app, || crate::directory::updates(s.app));
    if list.is_empty() {
        return "<h2>Plugins and themes</h2><p>Everything installed from the directory is up to date.</p>".into();
    }
    let rows: String = list
        .iter()
        .map(|(p, v)| {
            format!(
                "<tr><td><b>{}</b> <span class=\"description\">{}</span></td><td>{} → <b>{}</b></td><td><form method=\"post\">{}<input type=\"hidden\" name=\"do\" value=\"package\"><input type=\"hidden\" name=\"kind\" value=\"{}\"><input type=\"hidden\" name=\"slug\" value=\"{}\"><button class=\"button button-primary\">Update</button></form></td></tr>",
                esc_html(&p.name),
                esc_html(&p.kind),
                esc_html(v),
                esc_html(&p.version),
                s.nonce_field("rp-update"),
                esc_attr(&p.kind),
                esc_attr(&p.slug)
            )
        })
        .collect();
    format!(
        "<h2>Plugins and themes</h2><p>New versions from the directory, each checked against its publisher's key before it replaces the installed one. Settings and data are kept.</p><table class=\"wp-list-table widefat striped\"><thead><tr><th scope=\"col\">Name</th><th scope=\"col\">Version</th><th scope=\"col\"><span class=\"screen-reader-text\">Action</span></th></tr></thead><tbody>{rows}</tbody></table>"
    )
}
