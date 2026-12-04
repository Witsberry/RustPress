//! Navigation menus (nav-menu.php, nav-menu-template.php), stored exactly like WordPress:
//! a menu is a term in the `nav_menu` taxonomy, each item is a `nav_menu_item` post with
//! `_menu_item_*` meta, and theme locations live in the `theme_mods_{stylesheet}` option
//! under `nav_menu_locations`. Existing WordPress menus therefore show up unchanged.

use crate::app::App;
use crate::db::MetaType;
use crate::posts::{PostInput, PostQuery};
use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MenuItem {
    #[serde(default)]
    pub id: i64,
    /// custom | post_type | taxonomy
    #[serde(default)]
    pub kind: String,
    /// page, post, category, post_tag… (or "custom")
    #[serde(default)]
    pub object: String,
    #[serde(default)]
    pub object_id: i64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub parent: i64,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub classes: String,
    /// Filled in when listing: the label to show and whether the linked item still exists.
    #[serde(default, skip_deserializing)]
    pub label: String,
    #[serde(default, skip_deserializing)]
    pub type_label: String,
    #[serde(default, skip_deserializing)]
    pub resolved_url: String,
}

/// Menu locations the active theme offers ("Menu Locations:" in style.css, or the defaults).
pub fn locations(app: &App) -> Vec<(String, String)> {
    if let Some(t) = crate::themes::active(app) {
        let css = std::fs::read_to_string(t.dir.join("style.css")).unwrap_or_default();
        let parent_css = if t.template.is_empty() { String::new() } else { std::fs::read_to_string(app.cfg.themes_dir().join(&t.template).join("style.css")).unwrap_or_default() };
        for text in [css, parent_css] {
            if let Some(line) = text.lines().find(|l| l.trim_start().to_lowercase().starts_with("menu locations:")) {
                let list: Vec<(String, String)> = line
                    .splitn(2, ':')
                    .nth(1)
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|p| {
                        let (k, v) = p.split_once('=')?;
                        Some((k.trim().to_string(), v.trim().to_string()))
                    })
                    .collect();
                if !list.is_empty() {
                    return list;
                }
            }
        }
    }
    vec![("primary".into(), "Primary Menu".into()), ("footer".into(), "Footer Menu".into())]
}

fn theme_mods_key(app: &App) -> String {
    format!("theme_mods_{}", app.opt("stylesheet"))
}

pub fn theme_mods(app: &App) -> Value {
    match app.opt_json(&theme_mods_key(app)) {
        v @ Value::Object(_) => v,
        _ => json!({}),
    }
}

/// get_nav_menu_locations(): location → menu term id.
pub fn assigned(app: &App) -> Vec<(String, i64)> {
    theme_mods(app)["nav_menu_locations"].as_object().map(|m| m.iter().filter_map(|(k, v)| v.as_i64().or_else(|| v.as_str()?.parse().ok()).map(|id| (k.clone(), id))).collect()).unwrap_or_default()
}

pub fn set_locations(app: &App, map: &[(String, i64)]) {
    let mut mods = theme_mods(app);
    mods["nav_menu_locations"] = Value::Object(map.iter().filter(|(_, id)| *id > 0).map(|(k, id)| (k.clone(), json!(id))).collect());
    app.update_option_json(&theme_mods_key(app), &mods);
}

pub fn menus(app: &App) -> Vec<crate::terms::Term> {
    app.get_terms("nav_menu", &crate::terms::TermQuery::default()).0
}

pub fn create(app: &App, name: &str) -> Result<i64, String> {
    app.insert_term(name, "nav_menu", "", "", 0).map(|t| t.term_id).map_err(|e| e.split('|').next().unwrap_or("").to_string())
}

pub fn remove(app: &App, menu_id: i64) -> Result<(), String> {
    for item in items(app, menu_id) {
        app.delete_post(item.id, true);
    }
    app.delete_term(menu_id, "nav_menu")?;
    let left: Vec<(String, i64)> = assigned(app).into_iter().filter(|(_, id)| *id != menu_id).collect();
    set_locations(app, &left);
    Ok(())
}

/// wp_get_nav_menu_items(): the items of a menu in order, with their labels and links resolved.
pub fn items(app: &App, menu_id: i64) -> Vec<MenuItem> {
    let Some(term) = app.get_term_in(menu_id, "nav_menu") else { return vec![] };
    let q = PostQuery {
        post_type: vec!["nav_menu_item".into()],
        status: vec!["publish".into(), "draft".into()],
        tax: vec![vec![term.term_taxonomy_id]],
        per_page: -1,
        orderby: "menu_order".into(),
        order: "ASC".into(),
        ..Default::default()
    };
    let (posts, _) = app.query_posts(&q);
    posts
        .iter()
        .map(|p| {
            let meta = |k: &str| app.db.get_meta(MetaType::Post, p.id, k).unwrap_or_default();
            let mut it = MenuItem {
                id: p.id,
                kind: meta("_menu_item_type"),
                object: meta("_menu_item_object"),
                object_id: meta("_menu_item_object_id").parse().unwrap_or(0),
                url: meta("_menu_item_url"),
                title: p.title.clone(),
                parent: meta("_menu_item_menu_item_parent").parse().unwrap_or(0),
                order: p.menu_order,
                target: meta("_menu_item_target"),
                classes: util::maybe_unserialize(&meta("_menu_item_classes")).as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(" ")).unwrap_or_default(),
                ..Default::default()
            };
            resolve(app, &mut it);
            it
        })
        .collect()
}

