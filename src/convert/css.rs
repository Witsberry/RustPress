//! theme.json → CSS: presets as custom properties and helper classes, global styles,
//! element styles and per-block styles.

use serde_json::{Map, Value};

/// `var:preset|color|base` → `var(--wp--preset--color--base)`.
pub fn value(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    if let Some(rest) = s.strip_prefix("var:") {
        return Some(format!("var(--wp--{})", rest.replace('|', "--")));
    }
    if s.contains("{") || s.contains("}") || s.contains(';') {
        return None;
    }
    Some(s)
}

fn kebab(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn sides(prop: &str, v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(o) => {
            for side in ["top", "right", "bottom", "left"] {
                if let Some(x) = o.get(side).and_then(value) {
                    out.push((format!("{prop}-{side}"), x));
                }
            }
        }
        other => {
            if let Some(x) = value(other) {
                out.push((prop.to_string(), x));
            }
        }
    }
}

/// CSS declarations for a theme.json style object (color, typography, spacing, border…).
pub fn declarations(style: &Value) -> Vec<(String, String)> {
    let mut d = Vec::new();
    let c = &style["color"];
    if let Some(x) = c.get("text").and_then(value) {
        d.push(("color".into(), x));
    }
    if let Some(x) = c.get("background").and_then(value) {
        d.push(("background-color".into(), x));
    }
    if let Some(x) = c.get("gradient").and_then(value) {
        d.push(("background".into(), x));
    }
    if let Some(t) = style["typography"].as_object() {
        for (k, v) in t {
            if let Some(x) = value(v) {
                d.push((kebab(k), x));
            }
        }
    }
    if let Some(sp) = style["spacing"].as_object() {
        if let Some(p) = sp.get("padding") {
            sides("padding", p, &mut d);
        }
        if let Some(m) = sp.get("margin") {
            sides("margin", m, &mut d);
        }
    }
    if let Some(b) = style["border"].as_object() {
        for (k, v) in b {
            match k.as_str() {
                "radius" => match v {
                    Value::Object(o) => {
                        for (corner, val) in o {
                            if let Some(x) = value(val) {
                                d.push((format!("border-{}-radius", kebab(corner)), x));
                            }
                        }
                    }
                    other => {
                        if let Some(x) = value(other) {
                            d.push(("border-radius".into(), x));
                        }
                    }
                },
                "top" | "right" | "bottom" | "left" => {
                    for (kk, vv) in v.as_object().into_iter().flatten() {
                        if let Some(x) = value(vv) {
                            d.push((format!("border-{k}-{kk}"), x));
                        }
                    }
                }
                _ => {
                    if let Some(x) = value(v) {
                        d.push((format!("border-{k}"), x));
                    }
                }
            }
        }
    }
    if let Some(x) = style.get("shadow").and_then(value) {
        d.push(("box-shadow".into(), x));
    }
    if let Some(x) = style.pointer("/dimensions/minHeight").and_then(value) {
        d.push(("min-height".into(), x));
    }
    if let Some(o) = style["outline"].as_object() {
        for (k, v) in o {
            if let Some(x) = value(v) {
                d.push((format!("outline-{}", kebab(k)), x));
            }
        }
    }
    d
}

fn rule(sel: &str, decls: &[(String, String)]) -> String {
    if decls.is_empty() {
        return String::new();
    }
    format!("{sel}{{{}}}\n", decls.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(";"))
}

/// Fluid font size: clamp between min and max over a 320–1600px viewport.
fn fluid(size: &Value) -> Option<String> {
    let base = size["size"].as_str()?.to_string();
    let Some(f) = size["fluid"].as_object() else { return Some(base) };
    let (Some(min), Some(max)) = (f.get("min").and_then(|x| x.as_str()), f.get("max").and_then(|x| x.as_str())) else { return Some(base) };
    let px = |s: &str| -> Option<f64> {
        if let Some(n) = s.strip_suffix("rem").or_else(|| s.strip_suffix("em")) {
            n.parse::<f64>().ok().map(|x| x * 16.0)
        } else {
            s.strip_suffix("px")?.parse::<f64>().ok()
        }
    };
    match (px(min), px(max)) {
        (Some(a), Some(b)) if b > a => {
            let slope = (b - a) / (1600.0 - 320.0) * 100.0;
            let intercept = a - slope * 3.2;
            Some(format!("clamp({min}, {:.4}rem + {:.4}vw, {max})", intercept / 16.0, slope))
        }
        _ => Some(base),
    }
}

