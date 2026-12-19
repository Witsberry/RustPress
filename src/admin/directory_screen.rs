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
    // Here, not in each screen that shows these buttons (themes, demos): installing needs the right.
    if !s.can(if kind == "theme" { "install_themes" } else { "install_plugins" }) {
        return Some(notice("error", "You aren't allowed to install that."));
    }
    let slug = s.req.post.str("slug");
    // Turning it on needs the right to turn things on.
    let activate = s.req.post.has("activate") && s.can(if kind == "theme" { "switch_themes" } else { "activate_plugins" });
    if s.req.post.has("merge") {
        return Some(match crate::directory_custom::start_merge(s.app, kind, &slug) {
            Ok(m) => format!(
                "{}<p><a class=\"button button-primary\" href=\"{}\">Ask an AI agent to finish the merge</a></p>",
                notice("success", &esc_html(&m)),
                esc_attr(&s.url(&format!(
                    "ai?prompt={}",
                    crate::util::url_encode(&format!(
                        "Finish merging the {kind} update in workspace project “{slug}”: keep this site's customizations, apply the publisher's changes, check it, then propose_install."
                    ))
                )))
            ),
            Err(e) => notice("error", &esc_html(&e)),
        });
    }
    let result = match crate::directory::find(kind, &slug) {
        Some(p) if s.req.post.has("switch") => crate::directory::switch_to(s.app, &p, &s.req.post.str("key"), &s.req.post.str("version")),
        Some(p) => crate::directory::install_with(s.app, &p, activate, s.req.post.has("overwrite")),
        None => Err(format!("“{slug}” isn't in the directory.")),
    };
    Some(match result {
        Ok(m) => {
            let mut out = notice("success", &esc_html(&m));
            if kind == "plugin"
                && !activate
                && s.can("activate_plugins")
                && !s.app.plugins.is_active(&slug)
                && crate::directory::find(kind, &slug).is_some_and(|p| matches!(crate::directory::state(s.app, &p), State::Installed(_)))
            {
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

fn extra_form(s: &Screen, p: &Package, page: &str, what: &str, label: &str, primary: bool) -> String {
    format!(
        "<form method=\"post\" action=\"{}\">{}<input type=\"hidden\" name=\"directory\" value=\"1\"><input type=\"hidden\" name=\"slug\" value=\"{}\"><input type=\"hidden\" name=\"{what}\" value=\"1\">{}<button class=\"button{}\"{}>{}</button></form>",
        esc_attr(&s.url(page)),
        s.nonce_field(NONCE),
        esc_attr(&p.slug),
        // A replace names the publisher and version the owner saw.
        if what == "switch" { format!("<input type=\"hidden\" name=\"key\" value=\"{}\"><input type=\"hidden\" name=\"version\" value=\"{}\">", esc_attr(&p.key), esc_attr(&p.version)) } else { String::new() },
        if primary { " button-primary" } else { "" },
        match what {
            "overwrite" => " onclick=\"return confirm('Replace the files you changed with the new version?')\"",
            "switch" => " onclick=\"return confirm('Replace the installed copy with this signed version? Its settings and data stay.')\"",
            _ => "",
        },
        esc_html(label)
    )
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
    let action = if !p.withdrawn.is_empty() {
        format!("<span class=\"description\">Withdrawn: {}</span>", esc_html(crate::directory::withdraw_reason(&p.withdrawn)))
    } else if !p.fits_this_version() {
        format!("<span class=\"description\">Needs RustPress {}</span>", esc_html(&p.requires_rustpress))
    } else {
        match &state {
            State::NotInstalled => format!("{}{}", form("Install & activate", true, true), form("Install", false, false)),
            State::Update(v) => {
                let changed = crate::directory_custom::changed_count(s.app, &p.kind, &p.slug);
                if changed == 0 {
                    format!("<span class=\"description\">{} installed</span>{}", esc_html(v), form(&format!("Update to {}", p.version), true, false))
                } else {
                    format!(
                        "<span class=\"description\">{} installed · you changed {changed} file(s)</span>{}{}",
                        esc_html(v),
                        extra_form(s, p, page, "merge", "Merge update (keeps your changes)", true),
                        extra_form(s, p, page, "overwrite", "Update and overwrite", false)
                    )
                }
            }
            State::Installed(_) => pill("rp-pill-success", "Installed"),
            // Uploaded or built here: the owner may switch it to this publisher's copy.
            State::Other => match crate::directory::switchable(s.app, p) {
                Ok(v) if s.can(if p.kind == "theme" { "install_themes" } else { "install_plugins" }) => format!(
                    "<span class=\"description\">{} installed here, not from the directory. Replacing it with this one by {} (key {}) replaces its files; its settings and data stay, and updates then come from this publisher.</span>{}",
                    esc_html(&v),
                    esc_html(&p.author),
                    esc_html(&crate::plugins::signing::fingerprint(&p.key)),
                    extra_form(s, p, page, "switch", &format!("Replace with {}", p.version), true)
                ),
                Ok(v) => format!("<span class=\"description\">{} installed here, not from this publisher</span>", esc_html(&v)),
                Err(e) => format!("<span class=\"description\">Another one with this name is installed. {}</span>", esc_html(&e)),
            },
        }
    };
    let requires = if p.requires.is_empty() { String::new() } else { format!("<p class=\"description\">Needs: {}</p>", esc_html(&p.requires.join(", "))) };
    format!(
        "<div class=\"rp-dir-card\">{shot}<div class=\"rp-dir-head\">{icon}<div><h3>{name}</h3><p class=\"description\">{version} · by {author}</p></div></div>\
         <p>{desc}</p>{requires}<p class=\"rp-dir-pills\">{trust} {access}</p>\
         <p class=\"description\">Signed by publisher key {fp}{license}. <a href=\"{details}\">Details<span class=\"screen-reader-text\"> about {name}</span></a></p>\
         <div class=\"rp-dir-actions\">{action}</div></div>",
        shot = if p.screenshot.is_empty() {
            String::new()
        } else {
            format!("<img class=\"rp-dir-thumb\" src=\"{}\" alt=\"\" width=\"400\" height=\"300\" loading=\"lazy\" decoding=\"async\">", esc_attr(&asset_url(s, p, "screenshot")))
        },
        icon = if p.icon.is_empty() {
            format!("<div class=\"rp-dir-icon\" aria-hidden=\"true\">{}</div>", esc_html(&p.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()))
        } else {
            format!("<img class=\"rp-dir-icon\" src=\"{}\" alt=\"\" width=\"44\" height=\"44\" loading=\"lazy\" decoding=\"async\">", esc_attr(&asset_url(s, p, "icon")))
        },
        name = esc_html(&p.name),
        version = esc_html(&p.version),
        author = esc_html(if p.author.is_empty() { &p.repo } else { &p.author }),
        desc = esc_html(&p.description),
        fp = esc_html(&p.fingerprint()),
        license = if p.license.is_empty() { String::new() } else { format!(" · {}", esc_html(&p.license)) },
        details = esc_attr(&s.url(&format!("directory-details.php?kind={}&slug={}", p.kind, crate::util::url_encode(&p.slug)))),
    )
}

/// The Browse tab: search, then cards. `page` is plugin-install.php or theme-install.php.
pub fn browse(s: &Screen, kind: &str, page: &str) -> String {
    crate::directory::with_installed(s.app, || browse_inner(s, kind, page))
}

fn browse_inner(s: &Screen, kind: &str, page: &str) -> String {
    let q = s.req.get.str("q");
    let sort = crate::directory::SORTS.iter().map(|(k, _)| *k).find(|k| *k == s.req.get.str("sort")).unwrap_or(crate::directory::SORTS[0].0);
    // Recommended, Popular, Trending, Latest: links that keep the search.
    let sorts = crate::directory::SORTS
        .iter()
        .map(|(k, label)| {
            let mut url = format!("{page}?sort={k}");
            if !q.is_empty() {
                url.push_str(&format!("&q={}", crate::util::url_encode(&q)));
            }
            let cur = if *k == sort { " class=\"current\" aria-current=\"page\"" } else { "" };
            format!("<li><a href=\"{}\"{cur}>{label}</a></li>", esc_attr(&s.url(&url)))
        })
        .collect::<Vec<_>>()
        .join(" | ");
    let search = format!(
        "<ul class=\"subsubsub\" aria-label=\"Order\">{sorts}</ul><form method=\"get\" action=\"{}\" class=\"search-box\" role=\"search\"><input type=\"hidden\" name=\"sort\" value=\"{sort}\"><label class=\"screen-reader-text\" for=\"dir-q\">Search the directory</label><input type=\"search\" id=\"dir-q\" name=\"q\" value=\"{}\" placeholder=\"Search {}s\"> <button class=\"button\">Search</button></form><div style=\"clear:both\"></div>",
        esc_attr(&s.url(page)),
        esc_attr(&q),
        kind
    );
    let list = match crate::directory::search(kind, &q).map(|mut l| {
        crate::directory::sort_packages(&mut l, sort);
        l
    }) {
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

/// Under an installed plugin or theme (Plugins and Themes screens): "Version X is available" with
/// the Update button of Dashboard › Updates, or the directory's merge choices when the owner
/// changed its files. A copy not installed from the directory is never shown a listing as its
/// update: the note names the publisher and key and links to the card that replaces it.
pub fn update_note(s: &Screen, o: &crate::directory::Offer) -> String {
    let p = &o.package;
    let may = s.can("manage_options") && if p.kind == "theme" { s.can("switch_themes") } else { s.can("install_plugins") };
    let details = s.url(&format!("directory-details.php?kind={}&slug={}", p.kind, crate::util::url_encode(&p.slug)));
    if o.switch {
        return format!(
            "<div class=\"rp-update-note\" style=\"margin-top:6px;padding:4px 8px;border-radius:var(--rp-radius);background:var(--rp-surface-2,var(--rp-warning-tint));font-size:var(--rp-text-sm)\">This copy wasn't installed from the directory, so it gets no updates. The directory has {} {} by {} (key {}): <a href=\"{}\">look at it</a> to replace this copy with it (its files are replaced; settings and data stay).</div>",
            esc_html(&p.name),
            esc_html(&p.version),
            esc_html(&p.author),
            esc_html(&crate::plugins::signing::fingerprint(&p.key)),
            esc_attr(&details)
        );
    }
    let action = if !p.fits_this_version() {
        format!(" Needs RustPress {}: update RustPress first.", esc_html(&p.requires_rustpress))
    } else if !may {
        String::new()
    } else if o.changed > 0 {
        format!(" You changed its files: <a href=\"{}\">review the update</a> to keep your changes.", esc_attr(&details))
    } else {
        format!(
            " <form method=\"post\" action=\"{}\" style=\"display:inline\">{}<input type=\"hidden\" name=\"do\" value=\"package\"><input type=\"hidden\" name=\"kind\" value=\"{}\"><input type=\"hidden\" name=\"slug\" value=\"{}\"><button class=\"button-link\">Update now<span class=\"screen-reader-text\"> {}</span></button></form>",
            esc_attr(&s.url("update-core.php")),
            s.nonce_field("rp-update"),
            esc_attr(&p.kind),
            esc_attr(&p.slug),
            esc_html(&p.name)
        )
    };
    format!(
        "<div class=\"rp-update-note\" style=\"margin-top:6px;padding:4px 8px;border-radius:var(--rp-radius);background:var(--rp-warning-tint);font-size:var(--rp-text-sm)\">Version {} is available. <a href=\"{}\">What's new</a>.{action}</div>",
        esc_html(&p.version),
        esc_attr(&details)
    )
}

/// Plugin and theme updates on Dashboard › Updates.
pub fn updates_section(s: &Screen) -> String {
    if crate::directory::source().is_none() {
        return String::new();
    }
    if let Err(e) = crate::directory::packages(false) {
        return format!("<h2>Plugins and themes</h2>{}", notice("warning", &format!("Couldn't check the directory for updates: {}", esc_html(&e))));
    }
    let list = crate::directory::offers(s.app);
    if list.is_empty() {
        return "<h2>Plugins and themes</h2><p>Everything installed from the directory is up to date.</p>".into();
    }
    let rows: String = list
        .iter()
        .map(|o| {
            let p = &o.package;
            let details = s.url(&format!("directory-details.php?kind={}&slug={}", p.kind, crate::util::url_encode(&p.slug)));
            // Not from the directory, or changed here: the card's choices (replace, merge), not a
            // plain update.
            let action = if o.switch {
                format!("<a href=\"{}\">Not installed from the directory: look at {} by {} to replace it</a>", esc_attr(&details), esc_html(&p.version), esc_html(&p.author))
            } else if o.changed > 0 {
                format!("<a href=\"{}\">You changed {} file(s): review the update</a>", esc_attr(&details), o.changed)
            } else {
                format!(
                    "<form method=\"post\">{}<input type=\"hidden\" name=\"do\" value=\"package\"><input type=\"hidden\" name=\"kind\" value=\"{}\"><input type=\"hidden\" name=\"slug\" value=\"{}\"><button class=\"button button-primary\">Update</button></form>",
                    s.nonce_field("rp-update"),
                    esc_attr(&p.kind),
                    esc_attr(&p.slug)
                )
            };
            format!("<tr><td><b>{}</b> <span class=\"description\">{}</span></td><td>{} → <b>{}</b></td><td>{action}</td></tr>", esc_html(&p.name), esc_html(&p.kind), esc_html(&o.installed), esc_html(&p.version))
        })
        .collect();
    format!(
        "<h2>Plugins and themes</h2><p>New versions from the directory, each checked against its publisher's key before it replaces the installed one. Settings and data are kept.</p><table class=\"wp-list-table widefat striped\"><thead><tr><th scope=\"col\">Name</th><th scope=\"col\">Version</th><th scope=\"col\"><span class=\"screen-reader-text\">Action</span></th></tr></thead><tbody>{rows}</tbody></table>"
    )
}

fn may_browse(s: &Screen, kind: &str) -> bool {
    if kind == "theme" {
        s.can("switch_themes") && s.can("manage_options")
    } else {
        s.can("install_plugins")
    }
}

/// directory-asset.php?kind=…&slug=…&what=screenshot|icon|readme: a listing's picture, icon or page,
/// checked against the signed list (directory::asset) and served from this site.
pub fn asset_route(s: &Screen) -> crate::http::Resp {
    let kind = if s.req.get.str("kind") == "theme" { "theme" } else { "plugin" };
    if !may_browse(s, kind) {
        return super::die_forbidden(s.app);
    }
    let what = match s.req.get.str("what").as_str() {
        "readme" => "readme".to_string(),
        "icon" => "icon".to_string(),
        "shot" => format!("shot-{}", s.req.get.str("n").parse::<usize>().unwrap_or(usize::MAX)),
        _ => "screenshot".to_string(),
    };
    let what = what.as_str();
    let Some(p) = crate::directory::find(kind, &s.req.get.str("slug")) else {
        return crate::http::Resp::new(404, "text/plain; charset=utf-8", b"Not found".to_vec());
    };
    match crate::directory::asset(&p, what) {
        Ok(data) => {
            let ctype = if what == "readme" { "text/plain; charset=utf-8" } else { "image/webp" };
            crate::http::Resp::new(200, ctype, data)
                .header("X-Content-Type-Options", "nosniff")
                .header("Content-Security-Policy", "default-src 'none'; sandbox")
                .header("Cache-Control", "private, max-age=86400")
        }
        Err(_) => crate::http::Resp::new(404, "text/plain; charset=utf-8", b"Not found".to_vec()),
    }
}

/// directory-details.php?kind=…&slug=…: a listing's screenshot, facts and README.
pub fn details(s: &Screen) -> crate::http::Resp {
    let kind = if s.req.get.str("kind") == "theme" { "theme" } else { "plugin" };
    if !may_browse(s, kind) {
        return super::die_forbidden(s.app);
    }
    let page = if kind == "theme" { "theme-install.php" } else { "plugin-install.php" };
    let Some(p) = crate::directory::find(kind, &s.req.get.str("slug")) else {
        return super::page(s, "Not found", page, &format!("<div class=\"wrap\"><h1>Not found</h1><p>That isn't in the directory. <a href=\"{}\">Back</a></p></div>", esc_attr(&s.url(page))));
    };
    let shot = gallery(s, &p);
    // README pictures that name one of the package's screenshots (`![…](screenshots/2.webp)`)
    // show it; any other picture stays a link.
    let pictures = |file: &str| p.gallery.iter().position(|g| g.file == file.trim_start_matches("./")).map(|n| shot_url(s, &p, n));
    let readme = crate::directory::asset(&p, "readme").ok().map(|d| markdown_with(&String::from_utf8_lossy(&d), &pictures)).unwrap_or_else(|| format!("<p>{}</p>", esc_html(&p.description)));
    let perms = p.permissions.as_ref().map(|v| if v.is_empty() { "none".to_string() } else { v.join(", ") }).unwrap_or_else(|| "everything (no list)".into());
    let withdrawn = if p.withdrawn.is_empty() {
        String::new()
    } else {
        notice(
            "error",
            &format!(
                "<b>The directory withdrew this {}</b> because {}.{} It can't be installed or updated from here.",
                esc_html(&p.kind),
                esc_html(crate::directory::withdraw_reason(&p.withdrawn)),
                if p.withdrawn_note.is_empty() { String::new() } else { format!(" {}", esc_html(&p.withdrawn_note)) }
            ),
        )
    };
    let body = format!(
        "<div class=\"wrap\"><h1>{name} <span class=\"description\">{version}</span></h1>{withdrawn}<p><a href=\"{back}\">← Back to the directory</a></p>\
         <div class=\"rp-dir-details\"><div>{shot}<div class=\"rp-dir-readme\">{readme}</div></div>\
         <aside class=\"rp-dir-facts\">{card}<dl><dt>Access</dt><dd>{access}</dd><dt>Permissions</dt><dd>{perms}</dd><dt>Needs</dt><dd>{needs}</dd><dt>Licence</dt><dd>{license}</dd><dt>Released</dt><dd>{released}</dd>{downloads}<dt>Publisher key</dt><dd><code>{fp}</code></dd></dl>\
         <p><a href=\"{home}\" target=\"_blank\" rel=\"noopener noreferrer\">Homepage</a> · <a href=\"https://github.com/{repo}\" target=\"_blank\" rel=\"noopener noreferrer\">Source</a> · <a href=\"https://github.com/{repo}/issues\" target=\"_blank\" rel=\"noopener noreferrer\">Issues</a></p>{report}</aside></div></div>",
        name = esc_html(&p.name),
        version = esc_html(&p.version),
        back = esc_attr(&s.url(page)),
        card = card(s, &p, page),
        access = esc_html(&p.access_label()),
        perms = esc_html(&perms),
        needs = esc_html(&if p.requires.is_empty() { "nothing else".to_string() } else { p.requires.join(", ") }),
        license = esc_html(if p.license.is_empty() { "not stated" } else { &p.license }),
        released = esc_html(p.released.get(..10).unwrap_or(&p.released)),
        downloads = downloads(&p),
        fp = esc_html(&p.fingerprint()),
        home = esc_attr(&crate::util::esc_url(&p.homepage)),
        repo = esc_attr(&p.repo),
        report = report_links(&p),
    );
    super::page(s, &p.name, page, &body)
}

/// Reporting a listing to the directory (the public one only: another directory has its own
/// ways). A security problem or malicious code goes privately; anything else is a pre-filled
/// issue the person reviews and submits on GitHub. Nothing is sent from the site.
fn report_links(p: &Package) -> String {
    if crate::directory::source().is_none_or(|(u, _)| u != crate::directory::DEFAULT_URL) {
        return String::new();
    }
    let repo = crate::directory_publish::DIRECTORY_REPO;
    let title = format!("Report: {} {} ({})", p.kind, p.slug, p.version);
    let body = format!(
        "**Package:** {} `{}` {}\n**Source:** https://github.com/{}\n\n**What's wrong** (impersonation, stolen code, spam, misleading listing, broken, other):\n\n\n**Evidence** (links, steps, files):\n\n\nMalicious code or a security problem? Don't post it here: report it privately at https://github.com/{repo}/security/advisories/new",
        p.kind, p.slug, p.version, p.repo
    );
    format!(
        "<p class=\"description\">Something wrong with this listing? <a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">Report it to the directory</a> · Malicious or a security problem: <a href=\"https://github.com/{repo}/security/advisories/new\" target=\"_blank\" rel=\"noopener noreferrer\">report privately</a></p>",
        esc_attr(&crate::directory::issue_url(repo, &title, &body))
    )
}

/// "1,234": a count with thousands separated.
fn count(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The Downloads fact: total, the last 7 days, and a bar per day for the last 30 (when the
/// directory has counted that long). Nothing before the first count.
fn downloads(p: &Package) -> String {
    if p.downloads_day.is_empty() {
        return String::new();
    }
    let week = p.downloads_in(7).map(|n| format!(" · {} in the last 7 days", count(n))).unwrap_or_default();
    let days = p.daily_downloads(30);
    let chart = if days.len() >= 2 {
        let top = days.iter().copied().max().unwrap_or(0).max(1);
        let bars: String = days
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let h = if *n == 0 { 1 } else { (*n * 22 / top).max(2) };
                format!("<rect x=\"{}\" y=\"{}\" width=\"3\" height=\"{h}\"><title>{}</title></rect>", i * 4, 24 - h, count(*n))
            })
            .collect();
        format!(
            "<br><svg class=\"rp-dir-trend\" width=\"{w}\" height=\"24\" viewBox=\"0 0 {w} 24\" fill=\"currentColor\" role=\"img\" aria-label=\"Downloads per day, last {n} days\">{bars}</svg>",
            w = days.len() * 4,
            n = days.len()
        )
    } else {
        String::new()
    };
    format!("<dt>Downloads</dt><dd>{}{week}{chart}</dd>", count(p.downloads))
}

fn asset_url(s: &Screen, p: &Package, what: &str) -> String {
    let sha = match what {
        "icon" => &p.icon_sha256,
        "readme" => &p.readme_sha256,
        _ => &p.screenshot_sha256,
    };
    s.url(&format!("directory-asset.php?kind={}&slug={}&what={what}&v={}", p.kind, crate::util::url_encode(&p.slug), sha.get(..12).unwrap_or("")))
}

/// The address of gallery picture `n` (from 0).
fn shot_url(s: &Screen, p: &Package, n: usize) -> String {
    let v = p.gallery.get(n).map(|g| g.sha256().get(..12).unwrap_or("").to_string()).unwrap_or_default();
    s.url(&format!("directory-asset.php?kind={}&slug={}&what=shot&n={n}&v={v}", p.kind, crate::util::url_encode(&p.slug)))
}

/// The Details page's pictures: one screenshot as it is; several as a carousel (arrows, swipe or
/// scroll, keyboard, and thumbnails) that works without script too (it scrolls).
fn gallery(s: &Screen, p: &Package) -> String {
    if p.gallery.len() < 2 {
        return if p.screenshot.is_empty() {
            String::new()
        } else {
            format!("<img class=\"rp-dir-shot\" src=\"{}\" alt=\"Screenshot of {}\" width=\"1200\" height=\"900\" loading=\"lazy\">", esc_attr(&asset_url(s, p, "screenshot")), esc_attr(&p.name))
        };
    }
    let n = p.gallery.len();
    let slides: String = (0..n)
        .map(|i| {
            format!("<img class=\"rp-dir-shot\" src=\"{}\" alt=\"Screenshot {} of {n} of {}\" width=\"1200\" height=\"900\" loading=\"lazy\">", esc_attr(&shot_url(s, p, i)), i + 1, esc_attr(&p.name))
        })
        .collect();
    let thumbs: String = (0..n)
        .map(|i| {
            format!(
                "<button type=\"button\" class=\"rp-dir-thumb-btn\" :aria-current=\"i === {i} ? 'true' : 'false'\" @click=\"go({i})\"><img src=\"{}\" alt=\"\" width=\"120\" height=\"90\" loading=\"lazy\"><span class=\"screen-reader-text\">Show screenshot {}</span></button>",
                esc_attr(&shot_url(s, p, i)),
                i + 1
            )
        })
        .collect();
    format!(
        "<div class=\"rp-dir-gallery\" role=\"region\" aria-roledescription=\"carousel\" aria-label=\"Screenshots\" x-data=\"{{i: 0, n: {n}, go(k) {{ this.i = (k + this.n) % this.n; this.$refs.s.scrollTo({{left: this.i * this.$refs.s.clientWidth, behavior: 'smooth'}}) }}}}\" @keydown.left.prevent=\"go(i - 1)\" @keydown.right.prevent=\"go(i + 1)\">\
         <div class=\"rp-dir-slides\" x-ref=\"s\" tabindex=\"0\" @scroll.debounce.100ms=\"i = Math.round($el.scrollLeft / $el.clientWidth)\">{slides}</div>\
         <button type=\"button\" class=\"rp-dir-nav rp-dir-prev\" @click=\"go(i - 1)\" aria-label=\"Previous screenshot\">‹</button><button type=\"button\" class=\"rp-dir-nav rp-dir-next\" @click=\"go(i + 1)\" aria-label=\"Next screenshot\">›</button>\
         <p class=\"rp-dir-count description\" aria-live=\"polite\"><span x-text=\"i + 1\">1</span> / {n}</p><div class=\"rp-dir-thumbs\">{thumbs}</div></div>"
    )
}

/// A safe subset of Markdown for README pages: headings, paragraphs, lists, code blocks, inline
/// code, bold, italics and https links. Everything is escaped first; no raw HTML.
#[cfg(test)]
fn markdown(text: &str) -> String {
    markdown_with(text, &|_| None)
}

/// As `markdown`, with `pictures` giving the address for a relative image (`![alt](file)`) the
/// page may show; others are left as text.
pub fn markdown_with(text: &str, pictures: &dyn Fn(&str) -> Option<String>) -> String {
    // Badges (shields.io, workflow badge.svg) are for GitHub's page: left out here, with the link
    // around them.
    static BADGE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"\[?!\[[^\]\n]{0,200}\]\(https://(?:img\.shields\.io/|[^\s)"<>]{1,300}/badge\.svg)[^\s)"<>]{0,500}\)(?:\]\([^\s)"<>]{1,500}\))?"#).unwrap());
    let text = &BADGE.replace_all(text, "");
    fn inline(t: &str, pictures: &dyn Fn(&str) -> Option<String>) -> String {
        static LOCAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"!\[([^\]]{0,200})\]\(((?:\./)?[A-Za-z0-9_][A-Za-z0-9_./-]{0,100})\)").unwrap());
        static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\[([^\]]{1,200})\]\((https://[^\s)"<>]{1,500})\)"#).unwrap());
        static BOLD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\*\*([^*]{1,500})\*\*").unwrap());
        static EM: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(^|[\s(])\*([^*\s][^*]{0,500})\*").unwrap());
        let styled = |raw: &str| {
            let e = esc_html(raw);
            let e = BOLD.replace_all(&e, "<strong>$1</strong>");
            EM.replace_all(&e, "$1<em>$2</em>").into_owned()
        };
        // Links, then bold and italics.
        let links = |part: &str, out: &mut String| {
            let mut last = 0;
            for c in LINK.captures_iter(part) {
                let m = c.get(0).unwrap();
                // An image `![alt](url)` shows as a link to it (no outside images in the admin).
                let image = part[..m.start()].ends_with('!');
                out.push_str(&styled(&part[last..if image { m.start() - 1 } else { m.start() }]));
                if image {
                    out.push_str(&format!("<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer nofollow\">Image: {}</a>", esc_attr(&c[2]), esc_html(&c[1])));
                } else {
                    out.push_str(&format!("<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer nofollow\">{}</a>", esc_attr(&c[2]), esc_html(&c[1])));
                }
                last = m.end();
            }
            out.push_str(&styled(&part[last..]));
        };
        let mut out = String::new();
        // Code spans first (escaped as they are), then the package's own pictures, then links and
        // styling. An unpaired backtick stays a backtick.
        let parts: Vec<&str> = if t.matches('`').count() % 2 == 0 { t.split('`').collect() } else { vec![t] };
        for (i, part) in parts.iter().copied().enumerate() {
            if i % 2 == 1 {
                out.push_str(&format!("<code>{}</code>", esc_html(part)));
                continue;
            }
            let mut last = 0;
            for c in LOCAL.captures_iter(part) {
                let Some(url) = pictures(&c[2]) else { continue };
                let m = c.get(0).unwrap();
                links(&part[last..m.start()], &mut out);
                out.push_str(&format!("<img class=\"rp-dir-readme-img\" src=\"{}\" alt=\"{}\" loading=\"lazy\">", esc_attr(&url), esc_attr(&c[1])));
                last = m.end();
            }
            links(&part[last..], &mut out);
        }
        out
    }
    let (mut out, mut para, mut list, mut code) = (String::new(), Vec::<String>::new(), Vec::<String>::new(), None::<Vec<String>>);
    let mut ordered = false;
    static OL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^\d{1,3}[.)] ").unwrap());
    let flush = |out: &mut String, para: &mut Vec<String>, list: &mut Vec<String>, ordered: bool| {
        if !para.is_empty() {
            out.push_str(&format!("<p>{}</p>", inline(&para.join(" "), pictures)));
            para.clear();
        }
        if !list.is_empty() {
            let tag = if ordered { "ol" } else { "ul" };
            out.push_str(&format!("<{tag}>{}</{tag}>", list.iter().map(|l| format!("<li>{}</li>", inline(l, pictures))).collect::<String>()));
            list.clear();
        }
    };
    for line in text.lines().take(2000) {
        if let Some(c) = code.as_mut() {
            if line.trim_start().starts_with("```") {
                out.push_str(&format!("<pre><code>{}</code></pre>", esc_html(&c.join("\n"))));
                code = None;
            } else {
                c.push(line.to_string());
            }
            continue;
        }
        let t = line.trim();
        if t.starts_with("```") {
            flush(&mut out, &mut para, &mut list, ordered);
            code = Some(Vec::new());
        } else if t.is_empty() {
            flush(&mut out, &mut para, &mut list, ordered);
        } else if let Some(h) = (1..=6).rev().find(|n| t.starts_with(&format!("{} ", "#".repeat(*n)))) {
            flush(&mut out, &mut para, &mut list, ordered);
            let level = (h + 1).min(6); // the page's own h1 is the name
            out.push_str(&format!("<h{level}>{}</h{level}>", inline(t[h..].trim(), pictures)));
        } else if let Some((item, is_ol)) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).map(|i| (i, false)).or_else(|| OL.find(t).map(|m| (&t[m.end()..], true))) {
            if !para.is_empty() || (!list.is_empty() && is_ol != ordered) {
                flush(&mut out, &mut para, &mut list, ordered);
            }
            ordered = is_ol;
            list.push(item.to_string());
        } else {
            if !list.is_empty() {
                flush(&mut out, &mut para, &mut list, ordered);
            }
            para.push(t.to_string());
        }
    }
    if let Some(c) = code {
        out.push_str(&format!("<pre><code>{}</code></pre>", esc_html(&c.join("\n"))));
    }
    flush(&mut out, &mut para, &mut list, ordered);
    out
}

