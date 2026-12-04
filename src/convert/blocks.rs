//! Block templates (WordPress block-theme markup) → RustPress templates (MiniJinja).
//!
//! Static blocks keep their saved HTML (with the layout classes WordPress adds when rendering);
//! dynamic blocks (site title, navigation, query loops, post fields, comments…) become template
//! code over the RustPress context.

use crate::blocks::{parse_blocks, Block};
use crate::util::{esc_attr, esc_html};
use serde_json::Value;
use std::collections::HashMap;

pub struct Ctx {
    /// Per-container CSS (layout sizes, gaps, link colours), appended to the stylesheet.
    pub css: String,
    pub counter: usize,
    pub notes: Vec<String>,
    pub patterns: HashMap<String, String>,
    pub part_areas: HashMap<String, String>,
    /// Template-part slugs that exist.
    pub parts: Vec<String>,
    /// The list a query loop iterates (`loop_posts` for the main query).
    query: Vec<String>,
    depth: usize,
}

impl Ctx {
    pub fn new(patterns: HashMap<String, String>, part_areas: HashMap<String, String>, parts: Vec<String>) -> Ctx {
        Ctx { css: String::new(), counter: 0, notes: Vec::new(), patterns, part_areas, parts, query: Vec::new(), depth: 0 }
    }
    fn note(&mut self, n: String) {
        if !self.notes.contains(&n) {
            self.notes.push(n);
        }
    }
    fn class(&mut self) -> String {
        self.counter += 1;
        format!("rp-c{}", self.counter)
    }
}

/// Literal text: wrapped so template syntax inside it is printed, not run.
fn lit(s: &str) -> String {
    if s.contains("{{") || s.contains("{%") || s.contains("{#") {
        format!("{{% raw %}}{s}{{% endraw %}}")
    } else {
        s.to_string()
    }
}

pub fn convert(markup: &str, cx: &mut Ctx) -> String {
    let blocks = parse_blocks(markup);
    blocks.iter().map(|b| render(b, cx)).collect()
}

fn a<'a>(b: &'a Block, k: &str) -> &'a Value {
    &b.attrs[k]
}

fn s(b: &Block, k: &str) -> String {
    b.attrs[k].as_str().unwrap_or("").to_string()
}

/// Classes and inline style that block supports produce for dynamic blocks.
fn wrapper(b: &Block, base: &str, cx: &mut Ctx) -> (String, String) {
    let mut classes = vec![base.to_string()];
    if let Some(c) = b.attrs["className"].as_str() {
        classes.push(c.to_string());
    }
    if let Some(al) = b.attrs["align"].as_str() {
        classes.push(format!("align{al}"));
    }
    if let Some(t) = b.attrs["textAlign"].as_str() {
        classes.push(format!("has-text-align-{t}"));
    }
    if let Some(f) = b.attrs["fontSize"].as_str() {
        classes.push(format!("has-{f}-font-size"));
    }
    if let Some(f) = b.attrs["fontFamily"].as_str() {
        classes.push(format!("has-{f}-font-family"));
    }
    if let Some(c) = b.attrs["textColor"].as_str() {
        classes.push(format!("has-text-color has-{c}-color"));
    }
    if let Some(c) = b.attrs["backgroundColor"].as_str() {
        classes.push(format!("has-background has-{c}-background-color"));
    }
    let decls = super::css::declarations(&b.attrs["style"]);
    let style = decls.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(";");
    let (lc, _) = layout(b, cx, false);
    classes.extend(lc);
    (classes.join(" "), style)
}

fn attrs_str(class: &str, style: &str) -> String {
    let mut o = format!(" class=\"{}\"", esc_attr(class.trim()));
    if !style.is_empty() {
        o.push_str(&format!(" style=\"{}\"", esc_attr(style)));
    }
    o
}

