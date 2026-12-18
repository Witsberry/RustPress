//! `$wpdb` for WordPress plugins ported to RustPress: SQL from a plugin, checked and run safely.
//!
//! The statement is parsed (MySQL syntax, as WordPress plugins write it) and checked on the syntax
//! tree, never as text:
//!
//! * one statement;
//! * CREATE TABLE (dbDelta) makes or extends one of the plugin's own tables (`{prefix}name` →
//!   the plugin table `name`, typed columns; an auto-increment primary key must be `id`);
//! * SELECT, INSERT, UPDATE and DELETE on the plugin's own tables; SELECT (only) on the content
//!   tables (posts, postmeta, terms, term_taxonomy, term_relationships, termmeta, comments,
//!   commentmeta) with the `content:read` permission. Never users, usermeta or options;
//!   `post_password` and commenters' emails and IP addresses are never read (`*` leaves them out);
//! * only portable functions (COUNT, SUM, AVG, MIN, MAX, LOWER, UPPER, COALESCE/IFNULL, ABS,
//!   ROUND, LENGTH, CONCAT, DATE, YEAR, MONTH, DAY; NOW()/CURDATE() are filled in by the core);
//! * every string literal becomes a bound parameter, so the SQL that runs contains no text from
//!   the plugin's values, and identifiers are written the way this database reads them.
//!
//! The same plugin code then runs on SQLite, MySQL and PostgreSQL. Values come back as strings,
//! like WordPress's.

use crate::app::App;
use crate::db::{Dialect, Val};
use serde_json::{json, Map, Value};
use sqlparser::ast::{self, Expr, Ident, ObjectName, Query, SelectItem, SetExpr, Statement, TableFactor, Value as SqlValue};
use sqlparser::dialect::MySqlDialect;
use sqlparser::parser::Parser;
use std::ops::ControlFlow;

/// Content tables plugins may read, with the columns `*` stands for.
const CORE_TABLES: &[(&str, &[&str])] = &[
    (
        "posts",
        &[
            "ID",
            "post_author",
            "post_date",
            "post_date_gmt",
            "post_content",
            "post_title",
            "post_excerpt",
            "post_status",
            "comment_status",
            "ping_status",
            "post_name",
            "post_modified",
            "post_modified_gmt",
            "post_parent",
            "guid",
            "menu_order",
            "post_type",
            "post_mime_type",
            "comment_count",
        ],
    ),
    ("postmeta", &["meta_id", "post_id", "meta_key", "meta_value"]),
    ("terms", &["term_id", "name", "slug", "term_group"]),
    ("term_taxonomy", &["term_taxonomy_id", "term_id", "taxonomy", "description", "parent", "count"]),
    ("term_relationships", &["object_id", "term_taxonomy_id", "term_order"]),
    ("termmeta", &["meta_id", "term_id", "meta_key", "meta_value"]),
    (
        "comments",
        &[
            "comment_ID",
            "comment_post_ID",
            "comment_author",
            "comment_author_url",
            "comment_date",
            "comment_date_gmt",
            "comment_content",
            "comment_karma",
            "comment_approved",
            "comment_type",
            "comment_parent",
            "user_id",
        ],
    ),
    ("commentmeta", &["meta_id", "comment_id", "meta_key", "meta_value"]),
];

/// The content tables' numeric columns.
const CORE_NUMERIC: &[&str] = &[
    "ID",
    "post_author",
    "post_parent",
    "menu_order",
    "comment_count",
    "meta_id",
    "post_id",
    "term_id",
    "term_group",
    "term_taxonomy_id",
    "parent",
    "count",
    "object_id",
    "term_order",
    "comment_ID",
    "comment_post_ID",
    "comment_karma",
    "comment_parent",
    "user_id",
    "comment_id",
];

/// Columns no plugin reads through SQL.
pub const SECRET_COLUMNS: &[&str] = &["post_password", "comment_author_email", "comment_author_ip", "comment_agent", "user_pass", "user_activation_key", "user_email", "option_value"];

const FUNCTIONS: &[&str] = &[
    "count",
    "sum",
    "avg",
    "min",
    "max",
    "lower",
    "upper",
    "coalesce",
    "ifnull",
    "abs",
    "round",
    "length",
    "char_length",
    "concat",
    "now",
    "curdate",
    "current_date",
    "current_timestamp",
    "date",
    "year",
    "month",
    "day",
];

#[derive(Clone)]
enum Owner {
    /// The plugin's table: physical name, its columns (id first) and the numeric ones.
    Plugin(String, Vec<String>, Vec<String>),
    /// A content table: physical name and its readable columns.
    Core(String, Vec<String>),
}

pub struct Outcome {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub rows_affected: u64,
    pub insert_id: i64,
}

fn err<T>(m: impl Into<String>) -> Result<T, String> {
    Err(m.into())
}

/// What a table name in the plugin's SQL refers to.
fn resolve_table(app: &App, slug: &str, name: &str) -> Result<Owner, String> {
    let prefix = app.db.prefix.clone();
    let lower = name.to_ascii_lowercase();
    // `wp_` is what ported code sometimes hard-codes; the site's prefix is what $wpdb->prefix says.
    let logical = lower.strip_prefix(&prefix.to_ascii_lowercase()).or_else(|| lower.strip_prefix("wp_")).unwrap_or(&lower).to_string();
    if let Some((t, cols)) = CORE_TABLES.iter().find(|(t, _)| *t == logical) {
        return Ok(Owner::Core(app.db.t(t), cols.iter().map(|c| c.to_string()).collect()));
    }
    if ["users", "usermeta", "options", "sitemeta", "site", "blogs"].contains(&logical.as_str()) {
        return err(format!("“{name}” can't be read or written with SQL. Use get_users / get_option / update_option instead."));
    }
    // A table the plugin names that exists wins over an own table of the same name (an earlier
    // version's dbDelta made one in its place, empty, on moved sites).
    let named = if crate::dbtools::own_wins(app, slug, &logical) { None } else { adopted(app, slug, &logical) };
    if let Some(Ok(o)) = named {
        return Ok(o);
    }
    match crate::dbtools::plugin_table(app, slug, &logical) {
        Some((full, cols)) => {
            let numeric = std::iter::once("id".to_string()).chain(cols.iter().filter(|(_, t)| matches!(t.as_str(), "int" | "float" | "bool")).map(|(c, _)| c.clone())).collect();
            Ok(Owner::Plugin(full, std::iter::once("id".to_string()).chain(cols.into_iter().map(|(c, _)| c)).collect(), numeric))
        }
        None => match named {
            Some(Ok(o)) => Ok(o),
            Some(Err(e)) => err(e),
            None => err(format!("There's no table “{name}” for this plugin. Create it first (dbDelta / CREATE TABLE {prefix}{logical} …).")),
        },
    }
}

/// A table already in the database that the plugin names in its manifest (`"tables"`, with the
/// "tables" permission): its columns as the database has them. Never a core table, one another
/// plugin created, or one of the private tables. None: not named by the plugin.
fn adopted(app: &App, slug: &str, logical: &str) -> Option<Result<Owner, String>> {
    Some(adopted_columns(app, slug, logical)?.map(|(full, cols)| {
        let numeric = cols.iter().filter(|(_, t)| *t != "text").map(|(c, _)| c.clone()).collect();
        Owner::Plugin(full, cols.into_iter().map(|(c, _)| c).collect(), numeric)
    }))
}

type Found = Option<(String, Vec<(String, &'static str)>)>;
type Kept = std::collections::HashMap<(String, String), (std::time::Instant, Found)>;
/// Column lists of existing tables plugins name, kept a minute (`adopted_columns`).
static ADOPTED_KEPT: std::sync::LazyLock<parking_lot::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);

/// Whether the plugin may use `logical` as a table in an existing format: named in its manifest
/// (`"tables"`), with the "tables" permission, and never a core, private or another plugin's
/// table. None: the plugin doesn't name it.
fn adoptable(app: &App, slug: &str, logical: &str) -> Option<Result<(), String>> {
    let info = app.plugins.find(app, slug)?;
    let named = info.manifest.tables.iter().any(|t| match t.strip_suffix('*') {
        Some(p) => !p.is_empty() && logical.starts_with(p),
        None => t == logical,
    });
    if !named {
        return None;
    }
    if !crate::plugins::permissions::has(&info.manifest.permissions, "tables") {
        return Some(Err(crate::plugins::permissions::denied(slug, "tables", &format!("use the table “{logical}”"))));
    }
    if logical.is_empty()
        || logical.len() > 60
        || crate::db::TABLES.iter().any(|t| logical == *t || logical.starts_with(&format!("{t}_")))
        || logical.starts_with("p_")
        || logical.starts_with("rp_")
        // Lowercase only: SQLite (and MySQL with lower_case_table_names) reads `uSERS` as `users`.
        || !logical.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return Some(Err(format!("“{logical}” belongs to the core or another plugin.")));
    }
    // Another install sharing the database under a longer prefix (`wp_shop_`, multisite's
    // `wp_2_`): its core tables look like plugin tables from here (`shop_usermeta`).
    if WP_CORE_TABLES.iter().any(|t| logical.ends_with(&format!("_{t}")) || logical.contains(&format!("_{t}_"))) {
        return Some(Err(format!("“{logical}” looks like another site's core table.")));
    }
    Some(Ok(()))
}