#[cfg(test)]
mod markdown_tests {
    /// Downloads show once counted: total, the week, and a bar per day.
    #[test]
    fn downloads_fact() {
        assert_eq!(super::count(0), "0");
        assert_eq!(super::count(1234567), "1,234,567");
        assert_eq!(super::count(999), "999");
        let mut p = crate::directory::Package::default();
        assert_eq!(super::downloads(&p), "", "not counted yet");
        p.downloads_day = "2026-12-18".into();
        p.downloads = 1500;
        p.downloads_history = (0..=10).map(|i| 1000 + i * 50).collect();
        let h = super::downloads(&p);
        assert!(h.contains("1,500 · 350 in the last 7 days") && h.matches("<rect").count() == 10, "{h}");
    }

    /// The report links go to the public directory's repository: an issue the person reviews,
    /// and private reporting for malicious code.
    #[test]
    fn report_links_for_the_public_directory() {
        let _g = crate::directory::tests_env_lock();
        std::env::remove_var("RP_DIRECTORY");
        std::env::remove_var("RP_DIRECTORY_URL");
        let p = crate::directory::Package { kind: "plugin".into(), slug: "shop".into(), version: "1.2.0".into(), repo: "ana/shop".into(), ..Default::default() };
        let h = super::report_links(&p);
        assert!(h.contains("https://github.com/Witsberry/rustpress-directory/issues/new?title=Report%3A%20plugin%20shop%20%281%2E2%2E0%29"), "{h}");
        assert!(h.contains("https://github.com/Witsberry/rustpress-directory/security/advisories/new"), "{h}");
        std::env::set_var("RP_DIRECTORY_URL", "https://dir.example.com/index.json");
        assert_eq!(super::report_links(&p), "", "another directory has its own ways");
        std::env::remove_var("RP_DIRECTORY_URL");
    }

