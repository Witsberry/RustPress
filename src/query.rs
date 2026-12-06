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

/// A WP_Query number: PHP takes "10" the same as 10 (forms and query strings send strings).
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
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
        // No value and no compare: only the key is checked, as WordPress does (a named clause
        // that exists to sort by).
        let compare = c["compare"]
            .as_str()
            .unwrap_or(if c["value"].is_array() {
                "IN"
            } else if c.get("value").is_none_or(|v| v.is_null()) {
                "EXISTS"
            } else {
                "="
            })
            .trim()
            .to_ascii_uppercase();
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
    let per = int(&a["posts_per_page"]).or_else(|| int(&a["numberposts"])).or_else(|| int(&a["per_page"]));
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
    q.page = int(&a["paged"]).filter(|p| *p > 0).or_else(|| int(&a["page"])).unwrap_or(1).max(1);
    if let Some(off) = int(&a["offset"]).filter(|o| *o > 0) {
        q.offset = Some(off);
    }
    q.include = ids(&a["post__in"]);
    if let Some(p) = int(&a["p"]).filter(|p| *p > 0) {
        q.include = vec![p];
    }
    if a["post__in"].is_array() && q.include.is_empty() {
        q.include = vec![0]; // post__in: [] finds nothing, like WordPress
    }
    q.exclude = ids(&a["post__not_in"]);
    if let Some(n) = a["name"].as_str().or_else(|| a["pagename"].as_str()) {
        q.name = Some(n.rsplit('/').next().unwrap_or(n).to_string());
    }
    if let Some(p) = int(&a["post_parent"]) {
        q.parent = Some(p);
    }
    if let Some(au) = a["author"].as_i64().or_else(|| a["author"].as_str().and_then(|s| s.trim().parse().ok())).filter(|a| *a > 0) {
        q.author = Some(au);
    }
    if let Some(s) = a["s"].as_str() {
        q.search = Some(s.chars().take(200).collect());
    }
    // Simple category/tag arguments become a tax_query.
    let mut tax_extra = Vec::new();
    // cat: 5, or "1,2,-3" (negative: not in that category).
    let cats: Vec<i64> = list(&a["cat"]).iter().filter_map(|s| s.parse().ok()).chain(a["category__in"].as_i64()).collect();
    let (cat_in, cat_out): (Vec<i64>, Vec<i64>) = cats.into_iter().partition(|c| *c > 0);
    if !cat_in.is_empty() {
        tax_extra.push(json!({"taxonomy": "category", "terms": cat_in}));
    }
    if !cat_out.is_empty() {
        tax_extra.push(json!({"taxonomy": "category", "terms": cat_out.iter().map(|c| -c).collect::<Vec<_>>(), "operator": "NOT IN"}));
    }
    for (arg, taxonomy, op, field) in [
        ("category__not_in", "category", "NOT IN", "term_id"),
        ("category__and", "category", "AND", "term_id"),
        ("tag__not_in", "post_tag", "NOT IN", "term_id"),
        ("tag__and", "post_tag", "AND", "term_id"),
        ("tag_slug__in", "post_tag", "IN", "slug"),
        ("tag_slug__and", "post_tag", "AND", "slug"),
    ] {
        // An empty list is ignored, as in WordPress. category__* never takes child categories in.
        if a[arg].as_array().is_some_and(|v| !v.is_empty()) {
            tax_extra.push(json!({"taxonomy": taxonomy, "terms": a[arg], "operator": op, "field": field, "include_children": taxonomy != "category"}));
        }
    }
    if let Some(t) = a["tag_id"].as_i64() {
        tax_extra.push(json!({"taxonomy": "post_tag", "terms": [t]}));
    }
    if let Some(c) = a["category_name"].as_str() {
        tax_extra.push(json!({"taxonomy": "category", "field": "slug", "terms": list(&json!(c))}));
    }
    if let Some(t) = a["tag"].as_str() {
        tax_extra.push(json!({"taxonomy": "post_tag", "field": "slug", "terms": list(&json!(t))}));
    }
    if a["category__in"].as_array().is_some_and(|v| !v.is_empty()) {
        tax_extra.push(json!({"taxonomy": "category", "terms": a["category__in"], "include_children": false}));
    }
    if a["tag__in"].as_array().is_some_and(|v| !v.is_empty()) {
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
        } else if !k.is_empty() {
            // meta_key alone (often for orderby meta_value) finds only posts that have the key,
            // as WordPress's join on it does.
            let clause = json!({"key": k, "compare": "EXISTS"});
            meta = if meta.is_null() { json!([clause]) } else { json!([meta, clause]) };
        }
    }
    if !meta.is_null() {
        q.meta_sql = meta_sql(app, &meta, 0)?;
    }
    let order = a["order"].as_str().unwrap_or("DESC");
    q.order = if order.eq_ignore_ascii_case("asc") { "ASC".into() } else { "DESC".into() };
    q.order_parts = order_parts(a, &q.order, &meta)?;
    match a["orderby"].as_str().unwrap_or("date") {
        _ if !q.order_parts.is_empty() => {}
        "meta_value" | "meta_value_num" => {
            let k = a["meta_key"].as_str().ok_or("orderby meta_value needs meta_key")?;
            q.order_meta = Some((k.to_string(), a["orderby"] == "meta_value_num"));
        }
        "post__in" => q.orderby = "post__in".into(),
        o => q.orderby = o.trim_start_matches("post_").to_string(),
    }
    // How date_query reads week and weekday parts: the database's own date functions and the
    // site's first day of the week (WordPress's start_of_week, as its _wp_mysql_week: Sunday
    // and Monday weeks as MySQL counts them; Tuesday to Saturday, the date moved back to
    // make that day a Sunday, then counted in Sunday weeks).
    let sow = app.option("start_of_week").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(1);
    let dates = DateSql { dialect: app.db.dialect, sunday_weeks: sow != 1, shift: if (2..=6).contains(&sow) { sow - 1 } else { 0 } };
    q.extra_sql = extra_conditions(a, &dates)?;
    Ok(q)
}

