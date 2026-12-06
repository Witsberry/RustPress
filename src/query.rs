//! WP_Query's `meta_query` and `tax_query`, and WP_Query arguments for plugins.
//!
//! Every value is a bound parameter and every key, operator and type comes from a fixed list, so
//! a query from a plugin (or a visitor's filter form passed through one) can't inject SQL. Numbers
//! are compared as numbers on SQLite, MySQL and PostgreSQL alike (text that isn't a number never
//! matches a numeric comparison instead of failing the query).

use crate::app::App;
use crate::db::{Dialect, Val};
use crate::posts::PostQuery;
use serde_json::{json, Value};

/// `meta_value` as a number in this database's SQL (NULL when it isn't one).
pub fn numeric(dialect: &Dialect, col: &str) -> String {
    match dialect {
        Dialect::Sqlite => format!("(CASE WHEN TRIM({col}) GLOB '*[0-9]*' AND TRIM({col}) NOT GLOB '*[^0-9.eE+-]*' THEN CAST({col} AS REAL) END)"),
        Dialect::Mysql => format!("(CASE WHEN TRIM({col}) REGEXP '^[+-]?[0-9]*[.]?[0-9]+([eE][+-]?[0-9]+)?$' THEN CAST({col} AS DECIMAL(65,10)) END)"),
        Dialect::Postgres => format!("(CASE WHEN TRIM({col}) ~ '^[+-]?[0-9]*[.]?[0-9]+([eE][+-]?[0-9]+)?$' THEN CAST(TRIM({col}) AS DOUBLE PRECISION) END)"),
    }
}

fn is_numeric_type(t: &str) -> bool {
    matches!(t, "NUMERIC" | "SIGNED" | "UNSIGNED" | "DECIMAL" | "INT" | "INTEGER" | "FLOAT")
}

fn bind(v: &Value, numeric: bool) -> Option<Val> {
    if numeric {
        let n = v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))?;
        return Some(Val::Real(n));
    }
    Some(Val::Text(match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => {
            if *b {
                "1".into()
            } else {
                String::new()
            }
        }
        Value::Null => return None,
        other => other.to_string(),
    }))
}

/// The clauses of a group: a JSON list, or an object with "relation" and the clauses as values
/// (what a PHP array with numeric keys becomes).
fn clauses(q: &Value) -> (String, Vec<Value>) {
    let relation = if q["relation"].as_str().is_some_and(|r| r.eq_ignore_ascii_case("or")) { "OR" } else { "AND" };
    let list = match q {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.iter().filter(|(k, _)| k.as_str() != "relation").map(|(_, v)| v.clone()).filter(|v| v.is_object() || v.is_array()).collect(),
        _ => Vec::new(),
    };
    (relation.into(), list)
}