/// Selectors for core blocks (most are `.wp-block-<name>`).
fn block_selector(name: &str) -> String {
    let short = name.strip_prefix("core/").unwrap_or(name);
    match short {
        "paragraph" => "p".into(),
        "heading" => "h1,h2,h3,h4,h5,h6".into(),
        "list" => "ul,ol".into(),
        "button" => ".wp-block-button .wp-block-button__link".into(),
        "image" => ".wp-block-image img".into(),
        "navigation" => ".wp-block-navigation".into(),
        _ => format!(".wp-block-{}", short.replace('/', "-")),
    }
}

fn element_selector(el: &str) -> Option<&'static str> {
    Some(match el {
        "link" => "a:where(:not(.wp-element-button))",
        "heading" => "h1,h2,h3,h4,h5,h6",
        "h1" => "h1",
        "h2" => "h2",
        "h3" => "h3",
        "h4" => "h4",
        "h5" => "h5",
        "h6" => "h6",
        "button" => ".wp-element-button,.wp-block-button__link",
        "caption" => ".wp-element-caption,figcaption",
        "cite" => "cite",
        _ => return None,
    })
}

/// `:where()` keeps theme.json styles low in specificity, so classes and inline styles win.
fn wrap(sel: &str) -> String {
    format!(":root :where({sel})")
}

fn elements(scope: &str, els: &Map<String, Value>, css: &mut String) {
    for (el, style) in els {
        let Some(base) = element_selector(el) else { continue };
        let sel = if scope.is_empty() { base.to_string() } else { base.split(',').map(|b| format!("{scope} {b}")).collect::<Vec<_>>().join(",") };
        css.push_str(&rule(&wrap(&sel), &declarations(style)));
        for pseudo in [":hover", ":focus", ":active", ":visited"] {
            if let Some(ps) = style.get(pseudo) {
                let psel = sel.split(',').map(|s| format!("{s}{pseudo}")).collect::<Vec<_>>().join(",");
                css.push_str(&rule(&wrap(&psel), &declarations(ps)));
            }
        }
    }
}

