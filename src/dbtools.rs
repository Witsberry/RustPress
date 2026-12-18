//! Database tools: the schema (for agents and the admin), routine optimisation, tables that
//! plugins own, and finding and removing the data a plugin leaves behind.
//!
//! Plugin tables are declared, never written as SQL: a plugin asks for `orders` with typed
//! columns and gets `{prefix}p_{slug}_orders`, which only it can read and write, through
//! structured operations whose values are always bound parameters. Which plugin owns which
//! table is recorded (option `rp_plugin_tables`), so its data can be found and removed.

use crate::app::App;
use crate::db::{Dialect, Val};
use serde_json::{json, Map, Value};

const REGISTRY: &str = "rp_plugin_tables";
/// Plugins that have been active here, so their leftovers can be found after they're deleted.
const KNOWN: &str = "rp_known_plugins";
const MAX_TABLES: usize = 32;
const MAX_COLUMNS: usize = 64;
const MAX_ROWS: i64 = 1000;
const TYPES: &[&str] = &["int", "float", "bool", "string", "text", "datetime", "json"];

// ---------------------------------------------------------------- schema

pub struct Column {
    pub name: String,
    pub kind: String,
    pub nullable: bool,
    pub key: bool,
}

pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: i64,
    /// "core", "plugin <slug>", or "unknown" (from an imported site or a removed plugin).
    pub owner: String,
}

/// Every table with the site's prefix: columns, types and row counts. Never row contents.
pub fn schema(app: &App) -> Vec<Table> {
    let db = &app.db;
    let prefix = db.prefix.clone();
    let mut cols: Vec<(String, Column)> = Vec::new();
    match db.dialect {
        Dialect::Sqlite => {
            let names: Vec<String> =
                db.rows("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name", &[]).iter().map(|r| r.str(0)).filter(|n| n.starts_with(&prefix) && !db.is_search_index_table(n)).collect();
            for t in names {
                for r in db.rows(&format!("PRAGMA table_info({})", db.ident(&t)), &[]) {
                    cols.push((t.clone(), Column { name: r.str(1), kind: r.str(2), nullable: r.i64(3) == 0, key: r.i64(5) > 0 }));
                }
            }
        }
        Dialect::Mysql | Dialect::Postgres => {
            let q = if db.dialect == Dialect::Mysql {
                "SELECT table_name, column_name, column_type, is_nullable, column_key FROM information_schema.columns WHERE table_schema=DATABASE() ORDER BY table_name, ordinal_position"
            } else {
                "SELECT table_name, column_name, data_type, is_nullable, '' FROM information_schema.columns WHERE table_schema=current_schema() ORDER BY table_name, ordinal_position"
            };
            for r in db.rows(q, &[]) {
                let t = r.str(0);
                if t.starts_with(&prefix) {
                    cols.push((t, Column { name: r.str(1), kind: r.str(2), nullable: r.str(3) == "YES", key: r.str(4) == "PRI" }));
                }
            }
        }
    }
    let reg = app.opt_json(REGISTRY);
    let mut out: Vec<Table> = Vec::new();
    for (t, c) in cols {
        if out.last().is_none_or(|x| x.name != t) {
            let short = &t[prefix.len()..];
            let owner = if crate::db::TABLES.contains(&short) {
                "core".to_string()
            } else if let Some(slug) = reg[short]["slug"].as_str() {
                format!("plugin {slug}")
            } else {
                "unknown".to_string()
            };
            out.push(Table { rows: db.query_i64(&format!("SELECT COUNT(*) FROM {}", db.ident(&t)), &[]), name: t.clone(), columns: Vec::new(), owner });
        }
        if let Some(last) = out.last_mut() {
            last.columns.push(c);
        }
    }
    out
}

/// The schema as text for agents.
pub fn schema_text(app: &App, only: &str) -> String {
    let tables = schema(app);
    let mut s = format!("Database: {} (table prefix {}). Rows are never shown; read content through the content tools.\n", app.db.description, app.db.prefix);
    for t in tables.iter().filter(|t| only.is_empty() || t.name == only || t.name.ends_with(&format!("_{only}")) || t.name == format!("{}{only}", app.db.prefix)) {
        s.push_str(&format!("\n{} ({} rows, {})\n", t.name, t.rows, t.owner));
        for c in &t.columns {
            s.push_str(&format!("  {} {}{}{}\n", c.name, c.kind, if c.key { " primary key" } else { "" }, if c.nullable { "" } else { " not null" }));
        }
    }
    s
}

