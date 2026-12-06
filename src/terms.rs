//! Taxonomies and terms: categories, tags and custom taxonomies (taxonomy.php).

use crate::app::App;
use crate::db::{params, MetaType, Row, Val};
use crate::hooks;
use crate::util;
use serde::Serialize;
use serde_json::json;

#[derive(Clone, Debug, Serialize, Default)]
pub struct Term {
    pub term_id: i64,
    pub name: String,
    pub slug: String,
    pub term_group: i64,
    pub term_taxonomy_id: i64,
    pub taxonomy: String,
    pub description: String,
    pub parent: i64,
    pub count: i64,
}

const SELECT: &str =
    "SELECT t.term_id, t.name, t.slug, t.term_group, tt.term_taxonomy_id, tt.taxonomy, tt.description, tt.parent, tt.count FROM {terms} t JOIN {term_taxonomy} tt ON tt.term_id=t.term_id";

fn row(r: &Row) -> Term {
    Term { term_id: r.i64(0), name: r.str(1), slug: r.str(2), term_group: r.i64(3), term_taxonomy_id: r.i64(4), taxonomy: r.str(5), description: r.str(6), parent: r.i64(7), count: r.i64(8) }
}

#[derive(Default, Clone)]
pub struct TermQuery {
    pub hide_empty: bool,
    pub parent: Option<i64>,
    pub search: Option<String>,
    pub include: Vec<i64>,
    pub slug: Option<String>,
    pub orderby: String,
    pub order: String,
    pub limit: i64,
    pub offset: i64,
}

impl App {
    fn term_query(&self, sql: &str, p: &[Val]) -> Vec<Term> {
        self.term_query_keyed(format!("{sql}|{p:?}"), sql, p)
    }

    /// Per-request keys of the lookups by id: short, so filing a whole list of terms under
    /// them costs little.
    fn by_id_key(term_id: i64) -> String {
        format!("id|{term_id}")
    }

    fn by_id_in_key(term_id: i64, taxonomy: &str) -> String {
        format!("in|{term_id}|{taxonomy}")
    }

    fn term_query_keyed(&self, key: String, sql: &str, p: &[Val]) -> Vec<Term> {
        crate::reqcache::term_query(key, || {
            let terms: Vec<Term> = self.db.rows(sql, p).iter().map(row).collect();
            self.remember_terms(&terms);
            terms
        })
    }

    /// Terms just loaded as a list: answer later lookups of each one by id from them, and load
    /// their meta together (a list of categories with images: one query, not one per term).
    fn remember_terms(&self, terms: &[Term]) {
        if terms.len() < 2 {
            return;
        }
        crate::reqcache::remember_term_list(terms.iter().map(|t| (t.term_id, t.taxonomy.clone())).collect());
        for t in terms {
            crate::reqcache::put_term_query(Self::by_id_in_key(t.term_id, &t.taxonomy), vec![t.clone()]);
            crate::reqcache::put_term_query(Self::by_id_key(t.term_id), vec![t.clone()]);
        }
        let mut ids: Vec<i64> = terms.iter().map(|t| t.term_id).collect();
        ids.sort_unstable();
        ids.dedup();
        self.db.prime_meta(MetaType::Term, &ids);
    }

    pub fn get_term(&self, term_id: i64) -> Option<Term> {
        self.term_query_keyed(Self::by_id_key(term_id), &format!("{SELECT} WHERE t.term_id=?1 ORDER BY tt.term_taxonomy_id LIMIT 1"), &params![term_id]).into_iter().next()
    }

    pub fn get_term_in(&self, term_id: i64, taxonomy: &str) -> Option<Term> {
        self.term_query_keyed(Self::by_id_in_key(term_id, taxonomy), &format!("{SELECT} WHERE t.term_id=?1 AND tt.taxonomy=?2"), &params![term_id, taxonomy]).into_iter().next()
    }