    /// GitHub badges are left out of the Details page, with their links.
    #[test]
    fn readme_badges_are_left_out() {
        let h = super::markdown("# Shop\n\n[![Downloads](https://img.shields.io/github/downloads/ana/shop/total)](https://github.com/ana/shop/releases) ![CI](https://github.com/ana/shop/actions/workflows/ci.yml/badge.svg)\n\nSells things.");
        assert!(!h.contains("shields") && !h.contains("badge.svg") && !h.contains("Downloads") && !h.contains("releases"), "{h}");
        assert!(h.contains("Sells things."), "{h}");
        let h = super::markdown("[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE) ok");
        assert!(!h.contains("](") && h.contains("ok"), "a badge linking a file: {h}");
    }

    /// README text can't inject HTML, scripts or non-https links.
    #[test]
    fn readme_markdown_is_safe() {
        let h = super::markdown("# Title\n\nHello **bold** and `<b>` [x](https://ex.com/a?b=1) [y](javascript:alert(1)) <script>alert(1)</script>\n\n- one\n- two\n\n```\n<img onerror=x>\n```");
        assert!(h.contains("<h2>Title</h2>") && h.contains("<strong>bold</strong>") && h.contains("<code>&lt;b&gt;</code>"), "{h}");
        assert!(h.contains("<a href=\"https:") && h.contains("ex.com"), "{h}");
        assert!(!h.contains("<script") && !h.contains("href=\"javascript") && !h.contains("<img"), "{h}");
        assert!(h.contains("<ul><li>one</li><li>two</li></ul>") && h.contains("&lt;img onerror=x&gt;"), "{h}");
        let h = super::markdown("1. a\n2. b\n\nan `odd backtick and ![logo](https://ex.com/l.png)");
        assert!(h.contains("<ol><li>a</li><li>b</li></ol>") && h.contains("`odd") && h.contains("Image: logo") && !h.contains("<img"), "{h}");
    }