/// Text matched literally in `LIKE … ESCAPE '!'`. `!` rather than a backslash: MySQL reads a
/// backslash inside quotes as an escape (unless NO_BACKSLASH_ESCAPES), SQLite and PostgreSQL don't,
/// so `ESCAPE '\'` breaks on one or the other; `!` means the same everywhere.
pub fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if matches!(c, '!' | '%' | '_') {
            out.push('!');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------- optimisation

#[derive(Default)]
pub struct Report {
    pub lines: Vec<String>,
}

fn count_or_delete(app: &App, dry: bool, from: &str, cond: &str, what: &str, r: &mut Report) {
    let n = app.db.query_i64(&format!("SELECT COUNT(*) FROM {from} WHERE {cond}"), &[]);
    if n > 0 {
        if !dry {
            let _ = app.db.execute(&format!("DELETE FROM {from} WHERE {cond}"), &[]);
        }
        r.lines.push(format!("{n} {what}"));
    }
}

/// Data nothing points to any more: metadata of deleted posts, comments, terms and users,
/// links to deleted terms, and expired transients. Safe to run any time (it's in the daily cleanup).
pub fn clean_orphans(app: &App, dry: bool) -> Report {
    let mut r = Report::default();
    count_or_delete(app, dry, "{postmeta}", "post_id NOT IN (SELECT ID FROM {posts})", "metadata row(s) of deleted posts", &mut r);
    count_or_delete(app, dry, "{commentmeta}", "comment_id NOT IN (SELECT comment_ID FROM {comments})", "metadata row(s) of deleted comments", &mut r);
    count_or_delete(app, dry, "{termmeta}", "term_id NOT IN (SELECT term_id FROM {terms})", "metadata row(s) of deleted terms", &mut r);
    count_or_delete(app, dry, "{usermeta}", "user_id NOT IN (SELECT ID FROM {users})", "metadata row(s) of deleted users", &mut r);
    count_or_delete(
        app,
        dry,
        "{term_relationships}",
        "term_taxonomy_id NOT IN (SELECT term_taxonomy_id FROM {term_taxonomy}) OR (object_id NOT IN (SELECT ID FROM {posts}) AND object_id NOT IN (SELECT link_id FROM {links}))",
        "category/tag link(s) to deleted items",
        &mut r,
    );
    // Transients whose time is up (compared here: the column is text).
    let now = chrono::Utc::now().timestamp();
    let expired: Vec<String> = app
        .db
        .rows(
            "SELECT option_name, option_value FROM {options} WHERE option_name LIKE ?1 ESCAPE '!' OR option_name LIKE ?2 ESCAPE '!'",
            &crate::db::params![format!("{}%", like_escape("_transient_timeout_")), format!("{}%", like_escape("_site_transient_timeout_"))],
        )
        .iter()
        .filter(|row| row.str(1).trim().parse::<i64>().is_ok_and(|t| t < now))
        .map(|row| row.str(0))
        .collect();
    if !expired.is_empty() {
        if !dry {
            for name in &expired {
                app.delete_option(name);
                app.delete_option(&name.replacen("_timeout", "", 1));
            }
        }
        r.lines.push(format!("{} expired transient(s)", expired.len()));
    }
    r
}

/// Revisions beyond the newest `keep` of each post (only when the owner asks).
pub fn trim_revisions(app: &App, keep: usize, dry: bool) -> Report {
    let mut r = Report::default();
    let rows = app.db.rows("SELECT ID, post_parent FROM {posts} WHERE post_type='revision' ORDER BY post_parent, post_date_gmt DESC, ID DESC", &[]);
    let mut seen: std::collections::HashMap<i64, usize> = Default::default();
    let mut drop = Vec::new();
    for row in &rows {
        let n = seen.entry(row.i64(1)).or_default();
        *n += 1;
        if *n > keep {
            drop.push(row.i64(0));
        }
    }
    if !drop.is_empty() {
        if !dry {
            for id in &drop {
                app.delete_post(*id, true);
            }
        }
        r.lines.push(format!("{} old revision(s) (kept the newest {keep} of each post)", drop.len()));
    }
    r
}

/// Refresh the query planner's statistics after a large change (an import, a seeded site), so
/// it picks good plans at once instead of after the database's own next look (on PostgreSQL a
/// freshly filled table looked empty: the recent comments read every comment, 22 ms instead of
/// 0.1 ms). Quick: it samples, it doesn't rewrite.
pub fn analyze(app: &App) -> Result<(), String> {
    let db = &app.db;
    let tables: Vec<String> = schema(app).into_iter().map(|t| db.ident(&t.name)).collect();
    if tables.is_empty() {
        return Ok(());
    }
    match db.dialect {
        Dialect::Sqlite => db.batch("ANALYZE"),
        Dialect::Mysql => db.batch(&format!("ANALYZE TABLE {}", tables.join(", "))),
        Dialect::Postgres => db.batch(&format!("ANALYZE {}", tables.join(", "))),
    }
}

/// Reclaim space and refresh the query planner's statistics.
pub fn compact(app: &App) -> Result<String, String> {
    let db = &app.db;
    match db.dialect {
        Dialect::Sqlite => {
            let before = db.query_i64("PRAGMA page_count", &[]) * db.query_i64("PRAGMA page_size", &[]);
            db.batch("PRAGMA optimize; VACUUM; ANALYZE;")?;
            let after = db.query_i64("PRAGMA page_count", &[]) * db.query_i64("PRAGMA page_size", &[]);
            Ok(format!("compacted the database file ({} → {})", crate::housekeeping::human(before.max(0) as u64), crate::housekeeping::human(after.max(0) as u64)))
        }
        Dialect::Mysql => {
            let tables: Vec<String> = schema(app).into_iter().map(|t| t.name).collect();
            if tables.is_empty() {
                return Ok("nothing to compact".into());
            }
            let list = tables.iter().map(|t| db.ident(t)).collect::<Vec<_>>().join(", ");
            db.batch(&format!("OPTIMIZE TABLE {list}"))?;
            Ok(format!("optimized {} table(s)", tables.len()))
        }
        Dialect::Postgres => {
            for t in schema(app) {
                db.batch(&format!("VACUUM (ANALYZE) {}", db.ident(&t.name)))?;
            }
            Ok("vacuumed and analyzed the tables".into())
        }
    }
}

/// Everything: orphans, optionally revisions, then compaction.
pub fn optimize(app: &App, keep_revisions: Option<usize>, dry: bool) -> Report {
    let mut r = clean_orphans(app, dry);
    if let Some(k) = keep_revisions {
        r.lines.extend(trim_revisions(app, k, dry).lines);
    }
    if !dry {
        match compact(app) {
            Ok(m) => r.lines.push(m),
            Err(e) => {
                crate::logs::error("database", &format!("compacting failed: {e}"));
                r.lines.push(format!("compacting failed: {e}"));
            }
        }
        app.update_option("rp_db_optimized", &chrono::Utc::now().timestamp().to_string());
        crate::logs::info("database", &format!("Optimized: {}", r.lines.join("; ")));
    }
    r
}

/// Weekly, from the daily cleanup.
pub fn weekly(app: &App) {
    if chrono::Utc::now().timestamp() - app.opt_i64("rp_db_optimized", 0) >= 7 * 86_400 {
        optimize(app, None, false);
    }
}

// ---------------------------------------------------------------- plugin tables

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// `orders` of plugin `my-shop` → `p_my_shop_orders` (without the site prefix).
fn short_name(slug: &str, table: &str) -> String {
    format!("p_{}_{table}", slug.replace('-', "_").to_ascii_lowercase())
}

/// The parsed registry, reused while its stored text is unchanged: every `db_*` op reads it,
/// and parsing it again each time cost more than the query. Keyed by the text itself (a few
/// sites, e.g. tests, share the process), so a change, from anywhere, is seen at once.
fn registry(app: &App) -> std::sync::Arc<Value> {
    use std::sync::{Arc, Mutex};
    static PARSED: Mutex<Vec<(String, Arc<Value>)>> = Mutex::new(Vec::new());
    let raw = app.opt(REGISTRY);
    let mut cache = PARSED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = cache.iter().position(|(r, _)| *r == raw) {
        let hit = cache.remove(i);
        let v = hit.1.clone();
        cache.push(hit);
        return v;
    }
    let v = Arc::new(crate::util::maybe_unserialize(&raw));
    if cache.len() >= 4 {
        cache.remove(0);
    }
    cache.push((raw, v.clone()));
    v
}

/// The table's declared columns, if this plugin owns it.
fn owned(app: &App, slug: &str, table: &str) -> Result<(String, Map<String, Value>), String> {
    if !valid_name(table) {
        return Err(format!("“{table}” isn't a valid table name (lowercase letters, digits and _, up to 40)."));
    }
    let short = short_name(slug, table);
    let reg = registry(app);
    match reg.get(&short) {
        Some(e) if e["slug"] == slug => Ok((app.db.t(&short), e["columns"].as_object().cloned().unwrap_or_default())),
        _ => Err(format!("This plugin has no table “{table}”; create it first with db_create_table.")),
    }
}

/// A table the `db_*` operations work on: (physical name, every column with its type, the
/// plugin's own). Own tables: `id` first, set by the database. Existing tables the plugin lists
/// (manifest `"tables"` + "tables" permission, as for `$wpdb`): their columns as they are.
fn table_for(app: &App, slug: &str, table: &str) -> Result<(String, Map<String, Value>, bool), String> {
    // A named table that exists wins over an own one of the same name (see wpdb::resolve_table).
    let named = if own_wins(app, slug, table) { None } else { crate::wpdb::adopted_columns(app, slug, table) };
    // Types the plugin declared when it made the table (bool, json), over what the database says.
    let typed = |cols: Vec<(String, &'static str)>| -> Map<String, Value> {
        let reg = registry(app);
        let declared = reg.get(table).filter(|e| e["slug"] == slug && e["named"] == true).and_then(|e| e["columns"].as_object());
        cols.into_iter()
            .map(|(c, t)| {
                let d = declared.and_then(|d| d.get(&c)).cloned();
                (c.clone(), d.unwrap_or_else(|| json!(t)))
            })
            .collect()
    };
    let named = named.map(|r| r.map(|(full, cols)| (full, typed(cols))));
    if let Some(Ok((full, cols))) = named {
        return Ok((full, cols, false));
    }
    match owned(app, slug, table) {
        Ok((full, cols)) => {
            let mut all = Map::new();
            all.insert("id".into(), json!("int"));
            all.extend(cols);
            Ok((full, all, true))
        }
        Err(e) => match named {
            Some(found) => found.map(|(full, cols)| (full, cols, false)),
            None => Err(e),
        },
    }
}

/// A plugin's own table by its name: (physical name, (column, type) in order, without id).
pub fn plugin_table(app: &App, slug: &str, table: &str) -> Option<(String, Vec<(String, String)>)> {
    owned(app, slug, table).ok().map(|(full, cols)| (full, cols.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("text").to_string())).collect()))
}

