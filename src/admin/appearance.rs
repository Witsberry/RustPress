//! Appearance › Menus (nav-menus.php) and Appearance › Widgets (widgets.php).

use super::{die_forbidden, expired, notice, page, Screen};
use crate::http::Resp;
use crate::menus::{self, MenuItem};
use crate::posts::PostQuery;
use crate::util::{esc_attr, esc_html};
use serde_json::{json, Value};

pub fn menus_screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("edit_theme_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    let mut menu_id = s.req.param("menu").parse::<i64>().unwrap_or(0);
    if s.req.is_post() {
        if !s.check("update-nav_menu") {
            return expired(app);
        }
        match s.req.post.str("action").as_str() {
            "create" => match menus::create(app, &s.req.post.str("menu-name")) {
                Ok(id) => {
                    menu_id = id;
                    msg = notice("success", "Menu created. Add items from the column on the left, then save.");
                }
                Err(e) => msg = notice("error", &esc_html(&e)),
            },
            "update" => {
                let list: Vec<MenuItem> = serde_json::from_str(&s.req.post.str("menu_items")).unwrap_or_default();
                match menus::save(app, menu_id, &s.req.post.str("menu-name"), &list) {
                    Ok(()) => {
                        // Locations: keep other menus' assignments, set or clear this menu's.
                        let mut map: Vec<(String, i64)> = menus::assigned(app).into_iter().filter(|(_, id)| *id != menu_id).collect();
                        for (loc, _) in menus::locations(app) {
                            if s.req.post.has(&format!("location_{loc}")) {
                                map.retain(|(k, _)| *k != loc);
                                map.push((loc, menu_id));
                            }
                        }
                        menus::set_locations(app, &map);
                        msg = notice("success", "Menu saved.");
                    }
                    Err(e) => msg = notice("error", &esc_html(&e)),
                }
            }
            _ => {}
        }
    }
    if s.req.get.str("action") == "remove" {
        let id = s.req.get.i64("menu");
        if !s.check(&format!("remove-nav_menu_{id}")) {
            return expired(app);
        }
        msg = match menus::remove(app, id) {
            Ok(()) => notice("success", "Menu removed."),
            Err(e) => notice("error", &esc_html(&e)),
        };
        menu_id = 0;
    }
    let all = menus::menus(app);
    if menu_id == 0 || !all.iter().any(|m| m.term_id == menu_id) {
        menu_id = all.first().map(|m| m.term_id).unwrap_or(0);
    }
    let nonce = s.nonce_field("update-nav_menu");
    let assigned = menus::assigned(app);
    let locations = menus::locations(app);
    let loc_names = |id: i64| -> Vec<String> { locations.iter().filter(|(k, _)| assigned.iter().any(|(l, m)| l == k && *m == id)).map(|(_, label)| label.clone()).collect() };
    // Tabs: every menu, where it shows, how many items.
    let tabs: String = all
        .iter()
        .map(|m| {
            let locs = loc_names(m.term_id);
            format!(
                "<a class=\"rpm-tab{}\" href=\"{}\"{}><span>{}</span><small>{}</small></a>",
                if m.term_id == menu_id { " current" } else { "" },
                esc_attr(&s.url(&format!("nav-menus.php?menu={}", m.term_id))),
                if m.term_id == menu_id { " aria-current=\"page\"" } else { "" },
                esc_html(&m.name),
                esc_html(&if locs.is_empty() { format!("{} items · not shown", m.count) } else { format!("{} items · {}", m.count, locs.join(", ")) })
            )
        })
        .collect();
    let create = format!(
        r#"<form method="post" class="rpm-create" x-data="{{open: {open}}}" @keydown.escape="open = false">{nonce}<input type="hidden" name="action" value="create">
<button type="button" class="rpm-tab rpm-new" x-show="!open" @click="open = true; $nextTick(() => $refs.n.focus())">{plus} New menu</button>
<span class="rpm-create-row" x-show="open" x-cloak><input x-ref="n" type="text" name="menu-name" placeholder="Menu name, e.g. Main navigation" required aria-label="New menu name"><button class="button button-primary">Create</button>{cancel}</span></form>"#,
        open = "false",
        plus = super::icons::svg("plus", 16),
        cancel = "<button type=\"button\" class=\"button-link\" @click=\"open = false\">Cancel</button>",
    );
    let editor = if menu_id == 0 {
        format!(
            r#"<div class="rpm-empty"><div class="rpm-empty-art" aria-hidden="true"><i></i><i></i><i></i><i></i></div><h2>Build your site’s navigation</h2><p>A menu is a list of links (pages, posts, categories or any address) that your theme shows in places like the header or the footer. Create one to start.</p>
<div class="rpm-suggest">{suggest}</div></div>"#,
            suggest = ["Main navigation", "Footer", "Social links"]
                .iter()
                .map(|n| format!("<form method=\"post\">{nonce}<input type=\"hidden\" name=\"action\" value=\"create\"><input type=\"hidden\" name=\"menu-name\" value=\"{n}\"><button class=\"button\">{} {n}</button></form>", super::icons::svg("plus", 14)))
                .collect::<String>()
        )
    } else {
        let menu = all.iter().find(|m| m.term_id == menu_id).cloned().unwrap_or_default();
        let items: Vec<Value> = {
            let list = menus::items(app, menu_id);
            // Depth for the editor, from parent links.
            let depth_of = |it: &MenuItem| {
                let mut d = 0;
                let mut p = it.parent;
                while p > 0 && d < 10 {
                    p = list.iter().find(|x| x.id == p).map(|x| x.parent).unwrap_or(0);
                    d += 1;
                }
                d
            };
            list.iter().map(|it| json!({"id": it.id, "kind": it.kind, "object": it.object, "object_id": it.object_id, "url": it.url, "link": it.resolved_url, "title": it.label, "type_label": it.type_label, "target": it.target, "classes": it.classes, "depth": depth_of(it)})).collect()
        };
        let source = |pt: &str, n: i64| -> Value {
            let (posts, _) = app.query_posts(&PostQuery {
                post_type: vec![pt.into()],
                per_page: n,
                orderby: if pt == "page" { "title".into() } else { "date".into() },
                order: if pt == "page" { "ASC".into() } else { "DESC".into() },
                ..Default::default()
            });
            json!(posts.iter().map(|p| json!({"kind": "post_type", "object": pt, "object_id": p.id, "title": crate::util::strip_tags(&app.the_title(p)), "type_label": app.post_type(pt).map(|t| t.singular).unwrap_or_default(), "link": app.permalink(p)})).collect::<Vec<_>>())
        };
        let terms = |tax: &str, label: &str| {
            json!(app
                .get_terms(tax, &crate::terms::TermQuery::default())
                .0
                .iter()
                .map(|t| json!({"kind": "taxonomy", "object": tax, "object_id": t.term_id, "title": t.name, "type_label": label, "link": app.term_link(t)}))
                .collect::<Vec<_>>())
        };
        let sources = json!([{"group": "Pages", "items": source("page", -1)}, {"group": "Posts", "items": source("post", 50)}, {"group": "Categories", "items": terms("category", "Category")}, {"group": "Tags", "items": terms("post_tag", "Tag")}]);
        let locs: String = if locations.is_empty() {
            "<span class=\"description\">Your theme has no menu locations; it may show menus through blocks or widgets.</span>".into()
        } else {
            locations
                .iter()
                .map(|(k, label)| {
                    let other = assigned
                        .iter()
                        .find(|(l, id)| l == k && *id != menu_id)
                        .and_then(|(_, id)| all.iter().find(|m| m.term_id == *id))
                        .map(|m| format!("<small>now: {}</small>", esc_html(&m.name)))
                        .unwrap_or_default();
                    format!(
                        "<label class=\"rpm-chip\"><input type=\"checkbox\" name=\"location_{k}\" value=\"1\"{} @change=\"dirty = true\"><span>{}{other}</span></label>",
                        if assigned.iter().any(|(l, id)| l == k && *id == menu_id) { " checked" } else { "" },
                        esc_html(label)
                    )
                })
                .collect()
        };
        format!(
            r#"<form method="post" class="rpm-main" x-data="menuEditor({items}, {sources})" @submit="$refs.payload.value = payload(); dirty = false" @input="dirty = true" @keydown.ctrl.s.prevent="$el.requestSubmit()" @keydown.meta.s.prevent="$el.requestSubmit()">{nonce}<input type="hidden" name="action" value="update"><input type="hidden" name="menu" value="{menu_id}"><input type="hidden" name="menu_items" x-ref="payload">
<div class="rpm-head"><label class="rpm-name"><span class="screen-reader-text">Menu name</span><input name="menu-name" type="text" value="{name}" required aria-label="Menu name">{edit}</label>
<div class="rpm-locs"><span class="rpm-locs-label">Show this menu in</span>{locs}</div></div>
<div class="rpm-body">
<aside class="rpm-add" aria-label="Add menu items"><h2>Add items</h2>
<div class="rpm-search">{search}<input type="search" x-model="q" placeholder="Search pages, posts, categories…" aria-label="Search items to add"></div>
<div class="rpm-src-tabs" role="tablist"><template x-for="(box, g) in sources" :key="box.group"><button type="button" role="tab" :aria-selected="tab === g" :class="tab === g && 'on'" @click="tab = g" x-text="box.group + (box.items.length ? ' ' + box.items.length : '')"></button></template><button type="button" role="tab" :aria-selected="tab === 'link'" :class="tab === 'link' && 'on'" @click="tab = 'link'">Link</button></div>
<template x-if="tab !== 'link'"><div class="rpm-src">
<template x-if="!found().length"><p class="rpm-none" x-text="q ? 'Nothing matches “' + q + '”.' : 'Nothing here yet.'"></p></template>
<ul><template x-for="src in found()" :key="src.k"><li :class="picked.includes(src.k) && 'on'"><label><input type="checkbox" :value="src.k" x-model="picked"><span class="t" x-text="src.title || '(no title)'"></span><span class="rpm-badge" :data-kind="src.object" x-text="src.type_label"></span></label><button type="button" class="rpm-quick" @click="add([src])" :aria-label="'Add ' + src.title" title="Add to menu">{plus}</button></li></template></ul>
<div class="rpm-add-foot"><button type="button" class="button button-primary" @click="addPicked()" :disabled="!picked.length" x-text="picked.length ? 'Add ' + picked.length + ' to menu' : 'Add to menu'"></button><button type="button" class="button-link" @click="picked = found().map(s => s.k)" x-show="found().length > 1">Select all</button></div></div></template>
<template x-if="tab === 'link'"><div class="rpm-src rpm-custom"><label>Address<input type="url" x-model="customUrl" placeholder="https://example.com or /contact/" @keydown.enter.prevent="addCustom()"></label><label>Text<input type="text" x-model="customText" placeholder="Shown in the menu" @keydown.enter.prevent="addCustom()"></label><button type="button" class="button button-primary" @click="addCustom()" :disabled="!customUrl || !customText">Add link</button></div></template>
</aside>
<section class="rpm-tree" aria-label="Menu structure">
<div class="rpm-preview" aria-hidden="true" x-show="items.length"><span class="rpm-preview-label">Preview</span><template x-for="it in items.filter(i => !i.depth)" :key="it.key"><span class="rpm-preview-item" x-text="(it.title || '(no label)') + (hasKids(it) ? ' ▾' : '')"></span></template></div>
<div class="rpm-empty-tree" x-show="!items.length"><strong>This menu is empty.</strong> Add pages, posts or links from the left; then drag them into order. Drag an item to the right to make it a sub-item.</div>
<ol class="rpm-items" x-ref="list" @dragover.prevent="over($event)" @drop.prevent="drop()" @dragleave="leave($event)">
<template x-for="(it, i) in items" :key="it.key"><li class="rpm-item" :class="{{open: it.open, dragging: drag === i, fresh: it.fresh, 'drop-before': dropAt === i && drag !== null, 'drop-end': dropAt === items.length && i === items.length - 1 && drag !== null}}" :style="'--d:' + it.depth + ';--dd:' + dropDepth" :data-i="i">
<div class="rpm-row" draggable="true" @dragstart="start($event, i)" @dragend="end()">
<span class="rpm-grip" title="Drag to move" aria-hidden="true">{grip}</span>
<button type="button" class="rpm-toggle" @click="it.open = !it.open" :aria-expanded="it.open"><span class="t" x-text="it.title || '(no label)'"></span><span class="rpm-sub" x-show="it.depth" x-text="'sub-item of ' + parentTitle(i)"></span><span class="u" x-text="shortUrl(it)"></span></button>
<span class="rpm-badge" :data-kind="it.object" x-text="it.type_label"></span>
<span class="rpm-ext" x-show="it.target === '_blank'" title="Opens in a new tab">{ext}</span>
<span class="rpm-acts"><button type="button" @click="move(i, -1)" :disabled="i === 0" title="Move up" aria-label="Move up" x-html="icons.up"></button><button type="button" @click="move(i, 1)" :disabled="i === items.length - 1" title="Move down" aria-label="Move down" x-html="icons.down"></button><button type="button" @click="outdent(i)" :disabled="!it.depth" title="Move out a level" aria-label="Move out a level" x-html="icons.left"></button><button type="button" @click="indent(i)" :disabled="i === 0 || it.depth > items[i - 1].depth" title="Make a sub-item" aria-label="Make a sub-item" x-html="icons.right"></button><button type="button" class="rpm-del" @click="remove(i)" title="Remove" aria-label="Remove" x-html="icons.close"></button></span></div>
<div class="rpm-settings" x-show="it.open"><label>Label<input type="text" x-model="it.title"></label><template x-if="it.kind === 'custom'"><label>Address<input type="url" x-model="it.url"></label></template><template x-if="it.kind !== 'custom'"><p class="rpm-orig">Links to <a :href="it.link" target="_blank" rel="noopener" x-text="it.link"></a></p></template>
<label class="inline"><input type="checkbox" :checked="it.target === '_blank'" @change="it.target = $event.target.checked ? '_blank' : ''"> Open in a new tab</label><label>CSS classes<input type="text" x-model="it.classes" placeholder="optional"></label></div></li></template></ol>
</section></div>
<div class="rpm-savebar"><span class="rpm-state" :class="dirty && 'dirty'" x-text="dirty ? 'Unsaved changes' : 'All changes saved'" aria-live="polite"></span><a class="rpm-remove" href="{remove}" onclick="return confirm('Delete the menu “' + {name_js} + '”? Its items go with it; the pages and posts stay.')">Delete menu</a><button class="button button-primary">Save menu</button></div></form>"#,
            items = esc_attr(&Value::Array(items).to_string()),
            sources = esc_attr(&sources.to_string()),
            name = esc_attr(&menu.name),
            name_js = esc_attr(&serde_json::to_string(&menu.name).unwrap_or_default()),
            edit = super::icons::svg("pencil", 16),
            search = super::icons::svg("search", 16),
            plus = super::icons::svg("plus", 16),
            grip = "<svg width=\"14\" height=\"14\" viewBox=\"0 0 14 14\" fill=\"currentColor\"><circle cx=\"4\" cy=\"3\" r=\"1.3\"/><circle cx=\"10\" cy=\"3\" r=\"1.3\"/><circle cx=\"4\" cy=\"7\" r=\"1.3\"/><circle cx=\"10\" cy=\"7\" r=\"1.3\"/><circle cx=\"4\" cy=\"11\" r=\"1.3\"/><circle cx=\"10\" cy=\"11\" r=\"1.3\"/></svg>",
            ext = "<svg width=\"14\" height=\"14\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\"><path d=\"M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5\"/></svg>",
            remove = esc_attr(&s.action_url(&format!("nav-menus.php?action=remove&menu={menu_id}"), &format!("remove-nav_menu_{menu_id}"))),
        )
    };
    let body = format!(
        "<div class=\"wrap rpm-wrap\"><h1 class=\"wp-heading-inline\">Menus</h1><hr class=\"wp-header-end\">{msg}<nav class=\"rpm-tabs\" aria-label=\"Menus\">{tabs}{create}</nav>{editor}<script>window.RP_ICONS={};</script></div>",
        super::icons::editor_json()
    );
    page(s, "Menus", "nav-menus.php", &body)
}