/// Any `<stem>_` of the name that is another site's prefix (it has an options table): its
/// plugins' tables are that site's too.
fn other_site(app: &App, logical: &str) -> bool {
    logical.match_indices('_').any(|(i, _)| {
        let options = app.db.t(&format!("{}options", &logical[..=i]));
        columns_of(&app.db, &options).map(|r| !r.is_empty()).unwrap_or(true)
    })
}

/// A column of a table a plugin creates in an existing format (`create_adopted`).
pub struct NewColumn {
    pub name: String,
    /// The column type as this database writes it.
    pub sql: String,
    /// The auto-increment key.
    pub auto: bool,
    /// A plain number or text default (`DEFAULT 'pending'`), already checked.
    pub default: Option<String>,
}

/// The longest index MySQL takes (InnoDB, utf8mb4: 4 bytes a character).
const MAX_INDEX_BYTES: usize = 3072;

/// The bytes an index entry of this column takes in MySQL (text indexed by its first 191
/// characters).
fn index_bytes(sql: &str) -> usize {
    let n = |s: &str| s.split_once('(').and_then(|(_, r)| r.trim_end_matches(')').split(',').next()?.trim().parse::<usize>().ok());
    if sql.starts_with("VARCHAR") {
        n(sql).unwrap_or(191) * 4
    } else if sql.contains("TEXT") {
        191 * 4
    } else if sql.starts_with("DECIMAL") {
        n(sql).map_or(16, |p| p / 2 + 1)
    } else {
        8
    }
}