fn sql_type(d: Dialect, ty: &str) -> &'static str {
    match (ty, d) {
        ("int" | "bool", _) => "BIGINT",
        ("float", Dialect::Postgres) => "DOUBLE PRECISION",
        ("float", _) => "DOUBLE",
        ("string" | "datetime", _) => "VARCHAR(191)",
        (_, Dialect::Mysql) => "LONGTEXT",
        _ => "TEXT",
    }
}

/// Create the table, or add columns and indexes declared since. `columns` maps names to types
/// (int, float, bool, string ≤ 191 characters, text, datetime, json); `id` is added as the key.
pub fn create_table(app: &App, slug: &str, table: &str, columns: &Map<String, Value>, indexes: &[Value]) -> Result<String, String> {
    // A table the plugin names in its manifest (`"tables"`): the table itself, in this format.
    if columns.values().all(|t| TYPES.contains(&t.as_str().unwrap_or(""))) && !columns.contains_key("id") {
        let mut cols = vec![crate::wpdb::NewColumn { name: "id".into(), sql: "BIGINT".into(), auto: true, default: None }];
        cols.extend(columns.iter().map(|(c, t)| crate::wpdb::NewColumn { name: c.clone(), sql: sql_type(app.db.dialect, t.as_str().unwrap_or("text")).into(), auto: false, default: None }));
        let idx: Vec<(bool, Vec<String>)> = indexes
            .iter()
            .filter_map(|i| match i {
                Value::String(s) => Some(vec![s.clone()]),
                Value::Array(a) => Some(a.iter().filter_map(|x| x.as_str().map(String::from)).collect()),
                _ => None,
            })
            .map(|on| (false, on))
            .collect();
        if let Some((_, t)) = idx.iter().flat_map(|(_, on)| on).filter_map(|c| columns.get(c).map(|t| (c, t))).find(|(_, t)| matches!(t.as_str(), Some("text" | "json"))) {
            return Err(format!("Only int, float, bool, string and datetime columns can be indexed (not {t})."));
        }
        if let Some(r) = crate::wpdb::create_adopted(app, slug, table, &cols, &["id".into()], &idx, Some(columns)) {
            return r;
        }
    }
    if !valid_name(table) {
        return Err(format!("“{table}” isn't a valid table name (lowercase letters, digits and _, up to 40)."));
    }
    if columns.is_empty() || columns.len() > MAX_COLUMNS {
        return Err(format!("Declare between 1 and {MAX_COLUMNS} columns."));
    }
    for (c, ty) in columns {
        let ty = ty.as_str().unwrap_or("");
        if !valid_name(c) || c == "id" {
            return Err(format!("“{c}” isn't a valid column name (lowercase letters, digits and _; `id` is added for you)."));
        }
        // A column named like a core secret would let joins on it guess the secret.
        if crate::wpdb::SECRET_COLUMNS.contains(&c.as_str()) {
            return Err(format!("“{c}” is the name of a private core column; pick another name."));
        }
        if !TYPES.contains(&ty) {
            return Err(format!("Column “{c}”: type must be one of {}.", TYPES.join(", ")));
        }
    }
    let short = short_name(slug, table);
    let mut reg = app.opt_json(REGISTRY);
    if !reg.is_object() {
        reg = json!({});
    }
    if let Some(e) = reg.get(&short) {
        if e["slug"] != slug {
            return Err("That table name belongs to another plugin.".into());
        }
    } else if reg.as_object().map(|o| o.values().filter(|e| e["slug"] == slug).count()).unwrap_or(0) >= MAX_TABLES {
        return Err(format!("A plugin can have at most {MAX_TABLES} tables."));
    }
    let db = &app.db;
    let full = db.t(&short);
    let id = match db.dialect {
        Dialect::Sqlite => "id INTEGER PRIMARY KEY AUTOINCREMENT",
        Dialect::Mysql => "id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY",
        Dialect::Postgres => "id BIGSERIAL PRIMARY KEY",
    };
    let mut known = reg[&short]["columns"].as_object().cloned().unwrap_or_default();
    let fresh = !db.table_exists(&short);
    if fresh {
        let defs: Vec<String> = columns.iter().map(|(c, ty)| format!("{} {}", db.ident(c), sql_type(db.dialect, ty.as_str().unwrap_or("text")))).collect();
        let extra = if db.dialect == Dialect::Mysql { " DEFAULT CHARSET=utf8mb4" } else { "" };
        db.batch(&format!("CREATE TABLE {} ({id}, {}){extra}", db.ident(&full), defs.join(", ")))?;
        known.clear();
    }
    for (c, ty) in columns {
        if let Some(old) = known.get(c) {
            if old != ty {
                return Err(format!("Column “{c}” already exists as {}; add a new column instead of changing its type.", old.as_str().unwrap_or("")));
            }
            continue;
        }
        if !fresh {
            db.batch(&format!("ALTER TABLE {} ADD COLUMN {} {}", db.ident(&full), db.ident(c), sql_type(db.dialect, ty.as_str().unwrap_or("text"))))?;
        }
        known.insert(c.clone(), ty.clone());
    }
    for idx in indexes {
        let cols: Vec<String> = match idx {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            _ => continue,
        };
        for c in &cols {
            match known.get(c).and_then(|t| t.as_str()) {
                Some("text" | "json") => return Err(format!("Column “{c}” is {}; only int, float, bool, string and datetime columns can be indexed.", known[c])),
                None => return Err(format!("Index on unknown column “{c}”.")),
                _ => {}
            }
        }
        let name: String = format!("{full}_{}", cols.join("_")).chars().take(60).collect();
        let list = cols.iter().map(|c| db.ident(c)).collect::<Vec<_>>().join(", ");
        let sql = match db.dialect {
            Dialect::Mysql => format!("CREATE INDEX {} ON {} ({list})", db.ident(&name), db.ident(&full)),
            _ => format!("CREATE INDEX IF NOT EXISTS {} ON {} ({list})", db.ident(&name), db.ident(&full)),
        };
        if let Err(e) = db.batch(&sql) {
            if !e.contains("Duplicate key name") {
                return Err(e);
            }
        }
    }
    reg[&short] = json!({"slug": slug, "columns": known});
    app.update_option_json(REGISTRY, &reg);
    Ok(full)
}

