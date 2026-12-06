//! Users, roles and capabilities (user.php, class-wp-user.php, class-wp-roles.php, capabilities.php)
//! and the password scheme of pluggable.php.

use crate::app::{current_user_id, App};
use crate::db::{params, MetaType, Row, Val};
use crate::hooks;
use crate::util;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize, Default)]
pub struct User {
    pub id: i64,
    pub login: String,
    #[serde(skip)]
    pub pass: String,
    pub nicename: String,
    pub email: String,
    pub url: String,
    pub registered: String,
    #[serde(skip)]
    pub activation_key: String,
    pub display_name: String,
}

const COLS: &str = "ID, user_login, user_pass, user_nicename, user_email, user_url, user_registered, user_activation_key, display_name";

fn row(r: &Row) -> User {
    User { id: r.i64(0), login: r.str(1), pass: r.str(2), nicename: r.str(3), email: r.str(4), url: r.str(5), registered: r.str(6), activation_key: r.str(7), display_name: r.str(8) }
}

/// The default roles (populate_roles_160 … populate_roles_300).
pub fn default_roles() -> Value {
    let sub = vec!["read", "level_0"];
    let mut contributor = sub.clone();
    contributor.extend(["edit_posts", "delete_posts", "level_1"]);
    let mut author = contributor.clone();
    author.extend(["upload_files", "edit_published_posts", "publish_posts", "delete_published_posts", "level_2"]);
    let mut editor = author.clone();
    editor.extend([
        "moderate_comments",
        "manage_categories",
        "manage_links",
        "unfiltered_html",
        "edit_others_posts",
        "edit_pages",
        "edit_others_pages",
        "edit_published_pages",
        "publish_pages",
        "delete_pages",
        "delete_others_pages",
        "delete_published_pages",
        "delete_others_posts",
        "delete_private_posts",
        "edit_private_posts",
        "read_private_posts",
        "delete_private_pages",
        "edit_private_pages",
        "read_private_pages",
        "level_3",
        "level_4",
        "level_5",
        "level_6",
        "level_7",
    ]);
    let mut admin = editor.clone();
    admin.extend([
        "switch_themes",
        "edit_themes",
        "activate_plugins",
        "edit_plugins",
        "edit_users",
        "edit_files",
        "manage_options",
        "import",
        "delete_users",
        "create_users",
        "unfiltered_upload",
        "edit_dashboard",
        "update_plugins",
        "delete_plugins",
        "install_plugins",
        "update_themes",
        "install_themes",
        "update_core",
        "list_users",
        "remove_users",
        "promote_users",
        "edit_theme_options",
        "delete_themes",
        "export",
        "level_8",
        "level_9",
        "level_10",
    ]);
    let caps = |v: Vec<&str>| -> Value { Value::Object(v.into_iter().map(|c| (c.to_string(), Value::Bool(true))).collect()) };
    json!({
        "administrator": {"name": "Administrator", "capabilities": caps(admin)},
        "editor": {"name": "Editor", "capabilities": caps(editor)},
        "author": {"name": "Author", "capabilities": caps(author)},
        "contributor": {"name": "Contributor", "capabilities": caps(contributor)},
        "subscriber": {"name": "Subscriber", "capabilities": caps(sub)},
    })
}

/// wp_hash_password(): bcrypt over a base64 HMAC-SHA384 pre-hash, prefixed `$wp`,
/// exactly as WordPress 6.8+ stores it, so password hashes move between the two.
pub fn hash_password(password: &str) -> String {
    let pre = prehash(password);
    let h = bcrypt::hash(pre, 10).unwrap_or_default();
    // PHP writes $2y$; the bcrypt crate writes $2b$. Both verify the same way.
    format!("$wp{}", h.replacen("$2b$", "$2y$", 1))
}

