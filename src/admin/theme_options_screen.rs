//! Appearance › Theme Options: the form a theme describes in theme-options.json.

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::util::{esc_attr, esc_html};
use serde_json::Value;

fn image_preview(app: &crate::app::App, id: i64) -> String {
    if id <= 0 {
        return String::new();
    }
    format!("<img src=\"{}\" alt=\"\">", esc_attr(&crate::media::size_url(app, id, "thumbnail")))
}

/// Choices for what a link points at: the home page, pages, recent posts and other content,
/// categories and tags, media, or a custom address.
fn link_targets(app: &crate::app::App, selected: &str) -> String {
    let opt = |v: String, label: &str| format!("<option value=\"{}\"{}>{}</option>", esc_attr(&v), if v == selected { " selected" } else { "" }, esc_html(label));
    let mut out = String::new();
    out.push_str(&format!("<option value=\"post:0\"{}>— Choose —</option>", if selected == "post:0" { " selected" } else { "" }));
    out.push_str(&opt("home".into(), "Home page"));
    let types: Vec<(String, String)> = app.registry.read().post_types.iter().filter(|t| t.public && t.name != "attachment").map(|t| (t.name.clone(), t.label.clone())).collect();
    for (name, label) in types {
        let (items, _) = app.query_posts(&crate::posts::PostQuery { post_type: vec![name.clone()], per_page: if name == "page" { 500 } else { 100 }, orderby: if name == "page" { "title".into() } else { "date".into() }, order: if name == "page" { "ASC".into() } else { "DESC".into() }, ..Default::default() });
        if items.is_empty() {
            continue;
        }
        out.push_str(&format!("<optgroup label=\"{}\">", esc_attr(&label)));
        for p in items {
            out.push_str(&opt(format!("post:{}", p.id), &crate::util::strip_tags(&p.title)));
        }
        out.push_str("</optgroup>");
    }
    let taxes: Vec<(String, String)> = app.registry.read().taxonomies.iter().filter(|t| t.public).map(|t| (t.name.clone(), t.label.clone())).collect();
    for (name, label) in taxes {
        let (terms, _) = app.get_terms(&name, &crate::terms::TermQuery { hide_empty: false, limit: 200, ..Default::default() });
        if terms.is_empty() {
            continue;
        }
        out.push_str(&format!("<optgroup label=\"{}\">", esc_attr(&label)));
        for t in terms {
            out.push_str(&opt(format!("term:{}", t.term_id), &t.name));
        }
        out.push_str("</optgroup>");
    }
    let (files, _) = app.query_posts(&crate::posts::PostQuery { post_type: vec!["attachment".into()], status: vec!["inherit".into()], per_page: 100, ..Default::default() });
    if !files.is_empty() {
        out.push_str("<optgroup label=\"Media\">");
        for p in files {
            out.push_str(&opt(format!("media:{}", p.id), &crate::util::strip_tags(&p.title)));
        }
        out.push_str("</optgroup>");
    }
    // A target that isn't in the lists (an older post, something deleted) stays selectable.
    if !out.contains(&format!("value=\"{}\"", esc_attr(selected))) && selected != "custom" {
        out.push_str(&opt(selected.to_string(), &format!("{selected} (not found)")));
    }
    out.push_str(&opt("custom".into(), "Custom address…"));
    out
}