/// Layout classes (and per-container CSS) WordPress adds when it renders a block.
fn layout(b: &Block, cx: &mut Ctx, default_flow: bool) -> (Vec<String>, bool) {
    let name = b.name.as_deref().unwrap_or("");
    let l = &b.attrs["layout"];
    let default = match name {
        "core/columns" | "core/buttons" | "core/social-links" | "core/navigation" | "core/gallery" => "flex",
        "core/group" | "core/column" | "core/post-content" | "core/cover" | "core/query" | "core/comments" | "core/template-part" => "flow",
        _ if default_flow => "flow",
        _ => return (vec![], false),
    };
    let ty = l["type"].as_str().unwrap_or(if l["inherit"].as_bool() == Some(true) { "constrained" } else { default });
    let ty = if ty == "default" { "flow" } else { ty };
    let mut classes = vec![format!("is-layout-{ty}")];
    let mut rules: Vec<String> = Vec::new();
    let gap = b.attrs.pointer("/style/spacing/blockGap").and_then(|g| match g {
        Value::Object(o) => o.get("top").or(o.get("left")).and_then(super::css::value),
        other => super::css::value(other),
    });
    match ty {
        "constrained" => {
            if super::is_root_padding() {
                classes.push("has-global-padding".into());
            }
            let cs = l["contentSize"].as_str();
            let ws = l["wideSize"].as_str();
            if cs.is_some() || ws.is_some() {
                let c = cx.class();
                classes.push(c.clone());
                if let Some(cs) = cs {
                    rules.push(format!(".{c}>:where(:not(.alignleft):not(.alignright):not(.alignfull)){{max-width:{cs};margin-left:auto !important;margin-right:auto !important}}"));
                }
                if let Some(ws) = ws {
                    rules.push(format!(".{c}>.alignwide{{max-width:{ws}}}"));
                }
            }
            match l["justifyContent"].as_str() {
                Some("left") => classes.push("rp-justify-left".into()),
                Some("right") => classes.push("rp-justify-right".into()),
                _ => {}
            }
        }
        "flex" => {
            if l["orientation"] == "vertical" {
                classes.push("is-vertical".into());
            }
            if l["flexWrap"] == "nowrap" {
                classes.push("is-nowrap".into());
            }
            let jc = match l["justifyContent"].as_str() {
                Some("left") => Some("flex-start"),
                Some("right") => Some("flex-end"),
                Some("center") => Some("center"),
                Some("space-between") => Some("space-between"),
                Some("stretch") => Some("stretch"),
                _ => None,
            };
            let va = match l["verticalAlignment"].as_str() {
                Some("top") => Some("flex-start"),
                Some("center") => Some("center"),
                Some("bottom") => Some("flex-end"),
                Some("stretch") => Some("stretch"),
                Some("space-between") => Some("space-between"),
                _ => None,
            };
            if jc.is_some() || va.is_some() {
                let c = cx.class();
                classes.push(c.clone());
                let vertical = l["orientation"] == "vertical";
                let mut d = Vec::new();
                if let Some(j) = jc {
                    d.push(format!("{}:{j}", if vertical { "align-items" } else { "justify-content" }));
                }
                if let Some(v) = va {
                    d.push(format!("{}:{v}", if vertical { "justify-content" } else { "align-items" }));
                }
                rules.push(format!(".{c}{{{}}}", d.join(";")));
            }
        }
        "grid" => {
            let c = cx.class();
            classes.push(c.clone());
            if let Some(n) = l["columnCount"].as_u64() {
                rules.push(format!(".{c}{{grid-template-columns:repeat({n},minmax(0,1fr))}}"));
            } else {
                let w = l["minimumColumnWidth"].as_str().unwrap_or("12rem");
                rules.push(format!(".{c}{{grid-template-columns:repeat(auto-fill,minmax(min({w},100%),1fr))}}"));
            }
        }
        _ => {}
    }
    if let Some(g) = gap {
        let c = cx.class();
        classes.push(c.clone());
        rules.push(format!(".{c}{{gap:{g};--wp--style--block-gap:{g}}}.{c}>*+*{{margin-block-start:{g}}}"));
    }
    if let Some(link) = b.attrs.pointer("/style/elements/link/color/text").and_then(super::css::value) {
        let c = cx.class();
        classes.push(c.clone());
        rules.push(format!(".{c} a:where(:not(.wp-element-button)){{color:{link}}}"));
    }
    if b.attrs.pointer("/style/position/type").and_then(|v| v.as_str()) == Some("sticky") {
        classes.push("is-position-sticky".into());
    }
    for r in rules {
        cx.css.push_str(&r);
        cx.css.push('\n');
    }
    (classes, true)
}