    /// README pictures show only the package's own screenshots, by the address the page gives.
    #[test]
    fn readme_shows_package_screenshots() {
        let pics = |f: &str| (f.trim_start_matches("./") == "screenshots/2.webp").then(|| "/wp-admin/directory-asset.php?what=shot&n=1".to_string());
        let h = super::markdown_with("![Settings \"page\"](./screenshots/2.webp) and ![x](../../etc/passwd) ![y](https://ex.com/t.png)\n\n- ![z](screenshots/2.webp)", &pics);
        assert!(h.contains("<img class=\"rp-dir-readme-img\" src=\"/wp-admin/directory-asset.php?what=shot&amp;n=1\" alt=\"Settings &quot;page&quot;\""), "{h}");
        assert_eq!(h.matches("<img").count(), 2, "{h}");
        assert!(!h.contains("src=\"../"), "{h}");
        assert!(!h.contains("passwd\"") && h.contains("Image: y"), "{h}");
        // In a code span it is text; a picture the package doesn't have stays as written.
        let h = super::markdown_with("Embed `![t](screenshots/2.webp)` or `![l](logo.png)`; ![l](logo.png)", &pics);
        assert!(h.contains("<code>![t](screenshots/2.webp)</code>") && h.contains("<code>![l](logo.png)</code>") && h.contains("; ![l](logo.png)") && !h.contains("<img"), "{h}");
    }
}