/// The full stylesheet for a theme.json.
pub fn theme_json_css(tj: &Value) -> String {
    let s = &tj["settings"];
    let mut vars: Vec<(String, String)> = Vec::new();
    let mut classes = String::new();
    for p in s.pointer("/color/palette").and_then(|x| x.as_array()).into_iter().flatten() {
        let (Some(slug), Some(color)) = (p["slug"].as_str(), p["color"].as_str()) else { continue };
        vars.push((format!("--wp--preset--color--{slug}"), color.into()));
        classes.push_str(&format!(".has-{slug}-color{{color:var(--wp--preset--color--{slug}) !important}}.has-{slug}-background-color{{background-color:var(--wp--preset--color--{slug}) !important}}.has-{slug}-border-color{{border-color:var(--wp--preset--color--{slug}) !important}}\n"));
    }
    for g in s.pointer("/color/gradients").and_then(|x| x.as_array()).into_iter().flatten() {
        let (Some(slug), Some(gr)) = (g["slug"].as_str(), g["gradient"].as_str()) else { continue };
        vars.push((format!("--wp--preset--gradient--{slug}"), gr.into()));
        classes.push_str(&format!(".has-{slug}-gradient-background{{background:var(--wp--preset--gradient--{slug}) !important}}\n"));
    }
    for f in s.pointer("/typography/fontSizes").and_then(|x| x.as_array()).into_iter().flatten() {
        let Some(slug) = f["slug"].as_str() else { continue };
        if let Some(v) = fluid(f) {
            vars.push((format!("--wp--preset--font-size--{slug}"), v));
            classes.push_str(&format!(".has-{slug}-font-size{{font-size:var(--wp--preset--font-size--{slug}) !important}}\n"));
        }
    }
    let mut faces = String::new();
    for f in s.pointer("/typography/fontFamilies").and_then(|x| x.as_array()).into_iter().flatten() {
        let (Some(slug), Some(fam)) = (f["slug"].as_str(), f["fontFamily"].as_str()) else { continue };
        vars.push((format!("--wp--preset--font-family--{slug}"), fam.into()));
        classes.push_str(&format!(".has-{slug}-font-family{{font-family:var(--wp--preset--font-family--{slug}) !important}}\n"));
        for face in f["fontFace"].as_array().into_iter().flatten() {
            let srcs: Vec<String> = match &face["src"] {
                Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                Value::String(x) => vec![x.clone()],
                _ => vec![],
            };
            let srcs: Vec<String> = srcs
                .iter()
                .map(|u| {
                    let u = u.strip_prefix("file:./").unwrap_or(u);
                    let fmt = if u.ends_with(".woff2") {
                        " format(\"woff2\")"
                    } else if u.ends_with(".woff") {
                        " format(\"woff\")"
                    } else if u.ends_with(".ttf") {
                        " format(\"truetype\")"
                    } else {
                        ""
                    };
                    format!("url(\"{u}\"){fmt}")
                })
                .collect();
            if srcs.is_empty() {
                continue;
            }
            faces.push_str(&format!(
                "@font-face{{font-family:{};src:{};font-weight:{};font-style:{};font-display:swap}}\n",
                face["fontFamily"].as_str().unwrap_or(fam),
                srcs.join(","),
                face["fontWeight"].as_str().map(String::from).or_else(|| face["fontWeight"].as_i64().map(|n| n.to_string())).unwrap_or_else(|| "400".into()),
                face["fontStyle"].as_str().unwrap_or("normal")
            ));
        }
    }
    let spacing = s.pointer("/spacing/spacingSizes").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    if spacing.is_empty() {
        // The default spacing scale (20–80).
        let mut v = 0.44f64;
        for slug in ["20", "30", "40", "50", "60", "70", "80"] {
            vars.push((format!("--wp--preset--spacing--{slug}"), format!("{:.2}rem", v)));
            v *= 1.5;
        }
    }
    for sz in &spacing {
        if let (Some(slug), Some(v)) = (sz["slug"].as_str(), sz["size"].as_str()) {
            vars.push((format!("--wp--preset--spacing--{slug}"), v.into()));
        }
    }
    for sh in s.pointer("/shadow/presets").and_then(|x| x.as_array()).into_iter().flatten() {
        if let (Some(slug), Some(v)) = (sh["slug"].as_str(), sh["shadow"].as_str()) {
            vars.push((format!("--wp--preset--shadow--{slug}"), v.into()));
        }
    }
    fn custom(prefix: &str, v: &Value, vars: &mut Vec<(String, String)>) {
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    custom(&format!("{prefix}--{}", kebab(k)), x, vars);
                }
            }
            other => {
                if let Some(x) = value(other) {
                    vars.push((prefix.to_string(), x));
                }
            }
        }
    }
    custom("--wp--custom", &s["custom"], &mut vars);
    let content = s.pointer("/layout/contentSize").and_then(|x| x.as_str()).unwrap_or("650px");
    let wide = s.pointer("/layout/wideSize").and_then(|x| x.as_str()).unwrap_or("1200px");
    vars.push(("--wp--style--global--content-size".into(), content.into()));
    vars.push(("--wp--style--global--wide-size".into(), wide.into()));
    let st = &tj["styles"];
    let gap = st.pointer("/spacing/blockGap").and_then(value).unwrap_or_else(|| "24px".into());
    vars.push(("--wp--style--block-gap".into(), gap));
    if let Some(p) = st.pointer("/spacing/padding").and_then(|x| x.as_object()) {
        for side in ["top", "right", "bottom", "left"] {
            if let Some(x) = p.get(side).and_then(value) {
                vars.push((format!("--wp--style--root--padding-{side}"), x));
            }
        }
    }

    let mut css = String::new();
    css.push_str(&faces);
    css.push_str(&format!(":root{{{}}}\n", vars.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(";")));
    // Body styles (without padding: root padding goes to the global-padding helpers).
    let mut body = declarations(st);
    body.retain(|(k, _)| !k.starts_with("padding"));
    css.push_str(&rule("body", &body));
    let root_pad = s["useRootPaddingAwareAlignments"].as_bool().unwrap_or(false);
    if root_pad {
        css.push_str(".has-global-padding{padding-right:var(--wp--style--root--padding-right);padding-left:var(--wp--style--root--padding-left)}\n.has-global-padding :where(:not(.alignfull.is-layout-flow)>.has-global-padding:not(.wp-block-block,.alignfull)){padding-right:0;padding-left:0}\n.has-global-padding :where(:not(.alignfull.is-layout-flow)>.has-global-padding:not(.wp-block-block,.alignfull))>.alignfull{margin-left:0;margin-right:0}\n.has-global-padding>.alignfull:where(:not(.has-global-padding):not(.is-layout-flex):not(.is-layout-grid))>:where(.wp-block,[class*=\"wp-block-\"]){padding-right:0;padding-left:0}\n.has-global-padding>.alignfull{margin-right:calc(var(--wp--style--root--padding-right) * -1);margin-left:calc(var(--wp--style--root--padding-left) * -1)}\n");
    } else {
        css.push_str(".wp-site-blocks{padding-right:var(--wp--style--root--padding-right);padding-left:var(--wp--style--root--padding-left)}\n");
    }
    css.push_str(".wp-site-blocks{padding-top:var(--wp--style--root--padding-top);padding-bottom:var(--wp--style--root--padding-bottom)}\n");
    if let Some(els) = st["elements"].as_object() {
        elements("", els, &mut css);
    }
    for (name, bs) in st["blocks"].as_object().into_iter().flatten() {
        let sel = block_selector(name);
        css.push_str(&rule(&wrap(&sel), &declarations(bs)));
        if let Some(g) = bs.pointer("/spacing/blockGap").and_then(value) {
            css.push_str(&format!("{sel}{{gap:{g};--wp--style--block-gap:{g}}}\n"));
        }
        if let Some(els) = bs["elements"].as_object() {
            elements(&sel.split(',').next().unwrap_or(""), els, &mut css);
        }
        for (var, vs) in bs["variations"].as_object().into_iter().flatten() {
            let short = name.strip_prefix("core/").unwrap_or(name);
            let vsel = if short == "button" { format!(".wp-block-button.is-style-{var} .wp-block-button__link") } else { format!(".wp-block-{short}.is-style-{var}") };
            css.push_str(&rule(&wrap(&vsel), &declarations(vs)));
            if let Some(extra) = vs["css"].as_str() {
                css.push_str(&scoped_css(&vsel, extra));
            }
        }
        if let Some(extra) = bs["css"].as_str() {
            css.push_str(&scoped_css(&sel, extra));
        }
    }
    if let Some(extra) = st["css"].as_str() {
        css.push_str(extra);
        css.push('\n');
    }
    css.push_str(&classes);
    css
}