/// The columns WP_Query orders by (without their `post_` prefix).
const ORDER_KEYS: &[&str] = &["date", "title", "modified", "menu_order", "ID", "id", "name", "slug", "comment_count", "author", "parent", "type", "rand", "post__in", "none", "relevance"];

/// orderby as a list: "menu_order title" or {"price_clause": "ASC", "title": "DESC"}, naming
/// columns, meta_value / meta_value_num (with meta_key) or a named meta_query clause. Empty: a
/// single orderby, handled as before.
fn order_parts(a: &Value, default_order: &str, meta: &Value) -> Result<Vec<crate::posts::OrderPart>, String> {
    let pairs: Vec<(String, String)> = match &a["orderby"] {
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or(default_order).to_string())).collect(),
        Value::String(s) if s.trim().contains(' ') || named_clause(meta, s.trim()).is_some() => s.split_whitespace().map(|k| (k.to_string(), default_order.to_string())).collect(),
        _ => return Ok(Vec::new()),
    };
    let mut out = Vec::new();
    for (key, dir) in pairs.into_iter().take(10) {
        let desc = !dir.eq_ignore_ascii_case("asc");
        let key = key.trim_start_matches("post_").to_string();
        let meta_part = if key == "meta_value" || key == "meta_value_num" {
            let k = a["meta_key"].as_str().ok_or("orderby meta_value needs meta_key")?;
            Some((k.to_string(), key == "meta_value_num" || a["meta_type"].as_str().is_some_and(|t| is_numeric_type(&t.to_ascii_uppercase()))))
        } else {
            named_clause(meta, &key)
        };
        if meta_part.is_none() && !ORDER_KEYS.contains(&key.as_str()) {
            return Err(format!("orderby “{key}” isn't supported: a column (date, title, menu_order, ID…), meta_value, meta_value_num or a named meta_query clause"));
        }
        if key == "none" || key == "relevance" {
            continue;
        }
        out.push(crate::posts::OrderPart { by: key, meta: meta_part, desc });
    }
    Ok(out)
}

