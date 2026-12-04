//! Outline SVG icons for the admin (24×24 grid, drawn with `currentColor` so they follow
//! the text colour of the menu, buttons and links they sit in).

fn paths(name: &str) -> &'static str {
    match name {
        "home" => r#"<path d="M3 11l9-7 9 7"/><path d="M5 10v10h14V10"/><path d="M10 20v-6h4v6"/>"#,
        "refresh" => r#"<path d="M20 11a8 8 0 0 0-14.9-3.9L4 9"/><path d="M4 4v5h5"/><path d="M4 13a8 8 0 0 0 14.9 3.9L20 15"/><path d="M20 20v-5h-5"/>"#,
        "dashboard" => r#"<path d="M4 16a8 8 0 1 1 16 0"/><path d="M12 16l4-5"/><circle cx="12" cy="16" r="1.5"/>"#,
        "post" | "edit" => r#"<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="M13 7l4 4"/>"#,
        "media" | "image" => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="9" cy="10" r="2"/><path d="M21 17l-5-5-9 8"/>"#,
        "page" | "file" => r#"<path d="M6 3h8l4 4v14H6z"/><path d="M14 3v4h4"/><path d="M9 12h6M9 16h6"/>"#,
        "folder" => r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
        "comments" => r#"<path d="M4 5h16v11H9l-5 4z"/><path d="M8 9h8M8 12h5"/>"#,
        "appearance" => {
            r#"<path d="M12 3a9 9 0 1 0 0 18c1.4 0 2-.9 2-1.9 0-1.2-1-1.6-1-2.6 0-1 .8-1.5 1.8-1.5H17a4 4 0 0 0 4-4c0-4.4-4-8-9-8z"/><circle cx="7.5" cy="11" r="1"/><circle cx="10.5" cy="7" r="1"/><circle cx="15.5" cy="7.5" r="1"/>"#
        }
        "plugins" => r#"<path d="M9 3v5M15 3v5"/><path d="M6 8h12v3a6 6 0 0 1-12 0z"/><path d="M12 17v4"/>"#,
        "users" | "user" => r#"<circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/>"#,
        "tools" => r#"<path d="M15 4a5 5 0 0 0-5 6.5L4 16.5 7.5 20l6-6A5 5 0 0 0 20 9l-3 3-3-1-1-3z"/>"#,
        "settings" => r#"<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>"#,
        "ai" => r#"<path d="M12 3l1.8 4.7L18.5 9.5l-4.7 1.8L12 16l-1.8-4.7L5.5 9.5l4.7-1.8z"/><path d="M18 15l.8 2.2L21 18l-2.2.8L18 21l-.8-2.2L15 18l2.2-.8z"/>"#,
        "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
        "pencil" => r#"<path d="M4 20h4L19 9l-4-4L4 16v4z"/><path d="M13.5 6.5l4 4"/>"#,
        "search" => r#"<circle cx="11" cy="11" r="6.5"/><path d="M20 20l-4.2-4.2"/>"#,
        "menu" => r#"<path d="M4 6h16M4 12h16M4 18h16"/>"#,
        "right" => r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#,
        "left" => r#"<path d="M19 12H5M11 6l-6 6 6 6"/>"#,
        "up" => r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#,
        "down" => r#"<path d="M12 5v14M6 13l6 6 6-6"/>"#,
        "close" => r#"<path d="M6 6l12 12M18 6L6 18"/>"#,
        "paragraph" => r#"<path d="M13 4v16M17 4v16M19 4h-9a4 4 0 0 0 0 8h3"/>"#,
        "heading" => r#"<path d="M6 4v16M18 4v16M6 12h12"/>"#,
        "list" => r#"<path d="M9 6h11M9 12h11M9 18h11"/><circle cx="4.5" cy="6" r="1"/><circle cx="4.5" cy="12" r="1"/><circle cx="4.5" cy="18" r="1"/>"#,
        "quote" => r#"<path d="M6 7h4v4c0 3-2 5-4 6M14 7h4v4c0 3-2 5-4 6"/>"#,
        "code" => r#"<path d="M8 8l-4 4 4 4M16 8l4 4-4 4M14 5l-4 14"/>"#,
        "shortcode" => r#"<path d="M8 4H5v16h3M16 4h3v16h-3"/>"#,
        "separator" => r#"<path d="M4 12h16"/><path d="M8 7h8M8 17h8" opacity=".4"/>"#,
        "html" => r#"<path d="M7 8l-4 4 4 4M17 8l4 4-4 4"/><path d="M10 12h4"/>"#,
        "clock" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#,
        "logout" => r#"<path d="M14 4h5v16h-5"/><path d="M10 8l-4 4 4 4M6 12h10"/>"#,
        _ => r#"<circle cx="12" cy="12" r="8"/>"#,
    }
}

/// The icon's name if the admin has it (plugin menus and blocks name one).
pub fn known(name: &str) -> Option<&'static str> {
    const NAMES: &[&str] = &[
        "home",
        "dashboard",
        "post",
        "edit",
        "media",
        "image",
        "page",
        "file",
        "folder",
        "comments",
        "appearance",
        "plugins",
        "users",
        "user",
        "tools",
        "settings",
        "ai",
        "plus",
        "pencil",
        "search",
        "menu",
        "list",
        "quote",
        "code",
        "shortcode",
        "html",
        "clock",
    ];
    NAMES.iter().find(|n| **n == name).copied()
}