    /// get_term_by(): `slug`, `name` or `id`.
    pub fn get_term_by(&self, field: &str, value: &str, taxonomy: &str) -> Option<Term> {
        let col = match field {
            "slug" => "t.slug",
            "name" => "t.name",
            "id" | "term_id" => return value.parse().ok().and_then(|id| self.get_term_in(id, taxonomy)),
            _ => return None,
        };
        // A slug as stored first, through the slug index (slugs are lower case); then ignoring case.
        let exact =
            (field == "slug").then(|| self.term_query(&format!("{SELECT} WHERE {col}=?1 AND tt.taxonomy=?2 ORDER BY t.term_id LIMIT 1"), &params![value, taxonomy]).into_iter().next()).flatten();
        // MySQL's `=` already ignores case: asked again only on SQLite and PostgreSQL.
        if field == "slug" && self.db.dialect == crate::db::Dialect::Mysql {
            return exact;
        }
        exact.or_else(|| self.term_query(&format!("{SELECT} WHERE LOWER({col})=LOWER(?1) AND tt.taxonomy=?2 ORDER BY t.term_id LIMIT 1"), &params![value, taxonomy]).into_iter().next())
    }

    /// get_terms()
    pub fn get_terms(&self, taxonomy: &str, q: &TermQuery) -> (Vec<Term>, i64) {
        if q.limit > 0 {
            return self.get_terms_page(taxonomy, q);
        }
        let mut terms = self.term_query(&format!("{SELECT} WHERE tt.taxonomy=?1"), &params![taxonomy]);
        if q.hide_empty {
            terms.retain(|t| t.count > 0);
        }
        if let Some(p) = q.parent {
            terms.retain(|t| t.parent == p);
        }
        if let Some(s) = q.search.as_ref().filter(|s| !s.is_empty()) {
            let s = s.to_lowercase();
            terms.retain(|t| t.name.to_lowercase().contains(&s) || t.slug.contains(&s));
        }
        if !q.include.is_empty() {
            terms.retain(|t| q.include.contains(&t.term_id));
        }
        if let Some(s) = &q.slug {
            terms.retain(|t| &t.slug == s);
        }
        match q.orderby.as_str() {
            "count" => terms.sort_by_key(|t| t.count),
            "id" | "term_id" => terms.sort_by_key(|t| t.term_id),
            "slug" => terms.sort_by(|a, b| a.slug.cmp(&b.slug)),
            _ => terms.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        }
        if q.order.eq_ignore_ascii_case("desc") {
            terms.reverse();
        }
        let total = terms.len() as i64;
        let limit = if q.limit <= 0 { usize::MAX } else { q.limit as usize };
        (terms.into_iter().skip(q.offset.max(0) as usize).take(limit).collect(), total)
    }

    /// One page of terms (REST `?per_page=10`, a tag list with a number): filtered, ordered and
    /// cut by the database, so a taxonomy with thousands of tags isn't read whole for ten.
    fn get_terms_page(&self, taxonomy: &str, q: &TermQuery) -> (Vec<Term>, i64) {
        let mut wh = vec!["tt.taxonomy=?".to_string()];
        let mut args: Vec<Val> = vec![Val::Text(taxonomy.to_string())];
        if q.hide_empty {
            wh.push("tt.count>0".into());
        }
        if let Some(p) = q.parent {
            wh.push("tt.parent=?".into());
            args.push(Val::Int(p));
        }
        if let Some(s) = q.search.as_ref().filter(|s| !s.is_empty()) {
            let pat = format!("%{}%", crate::dbtools::like_escape(&s.to_lowercase()));
            wh.push("(LOWER(t.name) LIKE ? ESCAPE '!' OR t.slug LIKE ? ESCAPE '!')".into());
            args.extend([Val::Text(pat.clone()), Val::Text(pat)]);
        }
        if !q.include.is_empty() {
            wh.push(format!("t.term_id IN ({})", q.include.iter().take(1000).map(|i| i.to_string()).collect::<Vec<_>>().join(",")));
        }
        if let Some(s) = &q.slug {
            wh.push("t.slug=?".into());
            args.push(Val::Text(s.clone()));
        }
        let dir = if q.order.eq_ignore_ascii_case("desc") { "DESC" } else { "ASC" };
        let by = match q.orderby.as_str() {
            "count" => "tt.count",
            "id" | "term_id" => "t.term_id",
            "slug" => "t.slug",
            _ => "LOWER(t.name)",
        };
        // Numbered placeholders, as the rest of the core writes them.
        let mut n = 0;
        let wh: String = wh
            .join(" AND ")
            .chars()
            .map(|c| {
                if c == '?' {
                    n += 1;
                    format!("?{n}")
                } else {
                    c.to_string()
                }
            })
            .collect();
        let total = self.db.query_i64(&format!("SELECT COUNT(*) FROM {{terms}} t JOIN {{term_taxonomy}} tt ON tt.term_id=t.term_id WHERE {wh}"), &args);
        let sql = format!("{SELECT} WHERE {wh} ORDER BY {by} {dir}, t.term_id {dir} LIMIT {} OFFSET {}", q.limit, q.offset.max(0));
        (self.term_query(&sql, &args), total)
    }