pub fn widgets_screen(s: &Screen) -> Resp {
    let app = s.app;
    if !s.can("edit_theme_options") {
        return die_forbidden(app);
    }
    let mut msg = String::new();
    if s.req.is_post() {
        if !s.check("save-sidebar-widgets") {
            return expired(app);
        }
        let sidebar = s.req.post.str("sidebar");
        let contents: Vec<String> = serde_json::from_str(&s.req.post.str("widgets")).unwrap_or_default();
        if crate::widgets::sidebars(app).iter().any(|(k, _)| *k == sidebar) {
            crate::widgets::save(app, &sidebar, &contents);
            msg = notice("success", "Widgets saved.");
        }
    }
    let mut presets: Vec<Value> = crate::widgets::presets().iter().map(|(k, label, content)| json!({"key": k, "label": label, "content": content})).collect();
    // Plugins' blocks (and WP_Widget classes, which are blocks) can be widgets too.
    for b in crate::blocks::types_for(app, "post") {
        presets.push(json!({"key": b.name, "label": b.title, "content": format!("<!-- wp:{} /-->", b.name)}));
    }
    let mut areas = String::new();
    for (key, label) in crate::widgets::sidebars(app) {
        let current: Vec<String> = crate::widgets::widgets(app, &key).into_iter().map(|(_, c)| c).collect();
        areas.push_str(&format!(
            r#"<form method="post" class="postbox widget-area" x-data="widgetEditor({current}, {presets})" @submit="$refs.payload.value = payload()">{nonce}<input type="hidden" name="sidebar" value="{key}"><input type="hidden" name="widgets" x-ref="payload">
<h2 class="hndle">{label}</h2><div class="inside">
<p class="description" x-show="!widgets.length">This area is empty. Add a widget below.</p>
<template x-for="(w, i) in widgets" :key="w.key"><div class="widget-card">
<div class="menu-item-bar"><strong x-text="w.label"></strong><span class="block-tools"><button type="button" title="Move up" aria-label="Move up" @click="move(i, -1)" x-html="icons.up"></button><button type="button" title="Move down" aria-label="Move down" @click="move(i, 1)" x-html="icons.down"></button><button type="button" title="Remove" aria-label="Remove" @click="widgets.splice(i, 1)" x-html="icons.close"></button></span></div>
<template x-if="w.mode === 'text'"><label class="widget-field">Text<textarea rows="4" x-model="w.text"></textarea></label></template>
<template x-if="w.mode === 'titled'"><label class="widget-field">Title<input type="text" x-model="w.title"></label></template>
<details class="widget-advanced"><summary>Block markup</summary><textarea rows="5" x-model="w.content" @input="w.mode = 'raw'" aria-label="Block markup"></textarea></details>
</div></template>
<div class="inserter"><span>Add widget:</span><template x-for="p in presets" :key="p.key"><button type="button" class="button" @click="add(p)" x-text="p.label"></button></template></div>
<p class="submit"><button class="button button-primary">Save Widgets</button></p></div></form>"#,
            current = esc_attr(&json!(current).to_string()),
            presets = esc_attr(&json!(presets).to_string()),
            nonce = s.nonce_field("save-sidebar-widgets"),
            key = esc_attr(&key),
            label = esc_html(&label),
        ));
    }
    let body = format!(
        "<div class=\"wrap\"><h1>Widgets</h1><hr class=\"wp-header-end\">{msg}<p>Widgets are blocks shown in your theme’s widget areas, such as the sidebar. They are stored as block widgets.</p>{areas}<script>window.RP_ICONS={};</script></div>",
        super::icons::editor_json()
    );
    page(s, "Widgets", "widgets.php", &body)
}