/// WordPress dashicons names (without `dashicons-`) and their closest Lucide icon, so plugins
/// ported from WordPress keep a meaningful menu icon.
const DASHICONS: &[(&str, &str)] = &[
    ("cart", "shopping-cart"),
    ("products", "package"),
    ("store", "store"),
    ("money", "banknote"),
    ("money-alt", "banknote"),
    ("calendar", "calendar"),
    ("calendar-alt", "calendar-days"),
    ("email", "mail"),
    ("email-alt", "mail"),
    ("email-alt2", "mail"),
    ("admin-users", "users"),
    ("groups", "users"),
    ("businessman", "user"),
    ("businessperson", "user"),
    ("id", "id-card"),
    ("admin-settings", "settings"),
    ("admin-generic", "settings"),
    ("admin-tools", "wrench"),
    ("admin-network", "network"),
    ("chart-bar", "chart-bar"),
    ("chart-line", "chart-line"),
    ("chart-pie", "chart-pie"),
    ("chart-area", "chart-area"),
    ("analytics", "chart-line"),
    ("format-gallery", "images"),
    ("format-image", "image"),
    ("format-video", "video"),
    ("format-audio", "music"),
    ("format-chat", "messages-square"),
    ("video-alt3", "video"),
    ("playlist-audio", "list-music"),
    ("microphone", "mic"),
    ("camera", "camera"),
    ("images-alt2", "images"),
    ("location", "map-pin"),
    ("location-alt", "map"),
    ("admin-site", "globe"),
    ("admin-site-alt3", "globe"),
    ("translation", "languages"),
    ("lock", "lock"),
    ("shield", "shield"),
    ("shield-alt", "shield-check"),
    ("superhero", "shield"),
    ("privacy", "shield"),
    ("book", "book"),
    ("book-alt", "book-open"),
    ("welcome-learn-more", "graduation-cap"),
    ("awards", "award"),
    ("star-filled", "star"),
    ("heart", "heart"),
    ("tickets", "ticket"),
    ("tickets-alt", "ticket"),
    ("tag", "tag"),
    ("category", "folder-tree"),
    ("feedback", "message-square"),
    ("testimonial", "quote"),
    ("megaphone", "megaphone"),
    ("bell", "bell"),
    ("share", "share-2"),
    ("download", "download"),
    ("upload", "upload"),
    ("database", "database"),
    ("cloud", "cloud"),
    ("backup", "archive-restore"),
    ("portfolio", "briefcase"),
    ("building", "building-2"),
    ("clipboard", "clipboard"),
    ("forms", "clipboard-list"),
    ("list-view", "list"),
    ("food", "utensils"),
    ("car", "car"),
    ("airplane", "plane"),
    ("palmtree", "tree-palm"),
    ("pets", "paw-print"),
    ("games", "gamepad-2"),
    ("screenoptions", "layout-grid"),
    ("layout", "layout-dashboard"),
    ("art", "palette"),
    ("admin-customizer", "paintbrush"),
    ("search", "search"),
    ("rss", "rss"),
    ("twitter", "twitter"),
    ("facebook", "facebook"),
    ("instagram", "instagram"),
    ("youtube", "youtube"),
];

/// A menu icon name as given by a plugin (`dashicons-cart`, `cart`, `lucide:shopping-cart`,
/// `shopping-cart`) as the admin or Lucide icon to draw; None when neither has it.
pub fn resolve(name: &str) -> Option<String> {
    let n = name.trim().to_ascii_lowercase();
    let n = n.strip_prefix("lucide:").or_else(|| n.strip_prefix("dashicons-")).unwrap_or(&n).to_string();
    if n.is_empty() {
        return None;
    }
    if let Some(k) = known(&n) {
        return Some(k.to_string());
    }
    let lucide = DASHICONS.iter().find(|(d, _)| *d == n).map(|(_, l)| l.to_string()).unwrap_or(n);
    crate::graphics::icon_svg(&lucide, 20, 1.8, "").map(|_| format!("lucide:{lucide}"))
}

/// A menu icon by name (admin set first, then Lucide), falling back to `fallback`.
pub fn menu_svg(name: &str, size: u32, fallback: &str) -> String {
    match resolve(name) {
        Some(r) => match r.strip_prefix("lucide:") {
            Some(l) => crate::graphics::icon_svg(l, size, 1.8, "").map(|s| s.replacen("class=\"icon ", "class=\"icon-svg icon ", 1)).unwrap_or_else(|| svg(fallback, size)),
            None => svg(&r, size),
        },
        None => svg(fallback, size),
    }
}

/// An inline SVG icon of `size` pixels.
pub fn svg(name: &str, size: u32) -> String {
    format!(
        "<svg class=\"icon-svg\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\" focusable=\"false\">{}</svg>",
        paths(name)
    )
}

/// The icons the editor's script uses, as a JSON object.
pub fn editor_json() -> String {
    let m: serde_json::Map<String, serde_json::Value> = ["up", "down", "close", "left", "right"].iter().map(|n| (n.to_string(), serde_json::Value::String(svg(n, 16)))).collect();
    serde_json::Value::Object(m).to_string().replace("</", "<\\/")
}

#[cfg(test)]
mod tests {
    #[test]
    fn dashicons_map_to_real_icons() {
        let missing: Vec<&str> = super::DASHICONS.iter().filter(|(_, l)| crate::graphics::icon_svg(l, 20, 1.8, "").is_none()).map(|(_, l)| *l).collect();
        assert!(missing.is_empty(), "not in the Lucide set: {missing:?}");
        assert_eq!(super::resolve("dashicons-cart").as_deref(), Some("lucide:shopping-cart"));
        assert_eq!(super::resolve("settings").as_deref(), Some("settings"));
        assert_eq!(super::resolve("calendar-days").as_deref(), Some("lucide:calendar-days"));
        assert!(super::resolve("no-such-icon-xyz").is_none());
    }
}