/// Add classes to the first tag of saved HTML.
fn inject(html: &str, classes: &[String]) -> String {
    if classes.is_empty() {
        return html.to_string();
    }
    let Some(start) = html.find('<') else { return html.to_string() };
    let Some(end) = html[start..].find('>').map(|e| start + e) else { return html.to_string() };
    let tag = &html[start..end];
    let add = classes.join(" ");
    let new_tag = if let Some(ci) = tag.find("class=\"") {
        format!("{}class=\"{} {}", &tag[..ci], add, &tag[ci + 7..])
    } else {
        let name_end = tag.find(|c: char| c.is_whitespace()).unwrap_or(tag.len());
        format!("{} class=\"{}\"{}", &tag[..name_end], add, &tag[name_end..])
    };
    format!("{}{}{}", &html[..start], new_tag, &html[end..])
}

/// A block with saved HTML: its pieces, with inner blocks rendered in place.
fn render_static(b: &Block, cx: &mut Ctx) -> String {
    let (classes, _) = layout(b, cx, false);
    cx.depth += 1;
    let mut out = String::new();
    let mut inner = b.inner_blocks.iter();
    let mut first = true;
    for piece in &b.inner_content {
        match piece {
            Some(t) => {
                let t = if first && b.name.as_deref() != Some("core/cover") { inject(t, &classes) } else { t.clone() };
                first = false;
                out.push_str(&lit(&t));
            }
            None => {
                if let Some(ib) = inner.next() {
                    out.push_str(&render(ib, cx));
                }
            }
        }
    }
    cx.depth -= 1;
    if b.name.as_deref() == Some("core/cover") && !classes.is_empty() {
        out = out.replacen("wp-block-cover__inner-container", &format!("wp-block-cover__inner-container {}", classes.join(" ")), 1);
    }
    out
}

fn children(b: &Block, cx: &mut Ctx) -> String {
    cx.depth += 1;
    let out = b.inner_blocks.iter().map(|ib| render(ib, cx)).collect();
    cx.depth -= 1;
    out
}

fn level_tag(b: &Block, default: u64) -> String {
    match b.attrs["level"].as_u64().unwrap_or(default) {
        0 => "p".into(),
        n => format!("h{}", n.min(6)),
    }
}

fn src(cx: &Ctx) -> String {
    cx.query.last().cloned().unwrap_or_else(|| "loop_posts".into())
}