/// Custom CSS from theme.json: `&` is the block; plain declarations apply to it.
fn scoped_css(sel: &str, extra: &str) -> String {
    let extra = extra.trim();
    if extra.contains('{') {
        if extra.contains('&') {
            return format!("{}\n", extra.replace('&', sel));
        }
        // Nested rules relative to the block.
        let mut out = String::new();
        for part in extra.split('}') {
            if let Some((s, d)) = part.split_once('{') {
                let s = s.trim();
                if !s.is_empty() {
                    out.push_str(&format!("{sel} {s}{{{d}}}\n"));
                }
            }
        }
        out
    } else {
        format!("{sel}{{{extra}}}\n")
    }
}

/// Styles core blocks need, as WordPress's block library provides them: minified, as pages get it.
pub const CORE_BLOCKS: &str = include_str!("../min/core-blocks.css");
/// The same, readable: what a converted theme's style.css carries (people edit that file).
pub const CORE_BLOCKS_SOURCE: &str = include_str!("core-blocks.css");

#[cfg(test)]
mod tests {
    #[test]
    fn presets() {
        let tj = serde_json::json!({"settings": {"color": {"palette": [{"slug": "base", "color": "#fff"}]}, "typography": {"fontSizes": [{"slug": "large", "size": "1.38rem", "fluid": {"min": "1.125rem", "max": "1.375rem"}}]}},
            "styles": {"color": {"background": "var:preset|color|base"}, "elements": {"link": {"color": {"text": "red"}}}}});
        let css = super::theme_json_css(&tj);
        assert!(css.contains("--wp--preset--color--base:#fff"));
        assert!(css.contains("body{background-color:var(--wp--preset--color--base)}"));
        assert!(css.contains("clamp(1.125rem"));
        assert!(css.contains("a:where(:not(.wp-element-button))"));
    }
}