/// An index on `full` over `on`, under a name that is the same every time and unique in the
/// database (Postgres and SQLite share one namespace for all tables' indexes).
fn index_sql(db: &crate::db::Db, full: &str, unique: bool, on: &[String], cols: &[NewColumn]) -> String {
    let name = format!("rpx_{}", &crate::util::sha256_hex(format!("{full}|{unique}|{}", on.join(",")).as_bytes())[..20]);
    let list = on
        .iter()
        .map(|c| {
            // MySQL indexes text by a prefix.
            let text = cols.iter().any(|x| &x.name == c && x.sql.contains("TEXT"));
            if text && db.dialect == Dialect::Mysql {
                format!("{}(191)", db.ident(c))
            } else {
                db.ident(c)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let u = if unique { "UNIQUE " } else { "" };
    match db.dialect {
        Dialect::Mysql => format!("CREATE {u}INDEX {} ON {} ({list})", db.ident(&name), db.ident(full)),
        _ => format!("CREATE {u}INDEX IF NOT EXISTS {} ON {} ({list})", db.ident(&name), db.ident(full)),
    }
}

/// ` DEFAULT …` for a column; MySQL takes a text column's default only as an expression.
fn default_sql(db: &crate::db::Db, c: &NewColumn) -> String {
    match &c.default {
        Some(d) if !c.auto && c.sql.contains("TEXT") && db.dialect == Dialect::Mysql => format!(" DEFAULT ({d})"),
        Some(d) if !c.auto => format!(" DEFAULT {d}"),
        _ => String::new(),
    }
}

/// CREATE TABLE (dbDelta, `rp.db.createTable`) for a table the plugin names in its manifest:
/// the table itself (`{prefix}wc_orders`) in the format given, as WordPress would make it, so
/// the plugin finds it where a moved site has it. Exists: adds the columns it lacks (never
/// changes or drops one); its indexes only if this plugin made the table. An own table an
/// earlier version made in its place (`p_<slug>_wc_orders`) is moved to the name. Tables it
/// makes count with its own (at most 32) and go with its data. `types`: as declared to `rp.db`.
/// None: the plugin doesn't name it.
#[allow(clippy::too_many_arguments)]
pub fn create_adopted(
    app: &App,
    slug: &str,
    logical: &str,
    cols: &[NewColumn],
    primary: &[String],
    indexes: &[(bool, Vec<String>)],
    types: Option<&Map<String, Value>>,
) -> Option<Result<String, String>> {
    let allowed = adoptable(app, slug, logical)?;
    Some(allowed.and_then(|_| {
        let db = &app.db;
        let full = db.t(logical);
        // Postgres cuts longer names short, and would then never find the table again.
        if full.len() > 63 {
            return Err(format!("“{full}” is longer than 63 characters; use a shorter table name."));
        }
        if other_site(app, logical) {
            return Err(format!("“{logical}” belongs to another site in this database."));
        }
        if cols.is_empty() || cols.len() > 64 {
            return Err("Declare between 1 and 64 columns.".into());
        }
        for c in cols {
            let ok = !c.name.is_empty()
                && c.name.len() <= 64
                && c.name.starts_with(|ch: char| ch.is_ascii_lowercase() || ch == '_')
                && c.name.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_');
            if !ok {
                return Err(format!("“{}” isn't a valid column name (lowercase letters, digits and _).", c.name));
            }
            if SECRET_COLUMNS.contains(&c.name.as_str()) {
                return Err(format!("“{}” is the name of a private core column; pick another name.", c.name));
            }
        }
        if cols.iter().filter(|c| c.auto).count() > 1 {
            return Err("A table can have one auto-increment column.".into());
        }
        let col = |n: &String| cols.iter().find(|c| &c.name == n);
        if let Some(n) = primary.iter().chain(indexes.iter().flat_map(|(_, i)| i)).find(|n| col(n).is_none()) {
            return Err(format!("Key on unknown column “{n}”."));
        }
        for on in std::iter::once(primary).chain(indexes.iter().map(|(_, i)| i.as_slice())) {
            let bytes: usize = on.iter().filter_map(col).map(|c| index_bytes(&c.sql)).sum();
            if on.len() > 16 || bytes > MAX_INDEX_BYTES {
                return Err(format!("The key on ({}) is too long for MySQL (at most 16 columns and {MAX_INDEX_BYTES} bytes, 4 a character); key fewer or shorter columns.", on.join(", ")));
            }
        }
        // Another plugin made this name while this one still has its own table: keep to that.
        if crate::dbtools::own_wins(app, slug, logical) {
            return Ok(crate::dbtools::plugin_table(app, slug, logical).map(|(f, _)| f).unwrap_or(full));
        }
        let mut existing = columns_of(db, &full)?;
        let mut made = crate::dbtools::named_creator(app, logical).as_deref() == Some(slug);
        if existing.is_empty() {
            crate::dbtools::room_for_table(app, slug, logical)?;
            if let Some((own, _)) = crate::dbtools::plugin_table(app, slug, logical) {
                // Made by an earlier version as the plugin's own table: move it, data and all.
                db.batch(&format!("ALTER TABLE {} RENAME TO {}", db.ident(&own), db.ident(&full)))?;
                crate::dbtools::note_named(app, slug, logical, types, true)?;
                existing = columns_of(db, &full)?;
                made = true;
            }
        }
        if existing.is_empty() {
            let auto = match db.dialect {
                Dialect::Sqlite => "INTEGER PRIMARY KEY AUTOINCREMENT",
                Dialect::Mysql => "BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY",
                Dialect::Postgres => "BIGSERIAL PRIMARY KEY",
            };
            let mut defs: Vec<String> = cols
                .iter()
                .map(|c| {
                    let ty = if c.auto { auto.to_string() } else { c.sql.clone() };
                    // A key column is never NULL (MySQL makes it so anyway).
                    let nn = if !c.auto && primary.contains(&c.name) { " NOT NULL" } else { "" };
                    format!("{} {ty}{nn}{}", db.ident(&c.name), default_sql(db, c))
                })
                .collect();
            if !primary.is_empty() && !cols.iter().any(|c| c.auto) {
                let key = primary.iter().map(|n| if db.dialect == Dialect::Mysql && col(n).is_some_and(|c| c.sql.contains("TEXT")) { format!("{}(191)", db.ident(n)) } else { db.ident(n) });
                defs.push(format!("PRIMARY KEY ({})", key.collect::<Vec<_>>().join(", ")));
            }
            let extra = if db.dialect == Dialect::Mysql { " DEFAULT CHARSET=utf8mb4" } else { "" };
            crate::dbtools::note_named(app, slug, logical, types, false)?;
            if let Err(e) = db.batch(&format!("CREATE TABLE {} ({}){extra}", db.ident(&full), defs.join(", "))) {
                // Two activations at once: the other one made it.
                if columns_of(db, &full).map(|r| r.is_empty()).unwrap_or(true) {
                    return Err(e);
                }
            }
            made = true;
        } else {
            let have: Vec<String> = existing.iter().map(|r| r.str(0).to_ascii_lowercase()).collect();
            for c in cols.iter().filter(|c| !have.contains(&c.name)) {
                if c.auto {
                    return Err(format!("“{}” can't be added as an auto-increment column to the existing table “{logical}”.", c.name));
                }
                db.batch(&format!("ALTER TABLE {} ADD COLUMN {} {}{}", db.ident(&full), db.ident(&c.name), c.sql, default_sql(db, c)))?;
            }
            if made && types.is_some() {
                crate::dbtools::note_named(app, slug, logical, types, false)?;
            }
        }
        // Its indexes, when this plugin made the table: on every run, so one that failed or
        // was declared since is made (a moved site's table keeps the indexes it has).
        if made {
            for (unique, on) in indexes {
                if let Err(e) = db.batch(&index_sql(db, &full, *unique, on, cols)) {
                    if !e.contains("Duplicate key name") {
                        return Err(format!("The key on ({}) couldn't be made: {e}", on.join(", ")));
                    }
                }
            }
        }
        forget_adopted(logical);
        Ok(full)
    }))
}

/// Drop the kept column lists for a table whose columns just changed.
fn forget_adopted(logical: &str) {
    ADOPTED_KEPT.lock().retain(|k, _| k.1 != logical);
}

/// An existing table the plugin names (see `adopted`): physical name and its columns in order,
/// each typed int, float or text (`rp.db.*` works on it too). Kept a minute (one lookup per
/// table, not per statement).
pub fn adopted_columns(app: &App, slug: &str, logical: &str) -> Option<Result<(String, Vec<(String, &'static str)>), String>> {
    if let Err(e) = adoptable(app, slug, logical)? {
        return Some(Err(e));
    }
    let missing = || format!("There's no table “{logical}” in the database.");
    // Per database and prefix too: one process may serve several sites.
    let key = (format!("{}|{}|{slug}", app.db.description, app.db.t("")), logical.to_string());
    if let Some((at, v)) = ADOPTED_KEPT.lock().get(&key) {
        if at.elapsed() < std::time::Duration::from_secs(60) {
            return Some(v.clone().ok_or_else(missing));
        }
    }
    let full = app.db.t(logical);
    let db = &app.db;
    // A failed lookup isn't kept (the next statement asks again).
    let rows = match columns_of(db, &full) {
        Ok(r) => r,
        Err(e) => return Some(Err(format!("Couldn't read the table “{logical}”: {e}"))),
    };
    if !rows.is_empty() && other_site(app, logical) {
        return Some(Err(format!("“{logical}” belongs to another site in this database.")));
    }
    let found: Found = (!rows.is_empty()).then(|| {
        let cols = rows.iter().map(|r| (r.str(0), column_kind(&r.str(1)))).collect();
        (full, cols)
    });
    let mut kept = ADOPTED_KEPT.lock();
    if kept.len() >= 1000 {
        // Old entries first; then only this plugin's, so one plugin naming many tables can't
        // empty the others' entries.
        kept.retain(|_, (at, _)| at.elapsed() < std::time::Duration::from_secs(60));
        if kept.len() >= 1000 {
            let mine = key.0.clone();
            kept.retain(|k, _| k.0 != mine);
        }
        if kept.len() >= 1000 {
            kept.clear();
        }
    }
    // Only a table found is kept: one another process makes is then seen at once.
    if found.is_some() {
        kept.insert(key, (std::time::Instant::now(), found.clone()));
    }
    Some(found.ok_or_else(missing))
}

/// A database column type as the `db_*` operations treat it, by its whole name (`enum` and
/// `point` aren't numbers): int, bool, float, decimal (exact, as text) or text.
fn column_kind(ty: &str) -> &'static str {
    let ty = ty.to_ascii_lowercase();
    match ty.split(['(', ' ']).next().unwrap_or("") {
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "int2" | "int4" | "int8" | "serial" | "bigserial" | "smallserial" => "int",
        "bool" | "boolean" => "bool",
        "float" | "double" | "real" | "float4" | "float8" => "float",
        "decimal" | "numeric" | "dec" | "fixed" => "decimal",
        _ => "text",
    }
}

/// WordPress's core tables, multisite's included: never adoptable under any prefix.
const WP_CORE_TABLES: &[&str] = &[
    "posts",
    "postmeta",
    "users",
    "usermeta",
    "terms",
    "term_taxonomy",
    "term_relationships",
    "termmeta",
    "comments",
    "commentmeta",
    "options",
    "links",
    "sitemeta",
    "site",
    "blogs",
    "blogmeta",
    "signups",
    "registration_log",
    "blog_versions",
];

/// A table's columns (name, type) as the database reports them; empty: no such table.
fn columns_of(db: &crate::db::Db, full: &str) -> Result<Vec<crate::db::Row>, String> {
    match db.dialect {
        Dialect::Sqlite => db.try_rows(&format!("SELECT name, type FROM pragma_table_info('{}')", full.replace('\'', "")), &[]),
        Dialect::Mysql => {
            db.try_rows("SELECT column_name, data_type FROM information_schema.columns WHERE table_schema=DATABASE() AND table_name=?1 ORDER BY ordinal_position", &[Val::Text(full.to_string())])
        }
        Dialect::Postgres => db.try_rows(
            "SELECT column_name, udt_name FROM information_schema.columns WHERE table_schema=current_schema() AND table_name=?1 ORDER BY ordinal_position",
            &[Val::Text(db.catalog_name(full))],
        ),
    }
}

/// Run one statement from the plugin.
pub fn run(app: &App, slug: &str, perms: &Option<Vec<String>>, sql: &str) -> Result<Outcome, String> {
    if sql.len() > 200_000 {
        return err("The statement is too long.");
    }
    let mut stmts = Parser::parse_sql(&MySqlDialect {}, sql).map_err(|e| format!("SQL syntax error: {e}"))?;
    if stmts.len() != 1 {
        return err("Send one statement at a time.");
    }
    let stmt = stmts.remove(0);
    match stmt {
        Statement::CreateTable(ct) => create_table(app, slug, &ct),
        Statement::AlterTable { .. } => err("Change a table by running its CREATE TABLE again with the new columns (dbDelta adds them)."),
        Statement::Drop { .. } | Statement::Truncate { .. } => err("Plugin tables are removed by the core when the plugin's data is deleted (Tools › Database)."),
        Statement::Query(_) | Statement::Insert(_) | Statement::Update { .. } | Statement::Delete(_) => run_dml(app, slug, perms, stmt),
        _ => err("Only CREATE TABLE, SELECT, INSERT, UPDATE and DELETE are allowed."),
    }
}

fn map_type(dt: &ast::DataType) -> Option<&'static str> {
    let s = dt.to_string().to_ascii_lowercase();
    let base = s.split(['(', ' ']).next().unwrap_or("");
    Some(match base {
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "year" => "int",
        "bool" | "boolean" | "bit" => "bool",
        "decimal" | "numeric" | "float" | "double" | "real" => "float",
        "char" | "varchar" | "enum" | "set" | "binary" | "varbinary" => "string",
        "text" | "tinytext" | "mediumtext" | "longtext" | "blob" | "tinyblob" | "mediumblob" | "longblob" => "text",
        "datetime" | "timestamp" | "date" | "time" => "datetime",
        "json" => "json",
        _ => return None,
    })
}

fn create_table(app: &App, slug: &str, ct: &ast::CreateTable) -> Result<Outcome, String> {
    let name = ct.name.0.last().map(|p| p.to_string().trim_matches(['`', '"']).to_string()).unwrap_or_default();
    let prefix = app.db.prefix.to_ascii_lowercase();
    let lower = name.to_ascii_lowercase();
    let logical = lower.strip_prefix(&prefix).or_else(|| lower.strip_prefix("wp_")).unwrap_or(&lower).to_string();
    if let Some(r) = create_named(app, slug, &logical, ct) {
        return r.map(|_| Outcome { columns: vec![], rows: vec![], rows_affected: 0, insert_id: 0 });
    }
    let mut cols = Map::new();
    for c in &ct.columns {
        let cname = c.name.value.to_ascii_lowercase();
        let auto = c.options.iter().any(|o| o.option.to_string().to_ascii_lowercase().contains("auto_increment"));
        if cname == "id" {
            continue; // every plugin table has `id`, the auto-increment key
        }
        if auto {
            return err(format!("The auto-increment key must be called `id` (it is “{}”).", c.name.value));
        }
        let ty = map_type(&c.data_type).ok_or_else(|| format!("Column “{}”: type {} isn't supported (use INT, BIGINT, DECIMAL, VARCHAR, TEXT, DATETIME, JSON…).", c.name.value, c.data_type))?;
        cols.insert(cname, json!(ty));
    }
    let mut indexes = Vec::new();
    for k in &ct.constraints {
        let text = k.to_string();
        let names: Vec<String> = match k {
            ast::TableConstraint::Index(ix) => index_names(&ix.columns)?,
            ast::TableConstraint::Unique(u) => index_names(&u.columns)?,
            ast::TableConstraint::PrimaryKey(p) => index_names(&p.columns)?,
            _ => {
                let _ = text;
                continue;
            }
        };
        let names: Vec<String> = names.into_iter().filter(|c| c != "id").collect();
        // Only indexable columns (text/json can't be): skip the rest rather than refuse the table.
        let ok: Vec<String> = names.into_iter().filter(|c| cols.get(c).and_then(|t| t.as_str()).is_some_and(|t| !matches!(t, "text" | "json"))).collect();
        if !ok.is_empty() {
            indexes.push(json!(ok));
        }
    }
    crate::dbtools::create_table(app, slug, &logical, &cols, &indexes)?;
    Ok(Outcome { columns: vec![], rows: vec![], rows_affected: 0, insert_id: 0 })
}

/// CREATE TABLE for a table the plugin names in its manifest: made as declared (`create_adopted`).
fn create_named(app: &App, slug: &str, logical: &str, ct: &ast::CreateTable) -> Option<Result<String, String>> {
    if let Err(e) = adoptable(app, slug, logical)? {
        return Some(Err(e));
    }
    let build = || -> Result<(Vec<NewColumn>, Vec<String>, Vec<(bool, Vec<String>)>), String> {
        let mut cols = Vec::new();
        let mut primary = Vec::new();
        let mut indexes = Vec::new();
        for c in &ct.columns {
            let name = c.name.value.to_ascii_lowercase();
            let opts: Vec<String> = c.options.iter().map(|o| o.option.to_string().to_ascii_uppercase()).collect();
            let auto = opts.iter().any(|o| o.contains("AUTO_INCREMENT") || o.contains("AUTOINCREMENT"));
            if opts.iter().any(|o| o.contains("PRIMARY KEY")) {
                primary.push(name.clone());
            } else if opts.iter().any(|o| o.starts_with("UNIQUE")) {
                indexes.push((true, vec![name.clone()]));
            }
            let sql = portable_type(app.db.dialect, &c.data_type)
                .ok_or_else(|| format!("Column “{}”: type {} isn't supported (use INT, BIGINT, DECIMAL, VARCHAR, TEXT, DATETIME, JSON…).", c.name.value, c.data_type))?;
            let default = c.options.iter().find_map(|o| match &o.option {
                ast::ColumnOption::Default(e) => plain_default(e),
                _ => None,
            });
            // As the column's type: numbers unquoted ('10' → 10), text quoted; else none.
            let number = sql.starts_with("BIGINT") || sql.starts_with("DECIMAL") || sql.starts_with("DOUBLE");
            let default = default.and_then(|d| {
                let bare = d.trim_matches('\'').to_string();
                match (number, d.starts_with('\'')) {
                    (true, true) => bare.parse::<f64>().ok().filter(|f| f.is_finite()).map(|_| bare),
                    (true, false) => Some(d),
                    (false, true) => Some(d),
                    (false, false) => Some(format!("'{d}'")),
                }
            });
            cols.push(NewColumn { name, sql, auto, default });
        }
        for k in &ct.constraints {
            match k {
                ast::TableConstraint::PrimaryKey(p) => primary = index_names(&p.columns)?,
                ast::TableConstraint::Unique(u) => indexes.push((true, index_names(&u.columns)?)),
                ast::TableConstraint::Index(ix) => indexes.push((false, index_names(&ix.columns)?)),
                _ => {}
            }
        }
        indexes.retain(|(_, on)| !on.is_empty());
        // The auto-increment column is the key.
        if let Some(a) = cols.iter().find(|c| c.auto) {
            primary = vec![a.name.clone()];
        }
        Ok((cols, primary, indexes))
    };
    Some(build().and_then(|(cols, primary, indexes)| create_adopted(app, slug, logical, &cols, &primary, &indexes, None).unwrap_or_else(|| Err("not named".into()))))
}

/// A column type as every database can hold it: whole numbers BIGINT, money DECIMAL(p,s) as
/// declared, text VARCHAR up to 191 characters (indexable in utf8mb4) or TEXT, dates as text
/// (`2026-01-31 12:00:00`) as RustPress's own tables keep them.
fn portable_type(d: Dialect, dt: &ast::DataType) -> Option<String> {
    let s = dt.to_string().to_ascii_lowercase();
    let base = s.split(['(', ' ']).next().unwrap_or("");
    let args: Vec<u32> = s.split_once('(').map(|(_, r)| r.trim_end_matches(|c: char| c != ')').trim_end_matches(')').split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
    let text = if d == Dialect::Mysql { "LONGTEXT" } else { "TEXT" };
    Some(match map_type(dt)? {
        "int" | "bool" => "BIGINT".into(),
        "float" if matches!(base, "decimal" | "numeric") => {
            let p = args.first().copied().unwrap_or(20).clamp(1, 65);
            let sc = args.get(1).copied().unwrap_or(if args.is_empty() { 6 } else { 0 }).min(30).min(p);
            format!("DECIMAL({p},{sc})")
        }
        "float" if d == Dialect::Postgres => "DOUBLE PRECISION".into(),
        "float" => "DOUBLE".into(),
        // Longer than 191 characters (MySQL's longest indexable in utf8mb4): text, never cut.
        "string" => match args.first().copied().filter(|_| matches!(base, "char" | "varchar")) {
            Some(n) if n > 191 => text.into(),
            n => format!("VARCHAR({})", n.unwrap_or(191).clamp(1, 191)),
        },
        "datetime" => "VARCHAR(191)".into(),
        _ => text.into(),
    })
}

/// A DEFAULT that is a plain number or short plain text, written out safely; anything else
/// (functions, expressions) is left out.
fn plain_default(e: &Expr) -> Option<String> {
    match e {
        Expr::Value(v) => match &v.value {
            SqlValue::Number(n, _) if n.parse::<f64>().is_ok_and(f64::is_finite) => Some(n.to_string()),
            SqlValue::SingleQuotedString(t) | SqlValue::DoubleQuotedString(t) if t.len() <= 191 && t.chars().all(|c| c.is_ascii_alphanumeric() || " _-.:".contains(c)) => Some(format!("'{t}'")),
            _ => None,
        },
        Expr::UnaryOp { op: ast::UnaryOperator::Minus, expr } => match expr.as_ref() {
            Expr::Value(v) if matches!(v.value, SqlValue::Number(..)) => plain_default(expr).map(|n| format!("-{n}")),
            _ => None,
        },
        _ => None,
    }
}

/// The tables a statement names, with their aliases.
fn collect_tables(stmt: &Statement) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let _ = ast::visit_relations(stmt, |r: &ObjectName| {
        out.push((r.0.last().map(|p| p.to_string()).unwrap_or_default().trim_matches(['`', '"']).to_string(), None));
        ControlFlow::<()>::Continue(())
    });
    out
}

fn ident_name(i: &Ident) -> String {
    i.value.clone()
}

/// An allowlist of what a plugin's statement may contain (anything not named here is refused):
/// plain SELECT / UNION / subqueries over real tables, a fixed set of expressions and literals.
struct Guard(Option<String>, usize);

/// The SELECTs of a query body (union arms included), without descending into subqueries.
fn selects(b: &SetExpr) -> Vec<&ast::Select> {
    match b {
        SetExpr::Select(s) => vec![s.as_ref()],
        SetExpr::SetOperation { left, right, .. } => {
            let mut v = selects(left);
            v.extend(selects(right));
            v
        }
        SetExpr::Query(q) => selects(&q.body),
        _ => vec![],
    }
}

impl Guard {
    fn no(&mut self, what: &str) -> ControlFlow<()> {
        self.0 = Some(format!("{what} isn't allowed in plugin SQL."));
        ControlFlow::Break(())
    }
}

/// USING and NATURAL compare columns without naming them (an oracle for secret ones).
fn using_or_natural(joins: &[ast::Join]) -> bool {
    use ast::{JoinConstraint as C, JoinOperator as O};
    joins.iter().any(|j| {
        let c = match &j.join_operator {
            O::Join(c)
            | O::Inner(c)
            | O::Left(c)
            | O::LeftOuter(c)
            | O::Right(c)
            | O::RightOuter(c)
            | O::FullOuter(c)
            | O::Semi(c)
            | O::LeftSemi(c)
            | O::RightSemi(c)
            | O::Anti(c)
            | O::LeftAnti(c)
            | O::RightAnti(c) => Some(c),
            _ => None,
        };
        matches!(c, Some(C::Using(_) | C::Natural)) || {
            let t = j.to_string().to_ascii_uppercase();
            t.contains("NATURAL ") || t.contains(" USING")
        }
    })
}

fn body_ok(b: &SetExpr) -> bool {
    match b {
        SetExpr::Select(s) => {
            s.into.is_none()
                && s.optimizer_hints.is_empty()
                && s.select_modifiers.is_none()
                && s.exclude.is_none()
                && s.lateral_views.is_empty()
                && s.named_window.is_empty()
                && s.qualify.is_none()
                && s.connect_by.is_empty()
                && s.prewhere.is_none()
                && s.cluster_by.is_empty()
                && s.distribute_by.is_empty()
                && s.sort_by.is_empty()
                && s.projection.iter().all(|p| matches!(p, SelectItem::UnnamedExpr(_) | SelectItem::ExprWithAlias { .. } | SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(..)))
        }
        SetExpr::SetOperation { left, right, .. } => body_ok(left) && body_ok(right),
        SetExpr::Query(q) => body_ok(&q.body),
        SetExpr::Values(_) => true,
        _ => false, // TABLE x, INSERT/UPDATE inside queries, …
    }
}

impl ast::Visitor for Guard {
    type Break = ();
    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
        self.1 += 1;
        for sel in selects(&q.body) {
            // `*` is replaced by the readable columns only at the top: inside a subquery it would
            // pass secret columns through under other names.
            if self.1 > 1 && sel.projection.iter().any(|p| matches!(p, SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(..))) {
                return self.no("* inside a subquery (name the columns)");
            }
            if sel.projection.iter().any(|p| matches!(p, SelectItem::ExprWithAlias { alias, .. } if SECRET_COLUMNS.contains(&alias.value.to_ascii_lowercase().as_str()))) {
                return self.no("That column name");
            }
            // USING and NATURAL compare columns without naming them (an oracle for secret ones).
            if sel.from.iter().any(|twj| using_or_natural(&twj.joins)) {
                return self.no("JOIN … USING / NATURAL JOIN (use ON)");
            }
        }
        if q.with.is_some() {
            return self.no("WITH");
        }
        if !q.locks.is_empty() || q.for_clause.is_some() || q.settings.is_some() || q.format_clause.is_some() || !q.pipe_operators.is_empty() {
            return self.no("FOR UPDATE / FOR … clauses");
        }
        if !body_ok(&q.body) {
            return self.no("That kind of query (only SELECT, UNION and subqueries)");
        }
        ControlFlow::Continue(())
    }
    fn post_visit_query(&mut self, _q: &Query) -> ControlFlow<()> {
        self.1 = self.1.saturating_sub(1);
        ControlFlow::Continue(())
    }
    fn pre_visit_table_factor(&mut self, t: &TableFactor) -> ControlFlow<()> {
        // A parenthesized join: the same rules inside, and no alias (Postgres renames all its
        // columns with one: `(a CROSS JOIN b) AS x(c1, …)`).
        if let TableFactor::NestedJoin { table_with_joins, alias } = t {
            if alias.is_some() {
                return self.no("An alias on a parenthesized join");
            }
            if using_or_natural(&table_with_joins.joins) {
                return self.no("JOIN … USING / NATURAL JOIN (use ON)");
            }
        }
        // `AS d(c1, c2…)` renames columns, secret ones included.
        let renames = match t {
            TableFactor::Table { alias, .. } | TableFactor::Derived { alias, .. } => alias.as_ref().is_some_and(|a| !a.columns.is_empty()),
            _ => false,
        };
        if renames {
            return self.no("Renaming a table's columns in its alias");
        }
        match t {
            TableFactor::Table { args: None, with_hints, version: None, partitions, .. } if with_hints.is_empty() && partitions.is_empty() => ControlFlow::Continue(()),
            TableFactor::Derived { lateral: false, .. } | TableFactor::NestedJoin { .. } => ControlFlow::Continue(()),
            _ => self.no("That kind of table (functions, hints, LATERAL…)"),
        }
    }
    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        use ast::BinaryOperator as B;
        let ok = match e {
            // Names only: no @variables or @@system variables.
            Expr::Identifier(i) => !i.value.contains('@') && !i.value.is_empty(),
            Expr::CompoundIdentifier(parts) => parts.iter().all(|i| !i.value.contains('@') && !i.value.is_empty()),
            Expr::Value(_)
            | Expr::Nested(_)
            | Expr::IsNull(_)
            | Expr::IsNotNull(_)
            | Expr::IsTrue(_)
            | Expr::IsFalse(_)
            | Expr::IsNotTrue(_)
            | Expr::IsNotFalse(_)
            | Expr::In { target: ast::InTarget::List(_) | ast::InTarget::Subquery(_), global: false, .. }
            | Expr::Between { .. }
            | Expr::Case { .. }
            | Expr::Exists { .. }
            | Expr::Subquery(_) => true,
            Expr::Like { any: false, .. } => true,
            Expr::UnaryOp { op, .. } => matches!(op, ast::UnaryOperator::Not | ast::UnaryOperator::Minus | ast::UnaryOperator::Plus),
            Expr::BinaryOp { op, .. } => matches!(op, B::Plus | B::Minus | B::Multiply | B::Divide | B::Modulo | B::Gt | B::Lt | B::GtEq | B::LtEq | B::Eq | B::NotEq | B::And | B::Or),
            Expr::Function(f) => {
                f.over.is_none()
                    && f.filter.is_none()
                    && f.within_group.is_empty()
                    && f.null_treatment.is_none()
                    && matches!(f.parameters, ast::FunctionArguments::None)
                    && match &f.args {
                        ast::FunctionArguments::None => true,
                        ast::FunctionArguments::List(l) => {
                            l.clauses.is_empty()
                                && l.args.iter().all(|a| matches!(a, ast::FunctionArg::Unnamed(ast::FunctionArgExpr::Expr(_)) | ast::FunctionArg::Unnamed(ast::FunctionArgExpr::Wildcard)))
                        }
                        ast::FunctionArguments::Subquery(_) => false,
                    }
            }
            _ => false,
        };
        if ok {
            ControlFlow::Continue(())
        } else {
            self.no(&format!("“{}”", e.to_string().chars().take(40).collect::<String>()))
        }
    }
    fn pre_visit_value(&mut self, v: &ast::ValueWithSpan) -> ControlFlow<()> {
        match &v.value {
            SqlValue::SingleQuotedString(_) | SqlValue::DoubleQuotedString(_) | SqlValue::Number(..) | SqlValue::Boolean(_) | SqlValue::Null => ControlFlow::Continue(()),
            _ => self.no("That kind of literal"),
        }
    }
}