fn prehash(password: &str) -> String {
    use base64::Engine;
    use hmac::{Hmac, KeyInit, Mac};
    let mut mac = Hmac::<sha2::Sha384>::new_from_slice(b"wp-sha384").unwrap();
    mac.update(password.trim().as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

/// wp_check_password(): the `$wp` scheme, plain bcrypt, phpass portable hashes and old md5.
pub fn check_password(password: &str, hash: &str) -> bool {
    if hash.len() <= 32 {
        use md5::{Digest, Md5};
        return crate::util::ct_eq(hex::encode(Md5::digest(password.as_bytes())).as_bytes(), hash.as_bytes());
    }
    if let Some(rest) = hash.strip_prefix("$wp") {
        return bcrypt::verify(prehash(password), &rest.replacen("$2y$", "$2b$", 1)).unwrap_or(false);
    }
    if hash.starts_with("$P$") || hash.starts_with("$H$") {
        return phpass_check(password, hash);
    }
    if hash.starts_with("$2") {
        return bcrypt::verify(password, &hash.replacen("$2y$", "$2b$", 1)).unwrap_or(false);
    }
    false
}

/// The portable phpass hash used by WordPress before 6.8.
fn phpass_check(password: &str, setting: &str) -> bool {
    use md5::{Digest, Md5};
    const ITOA: &[u8] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let s = setting.as_bytes();
    if s.len() != 34 {
        return false;
    }
    let count_log2 = match ITOA.iter().position(|&c| c == s[3]) {
        Some(p) if (7..=30).contains(&p) => p,
        _ => return false,
    };
    let salt = &setting[4..12];
    let mut hash = Md5::digest(format!("{salt}{password}").as_bytes()).to_vec();
    for _ in 0..(1u64 << count_log2) {
        let mut m = Md5::new();
        m.update(&hash);
        m.update(password.as_bytes());
        hash = m.finalize().to_vec();
    }
    let mut out = setting[..12].to_string();
    let mut i = 0;
    let count = 16;
    while i < count {
        let mut value = hash[i] as u32;
        i += 1;
        out.push(ITOA[(value & 0x3f) as usize] as char);
        if i < count {
            value |= (hash[i] as u32) << 8;
        }
        out.push(ITOA[((value >> 6) & 0x3f) as usize] as char);
        if i >= count {
            break;
        }
        i += 1;
        if i < count {
            value |= (hash[i] as u32) << 16;
        }
        out.push(ITOA[((value >> 12) & 0x3f) as usize] as char);
        if i >= count {
            break;
        }
        i += 1;
        out.push(ITOA[((value >> 18) & 0x3f) as usize] as char);
    }
    out == setting
}

impl App {
    pub fn get_user(&self, id: i64) -> Option<User> {
        if id <= 0 {
            return None;
        }
        crate::reqcache::user(id, || self.db.row(&format!("SELECT {COLS} FROM {{users}} WHERE ID=?1"), &params![id]).map(|r| row(&r)))
    }

    pub fn get_user_by(&self, field: &str, value: &str) -> Option<User> {
        let col = match field {
            "login" => "user_login",
            "email" => "user_email",
            "slug" | "nicename" => "user_nicename",
            _ => return None,
        };
        // As stored first, through the column's index; then ignoring case (MySQL's `=` already
        // does, so only SQLite and PostgreSQL ask again, and only on a miss).
        self.db
            .row(&format!("SELECT {COLS} FROM {{users}} WHERE {col}=?1 ORDER BY ID LIMIT 1"), &params![value])
            .or_else(|| {
                (self.db.dialect != crate::db::Dialect::Mysql)
                    .then(|| self.db.row(&format!("SELECT {COLS} FROM {{users}} WHERE LOWER({col})=LOWER(?1) ORDER BY ID LIMIT 1"), &params![value]))
                    .flatten()
            })
            .map(|r| row(&r))
    }

    /// A page of users by login and the total: two queries whatever the number of users, their
    /// meta (roles) loaded together. `role` as WordPress's role__in: the role's name in the
    /// stored capabilities (`"editor"` is in both the PHP-serialized and the JSON form).
    pub fn users(&self, role: Option<&str>, search: Option<&str>, limit: i64, offset: i64) -> (Vec<User>, i64) {
        let mut wh: Vec<String> = Vec::new();
        let mut args: Vec<Val> = Vec::new();
        if let Some(role) = role.filter(|r| !r.is_empty()) {
            args.push(Val::Text(format!("{}capabilities", self.db.prefix)));
            args.push(Val::Text(format!("%\"{}\"%", crate::dbtools::like_escape(role))));
            wh.push(format!("EXISTS (SELECT 1 FROM {{usermeta}} m WHERE m.user_id=u.ID AND m.meta_key=?{} AND m.meta_value LIKE ?{} ESCAPE '!')", args.len() - 1, args.len()));
        }
        if let Some(s) = search.filter(|s| !s.is_empty()) {
            // Email addresses are searched only for people allowed to list users (otherwise anyone
            // could recover an author's address one character at a time).
            let by_email = self.user_can(crate::app::current_user_id(), "list_users", None);
            args.push(Val::Text(format!("%{}%", crate::dbtools::like_escape(&s.to_lowercase()))));
            let n = args.len();
            let mut cols = vec!["u.user_login", "u.user_nicename", "u.display_name"];
            if by_email {
                cols.push("u.user_email");
            }
            wh.push(format!("({})", cols.iter().map(|c| format!("LOWER({c}) LIKE ?{n} ESCAPE '!'")).collect::<Vec<_>>().join(" OR ")));
        }
        let wh = if wh.is_empty() { String::new() } else { format!(" WHERE {}", wh.join(" AND ")) };
        let total = self.db.query_i64(&format!("SELECT COUNT(*) FROM {{users}} u{wh}"), &args);
        let page = if limit < 0 { String::new() } else { format!(" LIMIT {} OFFSET {}", limit, offset.max(0)) };
        let cols = COLS.split(", ").map(|c| format!("u.{c}")).collect::<Vec<_>>().join(", ");
        let users: Vec<User> = self.db.rows(&format!("SELECT {cols} FROM {{users}} u{wh} ORDER BY u.user_login, u.ID{page}"), &args).iter().map(row).collect();
        self.db.prime_meta(crate::db::MetaType::User, &users.iter().map(|u| u.id).collect::<Vec<_>>());
        (users, total)
    }

    /// People who have published something in a public post type, the only ones listed to
    /// visitors (as in WordPress), by login: one page and the total, in two queries whatever
    /// the number of users. `search` looks in slug and display name; `slug` and
    /// `include` narrow the list.
    pub fn published_authors(&self, search: Option<&str>, slug: Option<&str>, include: Option<&[i64]>, limit: i64, offset: i64) -> (Vec<User>, i64) {
        let types: Vec<String> = self.registry.read().post_types.iter().filter(|t| t.public && t.name != "attachment").map(|t| t.name.clone()).collect();
        if types.is_empty() {
            return (vec![], 0);
        }
        let mut args: Vec<crate::db::Val> = types.iter().map(|t| crate::db::Val::Text(t.clone())).collect();
        let mut wh =
            format!("EXISTS (SELECT 1 FROM {{posts}} p WHERE p.post_author = u.ID AND p.post_status = 'publish' AND p.post_type IN ({}))", types.iter().map(|_| "?").collect::<Vec<_>>().join(","));
        if let Some(s) = search.map(str::trim).filter(|s| !s.is_empty()) {
            let like = format!("%{}%", s.to_lowercase().replace('!', "!!").replace('%', "!%").replace('_', "!_"));
            // Not the sign-in name: a visitor could spell it out a letter at a time (WordPress
            // leaves it out of search for those who can't list users).
            wh.push_str(" AND (LOWER(u.user_nicename) LIKE ? ESCAPE '!' OR LOWER(u.display_name) LIKE ? ESCAPE '!')");
            args.extend([like.clone(), like].map(crate::db::Val::Text));
        }
        if let Some(slug) = slug {
            wh.push_str(" AND u.user_nicename = ?");
            args.push(crate::db::Val::Text(slug.to_string()));
        }
        if let Some(ids) = include {
            if ids.is_empty() {
                return (vec![], 0);
            }
            wh.push_str(&format!(" AND u.ID IN ({})", ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")));
        }
        let total = self.db.query_i64(&format!("SELECT COUNT(*) FROM {{users}} u WHERE {wh}"), &args);
        let cols = COLS.split(", ").map(|c| format!("u.{c}")).collect::<Vec<_>>().join(", ");
        let users = self.db.rows(&format!("SELECT {cols} FROM {{users}} u WHERE {wh} ORDER BY u.user_login, u.ID LIMIT {} OFFSET {}", limit.max(0), offset.max(0)), &args).iter().map(row).collect();
        (users, total)
    }

    pub fn user_meta(&self, id: i64, key: &str) -> String {
        self.db.get_meta(MetaType::User, id, key).unwrap_or_default()
    }

    pub fn set_user_meta(&self, id: i64, key: &str, value: &str) {
        self.db.update_meta(MetaType::User, id, key, value)
    }

    pub fn roles(&self) -> Value {
        (*self.roles_parsed()).clone()
    }

    /// The roles, parsed once per stored value: every permission check reads them, and the
    /// option is a big PHP-serialized array on WordPress databases.
    fn roles_parsed(&self) -> std::sync::Arc<Value> {
        type Parsed = std::collections::HashMap<String, (Option<String>, std::sync::Arc<Value>)>;
        static PARSED: std::sync::LazyLock<parking_lot::Mutex<Parsed>> = std::sync::LazyLock::new(Default::default);
        let raw = self.option(&format!("{}user_roles", self.db.prefix));
        let site = format!("{}|{}", self.db.description, self.db.prefix);
        if let Some((r, v)) = PARSED.lock().get(&site) {
            if *r == raw {
                return v.clone();
            }
        }
        let r = raw.as_deref().map(crate::util::maybe_unserialize).unwrap_or(Value::Null);
        let v = std::sync::Arc::new(if r.is_object() { r } else { default_roles() });
        let mut parsed = PARSED.lock();
        if parsed.len() > 100 {
            parsed.clear();
        }
        parsed.insert(site, (raw, v.clone()));
        v
    }

    pub fn role_names(&self) -> Vec<(String, String)> {
        self.roles().as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v["name"].as_str().unwrap_or(k).to_string())).collect()).unwrap_or_default()
    }

    /// Roles are stored like WordPress: usermeta `{prefix}capabilities` = {"editor": true}.
    pub fn user_roles(&self, id: i64) -> Vec<String> {
        let raw = self.user_meta(id, &format!("{}capabilities", self.db.prefix));
        // JSON (RustPress) or PHP-serialized (an existing WordPress database).
        util::maybe_unserialize(&raw).as_object().map(|m| m.iter().filter(|(_, v)| crate::util::truthy(v)).map(|(k, _)| k.clone()).collect()).unwrap_or_default()
    }

    pub fn set_user_role(&self, id: i64, role: &str) {
        let caps = if role.is_empty() { json!({}) } else { json!({ role: true }) };
        self.set_user_meta(id, &format!("{}capabilities", self.db.prefix), &util::php_serialize(&caps));
        let level = self.roles()[role]["capabilities"].as_object().map(|c| (0..=10).rev().find(|l| c.contains_key(&format!("level_{l}"))).unwrap_or(0)).unwrap_or(0);
        self.set_user_meta(id, &format!("{}user_level", self.db.prefix), &level.to_string());
    }

    /// A content type's own capability for a generic one ("edit_posts" → "edit_products" for
    /// capability_type "product"), after its `capabilities` map; "create_posts" defaults to the
    /// type's edit capability, as in WordPress.
    pub fn type_cap(&self, post_type: &str, generic: &str) -> String {
        // Read in place: copying the whole type on every capability check is a measurable part
        // of an admin list.
        let own = self.registry.read().post_types.iter().find(|t| t.name == post_type).and_then(|t| t.capabilities.get(generic).filter(|c| !c.is_empty()).cloned());
        if let Some(c) = own {
            return c;
        }
        if generic == "create_posts" {
            return self.type_cap(post_type, "edit_posts");
        }
        let plural = self.cap_plural(post_type);
        generic.strip_suffix("_posts").map(|v| format!("{v}_{plural}")).unwrap_or_else(|| generic.to_string())
    }

    /// The capability a taxonomy asks for: "manage_terms", "edit_terms", "delete_terms" or
    /// "assign_terms", after its `capabilities` map (manage_product_terms); unset as WordPress's
    /// defaults, manage_categories and edit_posts to assign.
    pub fn tax_cap(&self, taxonomy: &str, which: &str) -> String {
        let own = self.registry.read().taxonomies.iter().find(|t| t.name == taxonomy).and_then(|t| t.capabilities.get(which).filter(|c| !c.is_empty()).cloned());
        if let Some(c) = own {
            return c;
        }
        if which == "assign_terms" { "edit_posts" } else { "manage_categories" }.into()
    }

    /// Capability plurals of content types with their own capability_type ("books").
    fn custom_plurals(&self) -> Vec<String> {
        // The names first, in their own statement: cap_plural reads the registry again, and a
        // second read while a plugin waits to write would hang.
        let names: Vec<String> = self.registry.read().post_types.iter().map(|t| t.name.clone()).collect();
        names.iter().map(|n| self.cap_plural(n)).filter(|p| p != "posts" && p != "pages").collect()
    }

    /// Whether the user may edit some content type that has its own capabilities.
    pub fn custom_type_editor(&self, id: i64) -> bool {
        let caps = self.user_caps(id);
        // The type's edit capability, as its `capabilities` map names it (edit_posts → manage_shop).
        let names: Vec<String> = self.registry.read().post_types.iter().map(|t| t.name.clone()).collect();
        names.iter().map(|n| self.type_cap(n, "edit_posts")).filter(|c| c != "edit_posts" && c != "edit_pages").any(|cap| caps.contains(&cap))
    }

    /// All primitive capabilities a user has through their roles.
    pub fn user_caps(&self, id: i64) -> Vec<String> {
        (*self.user_caps_shared(id)).clone()
    }

    /// The same, shared: worked out once per request.
    fn user_caps_shared(&self, id: i64) -> std::sync::Arc<Vec<String>> {
        // Callers never hold a registry read while checking capabilities (a second read on the
        // same thread would wait behind a plugin waiting to write, and never return).
        let types = {
            let r = self.registry.read();
            r.post_types.len() + (r.taxonomies.len() << 16)
        };
        crate::reqcache::caps(id, types, || self.user_caps_uncached(id))
    }

    fn user_caps_uncached(&self, id: i64) -> Vec<String> {
        let roles = self.roles_parsed();
        let mut caps = Vec::new();
        let user_roles = self.user_roles(id);
        // Administrators can do everything with content types that bring their own capabilities.
        if user_roles.iter().any(|r| r == "administrator") {
            for p in self.custom_plurals() {
                for verb in ["edit", "edit_others", "edit_published", "edit_private", "publish", "read_private", "delete", "delete_others", "delete_published", "delete_private"] {
                    caps.push(format!("{verb}_{p}"));
                }
            }
            // And the capabilities a type names for itself (manage_shop), except what it forbids.
            let reg = self.registry.read();
            for c in reg.post_types.iter().flat_map(|t| t.capabilities.values()).chain(reg.taxonomies.iter().flat_map(|t| t.capabilities.values())) {
                if c != "do_not_allow" && !c.is_empty() {
                    caps.push(c.clone());
                }
            }
        }
        for r in user_roles {
            if let Some(m) = roles[&r]["capabilities"].as_object() {
                caps.extend(m.iter().filter(|(_, v)| crate::util::truthy(v)).map(|(k, _)| k.clone()));
            }
            caps.push(r);
        }
        caps.sort();
        caps.dedup();
        caps
    }

    /// user_can(): maps meta capabilities (edit_post, delete_post…) to primitive ones (map_meta_cap).
    pub fn user_can(&self, user_id: i64, cap: &str, object_id: Option<i64>) -> bool {
        if user_id <= 0 {
            return false;
        }
        let mut required: Vec<String> = self.map_meta_cap(user_id, cap, object_id);
        // WordPress's map_meta_cap filter: ($caps, $cap, $user_id, $args) → the caps required. A
        // failing or malformed answer refuses.
        if self.hooks.has("map_meta_cap") {
            let args = json!(object_id.into_iter().collect::<Vec<_>>());
            required = match hooks::apply_filters_strict(self, "map_meta_cap", json!(required), &[json!(cap), json!(user_id), args]) {
                Ok(Value::Array(a)) => a.iter().map(|c| c.as_str().map(String::from).unwrap_or_else(|| "do_not_allow".into())).collect(),
                _ => vec!["do_not_allow".into()],
            };
            if required.is_empty() {
                required.push("do_not_allow".into());
            }
        }
        let caps = self.user_caps_shared(user_id);
        let allowed = required.iter().all(|r| r != "do_not_allow" && caps.binary_search(r).is_ok());
        if !self.hooks.has("user_has_cap") {
            return allowed;
        }
        // The value stays a yes/no (JavaScript, Python, Rust plugins); the last argument has what
        // WordPress's user_has_cap gets: the primitive caps required and which the user has (the
        // PHP SDK calls WordPress-style callbacks with it).
        let mut have: serde_json::Map<String, Value> = caps.iter().map(|c| (c.clone(), json!(true))).collect();
        for r in &required {
            have.entry(r.clone()).or_insert(json!(false));
        }
        hooks::filter_bool(self, "user_has_cap", allowed, &[json!(user_id), json!(cap), json!(object_id), json!({"caps": required, "allcaps": have, "roles": self.user_roles(user_id)})])
    }

    pub fn current_user_can(&self, cap: &str) -> bool {
        self.user_can(current_user_id(), cap, None)
    }

    pub fn current_user_can_for(&self, cap: &str, object_id: i64) -> bool {
        self.user_can(current_user_id(), cap, Some(object_id))
    }

    /// "posts", "pages", or a custom type's own plural (capability_type "product" → "products").
    pub fn cap_plural(&self, post_type: &str) -> String {
        if post_type == "page" {
            return "pages".into();
        }
        let reg = self.registry.read();
        match reg.post_types.iter().find(|t| t.name == post_type).filter(|t| !t.capability_type.is_empty() && t.capability_type != "post") {
            Some(t) if t.capability_type == "page" => "pages".into(),
            Some(t) if !t.capability_plural.is_empty() => t.capability_plural.clone(),
            Some(t) => format!("{}s", t.capability_type),
            None => "posts".into(),
        }
    }

    fn map_meta_cap(&self, user_id: i64, cap: &str, object_id: Option<i64>) -> Vec<String> {
        let post_caps = |verb: &str, id: i64| -> Vec<String> {
            let Some(p) = self.get_post(id) else { return vec!["do_not_allow".into()] };
            let cap = |generic: String| self.type_cap(&p.post_type, &generic);
            if p.post_type == "attachment" && verb == "edit" {
                // Your own media needs upload_files; other people's needs edit_others_posts.
                return if p.author == user_id { vec!["upload_files".into()] } else { vec!["upload_files".into(), "edit_others_posts".into()] };
            }
            let own = p.author == user_id;
            // A trashed post counts as what it was before (so a contributor can't take back a
            // published post through the trash), and a scheduled post as a published one, as in
            // WordPress: otherwise a contributor could change it and it would go out unreviewed.
            let status = if p.status == "trash" { self.post_meta(p.id, "_wp_trash_meta_status") } else { p.status.clone() };
            let mut req = Vec::new();
            if !own {
                req.push(cap(format!("{verb}_others_posts")));
            }
            match status.as_str() {
                "publish" | "future" => req.push(cap(format!("{verb}_published_posts"))),
                "private" => req.push(cap(format!("{verb}_private_posts"))),
                _ if own => req.push(cap(format!("{verb}_posts"))),
                _ => {}
            }
            req
        };
        match (cap, object_id) {
            // Personal data requests belong to the privacy tools (site managers), whoever they name.
            ("edit_post" | "edit_page" | "delete_post" | "delete_page" | "read_post" | "read_page" | "publish_post", Some(id)) if self.get_post(id).is_some_and(|p| p.post_type == "user_request") => {
                vec!["manage_options".into()]
            }
            ("edit_post" | "edit_page", Some(id)) => post_caps("edit", id),
            ("delete_post" | "delete_page", Some(id)) => post_caps("delete", id),
            ("read_post" | "read_page", Some(id)) => match self.get_post(id) {
                // As WordPress's map_meta_cap: published, the reader's own, then private.
                Some(p) if ["publish", "inherit"].contains(&p.status.as_str()) || (p.author == user_id && user_id > 0) => vec!["read".into()],
                Some(p) if p.status == "private" => vec![self.type_cap(&p.post_type, "read_private_posts")],
                // Drafts, pending and scheduled posts and plugins' statuses (a shop's orders): only
                // for people who may edit it, as in WordPress, not every signed-in visitor.
                Some(_) => self.map_meta_cap(user_id, "edit_post", Some(id)),
                None => vec!["do_not_allow".into()],
            },
            ("publish_post", Some(id)) => match self.get_post(id) {
                Some(p) => vec![self.type_cap(&p.post_type, "publish_posts")],
                None => vec!["do_not_allow".into()],
            },
            ("edit_user", Some(id)) | ("delete_user", Some(id)) | ("promote_user", Some(id)) => {
                if id == user_id && cap == "edit_user" {
                    vec!["read".into()]
                } else {
                    vec![format!("{}s", cap)]
                }
            }
            ("edit_comment", Some(id)) => {
                // The post's edit capabilities too, as in WordPress: a moderator of blog comments
                // doesn't get the notes on a type with its own capabilities (a shop's orders).
                // A comment whose post is gone: edit_posts, as WordPress falls back to. No such
                // comment: nobody.
                match self.get_comment(id).map(|c| c.post_id) {
                    None => vec!["do_not_allow".into()],
                    Some(post) => {
                        let mut v = if post > 0 && self.get_post(post).is_some() { post_caps("edit", post) } else { vec!["edit_posts".into()] };
                        v.push("moderate_comments".into());
                        v
                    }
                }
            }
            ("upload_files", _) => vec!["upload_files".into()],
            // As in WordPress: the config switches win over every role.
            ("unfiltered_html", _) if self.cfg.disallow_unfiltered_html => vec!["do_not_allow".into()],
            ("edit_files" | "edit_plugins" | "edit_themes", _) if self.cfg.disallow_file_edit || self.cfg.disallow_file_mods => vec!["do_not_allow".into()],
            // Single-site WordPress: the privacy tools are for whoever manages the site.
            ("export_others_personal_data" | "erase_others_personal_data" | "manage_privacy_options", _) => vec!["manage_options".into()],
            ("manage_terms" | "edit_terms" | "delete_terms" | "assign_terms", _) => vec![if cap == "assign_terms" { "edit_posts" } else { "manage_categories" }.into()],
            // A term's own taxonomy decides, as WordPress's edit_term / delete_term / assign_term.
            ("edit_term" | "delete_term" | "assign_term", Some(id)) => match self.get_term(id) {
                Some(t) => vec![self.tax_cap(&t.taxonomy, &format!("{cap}s"))],
                None => vec!["do_not_allow".into()],
            },
            _ => vec![cap.to_string()],
        }
    }

    /// wp_insert_user(): create a user; returns the new id.
    pub fn insert_user(&self, login: &str, email: &str, password: &str, role: &str, display_name: &str) -> Result<i64, String> {
        let login = util::sanitize_user(login);
        if login.is_empty() {
            return Err("Please enter a username.".into());
        }
        if login.len() > 60 {
            return Err("Username may not be longer than 60 characters.".into());
        }
        if self.get_user_by("login", &login).is_some() {
            return Err("Sorry, that username already exists!".into());
        }
        if !util::is_email(email) {
            return Err("The email address is not correct.".into());
        }
        if self.get_user_by("email", email).is_some() {
            return Err("This email address is already registered.".into());
        }
        if password.is_empty() {
            return Err("Please enter a password.".into());
        }
        let nicename = util::sanitize_title(&login);
        let display = if display_name.is_empty() { login.clone() } else { display_name.to_string() };
        let now = util::mysql(&util::now_gmt());
        let id = self
            .db
            .insert(
                "INSERT INTO {users} (user_login, user_pass, user_nicename, user_email, user_registered, display_name) VALUES (?1,?2,?3,?4,?5,?6)",
                &params![login, hash_password(password), nicename, email, now, display],
            )
            .map_err(|e| e.to_string())?;
        for (k, v) in [("nickname", login.as_str()), ("first_name", ""), ("last_name", ""), ("description", ""), ("rich_editing", "true"), ("admin_color", "fresh"), ("show_admin_bar_front", "true")] {
            self.set_user_meta(id, k, v);
        }
        self.set_user_role(id, role);
        hooks::do_action(self, "user_register", &[json!(id)]);
        Ok(id)
    }

    pub fn update_user_fields(&self, id: i64, email: Option<&str>, url: Option<&str>, display_name: Option<&str>, password: Option<&str>) -> Result<(), String> {
        if let Some(e) = email {
            if !util::is_email(e) {
                return Err("The email address is not correct.".into());
            }
            if self.get_user_by("email", e).map(|u| u.id != id).unwrap_or(false) {
                return Err("This email address is already registered.".into());
            }
            let _ = self.db.execute("UPDATE {users} SET user_email=?1 WHERE ID=?2", &params![e, id]);
        }
        if let Some(u) = url {
            let _ = self.db.execute("UPDATE {users} SET user_url=?1 WHERE ID=?2", &params![u, id]);
        }
        if let Some(d) = display_name.filter(|d| !d.is_empty()) {
            let _ = self.db.execute("UPDATE {users} SET display_name=?1 WHERE ID=?2", &params![d, id]);
        }
        if let Some(p) = password.filter(|p| !p.is_empty()) {
            self.set_password(id, p);
        }
        hooks::do_action(self, "profile_update", &[json!(id)]);
        Ok(())
    }

    /// wp_set_password(): also signs the user out everywhere.
    pub fn set_password(&self, id: i64, password: &str) {
        let _ = self.db.execute("UPDATE {users} SET user_pass=?1, user_activation_key='' WHERE ID=?2", &params![hash_password(password), id]);
        self.destroy_all_sessions(id);
    }

    /// wp_delete_user(): posts are reassigned or deleted.
    pub fn delete_user(&self, id: i64, reassign: Option<i64>) {
        hooks::do_action(self, "delete_user", &[json!(id)]);
        match reassign {
            Some(to) => {
                let _ = self.db.execute("UPDATE {posts} SET post_author=?1 WHERE post_author=?2", &params![to, id]);
            }
            None => {
                let ids: Vec<i64> = self.db.col_i64("SELECT ID FROM {posts} WHERE post_author=?1", &params![id]);
                for p in ids {
                    self.delete_post(p, true);
                }
            }
        }
        let _ = self.db.execute("DELETE FROM {users} WHERE ID=?1", &params![id]);
        self.db.delete_all_meta(MetaType::User, id);
    }

    /// wp_authenticate(): login or email plus password.
    /// The name failed sign-ins count against: the account's own login when the typed name or
    /// email finds one, so another spelling of the same account (its email, a case or width the
    /// database folds) shares one count instead of starting a fresh one.
    pub fn throttle_name(&self, typed: &str) -> String {
        let t = typed.trim();
        if t.is_empty() {
            return String::new();
        }
        let user = if t.contains('@') { self.get_user_by("email", t) } else { self.get_user_by("login", t) };
        user.map(|u| u.login).unwrap_or_else(|| t.to_string())
    }

    /// A sign-in refused without looking at the account: the wrong-password answer, after the
    /// same work a password check does (against a stand-in hash).
    pub fn refuse_sign_in(&self, login: &str, password: &str) -> String {
        static STAND_IN: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| hash_password(&util::random_token(24)));
        let _ = check_password(password, &STAND_IN);
        hooks::do_action(self, "wp_login_failed", &[json!(login.trim())]);
        format!("<strong>Error:</strong> The username, email address or password is incorrect. <a href=\"{}\">Lost your password?</a>", util::esc_attr(&self.site_url("/rp-login?action=lostpassword")))
    }

    pub fn authenticate(&self, login: &str, password: &str) -> Result<User, String> {
        let login = login.trim();
        if login.is_empty() || password.is_empty() {
            return Err("<strong>Error:</strong> The username and password fields are required.".into());
        }
        let user = if login.contains('@') { self.get_user_by("email", login) } else { self.get_user_by("login", login) };
        // One message for an unknown account and a wrong password, and the same work for both
        // (a password check against a stand-in hash), so neither the words nor the response
        // time tell whether an account exists.
        let wrong = || {
            format!(
                "<strong>Error:</strong> The username, email address or password is incorrect. <a href=\"{}\">Lost your password?</a>",
                util::esc_attr(&self.site_url("/rp-login?action=lostpassword"))
            )
        };
        let Some(user) = user else {
            return Err(self.refuse_sign_in(login, password));
        };
        if !check_password(password, &user.pass) {
            hooks::do_action(self, "wp_login_failed", &[json!(login)]);
            return Err(wrong());
        }
        // Upgrade old hashes to the current scheme on login, as WordPress does.
        if !user.pass.starts_with("$wp") {
            let _ = self.db.execute("UPDATE {users} SET user_pass=?1 WHERE ID=?2", &params![hash_password(password), user.id]);
        }
        Ok(user)
    }

    /// Published posts by a user (author pages, bylines): kept until content changes.
    pub fn user_post_count(&self, id: i64) -> i64 {
        crate::posts::kept_count(format!("{}|{}|user_posts|{id}", self.db.description, self.db.prefix), || {
            self.db.query_i64("SELECT COUNT(*) FROM {posts} WHERE post_author=?1 AND post_type='post' AND post_status='publish'", &params![id])
        })
    }

    pub fn author_url(&self, u: &User) -> String {
        let link = if self.opt("permalink_structure").is_empty() { self.home_url(&format!("/?author={}", u.id)) } else { self.home_url(&format!("/author/{}/", u.nicename)) };
        if !self.hooks.has("author_link") {
            return link;
        }
        crate::hooks::filter_str(self, "author_link", &link, &[serde_json::json!(u.id), serde_json::json!(u.nicename)])
    }

    /// Initials avatar (no remote avatar service is contacted).
    pub fn avatar(&self, email: &str, name: &str, size: u32) -> String {
        let initial = name.chars().next().unwrap_or('?').to_uppercase().to_string();
        format!(
            r#"<span class="avatar" style="width:{size}px;height:{size}px;line-height:{size}px;background:{};font-size:{}px" aria-hidden="true">{}</span>"#,
            util::avatar_color(email),
            size / 2,
            util::esc_html(&initial)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn privacy_requests_are_for_site_managers_only() {
        let app = crate::testsite::site("caps-privacy");
        let editor = crate::testsite::user(&app, "ed", "editor");
        let contrib = crate::testsite::user(&app, "co", "contributor");
        let (id, _) = crate::privacy::create(&app, "co@example.com", crate::privacy::EXPORT, true).unwrap();
        app.db.execute("UPDATE {posts} SET post_author=?1 WHERE ID=?2", &crate::params![contrib, id]).unwrap();
        for uid in [editor, contrib] {
            for cap in ["delete_post", "edit_post", "read_post"] {
                assert!(!app.user_can(uid, cap, Some(id)), "{uid} {cap}");
            }
        }
        let admin = app.get_user_by("login", "admin").unwrap().id;
        assert!(app.user_can(admin, "delete_post", Some(id)));
    }

    #[test]
    fn unpublished_posts_are_read_by_their_editors_only() {
        let app = crate::testsite::site("caps-read-draft");
        let a = crate::testsite::user(&app, "sa", "subscriber");
        let b = crate::testsite::user(&app, "sb", "subscriber");
        let editor = crate::testsite::user(&app, "ed", "editor");
        crate::app::set_current_user(1);
        let id = app.save_post(crate::posts::PostInput { title: Some("Order".into()), status: Some("draft".into()), ..Default::default() }).unwrap();
        crate::app::set_current_user(0);
        app.db.execute("UPDATE {posts} SET post_author=?1, post_status='wc-processing' WHERE ID=?2", &crate::params![a, id]).unwrap();
        crate::reqcache::invalidate();
        assert!(!app.user_can(b, "read_post", Some(id)), "another customer's order");
        assert!(app.user_can(editor, "read_post", Some(id)));
        assert!(app.user_can(a, "read_post", Some(id)), "the customer's own order");
        app.db.execute("UPDATE {posts} SET post_status='publish' WHERE ID=?1", &crate::params![id]).unwrap();
        crate::reqcache::invalidate();
        assert!(app.user_can(b, "read_post", Some(id)), "published: anyone");
    }

    #[test]
    fn content_types_bring_their_own_capabilities() {
        let app = crate::testsite::site("caps-types");
        let author = crate::testsite::user(&app, "au", "author");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        let ty: crate::app::PostType =
            serde_json::from_value(json!({"name": "zz_coupon", "label": "Coupons", "capability_type": ["zz_coupon", "zz_coupons"], "capabilities": {"create_posts": "do_not_allow"}, "source": "zz"}))
                .unwrap();
        app.registry.write().register_post_type(ty);
        crate::reqcache::invalidate();
        assert_eq!(app.type_cap("zz_coupon", "edit_posts"), "edit_zz_coupons");
        assert!(!app.user_can(author, "edit_zz_coupons", None), "an author can't make coupons");
        assert!(app.user_can(admin, "edit_zz_coupons", None));
        assert!(!app.user_can(admin, &app.type_cap("zz_coupon", "create_posts"), None), "create_posts do_not_allow: nobody adds one by hand");
        assert_eq!(app.type_cap("post", "create_posts"), "edit_posts");
        // An irregular plural, and arguments as PHP or JavaScript pass them, don't fail.
        let ty: crate::app::PostType = serde_json::from_value(json!({"name": "zz_story", "label": "Stories", "capability_type": ["zz_story", "zz_stories"],
            "capabilities": {"edit_posts": "zz_tell", "create_posts": false}, "menu_position": "25", "publicly_queryable": 1, "exclude_from_search": "", "source": "zz"}))
        .unwrap();
        assert_eq!((ty.menu_position, ty.publicly_queryable, ty.exclude_from_search), (Some(25.0), Some(true), Some(false)));
        app.registry.write().register_post_type(ty);
        crate::reqcache::invalidate();
        assert_eq!(app.type_cap("zz_story", "publish_posts"), "publish_zz_stories");
        assert_eq!(app.type_cap("zz_story", "create_posts"), "zz_tell");
        // A role with only the mapped capability reaches the type's screens.
        assert!(!app.custom_type_editor(author));
        let mut roles = app.roles();
        roles["zz_teller"] = json!({"name": "Teller", "capabilities": {"read": true, "zz_tell": true}});
        app.update_option_json(&format!("{}user_roles", app.db.prefix), &roles);
        let teller = crate::testsite::user(&app, "tl", "zz_teller");
        crate::reqcache::invalidate();
        assert!(app.custom_type_editor(teller));
        // An editor can't search a type with its own capabilities (a shop's orders) through REST,
        // not even by the list's total.
        crate::app::set_current_user(admin);
        app.save_post(crate::posts::PostInput { post_type: Some("zz_coupon".into()), title: Some("secretcustomer".into()), status: Some("draft".into()), ..Default::default() }).unwrap();
        let editor = crate::testsite::user(&app, "ed2", "editor");
        crate::app::set_current_user(editor);
        let (status, _, headers) = crate::rest::internal_request(&app, "GET", "/wp/v2/zz_coupon?status=draft&search=secretcustomer", json!(null));
        assert!(status >= 400 || headers.contains(&("X-WP-Total".into(), "0".into())), "{status} {headers:?}");
        crate::app::set_current_user(0);
    }

    #[test]
    fn user_lists_page_and_filter_in_the_database() {
        let app = crate::testsite::site("users-list");
        for (login, role) in [("zz_ann", "editor"), ("zz_bob", "author"), ("zz_cat", "editor"), ("zz_dan", "subscriber")] {
            crate::testsite::user(&app, login, role);
        }
        let logins = |r: (Vec<User>, i64)| (r.0.into_iter().map(|u| u.login).filter(|l| l.starts_with("zz_")).collect::<Vec<_>>(), r.1);
        assert_eq!(logins(app.users(Some("editor"), None, -1, 0)), (vec!["zz_ann".to_string(), "zz_cat".to_string()], 2));
        assert_eq!(logins(app.users(None, Some("ZZ_"), 2, 1)), (vec!["zz_bob".to_string(), "zz_cat".to_string()], 4), "search ignores case; a page and the total");
        assert_eq!(app.users(Some("edit"), None, -1, 0).1, 0, "a role is matched whole");
        assert_eq!(app.users(None, Some("100%_"), -1, 0).1, 0, "LIKE characters are literal");
        // Found by login as stored and ignoring case.
        assert!(app.get_user_by("login", "zz_ann").is_some() && app.get_user_by("login", "ZZ_Ann").is_some());
    }

    #[test]
    fn taxonomies_bring_their_own_capabilities() {
        let app = crate::testsite::site("caps-taxes");
        let editor = crate::testsite::user(&app, "ed", "editor");
        let admin = app.get_user_by("login", "admin").unwrap().id;
        let tx: crate::app::Taxonomy = serde_json::from_value(json!({"name": "zz_brand", "label": "Brands", "object_types": ["post"], "hierarchical": true, "show_ui": true, "show_in_rest": true,
            "capabilities": {"manage_terms": "zz_manage_brands", "edit_terms": "zz_manage_brands", "delete_terms": "zz_manage_brands", "assign_terms": "zz_assign_brands"}, "source": "zz"}))
        .unwrap();
        app.registry.write().register_taxonomy(tx);
        let mut roles = app.roles();
        roles["zz_brander"] = json!({"name": "Brander", "capabilities": {"read": true, "zz_manage_brands": true}});
        app.update_option_json(&format!("{}user_roles", app.db.prefix), &roles);
        let brander = crate::testsite::user(&app, "br", "zz_brander");
        crate::reqcache::invalidate();
        assert_eq!(app.tax_cap("zz_brand", "edit_terms"), "zz_manage_brands");
        assert_eq!(app.tax_cap("category", "edit_terms"), "manage_categories");
        assert!(app.user_can(admin, "zz_manage_brands", None) && app.user_can(admin, "zz_assign_brands", None), "administrators get a taxonomy's capabilities");
        let req = |uid: i64, method: &str, path: &str, body: Value| {
            crate::app::set_current_user(uid);
            let r = crate::rest::internal_request(&app, method, path, body);
            crate::app::set_current_user(0);
            r.0
        };
        assert_eq!(req(editor, "POST", "/wp/v2/zz_brand", json!({"name": "Acme"})), 403, "manage_categories isn't the brand's capability");
        assert_eq!(req(brander, "POST", "/wp/v2/zz_brand", json!({"name": "Acme"})), 201);
        let term = app.get_terms("zz_brand", &Default::default()).0[0].term_id;
        assert!(app.user_can(brander, "edit_term", Some(term)) && !app.user_can(editor, "edit_term", Some(term)));
        // Assigning needs assign_terms: an editor can't tag a post with a brand.
        assert_eq!(req(editor, "POST", "/wp/v2/posts", json!({"title": "x", "zz_brand": [term]})), 403);
        assert_eq!(req(admin, "POST", "/wp/v2/posts", json!({"title": "x", "zz_brand": [term]})), 201);
        assert_eq!(req(editor, "DELETE", &format!("/wp/v2/zz_brand/{term}?force=true"), Value::Null), 403);
        assert_eq!(req(brander, "DELETE", &format!("/wp/v2/zz_brand/{term}?force=true"), Value::Null), 200);
    }

    #[test]
    fn config_switches_beat_every_role() {
        let app = crate::testsite::site_with("caps-switches", |c| {
            c.disallow_unfiltered_html = true;
            c.disallow_file_edit = true;
        });
        let admin = app.get_user_by("login", "admin").unwrap().id;
        assert!(app.user_can(admin, "manage_options", None));
        for cap in ["unfiltered_html", "edit_files", "edit_plugins", "edit_themes"] {
            assert!(!app.user_can(admin, cap, None), "{cap}");
        }
        let plain = crate::testsite::site("caps-plain");
        let admin = plain.get_user_by("login", "admin").unwrap().id;
        assert!(plain.user_can(admin, "unfiltered_html", None) && plain.user_can(admin, "edit_plugins", None));
    }

    #[test]
    fn password_roundtrip() {
        let h = hash_password("correct horse");
        assert!(h.starts_with("$wp$2y$"));
        assert!(check_password("correct horse", &h));
        assert!(!check_password("wrong", &h));
    }
    #[test]
    fn phpass_known_vector() {
        // phpass portable hash of "test12345" generated by WordPress's class-phpass.php.
        assert!(phpass_check("test12345", "$P$9IQRaTwmfeRo7ud9Fh4E2PdI0S3r.L0"));
    }

    #[test]
    fn contributor_scheduled_and_trashed_published_posts() {
        use crate::posts::PostInput;
        let app = crate::testsite::site("caps-contrib");
        let c = crate::testsite::user(&app, "contrib", "contributor");
        let author = crate::testsite::user(&app, "auth", "author");
        let mk = |status: &str, date: Option<&str>| {
            app.save_post(PostInput { title: Some("T".into()), status: Some(status.into()), author: Some(c), date: date.map(String::from), ..Default::default() }).unwrap()
        };
        let draft = mk("draft", None);
        assert!(app.user_can(c, "edit_post", Some(draft)) && app.user_can(c, "delete_post", Some(draft)));
        let future = mk("future", Some("2099-01-01 00:00:00"));
        assert_eq!(app.get_post(future).unwrap().status, "future");
        assert!(!app.user_can(c, "edit_post", Some(future)));
        assert!(!app.user_can(c, "delete_post", Some(future)));
        let trashed = mk("publish", None);
        assert!(app.trash_post(trashed));
        assert_eq!(app.post_meta(trashed, "_wp_trash_meta_status"), "publish");
        assert!(!app.user_can(c, "edit_post", Some(trashed)));
        // Untrash (admin screen, admin-ajax) checks delete_post: refused.
        assert!(!app.user_can(c, "delete_post", Some(trashed)));
        // A trashed draft stays the contributor's own.
        let trashed_draft = mk("draft", None);
        app.trash_post(trashed_draft);
        assert!(app.user_can(c, "delete_post", Some(trashed_draft)));
        // Another author's scheduled post: an author has no edit_others_posts.
        assert!(!app.user_can(author, "edit_post", Some(future)));
        // REST: changing the date of a scheduled post (which would publish it) is refused too.
        crate::app::set_current_user(c);
        let (status, _, _) = crate::rest::internal_request(&app, "POST", &format!("/wp/v2/posts/{future}"), serde_json::json!({"date": "2000-01-01T00:00:00"}));
        crate::app::set_current_user(0);
        assert_eq!(status, 403);
        assert_eq!(app.get_post(future).unwrap().status, "future");
    }
}

#[cfg(test)]
mod caps_cache_tests {
    /// Permission checks reuse the parsed roles and a user's capabilities within a request,
    /// and still see a role change made in that request at once.
    #[test]
    fn caps_kept_per_request_and_follow_changes() {
        let app = crate::testsite::site("caps-cache");
        let ed = crate::testsite::user(&app, "ed", "editor");
        crate::reqcache::begin();
        assert!(app.user_can(ed, "edit_others_posts", None));
        assert!(!app.user_can(ed, "manage_options", None));
        // Another test's write in between starts the request cache over: try a few times.
        let same = (0..50).any(|_| std::sync::Arc::ptr_eq(&app.user_caps_shared(ed), &app.user_caps_shared(ed)));
        assert!(same, "worked out once per request");
        assert!(std::sync::Arc::ptr_eq(&app.roles_parsed(), &app.roles_parsed()), "roles parsed once");
        // A new role for the user: seen at once.
        app.set_user_role(ed, "administrator");
        assert!(app.user_can(ed, "manage_options", None));
        // The roles themselves changed (stored PHP-serialized, as WordPress does): seen at once.
        let mut roles = app.roles();
        roles["administrator"]["capabilities"]["manage_options"] = serde_json::json!(false);
        app.update_option(&format!("{}user_roles", app.db.prefix), &crate::util::php_serialize(&roles));
        assert!(!app.user_can(ed, "manage_options", None));
        crate::reqcache::end();
        assert!(!app.user_can(ed, "manage_options", None), "outside a request too");
    }

    /// An author's post count is kept, and follows a new post at once.
    #[test]
    fn user_post_count_follows_changes() {
        let app = crate::testsite::site("user-post-count");
        let au = crate::testsite::user(&app, "au", "author");
        assert_eq!(app.user_post_count(au), 0);
        assert_eq!(app.user_post_count(au), 0);
        app.save_post(crate::posts::PostInput { title: Some("By au".into()), status: Some("publish".into()), author: Some(au), ..Default::default() }).unwrap();
        assert_eq!(app.user_post_count(au), 1);
    }
}