/// The plugin that created a table it names in its manifest (`wpdb::create_adopted`), from
/// the registry. None: not made by a plugin (a moved site's table) or not there.
pub fn named_creator(app: &App, table: &str) -> Option<String> {
    let reg = registry(app);
    let e = reg.get(table)?;
    (e["named"] == true).then(|| e["slug"].as_str().map(String::from)).flatten()
}

/// Whether the plugin's own table `table` wins over the named table of the same name: another
/// plugin made that one (so it holds that plugin's rows, never this one's).
pub fn own_wins(app: &App, slug: &str, table: &str) -> bool {
    owned(app, slug, table).is_ok() && named_creator(app, table).is_some_and(|c| c != slug)
}

/// Record a table the plugin made under a name from its manifest: counted with its own tables
/// (at most MAX_TABLES), dropped with its data, typed as declared for `rp.db` (`types`). An own
/// table moved to the name (`moved`) leaves the registry under its old name.
pub fn note_named(app: &App, slug: &str, table: &str, types: Option<&Map<String, Value>>, moved: bool) -> Result<(), String> {
    let mut reg = app.opt_json(REGISTRY);
    if !reg.is_object() {
        reg = json!({});
    }
    match reg.get(table) {
        Some(e) if e["slug"] != slug => return Err(format!("The table “{table}” was made by the plugin {}.", e["slug"].as_str().unwrap_or("?"))),
        Some(_) => {}
        None => {
            if reg.as_object().map(|o| o.values().filter(|e| e["slug"] == slug).count()).unwrap_or(0) >= MAX_TABLES + usize::from(moved) {
                return Err(format!("A plugin can have at most {MAX_TABLES} tables."));
            }
        }
    }
    if moved {
        if let Some(o) = reg.as_object_mut() {
            o.remove(&short_name(slug, table));
        }
    }
    let mut cols = reg[table]["columns"].as_object().cloned().unwrap_or_default();
    cols.extend(types.cloned().unwrap_or_default());
    reg[table] = json!({"slug": slug, "named": true, "columns": cols});
    app.update_option_json(REGISTRY, &reg);
    Ok(())
}

/// Check, without writing, that the plugin may make one more table.
pub fn room_for_table(app: &App, slug: &str, table: &str) -> Result<(), String> {
    let reg = registry(app);
    match reg.get(table) {
        Some(e) if e["slug"] != slug => Err(format!("The table “{table}” was made by the plugin {}.", e["slug"].as_str().unwrap_or("?"))),
        Some(_) => Ok(()),
        None if reg.as_object().map(|o| o.values().filter(|e| e["slug"] == slug).count()).unwrap_or(0) >= MAX_TABLES => Err(format!("A plugin can have at most {MAX_TABLES} tables.")),
        None => Ok(()),
    }
}

pub fn drop_table(app: &App, slug: &str, table: &str) -> Result<(), String> {
    // A table it made under a name from its manifest; never one it found (a moved site's).
    if !own_wins(app, slug, table) && named_creator(app, table).as_deref() == Some(slug) {
        let full = app.db.t(table);
        app.db.batch(&format!("DROP TABLE IF EXISTS {}", app.db.ident(&full)))?;
        let mut reg = app.opt_json(REGISTRY);
        if let Some(o) = reg.as_object_mut() {
            o.remove(table);
        }
        app.update_option_json(REGISTRY, &reg);
        return Ok(());
    }
    let (full, _) = owned(app, slug, table)?;
    app.db.batch(&format!("DROP TABLE IF EXISTS {}", app.db.ident(&full)))?;
    let mut reg = app.opt_json(REGISTRY);
    if let Some(o) = reg.as_object_mut() {
        o.remove(&short_name(slug, table));
    }
    app.update_option_json(REGISTRY, &reg);
    Ok(())
}

/// A JSON value for a column of type `ty`; None stands for NULL.
fn to_val(ty: &str, v: &Value) -> Result<Option<Val>, String> {
    if v.is_null() {
        return Ok(None);
    }
    Ok(Some(match ty {
        // 1.0 is whole; 1.5 isn't (it was cut to 1).
        "int" => Val::Int(
            v.as_i64()
                // MySQL's BOOLEAN is TINYINT(1).
                .or_else(|| v.as_bool().map(i64::from))
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9.0e15).map(|f| f as i64))
                .ok_or_else(|| format!("{v} isn't a whole number"))?,
        ),
        "bool" => Val::Int(match v {
            Value::Bool(b) => *b as i64,
            other => (other.as_i64().unwrap_or(0) != 0 || other.as_str().is_some_and(|s| s == "true" || s == "1")) as i64,
        }),
        "float" => Val::Real(v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).ok_or_else(|| format!("{v} isn't a number"))?),
        "json" => Val::Text(v.to_string()),
        // DECIMAL/NUMERIC of existing tables (money): bound as its exact text, never through f64.
        "decimal" => {
            let s = v.as_str().map(|s| s.trim().to_string()).unwrap_or_else(|| v.to_string());
            let digits = s.strip_prefix('-').unwrap_or(&s);
            let ok = !digits.is_empty()
                && digits.len() <= 80
                && digits.split_once('.').map_or(digits.bytes().all(|b| b.is_ascii_digit()), |(a, b)| !(a.is_empty() && b.is_empty()) && (a.bytes().chain(b.bytes())).all(|c| c.is_ascii_digit()));
            if !ok {
                return Err(format!("{v} isn't a number"));
            }
            Val::Text(s)
        }
        "string" | "datetime" => {
            let s = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
            if s.chars().count() > 191 {
                return Err("a string column holds at most 191 characters; use text".into());
            }
            Val::Text(s)
        }
        _ => Val::Text(v.as_str().map(String::from).unwrap_or_else(|| v.to_string())),
    }))
}

fn from_val(ty: &str, v: &Val) -> Value {
    match (ty, v) {
        (_, Val::Null) => Value::Null,
        ("bool", Val::Int(i)) => json!(*i != 0),
        ("json", Val::Text(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
        // Exact, as text, on every database (SQLite keeps a number).
        ("decimal", Val::Real(f)) => json!(f.to_string()),
        ("decimal", Val::Int(i)) => json!(i.to_string()),
        (_, Val::Int(i)) => json!(i),
        (_, Val::Real(f)) => json!(f),
        (_, Val::Text(s)) => json!(s),
    }
}

fn col_type<'a>(cols: &'a Map<String, Value>, c: &str) -> Result<&'a str, String> {
    cols.get(c).and_then(|t| t.as_str()).ok_or_else(|| format!("Unknown column “{c}”."))
}

