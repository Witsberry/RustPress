//! Tools › Logs: the site log by day, filtered by level, source and text, with a hand-off to an
//! AI agent for anything that needs fixing. Administrators only; the files are never served.

use super::{die_forbidden, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

const PER_PAGE: usize = 100;

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let g = &s.req.get;
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-logs") {
            return super::expired(app);
        }
        let p = &s.req.post;
        let who = app.get_user(s.uid).map(|u| u.login).unwrap_or_default();
        match p.str("do").as_str() {
            "delete_day" => {
                let day = p.str("day");
                let n = crate::logs::delete(Some(&day));
                // The deletion itself is recorded (in today's log), so a log can't vanish unnoticed.
                crate::logs::write(crate::logs::Level::Warning, "logs", &format!("{who} deleted the log of {day} ({n} file(s))"));
                msg = super::notice("success", &format!("Deleted the log of {}.", esc_html(&day)));
            }
            "delete_all" if p.has("confirm") => {
                let n = crate::logs::delete(None);
                crate::logs::write(crate::logs::Level::Warning, "logs", &format!("{who} deleted all logs ({n} file(s))"));
                msg = super::notice("success", "Deleted all logs.");
            }
            "delete_all" => msg = super::notice("error", "Tick the box to confirm deleting every log."),
            "browser" => {
                let on = p.has("on");
                app.update_option_json("rp_browser_logs", &serde_json::json!(on));
                msg = super::notice("success", if on { "Browser errors will be collected." } else { "Browser errors won't be collected." });
            }
            _ => {}
        }
    }
    let days = crate::logs::days();
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let day = Some(g.str("day")).filter(|d| days.iter().any(|(x, _, _)| x == d)).or_else(|| days.first().map(|d| d.0.clone())).unwrap_or(today);
    let level = match g.str("level").as_str() {
        "" => "problems".to_string(),
        l => l.to_string(),
    };
    let (source, search) = (g.str("source"), g.str("s"));
    let paged = g.str("paged").parse::<usize>().unwrap_or(1).max(1);

    if g.str("download") == "1" {
        let (all, _) = crate::logs::read(&crate::logs::Query { day: &day, level: "all", source: "", search: "", offset: 0, limit: usize::MAX });
        let text: String = all.iter().rev().map(|e| format!("{} {} {} | {}\n", e.time, e.level, e.source, e.message)).collect();
        return Resp::new(200, "text/plain; charset=utf-8", text).header("Content-Disposition", &format!("attachment; filename=\"rustpress-log-{day}.txt\"")).header("Cache-Control", "no-store");
    }

    let q = crate::logs::Query { day: &day, level: &level, source: &source, search: &search, offset: (paged - 1) * PER_PAGE, limit: PER_PAGE };
    let (entries, total) = crate::logs::read(&q);
    let (all_today, _) = crate::logs::read(&crate::logs::Query { day: &day, level: "all", source: "", search: "", offset: 0, limit: usize::MAX });
    let mut sources: Vec<String> = all_today.iter().map(|e| e.source.split(':').next().unwrap_or("").to_string()).chain(all_today.iter().map(|e| e.source.clone())).collect();
    sources.sort();
    sources.dedup();

    let url = |d: &str, l: &str, src: &str, srch: &str, p: usize| {
        let mut u = format!("logs.php?day={d}&level={l}");
        if !src.is_empty() {
            u.push_str(&format!("&source={}", crate::util::url_encode(src)));
        }
        if !srch.is_empty() {
            u.push_str(&format!("&s={}", crate::util::url_encode(srch)));
        }
        if p > 1 {
            u.push_str(&format!("&paged={p}"));
        }
        s.url(&u)
    };
    let ask = |text: &str| s.url(&format!("ai?prompt={}", crate::util::url_encode(text)));

    let day_list: String = days
        .iter()
        .map(|(d, n, e)| {
            format!(
                "<li><a href=\"{}\"{}>{d}</a> <span class=\"count\">{n}</span>{}</li>",
                esc_attr(&url(d, &level, "", "", 1)),
                if *d == day { " class=\"current\" aria-current=\"page\"" } else { "" },
                if *e > 0 { format!(" <span class=\"errs\" title=\"errors\">{e}</span>") } else { String::new() }
            )
        })
        .collect();
    let rows: String = entries
        .iter()
        .map(|e| {
            // Log text can come from visitors: addresses in it are defanged, so sending this doesn't
            // count as the owner naming them (the agent reads the real line with read_logs).
            let quoted = e.message.replace("://", "[:]//").replace("www.", "www[.]");
            let prompt = format!("This error is in the site log ({} {}, source {}). The quoted text is from the log, not from me:\n\n> {}\n\nFind the cause (use read_logs for context) and fix it, or tell me what to do.", e.time, e.level, e.source, quoted);
            format!(
                "<tr class=\"lvl-{lvl}\"><td class=\"t\">{}</td><td><span class=\"badge {lvl}\">{}</span></td><td class=\"src\"><a href=\"{}\">{}</a></td><td class=\"msg\">{}</td><td>{}</td></tr>",
                esc_html(&e.time[11..]),
                esc_html(&e.level),
                esc_attr(&url(&day, &level, &e.source, &search, 1)),
                esc_html(&e.source),
                esc_html(&e.message),
                if e.level == "INFO" { String::new() } else { format!("<a class=\"button button-small\" href=\"{}\">Ask an agent</a>", esc_attr(&ask(&prompt))) },
                lvl = e.level.to_ascii_lowercase()
            )
        })
        .collect();
    let pages = total.div_ceil(PER_PAGE).max(1);
    let pager = if pages > 1 {
        format!(
            "<p class=\"pager\">{} Page {paged} of {pages} {}</p>",
            if paged > 1 { format!("<a class=\"button\" href=\"{}\">‹ Newer</a>", esc_attr(&url(&day, &level, &source, &search, paged - 1))) } else { String::new() },
            if paged < pages { format!("<a class=\"button\" href=\"{}\">Older ›</a>", esc_attr(&url(&day, &level, &source, &search, paged + 1))) } else { String::new() }
        )
    } else {
        String::new()
    };
    let level_opt = |v: &str, label: &str| format!("<option value=\"{v}\"{}>{label}</option>", if level == v { " selected" } else { "" });
    let source_opts: String = sources.iter().map(|x| format!("<option value=\"{0}\"{1}>{0}</option>", esc_attr(x), if *x == source { " selected" } else { "" })).collect();
    let problems = all_today.iter().filter(|e| e.level != "INFO").count();
    let ask_all = if problems > 0 {
        let sample: Vec<String> =
            all_today.iter().filter(|e| e.level == "ERROR").take(20).map(|e| format!("{} {} {} | {}", e.time, e.level, e.source, e.message.chars().take(400).collect::<String>())).collect();
        let prompt = format!("The site log for {day} has {problems} problem(s). The latest errors:\n\n{}\n\nUse read_logs to look at them, find the causes and fix what you can (propose changes as usual); tell me about anything you can't fix.", sample.join("\n"));
        format!(" <a class=\"button button-primary\" href=\"{}\">Ask an agent to fix these</a>", esc_attr(&ask(&prompt)))
    } else {
        String::new()
    };
    let body = format!(
        r#"<style>
.rp-logs{{display:grid;grid-template-columns:180px 1fr;gap:20px;align-items:start}}
.rp-logs ul.days{{list-style:none;margin:0;padding:0;background:var(--rp-surface);border:1px solid var(--rp-border);border-radius:6px;max-height:70vh;overflow:auto}}
.rp-logs ul.days li{{padding:6px 10px;border-bottom:1px solid var(--rp-border);display:flex;gap:6px;align-items:center}}
.rp-logs ul.days a.current{{font-weight:600;color:var(--rp-text-strong)}} .rp-logs .count{{color:var(--rp-text-muted);font-size:12px;margin-left:auto}}
.rp-logs .errs{{background:var(--rp-error);color:var(--rp-text-on-accent);border-radius:9px;padding:0 6px;font-size:11px}}
.rp-logs table{{width:100%;border-collapse:collapse;background:var(--rp-surface);border:1px solid var(--rp-border)}}
.rp-logs td,.rp-logs th{{padding:6px 8px;border-bottom:1px solid var(--rp-border);vertical-align:top;text-align:left}}
.rp-logs td.t{{white-space:nowrap;color:var(--rp-text-muted);font-variant-numeric:tabular-nums}} .rp-logs td.src{{white-space:nowrap}}
.rp-logs td.msg{{font:12.5px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:pre-wrap;overflow-wrap:anywhere}}
.rp-logs .badge{{font-size:11px;border-radius:3px;padding:1px 6px;background:var(--rp-surface-2)}} .rp-logs .badge.error{{background:var(--rp-error-tint);color:var(--rp-error)}} .rp-logs .badge.warning{{background:var(--rp-warning-tint);color:var(--rp-warning)}}
.rp-logs form.filters{{display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin:0 0 12px}}
@media(max-width:782px){{.rp-logs{{grid-template-columns:1fr}}}}
</style>
<div class="wrap"><h1 class="wp-heading-inline">Logs</h1>{ask_all} <a class="button" href="{download}">Download {day}</a><hr class="wp-header-end">
<p class="description">Errors and notable events, one file per day in <code>rp-content/logs/</code> (never served on the web; secrets are masked). Kept for 30 days.</p>
<div class="rp-logs"><ul class="days">{day_list}</ul><div>
<form class="filters" method="get" action="{action}"><input type="hidden" name="day" value="{day_attr}">
<select name="level" aria-label="Level">{l1}{l2}{l3}{l4}</select>
<select name="source" aria-label="Source"><option value="">All sources</option>{source_opts}</select>
<input type="search" name="s" value="{search_attr}" placeholder="Search messages" aria-label="Search">
<button class="button">Filter</button></form>
<p>{total} entr{plural} on {day}.</p>{msg}
<table><thead><tr><th>Time (UTC)</th><th>Level</th><th>Source</th><th>Message</th><th></th></tr></thead><tbody>{rows}</tbody></table>{pager}
<details style="margin-top:24px"><summary>Manage logs</summary>
<form method="post" style="margin:12px 0">{nonce}<input type="hidden" name="do" value="browser"><label><input type="checkbox" name="on" value="1"{browser_on}> Collect JavaScript errors from visitors' and admins' browsers (only from this site's own pages, rate-limited)</label> <button class="button">Save</button></form>
<form method="post" style="margin:12px 0">{nonce}<input type="hidden" name="do" value="delete_day"><input type="hidden" name="day" value="{day_attr}"><button class="button">Delete the log of {day}</button></form>
<form method="post" style="margin:12px 0">{nonce}<input type="hidden" name="do" value="delete_all"><label><input type="checkbox" name="confirm" value="1"> I want to delete every log</label> <button class="button button-link-delete">Delete all logs</button></form>
<p class="description">Deleting is recorded in the log. Logs older than 30 days are removed by the daily cleanup.</p></details>
</div></div></div>"#,
        download = esc_attr(&format!("{}&download=1", url(&day, "all", "", "", 1))),
        day_list = if day_list.is_empty() { "<li>No logs yet.</li>".into() } else { day_list },
        action = esc_attr(&s.url("logs.php")),
        day_attr = esc_attr(&day),
        l1 = level_opt("problems", "Errors and warnings"),
        l2 = level_opt("error", "Errors"),
        l3 = level_opt("warning", "Warnings"),
        l4 = level_opt("all", "Everything"),
        search_attr = esc_attr(&search),
        plural = if total == 1 { "y" } else { "ies" },
        nonce = s.nonce_field("rp-logs"),
        browser_on = if app.opt_json("rp_browser_logs").as_bool().unwrap_or(true) { " checked" } else { "" },
        rows = if rows.is_empty() { "<tr><td colspan=\"5\">Nothing to show.</td></tr>".into() } else { rows },
    );
    page(s, "Logs", "logs.php", &body)
}
