//! Plugin features WordPress themes carry inside them: content types, shortcodes, meta boxes,
//! widgets, blocks, REST routes, options frameworks (Redux, Kirki…), required plugins (TGMPA),
//! bundled plugin zips and page builders. A text scan of the theme's files; nothing runs.

use super::known::known_theme;
use crate::app::App;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

const FILES_CAP: usize = 1500;
const BYTES_CAP: u64 = 12 << 20;

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).unwrap());
    };
}

re!(POST_TYPE, r#"register_post_type\s*\(\s*['"]([a-z0-9_-]{1,40})['"]"#);
re!(TAXONOMY, r#"register_taxonomy\s*\(\s*['"]([a-z0-9_-]{1,40})['"]"#);
re!(SHORTCODE, r#"add_shortcode\s*\(\s*['"]([A-Za-z0-9_-]{1,60})['"]"#);
re!(META_BOX, r#"add_meta_box\s*\(\s*['"]([A-Za-z0-9_-]{1,60})['"]"#);
re!(WIDGET, r#"register_widget\s*\(\s*['"]?([A-Za-z0-9_\\]{1,80})"#);
re!(SIDEBAR, r#"register_sidebar\s*\(\s*array\s*\([^)]*?['"]id['"]\s*=>\s*['"]([A-Za-z0-9_-]{1,60})['"]"#);
re!(BLOCK, r#"register_block_type\s*\(\s*['"]([A-Za-z0-9_/.-]{1,80})['"]"#);
re!(REST, r#"register_rest_route\s*\(\s*['"]([A-Za-z0-9_/.-]{1,80})['"]\s*,\s*['"]([^'"]{1,120})['"]"#);
re!(SUPPORT, r#"add_theme_support\s*\(\s*['"]([a-z0-9_-]{1,40})['"]"#);
re!(MENUS, r#"register_nav_menus?\s*\(\s*(?:array\s*\(|\[)([^)\]]{0,800})"#);
re!(MENU_KEY, r#"['"]([a-z0-9_-]{1,40})['"]\s*=>"#);
re!(IMAGE_SIZE, r#"add_image_size\s*\(\s*['"]([A-Za-z0-9_-]{1,60})['"]\s*,\s*(\d{1,5})\s*,\s*(\d{1,5})"#);
re!(REDUX, r#"(?:\$opt_name\s*=\s*|['"]opt_name['"]\s*=>\s*)['"]([A-Za-z0-9_-]{1,80})['"]"#);
re!(KIRKI, r#"Kirki::add_config\s*\(\s*['"]([A-Za-z0-9_-]{1,80})['"]"#);
re!(CSF, r#"CSF::createOptions\s*\(\s*['"]([A-Za-z0-9_-]{1,80})['"]"#);
re!(CSF_PREFIX, r#"\$prefix\s*=\s*['"]([A-Za-z0-9_-]{1,80})['"]\s*;[\s\S]{0,400}CSF::createOptions"#);
re!(TITAN, r#"TitanFramework::getInstance\s*\(\s*['"]([A-Za-z0-9_-]{1,80})['"]"#);
re!(TGMPA_SLUG, r#"['"]slug['"]\s*=>\s*['"]([a-z0-9_-]{1,80})['"]"#);
re!(TGMPA_REQUIRED, r#"['"]required['"]\s*=>\s*(true|false|1|0)"#);
re!(TGMPA_NAME, r#"['"]name['"]\s*=>\s*(?:esc_html__\(\s*)?['"]([^'"]{1,80})['"]"#);
re!(TGMPA_SOURCE, r#"['"]source['"]\s*=>\s*[^,\n]{0,200}?['"]([^'"]{1,200}\.zip)['"]"#);

/// Theme folders that are plugins in disguise: these plugins are counted as part of the theme.
pub const COMPANIONS: &[(&str, &str)] = &[
    ("astra-addon", "astra"),
    ("astra-pro-sites", "astra"),
    ("kadence-pro", "kadence"),
    ("ocean-extra", "oceanwp"),
    ("gp-premium", "generatepress"),
    ("fusion-builder", "Avada"),
    ("fusion-core", "Avada"),
    ("avada-core", "Avada"),
    ("avada-builder", "Avada"),
    ("flatsome-addons", "flatsome"),
    ("salient-core", "salient"),
    ("js_composer_salient", "salient"),
    ("salient-shortcodes", "salient"),
    ("td-composer", "Newspaper"),
    ("td-cloud-library", "Newspaper"),
    ("bridge-core", "bridge"),
    ("qode-framework", "bridge"),
    ("porto-functionality", "porto"),
    ("woodmart-core", "woodmart"),
    ("us-core", "Impreza"),
    ("uncode-core", "uncode"),
    ("uncode-js_composer", "uncode"),
    ("mfn-builder", "betheme"),
    ("cornerstone", "x"),
    ("jupiterx-core", "jupiterx"),
    ("dt-the7-core", "dt-the7"),
    ("kalium-shortcodes", "kalium"),
    ("divi-builder", "Divi"),
    ("ocean-elementor-widgets", "oceanwp"),
    ("enfold-core", "enfold"),
];

/// The theme a plugin is a companion of.
pub fn companion_of(plugin: &str) -> Option<&'static str> {
    COMPANIONS.iter().find(|(p, _)| *p == plugin).map(|(_, t)| *t)
}

#[derive(Default)]
struct Found {
    post_types: BTreeSet<String>,
    taxonomies: BTreeSet<String>,
    shortcodes: BTreeSet<String>,
    meta_boxes: BTreeSet<String>,
    widgets: BTreeSet<String>,
    sidebars: BTreeSet<String>,
    blocks: BTreeSet<String>,
    rest: BTreeSet<String>,
    supports: BTreeSet<String>,
    menus: BTreeSet<String>,
    image_sizes: BTreeSet<String>,
    frameworks: Vec<Value>,
    plugins: Vec<Value>,
    zips: Vec<String>,
}

fn grab(re: &Regex, text: &str, into: &mut BTreeSet<String>) {
    for c in re.captures_iter(text) {
        if into.len() < 200 {
            into.insert(c[1].to_string());
        }
    }
}

fn framework(f: &mut Found, name: &str, option: &str) {
    if !f.frameworks.iter().any(|x| x["framework"] == name && x["option"] == option) && f.frameworks.len() < 30 {
        f.frameworks.push(json!({"framework": name, "option": option}));
    }
}

/// TGMPA `tgmpa( $plugins )` arrays: each plugin's slug, name, required flag and bundled zip.
fn tgmpa(text: &str, f: &mut Found) {
    if !text.contains("tgmpa") {
        return;
    }
    // Each plugin is an array with a 'slug'; read the fields around it.
    let boundary = |mut i: usize| {
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    // Each plugin's array holds one 'slug': its fields lie between the slugs before and after.
    let spots: Vec<(usize, usize, String)> = TGMPA_SLUG
        .captures_iter(text)
        .map(|c| {
            let m = c.get(0).unwrap();
            (m.start(), m.end(), c[1].to_string())
        })
        .collect();
    for (i, (at, end, slug)) in spots.iter().enumerate() {
        let prev = if i > 0 { spots[i - 1].1 } else { 0 }.max(at.saturating_sub(500));
        let next = spots.get(i + 1).map(|s| s.0).unwrap_or(text.len()).min(end + 700);
        let (before, after) = (&text[boundary(prev)..*at], &text[*end..boundary(next)]);
        let slug = slug.clone();
        if f.plugins.iter().any(|p| p["slug"] == slug) || f.plugins.len() >= 60 {
            continue;
        }
        // A name usually comes before the slug; required and source after it.
        let back = |re: &Regex| re.captures_iter(before).last().or_else(|| re.captures(after)).map(|c| c[1].to_string());
        let ahead = |re: &Regex| re.captures(after).or_else(|| re.captures_iter(before).last()).map(|c| c[1].to_string());
        let required = ahead(&TGMPA_REQUIRED).is_some_and(|v| v == "true" || v == "1");
        let name = back(&TGMPA_NAME).unwrap_or_else(|| slug.clone());
        let source = ahead(&TGMPA_SOURCE);
        f.plugins.push(json!({"slug": slug, "name": name, "required": required, "bundled_zip": source, "known": super::known::known(&slug).map(|k| json!({"name": k.name, "coverage": k.coverage}))}));
    }
}

fn scan_text(text: &str, rel: &str, f: &mut Found) {
    grab(&POST_TYPE, text, &mut f.post_types);
    grab(&TAXONOMY, text, &mut f.taxonomies);
    grab(&SHORTCODE, text, &mut f.shortcodes);
    grab(&META_BOX, text, &mut f.meta_boxes);
    grab(&WIDGET, text, &mut f.widgets);
    grab(&SIDEBAR, text, &mut f.sidebars);
    grab(&BLOCK, text, &mut f.blocks);
    grab(&SUPPORT, text, &mut f.supports);
    for c in REST.captures_iter(text).take(50) {
        f.rest.insert(format!("/{}/{}", c[1].trim_matches('/'), c[2].trim_start_matches('/')));
    }
    for c in MENUS.captures_iter(text) {
        grab(&MENU_KEY, &c[1], &mut f.menus);
    }
    for c in IMAGE_SIZE.captures_iter(text).take(50) {
        f.image_sizes.insert(format!("{} {}×{}", &c[1], &c[2], &c[3]));
    }
    if text.contains("Redux") || text.contains("opt_name") {
        for c in REDUX.captures_iter(text) {
            framework(f, "Redux", &c[1]);
        }
    }
    for c in KIRKI.captures_iter(text) {
        framework(f, "Kirki", &c[1]);
    }
    for c in CSF.captures_iter(text).chain(CSF_PREFIX.captures_iter(text)) {
        framework(f, "Codestar (CSF)", &c[1]);
    }
    for c in TITAN.captures_iter(text) {
        framework(f, "Titan", &format!("{}_options", &c[1]));
    }
    if text.contains("ot_register_settings") || text.contains("ot_get_option(") {
        framework(f, "OptionTree", "option_tree");
    }
    if text.contains("fw_get_db_settings_option") || text.contains("fw_get_db_customizer_option") {
        framework(f, "Unyson", "fw_theme_settings_options");
    }
    if text.contains("Container::make(") || text.contains("Carbon_Fields\\") {
        framework(f, "Carbon Fields", "_carbon_*");
    }
    let file = rel.rsplit('/').next().unwrap_or(rel);
    if file == "acf.php" && text.contains("Advanced Custom Fields") {
        framework(f, "bundled ACF", "acf-field-group posts");
    }
    if (file == "init.php" || file == "cmb2.php") && text.contains("CMB2") {
        framework(f, "bundled CMB2", "meta in code");
    }
    if file == "meta-box.php" && text.contains("Meta Box") {
        framework(f, "bundled Meta Box", "rwmb meta");
    }
    tgmpa(text, f);
}

/// The features of one WordPress theme folder (with its bundled plugin folders and zips).
pub fn scan(dir: &Path) -> Value {
    let mut f = Found::default();
    // Bundled plugin zips (listed, never opened), then the PHP an agent may read.
    let mut zips: Vec<String> = crate::ai::workspace::walk(dir, FILES_CAP * 4).into_iter().map(|(rel, _)| rel.replace('\\', "/")).filter(|rel| rel.ends_with(".zip")).take(40).collect();
    zips.sort();
    f.zips = zips;
    let Ok(files) = crate::ai::workspace::walk_visible(dir, FILES_CAP * 4) else { return json!({}) };
    let mut total = 0u64;
    for rel in files.iter().take(FILES_CAP * 4) {
        if !rel.ends_with(".php") || total > BYTES_CAP {
            continue;
        }
        let Ok((data, _)) = super::read_confined(dir, rel, 512 << 10) else { continue };
        total += data.len() as u64;
        scan_text(&String::from_utf8_lossy(&data), rel, &mut f);
    }
    let set = |s: &BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>();
    json!({
        "post_types": set(&f.post_types), "taxonomies": set(&f.taxonomies), "shortcodes": set(&f.shortcodes), "meta_boxes": set(&f.meta_boxes),
        "widgets": set(&f.widgets), "sidebars": set(&f.sidebars), "blocks": set(&f.blocks), "rest_routes": set(&f.rest), "theme_supports": set(&f.supports),
        "menu_locations": set(&f.menus), "image_sizes": set(&f.image_sizes), "options_frameworks": f.frameworks, "required_plugins": f.plugins, "bundled_zips": f.zips,
        "scanned_bytes": total, "cut": total > BYTES_CAP,
    })
}

/// A theme's features with what the site uses of them (counts), its options-framework values
/// (secrets hidden) and its KNOWN_THEMES entry; plus a short list for the panel.
pub fn features(app: &App, slug: &str, dir: &Path, post_types: &[(String, i64)], taxonomies: &[(String, i64)], shortcodes: &dyn Fn(&str) -> i64, read_options: bool) -> Value {
    let mut v = scan(dir);
    let k = known_theme(slug);
    let count = |list: &[(String, i64)], n: &str| list.iter().find(|(t, _)| t == n).map(|(_, c)| *c).unwrap_or(0);
    let mut lines: Vec<Value> = Vec::new();
    let mut pts: BTreeSet<String> = v["post_types"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    if let Some(k) = k {
        pts.extend(k.post_types.iter().filter(|p| count(post_types, p) > 0).map(|p| p.to_string()));
    }
    for p in &pts {
        let n = count(post_types, p);
        lines.push(json!({"kind": "post_type", "name": p, "label": format!("{} post type ({n} items)", title_case(p)), "count": n}));
    }
    for t in v["taxonomies"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
        let n = count(taxonomies, t);
        lines.push(json!({"kind": "taxonomy", "name": t, "label": format!("{} taxonomy ({n} terms)", title_case(t)), "count": n}));
    }
    let mut sc_used: Vec<(String, i64)> = v["shortcodes"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(|s| (s.to_string(), shortcodes(s))).filter(|(_, n)| *n > 0).collect();
    if let Some(k) = k {
        for p in k.shortcodes {
            let n = shortcodes(p);
            if n > 0 && !sc_used.iter().any(|(s, _)| s == p) {
                sc_used.push((p.to_string(), n));
            }
        }
    }
    if !sc_used.is_empty() {
        lines.push(json!({"kind": "shortcodes", "name": "shortcodes", "label": format!("Shortcodes in content: {}", sc_used.iter().take(12).map(|(s, n)| format!("[{s}] ×{n}")).collect::<Vec<_>>().join(", ")), "count": sc_used.iter().map(|x| x.1).sum::<i64>()}));
    }
    if let Some(b) = builder_of(slug) {
        let n = super::builder_count(app, b);
        if n > 0 {
            lines.push(json!({"kind": "builder", "name": b, "label": format!("{} pages ({n})", builder_label(b)), "count": n}));
        }
    }
    let mut options = Vec::new();
    for fw in v["options_frameworks"].as_array().into_iter().flatten() {
        // The theme's own PHP names the option: only an options panel's own name is read, and only
        // for the active theme (or its parent); never core, RustPress or credential options.
        let opt = fw["option"].as_str().unwrap_or("");
        let raw = app.opt(opt);
        let set = !raw.is_empty();
        lines
            .push(json!({"kind": "options", "name": opt, "label": format!("{} options ({opt}){}", fw["framework"].as_str().unwrap_or(""), if set { "" } else { ", not saved" }), "count": set as i64}));
        if set && read_options {
            let values = if option_readable(opt) { super::compact(&super::redact_named(opt, &raw), 8000) } else { json!(super::HIDDEN) };
            options.push(json!({"framework": fw["framework"], "option": opt, "values": values}));
        }
    }
    let req: Vec<String> =
        v["required_plugins"].as_array().into_iter().flatten().map(|p| format!("{}{}", p["name"].as_str().unwrap_or(""), if p["required"] == true { " (required)" } else { "" })).collect();
    if !req.is_empty() {
        lines.push(json!({"kind": "plugins", "name": "tgmpa", "label": format!("Requires plugins: {}", req.join(", ")), "count": req.len()}));
    }
    v["known"] = k.map(|k| json!({"name": k.name, "what": k.what, "coverage": k.coverage, "how": k.how})).unwrap_or(Value::Null);
    v["options_values"] = Value::Array(options);
    v["summary"] = Value::Array(lines);
    v
}

/// Options WordPress itself keeps (credentials, keys, roles, internals): a theme's options panel
/// never has one of these names, so a theme naming one is not read.
const CORE_OPTIONS: &[&str] = &[
    "mailserver_url",
    "mailserver_login",
    "mailserver_pass",
    "mailserver_port",
    "admin_email",
    "new_admin_email",
    "recovery_keys",
    "recovery_mode_email_last_sent",
    "auth_key",
    "auth_salt",
    "secure_auth_key",
    "secure_auth_salt",
    "logged_in_key",
    "logged_in_salt",
    "nonce_key",
    "nonce_salt",
    "user_roles",
    "wp_user_roles",
    "cron",
    "rewrite_rules",
    "active_plugins",
    "active_sitewide_plugins",
    "recently_activated",
    "uninstall_plugins",
    "auto_plugin_theme_update_emails",
    "siteurl",
    "home",
    "blogname",
    "blogdescription",
    "users_can_register",
    "default_role",
    "db_version",
    "initial_db_version",
    "db_upgraded",
    "fresh_site",
    "can_compress_scripts",
    "template",
    "stylesheet",
    "sidebars_widgets",
    "widget_text",
    "theme_switched",
    "finished_splitting_shared_terms",
    "site_icon",
    "wp_page_for_privacy_policy",
    "upload_path",
    "upload_url_path",
    "secret",
    "secret_key",
    "wordpress_api_key",
    "akismet_strictness",
    "https_detection_errors",
    "admin_email_lifespan",
    "WPLANG",
    "permalink_structure",
];

/// Whether a theme-named option may be read (its values still go through `redact_named`).
pub fn option_readable(opt: &str) -> bool {
    let l = opt.trim().to_ascii_lowercase();
    !(l.is_empty()
        || super::denied(&l)
        || l.starts_with("rp_")
        || l.starts_with("_transient")
        || l.starts_with("_site_transient")
        || l.ends_with("_salt")
        || l.ends_with("_key")
        || l.ends_with("user_roles")
        || CORE_OPTIONS.iter().any(|c| c.eq_ignore_ascii_case(&l)))
}

fn title_case(s: &str) -> String {
    let s = s.replace(['_', '-'], " ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The page builder a theme ships with (a read_builder_data builder name).
pub fn builder_of(slug: &str) -> Option<&'static str> {
    let k = known_theme(slug)?;
    Some(match k.name {
        "Avada" => "avada",
        "Enfold" => "enfold",
        "Flatsome" => "flatsome",
        "BeTheme" => "betheme",
        "X / Pro (Cornerstone)" => "cornerstone",
        "Salient" => "salient",
        "Newspaper (tagDiv)" => "newspaper",
        "Impreza" => "impreza",
        "Bricks" => "bricks",
        "Divi" => "divi",
        "Jupiter" | "The7" | "Bridge (Qode)" | "Porto" | "Uncode" => "wpbakery",
        _ => return None,
    })
}

pub fn builder_label(b: &str) -> &'static str {
    match b {
        "avada" => "Fusion Builder",
        "enfold" => "Avia Layout Builder",
        "flatsome" => "UX Builder",
        "betheme" => "Muffin Builder",
        "cornerstone" => "Cornerstone",
        "salient" => "Salient (WPBakery)",
        "newspaper" => "tagDiv Composer",
        "impreza" => "Impreza Live Builder",
        "bricks" => "Bricks",
        "oxygen" => "Oxygen",
        "divi" => "Divi Builder",
        "wpbakery" => "WPBakery",
        "elementor" => "Elementor",
        "beaver" => "Beaver Builder",
        _ => "Page builder",
    }
}