/// `{"status": "paid", "total": {">=": 10}}` → SQL and parameters. Only equality and comparisons.
fn where_clause(app: &App, cols: &Map<String, Value>, w: &Value, params: &mut Vec<Val>) -> Result<String, String> {
    let Some(obj) = w.as_object() else { return Ok(String::new()) };
    let mut parts = Vec::new();
    for (c, cond) in obj {
        let ty = col_type(cols, c)?;
        let ident = app.db.ident(c);
        let (op, val) = match cond {
            Value::Object(o) if o.len() == 1 => {
                let (k, v) = o.iter().next().unwrap();
                (k.as_str(), v)
            }
            v => ("=", v),
        };
        let op = match op {
            "=" | "!=" | "<" | "<=" | ">" | ">=" => op,
            "like" => "LIKE",
            "in" => "IN",
            o => return Err(format!("Unknown comparison “{o}” (use =, !=, <, <=, >, >=, like, in).")),
        };
        if op == "IN" {
            let items = val.as_array().ok_or("`in` needs a list")?;
            if items.is_empty() || items.len() > 500 {
                return Err("`in` needs 1 to 500 values".into());
            }
            let mut ph = Vec::new();
            for it in items {
                params.push(to_val(ty, it)?.ok_or("`in` values can't be null")?);
                ph.push("?".to_string());
            }
            parts.push(format!("{ident} IN ({})", ph.join(", ")));
            continue;
        }
        match to_val(ty, val)? {
            None if op == "=" => parts.push(format!("{ident} IS NULL")),
            None if op == "!=" => parts.push(format!("{ident} IS NOT NULL")),
            None => return Err(format!("Can't compare “{c}” with null using {op}.")),
            Some(v) => {
                params.push(v);
                parts.push(format!("{ident} {op} ?"));
            }
        }
    }
    Ok(if parts.is_empty() { String::new() } else { format!(" WHERE {}", parts.join(" AND ")) })
}

/// `own`: the plugin's table, whose `id` the database sets.
fn row_values(cols: &Map<String, Value>, row: &Value, own: bool) -> Result<Vec<(String, Option<Val>)>, String> {
    let obj = row.as_object().ok_or("The row must be an object of column: value.")?;
    obj.iter().filter(|(c, _)| !own || c.as_str() != "id").map(|(c, v)| Ok((c.clone(), to_val(col_type(cols, c)?, v).map_err(|e| format!("{c}: {e}"))?))).collect()
}

/// The structured operations plugins call (host ops `db_*`).
pub fn plugin_op(app: &App, slug: &str, op: &Value) -> Value {
    match plugin_op_inner(app, slug, op) {
        Ok(v) => v,
        Err(e) => json!({"error": e}),
    }
}

/// `db_transaction`: several table operations as one unit; all are saved or none.
/// `{"op": "db_transaction", "ops": [{"op": "db_insert", "table": "orders", "row": {...}},
///  {"op": "db_update", "table": "stock", "set": {...}, "where": {...}, "expect": 1},
///  {"op": "db_insert", "table": "order_items", "row": {"order_id": "$0.id", ...}}]}`
/// * `expect`: the rows an update or delete must change (a number, or `{"min": n}`); otherwise
///   everything is rolled back (e.g. stock only taken while enough is left).
/// * `"$N.id"` as a value: the id the N-th operation inserted.
/// Answers `{"results": [...]}`, or `{"error", "failed_op"}` with nothing saved.
fn transaction(app: &App, slug: &str, op: &Value) -> Result<Value, String> {
    let ops = op["ops"].as_array().ok_or("db_transaction needs `ops`: a list of db_insert, db_update, db_delete, db_select or db_count operations.")?;
    if ops.is_empty() || ops.len() > 100 {
        return Err("db_transaction takes 1 to 100 operations.".into());
    }
    let mut failed = 0usize;
    let r = app.db.transaction(|| {
        let mut results: Vec<Value> = Vec::new();
        for (i, o) in ops.iter().enumerate() {
            failed = i;
            let name = o["op"].as_str().unwrap_or("");
            if !matches!(name, "db_insert" | "db_update" | "db_delete" | "db_select" | "db_count") {
                return Err(format!("operation {i}: {name:?} can't run in a transaction (db_insert, db_update, db_delete, db_select, db_count)"));
            }
            let o = fill_ids(o, &results).map_err(|e| format!("operation {i} ({name}): {e}"))?;
            let out = plugin_op_inner(app, slug, &o).map_err(|e| format!("operation {i} ({name}): {e}"))?;
            let changed = out["updated"].as_u64().or(out["deleted"].as_u64());
            if let Some(want) = o.get("expect").filter(|w| !w.is_null()) {
                let Some(n) = changed else {
                    return Err(format!("operation {i} ({name}): `expect` is for db_update and db_delete"));
                };
                let ok = match want {
                    Value::Number(x) if x.as_u64().is_some() => x.as_u64() == Some(n),
                    Value::Object(m) if m.keys().all(|k| k == "min" || k == "max") && m.values().all(|v| v.as_u64().is_some()) => {
                        m.get("min").and_then(|v| v.as_u64()).is_none_or(|min| n >= min) && m.get("max").and_then(|v| v.as_u64()).is_none_or(|max| n <= max)
                    }
                    _ => return Err(format!("operation {i} ({name}): `expect` is a number of rows or {{\"min\": n, \"max\": n}}")),
                };
                if !ok {
                    return Err(format!("operation {i} ({name}) changed {n} rows, expected {want}; nothing was saved"));
                }
            }
            results.push(out);
        }
        Ok(results)
    });
    match r {
        Ok(results) => Ok(json!({"results": results})),
        Err(e) => Ok(json!({"error": e, "failed_op": failed})),
    }
}

/// `"$N.id"` values replaced by the id operation N inserted (an error if N inserted nothing).
fn fill_ids(v: &Value, results: &[Value]) -> Result<Value, String> {
    static REF: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^\$(\d{1,3})\.id$").unwrap());
    Ok(match v {
        Value::String(s) => match REF.captures(s) {
            Some(c) => {
                let n: usize = c[1].parse().unwrap_or(usize::MAX);
                results.get(n).and_then(|r| r.get("id").cloned()).ok_or_else(|| format!("\"{s}\" refers to operation {n}, which inserted no row before this one"))?
            }
            None => v.clone(),
        },
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| Ok((k.clone(), fill_ids(x, results)?))).collect::<Result<_, String>>()?),
        Value::Array(a) => Value::Array(a.iter().map(|x| fill_ids(x, results)).collect::<Result<_, String>>()?),
        _ => v.clone(),
    })
}

