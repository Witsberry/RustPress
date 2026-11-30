//! Settings › SEO: how the site appears in search results, link previews and AI assistants
//! (descriptions, the organization or person behind the site, robots.txt, llms.txt).

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};
use serde_json::{json, Value};

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("manage_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("rp-seo") {
            return expired(app);
        }
        let p = &s.req.post;
        let line = |k: &str, n: usize| -> String { crate::util::strip_tags(&p.str(k)).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(n).collect() };
        let same_as: Vec<Value> = p.str("same_as").lines().map(|l| crate::util::esc_url_raw(l.trim())).filter(|u| u.starts_with("https://") || u.starts_with("http://")).take(20).map(Value::from).collect();
        let og_image = p.i64("og_image").max(0);
        let types: Vec<Value> = p.all("llms_types").into_iter().filter(|t| app.registry.read().post_type(t).is_some_and(|x| x.public)).map(Value::from).collect();
        let v = json!({
            "enabled": !p.has("disabled"),
            "description": line("description", 300),
            "og_image": if og_image > 0 && app.get_post(og_image).is_some_and(|x| x.post_type == "attachment" && x.mime_type.starts_with("image/")) { og_image } else { 0 },
            "twitter": line("twitter", 30).trim_start_matches('@'),
            "entity": {
                "type": match p.str("entity_type").as_str() { "Person" => "Person", "LocalBusiness" => "LocalBusiness", _ => "Organization" },
                "name": line("entity_name", 120),
                "same_as": same_as,
                "email": Some(line("entity_email", 120)).filter(|e| e.is_empty() || crate::util::is_email(e)).unwrap_or_default(),
                "phone": line("entity_phone", 40),
                "address": {"street": line("addr_street", 120), "city": line("addr_city", 80), "region": line("addr_region", 80), "postal": line("addr_postal", 20), "country": line("addr_country", 60)},
            },
            "noindex_search": p.has("noindex_search"),
            "ai_crawlers": match p.str("ai_crawlers").as_str() { "block_training" => "block_training", "block_all" => "block_all", _ => "allow" },
            "robots_extra": p.str("robots_extra").lines().map(|l| l.chars().filter(|c| !c.is_control()).collect::<String>()).take(200).collect::<Vec<_>>().join("\n"),
            "llms": {"enabled": p.has("llms_enabled"), "full": p.has("llms_full"), "summary": line("llms_summary", 500), "details": crate::util::strip_tags(&p.str("llms_details")).chars().take(4000).collect::<String>(), "types": types},
        });
        app.update_option_json(crate::seo::OPTION, &v);
        crate::pagecache::content_changed_by("SEO settings saved");
        msg = notice("success", "Settings saved.");
    }
    let st = crate::seo::settings(app);
    let sv = |v: &Value| esc_attr(v.as_str().unwrap_or(""));
    let e = &st["entity"];
    let sel = |cur: &Value, v: &str| if cur.as_str() == Some(v) { " selected" } else { "" };
    let chk = |b: bool| if b { " checked" } else { "" };
    let og = st["og_image"].as_i64().unwrap_or(0);
    let og_url = if og > 0 && app.get_post(og).is_some() { crate::media::size_url(app, og, "thumbnail") } else { String::new() };
    let public_types: Vec<(String, String)> = app.registry.read().post_types.iter().filter(|t| t.public && t.name != "attachment").map(|t| (t.name.clone(), t.label.clone())).collect();
    let chosen: Vec<String> = st["llms"]["types"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
    let private = app.opt("blog_public") == "0";
    let links = ["/robots.txt", "/llms.txt", "/llms-full.txt", "/sitemap.xml"].iter().map(|u| format!("<a href=\"{0}\" target=\"_blank\" rel=\"noopener\"><code>{1}</code></a>", esc_attr(&app.home_url(u)), u)).collect::<Vec<_>>().join(" · ");
    let body = format!(
        r#"<div class="wrap"><h1>SEO</h1><hr class="wp-header-end">{msg}{private_note}
<p style="max-width:760px">Every page gets a description, search-engine rules, link previews (Open Graph, X/Twitter cards) and structured data (JSON-LD) from your content. Each page's editor has a <b>Search &amp; sharing</b> box to change its title or description or hide it from search engines. Check: {links}</p>
<form method="post">{nonce}
<h2 class="title">Search results and link previews</h2>
<table class="form-table">
<tr><th><label for="description">Home page description</label></th><td><textarea name="description" id="description" rows="2" class="large-text" maxlength="300" placeholder="{tagline}">{description}</textarea><p class="description">Shown under your site's name in search results. Empty: the tagline. Other pages use their excerpt.</p></td></tr>
<tr><th>Default share image</th><td><div class="image-picker" x-data="imagePicker({og}, {og_url}, {media_nonce})"><input type="hidden" name="og_image" :value="id"><img class="ip-preview wide" x-show="url" :src="url" alt=""><div class="ip-row"><label class="button">Upload<input type="file" accept="image/png,image/jpeg,image/webp" hidden @change="upload($event)"></label><button type="button" class="button" @click="open()" :aria-expanded="lib">Choose from library</button><button type="button" class="button-link-delete" x-show="id" @click="clear()">Remove</button><span x-show="busy">Uploading…</span></div><div class="ip-lib" x-show="lib" x-cloak><template x-for="m in items" :key="m.id"><button type="button" @click="pick(m)" :title="m.title"><img :src="m.thumb" :alt="m.title"></button></template></div><p class="ajax-error" x-show="error" x-text="error" x-cloak></p></div><p class="description">For link previews of pages without a featured image (1200 × 630 px works everywhere). Empty: the site logo.</p></td></tr>
<tr><th><label for="twitter">X (Twitter) account</label></th><td><input name="twitter" id="twitter" type="text" class="regular-text" value="{twitter}" placeholder="@yoursite"></td></tr>
<tr><th>Search results pages</th><td><label><input type="checkbox" name="noindex_search" value="1"{noindex_search}> Keep this site's search results out of search engines (recommended)</label></td></tr>
</table>
<h2 class="title">Who is behind the site</h2>
<p class="description" style="max-width:760px">Search engines show this in knowledge panels and use it to connect your profiles. The logo is Settings › General › Site Logo.</p>
<table class="form-table" x-data="{{ t: '{etype}' }}">
<tr><th><label for="entity_type">This site represents</label></th><td><select name="entity_type" id="entity_type" x-model="t"><option value="Organization"{s_org}>An organization or company</option><option value="LocalBusiness"{s_local}>A local business (shop, restaurant, office)</option><option value="Person"{s_person}>A person</option></select></td></tr>
<tr><th><label for="entity_name">Name</label></th><td><input name="entity_name" id="entity_name" type="text" class="regular-text" value="{ename}" placeholder="{site}"></td></tr>
<tr><th><label for="same_as">Profiles elsewhere</label></th><td><textarea name="same_as" id="same_as" rows="4" class="large-text code" placeholder="https://www.linkedin.com/company/…&#10;https://github.com/…">{same_as}</textarea><p class="description">One address per line: social profiles, Wikipedia, app stores.</p></td></tr>
<tr x-show="t !== 'Person'"><th><label for="entity_email">Contact email</label></th><td><input name="entity_email" id="entity_email" type="email" class="regular-text" value="{email}"></td></tr>
<tr x-show="t !== 'Person'"><th><label for="entity_phone">Phone</label></th><td><input name="entity_phone" id="entity_phone" type="text" class="regular-text" value="{phone}"></td></tr>
<tr x-show="t === 'LocalBusiness'"><th>Address</th><td><input name="addr_street" type="text" class="regular-text" value="{street}" placeholder="Street" aria-label="Street"><br><input name="addr_city" type="text" value="{city}" placeholder="City" aria-label="City"> <input name="addr_region" type="text" value="{region}" placeholder="Region" aria-label="Region"> <input name="addr_postal" type="text" value="{postal}" placeholder="Postal code" aria-label="Postal code" class="small-text" style="width:110px"> <input name="addr_country" type="text" value="{country}" placeholder="Country (e.g. LK)" aria-label="Country"></td></tr>
</table>
<h2 class="title">AI assistants and crawlers</h2>
<table class="form-table">
<tr><th>llms.txt</th><td><label><input type="checkbox" name="llms_enabled" value="1"{llms_enabled}> Publish <code>/llms.txt</code> and a Markdown version of every page (<code>/about.md</code>) so AI assistants can read the site accurately</label><br><label><input type="checkbox" name="llms_full" value="1"{llms_full}> Also publish <code>/llms-full.txt</code> (all of it in one file)</label></td></tr>
<tr><th><label for="llms_summary">Summary for AI</label></th><td><textarea name="llms_summary" id="llms_summary" rows="2" class="large-text" maxlength="500" placeholder="{tagline}">{llms_summary}</textarea><p class="description">One or two sentences: what this site is and who it is for.</p></td></tr>
<tr><th><label for="llms_details">More context</label></th><td><textarea name="llms_details" id="llms_details" rows="4" class="large-text" maxlength="4000">{llms_details}</textarea><p class="description">Optional: what you offer, where, prices or policies an assistant should get right.</p></td></tr>
<tr><th>Content to list</th><td>{types}</td></tr>
<tr><th><label for="ai_crawlers">AI crawlers</label></th><td><select name="ai_crawlers" id="ai_crawlers"><option value="allow"{a_allow}>Allow all</option><option value="block_training"{a_training}>Block AI training crawlers (GPTBot, ClaudeBot, Google-Extended, CCBot…), allow AI search and assistants</option><option value="block_all"{a_all}>Block all AI crawlers and assistants</option></select><p class="description">Search engines are not affected. Assistants can only cite and link to pages they may read.</p></td></tr>
<tr><th><label for="robots_extra">Extra robots.txt rules</label></th><td><textarea name="robots_extra" id="robots_extra" rows="4" class="large-text code" placeholder="User-agent: SomeBot&#10;Disallow: /private/">{robots_extra}</textarea></td></tr>
</table>
<h2 class="title">Another plugin</h2>
<table class="form-table"><tr><th>Built-in SEO</th><td><label><input type="checkbox" name="disabled" value="1"{disabled}> Another plugin handles SEO: don't print descriptions, link previews or structured data</label></td></tr></table>
<p class="submit"><button type="submit" class="button button-primary">Save Changes</button></p></form></div>"#,
        private_note = if private { notice("warning", "Settings › Reading asks search engines not to index this site, so pages say noindex, robots.txt blocks everything and llms.txt is off.") } else { String::new() },
        nonce = s.nonce_field("rp-seo"),
        tagline = esc_attr(&app.opt("blogdescription")),
        description = esc_html(st["description"].as_str().unwrap_or("")),
        og = og,
        og_url = esc_attr(&serde_json::to_string(&og_url).unwrap_or_default()),
        media_nonce = esc_attr(&serde_json::to_string(&s.nonce("media-form")).unwrap_or_default()),
        twitter = sv(&st["twitter"]),
        noindex_search = chk(st["noindex_search"] != false),
        etype = esc_attr(e["type"].as_str().unwrap_or("Organization")),
        s_org = sel(&e["type"], "Organization"),
        s_local = sel(&e["type"], "LocalBusiness"),
        s_person = sel(&e["type"], "Person"),
        ename = sv(&e["name"]),
        site = esc_attr(&app.blogname()),
        same_as = esc_html(&e["same_as"].as_array().into_iter().flatten().filter_map(|u| u.as_str()).collect::<Vec<_>>().join("\n")),
        email = sv(&e["email"]),
        phone = sv(&e["phone"]),
        street = sv(&e["address"]["street"]),
        city = sv(&e["address"]["city"]),
        region = sv(&e["address"]["region"]),
        postal = sv(&e["address"]["postal"]),
        country = sv(&e["address"]["country"]),
        llms_enabled = chk(st["llms"]["enabled"] != false),
        llms_full = chk(st["llms"]["full"] != false),
        llms_summary = esc_html(st["llms"]["summary"].as_str().unwrap_or("")),
        llms_details = esc_html(st["llms"]["details"].as_str().unwrap_or("")),
        types = public_types.iter().map(|(n, l)| format!("<label style=\"margin-right:14px\"><input type=\"checkbox\" name=\"llms_types[]\" value=\"{}\"{}> {}</label>", esc_attr(n), chk(chosen.contains(n)), esc_html(l))).collect::<String>(),
        a_allow = sel(&st["ai_crawlers"], "allow"),
        a_training = sel(&st["ai_crawlers"], "block_training"),
        a_all = sel(&st["ai_crawlers"], "block_all"),
        robots_extra = esc_html(st["robots_extra"].as_str().unwrap_or("")),
        disabled = chk(st["enabled"] == false),
    );
    page(s, "SEO", "options-seo.php", &body)
}