/// SQL for a meta_query (a condition on `p.ID`), or an error naming what is wrong.
pub fn meta_sql(app: &App, q: &Value, depth: usize) -> Result<Option<(String, Vec<Val>)>, String> {
    if depth > 4 {
        return Err("meta_query is nested too deeply".into());
    }
    let (relation, list) = clauses(q);
    let table = app.db.t("postmeta");
    let mut parts = Vec::new();
    let mut args = Vec::new();
    for c in list.iter().take(30) {
        let is_group = c.get("key").is_none() && (c.get("relation").is_some() || c.is_array() || c.as_object().is_some_and(|o| o.values().any(|v| v.is_object())));
        if is_group {
            if let Some((s, a)) = meta_sql(app, c, depth + 1)? {
                parts.push(format!("({s})"));
                args.extend(a);
            }
            continue;
        }
        let key = c["key"].as_str().unwrap_or("");
        let compare = c["compare"].as_str().unwrap_or(if c["value"].is_array() { "IN" } else { "=" }).trim().to_ascii_uppercase();
        let ty = c["type"].as_str().unwrap_or("CHAR").trim().to_ascii_uppercase();
        let num = is_numeric_type(&ty);
        let val_col = if num { numeric(&app.db.dialect, "meta_value") } else { "meta_value".into() };
        if key.is_empty() || key.len() > 190 {
            if !["EXISTS", "NOT EXISTS"].contains(&compare.as_str()) && c.get("value").is_some() && key.is_empty() {
                // A value with no key: any key with that value (WordPress allows it).
            } else {
                return Err("every meta_query clause needs a key".into());
            }
        }
        let key_cond = if key.is_empty() { String::from("1=1") } else { "meta_key=?".into() };
        let key_arg = |a: &mut Vec<Val>| {
            if !key.is_empty() {
                a.push(Val::Text(key.to_string()));
            }
        };
        let sub = |cond: &str| format!("p.ID IN (SELECT post_id FROM {table} WHERE {key_cond} AND {cond})");
        let v = &c["value"];
        let sql = match compare.as_str() {
            "EXISTS" => {
                key_arg(&mut args);
                format!("p.ID IN (SELECT post_id FROM {table} WHERE {key_cond})")
            }
            "NOT EXISTS" => {
                key_arg(&mut args);
                format!("p.ID NOT IN (SELECT post_id FROM {table} WHERE {key_cond})")
            }
            "=" | "!=" | ">" | ">=" | "<" | "<=" => {
                let Some(b) = bind(v, num) else { return Err(format!("meta_query “{key}”: {compare} needs a value{}", if num { " that is a number" } else { "" })) };
                key_arg(&mut args);
                args.push(b);
                let op = if compare == "!=" { "<>" } else { compare.as_str() };
                sub(&format!("{val_col} {op} ?"))
            }
            "LIKE" | "NOT LIKE" => {
                let s = v.as_str().unwrap_or("");
                key_arg(&mut args);
                args.push(Val::Text(format!("%{}%", crate::dbtools::like_escape(s))));
                if compare == "LIKE" {
                    sub("meta_value LIKE ? ESCAPE '!'")
                } else {
                    sub("meta_value NOT LIKE ? ESCAPE '!'")
                }
            }
            "IN" | "NOT IN" => {
                let vals: Vec<Val> = v.as_array().cloned().unwrap_or_else(|| vec![v.clone()]).iter().take(500).filter_map(|x| bind(x, num)).collect();
                if vals.is_empty() {
                    if compare == "IN" {
                        "1=0".into()
                    } else {
                        "1=1".into()
                    }
                } else {
                    key_arg(&mut args);
                    let ph = vals.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                    args.extend(vals);
                    sub(&format!("{val_col} {compare} ({ph})"))
                }
            }
            "BETWEEN" | "NOT BETWEEN" => {
                let pair: Vec<Val> = v.as_array().cloned().unwrap_or_default().iter().take(2).filter_map(|x| bind(x, num)).collect();
                if pair.len() != 2 {
                    return Err(format!("meta_query “{key}”: {compare} needs two values"));
                }
                key_arg(&mut args);
                args.extend(pair);
                sub(&format!("{val_col} {compare} ? AND ?"))
            }
            other => return Err(format!("meta_query “{key}”: compare “{other}” isn't supported (use =, !=, >, >=, <, <=, LIKE, NOT LIKE, IN, NOT IN, BETWEEN, NOT BETWEEN, EXISTS, NOT EXISTS)")),
        };
        parts.push(sql);
    }
    if parts.is_empty() {
        return Ok(None);
    }
    Ok(Some((parts.join(&format!(" {relation} ")), args)))
}