fn plugin_op_inner(app: &App, slug: &str, op: &Value) -> Result<Value, String> {
    if op["op"] == "db_transaction" {
        return transaction(app, slug, op);
    }
    let table = op["table"].as_str().unwrap_or("");
    let db = &app.db;
    let name = op["op"].as_str().unwrap_or("");
    if name == "db_create_table" {
        let cols = op["columns"].as_object().cloned().unwrap_or_default();
        let idx = op["indexes"].as_array().cloned().unwrap_or_default();
        return create_table(app, slug, table, &cols, &idx).map(|t| json!({"table": t}));
    }
    if name == "db_drop_table" {
        return drop_table(app, slug, table).map(|_| json!({"ok": true}));
    }
    let (full, cols, own) = table_for(app, slug, table)?;
    let t = db.ident(&full);
    // Writes may change what visitors see, unless the plugin says they don't (counters, logs).
    let touched = || {
        if op["affects_pages"] != false {
            crate::pagecache::content_changed_by(&format!("plugin {slug} wrote table {table}"));
        }
    };
    match name {
        "db_insert" => {
            let vals = row_values(&cols, &op["row"], own)?;
            if vals.is_empty() {
                return Err("Nothing to insert.".into());
            }
            let names = vals.iter().map(|(c, _)| db.ident(c)).collect::<Vec<_>>().join(", ");
            let mut params = Vec::new();
            let ph = vals
                .into_iter()
                .map(|(_, v)| match v {
                    Some(v) => {
                        params.push(v);
                        "?".to_string()
                    }
                    None => "NULL".to_string(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!("INSERT INTO {t} ({names}) VALUES ({ph})");
            // An existing table: its key column is `id` in any case (WooCommerce's wc_orders sets
            // it, an old table may say `ID`), or there is none (then 0).
            let key = if own { Some("id".to_string()) } else { cols.keys().find(|k| k.eq_ignore_ascii_case("id")).cloned() };
            let given = key.as_ref().and_then(|k| op["row"].get(k)).filter(|v| !v.is_null()).cloned();
            let id = if let Some(given) = given.filter(|_| !own) {
                db.execute(&sql, &params)?;
                given
            } else if db.dialect == Dialect::Postgres && key.is_none() {
                db.execute(&sql, &params)?;
                json!(0)
            } else if db.dialect == Dialect::Postgres {
                let _w = crate::reqcache::writing();
                json!(db.try_rows(&format!("{sql} RETURNING {}", db.ident(key.as_deref().unwrap_or("id"))), &params)?.first().map(|r| r.i64(0)).unwrap_or(0))
            } else {
                json!(db.insert(&sql, &params)?)
            };
            touched();
            Ok(json!({"id": id}))
        }
        "db_update" => {
            if op["where"].as_object().is_none_or(|o| o.is_empty()) {
                return Err("db_update needs a `where` (to change every row, say so with {\"id\": {\">\": 0}}).".into());
            }
            // `{"qty": {"+": -2}}` adds to the stored number in the same statement (stock, counters):
            // no read first, so two buyers can't both see the old value.
            let set_obj = op["set"].as_object().ok_or("`set` must be an object of column: value.")?;
            let mut plain = Map::new();
            let mut adds = Vec::new();
            for (c, v) in set_obj {
                match v.as_object().filter(|o| o.len() == 1 && (o.contains_key("+") || o.contains_key("-"))) {
                    Some(o) => {
                        let (sign, n) = o.iter().next().unwrap();
                        let kind = col_type(&cols, c)?;
                        if kind != "int" && kind != "float" && kind != "decimal" {
                            return Err(format!("{c}: only number columns can be added to."));
                        }
                        let n = to_val(kind, n).map_err(|e| format!("{c}: {e}"))?.ok_or_else(|| format!("{c}: a number to add"))?;
                        adds.push((c.clone(), if sign == "+" { "+" } else { "-" }, n));
                    }
                    None => {
                        plain.insert(c.clone(), v.clone());
                    }
                }
            }
            let vals = row_values(&cols, &Value::Object(plain), own)?;
            if vals.is_empty() && adds.is_empty() {
                return Err("Nothing to change.".into());
            }
            let mut params = Vec::new();
            let mut set: Vec<String> = vals
                .into_iter()
                .map(|(c, v)| match v {
                    Some(v) => {
                        params.push(v);
                        format!("{} = ?", db.ident(&c))
                    }
                    None => format!("{} = NULL", db.ident(&c)),
                })
                .collect();
            for (c, sign, n) in adds {
                // SQLite turns a whole number that passes the 64-bit limit into a decimal without
                // a word (MySQL and Postgres refuse): there, the limit is checked and abs() of the
                // smallest number raises SQLite's "integer overflow" so the update fails too.
                let delta = match (&n, sign) {
                    (Val::Int(v), "+") => Some(*v),
                    (Val::Int(v), _) => v.checked_neg(),
                    _ => None,
                };
                match delta.filter(|d| db.dialect == Dialect::Sqlite && *d != 0) {
                    Some(d) => {
                        let (cmp, limit) = if d > 0 { (">", i64::MAX - d) } else { ("<", i64::MIN - d) };
                        params.push(Val::Int(limit));
                        params.push(Val::Int(d));
                        set.push(format!("{0} = CASE WHEN COALESCE({0}, 0) {cmp} ? THEN abs(-9223372036854775807 - 1) ELSE COALESCE({0}, 0) + ? END", db.ident(&c)));
                    }
                    None => {
                        params.push(n);
                        set.push(format!("{0} = COALESCE({0}, 0) {sign} ?", db.ident(&c)));
                    }
                }
            }
            let set = set.join(", ");
            let w = where_clause(app, &cols, &op["where"], &mut params)?;
            let n = db.execute(&format!("UPDATE {t} SET {set}{w}"), &params)?;
            touched();
            Ok(json!({"updated": n}))
        }
        "db_delete" => {
            if op["where"].as_object().is_none_or(|o| o.is_empty()) {
                return Err("db_delete needs a `where` (to empty the table, use {\"id\": {\">\": 0}}).".into());
            }
            let mut params = Vec::new();
            let w = where_clause(app, &cols, &op["where"], &mut params)?;
            let n = db.execute(&format!("DELETE FROM {t}{w}"), &params)?;
            touched();
            Ok(json!({"deleted": n}))
        }
        "db_count" => {
            let mut params = Vec::new();
            let w = where_clause(app, &cols, &op["where"], &mut params)?;
            Ok(json!({"value": db.try_rows(&format!("SELECT COUNT(*) FROM {t}{w}"), &params)?.first().map(|r| r.i64(0)).unwrap_or(0)}))
        }
        "db_select" => {
            let mut params = Vec::new();
            let w = where_clause(app, &cols, &op["where"], &mut params)?;
            let first = cols.keys().next().map(String::as_str).unwrap_or("id");
            let order_col = op["order_by"].as_str().unwrap_or(if cols.contains_key("id") { "id" } else { first });
            col_type(&cols, order_col)?;
            let dir = if op["order"].as_str().is_some_and(|o| o.eq_ignore_ascii_case("desc")) { "DESC" } else { "ASC" };
            let limit = op["limit"].as_i64().unwrap_or(100).clamp(1, MAX_ROWS);
            let offset = op["offset"].as_i64().unwrap_or(0).max(0);
            let names: Vec<String> = cols.keys().cloned().collect();
            // Postgres hands timestamps, enums and other types RustPress doesn't read as text.
            let list = names
                .iter()
                .map(|c| match cols[c].as_str() {
                    Some("text") if !own && db.dialect == Dialect::Postgres => format!("CAST({0} AS TEXT) AS {0}", db.ident(c)),
                    _ => db.ident(c),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let rows = db.try_rows(&format!("SELECT {list} FROM {t}{w} ORDER BY {} {dir} LIMIT {limit} OFFSET {offset}", db.ident(order_col)), &params)?;
            let out: Vec<Value> = rows
                .iter()
                .map(|r| {
                    let mut o = Map::new();
                    for (i, c) in names.iter().enumerate() {
                        let ty = cols[c].as_str().unwrap_or("text");
                        o.insert(c.clone(), from_val(ty, r.0.get(i).unwrap_or(&Val::Null)));
                    }
                    Value::Object(o)
                })
                .collect();
            Ok(json!({"rows": out}))
        }
        other => Err(format!("Unknown database operation “{other}”.")),
    }
}

// ---------------------------------------------------------------- plugin data

#[derive(Default)]
pub struct PluginData {
    pub options: Vec<String>,
    pub tables: Vec<(String, i64)>,
    pub meta: Vec<(&'static str, String, i64)>,
    pub cron: usize,
    /// Bytes in the plugin's private files folder.
    pub files: u64,
}

impl PluginData {
    pub fn is_empty(&self) -> bool {
        self.options.is_empty() && self.tables.is_empty() && self.meta.is_empty() && self.cron == 0 && self.files == 0
    }

    pub fn summary(&self) -> String {
        let mut p = Vec::new();
        if !self.tables.is_empty() {
            p.push(format!("{} table(s) ({} rows)", self.tables.len(), self.tables.iter().map(|t| t.1).sum::<i64>()));
        }
        if !self.options.is_empty() {
            p.push(format!("{} setting(s)", self.options.len()));
        }
        if !self.meta.is_empty() {
            p.push(format!("{} metadata value(s)", self.meta.iter().map(|m| m.2).sum::<i64>()));
        }
        if self.cron > 0 {
            p.push(format!("{} scheduled task(s)", self.cron));
        }
        if self.files > 0 {
            p.push(format!("{} of files", crate::util::size_format(self.files)));
        }
        if p.is_empty() {
            "no data".into()
        } else {
            p.join(", ")
        }
    }
}

const META_TABLES: &[(&str, &str)] = &[("posts", "{postmeta}"), ("users", "{usermeta}"), ("terms", "{termmeta}"), ("comments", "{commentmeta}")];

/// What a plugin stored: options named after it, its tables, metadata keys named after it
/// (`_my_plugin_…` too) and its scheduled tasks.
pub fn plugin_data(app: &App, slug: &str) -> PluginData {
    use crate::plugins::permissions::{control_option, named_after, own_hook, own_option, secret_option};
    let mut d = PluginData::default();
    if slug.len() < 3 {
        return d; // too short to tell its data from anyone else's
    }
    let pat = format!("%{}%", like_escape(&slug.replace('-', "_")));
    let pat2 = format!("%{}%", like_escape(slug));
    let like = "(option_name LIKE ?1 ESCAPE '!' OR option_name LIKE ?2 ESCAPE '!')";
    d.options = app
        .db
        .rows(&format!("SELECT option_name FROM {{options}} WHERE {like}"), &crate::db::params![pat, pat2])
        .iter()
        .map(|r| r.str(0))
        // Named after the plugin itself: what it took over from another plugin (takes_over)
        // stays, the site may switch back.
        .filter(|n| own_option(slug, n.trim_start_matches('_')) && named_after(slug, n.trim_start_matches('_')))
        // Never the core's, whatever the plugin is called: with table prefix `shop_` the roles
        // are `shop_user_roles`, which plugin `shop` would otherwise take with it.
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            !control_option(&l) && !secret_option(&l)
        })
        .collect();
    let reg = app.opt_json(REGISTRY);
    for (short, e) in reg.as_object().into_iter().flatten() {
        if e["slug"] == slug && app.db.table_exists(short) {
            let full = app.db.t(short);
            d.tables.push((full.clone(), app.db.query_i64(&format!("SELECT COUNT(*) FROM {}", app.db.ident(&full)), &[])));
        }
    }
    for (kind, table) in META_TABLES {
        let q = format!("SELECT meta_key, COUNT(*) FROM {table} WHERE meta_key LIKE ?1 ESCAPE '!' OR meta_key LIKE ?2 ESCAPE '!' GROUP BY meta_key");
        for r in app.db.rows(&q, &crate::db::params![pat, pat2]) {
            // Keys under the table prefix are the core's (`shop_capabilities`, `shop_user_level`
            // with prefix `shop_`): kept, as are roles and sessions whatever they're called.
            let l = r.str(0).to_ascii_lowercase();
            let core = l.starts_with(&app.db.prefix.to_ascii_lowercase()) || ["capabilities", "user_level", "session_tokens", "user-settings"].iter().any(|k| l.contains(k));
            if !core && own_option(slug, r.str(0).trim_start_matches('_')) && named_after(slug, r.str(0).trim_start_matches('_')) {
                d.meta.push((kind, r.str(0), r.i64(1)));
            }
        }
    }
    d.cron = crate::cron::list(app).iter().filter(|e| own_hook(slug, &e.hook) && named_after(slug, &e.hook)).count();
    d.files = crate::plugins::files::dir(app, slug).map(|p| crate::plugins::files::size_of(&p)).unwrap_or(0);
    d
}

/// Delete everything `plugin_data` found, and the plugin's own settings in RustPress.
pub fn remove_plugin_data(app: &App, slug: &str) -> PluginData {
    let d = plugin_data(app, slug);
    for (t, _) in &d.tables {
        if let Err(e) = app.db.batch(&format!("DROP TABLE IF EXISTS {}", app.db.ident(t))) {
            crate::logs::error("database", &format!("dropping {t}: {e}"));
        }
    }
    let mut reg = app.opt_json(REGISTRY);
    if let Some(o) = reg.as_object_mut() {
        o.retain(|_, e| e["slug"] != slug);
    }
    app.update_option_json(REGISTRY, &reg);
    for o in &d.options {
        app.delete_option(o);
    }
    for (kind, key, _) in &d.meta {
        let table = META_TABLES.iter().find(|(k, _)| k == kind).map(|(_, t)| *t).unwrap_or("{postmeta}");
        let _ = app.db.execute(&format!("DELETE FROM {table} WHERE meta_key=?1"), &crate::db::params![key.clone()]);
    }
    for e in crate::cron::list(app).into_iter().filter(|e| crate::plugins::permissions::own_hook(slug, &e.hook) && crate::plugins::permissions::named_after(slug, &e.hook)) {
        crate::cron::unschedule(app, e.timestamp, &e.hook, &e.args);
    }
    if let Some(dir) = crate::plugins::files::dir(app, slug) {
        let _ = std::fs::remove_dir_all(dir);
    }
    crate::plugins::scope::save_owner_scope(app, slug, None);
    let mut known = app.opt_json(KNOWN);
    if let Some(a) = known.as_array_mut() {
        a.retain(|s| s != slug);
        app.update_option_json(KNOWN, &known);
    }
    crate::pagecache::content_changed_by(&format!("data of plugin {slug} removed"));
    crate::logs::warning("database", &format!("Removed the data of plugin {slug}: {}", d.summary()));
    d
}

/// Remember that a plugin was active here (on activation).
pub fn note_plugin(app: &App, slug: &str) {
    let mut known = app.opt_json(KNOWN);
    if !known.is_array() {
        known = json!([]);
    }
    if !known.as_array().is_some_and(|a| a.iter().any(|s| s == slug)) {
        known.as_array_mut().unwrap().push(json!(slug));
        app.update_option_json(KNOWN, &known);
    }
}

/// Data of plugins that are no longer installed.
pub fn leftovers(app: &App) -> Vec<(String, PluginData)> {
    let installed: std::collections::HashSet<String> = app.plugins.discover(app).into_iter().map(|p| p.slug).collect();
    let mut slugs: Vec<String> = app.opt_json(KNOWN).as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect();
    for e in app.opt_json(REGISTRY).as_object().into_iter().flatten().map(|(_, e)| e) {
        if let Some(s) = e["slug"].as_str() {
            slugs.push(s.to_string());
        }
    }
    slugs.sort();
    slugs.dedup();
    slugs.into_iter().filter(|s| !installed.contains(s)).map(|s| (s.clone(), plugin_data(app, &s))).filter(|(_, d)| !d.is_empty()).collect()
}

/// Tables with the site's prefix that neither the core nor a plugin owns (an imported site's
/// plugins, or older versions): listed for the owner, never removed automatically.
pub fn unknown_tables(app: &App) -> Vec<(String, i64)> {
    schema(app).into_iter().filter(|t| t.owner == "unknown").map(|t| (t.name, t.rows)).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn like_escape_is_literal() {
        assert_eq!(super::like_escape("_transient_timeout_"), "!_transient!_timeout!_");
        assert_eq!(super::like_escape("50%!"), "50!%!!");
    }
}

#[cfg(test)]
mod analyze_tests {
    /// Statistics refresh works on every database (run after imports and seeding).
    #[test]
    fn analyze_runs_everywhere() {
        let app = crate::testsite::site("dbtools-analyze");
        super::analyze(&app).unwrap();
    }
}

#[cfg(test)]
mod registry_tests {
    use serde_json::json;

    /// The parsed registry is reused, yet a change to it (any writer) shows at once.
    #[test]
    fn registry_cache_follows_changes() {
        let app = crate::testsite::site("dbtools-registry");
        let cols = json!({"title": "string"});
        super::create_table(&app, "zz-reg", "items", cols.as_object().unwrap(), &[]).unwrap();
        assert_eq!(super::plugin_table(&app, "zz-reg", "items").unwrap().1, vec![("title".to_string(), "string".to_string())]);
        // Rewrite the record directly: another column, then the table handed to another plugin.
        let mut reg = app.opt_json(super::REGISTRY);
        reg["p_zz_reg_items"]["columns"]["n"] = json!("int");
        app.update_option_json(super::REGISTRY, &reg);
        assert_eq!(super::plugin_table(&app, "zz-reg", "items").unwrap().1.len(), 2);
        reg["p_zz_reg_items"]["slug"] = json!("zz-other");
        app.update_option_json(super::REGISTRY, &reg);
        assert!(super::plugin_table(&app, "zz-reg", "items").is_none());
        reg["p_zz_reg_items"]["slug"] = json!("zz-reg");
        app.update_option_json(super::REGISTRY, &reg);
        super::drop_table(&app, "zz-reg", "items").unwrap();
        assert!(super::plugin_table(&app, "zz-reg", "items").is_none());
    }

    /// Two sites in one process share the parsed cache but never each other's tables: the
    /// physical name keeps each site's prefix, ownership follows each site's own record, and
    /// cycling past the cache's slots changes nothing.
    #[test]
    fn registry_cache_keeps_sites_apart() {
        let a = crate::testsite::site("dbtools-reg-a");
        let b = crate::testsite::site("dbtools-reg-b");
        let cols = json!({"title": "string"});
        super::create_table(&a, "zz-a", "items", cols.as_object().unwrap(), &[]).unwrap();
        // B records the same table as another plugin's, PHP-serialized like a moved site.
        let mut reg = a.opt_json(super::REGISTRY);
        reg["p_zz_a_items"]["slug"] = json!("zz-b");
        b.update_option(super::REGISTRY, &crate::util::php_serialize(&reg));
        for i in 0..6 {
            reg["p_zz_a_items"]["columns"][format!("c{i}")] = json!("int");
            b.update_option(super::REGISTRY, &crate::util::php_serialize(&reg));
            assert!(super::plugin_table(&b, "zz-a", "items").is_none());
            assert!(super::plugin_table(&b, "zz-b", "items").is_none());
            assert_eq!(super::plugin_table(&a, "zz-a", "items").unwrap().1.len(), 1);
        }
        // The same record text on both sites: each still gets its own table (own prefix or database).
        b.update_option(super::REGISTRY, &a.opt(super::REGISTRY));
        let (ta, tb) = (super::plugin_table(&a, "zz-a", "items").unwrap().0, super::plugin_table(&b, "zz-a", "items").unwrap().0);
        assert_eq!(ta, a.db.t("p_zz_a_items"));
        assert_eq!(tb, b.db.t("p_zz_a_items"));
        super::drop_table(&a, "zz-a", "items").unwrap();
        assert!(super::plugin_table(&a, "zz-a", "items").is_none());
    }

    /// Timing, run by hand: `cargo test --release registry_lookup_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn registry_lookup_cost() {
        let app = crate::testsite::site("dbtools-registry-cost");
        let mut cols = serde_json::Map::new();
        for c in 0..8 {
            cols.insert(format!("column_{c}"), json!(if c % 2 == 0 { "int" } else { "text" }));
        }
        for p in 0..5 {
            for t in 0..4 {
                super::create_table(&app, &format!("plug{p}"), &format!("table{t}"), &cols, &[]).unwrap();
            }
        }
        let n = 20_000;
        let start = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(super::table_for(&app, "plug2", "table3").unwrap());
        }
        println!("table_for: {:.1} µs/op", start.elapsed().as_secs_f64() * 1e6 / n as f64);
    }
}

#[cfg(test)]
mod plugin_data_tests {
    /// A plugin named like the table prefix (`shop` with prefix `shop_`) never takes the core's
    /// rows with it on "remove data": the roles option and users' roles stay.
    #[test]
    fn removing_plugin_data_keeps_prefix_named_core_rows() {
        // MySQL/Postgres test sites get a fresh prefix each run (`t1a2b…_`); SQLite gets `shop_`.
        let app = crate::testsite::site_with("plugin-data-prefix", |c| {
            if c.table_prefix == crate::config::DEFAULT_PREFIX {
                c.table_prefix = "shop_".into();
            }
        });
        let slug = app.db.prefix.trim_end_matches('_').to_string();
        let own = format!("{slug}_color");
        app.update_option(&own, "red");
        let d = super::plugin_data(&app, &slug);
        assert!(d.options.contains(&own), "{:?}", d.options);
        assert!(!d.options.iter().any(|o| o.ends_with("user_roles")), "{:?}", d.options);
        assert!(!d.meta.iter().any(|(_, k, _)| k.contains("capabilities") || k.contains("user_level")), "{:?}", d.meta);
        super::remove_plugin_data(&app, &slug);
        assert!(!app.opt(&format!("{slug}_user_roles")).is_empty(), "roles kept");
        let caps = format!("{slug}_capabilities");
        assert!(app.db.query_i64("SELECT COUNT(*) FROM {usermeta} WHERE meta_key=?1", &crate::db::params![caps]) > 0, "users keep their roles");
        assert!(app.opt(&own).is_empty());
    }
}