pub fn render(b: &Block, cx: &mut Ctx) -> String {
    let Some(name) = b.name.clone() else { return lit(&b.inner_html) };
    let out = match name.as_str() {
        "core/template-part" => {
            let slug = s(b, "slug");
            let area = cx.part_areas.get(&slug).cloned().unwrap_or_default();
            let tag = b.attrs["tagName"].as_str().map(String::from).unwrap_or_else(|| match area.as_str() {
                "header" => "header".into(),
                "footer" => "footer".into(),
                _ => "div".into(),
            });
            let tag = if tag.chars().all(|c| c.is_ascii_alphanumeric()) { tag } else { "div".into() };
            if !cx.parts.contains(&slug) {
                cx.note(format!("Template part “{slug}” is missing; left out."));
                return String::new();
            }
            let (class, style) = wrapper(b, "wp-block-template-part", cx);
            format!("<{tag}{}>{{% include \"parts/{slug}.html\" %}}</{tag}>", attrs_str(&class, &style))
        }
        "core/pattern" => {
            let slug = s(b, "slug");
            match cx.patterns.get(&slug).cloned() {
                Some(m) if cx.depth < 12 => {
                    cx.depth += 1;
                    let r = convert(&m, cx);
                    cx.depth -= 1;
                    r
                }
                _ => {
                    cx.note(format!("Pattern “{slug}” was not found; left out."));
                    String::new()
                }
            }
        }
        "core/block" => {
            cx.note("Synced patterns (reusable blocks) are stored in the database, not the theme; left out.".into());
            String::new()
        }
        "core/site-title" => {
            let tag = level_tag(b, 1);
            let (class, style) = wrapper(b, "wp-block-site-title", cx);
            let inner = if b.attrs["isLink"] == Value::Bool(false) { "{{ site.name }}".to_string() } else { "<a href=\"{{ site.home }}\" rel=\"home\">{{ site.name }}</a>".to_string() };
            format!("<{tag}{}>{inner}</{tag}>", attrs_str(&class, &style))
        }
        "core/site-tagline" => {
            let (class, style) = wrapper(b, "wp-block-site-tagline", cx);
            format!("{{% if site.description %}}<p{}>{{{{ site.description }}}}</p>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/site-logo" => String::new(),
        "core/navigation" => {
            let (class, style) = wrapper(b, "wp-block-navigation is-layout-flex", cx);
            let links: Vec<&Block> = b.inner_blocks.iter().filter(|x| matches!(x.name.as_deref(), Some("core/navigation-link" | "core/navigation-submenu" | "core/home-link"))).collect();
            let items = if links.is_empty() {
                "{% for item in nav %}<li class=\"wp-block-navigation-item{% if item.current %} current-menu-item{% endif %}\"><a class=\"wp-block-navigation-item__content\" href=\"{{ item.url }}\"{% if item.current %} aria-current=\"page\"{% endif %}>{{ item.title }}</a></li>{% endfor %}".to_string()
            } else {
                links.iter().map(|l| nav_link(l)).collect()
            };
            format!("<nav{} aria-label=\"{}\"><ul class=\"wp-block-navigation__container\">{items}</ul></nav>", attrs_str(&class, &style), esc_attr(b.attrs["ariaLabel"].as_str().unwrap_or("Navigation")))
        }
        "core/navigation-link" | "core/navigation-submenu" | "core/home-link" => format!("<ul class=\"wp-block-navigation__container\">{}</ul>", nav_link(b)),
        "core/page-list" => "{% for item in nav %}<li class=\"wp-block-pages-list__item\"><a href=\"{{ item.url }}\">{{ item.title }}</a></li>{% endfor %}".into(),
        "core/query" => {
            let q = &b.attrs["query"];
            let list = if q["inherit"].as_bool().unwrap_or(false) {
                "loop_posts".to_string()
            } else {
                let off = q["offset"].as_u64().unwrap_or(0);
                let per = q["perPage"].as_u64().unwrap_or(10);
                if q["postType"].as_str().is_some_and(|t| t != "post") {
                    cx.note(format!("A query for “{}” items shows recent posts instead.", q["postType"].as_str().unwrap_or("")));
                }
                format!("latest_posts[{off}:{}]", off + per)
            };
            cx.query.push(list);
            let tag = b.attrs["tagName"].as_str().filter(|t| t.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("div").to_string();
            let (class, style) = wrapper(b, "wp-block-query", cx);
            let inner = if b.inner_content.iter().any(|x| x.is_some()) { render_static_inner(b, cx) } else { children(b, cx) };
            cx.query.pop();
            format!("<{tag}{}>{inner}</{tag}>", attrs_str(&class, &style))
        }
        "core/post-template" => {
            let (class, style) = wrapper(b, "wp-block-post-template", cx);
            let list = src(cx);
            let inner = children(b, cx);
            format!("<ul{}>{{% for post in {list} %}}<li class=\"wp-block-post post-{{{{ post.id }}}} type-{{{{ post.type }}}}\">{inner}</li>{{% endfor %}}</ul>", attrs_str(&class, &style))
        }
        "core/query-no-results" => format!("{{% if not {} %}}{}{{% endif %}}", src(cx), children(b, cx)),
        "core/query-pagination" => {
            let (class, style) = wrapper(b, "wp-block-query-pagination", cx);
            let mut prev = "Previous Page".to_string();
            let mut next = "Next Page".to_string();
            for ib in &b.inner_blocks {
                match ib.name.as_deref() {
                    Some("core/query-pagination-previous") => prev = ib.attrs["label"].as_str().map(String::from).unwrap_or(prev),
                    Some("core/query-pagination-next") => next = ib.attrs["label"].as_str().map(String::from).unwrap_or(next),
                    _ => {}
                }
            }
            format!(
                "{{% if pagination and pagination.total > 1 %}}<nav{} aria-label=\"Pagination\">{{% if pagination.prev %}}<a class=\"wp-block-query-pagination-previous\" href=\"{{{{ pagination.prev }}}}\">{}</a>{{% endif %}}<div class=\"wp-block-query-pagination-numbers\"><span class=\"page-numbers current\">{{{{ pagination.current }}}}</span> / {{{{ pagination.total }}}}</div>{{% if pagination.next %}}<a class=\"wp-block-query-pagination-next\" href=\"{{{{ pagination.next }}}}\">{}</a>{{% endif %}}</nav>{{% endif %}}",
                attrs_str(&class, &style),
                esc_html(&prev),
                esc_html(&next)
            )
        }
        "core/query-title" => {
            let tag = level_tag(b, 1);
            let (class, style) = wrapper(b, "wp-block-query-title", cx);
            format!("{{% if is.search %}}<{tag}{a}>Search results for: “{{{{ search_query }}}}”</{tag}>{{% elif archive %}}<{tag}{a}>{{{{ archive.title|safe }}}}</{tag}>{{% endif %}}", a = attrs_str(&class, &style))
        }
        "core/term-description" => {
            let (class, style) = wrapper(b, "wp-block-term-description", cx);
            format!("{{% if archive and archive.description %}}<div{}>{{{{ archive.description|safe }}}}</div>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/post-title" => {
            let tag = level_tag(b, 2);
            let (class, style) = wrapper(b, "wp-block-post-title", cx);
            let inner = if b.attrs["isLink"].as_bool().unwrap_or(false) { "<a href=\"{{ post.url }}\">{{ post.title|safe }}</a>" } else { "{{ post.title|safe }}" };
            format!("{{% if post %}}<{tag}{}>{inner}</{tag}>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/post-content" => {
            let (mut class, style) = wrapper(b, "entry-content wp-block-post-content", cx);
            if !class.contains("is-layout-") {
                class.push_str(" is-layout-constrained");
            }
            format!("{{% if post %}}<div{}>{{% if post.password_required %}}<form action=\"{{{{ post.password_action }}}}\" class=\"post-password-form\" method=\"post\"><p>This content is password protected. To view it please enter your password below:</p><p><label>Password: <input name=\"post_password\" type=\"password\" size=\"20\"></label> <button type=\"submit\">Enter</button></p></form>{{% else %}}{{{{ (post.content or post.excerpt)|safe }}}}{{% endif %}}</div>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/post-excerpt" => {
            let (class, style) = wrapper(b, "wp-block-post-excerpt", cx);
            let more = b.attrs["moreText"].as_str().map(|m| format!("<p class=\"wp-block-post-excerpt__more-text\"><a class=\"wp-block-post-excerpt__more-link\" href=\"{{{{ post.url }}}}\">{}</a></p>", esc_html(m))).unwrap_or_default();
            format!("{{% if post %}}<div{}><div class=\"wp-block-post-excerpt__excerpt\">{{{{ post.excerpt|safe }}}}</div>{more}</div>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/post-date" => {
            let (class, style) = wrapper(b, "wp-block-post-date", cx);
            let field = if b.attrs["displayType"] == "modified" { "post.modified|date(\"F j, Y\")" } else { "post.date" };
            let inner = if b.attrs["isLink"].as_bool().unwrap_or(false) { format!("<a href=\"{{{{ post.url }}}}\">{{{{ {field} }}}}</a>") } else { format!("{{{{ {field} }}}}") };
            format!("{{% if post %}}<div{}><time datetime=\"{{{{ post.date_iso }}}}\">{inner}</time></div>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/post-author" | "core/post-author-name" => {
            let (class, style) = wrapper(b, &format!("wp-block-{}", name.trim_start_matches("core/")), cx);
            let by = b.attrs["byline"].as_str().map(|x| format!("<p class=\"wp-block-post-author__byline\">{}</p>", esc_html(x))).unwrap_or_default();
            format!("{{% if post %}}<div{}>{by}<a href=\"{{{{ post.author.url }}}}\">{{{{ post.author.name }}}}</a></div>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/post-featured-image" => {
            let (class, style) = wrapper(b, "wp-block-post-featured-image", cx);
            let mut img_style = Vec::new();
            if let Some(r) = b.attrs["aspectRatio"].as_str() {
                img_style.push(format!("aspect-ratio:{r}"));
            }
            if let Some(h) = b.attrs["height"].as_str() {
                img_style.push(format!("height:{h}"));
            }
            img_style.push(format!("object-fit:{}", b.attrs["scale"].as_str().unwrap_or("cover")));
            img_style.push("width:100%".into());
            let img = format!("<img src=\"{{{{ post.featured_image.url }}}}\" alt=\"{{{{ post.featured_image.alt }}}}\"{{% if post.featured_image.srcset %}} srcset=\"{{{{ post.featured_image.srcset }}}}\" sizes=\"{{{{ post.featured_image.sizes }}}}\"{{% endif %}} style=\"{}\" loading=\"lazy\" decoding=\"async\">", esc_attr(&img_style.join(";")));
            let inner = if b.attrs["isLink"].as_bool().unwrap_or(false) { format!("<a href=\"{{{{ post.url }}}}\">{img}</a>") } else { img };
            format!("{{% if post and post.featured_image %}}<figure{}>{inner}</figure>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/post-terms" => {
            let field = match b.attrs["term"].as_str() {
                Some("post_tag") => "tags",
                Some("category") | None => "categories",
                Some(other) => {
                    cx.note(format!("Terms of the custom taxonomy “{other}” are left out."));
                    return String::new();
                }
            };
            let (class, style) = wrapper(b, &format!("wp-block-post-terms taxonomy-{}", if field == "tags" { "post_tag" } else { "category" }), cx);
            let sep = esc_html(b.attrs["separator"].as_str().unwrap_or(", "));
            let prefix = b.attrs["prefix"].as_str().map(|p| format!("<span class=\"wp-block-post-terms__prefix\">{}</span>", esc_html(p))).unwrap_or_default();
            format!("{{% if post and post.{field} %}}<div{}>{prefix}{{% for t in post.{field} %}}<a href=\"{{{{ t.url }}}}\" rel=\"tag\">{{{{ t.name }}}}</a>{{% if not loop.last %}}<span class=\"wp-block-post-terms__separator\">{sep}</span>{{% endif %}}{{% endfor %}}</div>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/post-navigation-link" => {
            let prev = b.attrs["type"].as_str() != Some("next");
            let key = if prev { "prev" } else { "next" };
            let (class, style) = wrapper(b, &format!("wp-block-post-navigation-link post-navigation-link-{}", if prev { "previous" } else { "next" }), cx);
            let label = b.attrs["label"].as_str().map(|l| format!("{} ", esc_html(l))).unwrap_or_default();
            format!("{{% if post_nav and post_nav.{key} %}}<div{}>{label}<a href=\"{{{{ post_nav.{key}.url }}}}\" rel=\"{key}\">{{{{ post_nav.{key}.title|safe }}}}</a></div>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/read-more" => {
            let (class, style) = wrapper(b, "wp-block-read-more", cx);
            format!("<a{} href=\"{{{{ post.url }}}}\">{}</a>", attrs_str(&class, &style), esc_html(b.attrs["content"].as_str().unwrap_or("Read more")))
        }
        "core/comments" | "core/post-comments" | "core/post-comments-form" | "core/comments-query-loop" => {
            let (class, style) = wrapper(b, "wp-block-comments", cx);
            format!("{{% if comments %}}<div{}>{{% include \"parts/rp-comments.html\" %}}</div>{{% endif %}}", attrs_str(&class, &style))
        }
        "core/search" => {
            let (class, style) = wrapper(b, "wp-block-search", cx);
            let label = b.attrs["label"].as_str().unwrap_or("Search");
            let show_label = b.attrs["showLabel"].as_bool().unwrap_or(true);
            format!(
                "<form role=\"search\" method=\"get\" action=\"{{{{ site.home }}}}\"{}>{}<div class=\"wp-block-search__inside-wrapper\"><input class=\"wp-block-search__input\" type=\"search\" name=\"s\" value=\"{{{{ search_query }}}}\" placeholder=\"{}\" required><button class=\"wp-block-search__button wp-element-button\" type=\"submit\">{}</button></div></form>",
                attrs_str(&class, &style),
                if show_label { format!("<label class=\"wp-block-search__label\">{}</label>", esc_html(label)) } else { String::new() },
                esc_attr(b.attrs["placeholder"].as_str().unwrap_or("")),
                esc_html(b.attrs["buttonText"].as_str().unwrap_or("Search"))
            )
        }
        "core/latest-posts" => "<ul class=\"wp-block-latest-posts__list wp-block-latest-posts\">{% for r in latest_posts[:5] %}<li><a class=\"wp-block-latest-posts__post-title\" href=\"{{ r.url }}\">{{ r.title|safe }}</a></li>{% endfor %}</ul>".into(),
        "core/categories" => "{% if sidebar and sidebar.categories %}<ul class=\"wp-block-categories-list wp-block-categories\">{% for c in sidebar.categories %}<li class=\"cat-item\"><a href=\"{{ c.url }}\">{{ c.name }}</a></li>{% endfor %}</ul>{% endif %}".into(),
        "core/archives" => "{% if sidebar and sidebar.archives %}<ul class=\"wp-block-archives-list wp-block-archives\">{% for a in sidebar.archives %}<li><a href=\"{{ a.url }}\">{{ a.label }}</a></li>{% endfor %}</ul>{% endif %}".into(),
        "core/latest-comments" => "{% if sidebar and sidebar.recent_comments %}<ol class=\"wp-block-latest-comments\">{% for c in sidebar.recent_comments %}<li class=\"wp-block-latest-comments__comment\">{{ c.author }} on <a href=\"{{ c.url }}\">{{ c.post_title|safe }}</a></li>{% endfor %}</ol>{% endif %}".into(),
        "core/social-link" => {
            let service = s(b, "service");
            let label = b.attrs["label"].as_str().map(String::from).unwrap_or_else(|| {
                let mut c = service.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            });
            format!("<li class=\"wp-social-link wp-social-link-{s} wp-block-social-link\"><a href=\"{}\" class=\"wp-block-social-link-anchor\"><span class=\"wp-block-social-link-label\">{}</span></a></li>", esc_attr(b.attrs["url"].as_str().unwrap_or("#")), esc_html(&label), s = esc_attr(&service))
        }
        "core/loginout" | "core/avatar" | "core/post-author-biography" | "core/comments-title" | "core/comment-template" | "core/footnotes" | "core/query-total" | "core/post-comments-count" | "core/post-comments-link" => {
            if name == "core/avatar" || name == "core/loginout" {
                String::new()
            } else {
                cx.note(format!("The block {name} is not supported yet; left out."));
                String::new()
            }
        }
        _ => {
            if b.inner_content.iter().any(|x| x.as_ref().is_some_and(|t| t.contains('<'))) || !b.inner_blocks.is_empty() {
                render_static(b, cx)
            } else {
                if !b.inner_html.trim().is_empty() {
                    return lit(&b.inner_html);
                }
                cx.note(format!("The dynamic block {name} is not supported; left out."));
                String::new()
            }
        }
    };
    let _ = a;
    out
}

/// A query block that has its own wrapper HTML saved: keep it, render children inside.
fn render_static_inner(b: &Block, cx: &mut Ctx) -> String {
    let mut out = String::new();
    let mut inner = b.inner_blocks.iter();
    cx.depth += 1;
    for (i, piece) in b.inner_content.iter().enumerate() {
        match piece {
            Some(t) => {
                // The outer wrapper is produced by the query block itself.
                let t = if i == 0 { t.split_once('>').map(|(_, r)| r.to_string()).unwrap_or_default() } else { t.clone() };
                let t = if i + 1 == b.inner_content.len() { t.rsplit_once("</").map(|(l, _)| l.to_string()).unwrap_or(t) } else { t };
                out.push_str(&lit(&t));
            }
            None => {
                if let Some(ib) = inner.next() {
                    out.push_str(&render(ib, cx));
                }
            }
        }
    }
    cx.depth -= 1;
    out
}

fn nav_link(b: &Block) -> String {
    match b.name.as_deref() {
        Some("core/home-link") => format!(
            "<li class=\"wp-block-navigation-item wp-block-home-link\"><a class=\"wp-block-navigation-item__content\" href=\"{{{{ site.home }}}}\">{}</a></li>",
            esc_html(b.attrs["label"].as_str().unwrap_or("Home"))
        ),
        Some("core/navigation-submenu") => {
            let kids: String = b.inner_blocks.iter().map(nav_link).collect();
            format!("<li class=\"wp-block-navigation-item has-child wp-block-navigation-submenu\"><a class=\"wp-block-navigation-item__content\" href=\"{}\">{}</a><ul class=\"wp-block-navigation__submenu-container\">{kids}</ul></li>", esc_attr(&nav_url(b)), esc_html(b.attrs["label"].as_str().unwrap_or("")))
        }
        _ => format!(
            "<li class=\"wp-block-navigation-item\"><a class=\"wp-block-navigation-item__content\" href=\"{}\">{}</a></li>",
            esc_attr(&nav_url(b)),
            esc_html(&crate::util::strip_tags(b.attrs["label"].as_str().unwrap_or("")))
        ),
    }
}

fn nav_url(b: &Block) -> String {
    let u = b.attrs["url"].as_str().unwrap_or("#");
    if u.starts_with("http") || u.starts_with('/') || u.starts_with('#') || u.starts_with("mailto:") {
        u.to_string()
    } else {
        "#".into()
    }
}
