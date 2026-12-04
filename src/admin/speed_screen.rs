//! Settings › Speed: the page cache, minifying, and a CDN (Cloudflare) in front of the site.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-speed") {
            return expired(app);
        }
        let p = &s.req.post;
        match p.str("do").as_str() {
            "save" => {
                app.update_option("rp_page_cache", if p.has("page_cache") { "1" } else { "0" });
                app.update_option("rp_page_cache_ttl", &p.str("ttl").parse::<i64>().unwrap_or(600).clamp(10, 86_400).to_string());
                app.update_option("rp_minify", if p.has("minify") { "1" } else { "0" });
                app.update_option("rp_cdn_max_age", &p.str("cdn_max_age").parse::<i64>().unwrap_or(0).clamp(0, 30 * 86_400).to_string());
                let zone = p.str("cf_zone");
                if !zone.trim().is_empty() {
                    crate::cdn::save_cloudflare(app, &zone, Some(&p.str("cf_token")));
                }
                crate::pagecache::content_changed_by("Speed settings saved");
                msg = notice("success", "Settings saved.");
            }
            "purge" => {
                msg = match crate::cdn::purge_now(app) {
                    Ok(()) => notice("success", "Cloudflare accepted the token and emptied its cache for this zone."),
                    Err(e) => notice("error", &esc_html(&e)),
                };
            }
            "cache_test" | "cache_save" => {
                let mut url = p.str("cache_url").trim().to_string();
                // A password left out means "keep the saved one".
                if url.contains(":••••@") {
                    if let Some(pw) = app.cfg.cache_url.split_once("://").and_then(|(_, r)| r.rsplit_once('@')).and_then(|(a, _)| a.split_once(':')).map(|(_, p)| p.to_string()) {
                        url = url.replace(":••••@", &format!(":{pw}@"));
                    }
                }
                match crate::cache::test_url(&url) {
                    Err(e) => msg = notice("error", &format!("Couldn't use that cache server: {}", esc_html(&e))),
                    Ok(how) if p.str("do") == "cache_test" => msg = notice("success", &format!("Connected: {}. Press Save to use it.", esc_html(&how))),
                    Ok(_) if std::env::var_os("RP_CACHE_URL").is_some() => {
                        msg = notice("error", "The cache is set by the RP_CACHE_URL environment variable on this server, which wins over the setting here; change it there.")
                    }
                    Ok(_) => match app.cfg.set_values(&[("cache_url", &url)]) {
                        Ok(()) => {
                            app.log(&format!("Cache server set to {}", crate::cache::safe_url(&url)));
                            crate::server::restart_soon();
                            msg = notice("success", "Saved. RustPress is restarting to use it (visitors keep being served); reload this page in a few seconds.");
                        }
                        Err(e) => msg = notice("error", &esc_html(&e)),
                    },
                }
            }
            "forget" => {
                crate::cdn::forget(app);
                msg = notice("success", "Cloudflare settings removed.");
            }
            _ => {}
        }
    }
    let on = app.opt("rp_page_cache") != "0";
    let ttl = app.opt_i64("rp_page_cache_ttl", 600);
    let minify = app.opt("rp_minify") != "0";
    let cdn = crate::cdn::max_age(app);
    let cf = app.opt_json(crate::cdn::OPTION);
    let cf_set = crate::cdn::cloudflare(app).is_some();
    let last = app.opt_json("rp_cdn_last");
    let last_line = match last["at"].as_i64().and_then(|t| chrono::DateTime::from_timestamp(t, 0)) {
        Some(at) => match last["error"].as_str() {
            Some(e) => format!("<p class=\"description\" style=\"color:var(--rp-error)\">Last purge, {} UTC: failed: {}</p>", at.format("%Y-%m-%d %H:%M"), esc_html(e)),
            None => format!("<p class=\"description\">Last purge: {} UTC, done.</p>", at.format("%Y-%m-%d %H:%M")),
        },
        None => String::new(),
    };
    let (hits, misses) = (crate::pagecache::HITS.load(std::sync::atomic::Ordering::Relaxed), crate::pagecache::MISSES.load(std::sync::atomic::Ordering::Relaxed));
    let reasons = crate::pagecache::recent_reasons();
    let now = chrono::Utc::now().timestamp();
    let ago = |t: i64| {
        let d = (now - t).max(0);
        if d < 60 {
            format!("{d} s ago")
        } else if d < 3600 {
            format!("{} min ago", d / 60)
        } else {
            format!("{} h ago", d / 3600)
        }
    };
    let recent_n = reasons.iter().filter(|(t, _)| now - t < 600).count();
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (_, why) in &reasons {
        match counts.iter_mut().find(|(w, _)| w == why) {
            Some(c) => c.1 += 1,
            None => counts.push((why.clone(), 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    let warn = if recent_n >= 5 {
        format!("<div class=\"notice notice-warning inline\"><p><b>The page cache was emptied {recent_n} times in the last 10 minutes</b>, so most visits are rendered from scratch (and a CDN isn't allowed to keep them). Most often: <code>{}</code>. If that isn't a real change, it's usually a plugin or theme saving something on every visit: deactivate it to check, or ask an agent to look.</p></div>", esc_html(&counts.first().map(|c| c.0.clone()).unwrap_or_default()))
    } else {
        String::new()
    };
    let rows: String =
        reasons.iter().rev().take(15).map(|(t, why)| format!("<tr><td style=\"white-space:nowrap;color:var(--rp-text-muted)\">{}</td><td><code>{}</code></td></tr>", ago(*t), esc_html(why))).collect();
    let health = format!(
        "<h2>How well it's working</h2><p>Since the server started: <b>{hits}</b> pages from the cache, <b>{misses}</b> rendered{}.</p>{warn}<details{}><summary>Why pages were re-rendered (latest {})</summary><table class=\"widefat striped\" style=\"max-width:760px;margin-top:8px\"><tbody>{}</tbody></table></details>",
        if hits + misses > 0 { format!(" ({}% from the cache)", hits * 100 / (hits + misses)) } else { String::new() },
        if recent_n >= 5 { " open" } else { "" },
        reasons.len().min(15),
        if rows.is_empty() { "<tr><td>Nothing has emptied the cache since the server started.</td></tr>".to_string() } else { rows }
    );
    let nonce = s.nonce_field("rp-speed");
    let cache_env = std::env::var_os("RP_CACHE_URL").is_some();
    let cache_now = crate::cache::get();
    let cache_status = match cache_now.ping() {
        Ok(s) => format!("<span style=\"color:var(--rp-success)\">● {} ({})</span>", esc_html(&cache_now.describe()), esc_html(&s)),
        Err(e) => format!("<span style=\"color:var(--rp-error)\">● {}: can't reach it ({})</span>", esc_html(&cache_now.describe()), esc_html(&e)),
    };
    // What this machine has: a click puts the address in the field (saving tests it first).
    let found = crate::cache::detect();
    let found_html = if found.is_empty() {
        "<p class=\"description\">Found on this server: no Redis, Valkey or Memcached (looked for their usual sockets, the local ports 6379 and 11211, and their programs). Your host may offer one in its panel; paste its address below.</p>".to_string()
    } else {
        let rows: String = found
            .iter()
            .map(|f| {
                let use_btn = match (&f.url, cache_env) {
                    (Some(u), false) => format!("<button type=\"button\" class=\"button button-small\" onclick=\"var i=document.getElementById('cache_url');i.value=this.dataset.url;i.focus();\" data-url=\"{}\">Use this</button>", esc_attr(u)),
                    _ => String::new(),
                };
                format!("<tr><td><b>{}</b></td><td>{}{}</td><td>{}</td></tr>", esc_html(f.name), esc_html(&f.status), f.url.as_ref().map(|u| format!("<br><code>{}</code>", esc_html(u))).unwrap_or_default(), use_btn)
            })
            .collect();
        format!("<p><b>Found on this server</b></p><table class=\"widefat striped\" style=\"max-width:760px\"><tbody>{rows}</tbody></table>")
    };
    let cache_section = format!(
        r#"<h2>Cache server (Redis, Valkey, Memcached)</h2>
<p>Optional. One server needs none: pages are kept in memory. A cache server lets several RustPress servers share cached pages, keeps the cache across restarts, and gives plugins a shared object cache. Now: {cache_status}</p>
{found_html}
<form method="post">{nonce}<table class="form-table"><tr><th><label for="cache_url">Address</label></th><td><input name="cache_url" id="cache_url" class="large-text code" value="{cache_url}" placeholder="redis://:password@127.0.0.1:6379/0" autocomplete="off"{ro}>
<p class="description">Examples: <code>redis://127.0.0.1:6379</code> · <code>redis://:password@10.0.0.5:6379/1</code> · <code>rediss://user:password@host:6380</code> (TLS) · <code>valkey://127.0.0.1:6379</code> · <code>memcached://127.0.0.1:11211</code> · <code>redis+unix:///var/run/redis/redis.sock</code> · <code>memcached+unix:///home/you/memcached.sock</code> (a Unix socket: faster, and works where local TCP is refused). Leave empty for memory. Saved in <code>rp-config.toml</code>, not in the database; the password is never shown again.{env_note}</p></td></tr></table>
<p><button class="button" name="do" value="cache_test"{dis}>Test connection</button> <button class="button button-primary" name="do" value="cache_save"{dis}>Save and restart</button></p></form>"#,
        cache_url = esc_attr(&crate::cache::safe_url(&app.cfg.cache_url)),
        ro = if cache_env { " readonly" } else { "" },
        dis = if cache_env { " disabled" } else { "" },
        env_note = if cache_env { " <b>Set by RP_CACHE_URL on this server: change it there.</b>" } else { "" },
    );
    let opt = |v: i64, label: &str| format!("<option value=\"{v}\"{}>{label}</option>", if cdn == v { " selected" } else { "" });
    let body = format!(
        r#"<div class="wrap"><h1>Speed</h1><hr class="wp-header-end">{msg}
<div class="postbox" style="max-width:760px"><div class="inside" style="display:flex;gap:12px;align-items:center;flex-wrap:wrap"><div style="flex:1;min-width:240px"><b>Clear cache</b><br><span class="description">Empties cached pages on every server, plugins' cached data and compiled templates{clear_cdn}. Changes you make clear what they affect by themselves; use this after editing files directly.</span></div>{clear_form}</div></div>
<form method="post">{nonce}<input type="hidden" name="do" value="save">
<h2>On this server</h2>
<table class="form-table"><tr><th>Page cache</th><td><label><input type="checkbox" name="page_cache" value="1"{on}> Keep finished pages in memory for visitors who aren't logged in</label>
<p class="description">Emptied the moment content, comments, menus or settings change. Cache: {backend}.</p>
<p><label>Keep pages for at most <input type="number" name="ttl" value="{ttl}" min="10" max="86400" class="small-text"> seconds</label></p></td></tr>
<tr><th>Minify</th><td><label><input type="checkbox" name="minify" value="1"{minify}> Remove comments and extra spaces from HTML and theme CSS</label></td></tr></table>
<h2>In front of the site (CDN)</h2>
<p>A CDN such as Cloudflare can keep your public pages at its servers near each visitor, so pages load in a few milliseconds anywhere instead of travelling to this server every time. Pages for logged-in people and commenters are never kept.</p>
<table class="form-table"><tr><th><label for="cdn_max_age">Let the CDN keep pages for</label></th><td><select name="cdn_max_age" id="cdn_max_age">{o0}{o1}{o2}{o3}{o4}</select>
<p class="description">With Cloudflare purging set up below, choose a long time: pages are purged there whenever something changes. Without it, a short time (changes show up after it).</p></td></tr>
<tr><th><label for="cf_zone">Cloudflare zone ID</label></th><td><input name="cf_zone" id="cf_zone" class="regular-text" value="{zone}" autocomplete="off" placeholder="32 letters and digits">
<p class="description">Cloudflare dashboard › your domain › Overview › API › Zone ID.</p></td></tr>
<tr><th><label for="cf_token">Cloudflare API token</label></th><td><input name="cf_token" id="cf_token" type="password" class="regular-text" autocomplete="off" placeholder="{token_ph}">
<p class="description">My Profile › API Tokens › Create Token › Custom token, with the permission <b>Zone › Cache Purge › Purge</b> for this zone only. Stored encrypted; plugins can't read it.</p></td></tr></table>
<p class="submit"><button class="button button-primary">Save Changes</button></p></form>
{health}
{cache_section}
{cf_actions}
<h2>The Cloudflare cache rule</h2>
<p>Cloudflare doesn't keep web pages unless a rule says so. In Cloudflare: <b>Caching › Cache Rules › Create rule</b>, name it “RustPress pages”, choose <b>Custom filter expression › Edit expression</b> and paste:</p>
<pre class="rp-code" style="white-space:pre-wrap;background:var(--rp-surface-2);padding:12px;border-radius:6px;border:1px solid var(--rp-border)">{rule}</pre>
<p><button type="button" class="button" onclick="navigator.clipboard.writeText(this.parentNode.previousElementSibling.textContent).then(()=>{{this.textContent='Copied'}})">Copy the expression</button></p>
<p>Then set <b>Cache eligibility: Eligible for cache</b>, <b>Edge TTL: Use cache-control header if present</b>, <b>Browser TTL: Respect origin</b>, and deploy. Check it works: a page's response headers show <code>cf-cache-status: HIT</code> on the second visit.</p>
<p class="description">Behind Cloudflare, also set <code>trusted_proxies</code> to Cloudflare's addresses (or use Cloudflare Tunnel with <code>private</code>) so visitors' real addresses reach the logs and the login limits.</p></div>"#,
        on = if on { " checked" } else { "" },
        minify = if minify { " checked" } else { "" },
        backend = esc_html(&crate::cache::get().describe()),
        o0 = opt(0, "Don't let CDNs keep pages"),
        o1 = opt(60, "1 minute"),
        o2 = opt(300, "5 minutes"),
        o3 = opt(3600, "1 hour"),
        o4 = opt(86_400, "1 day (with purging)"),
        zone = esc_attr(cf["zone"].as_str().unwrap_or("")),
        token_ph = if cf_set { "saved; leave empty to keep it" } else { "paste the token" },
        cf_actions = if cf_set {
            format!(
                r#"<div class="postbox" style="max-width:760px"><div class="inside"><p><b>Cloudflare purging is on.</b> Any change empties Cloudflare's cache for this zone (a burst of changes is purged once).</p>{last_line}<form method="post" style="display:inline">{nonce}<input type="hidden" name="do" value="purge"><button class="button">Test and purge now</button></form> <form method="post" style="display:inline" onsubmit="return confirm('Remove the Cloudflare settings?')">{nonce}<input type="hidden" name="do" value="forget"><button class="button-link button-link-delete">Remove</button></form></div></div>"#
            )
        } else {
            String::new()
        },
        rule = esc_html(&crate::cdn::cloudflare_rule()),
        clear_form = super::clear_cache_form(s, "", "button button-primary"),
        clear_cdn = if crate::cdn::configured(app) { ", and purges Cloudflare" } else { "" },
    );
    page(s, "Speed", "options-speed.php", &body)
}