/// SQL for a tax_query: {taxonomy, field: term_id|slug|name, terms, operator: IN|NOT IN|AND|EXISTS|NOT EXISTS, include_children}.
pub fn tax_sql(app: &App, q: &Value, depth: usize) -> Result<Option<(String, Vec<Val>)>, String> {
    if depth > 4 {
        return Err("tax_query is nested too deeply".into());
    }
    let (relation, list) = clauses(q);
    let tr = app.db.t("term_relationships");
    let tt = app.db.t("term_taxonomy");
    let mut parts = Vec::new();
    let mut args = Vec::new();
    for c in list.iter().take(20) {
        if c.get("taxonomy").is_none() {
            if let Some((s, a)) = tax_sql(app, c, depth + 1)? {
                parts.push(format!("({s})"));
                args.extend(a);
            }
            continue;
        }
        let tax = c["taxonomy"].as_str().unwrap_or("");
        if app.registry.read().taxonomy(tax).is_none() {
            return Err(format!("tax_query: there is no taxonomy “{tax}”"));
        }
        let op = c["operator"].as_str().unwrap_or("IN").trim().to_ascii_uppercase();
        if op == "EXISTS" || op == "NOT EXISTS" {
            args.push(Val::Text(tax.to_string()));
            parts.push(format!("p.ID {}IN (SELECT r.object_id FROM {tr} r JOIN {tt} x ON x.term_taxonomy_id=r.term_taxonomy_id WHERE x.taxonomy=?)", if op == "NOT EXISTS" { "NOT " } else { "" }));
            continue;
        }
        let field = c["field"].as_str().unwrap_or("term_id");
        let terms: Vec<Value> = c["terms"].as_array().cloned().unwrap_or_else(|| vec![c["terms"].clone()]);
        let children = c["include_children"] != false && app.registry.read().taxonomy(tax).is_some_and(|t| t.hierarchical);
        // Each requested term as its term_taxonomy ids (with its children for hierarchical ones).
        let mut groups: Vec<Vec<i64>> = Vec::new();
        for t in terms.iter().take(200) {
            let s = t.as_str().map(String::from).unwrap_or_else(|| t.to_string());
            let found = match field {
                "slug" => app.get_term_by("slug", &s, tax),
                "name" => app.get_term_by("name", &s, tax),
                "term_taxonomy_id" => s
                    .parse::<i64>()
                    .ok()
                    .map(|id| app.db.query_i64("SELECT term_id FROM {term_taxonomy} WHERE term_taxonomy_id=?1", &crate::db::params![id]))
                    .filter(|t| *t > 0)
                    .and_then(|t| app.get_term_by("id", &t.to_string(), tax)),
                _ => app.get_term_by("id", &s, tax),
            };
            let Some(term) = found else {
                groups.push(Vec::new());
                continue;
            };
            let mut ids = vec![term.term_taxonomy_id];
            if children {
                let mut frontier = vec![term.term_id];
                for _ in 0..10 {
                    if frontier.is_empty() {
                        break;
                    }
                    let ph = frontier.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
                    let rows = app.db.rows(&format!("SELECT term_taxonomy_id, term_id FROM {tt} WHERE taxonomy=? AND parent IN ({ph})"), &[Val::Text(tax.to_string())]);
                    frontier = rows.iter().map(|r| r.i64(1)).collect();
                    ids.extend(rows.iter().map(|r| r.i64(0)));
                }
            }
            groups.push(ids);
        }
        let in_list = |ids: &[i64]| ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let sql = match op.as_str() {
            "IN" | "NOT IN" => {
                let all: Vec<i64> = groups.iter().flatten().copied().collect();
                match (op.as_str(), all.is_empty()) {
                    ("IN", true) => "1=0".into(),
                    ("NOT IN", true) => "1=1".into(),
                    _ => format!("p.ID {op} (SELECT object_id FROM {tr} WHERE term_taxonomy_id IN ({}))", in_list(&all)),
                }
            }
            "AND" => {
                if groups.iter().any(|g| g.is_empty()) || groups.is_empty() {
                    "1=0".into()
                } else {
                    groups.iter().map(|g| format!("p.ID IN (SELECT object_id FROM {tr} WHERE term_taxonomy_id IN ({}))", in_list(g))).collect::<Vec<_>>().join(" AND ")
                }
            }
            other => return Err(format!("tax_query: operator “{other}” isn't supported (IN, NOT IN, AND, EXISTS, NOT EXISTS)")),
        };
        parts.push(format!("({sql})"));
    }
    if parts.is_empty() {
        return Ok(None);
    }
    Ok(Some((parts.join(&format!(" {relation} ")), args)))
}