/// A named meta_query clause ('price_clause' => array( 'key' => '_price', 'type' => 'NUMERIC' )):
/// its key and whether it compares as a number. Looks one level of nesting deep too.
fn named_clause(meta: &Value, name: &str) -> Option<(String, bool)> {
    let o = meta.as_object()?;
    if let Some(c) = o.get(name).filter(|c| c["key"].is_string()) {
        let t = c["type"].as_str().unwrap_or("CHAR").to_ascii_uppercase();
        return Some((c["key"].as_str()?.to_string(), is_numeric_type(&t)));
    }
    o.values().filter(|v| v.is_object()).find_map(|v| named_clause(v, name))
}

/// WP_Query arguments beyond types, statuses, terms and meta: date_query, author__in,
/// author__not_in, post_parent__in, post_parent__not_in, post_name__in, post_mime_type,
/// has_password, menu_order, year/monthnum/day. Values are bound; columns come from a fixed list.
fn extra_conditions(a: &Value, dates: &DateSql) -> Result<Vec<(String, Vec<Val>)>, String> {
    let ids = |v: &Value| -> Vec<i64> {
        match v {
            Value::Array(x) => x.iter().filter_map(|i| i.as_i64().or_else(|| i.as_str().and_then(|s| s.trim().parse().ok()))).collect(),
            Value::String(s) => s.split(',').filter_map(|x| x.trim().parse().ok()).collect(),
            Value::Number(n) => n.as_i64().into_iter().collect(),
            _ => Vec::new(),
        }
    };
    let in_list = |v: &[i64]| if v.is_empty() { "0".to_string() } else { v.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",") };
    let mut out: Vec<(String, Vec<Val>)> = Vec::new();
    // author: "1,2,-3" (negative: not by), author__in, author__not_in.
    let authors = ids(&a["author"]);
    let mut author_in: Vec<i64> = ids(&a["author__in"]);
    let mut author_out: Vec<i64> = ids(&a["author__not_in"]);
    if authors.len() > 1 || authors.iter().any(|i| *i < 0) {
        author_in.extend(authors.iter().filter(|i| **i > 0));
        author_out.extend(authors.iter().filter(|i| **i < 0).map(|i| -i));
    }
    // Empty lists are ignored, as in WordPress (post__in: [] is the exception: nothing).
    if !author_in.is_empty() {
        out.push((format!("p.post_author IN ({})", in_list(&author_in)), vec![]));
    }
    if !author_out.is_empty() {
        out.push((format!("p.post_author NOT IN ({})", in_list(&author_out)), vec![]));
    }
    let parents_in = ids(&a["post_parent__in"]);
    if !parents_in.is_empty() {
        out.push((format!("p.post_parent IN ({})", in_list(&parents_in)), vec![]));
    }
    let parents_out = ids(&a["post_parent__not_in"]);
    if !parents_out.is_empty() {
        out.push((format!("p.post_parent NOT IN ({})", in_list(&parents_out)), vec![]));
    }
    if let Some(names) = a["post_name__in"].as_array() {
        let names: Vec<Val> = names.iter().filter_map(|n| n.as_str()).take(200).map(|n| Val::Text(n.to_string())).collect();
        if !names.is_empty() {
            out.push((format!("p.post_name IN ({})", vec!["?"; names.len()].join(",")), names));
        }
    }
    if let Some(m) = a["post_mime_type"].as_str().filter(|m| !m.is_empty()) {
        // "image" or "image/png": a type, or a type and subtype.
        let m: String = m.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '+' | '.')).collect();
        out.push(if m.contains('/') { ("p.post_mime_type = ?".into(), vec![Val::Text(m)]) } else { ("p.post_mime_type LIKE ?".into(), vec![Val::Text(format!("{m}/%"))]) });
    }
    match &a["has_password"] {
        Value::Bool(true) => out.push(("p.post_password <> ''".into(), vec![])),
        Value::Bool(false) => out.push(("p.post_password = ''".into(), vec![])),
        _ => {}
    }
    if let Some(n) = int(&a["menu_order"]) {
        out.push(("p.menu_order = ?".into(), vec![Val::Int(n)]));
    }
    // year / monthnum / day / m (YYYYMMDD) on the post date.
    let num = |k: &str| a[k].as_i64().or_else(|| a[k].as_str().and_then(|s| s.parse().ok()));
    let mut date = json!({});
    let m_arg = a["m"].as_str().map(String::from).or_else(|| a["m"].as_i64().map(|n| n.to_string())).unwrap_or_default();
    if let Some(m) = Some(m_arg.as_str()).filter(|m| !m.is_empty()) {
        if let Some(y) = m.get(0..4).and_then(|y| y.parse::<i64>().ok()) {
            date["year"] = json!(y);
        }
        if let Some(mo) = m.get(4..6).and_then(|x| x.parse::<i64>().ok()) {
            date["month"] = json!(mo);
        }
        if let Some(d) = m.get(6..8).and_then(|x| x.parse::<i64>().ok()) {
            date["day"] = json!(d);
        }
    }
    for (k, to) in [("year", "year"), ("monthnum", "month"), ("day", "day")] {
        // WordPress ignores 0 ("any year"), as from an empty archive form.
        if let Some(n) = num(k).filter(|n| *n > 0) {
            date[to] = json!(n);
        }
    }
    // Week and time parts count from 0, so 0 is a value here (WordPress checks `'' !==`).
    for (k, to) in [("w", "week"), ("hour", "hour"), ("minute", "minute"), ("second", "second")] {
        if let Some(n) = num(k) {
            date[to] = json!(n);
        }
    }
    if date.as_object().is_some_and(|o| !o.is_empty()) {
        if let Some(c) = date_sql(&date, 0, dates)? {
            out.push(c);
        }
    }
    if !a["date_query"].is_null() {
        if let Some(c) = date_sql(&a["date_query"], 0, dates)? {
            out.push(c);
        }
    }
    Ok(out)
}