fn field(app: &crate::app::App, f: &Value, name: &str, value: &Value) -> String {
    let label = esc_html(f["label"].as_str().unwrap_or(f["id"].as_str().unwrap_or("")));
    let help = f["help"].as_str().map(|h| format!("<p class=\"description\">{}</p>", esc_html(h))).unwrap_or_default();
    let val = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let cur = if value.is_null() { f["default"].clone() } else { value.clone() };
    let n = esc_attr(name);
    let input = match f["type"].as_str().unwrap_or("text") {
        "textarea" | "richtext" => format!("<textarea name=\"{n}\" rows=\"4\" class=\"large-text\">{}</textarea>", esc_html(&val(&cur))),
        "number" => format!("<input type=\"number\" step=\"any\" name=\"{n}\" value=\"{}\" class=\"small-text\">", esc_attr(&val(&cur))),
        "url" => format!("<input type=\"url\" name=\"{n}\" value=\"{}\" class=\"regular-text\">", esc_attr(&val(&cur))),
        "color" => format!("<input type=\"color\" name=\"{n}\" value=\"{}\"> <code>{}</code>", esc_attr(&val(&cur)), esc_html(&val(&cur))),
        "toggle" => format!("<label><input type=\"checkbox\" name=\"{n}\" value=\"1\"{}> {}</label>", if crate::util::truthy(&cur) { " checked" } else { "" }, esc_html(f["text"].as_str().unwrap_or("On"))),
        "select" => format!(
            "<select name=\"{n}\">{}</select>",
            f["options"].as_object().map(|o| o.iter().map(|(k, l)| format!("<option value=\"{}\"{}>{}</option>", esc_attr(k), if val(&cur) == *k { " selected" } else { "" }, esc_html(l.as_str().unwrap_or(k)))).collect::<String>()).unwrap_or_default()
        ),
        "image" => {
            let id = cur.as_i64().or_else(|| cur.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
            format!(
                "<div class=\"rp-img\" data-img><input type=\"hidden\" name=\"{n}\" value=\"{}\"><div class=\"rp-img-prev\">{}</div><button type=\"button\" class=\"button\" data-pick>Choose image</button> <button type=\"button\" class=\"button-link-delete\" data-clear{}>Remove</button></div>",
                if id > 0 { id.to_string() } else { String::new() },
                image_preview(app, id),
                if id > 0 { "" } else { " hidden" }
            )
        }
        "link" => {
            let o = cur.as_object().cloned().unwrap_or_default();
            let url = val(o.get("url").unwrap_or(&Value::Null));
            // Old values (address only) are custom links; new ones name what they point at.
            let target = o.get("target").and_then(|t| t.as_str()).map(String::from).unwrap_or_else(|| if url.is_empty() { "post:0".into() } else { "custom".into() });
            let missing = target != "custom" && target != "post:0" && crate::theme_options::target_url(app, &target).is_none();
            format!(
                "<div class=\"rp-link\" x-data=\"{{ t: '{t}' }}\"><input type=\"text\" name=\"{n}[text]\" value=\"{}\" placeholder=\"Text (empty: the page's title)\" class=\"regular-text\" aria-label=\"{label}: text\"> <select name=\"{n}[target]\" x-model=\"t\" aria-label=\"{label}: links to\">{}</select> <input type=\"url\" name=\"{n}[url]\" value=\"{}\" placeholder=\"https://\" class=\"regular-text\" x-show=\"t === 'custom'\" aria-label=\"{label}: address\"> <label><input type=\"checkbox\" name=\"{n}[new_tab]\" value=\"1\"{}> new tab</label>{}</div>",
                esc_attr(&val(o.get("text").unwrap_or(&Value::Null))),
                link_targets(app, &target),
                esc_attr(&url),
                if o.get("new_tab").map(crate::util::truthy).unwrap_or(false) { " checked" } else { "" },
                if missing { format!("<p class=\"description\" style=\"color:#b32d2e\">What this linked to was deleted or unpublished; it links to its last address ({}). Choose another.</p>", esc_html(&url)) } else { String::new() },
                t = esc_attr(&target),
            )
        }
        "page" | "post" => {
            let pt = f["post_type"].as_str().unwrap_or(if f["type"] == "page" { "page" } else { "post" });
            let id = cur.as_i64().or_else(|| cur.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
            let (items, _) = app.query_posts(&crate::posts::PostQuery { post_type: vec![pt.to_string()], per_page: 500, orderby: "title".into(), order: "ASC".into(), ..Default::default() });
            format!(
                "<select name=\"{n}\" aria-label=\"{label}\"><option value=\"\">— None —</option>{}</select>",
                items.iter().map(|p| format!("<option value=\"{}\"{}>{}</option>", p.id, if p.id == id { " selected" } else { "" }, esc_html(&crate::util::strip_tags(&p.title)))).collect::<String>()
            )
        }
        "file" => {
            let id = cur.as_i64().or_else(|| cur.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
            let (items, _) = app.query_posts(&crate::posts::PostQuery { post_type: vec!["attachment".into()], status: vec!["inherit".into()], per_page: 300, ..Default::default() });
            format!(
                "<select name=\"{n}\" aria-label=\"{label}\"><option value=\"\">— None —</option>{}</select>",
                items.iter().map(|p| format!("<option value=\"{}\"{}>{} ({})</option>", p.id, if p.id == id { " selected" } else { "" }, esc_html(&crate::util::strip_tags(&p.title)), esc_html(&p.mime_type))).collect::<String>()
            )
        }
        "repeater" => {
            let subs = f["fields"].as_array().cloned().unwrap_or_default();
            let rows = cur.as_array().cloned().unwrap_or_default();
            let row_html = |i: &str, row: &Value| -> String {
                let inner: String = subs.iter().map(|sf| field(app, sf, &format!("{name}[{i}][{}]", sf["id"].as_str().unwrap_or("")), row.get(sf["id"].as_str().unwrap_or("")).unwrap_or(&Value::Null))).collect();
                format!("<div class=\"rp-row\"><input type=\"hidden\" name=\"{n}[{i}][_keep]\" value=\"1\"><div class=\"rp-row-tools\"><button type=\"button\" class=\"button\" data-up aria-label=\"Move up\">↑</button><button type=\"button\" class=\"button\" data-down aria-label=\"Move down\">↓</button><button type=\"button\" class=\"button-link-delete\" data-remove>Remove</button></div><table class=\"form-table\">{inner}</table></div>")
            };
            format!(
                "<div class=\"rp-rep\" data-rep=\"{n}\"><input type=\"hidden\" name=\"{n}[count]\" value=\"{}\" data-count>{}<template>{}</template><button type=\"button\" class=\"button\" data-add>Add {}</button></div>",
                rows.len(),
                rows.iter().enumerate().map(|(i, r)| row_html(&i.to_string(), r)).collect::<String>(),
                row_html("__i__", &Value::Null),
                esc_html(f["item"].as_str().unwrap_or("item"))
            )
        }
        _ => format!("<input type=\"text\" name=\"{n}\" value=\"{}\" class=\"regular-text\">", esc_attr(&val(&cur))),
    };
    format!("<tr><th scope=\"row\">{label}</th><td>{input}{help}</td></tr>")
}

pub fn screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("edit_theme_options") && !s.can("manage_options") {
        return die_forbidden(app);
    }
    let Some(theme) = crate::themes::active(app) else { return die_forbidden(app) };
    let schema = crate::theme_options::schema(&theme.dir).or_else(|| (!theme.template.is_empty()).then(|| crate::theme_options::schema(&app.cfg.themes_dir().join(&theme.template))).flatten());
    let Some(schema) = schema else {
        return page(s, "Theme Options", "theme-options.php", &format!("<div class=\"wrap\"><h1>Theme Options</h1><p>The active theme, <b>{}</b>, has no options. Themes list their options in <code>theme-options.json</code>; agents add it to every theme they build.</p></div>", esc_html(&theme.name)));
    };
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("theme-options") {
            return expired(app);
        }
        crate::theme_options::save(app, &theme.slug, crate::theme_options::from_form(app, &schema, &s.req.post));
        crate::ai::audit(app, serde_json::json!({"event": "theme_options_saved", "theme": theme.slug, "user": s.uid}));
        msg = notice("success", &format!("Saved. <a href=\"{}\" target=\"_blank\">View site</a>", esc_attr(&app.home_url("/"))));
    }
    let stored = crate::theme_options::stored(app, &theme.slug);
    let mut sections = String::new();
    for sec in schema["sections"].as_array().into_iter().flatten() {
        let rows: String = sec["fields"].as_array().into_iter().flatten().map(|f| {
            let id = f["id"].as_str().unwrap_or("");
            field(app, f, &format!("opt[{id}]"), stored.get(id).unwrap_or(&Value::Null))
        }).collect();
        sections.push_str(&format!(
            "<div class=\"postbox\"><h2 class=\"hndle\">{}</h2><div class=\"inside\">{}<table class=\"form-table\">{rows}</table></div></div>",
            esc_html(sec["title"].as_str().unwrap_or("")),
            sec["description"].as_str().map(|d| format!("<p class=\"description\">{}</p>", esc_html(d))).unwrap_or_default()
        ));
    }
    let body = format!(
        r#"<style>.rp-img-prev img{{width:120px;height:120px;object-fit:cover;border-radius:6px;border:1px solid #dcdcde;display:block;margin-bottom:6px}}.rp-row{{border:1px solid #dcdcde;border-radius:6px;padding:8px 12px;margin:0 0 10px;background:#fbfbfc}}.rp-row .form-table th{{width:140px}}.rp-row-tools{{display:flex;gap:6px;justify-content:flex-end}}
.rp-media{{position:fixed;inset:0;background:rgba(0,0,0,.5);z-index:100000;display:flex;align-items:center;justify-content:center;padding:16px}}.rp-media[hidden]{{display:none}}.rp-media>div{{background:#fff;border-radius:8px;width:min(920px,100%);max-height:88vh;display:flex;flex-direction:column}}
.rp-media header{{display:flex;justify-content:space-between;align-items:center;padding:12px 16px;border-bottom:1px solid #dcdcde;gap:8px}}.rp-media .grid{{display:grid;grid-template-columns:repeat(auto-fill,minmax(120px,1fr));gap:8px;padding:12px 16px;overflow:auto}}
.rp-media .grid button{{padding:0;border:2px solid transparent;border-radius:6px;background:none;cursor:pointer;aspect-ratio:1}}.rp-media .grid button:hover,.rp-media .grid button:focus{{border-color:#2271b1}}.rp-media .grid img{{width:100%;height:100%;object-fit:cover;border-radius:4px;display:block}}</style>
<style>.rp-cust{{display:grid;grid-template-columns:minmax(320px,400px) 1fr;gap:16px;align-items:start}}.rp-cust>form{{max-height:calc(100vh - 150px);overflow:auto;padding-right:6px}}
.rp-cust .form-table th{{width:auto;display:block;padding:10px 0 2px}}.rp-cust .form-table td{{display:block;padding:0 0 10px}}.rp-cust .regular-text,.rp-cust .large-text{{width:100%}}
.rp-prev{{position:sticky;top:46px;border:1px solid #c3c4c7;border-radius:8px;overflow:hidden;background:#fff;display:flex;flex-direction:column;height:calc(100vh - 150px)}}
.rp-prev header{{display:flex;gap:8px;align-items:center;justify-content:space-between;padding:8px 10px;border-bottom:1px solid #dcdcde;background:#f6f7f7;font-size:12px;color:#646970}}
.rp-prev iframe{{flex:1;width:100%;border:0;background:#fff}}.rp-prev .dev button{{border:1px solid #c3c4c7;background:#fff;border-radius:4px;padding:2px 8px;cursor:pointer}}.rp-prev .dev button[aria-pressed=true]{{background:#2271b1;color:#fff;border-color:#2271b1}}
.rp-savebar{{position:sticky;bottom:0;background:#f0f0f1;padding:10px 0;display:flex;gap:10px;align-items:center}}
@media(max-width:1100px){{.rp-cust{{grid-template-columns:1fr}}.rp-prev{{position:static;height:70vh}}}}</style>
<div class="wrap"><h1>Theme Options <span style="font-size:14px;color:#646970">· {theme}</span></h1><hr class="wp-header-end">{msg}
<div class="rp-cust"><form method="post" id="rp-opts">{nonce}{sections}<div class="rp-savebar"><button class="button button-primary">Save</button><span class="description" id="rp-dirty"></span></div></form>
<div class="rp-prev"><header><select id="rp-prev-url" aria-label="Preview page">{pages}</select><span id="rp-prev-state">Live preview · only you see unsaved changes</span><span class="dev"><button type="button" data-w="100%" aria-pressed="true">Desktop</button> <button type="button" data-w="820px" aria-pressed="false">Tablet</button> <button type="button" data-w="390px" aria-pressed="false">Phone</button></span></header><div style="flex:1;display:flex;justify-content:center;background:#e5e5e5"><iframe name="rp-preview" id="rp-preview" title="Live preview" src="{home}" style="max-width:100%"></iframe></div></div></div></div>
<div class="rp-media" id="rp-media" hidden><div role="dialog" aria-modal="true" aria-label="Choose an image"><header><b>Media Library</b><span><label class="button">Upload<input type="file" accept="image/*" id="rp-up" hidden></label> <button type="button" class="button" id="rp-mclose">Close</button></span></header><div class="grid" id="rp-mgrid"></div></div></div>
<script>(function(){{
const root=(window.rpAdmin&&rpAdmin.restRoot)||'/rp-json/',nonce=(window.rpAdmin&&rpAdmin.restNonce)||'';let target=null;
const media=document.getElementById('rp-media'),grid=document.getElementById('rp-mgrid');
async function loadMedia(){{grid.innerHTML='Loading…';const r=await fetch(root+'wp/v2/media?media_type=image&per_page=100',{{credentials:'same-origin',headers:{{'X-RP-Nonce':nonce}}}});const l=await r.json();
 grid.innerHTML=(Array.isArray(l)&&l.length)?l.map(m=>{{const t=(m.media_details&&m.media_details.sizes&&m.media_details.sizes.thumbnail&&m.media_details.sizes.thumbnail.source_url)||m.source_url;return '<button type="button" data-id="'+m.id+'" data-thumb="'+t+'" title="'+(m.title&&m.title.rendered||'').replace(/"/g,'&quot;')+'"><img src="'+t+'" alt="" loading="lazy"></button>';}}).join(''):'<p>No images yet. Upload one.</p>';}}
let pick=function(id,thumb){{if(!target)return;target.querySelector('input').value=id;target.querySelector('.rp-img-prev').innerHTML=id?'<img src="'+thumb+'" alt="">':'';target.querySelector('[data-clear]').hidden=!id;media.hidden=true;}};
document.getElementById('rp-opts').addEventListener('click',e=>{{const b=e.target.closest('[data-pick],[data-clear],[data-add],[data-remove],[data-up],[data-down]');if(!b)return;
 if(b.hasAttribute('data-pick')){{target=b.closest('[data-img]');media.hidden=false;loadMedia();}}
 else if(b.hasAttribute('data-clear')){{target=b.closest('[data-img]');pick('','');}}
 else if(b.hasAttribute('data-add')){{const rep=b.closest('[data-rep]');const cnt=rep.querySelector('[data-count]');const i=+cnt.value;cnt.value=i+1;b.insertAdjacentHTML('beforebegin',rep.querySelector('template').innerHTML.replace(/__i__/g,i));}}
 else if(b.hasAttribute('data-remove'))b.closest('.rp-row').remove();
 else if(b.hasAttribute('data-up')){{const r=b.closest('.rp-row');if(r.previousElementSibling&&r.previousElementSibling.classList.contains('rp-row'))r.parentNode.insertBefore(r,r.previousElementSibling);}}
 else if(b.hasAttribute('data-down')){{const r=b.closest('.rp-row');const n=r.nextElementSibling;if(n&&n.classList.contains('rp-row'))r.parentNode.insertBefore(n,r);}}}});
// Rows are renumbered in their on-screen order before saving.
document.getElementById('rp-opts').addEventListener('submit',()=>{{document.querySelectorAll('[data-rep]').forEach(rep=>{{const base=rep.dataset.rep;let i=0;rep.querySelectorAll(':scope>.rp-row').forEach(row=>{{row.querySelectorAll('[name]').forEach(el=>{{el.name=el.name.replace(new RegExp('^'+base.replace(/[\[\]]/g,'\\$&')+'\\[\\d+\\]'),base+'['+i+']');}});i++;}});rep.querySelector('[data-count]').value=i;}});}});
// ---- live preview
const form=document.getElementById('rp-opts'),frame=document.getElementById('rp-preview'),urlSel=document.getElementById('rp-prev-url'),state=document.getElementById('rp-prev-state');
let timer=null,dirty=false,scrollY=0;
function renumber(){{document.querySelectorAll('[data-rep]').forEach(rep=>{{const base=rep.dataset.rep;let i=0;rep.querySelectorAll(':scope>.rp-row').forEach(row=>{{row.querySelectorAll('[name]').forEach(el=>{{el.name=el.name.replace(new RegExp('^'+base.replace(/[\[\]]/g,'\\$&')+'\\[\\d+\\]'),base+'['+i+']');}});i++;}});rep.querySelector('[data-count]').value=i;}});}}
function refresh(){{try{{scrollY=frame.contentWindow.scrollY||0;}}catch(_){{}}renumber();const flag=document.createElement('input');flag.type='hidden';flag.name='rp_customize';flag.value='1';form.appendChild(flag);
 const a=form.getAttribute('action'),t=form.getAttribute('target');form.action=urlSel.value;form.target='rp-preview';state.textContent='Updating preview…';form.submit();
 if(a===null)form.removeAttribute('action');else form.setAttribute('action',a);if(t===null)form.removeAttribute('target');else form.setAttribute('target',t);flag.remove();}}
function changed(e){{dirty=true;document.getElementById('rp-dirty').textContent='Unsaved changes';
 const el=e&&e.target;if(el&&el.type==='color'){{const m=el.name.match(/^opt\[([a-z0-9_]+)\]$/);if(m){{try{{frame.contentDocument.documentElement.style.setProperty('--opt-'+m[1].replace(/_/g,'-'),el.value);}}catch(_){{}}if(el.nextElementSibling)el.nextElementSibling.textContent=el.value;}}}}
 clearTimeout(timer);timer=setTimeout(refresh,el&&el.type==='color'?900:400);}}
form.addEventListener('input',changed);form.addEventListener('change',changed);
const _pick=pick;pick=function(id,thumb){{_pick(id,thumb);changed();}};
frame.addEventListener('load',()=>{{state.textContent=dirty?'Preview with unsaved changes · only you see them':'Live preview';try{{frame.contentWindow.scrollTo(0,scrollY);}}catch(_){{}}}});
urlSel.addEventListener('change',()=>{{scrollY=0;dirty?refresh():(frame.src=urlSel.value);}});
document.querySelectorAll('.rp-prev .dev button').forEach(b=>b.addEventListener('click',()=>{{document.querySelectorAll('.rp-prev .dev button').forEach(x=>x.setAttribute('aria-pressed',x===b));frame.style.width=b.dataset.w;}}));
form.addEventListener('submit',()=>{{dirty=false;}});
window.addEventListener('beforeunload',e=>{{if(dirty){{e.preventDefault();e.returnValue='';}}}});
grid.addEventListener('click',e=>{{const b=e.target.closest('button[data-id]');if(b)pick(b.dataset.id,b.dataset.thumb);}});
document.getElementById('rp-mclose').onclick=()=>media.hidden=true;
document.getElementById('rp-up').onchange=async e=>{{const f=e.target.files[0];if(!f)return;const fd=new FormData();fd.append('file',f);grid.innerHTML='Uploading…';const r=await fetch(root+'wp/v2/media',{{method:'POST',credentials:'same-origin',headers:{{'X-RP-Nonce':nonce}},body:fd}});const m=await r.json();if(r.ok){{const t=(m.media_details&&m.media_details.sizes&&m.media_details.sizes.thumbnail&&m.media_details.sizes.thumbnail.source_url)||m.source_url;pick(String(m.id),t);}}else{{grid.innerHTML='<p>'+(m.message||'Upload failed')+'</p>';}}e.target.value='';}};
}})();</script>"#,
        theme = esc_html(&theme.name),
        nonce = s.nonce_field("theme-options"),
        home = esc_attr(&app.home_url("/")),
        pages = {
            let mut o = format!("<option value=\"{}\">Home</option>", esc_attr(&app.home_url("/")));
            let (posts, _) = app.query_posts(&crate::posts::PostQuery { per_page: 1, ..Default::default() });
            if let Some(p) = posts.first() {
                o.push_str(&format!("<option value=\"{}\">Latest post</option>", esc_attr(&app.permalink(p))));
            }
            let (pages, _) = app.query_posts(&crate::posts::PostQuery { post_type: vec!["page".into()], per_page: 5, ..Default::default() });
            for p in pages {
                o.push_str(&format!("<option value=\"{}\">Page: {}</option>", esc_attr(&app.permalink(&p)), esc_html(&crate::util::strip_tags(&p.title))));
            }
            o
        },
    );
    page(s, "Theme Options", "theme-options.php", &body)
}