/// WP_Query arguments (as a plugin sends them) → a PostQuery. Errors name the bad argument.
pub fn from_wp_args(app: &App, a: &Value) -> Result<PostQuery, String> {
    let list = |v: &Value| -> Vec<String> {
        match v {
            Value::Array(x) => x.iter().filter_map(|s| s.as_str().map(String::from).or_else(|| s.as_i64().map(|n| n.to_string()))).collect(),
            Value::String(s) => s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
            Value::Number(n) => vec![n.to_string()],
            _ => Vec::new(),
        }
    };
    let ids = |v: &Value| list(v).iter().filter_map(|s| s.parse::<i64>().ok()).collect::<Vec<_>>();
    let mut q = PostQuery { per_page: 10, ..Default::default() };
    // Empty means the default (posts, published), as in WordPress: never "everything".
    let types = list(&a["post_type"]);
    if !types.is_empty() {
        q.post_type = types;
    }
    let statuses = list(&a["post_status"]);
    if !statuses.is_empty() {
        q.status = statuses;
    } else if q.post_type.iter().any(|t| t == "attachment" || t == "any") {
        // Media is "inherit" (it follows its post), so WordPress adds it to the default status.
        q.status.push("inherit".into());
    }
    let per = a["posts_per_page"].as_i64().or_else(|| a["numberposts"].as_i64()).or_else(|| a["per_page"].as_i64());
    if let Some(n) = per {
        q.per_page = if n < 0 { -1 } else { n.min(1000) };
    }
    if a["nopaging"] == true {
        q.per_page = -1;
    }
    if q.per_page < 0 {
        // Everything, but never an unbounded result for a plugin.
        q.per_page = 1000;
    }
    q.page = a["paged"].as_i64().or_else(|| a["page"].as_i64()).unwrap_or(1).max(1);
    if let Some(off) = a["offset"].as_i64().filter(|o| *o > 0) {
        q.offset = Some(off);
    }
    q.include = ids(&a["post__in"]);
    if a["p"].as_i64().is_some() {
        q.include = vec![a["p"].as_i64().unwrap_or(0)];
    }
    if a["post__in"].is_array() && q.include.is_empty() {
        q.include = vec![0]; // post__in: [] finds nothing, like WordPress
    }
    q.exclude = ids(&a["post__not_in"]);
    if let Some(n) = a["name"].as_str().or_else(|| a["pagename"].as_str()) {
        q.name = Some(n.rsplit('/').next().unwrap_or(n).to_string());
    }
    if let Some(p) = a["post_parent"].as_i64() {
        q.parent = Some(p);
    }
    if let Some(au) = a["author"].as_i64() {
        q.author = Some(au);
    }
    if let Some(s) = a["s"].as_str() {
        q.search = Some(s.chars().take(200).collect());
    }
    // Simple category/tag arguments become a tax_query.
    let mut tax_extra = Vec::new();
    if let Some(c) = a["cat"].as_i64().or_else(|| a["category__in"].as_i64()) {
        tax_extra.push(json!({"taxonomy": "category", "terms": [c]}));
    }
    if let Some(c) = a["category_name"].as_str() {
        tax_extra.push(json!({"taxonomy": "category", "field": "slug", "terms": list(&json!(c))}));
    }
    if let Some(t) = a["tag"].as_str() {
        tax_extra.push(json!({"taxonomy": "post_tag", "field": "slug", "terms": list(&json!(t))}));
    }
    if a["category__in"].is_array() {
        tax_extra.push(json!({"taxonomy": "category", "terms": a["category__in"]}));
    }
    if a["tag__in"].is_array() {
        tax_extra.push(json!({"taxonomy": "post_tag", "terms": a["tag__in"]}));
    }
    let mut tax = a["tax_query"].clone();
    if !tax_extra.is_empty() {
        let mut all = if tax.is_null() { Vec::new() } else { vec![tax] };
        all.extend(tax_extra);
        tax = Value::Array(all);
    }
    if !tax.is_null() {
        q.tax_sql = tax_sql(app, &tax, 0)?;
    }
    // meta_key/meta_value shorthand and meta_query.
    let mut meta = a["meta_query"].clone();
    if let Some(k) = a["meta_key"].as_str() {
        if !a["meta_value"].is_null() || a["meta_compare"].is_string() {
            let clause = json!({"key": k, "value": a["meta_value"], "compare": a["meta_compare"].as_str().unwrap_or("="), "type": a["meta_type"].as_str().unwrap_or(if a["meta_value_num"].is_null() { "CHAR" } else { "NUMERIC" })});
            meta = if meta.is_null() { json!([clause]) } else { json!([meta, clause]) };
        }
    }
    if !meta.is_null() {
        q.meta_sql = meta_sql(app, &meta, 0)?;
    }
    let order = a["order"].as_str().unwrap_or("DESC");
    q.order = if order.eq_ignore_ascii_case("asc") { "ASC".into() } else { "DESC".into() };
    match a["orderby"].as_str().unwrap_or("date") {
        "meta_value" | "meta_value_num" => {
            let k = a["meta_key"].as_str().ok_or("orderby meta_value needs meta_key")?;
            q.order_meta = Some((k.to_string(), a["orderby"] == "meta_value_num"));
        }
        "post__in" => q.orderby = "post__in".into(),
        o => q.orderby = o.trim_start_matches("post_").to_string(),
    }
    Ok(q)
}

/// A post as plugins get it from a query.
pub fn post_json(app: &App, p: &crate::posts::Post, meta_keys: &[String], with_content: bool) -> Value {
    let mut v = json!({
        "id": p.id, "type": p.post_type, "status": p.status, "slug": p.name,
        "title": app.the_title(p), "excerpt": crate::util::strip_tags(&app.the_excerpt(p)),
        "date": crate::util::rest_date(&p.date), "modified": crate::util::rest_date(&p.modified),
        "author": p.author, "parent": p.parent, "menu_order": p.menu_order,
        "url": app.permalink(p), "featured_media": app.featured_image(p.id).map(|a| a.id).unwrap_or(0),
        "protected": !p.password.is_empty(),
    });
    if with_content && p.password.is_empty() {
        v["content"] = json!(p.content);
    }
    if !meta_keys.is_empty() {
        let mut m = serde_json::Map::new();
        for k in meta_keys.iter().take(50) {
            m.insert(k.clone(), json!(app.post_meta(p.id, k)));
        }
        v["meta"] = Value::Object(m);
    }
    v
}