/// SQL for a date_query (or one clause of it): year, month/monthnum, day, after, before (a
/// "Y-m-d H:i:s"-like string or {year, month, day}), inclusive, column (post_date, post_modified,
/// their _gmt), relation; nested groups.
fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub(crate) struct DateSql {
    pub dialect: crate::db::Dialect,
    pub sunday_weeks: bool,
    /// Days the date moves back before its week is counted (start_of_week 2-6).
    pub shift: i64,
}

impl DateSql {
    /// SQL for a part of a date column that substr can't read: the day of the year (1-366), the
    /// weekday (1 Sunday … 7 Saturday, MySQL's DAYOFWEEK), the ISO weekday (1 Monday … 7 Sunday)
    /// and the week (MySQL's WEEK(col, 0) or WEEK(col, 1), as WordPress asks for), the same on
    /// every database. Dates are 'YYYY-MM-DD HH:MM:SS' text or DATETIME.
    fn part(&self, col: &str, key: &str) -> String {
        use crate::db::Dialect::*;
        let shift = if matches!(key, "dayofyear" | "dayofweek" | "dayofweek_iso") { 0 } else { self.shift };
        let (doy, dow) = match self.dialect {
            Sqlite => {
                let d = if shift > 0 { format!("datetime({col}, '-{shift} days')") } else { col.to_string() };
                (format!("CAST(strftime('%j', {d}) AS INTEGER)"), format!("CAST(strftime('%w', {d}) AS INTEGER)"))
            }
            Mysql => {
                let d = if shift > 0 { format!("DATE_SUB({col}, INTERVAL {shift} DAY)") } else { col.to_string() };
                (format!("DAYOFYEAR({d})"), format!("(DAYOFWEEK({d}) - 1)"))
            }
            // WordPress's zero date ('0000-00-00 00:00:00', in imported rows) isn't a timestamp:
            // NULL, so the row just doesn't match instead of the whole query failing.
            Postgres => {
                let ts = format!("CAST(CASE WHEN {col} > '0001' THEN {col} END AS TIMESTAMP)");
                let ts = if shift > 0 { format!("({ts} - INTERVAL '{shift} days')") } else { ts };
                (format!("CAST(EXTRACT(DOY FROM {ts}) AS INTEGER)"), format!("CAST(EXTRACT(DOW FROM {ts}) AS INTEGER)"))
            }
        };
        // dow: 0 Sunday … 6 Saturday. Integer division the same everywhere.
        let div7 = |x: String| match self.dialect {
            Mysql => format!("(({x}) DIV 7)"),
            _ => format!("(({x}) / 7)"),
        };
        match key {
            "dayofyear" => doy,
            "dayofweek" => format!("({dow} + 1)"),
            "dayofweek_iso" => format!("((({dow}) + 6) % 7 + 1)"),
            // Mode 0: Sunday first, week 1 starts on the year's first Sunday (strftime %U).
            _ if self.sunday_weeks => div7(format!("{doy} - 1 + 7 - {dow}")),
            // Mode 1: Monday first, week 1 is the first with four days in the year (0-53, no wrap).
            _ => div7(format!("{doy} - ((({dow}) + 6) % 7 + 1) + 10")),
        }
    }
}