fn guard(stmt: &Statement) -> Result<(), String> {
    let mut g = Guard(None, 0);
    let _ = ast::Visit::visit(stmt, &mut g);
    g.0.map_or(Ok(()), Err)
}

fn run_dml(app: &App, slug: &str, perms: &Option<Vec<String>>, mut stmt: Statement) -> Result<Outcome, String> {
    // Allowlist first: nothing below sees a statement with anything else in it.
    guard(&stmt)?;
    match &stmt {
        Statement::Update(u) if u.from.is_some() => return err("UPDATE … FROM isn't allowed in plugin SQL."),
        // Forms sqlparser knows that plugin SQL never needs (hints, OUTPUT, ON CLUSTER, SETTINGS…).
        Statement::Update(u)
            if !u.optimizer_hints.is_empty() || u.on_cluster.is_some() || u.output.is_some() || u.or.is_some() || !u.order_by.is_empty() || u.limit.is_some() || u.settings.is_some() =>
        {
            return err("That UPDATE form isn't allowed in plugin SQL.")
        }
        Statement::Delete(d) if !d.optimizer_hints.is_empty() || d.on_cluster.is_some() || d.output.is_some() || d.settings.is_some() => return err("That DELETE form isn't allowed in plugin SQL."),
        Statement::Insert(i)
            if !i.optimizer_hints.is_empty()
                || i.by_name
                || i.overriding.is_some()
                || i.output.is_some()
                || i.settings.is_some()
                || i.format_clause.is_some()
                || i.multi_table_insert_type.is_some()
                || !i.multi_table_into_clauses.is_empty()
                || !i.multi_table_when_clauses.is_empty()
                || i.multi_table_else_clause.is_some() =>
        {
            return err("That INSERT form isn't allowed in plugin SQL.")
        }
        Statement::Delete(d) if d.using.is_some() || d.tables.len() > 0 => return err("Multi-table DELETE isn't allowed in plugin SQL."),
        Statement::Insert(i) if i.table_alias.is_some() || i.returning.is_some() || i.partitioned.is_some() || !i.after_columns.is_empty() => {
            return err("That INSERT form isn't allowed in plugin SQL.")
        }
        _ => {}
    }
    let read_only = matches!(stmt, Statement::Query(_));
    // Resolve every table; content tables only for reading, with content:read.
    let mut owners: Vec<(String, Owner)> = Vec::new();
    for (name, _) in collect_tables(&stmt) {
        if owners.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let o = resolve_table(app, slug, &name)?;
        if let Owner::Core(..) = o {
            if !read_only {
                return err(format!("“{name}” belongs to the core: change content with wp_insert_post, update_post_meta, wp_set_object_terms… instead of SQL."));
            }
            if !crate::plugins::permissions::has(perms, "content:read") {
                return err(crate::plugins::permissions::denied(slug, "content:read", &format!("read “{name}” with SQL")));
            }
        }
        owners.push((name, o));
    }
    let main_plugin_table = owners.iter().find_map(|(_, o)| if let Owner::Plugin(full, _, _) = o { Some(full.clone()) } else { None });
    // Rename tables to their physical names.
    let _ = ast::visit_relations_mut(&mut stmt, |r: &mut ObjectName| {
        let n = r.0.last().map(|p| p.to_string()).unwrap_or_default().trim_matches(['`', '"']).to_string();
        if let Some((_, o)) = owners.iter().find(|(x, _)| x.eq_ignore_ascii_case(&n)) {
            let phys = match o {
                Owner::Plugin(f, _, _) | Owner::Core(f, _) => f.clone(),
            };
            *r = ObjectName::from(vec![Ident::new(phys)]);
        }
        ControlFlow::<()>::Continue(())
    });
    // Expressions: functions from the list, no secret columns, no variables; NOW() filled in.
    let now = crate::util::mysql(&crate::util::now_local(app.gmt_offset()));
    let today = now.get(0..10).unwrap_or("").to_string();
    let mut problem: Option<String> = None;
    let _ = ast::visit_expressions_mut(&mut stmt, |e: &mut Expr| {
        match e {
            Expr::Function(f) => {
                let fname = f.name.to_string().to_ascii_lowercase();
                if !FUNCTIONS.contains(&fname.as_str()) {
                    problem = Some(format!(
                        "The function {}() isn't available; use one of {} (they work on every database).",
                        f.name,
                        FUNCTIONS.iter().take(13).map(|x| x.to_uppercase()).collect::<Vec<_>>().join(", ")
                    ));
                    return ControlFlow::Break(());
                }
                match fname.as_str() {
                    "now" | "current_timestamp" => *e = Expr::Value(SqlValue::SingleQuotedString(now.clone()).into()),
                    "curdate" | "current_date" => *e = Expr::Value(SqlValue::SingleQuotedString(today.clone()).into()),
                    "ifnull" => f.name = ObjectName::from(vec![Ident::new("COALESCE")]),
                    // Sales by day or month: dates are 'YYYY-MM-DD HH:MM:SS' (text on SQLite and in
                    // plugin tables), so the parts are cut from the text on every database.
                    // MySQL hands DATE() back as a date value (read as 'Y-m-d 00:00:00'): text instead.
                    "date" | "year" | "month" | "day" if app.db.dialect != Dialect::Mysql || fname == "date" => {
                        // The checked argument is put into a fixed template as a tree, never
                        // printed and parsed again (its text can't change meaning).
                        let arg = match &f.args {
                            ast::FunctionArguments::List(l) if l.args.len() == 1 => match &l.args[0] {
                                ast::FunctionArg::Unnamed(ast::FunctionArgExpr::Expr(x)) => x.clone(),
                                _ => {
                                    problem = Some(format!("{}() takes a column or a date.", fname.to_uppercase()));
                                    return ControlFlow::Break(());
                                }
                            },
                            _ => {
                                problem = Some(format!("{}() takes one date.", fname.to_uppercase()));
                                return ControlFlow::Break(());
                            }
                        };
                        let text = if app.db.dialect == Dialect::Postgres { "CAST(rp_date_arg AS TEXT)" } else { "rp_date_arg" };
                        let snippet = match fname.as_str() {
                            "date" if app.db.dialect == Dialect::Mysql => "DATE_FORMAT(rp_date_arg, '%Y-%m-%d')".to_string(),
                            "date" => format!("SUBSTR({text}, 1, 10)"),
                            "year" => format!("CAST(SUBSTR({text}, 1, 4) AS INTEGER)"),
                            "month" => format!("CAST(SUBSTR({text}, 6, 2) AS INTEGER)"),
                            _ => format!("CAST(SUBSTR({text}, 9, 2) AS INTEGER)"),
                        };
                        let Ok(mut x) = Parser::new(&MySqlDialect {}).try_with_sql(&snippet).and_then(|mut p| p.parse_expr()) else {
                            problem = Some(format!("{}() takes a column or a date.", fname.to_uppercase()));
                            return ControlFlow::Break(());
                        };
                        let _ = sqlparser::ast::visit_expressions_mut(&mut x, |inner| {
                            if matches!(inner, Expr::Identifier(i) if i.value == "rp_date_arg") {
                                *inner = arg.clone();
                            }
                            ControlFlow::<()>::Continue(())
                        });
                        *e = x;
                    }
                    _ => {}
                }
            }
            Expr::Identifier(i) if SECRET_COLUMNS.contains(&i.value.to_ascii_lowercase().as_str()) => {
                problem = Some(format!("The column {} isn't readable by plugins.", i.value));
                return ControlFlow::Break(());
            }
            Expr::CompoundIdentifier(parts) if parts.last().is_some_and(|i| SECRET_COLUMNS.contains(&i.value.to_ascii_lowercase().as_str())) => {
                problem = Some("That column isn't readable by plugins.".into());
                return ControlFlow::Break(());
            }
            Expr::Value(v) => {
                // MySQL's "double-quoted strings" are strings everywhere.
                if let SqlValue::DoubleQuotedString(s) = &v.value {
                    v.value = SqlValue::SingleQuotedString(s.clone());
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    if let Some(p) = problem {
        return err(p);
    }
    if let Statement::Query(q) = &mut stmt {
        expand_wildcards(q, &owners)?;
    }
    if let Statement::Insert(ins) = &stmt {
        if ins.on.is_some() || ins.replace_into || ins.source.as_ref().is_some_and(|s| !matches!(*s.body, SetExpr::Values(_))) {
            return err("Only INSERT … VALUES is allowed (no REPLACE, ON DUPLICATE KEY or INSERT … SELECT); $wpdb->replace() and update() cover the rest.");
        }
    }
    // Identifiers as this database reads them (unquoted, except where they must be quoted).
    let dialect = app.db.dialect.clone();
    let _ = ast::visit_expressions_mut(&mut stmt, |e: &mut Expr| {
        match e {
            Expr::Identifier(i) => requote(i, &dialect),
            Expr::CompoundIdentifier(parts) => parts.iter_mut().for_each(|i| requote(i, &dialect)),
            _ => {}
        }
        ControlFlow::<()>::Continue(())
    });
    // Column names outside expressions: SET targets, INSERT's column list.
    match &mut stmt {
        Statement::Update(u) => {
            for a in u.assignments.iter_mut() {
                if let ast::AssignmentTarget::ColumnName(n) = &mut a.target {
                    for part in n.0.iter_mut() {
                        if let ast::ObjectNamePart::Identifier(i) = part {
                            requote(i, &dialect);
                        }
                    }
                }
            }
        }
        Statement::Insert(ins) => {
            for n in ins.columns.iter_mut() {
                for part in n.0.iter_mut() {
                    if let ast::ObjectNamePart::Identifier(i) = part {
                        requote(i, &dialect);
                    }
                }
            }
        }
        _ => {}
    }
    // DELETE … ORDER BY … LIMIT n is MySQL's; elsewhere it's the rows whose id is among the first n.
    if let Statement::Delete(d) = &mut stmt {
        if dialect != Dialect::Mysql && (d.limit.is_some() || !d.order_by.is_empty()) {
            let table = main_plugin_table.clone().ok_or("DELETE needs one of the plugin's tables.")?;
            let mut sub = format!("SELECT id FROM {table}");
            if let Some(w) = &d.selection {
                sub.push_str(&format!(" WHERE {w}"));
            }
            if !d.order_by.is_empty() {
                sub.push_str(&format!(" ORDER BY {}", d.order_by.iter().map(|o| o.to_string()).collect::<Vec<_>>().join(", ")));
            }
            if let Some(l) = &d.limit {
                sub.push_str(&format!(" LIMIT {l}"));
            }
            let parsed = Parser::parse_sql(&sqlparser::dialect::GenericDialect {}, &format!("SELECT 1 FROM t WHERE id IN (SELECT id FROM ({sub}) AS rp_ids)")).map_err(|e| e.to_string())?;
            if let Some(Statement::Query(q)) = parsed.into_iter().next() {
                if let SetExpr::Select(sel) = *q.body {
                    d.selection = sel.selection;
                }
            }
            d.limit = None;
            d.order_by.clear();
        }
    }
    // Quoted numbers for numeric columns become numbers ('99' into a DECIMAL column, ID = '5'):
    // MySQL and SQLite convert them anyway, PostgreSQL needs it.
    let reads_core = owners.iter().any(|(_, o)| matches!(o, Owner::Core(..)));
    let mut numeric: Vec<String> = if reads_core { CORE_NUMERIC.iter().map(|c| c.to_ascii_lowercase()).collect() } else { Vec::new() };
    for (_, o) in &owners {
        if let Owner::Plugin(_, _, n) = o {
            numeric.extend(n.iter().cloned());
        }
    }
    coerce_numbers(&mut stmt, &numeric);
    let columns = output_columns(&stmt);
    let (text, params) = bind_strings(&stmt)?;
    let db = &app.db;
    if read_only {
        let rows = db.try_rows(&text, &params)?;
        let n = columns.len();
        let out: Vec<Vec<Option<String>>> = rows.iter().take(10_000).map(|r| (0..n).map(|i| r.opt_str(i)).collect()).collect();
        return Ok(Outcome { rows_affected: out.len() as u64, columns, rows: out, insert_id: 0 });
    }
    let is_insert = matches!(stmt, Statement::Insert(_));
    let (affected, id) = if is_insert && dialect == Dialect::Postgres {
        let _w = crate::reqcache::writing();
        let rows = db.try_rows(&format!("{text} RETURNING id"), &params)?;
        (rows.len() as u64, rows.last().map(|r| r.i64(0)).unwrap_or(0))
    } else if is_insert {
        let id = db.insert(&text, &params)?;
        (1, id)
    } else {
        (db.execute(&text, &params)?, 0)
    };
    if let Some(t) = main_plugin_table {
        crate::pagecache::content_changed_by(&format!("plugin {slug} wrote {t}"));
    }
    Ok(Outcome { columns: vec![], rows: vec![], rows_affected: affected, insert_id: id })
}

fn col_of(e: &Expr) -> Option<String> {
    match e {
        Expr::Identifier(i) => Some(i.value.to_ascii_lowercase()),
        Expr::CompoundIdentifier(p) => p.last().map(|i| i.value.to_ascii_lowercase()),
        _ => None,
    }
}

/// A quoted number as a number literal (anything else is left as it is).
fn to_number(e: &mut Expr) {
    if let Expr::Value(v) = e {
        if let SqlValue::SingleQuotedString(s) | SqlValue::DoubleQuotedString(s) = &v.value {
            let t = s.trim();
            if !t.is_empty() && t.len() < 40 && t.parse::<f64>().is_ok_and(|n| n.is_finite()) && !t.contains(['e', 'E', 'x', 'X', 'n', 'N', 'i', 'I']) {
                v.value = SqlValue::Number(t.to_string(), false);
            }
        }
    }
}

/// Plain column names of an index (`KEY k (a, b)`); expressions aren't allowed.
fn index_names(cols: &[ast::IndexColumn]) -> Result<Vec<String>, String> {
    cols.iter()
        .map(|c| match &c.column.expr {
            Expr::Identifier(i) if c.operator_class.is_none() => Ok(i.value.to_ascii_lowercase()),
            // MySQL's prefix index `meta_key(191)` (dbDelta's usual form): the column.
            Expr::Function(f)
                if c.operator_class.is_none()
                    && f.name.0.len() == 1
                    && matches!(&f.args, ast::FunctionArguments::List(l) if l.args.len() == 1 && l.args[0].to_string().chars().all(|ch| ch.is_ascii_digit())) =>
            {
                Ok(f.name.to_string().trim_matches(['`', '"']).to_ascii_lowercase())
            }
            _ => Err("Index columns must be plain column names.".to_string()),
        })
        .collect()
}

fn coerce_numbers(stmt: &mut Statement, numeric: &[String]) {
    let is_num = |e: &Expr| col_of(e).is_some_and(|c| numeric.contains(&c));
    match stmt {
        Statement::Insert(ins) => {
            let cols: Vec<String> = ins.columns.iter().map(|c| c.0.last().and_then(|p| p.as_ident()).map(|i| i.value.to_ascii_lowercase()).unwrap_or_default()).collect();
            if let Some(src) = ins.source.as_mut() {
                if let SetExpr::Values(vals) = src.body.as_mut() {
                    for row in vals.rows.iter_mut() {
                        for (k, e) in row.iter_mut().enumerate() {
                            if cols.get(k).is_some_and(|c| numeric.contains(c)) {
                                to_number(e);
                            }
                        }
                    }
                }
            }
        }
        Statement::Update(u) => {
            for a in u.assignments.iter_mut() {
                if let ast::AssignmentTarget::ColumnName(n) = &a.target {
                    if n.0.last().is_some_and(|p| numeric.contains(&p.to_string().trim_matches(['`', '"']).to_ascii_lowercase())) {
                        to_number(&mut a.value);
                    }
                }
            }
        }
        _ => {}
    }
    let _ = ast::visit_expressions_mut(stmt, |e: &mut Expr| {
        match e {
            Expr::BinaryOp { left, op, right }
                if matches!(op, ast::BinaryOperator::Eq | ast::BinaryOperator::NotEq | ast::BinaryOperator::Lt | ast::BinaryOperator::LtEq | ast::BinaryOperator::Gt | ast::BinaryOperator::GtEq) =>
            {
                if is_num(left) {
                    to_number(right);
                } else if is_num(right) {
                    to_number(left);
                }
            }
            Expr::In { expr, target: ast::InTarget::List(list), .. } if is_num(expr) => list.iter_mut().for_each(to_number),
            Expr::Between { expr, low, high, .. } if is_num(expr) => {
                to_number(low);
                to_number(high);
            }
            _ => {}
        }
        ControlFlow::<()>::Continue(())
    });
}

/// Quote an identifier only when this database needs it (anything but lower-case letters, digits
/// and _ … or a word SQL reserves).
fn requote(i: &mut Ident, d: &Dialect) {
    let v = i.value.clone();
    let plain = v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !v.chars().next().is_some_and(|c| c.is_ascii_digit());
    const RESERVED: &[&str] = &[
        "order",
        "group",
        "key",
        "index",
        "select",
        "from",
        "where",
        "user",
        "status",
        "type",
        "date",
        "time",
        "count",
        "value",
        "values",
        "table",
        "limit",
        "desc",
        "asc",
        "default",
        "check",
        "column",
        "references",
        "primary",
        "unique",
        "end",
        "case",
    ];
    // Mixed-case names (ID, comment_ID) are left unquoted: the core created them unquoted, so every
    // database folds them the same way it does for the core's own queries.
    i.quote_style = if plain && !RESERVED.contains(&v.to_ascii_lowercase().as_str()) { None } else { Some(if *d == Dialect::Mysql { '`' } else { '"' }) };
}

/// `*` and `t.*` → the readable columns, so secret ones never come back and names are known.
fn expand_wildcards(q: &mut Query, owners: &[(String, Owner)]) -> Result<(), String> {
    fn select_of(body: &mut SetExpr) -> Vec<&mut ast::Select> {
        match body {
            SetExpr::Select(s) => vec![s.as_mut()],
            SetExpr::SetOperation { left, right, .. } => {
                let mut v = select_of(left);
                v.extend(select_of(right));
                v
            }
            SetExpr::Query(q) => select_of(&mut q.body),
            _ => vec![],
        }
    }
    for sel in select_of(&mut q.body) {
        // alias or table name → its columns
        let mut tables: Vec<(String, Vec<String>)> = Vec::new();
        for twj in &sel.from {
            let mut factors = vec![&twj.relation];
            factors.extend(twj.joins.iter().map(|j| &j.relation));
            for f in factors {
                if let TableFactor::Table { name, alias, .. } = f {
                    let n = name.0.last().map(|p| p.to_string()).unwrap_or_default();
                    if let Some((_, o)) = owners.iter().find(|(_, o)| match o {
                        Owner::Plugin(full, _, _) | Owner::Core(full, _) => full.eq_ignore_ascii_case(n.trim_matches(['`', '"'])),
                    }) {
                        let cols = match o {
                            Owner::Plugin(_, c, _) | Owner::Core(_, c) => c.clone(),
                        };
                        tables.push((alias.as_ref().map(|a| a.name.value.clone()).unwrap_or(n.trim_matches(['`', '"']).to_string()), cols));
                    }
                }
            }
        }
        let mut items = Vec::new();
        for item in std::mem::take(&mut sel.projection) {
            match item {
                SelectItem::Wildcard(_) => {
                    if tables.len() != 1 {
                        return err("With several tables, name the columns (or use table.*) instead of *.");
                    }
                    let (alias, cols) = &tables[0];
                    let qualify = sel.from.iter().any(|t| !t.joins.is_empty());
                    for c in cols {
                        items.push(SelectItem::UnnamedExpr(if qualify { Expr::CompoundIdentifier(vec![Ident::new(alias), Ident::new(c)]) } else { Expr::Identifier(Ident::new(c)) }));
                    }
                }
                SelectItem::QualifiedWildcard(kind, _) => {
                    let name = kind.to_string();
                    let name = name.trim_matches(['`', '"']);
                    let (alias, cols) = tables.iter().find(|(a, _)| a.eq_ignore_ascii_case(name)).ok_or_else(|| format!("Unknown table {name} in {name}.*"))?;
                    for c in cols {
                        items.push(SelectItem::UnnamedExpr(Expr::CompoundIdentifier(vec![Ident::new(alias), Ident::new(c)])));
                    }
                }
                other => items.push(other),
            }
        }
        sel.projection = items;
    }
    Ok(())
}

/// The names of a SELECT's columns, as WordPress's results use them.
fn output_columns(stmt: &Statement) -> Vec<String> {
    let Statement::Query(q) = stmt else { return vec![] };
    let mut body = &*q.body;
    loop {
        match body {
            SetExpr::Select(s) => {
                return s
                    .projection
                    .iter()
                    .map(|p| match p {
                        SelectItem::ExprWithAlias { alias, .. } => ident_name(alias),
                        SelectItem::UnnamedExpr(Expr::Identifier(i)) => ident_name(i),
                        SelectItem::UnnamedExpr(Expr::CompoundIdentifier(parts)) => parts.last().map(ident_name).unwrap_or_default(),
                        SelectItem::UnnamedExpr(e) => e.to_string(),
                        other => other.to_string(),
                    })
                    .collect()
            }
            SetExpr::SetOperation { left, .. } => body = left,
            SetExpr::Query(q) => body = &q.body,
            _ => return vec![],
        }
    }
}

/// The statement's text with every string literal as a `?` parameter (in the order they appear).
fn bind_strings(stmt: &Statement) -> Result<(String, Vec<Val>), String> {
    let mut stmt = stmt.clone();
    let mut params = Vec::new();
    let _ = ast::visit_expressions_mut(&mut stmt, |e: &mut Expr| {
        if let Expr::Value(v) = e {
            let s = match &v.value {
                SqlValue::SingleQuotedString(s) | SqlValue::DoubleQuotedString(s) | SqlValue::EscapedStringLiteral(s) | SqlValue::NationalStringLiteral(s) => Some(s.clone()),
                _ => None,
            };
            if let Some(s) = s {
                params.push(Val::Text(s));
                v.value = SqlValue::Placeholder("?".into());
            }
        }
        ControlFlow::<()>::Continue(())
    });
    let text = stmt.to_string();
    // The placeholders must be exactly the values, in order: count them in the text.
    let marks = text.matches('?').count();
    if marks != params.len() {
        return err("This statement can't be run safely (unexpected ? in it); use $wpdb->prepare() placeholders for every value.");
    }
    Ok((text, params))
}

/// Host op: `{"op": "wpdb", "sql": "..."}` → `{"columns", "rows", "rows_affected", "insert_id"}`.
pub fn op(app: &App, slug: &str, perms: &Option<Vec<String>>, op: &Value) -> Value {
    match run(app, slug, perms, op["sql"].as_str().unwrap_or("")) {
        Ok(o) => json!({"columns": o.columns, "rows": o.rows, "rows_affected": o.rows_affected, "insert_id": o.insert_id}),
        Err(e) => json!({"error": e}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guard_refuses_what_isnt_listed() {
        let check = |sql: &str| Parser::parse_sql(&MySqlDialect {}, sql).map_err(|e| e.to_string()).and_then(|mut s| guard(&s.remove(0)));
        for bad in [
            "SELECT 1, 2 UNION TABLE wp_users",
            "SELECT * FROM t INTO OUTFILE '/tmp/x'",
            "WITH x AS (SELECT 1) SELECT * FROM x",
            "SELECT a FROM t FOR UPDATE",
            "SELECT ROW_NUMBER() OVER (ORDER BY a) FROM t",
            "SELECT CAST(a AS CHAR) FROM t",
            "SELECT DATE '2020-01-01' FROM t",
            "SELECT _utf8'x' FROM t",
            "SELECT X'41' FROM t",
            "SELECT a FROM t WHERE a REGEXP 'x'",
            "SELECT @@version FROM t",
            "SELECT a FROM t, LATERAL (SELECT 1) y",
            // Secret columns under other names (audit 2026-12).
            "SELECT d.pw FROM (SELECT 1 a, 'x' pw UNION ALL SELECT * FROM wp_posts) d",
            "SELECT d.c11 FROM (SELECT * FROM wp_posts) AS d(c1, c2, c3, c4, c5, c6, c7, c8, c9, c10, c11)",
            "SELECT p.ID FROM wp_posts p JOIN (SELECT 'guess' AS post_password) g USING (post_password)",
            "SELECT p.ID FROM wp_posts p NATURAL JOIN (SELECT 'guess' AS post_password) g",
            "SELECT p.ID, g.id FROM (wp_posts p JOIN wp_guess g USING (post_password))",
            "SELECT p.ID FROM (wp_posts p NATURAL JOIN wp_guess g)",
            "SELECT 1 FROM wp_users u WHERE EXISTS (SELECT p.ID FROM (wp_posts p JOIN wp_guess g USING (post_password)))",
            "SELECT x.c11 FROM (wp_posts p CROSS JOIN wp_x g) AS x(c1, c2, c3, c4, c5, c6, c7, c8, c9, c10, c11)",
            "SELECT x FROM (SELECT p.* FROM wp_posts p) q",
            "SELECT ID AS user_pass FROM wp_posts",
        ] {
            assert!(check(bad).is_err(), "allowed: {bad}");
        }
        for good in [
            "SELECT a, COUNT(*) AS n FROM t WHERE b = 'x' AND c IN (1, 2) GROUP BY a HAVING COUNT(*) > 1 ORDER BY a LIMIT 5",
            "SELECT p.ID FROM rp_posts p JOIN rp_postmeta m ON m.post_id = p.ID WHERE m.meta_key LIKE 'a%' AND EXISTS (SELECT 1 FROM rp_postmeta x WHERE x.post_id = p.ID)",
            "SELECT a FROM t UNION SELECT b FROM u",
            "UPDATE t SET a = 'x', b = b + 1 WHERE id = 3",
            "DELETE FROM t WHERE a IS NULL",
            "INSERT INTO t (a, b) VALUES ('x', 2)",
            "SELECT CASE WHEN a > 1 THEN 'big' ELSE 'small' END AS size FROM t",
        ] {
            assert!(check(good).is_ok(), "refused: {good}: {:?}", check(good));
        }
    }

    #[test]
    fn binds_strings_in_order() {
        let s = Parser::parse_sql(&MySqlDialect {}, "SELECT a FROM t WHERE b = 'x\\'y' AND c IN ('1', \"2\") ORDER BY a LIMIT 5, 10").unwrap().remove(0);
        let (text, params) = bind_strings(&s).unwrap();
        assert_eq!(params.len(), 3);
        assert!(matches!(&params[0], Val::Text(v) if v == "x'y"));
        assert!(text.contains("b = ?"), "{text}");
        assert!(!text.contains("x'y"));
        // A value that tries to close its quotes stays one value.
        let s = Parser::parse_sql(&MySqlDialect {}, "SELECT a FROM t WHERE b = 'x\\\\'' OR 1=1 -- '").unwrap_or_default();
        assert!(s.is_empty() || bind_strings(&s[0]).is_ok());
    }
}