    /// Terms ordered as a tree (parents first, children indented) for admin lists.
    pub fn terms_tree(&self, taxonomy: &str) -> Vec<(usize, Term)> {
        let (all, _) = self.get_terms(taxonomy, &TermQuery::default());
        fn walk(all: &[Term], parent: i64, depth: usize, out: &mut Vec<(usize, Term)>) {
            for t in all.iter().filter(|t| t.parent == parent) {
                out.push((depth, t.clone()));
                if depth < 10 {
                    walk(all, t.term_id, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&all, 0, 0, &mut out);
        // Orphans whose parent is gone.
        for t in &all {
            if !out.iter().any(|(_, o)| o.term_id == t.term_id) {
                out.push((0, t.clone()));
            }
        }
        out
    }

    /// wp_insert_term()
    /// Term names and descriptions are filtered for users who may not post unfiltered HTML
    /// (themes print descriptions as HTML).
    fn term_filtered(&self) -> bool {
        let uid = crate::app::current_user_id();
        match crate::app::ctx().plugin {
            Some(_) => crate::plugins::current_plugin_lacks(self, "site"),
            None => uid > 0 && !self.user_can(uid, "unfiltered_html", None),
        }
    }

    pub fn insert_term(&self, name: &str, taxonomy: &str, slug: &str, description: &str, parent: i64) -> Result<Term, String> {
        let (name_f, description_f);
        let (name, description) = if self.term_filtered() {
            name_f = util::kses_title(name);
            description_f = util::kses(description);
            (name_f.as_str(), description_f.as_str())
        } else {
            (name, description)
        };
        let name = name.trim();
        if name.is_empty() {
            return Err("A name is required for this term.".into());
        }
        if self.taxonomy(taxonomy).is_none() {
            return Err("Invalid taxonomy.".into());
        }
        if let Some(existing) = self.get_term_by("name", name, taxonomy) {
            if existing.parent == parent {
                return Err(format!("A term with the name provided already exists in this taxonomy.|{}", existing.term_id));
            }
        }
        let base = util::sanitize_title(if slug.is_empty() { name } else { slug });
        let mut s = base.clone();
        let mut n = 2;
        while self.get_term_by("slug", &s, taxonomy).is_some() {
            s = format!("{base}-{n}");
            n += 1;
        }
        let term_id = self.db.insert("INSERT INTO {terms} (name, slug) VALUES (?1, ?2)", &params![name, s]).map_err(|e| e.to_string())?;
        self.db
            .insert("INSERT INTO {term_taxonomy} (term_id, taxonomy, description, parent, count) VALUES (?1,?2,?3,?4,0)", &params![term_id, taxonomy, description, parent])
            .map_err(|e| e.to_string())?;
        hooks::do_action(self, "created_term", &[json!(term_id), json!(taxonomy)]);
        hooks::do_action(self, &format!("created_{taxonomy}"), &[json!(term_id)]);
        self.get_term_in(term_id, taxonomy).ok_or_else(|| "Could not insert term.".into())
    }

    pub fn update_term(&self, term_id: i64, taxonomy: &str, name: Option<&str>, slug: Option<&str>, description: Option<&str>, parent: Option<i64>) -> Result<Term, String> {
        let t = self.get_term_in(term_id, taxonomy).ok_or("Term does not exist.")?;
        let filtered = self.term_filtered();
        let name = name.map(|s| if filtered { util::kses_title(s) } else { s.to_string() }).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or(t.name.clone());
        let description_f = description.map(|d| if filtered { util::kses(d) } else { d.to_string() });
        let description = description_f.as_deref();
        let mut new_slug = slug.map(util::sanitize_title).filter(|s| !s.is_empty()).unwrap_or(t.slug.clone());
        if new_slug != t.slug && self.get_term_by("slug", &new_slug, taxonomy).is_some() {
            return Err(format!("The slug “{new_slug}” is already in use by another term."));
        }
        if new_slug.is_empty() {
            new_slug = util::sanitize_title(&name);
        }
        let parent = parent.unwrap_or(t.parent);
        if parent == term_id {
            return Err("A term cannot be its own parent.".into());
        }
        let _ = self.db.execute("UPDATE {terms} SET name=?1, slug=?2 WHERE term_id=?3", &params![name, new_slug, term_id]);
        let _ = self.db.execute("UPDATE {term_taxonomy} SET description=?1, parent=?2 WHERE term_id=?3 AND taxonomy=?4", &params![description.unwrap_or(&t.description), parent, term_id, taxonomy]);
        hooks::do_action(self, "edited_term", &[json!(term_id), json!(taxonomy)]);
        self.get_term_in(term_id, taxonomy).ok_or_else(|| "Term vanished.".into())
    }

    /// wp_delete_term(): posts left without a category get the default one.
    pub fn delete_term(&self, term_id: i64, taxonomy: &str) -> Result<(), String> {
        let t = self.get_term_in(term_id, taxonomy).ok_or("Term does not exist.")?;
        if taxonomy == "category" && term_id == self.opt_i64("default_category", 1) {
            return Err("The default category cannot be deleted.".into());
        }
        let objects: Vec<i64> = self.db.col_i64("SELECT object_id FROM {term_relationships} WHERE term_taxonomy_id=?1", &params![t.term_taxonomy_id]);
        let _ = self.db.execute("DELETE FROM {term_relationships} WHERE term_taxonomy_id=?1", &params![t.term_taxonomy_id]);
        let _ = self.db.execute("UPDATE {term_taxonomy} SET parent=?1 WHERE parent=?2 AND taxonomy=?3", &params![t.parent, term_id, taxonomy]);
        let _ = self.db.execute("DELETE FROM {term_taxonomy} WHERE term_taxonomy_id=?1", &params![t.term_taxonomy_id]);
        let still_used = self.db.query_i64("SELECT COUNT(*) FROM {term_taxonomy} WHERE term_id=?1", &params![term_id]);
        if still_used == 0 {
            let _ = self.db.execute("DELETE FROM {terms} WHERE term_id=?1", &params![term_id]);
            self.db.delete_all_meta(MetaType::Term, term_id);
        }
        if taxonomy == "category" {
            let def = self.opt_i64("default_category", 1);
            for o in objects {
                if self.object_terms(o, "category").is_empty() {
                    self.set_object_terms(o, "category", &[def]);
                }
            }
        }
        hooks::do_action(self, "delete_term", &[json!(term_id), json!(taxonomy)]);
        Ok(())
    }

    /// `tt.taxonomy` in a filter on an object's terms. On SQLite `+tt.taxonomy`: with no planner
    /// statistics it would start from every term of the taxonomy (a site's thousands of tags) and
    /// look each up for the post; the hint makes it start from the post's few relationships.
    fn taxonomy_filter_col(&self) -> &'static str {
        if self.db.dialect == crate::db::Dialect::Sqlite {
            "+tt.taxonomy"
        } else {
            "tt.taxonomy"
        }
    }

    /// The terms of objects (`objects`: `=?1` or `IN (1,2)`) in taxonomies (`taxonomies`: `=?2`
    /// or `IN (?1,?2)`), with each row's object id last.
    pub(crate) fn object_terms_sql(&self, objects: &str, taxonomies: &str) -> String {
        let select = SELECT.replacen("tt.count FROM", "tt.count, tr.object_id FROM", 1);
        let tax = self.taxonomy_filter_col();
        format!("{select} JOIN {{term_relationships}} tr ON tr.term_taxonomy_id=tt.term_taxonomy_id WHERE tr.object_id {objects} AND {tax} {taxonomies} ORDER BY t.name")
    }

    pub fn object_terms(&self, object_id: i64, taxonomy: &str) -> Vec<Term> {
        crate::reqcache::terms(object_id, taxonomy, || self.term_query(&self.object_terms_sql("=?1", "=?2"), &params![object_id, taxonomy]))
    }

    /// The terms of many objects in these taxonomies, in one query, for object_terms() to answer
    /// from (a list's categories, tags and plugin taxonomies).
    pub fn prime_object_terms(&self, ids: &[i64], taxonomies: &[String]) {
        if !crate::reqcache::active() || ids.is_empty() || taxonomies.is_empty() {
            return;
        }
        let wanted: Vec<(i64, &String)> = ids.iter().flat_map(|id| taxonomies.iter().map(move |t| (*id, t))).filter(|(id, t)| crate::reqcache::terms_missing(*id, t)).collect();
        if wanted.is_empty() {
            return;
        }
        let mut ids: Vec<i64> = wanted.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        let list = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let ph = (0..taxonomies.len()).map(|i| format!("?{}", i + 1)).collect::<Vec<_>>().join(",");
        let args: Vec<crate::db::Val> = taxonomies.iter().map(|t| crate::db::Val::from(t.as_str())).collect();
        let rows = self.db.rows(&self.object_terms_sql(&format!("IN ({list})"), &format!("IN ({ph})")), &args);
        let mut by: std::collections::HashMap<(i64, String), Vec<Term>> = wanted.iter().map(|(id, t)| ((*id, (*t).clone()), Vec::new())).collect();
        let mut all = Vec::new();
        for r in &rows {
            let t = row(r);
            if let Some(v) = by.get_mut(&(r.i64(9), t.taxonomy.clone())) {
                v.push(t.clone());
            }
            all.push(t);
        }
        self.remember_terms(&all);
        for ((id, tax), terms) in by {
            crate::reqcache::put_terms(id, &tax, terms);
        }
    }

    pub fn object_tt_ids(&self, object_id: i64) -> Vec<i64> {
        self.db.col_i64("SELECT term_taxonomy_id FROM {term_relationships} WHERE object_id=?1", &params![object_id])
    }

    /// wp_set_object_terms() with term ids (replaces the current set).
    pub fn set_object_terms(&self, object_id: i64, taxonomy: &str, term_ids: &[i64]) {
        let old: Vec<i64> = self.object_terms(object_id, taxonomy).iter().map(|t| t.term_taxonomy_id).collect();
        let _ = self
            .db
            .execute("DELETE FROM {term_relationships} WHERE object_id=?1 AND term_taxonomy_id IN (SELECT term_taxonomy_id FROM {term_taxonomy} WHERE taxonomy=?2)", &params![object_id, taxonomy]);
        let mut new = Vec::new();
        for id in term_ids {
            if let Some(t) = self.get_term_in(*id, taxonomy) {
                if self.db.query_i64("SELECT COUNT(*) FROM {term_relationships} WHERE object_id=?1 AND term_taxonomy_id=?2", &params![object_id, t.term_taxonomy_id]) == 0 {
                    let _ = self.db.execute("INSERT INTO {term_relationships} (object_id, term_taxonomy_id, term_order) VALUES (?1, ?2, 0)", &params![object_id, t.term_taxonomy_id]);
                }
                new.push(t.term_taxonomy_id);
            }
        }
        for tt in old.iter().chain(new.iter()) {
            self.update_term_count(*tt);
        }
        hooks::do_action(self, "set_object_terms", &[json!(object_id), json!(term_ids), json!(taxonomy)]);
    }

    /// Tag-style input: names separated by commas, created when missing.
    pub fn term_ids_from_names(&self, names: &str, taxonomy: &str) -> Vec<i64> {
        names
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .filter_map(|n| self.get_term_by("name", n, taxonomy).or_else(|| self.insert_term(n, taxonomy, "", "", 0).ok()).map(|t| t.term_id))
            .collect()
    }

    /// _update_post_term_count(): published objects only.
    pub fn update_term_count(&self, tt_id: i64) {
        let n = self.db.query_i64("SELECT COUNT(*) FROM {term_relationships} tr JOIN {posts} p ON p.ID=tr.object_id WHERE tr.term_taxonomy_id=?1 AND p.post_status='publish'", &params![tt_id]);
        let _ = self.db.execute("UPDATE {term_taxonomy} SET count=?1 WHERE term_taxonomy_id=?2", &params![n, tt_id]);
    }

    pub fn recount_all_terms(&self) {
        let ids: Vec<i64> = self.db.col_i64("SELECT term_taxonomy_id FROM {term_taxonomy}", &[]);
        for id in ids {
            self.update_term_count(id);
        }
    }

    /// get_term_link()
    /// get_term_link(), with the `term_link` filter.
    pub fn term_link(&self, t: &Term) -> String {
        let link = crate::permalinks::map_link(self, &self.term_link_raw(t));
        if !self.hooks.has("term_link") {
            return link;
        }
        // Kept links are reused only for the same unfiltered link.
        if let Some(done) = crate::reqcache::link('t', t.term_id, &link) {
            return done;
        }
        // A plugin filters term links: for a term from a list, the whole list in one call.
        let plugin_filters = self.hooks.handlers("term_link").iter().any(|h| matches!(h.callback, hooks::Callback::Plugin(_)));
        if plugin_filters {
            if let Some(list) = crate::reqcache::term_list_of(t.term_id) {
                let terms: Vec<Term> = list.iter().filter_map(|(id, tax)| if *id == t.term_id { Some(t.clone()) } else { self.get_term_in(*id, tax) }).collect();
                let raws: Vec<String> = terms.iter().map(|x| crate::permalinks::map_link(self, &self.term_link_raw(x))).collect();
                let items: Vec<(serde_json::Value, Vec<serde_json::Value>)> =
                    terms.iter().zip(&raws).map(|(x, l)| (json!(l), vec![json!({"id": x.term_id, "taxonomy": x.taxonomy, "slug": x.slug})])).collect();
                let outs = hooks::apply_filters_batch(self, "term_link", items);
                for ((x, l), v) in terms.iter().zip(&raws).zip(outs) {
                    let s = match v {
                        serde_json::Value::String(s) => s,
                        serde_json::Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    crate::reqcache::put_link('t', x.term_id, l.clone(), s);
                }
                if let Some(done) = crate::reqcache::link('t', t.term_id, &link) {
                    return done;
                }
            }
        }
        let out = hooks::filter_str(self, "term_link", &link, &[json!({"id": t.term_id, "taxonomy": t.taxonomy, "slug": t.slug})]);
        crate::reqcache::put_link('t', t.term_id, link, out.clone());
        out
    }

    fn term_link_raw(&self, t: &Term) -> String {
        let pretty = !self.opt("permalink_structure").is_empty();
        let tax = self.taxonomy(&t.taxonomy);
        if !pretty || tax.as_ref().is_some_and(|x| x.source != "core" && !x.has_pretty_address()) {
            return match t.taxonomy.as_str() {
                "category" => self.home_url(&format!("/?cat={}", t.term_id)),
                "post_tag" => self.home_url(&format!("/?tag={}", t.slug)),
                other => self.home_url(&format!("/?{other}={}", t.slug)),
            };
        }
        let base = match t.taxonomy.as_str() {
            "category" => {
                let b = self.opt("category_base");
                if b.is_empty() {
                    "category".to_string()
                } else {
                    b.trim_matches('/').to_string()
                }
            }
            "post_tag" => {
                let b = self.opt("tag_base");
                if b.is_empty() {
                    "tag".to_string()
                } else {
                    b.trim_matches('/').to_string()
                }
            }
            _ => tax.map(|x| crate::permalinks::tax_base(self, &x)).unwrap_or_else(|| t.taxonomy.clone()),
        };
        // Hierarchical terms include their ancestors' slugs.
        let mut slugs = vec![t.slug.clone()];
        let mut parent = t.parent;
        while parent > 0 && slugs.len() < 10 {
            match self.get_term_in(parent, &t.taxonomy) {
                Some(p) => {
                    slugs.insert(0, p.slug.clone());
                    parent = p.parent;
                }
                None => break,
            }
        }
        self.home_url(&format!("/{base}/{}/", slugs.join("/")))
    }
}