fn date_sql(q: &Value, depth: usize, dates: &DateSql) -> Result<Option<(String, Vec<Val>)>, String> {
    if depth > 3 {
        return Err("date_query is nested too deeply".into());
    }
    const PARTS: [&str; 7] = ["year", "month", "monthnum", "day", "hour", "minute", "second"];
    const NUMERIC: [&str; 5] = ["week", "w", "dayofweek", "dayofweek_iso", "dayofyear"];
    let is_clause = |v: &Value| PARTS.iter().chain(NUMERIC.iter()).chain(["after", "before", "column"].iter()).any(|k| !v[*k].is_null());
    if !is_clause(q) {
        let (relation, list) = clauses(q);
        let mut parts = Vec::new();
        let mut args = Vec::new();
        for c in list.iter().take(20) {
            if let Some((s, a)) = date_sql(c, depth + 1, dates)? {
                parts.push(format!("({s})"));
                args.extend(a);
            }
        }
        return Ok((!parts.is_empty()).then(|| (parts.join(&format!(" {relation} ")), args)));
    }
    let col = match q["column"].as_str().unwrap_or("post_date") {
        "post_date" | "date" => "p.post_date",
        "post_date_gmt" => "p.post_date_gmt",
        "post_modified" | "modified" => "p.post_modified",
        "post_modified_gmt" => "p.post_modified_gmt",
        other => return Err(format!("date_query: column “{other}” isn't supported (post_date, post_modified and their _gmt)")),
    };
    let num = |v: &Value| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
    let mut parts: Vec<String> = Vec::new();
    let mut args: Vec<Val> = Vec::new();
    // year, month, day, hour, minute, second: one value with compare (=, !=, >, >=, <, <=), or a
    // list with IN, NOT IN, BETWEEN, NOT BETWEEN, as in WordPress.
    let compare = q["compare"].as_str().unwrap_or("=").trim().to_uppercase();
    // len 0: a computed number (week, weekday, day of the year), compared as a number.
    let fields = [("year", 1, 4), ("month", 6, 2), ("monthnum", 6, 2), ("day", 9, 2), ("hour", 12, 2), ("minute", 15, 2), ("second", 18, 2)].into_iter().chain(NUMERIC.map(|k| (k, 0, 0)));
    for (key, from, len) in fields {
        let v = &q[key];
        if v.is_null() || (key == "monthnum" && !q["month"].is_null()) || (key == "w" && !q["week"].is_null()) {
            continue;
        }
        let vals: Vec<i64> = match v {
            Value::Array(a) => a.iter().filter_map(num).collect(),
            other => num(other).into_iter().collect(),
        };
        if vals.is_empty() {
            return Err(format!("date_query: {key} must be a number"));
        }
        let text = |n: &i64| if len == 0 { Val::Int(*n) } else { Val::Text(format!("{n:0len$}", len = len as usize)) };
        let part = if len == 0 { dates.part(col, if key == "w" { "week" } else { key }) } else { format!("substr({col},{from},{len})") };
        match compare.as_str() {
            "=" | "!=" | ">" | ">=" | "<" | "<=" => {
                parts.push(format!("{part} {compare} ?"));
                args.push(text(&vals[0]));
            }
            "IN" | "NOT IN" => {
                parts.push(format!("{part} {compare} ({})", vec!["?"; vals.len().min(100)].join(",")));
                args.extend(vals.iter().take(100).map(text));
            }
            "BETWEEN" | "NOT BETWEEN" if vals.len() == 2 => {
                parts.push(format!("{part} {compare} ? AND ?"));
                args.extend(vals.iter().map(text));
            }
            other => return Err(format!("date_query: compare “{other}” isn't supported for {key}")),
        }
    }
    let inclusive = q["inclusive"] == true;
    for (k, op, end_of_day) in [("after", ">", true), ("before", "<", false)] {
        let v = &q[k];
        if v.is_null() {
            continue;
        }
        // The earliest or the latest moment the date names: "2026" is all of 2026, as in WordPress.
        let latest = end_of_day == !inclusive;
        let (y, m, d, time) = match v {
            Value::String(s) => {
                let s = s.trim();
                // Dates as WordPress stores them; relative dates ("1 week ago") aren't read.
                let bad = || format!("date_query: {k} “{s}” isn't a date like 2026, 2026-01, 2026-01-31 or 2026-01-31 18:00:00");
                let (date, time) = s.split_once(' ').map(|(d, t)| (d, Some(t.trim()))).unwrap_or((s, None));
                let mut it = date.split('-');
                let y = it.next().and_then(|x| (x.len() == 4).then(|| x.parse::<i64>().ok()).flatten()).ok_or_else(bad)?;
                let mut part = || it.next().map(|x| x.parse::<i64>().map_err(|_| bad())).transpose();
                let (m, d) = (part()?, part()?);
                if time.is_some_and(|t| t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit() || b == b':')) {
                    return Err(bad());
                }
                (y, m, d, time.map(|t| if t.len() == 5 { format!("{t}:00") } else { t.to_string() }))
            }
            Value::Object(_) => (num(&v["year"]).ok_or_else(|| format!("date_query: {k} needs a year"))?, num(&v["month"]), num(&v["day"]), None),
            _ => return Err(format!("date_query: {k} must be a date")),
        };
        let m = m.unwrap_or(if latest { 12 } else { 1 }).clamp(1, 12);
        let d = d.unwrap_or(if latest { 31 } else { 1 }).clamp(1, days_in_month(y, m));
        let when = format!("{y:04}-{m:02}-{d:02} {}", time.unwrap_or_else(|| if latest { "23:59:59" } else { "00:00:00" }.into()));
        parts.push(format!("{col} {op}{} ?", if inclusive { "=" } else { "" }));
        args.push(Val::Text(when));
    }
    Ok((!parts.is_empty()).then(|| (parts.join(" AND "), args)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wp_query_arguments_plugins_use() {
        let app = crate::testsite::site("wp-query-args");
        let other = crate::testsite::user(&app, "qa", "author");
        crate::app::set_current_user(1);
        let mk = |title: &str, date: &str, order: i64, price: &str| {
            let id =
                app.save_post(crate::posts::PostInput { title: Some(title.into()), status: Some("publish".into()), date: Some(date.into()), menu_order: Some(order), ..Default::default() }).unwrap();
            app.set_post_meta(id, "_price", price);
            id
        };
        let a = mk("Alpha", "2026-01-10 10:00:00", 2, "10");
        let b = mk("Bravo", "2026-02-10 10:00:00", 1, "9");
        let c = mk("Charlie", "2026-03-10 10:00:00", 1, "100");
        app.db.execute("UPDATE {posts} SET post_author=?1 WHERE ID=?2", &crate::params![other, c]).unwrap();
        crate::app::set_current_user(0);
        let ids = |args: Value| -> Vec<i64> {
            let q = from_wp_args(&app, &args).unwrap();
            app.query_posts(&q).0.into_iter().map(|p| p.id).filter(|id| [a, b, c].contains(id)).collect()
        };
        // A named meta_query clause, as a number (100 after 10, not before 9).
        assert_eq!(ids(json!({"meta_query": {"price_clause": {"key": "_price", "type": "NUMERIC"}}, "orderby": "price_clause", "order": "ASC"})), vec![b, a, c]);
        // An array orderby, and "menu_order title".
        assert_eq!(ids(json!({"orderby": {"menu_order": "ASC", "title": "DESC"}})), vec![c, b, a]);
        assert_eq!(ids(json!({"orderby": "menu_order title", "order": "ASC"})), vec![b, c, a]);
        assert_eq!(ids(json!({"meta_key": "_price", "orderby": {"meta_value_num": "DESC"}})), vec![c, a, b]);
        assert!(from_wp_args(&app, &json!({"orderby": "price; DROP"})).is_err(), "unknown orderby is an error, not the date");
        // date_query, author__in / author__not_in, post_name__in.
        assert_eq!(ids(json!({"date_query": [{"after": "2026-01-31", "before": {"year": 2026, "month": 3, "day": 1}}]})), vec![b]);
        assert_eq!(ids(json!({"date_query": {"year": 2026, "month": 3}})), vec![c]);
        // A year or a month is all of it; compare; parts it can't read are an error.
        assert_eq!(ids(json!({"date_query": [{"after": "2026"}]})), Vec::<i64>::new());
        assert_eq!(ids(json!({"date_query": [{"before": "2026-02", "inclusive": true}], "orderby": "title", "order": "ASC"})), vec![a, b]);
        assert_eq!(ids(json!({"date_query": [{"after": {"year": 2026, "month": 2}}]})), vec![c]);
        assert_eq!(ids(json!({"date_query": [{"year": 2027, "compare": "<"}], "orderby": "title", "order": "ASC"})), vec![a, b, c]);
        assert_eq!(ids(json!({"date_query": [{"month": [1, 3], "compare": "IN"}], "orderby": "title", "order": "ASC"})), vec![a, c]);
        assert_eq!(ids(json!({"date_query": [{"hour": 10}], "orderby": "title", "order": "ASC"})), vec![a, b, c]);
        // Week and weekday parts, the same on every database (2026-01-10 is a Saturday, the
        // others Tuesdays; weeks as MySQL's WEEK(date, 1) with the week starting on Monday).
        let ttl = json!({"orderby": "title", "order": "ASC"});
        let with = |dq: Value| {
            let mut a = ttl.clone();
            a["date_query"] = json!([dq]);
            ids(a)
        };
        assert_eq!(with(json!({"dayofweek": 3})), vec![b, c]);
        assert_eq!(with(json!({"dayofweek_iso": 6})), vec![a]);
        assert_eq!(with(json!({"dayofyear": 41})), vec![b]);
        assert_eq!(with(json!({"week": 7})), vec![b]);
        assert_eq!(with(json!({"w": 2})), vec![a]);
        assert_eq!(with(json!({"week": [2, 11], "compare": "IN"})), vec![a, c]);
        assert_eq!(with(json!({"dayofweek": [2, 6], "compare": "BETWEEN"})), vec![b, c]);
        app.update_option("start_of_week", "0");
        crate::reqcache::invalidate();
        assert_eq!(with(json!({"week": 1})), vec![a], "Sunday weeks: Jan 4-10 is week 1");
        app.update_option("start_of_week", "1");
        assert_eq!(ids(json!({"author__in": [other]})), vec![c]);
        assert_eq!(ids(json!({"author__not_in": [other], "orderby": "title", "order": "ASC"})), vec![a, b]);
        assert_eq!(ids(json!({"author": format!("-{other}"), "orderby": "title", "order": "ASC"})), vec![a, b]);
        assert_eq!(ids(json!({"post_name__in": ["bravo"]})), vec![b]);
        // Empty lists are ignored, as in WordPress; author as a string.
        assert_eq!(ids(json!({"post_name__in": [], "author__in": [], "post_parent__in": [], "tag__and": [], "orderby": "title", "order": "ASC"})), vec![a, b, c]);
        assert_eq!(ids(json!({"author": other.to_string()})), vec![c]);
        assert_eq!(ids(json!({"monthnum": 2, "year": 2026})), vec![b]);
        // REST: orderby=include keeps the order the ids were given.
        let (_, data, _) = crate::rest::internal_request(&app, "GET", &format!("/wp/v2/posts?include={c},{a},{b}&orderby=include"), Value::Null);
        let got: Vec<i64> = data.as_array().unwrap().iter().map(|p| p["id"].as_i64().unwrap()).collect();
        assert_eq!(got, vec![c, a, b]);
    }
}