/// wp_setup_nav_menu_item(): label, type and link of an item.
fn resolve(app: &App, it: &mut MenuItem) {
    match it.kind.as_str() {
        "post_type" => match app.get_post(it.object_id) {
            Some(p) => {
                it.label = if it.title.is_empty() { app.the_title(&p) } else { it.title.clone() };
                it.resolved_url = app.permalink(&p);
                it.type_label = app.post_type(&p.post_type).map(|t| t.singular).unwrap_or_default();
            }
            None => {
                it.label = format!("{} (missing)", it.title);
                it.type_label = "Missing".into();
            }
        },
        "taxonomy" => match app.get_term_in(it.object_id, &it.object) {
            Some(t) => {
                it.label = if it.title.is_empty() { t.name.clone() } else { it.title.clone() };
                it.resolved_url = app.term_link(&t);
                it.type_label = app.taxonomy(&t.taxonomy).map(|x| x.singular).unwrap_or_default();
            }
            None => {
                it.label = format!("{} (missing)", it.title);
                it.type_label = "Missing".into();
            }
        },
        _ => {
            it.label = it.title.clone();
            it.resolved_url = it.url.clone();
            it.type_label = "Custom Link".into();
        }
    }
}

/// Save a whole menu from the editor: items come in display order with parents by position.
/// Existing items are updated, new ones (id ≤ 0) created, the rest removed.
pub fn save(app: &App, menu_id: i64, name: &str, list: &[MenuItem]) -> Result<(), String> {
    let term = app.get_term_in(menu_id, "nav_menu").ok_or("This menu no longer exists.")?;
    if !name.trim().is_empty() && name.trim() != term.name {
        app.update_term(menu_id, "nav_menu", Some(name.trim()), None, None, None)?;
    }
    let existing: Vec<i64> = items(app, menu_id).iter().map(|i| i.id).collect();
    let mut kept = Vec::new();
    // Client ids (negative for new items) → stored post ids, so parents can be translated.
    let mut ids: Vec<(i64, i64)> = Vec::new();
    for (order, it) in list.iter().enumerate() {
        let parent = if it.parent == 0 { 0 } else { ids.iter().find(|(c, _)| *c == it.parent).map(|(_, s)| *s).unwrap_or(0) };
        let input = PostInput {
            id: if it.id > 0 && existing.contains(&it.id) { it.id } else { 0 },
            post_type: Some("nav_menu_item".into()),
            title: Some(it.title.clone()),
            status: Some("publish".into()),
            menu_order: Some(order as i64 + 1),
            terms: vec![("nav_menu".into(), vec![menu_id])],
            name: Some(String::new()),
            ..Default::default()
        };
        let pid = app.save_post(input)?;
        let kind = if it.kind.is_empty() { "custom".to_string() } else { it.kind.clone() };
        for (k, v) in [
            ("_menu_item_type", kind.clone()),
            ("_menu_item_object", if kind == "custom" { "custom".into() } else { it.object.clone() }),
            ("_menu_item_object_id", if kind == "custom" { pid.to_string() } else { it.object_id.to_string() }),
            ("_menu_item_url", if kind == "custom" { util::esc_url(&it.url).replace("&amp;", "&") } else { String::new() }),
            ("_menu_item_menu_item_parent", parent.to_string()),
            ("_menu_item_target", if it.target == "_blank" { "_blank".into() } else { String::new() }),
            ("_menu_item_classes", util::php_serialize(&json!(it.classes.split_whitespace().collect::<Vec<_>>()))),
            ("_menu_item_xfn", String::new()),
        ] {
            app.set_post_meta(pid, k, &v);
        }
        ids.push((it.id, pid));
        kept.push(pid);
    }
    for old in existing.into_iter().filter(|id| !kept.contains(id)) {
        app.delete_post(old, true);
    }
    crate::hooks::do_action(app, "wp_update_nav_menu", &[json!(menu_id)]);
    Ok(())
}

/// The menu at a theme location as a tree for templates: [{title, url, current, children}].
pub fn tree_for_location(app: &App, location: &str, current_url: &str) -> Option<Value> {
    let menu_id = assigned(app).into_iter().find(|(k, _)| k == location).map(|(_, id)| id)?;
    let list = items(app, menu_id);
    if list.is_empty() {
        return None;
    }
    fn build(list: &[MenuItem], parent: i64, current: &str, depth: usize) -> Vec<Value> {
        list.iter()
            .filter(|i| i.parent == parent && !i.type_label.eq("Missing"))
            .map(|i| {
                let children = if depth < 5 { build(list, i.id, current, depth + 1) } else { vec![] };
                let child_current = children.iter().any(|c| c["current"] == json!(true) || c["current_ancestor"] == json!(true));
                json!({"id": i.id, "title": i.label, "url": crate::util::esc_url_raw(&i.resolved_url), "target": i.target, "classes": i.classes, "current": i.resolved_url == current, "current_ancestor": child_current, "children": children})
            })
            .collect()
    }
    Some(Value::Array(build(&list, 0, current_url, 0)))
}
