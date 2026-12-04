//! Tools › Export Personal Data and Tools › Erase Personal Data (privacy.rs).

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::privacy::{self, Request, EXPORT};
use crate::util::{esc_attr, esc_html};

/// `action`: privacy::EXPORT or privacy::ERASE.
pub fn screen(s: &Screen, action: &str) -> Resp {
    let app = s.app;
    let export = action == EXPORT;
    let (cap, file, title, nonce_action) = if export {
        ("export_others_personal_data", "export-personal-data.php", "Export Personal Data", "rp-privacy-export")
    } else {
        ("erase_others_personal_data", "erase-personal-data.php", "Erase Personal Data", "rp-privacy-erase")
    };
    if !s.can(cap) {
        return die_forbidden(app);
    }
    privacy::expire_old(app);
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check(nonce_action) {
            return expired(app);
        }
        let p = &s.req.post;
        // A request of this screen's kind.
        let request = || privacy::get(app, p.i64("id")).filter(|r| r.action == action);
        msg = match p.str("do").as_str() {
            "add" => match privacy::create(app, &p.str("email"), action, p.has("send_confirmation")) {
                Ok((id, key)) => {
                    if let (Some(key), Some(r)) = (key, privacy::get(app, id)) {
                        privacy::send_confirmation(app, &r, &key);
                        notice("success", "Confirmation request sent. The request can be fulfilled once it is confirmed.")
                    } else {
                        notice("success", "Request added.")
                    }
                }
                Err(e) => notice("error", &esc_html(&e)),
            },
            "resend" => match request().filter(|r| matches!(r.status.as_str(), "request-pending" | "request-failed")) {
                Some(r) => {
                    let key = privacy::new_key(app, r.id);
                    privacy::send_confirmation(app, &r, &key);
                    notice("success", "Confirmation request sent again.")
                }
                None => notice("error", "That request can't be sent again."),
            },
            "complete" => match request() {
                Some(r) if privacy::set_status(app, r.id, "request-completed") => notice("success", "Request marked as completed."),
                _ => notice("error", "That request no longer exists."),
            },
            "delete" => match request() {
                Some(r) if privacy::delete(app, r.id) => notice("success", "Request deleted."),
                _ => notice("error", "That request no longer exists."),
            },
            "download" if export => match request().filter(Request::ready) {
                Some(r) => match privacy::export_zip(app, &r.email) {
                    Ok(zip) => {
                        privacy::set_status(app, r.id, "request-completed");
                        crate::ai::audit(app, serde_json::json!({"event": "personal_data_export", "user": s.uid, "request": r.id}));
                        return Resp::new(200, "application/zip", zip)
                            .header("Content-Disposition", &format!("attachment; filename=\"{}\"", privacy::export_filename(&r.email)))
                            .header("Cache-Control", "no-store")
                            .header("X-Content-Type-Options", "nosniff");
                    }
                    Err(e) => {
                        privacy::set_status(app, r.id, "request-failed");
                        notice("error", &format!("The export could not be made: {}", esc_html(&e)))
                    }
                },
                None => notice("error", "That request isn't confirmed yet."),
            },
            "erase" if !export => match request().filter(Request::ready) {
                Some(r) => match privacy::erase(app, &r.email) {
                    Ok(out) => {
                        privacy::set_status(app, r.id, "request-completed");
                        crate::ai::audit(app, serde_json::json!({"event": "personal_data_erasure", "user": s.uid, "request": r.id, "removed": out.removed, "retained": out.retained}));
                        if out.removed > 0 {
                            crate::mail::queue(
                                app,
                                &r.email,
                                &format!("[{}] Erasure Request Fulfilled", app.blogname()),
                                &format!(
                                    "Howdy,\n\nYour request to erase your personal data on {} has been completed.\n\nRegards,\nAll at {}\n{}\n",
                                    app.blogname(),
                                    app.blogname(),
                                    app.home_url("/")
                                ),
                                None,
                            );
                        }
                        let mut m = if out.removed == 0 && out.retained == 0 {
                            "No personal data was found for this user.".to_string()
                        } else {
                            format!("{} item(s) erased, {} item(s) retained.", out.removed, out.retained)
                        };
                        for x in &out.messages {
                            m.push_str(&format!("<br>{}", esc_html(x)));
                        }
                        notice(if out.retained > 0 { "warning" } else { "success" }, &m)
                    }
                    Err(e) => {
                        privacy::set_status(app, r.id, "request-failed");
                        notice("error", &format!("The data could not be erased: {}", esc_html(&e)))
                    }
                },
                None => notice("error", "That request isn't confirmed yet."),
            },
            _ => String::new(),
        };
    }
    let nonce = s.nonce_field(nonce_action);
    let status = s.req.get.str("status");
    let status = if privacy::STATUSES.iter().any(|(k, _)| *k == status) { status } else { String::new() };
    let paged = s.req.get.i64("paged").max(1);
    let per = 20;
    let (list, total) = privacy::list(app, action, &status, per, (paged - 1) * per);
    let all = privacy::STATUSES.iter().map(|(k, _)| privacy::count(app, action, k)).sum::<i64>();
    let tabs: String = std::iter::once(("", "All", all))
        .chain(privacy::STATUSES.iter().map(|(k, l)| (*k, *l, privacy::count(app, action, k))))
        .map(|(k, l, n)| {
            let url = if k.is_empty() { s.url(file) } else { s.url(&format!("{file}?status={k}")) };
            let cur = if k == status { " class=\"current\"" } else { "" };
            format!("<li><a href=\"{}\"{cur}>{l} <span class=\"count\">({n})</span></a></li>", esc_attr(&url))
        })
        .collect::<Vec<_>>()
        .join(" | ");
    let fmt = |gmt: &str| {
        chrono::NaiveDateTime::parse_from_str(gmt, "%Y-%m-%d %H:%M:%S")
            .map(|d| (d + chrono::Duration::seconds((app.gmt_offset() * 3600.0) as i64)).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default()
    };
    let button = |id: i64, what: &str, label: &str, class: &str, confirm: &str| {
        let onclick = if confirm.is_empty() { String::new() } else { format!(" onclick=\"return confirm('{}')\"", esc_attr(confirm)) };
        format!("<form method=\"post\" style=\"display:inline\">{nonce}<input type=\"hidden\" name=\"do\" value=\"{what}\"><input type=\"hidden\" name=\"id\" value=\"{id}\"><button class=\"button {class}\"{onclick}>{label}</button></form>")
    };
    let rows: String = list
        .iter()
        .map(|r| {
            let label = privacy::STATUSES.iter().find(|(k, _)| *k == r.status).map(|(_, l)| *l).unwrap_or("Unknown");
            let next = if r.ready() {
                if export {
                    button(r.id, "download", "Download personal data", "button-primary", "")
                } else {
                    button(r.id, "erase", "Erase personal data", "button-primary", "Erase the personal data of this person? This cannot be undone.")
                }
            } else if r.status == "request-pending" {
                format!("Waiting for confirmation {}", button(r.id, "resend", "Resend email", "", ""))
            } else {
                button(r.id, "resend", "Send a new confirmation", "", "")
            };
            let complete = if r.status == "request-completed" { String::new() } else { button(r.id, "complete", "Mark as completed", "", "") };
            format!(
                "<tr><td><b>{}</b>{}</td><td>{label}</td><td>{}</td><td style=\"white-space:nowrap\">{next}</td><td style=\"white-space:nowrap\">{complete} {}</td></tr>",
                esc_html(&r.email),
                if r.user_id > 0 { " <span class=\"chip\">account</span>" } else { "" },
                esc_html(&fmt(&r.created_gmt)),
                button(r.id, "delete", "Delete", "button-link-delete", "Delete this request?"),
            )
        })
        .collect();
    let rows = if rows.is_empty() { "<tr><td colspan=\"5\">No items found.</td></tr>".to_string() } else { rows };
    let pages = (total + per - 1) / per;
    let pager = if pages > 1 {
        (1..=pages.min(50))
            .map(|n| {
                if n == paged {
                    format!("<span class=\"button disabled\">{n}</span>")
                } else {
                    format!("<a class=\"button\" href=\"{}\">{n}</a>", esc_attr(&s.url(&format!("{file}?status={}&paged={n}", crate::util::url_encode(&status)))))
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        String::new()
    };
    let intro = if export {
        "Make a copy of the personal data this site holds for someone (their profile, comments and signed-in sessions, and what plugins add), as a .zip with a JSON file and a readable page. The copy is made when you download it and is never stored on the site; send it to the person yourself."
    } else {
        "Erase the personal data this site holds for someone: their comments are kept but made anonymous, and their name and profile details are removed. The account itself stays (remove it under Users), and an administrator's data is never erased here."
    };
    let body = format!(
        r#"<div class="wrap"><h1>{title}</h1><hr class="wp-header-end">{msg}
<p class="description" style="max-width:760px">{intro}</p>
<form method="post" class="postbox" style="padding:12px 16px;max-width:760px">{nonce}<input type="hidden" name="do" value="add">
<h2 style="margin-top:0">Add Data {kind} Request</h2>
<p><label>Email address<br><input type="email" name="email" class="regular-text" required maxlength="100"></label></p>
<p><label><input type="checkbox" name="send_confirmation" value="1" checked> Send personal data {kind_lower} confirmation email</label><br><small style="color:var(--rp-text-muted)">The person confirms with a link that works for 24 hours. Without it, the request is ready at once.</small></p>
<p><button class="button button-primary">Send Request</button></p></form>
<ul class="subsubsub">{tabs}</ul>
<div style="overflow-x:auto;max-width:100%;clear:both"><table class="widefat striped" style="min-width:640px;background:var(--rp-surface);border-collapse:collapse"><thead><tr><th>Requester</th><th>Status</th><th>Requested</th><th>Next steps</th><th></th></tr></thead><tbody>{rows}</tbody></table></div>
<p>{total} request(s). {pager}</p></div>"#,
        kind = if export { "Export" } else { "Erasure" },
        kind_lower = if export { "export" } else { "erasure" },
    );
    page(s, title, file, &body)
}

#[cfg(test)]
mod tests {
    use crate::http::{Req, Resp};
    use crate::privacy;
    use std::collections::HashMap;

    fn call(app: &crate::app::App, uid: i64, method: &str, path: &str, body: &str) -> Resp {
        let mut h = HashMap::new();
        h.insert("content-type".to_string(), "application/x-www-form-urlencoded".to_string());
        h.insert("host".to_string(), "localhost".to_string());
        let req = Req::new(method, path, h, body.as_bytes().to_vec(), "192.0.2.50");
        crate::app::set_current_user(uid);
        let r = crate::admin::handle(app, &req);
        crate::app::set_current_user(0);
        r
    }

    fn header<'a>(r: &'a Resp, name: &str) -> Vec<&'a str> {
        r.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect()
    }

    #[test]
    fn only_site_managers_reach_the_privacy_tools() {
        let app = crate::testsite::site("privacy-403");
        let editor = crate::testsite::user(&app, "ed", "editor");
        let sub = crate::testsite::user(&app, "sub", "subscriber");
        let (id, _) = privacy::create(&app, "jane@example.com", privacy::EXPORT, false).unwrap();
        for uid in [editor, sub] {
            assert!(!app.user_can(uid, "export_others_personal_data", None) && !app.user_can(uid, "erase_others_personal_data", None));
            for path in ["/rp-admin/tools/export-personal-data", "/rp-admin/tools/erase-personal-data"] {
                assert_eq!(call(&app, uid, "GET", path, "").status, 403, "{path}");
            }
            let nonce = app.create_nonce("rp-privacy-export", uid, "");
            let r = call(&app, uid, "POST", "/rp-admin/tools/export-personal-data", &format!("do=download&id={id}&_wpnonce={nonce}"));
            assert_eq!(r.status, 403);
            assert!(!header(&r, "content-type").iter().any(|v| v.contains("zip")));
        }
        let admin = app.get_user_by("login", "admin").unwrap().id;
        assert!(app.user_can(admin, "export_others_personal_data", None) && app.user_can(admin, "erase_others_personal_data", None));
        privacy::create(&app, "a&b@example.com", privacy::EXPORT, false).unwrap();
        let r = call(&app, admin, "GET", "/rp-admin/tools/export-personal-data", "");
        assert_eq!(r.status, 200);
        let html = String::from_utf8_lossy(&r.body);
        assert!(html.contains("jane@example.com") && html.contains("a&amp;b@example.com") && !html.contains("a&b@"));
    }

    #[test]
    fn export_download_is_private_and_not_cached() {
        let app = crate::testsite::site("privacy-dl");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        let (id, _) = privacy::create(&app, "jane@example.com", privacy::EXPORT, false).unwrap();
        // Without the form's token: refused.
        assert_eq!(call(&app, admin, "POST", "/rp-admin/tools/export-personal-data", &format!("do=download&id={id}")).status, 403);
        // A pending request can't be downloaded yet.
        let (pending, _) = privacy::create(&app, "pending@example.com", privacy::EXPORT, true).unwrap();
        let nonce = app.create_nonce("rp-privacy-export", admin, "");
        let r = call(&app, admin, "POST", "/rp-admin/tools/export-personal-data", &format!("do=download&id={pending}&_wpnonce={nonce}"));
        assert!(header(&r, "content-type").iter().all(|v| v.starts_with("text/html")));
        let r = call(&app, admin, "POST", "/rp-admin/tools/export-personal-data", &format!("do=download&id={id}&_wpnonce={nonce}"));
        assert_eq!(r.status, 200);
        assert_eq!(header(&r, "content-type"), vec!["application/zip"]);
        assert!(header(&r, "content-disposition")[0].starts_with("attachment; filename=\"personal-data-jane-example-com-"));
        assert!(!header(&r, "cache-control").is_empty() && header(&r, "cache-control").iter().all(|v| *v == "no-store"));
        assert_eq!(header(&r, "x-content-type-options"), vec!["nosniff"]);
        assert!(header(&r, "location").is_empty());
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(r.body.clone())).unwrap();
        assert!(z.by_name("export.json").is_ok() && z.by_name("index.html").is_ok());
        assert_eq!(privacy::get(&app, id).unwrap().status, "request-completed");
        // Nothing was written where the public could fetch it.
        fn walk(d: &std::path::Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push(p.to_string_lossy().to_string());
                }
            }
        }
        let mut files = Vec::new();
        walk(&app.cfg.content_path(), &mut files);
        assert!(!files.iter().any(|f| f.ends_with(".zip") || f.contains("personal-data")), "{files:?}");
    }

    #[test]
    fn erase_screen_keeps_the_account() {
        let app = crate::testsite::site("privacy-erase-screen");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        let jane = crate::testsite::user(&app, "jane", "subscriber");
        app.db.update_meta(crate::db::MetaType::User, jane, "last_name", "Doe");
        let (id, _) = privacy::create(&app, "jane@example.com", privacy::ERASE, false).unwrap();
        let nonce = app.create_nonce("rp-privacy-erase", admin, "");
        let r = call(&app, admin, "POST", "/rp-admin/tools/erase-personal-data", &format!("do=erase&id={id}&_wpnonce={nonce}"));
        assert_eq!(r.status, 200);
        assert!(String::from_utf8_lossy(&r.body).contains("item(s) erased"));
        assert!(app.get_user(jane).is_some());
        assert!(app.db.get_meta(crate::db::MetaType::User, jane, "last_name").is_none());
        assert_eq!(privacy::get(&app, id).unwrap().status, "request-completed");
        // An administrator's request: kept, and said so.
        let (aid, _) = privacy::create(&app, "admin@example.com", privacy::ERASE, false).unwrap();
        let r = call(&app, admin, "POST", "/rp-admin/tools/erase-personal-data", &format!("do=erase&id={aid}&_wpnonce={nonce}"));
        assert!(String::from_utf8_lossy(&r.body).contains("administrator"));
        assert!(app.get_user_by("email", "admin@example.com").is_some());
    }

    #[test]
    fn confirmation_link_is_checked_and_throttled() {
        let app = crate::testsite::site("privacy-confirm");
        let (id, key) = privacy::create(&app, "jane@example.com", privacy::EXPORT, true).unwrap();
        let key = key.unwrap();
        let hit = |ip: &str, k: &str| {
            let req = Req::new("GET", &format!("/rp-login?action=confirmaction&request_id={id}&confirm_key={k}"), HashMap::new(), Vec::new(), ip);
            crate::login::handle(&app, &req)
        };
        let ip = "198.51.100.77";
        let statuses: Vec<u16> = (0..12).map(|_| hit(ip, "wrong-key").status).collect();
        assert!(statuses[..8].iter().all(|s| *s == 403), "{statuses:?}");
        assert!(statuses[8..].iter().all(|s| *s == 429), "{statuses:?}");
        // Held back even with the right key from that network...
        assert_eq!(hit(ip, &key).status, 429);
        assert_eq!(privacy::get(&app, id).unwrap().status, "request-pending");
        // ...but another network confirms.
        let r = hit("203.0.113.200", &key);
        assert_eq!(r.status, 200);
        assert!(String::from_utf8_lossy(&r.body).contains("Thanks for confirming"));
        assert_eq!(privacy::get(&app, id).unwrap().status, "request-confirmed");
        // Expired: refused.
        let (old, key) = privacy::create(&app, "old@example.com", privacy::ERASE, true).unwrap();
        app.db.execute("UPDATE {posts} SET post_modified_gmt='2000-01-01 00:00:00' WHERE ID=?1", &crate::db::params![old]).unwrap();
        let req = Req::new("GET", &format!("/rp-login?action=confirmaction&request_id={old}&confirm_key={}", key.unwrap()), HashMap::new(), Vec::new(), "203.0.113.201");
        let r = crate::login::handle(&app, &req);
        assert_eq!(r.status, 403);
        assert!(String::from_utf8_lossy(&r.body).contains("expired"));
        // The key never reaches the logs.
        assert!(!crate::logs::redact(&format!("GET /rp-login?action=confirmaction&request_id={old}&confirm_key=SECRETKEY1")).contains("SECRETKEY1"));
    }
}
