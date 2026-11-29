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
    let picker: String = all.iter().map(|m| format!("<option value=\"{}\"{}>{}</option>", m.term_id, if m.term_id == menu_id { " selected" } else { "" }, esc_html(&m.name))).collect();
    let create_form = format!(
        "<form method=\"post\" class=\"menu-create\">{}<input type=\"hidden\" name=\"action\" value=\"create\"><label for=\"new-menu\">Create a new menu:</label> <input type=\"text\" id=\"new-menu\" name=\"menu-name\" class=\"regular-text\" placeholder=\"Menu name\" required> <button class=\"button\">Create Menu</button></form>",
        s.nonce_field("update-nav_menu")
    );
    let top = if all.is_empty() {
        notice("info", "You don’t have any menus yet. Create one to choose what appears in your site’s navigation.")
    } else {
        format!("<form method=\"get\" class=\"menu-pick\"><label for=\"menu\">Select a menu to edit:</label> <select name=\"menu\" id=\"menu\" onchange=\"this.form.submit()\">{picker}</select> <noscript><button class=\"button\">Select</button></noscript></form>")
    };
    let editor = if menu_id == 0 {
        String::new()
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
            list.iter().map(|it| json!({"id": it.id, "kind": it.kind, "object": it.object, "object_id": it.object_id, "url": it.url, "title": it.label, "type_label": it.type_label, "target": it.target, "classes": it.classes, "depth": depth_of(it)})).collect()
        };
        let source = |pt: &str, n: i64| -> Value {
            let (posts, _) = app.query_posts(&PostQuery { post_type: vec![pt.into()], per_page: n, orderby: if pt == "page" { "title".into() } else { "date".into() }, order: if pt == "page" { "ASC".into() } else { "DESC".into() }, ..Default::default() });
            json!(posts.iter().map(|p| json!({"kind": "post_type", "object": pt, "object_id": p.id, "title": crate::util::strip_tags(&app.the_title(p)), "type_label": app.post_type(pt).map(|t| t.singular).unwrap_or_default()})).collect::<Vec<_>>())
        };
        let cats = json!(app.get_terms("category", &crate::terms::TermQuery::default()).0.iter().map(|t| json!({"kind": "taxonomy", "object": "category", "object_id": t.term_id, "title": t.name, "type_label": "Category"})).collect::<Vec<_>>());
        let tags = json!(app.get_terms("post_tag", &crate::terms::TermQuery::default()).0.iter().map(|t| json!({"kind": "taxonomy", "object": "post_tag", "object_id": t.term_id, "title": t.name, "type_label": "Tag"})).collect::<Vec<_>>());
        // An ordered list, so the panels appear as in WordPress: Pages, Posts, Categories, Tags.
        let sources = json!([{"group": "Pages", "items": source("page", -1)}, {"group": "Posts", "items": source("post", 30)}, {"group": "Categories", "items": cats}, {"group": "Tags", "items": tags}]);
        let assigned = menus::assigned(app);
        let locs: String = menus::locations(app)
            .iter()
            .map(|(k, label)| {
                let other = assigned.iter().find(|(l, id)| l == k && *id != menu_id).and_then(|(_, id)| all.iter().find(|m| m.term_id == *id)).map(|m| format!(" <span class=\"description\">(currently set to: {})</span>", esc_html(&m.name))).unwrap_or_default();
                format!("<label class=\"menu-loc\"><input type=\"checkbox\" name=\"location_{k}\" value=\"1\"{}> {}{other}</label>", if assigned.iter().any(|(l, id)| l == k && *id == menu_id) { " checked" } else { "" }, esc_html(label))
            })
            .collect();
        format!(
            r#"<div class="menu-editor" x-data="menuEditor({items}, {sources})">
<div class="menu-sources"><h2>Add menu items</h2>
<template x-for="(box, g) in sources" :key="box.group"><details class="postbox menu-source" :open="g === 0"><summary class="hndle" x-text="box.group"></summary><div class="inside">
<template x-if="!box.items.length"><p class="description">Nothing here yet.</p></template>
<ul class="menu-source-list"><template x-for="(src, n) in box.items" :key="n"><li><label><input type="checkbox" :value="n" x-model="picked[g]"> <span x-text="src.title"></span></label></li></template></ul>
<p><button type="button" class="button" @click="addPicked(g)" :disabled="!picked[g].length">Add to Menu</button></p></div></details></template>
<details class="postbox menu-source" open><summary class="hndle">Custom Links</summary><div class="inside">
<p><label>URL<br><input type="url" x-model="customUrl" placeholder="https://" class="large-text"></label></p>
<p><label>Link Text<br><input type="text" x-model="customText" class="large-text"></label></p>
<p><button type="button" class="button" @click="addCustom()" :disabled="!customUrl || !customText">Add to Menu</button></p></div></details></div>
<form method="post" class="menu-structure postbox" @submit="$refs.payload.value = payload()">{nonce}<input type="hidden" name="action" value="update"><input type="hidden" name="menu" value="{menu_id}"><input type="hidden" name="menu_items" x-ref="payload">
<div class="menu-head"><label for="menu-name">Menu Name</label> <input id="menu-name" name="menu-name" type="text" class="regular-text" value="{name}" required> <button class="button button-primary">Save Menu</button></div>
<div class="inside"><h3>Menu structure</h3><p class="description">Drag nothing: use the arrows to reorder, and indent an item to make it a sub-item of the one above.</p>
<p class="description" x-show="!items.length">Add menu items from the column on the left.</p>
<ol class="menu-items"><template x-for="(it, i) in items" :key="it.key"><li class="menu-item-card" :style="'margin-left:' + (it.depth * 28) + 'px'">
<div class="menu-item-bar"><strong x-text="it.title || '(no label)'"></strong> <span class="item-type" x-text="it.type_label"></span>
<span class="block-tools"><button type="button" title="Move up" aria-label="Move up" @click="move(i, -1)" x-html="icons.up"></button><button type="button" title="Move down" aria-label="Move down" @click="move(i, 1)" x-html="icons.down"></button><button type="button" title="Make sub-item" aria-label="Make sub-item" @click="indent(i)" x-html="icons.right"></button><button type="button" title="Move out" aria-label="Move out" @click="outdent(i)" x-html="icons.left"></button><button type="button" title="Remove" aria-label="Remove" @click="remove(i)" x-html="icons.close"></button></span></div>
<div class="menu-item-settings"><label>Navigation Label<input type="text" x-model="it.title"></label><template x-if="it.kind === 'custom'"><label>URL<input type="url" x-model="it.url"></label></template>
<label class="inline"><input type="checkbox" :checked="it.target === '_blank'" @change="it.target = $event.target.checked ? '_blank' : ''"> Open link in a new tab</label>
<label>CSS Classes (optional)<input type="text" x-model="it.classes"></label></div></li></template></ol>
<h3>Menu Settings</h3><div class="menu-locs"><span>Display location</span>{locs}</div></div>
<div class="menu-foot"><a class="submitdelete" href="{remove}" onclick="return confirm('Remove this menu?')">Remove Menu</a> <button class="button button-primary">Save Menu</button></div></form></div>"#,
            items = esc_attr(&Value::Array(items).to_string()),
            sources = esc_attr(&sources.to_string()),
            nonce = s.nonce_field("update-nav_menu"),
            name = esc_attr(&menu.name),
            remove = esc_attr(&s.action_url(&format!("nav-menus.php?action=remove&menu={menu_id}"), &format!("remove-nav_menu_{menu_id}"))),
        )
    };
    let body = format!(
        "<div class=\"wrap\"><h1>Menus</h1><hr class=\"wp-header-end\">{msg}<div class=\"menu-top\">{top}{create_form}</div>{editor}<script>window.RP_ICONS={};</script></div>",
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
    let presets: Vec<Value> = crate::widgets::presets().iter().map(|(k, label, content)| json!({"key": k, "label": label, "content": content})).collect();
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
