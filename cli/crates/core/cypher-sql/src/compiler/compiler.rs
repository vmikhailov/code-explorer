use std::borrow::Cow;
use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;

use crate::ast::*;
use crate::error::Result;

use super::decomp::DecomposedBranch;
use super::result::CompiledQuery;
use super::schema::{SchemaConfig, DEFAULT_MAX_PATH_TRAVERSALS};
use super::templates::{render_query, JoinModel, QueryModel};
use super::validation::{sanitize_sql_literal, validate_query};

#[inline]
pub(crate) fn is_reserved_keyword(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 2 || bytes.len() > 8 {
        return false;
    }
    let mut lower = [0u8; 8];
    for (i, &b) in bytes.iter().enumerate() {
        lower[i] = b.to_ascii_lowercase();
    }
    matches!(
        &lower[..bytes.len()],
        b"in" | b"order"
            | b"group"
            | b"by"
            | b"where"
            | b"from"
            | b"select"
            | b"join"
            | b"table"
            | b"index"
            | b"as"
            | b"on"
            | b"case"
            | b"when"
            | b"then"
            | b"else"
            | b"end"
            | b"with"
            | b"limit"
            | b"offset"
            | b"union"
            | b"all"
            | b"distinct"
            | b"values"
            | b"into"
            | b"set"
            | b"update"
            | b"delete"
            | b"insert"
            | b"drop"
            | b"create"
            | b"alter"
            | b"not"
            | b"and"
            | b"or"
            | b"is"
            | b"null"
            | b"like"
            | b"glob"
            | b"between"
            | b"exists"
            | b"key"
            | b"check"
            | b"column"
            | b"primary"
            | b"match"
            | b"asc"
            | b"desc"
    )
}

pub(crate) struct OptWhereConj<'a> {
    pub sql: String,
    pub vars: FxHashSet<&'a str>,
    pub used: bool,
}

/// Compiles a Cypher AST into SQL using structured models.
pub struct Compiler<'a> {
    pub(crate) query: &'a Query<'a>,
    pub(crate) schema: SchemaConfig,
    pub(crate) initial_params: BTreeMap<String, Value>,
    pub(crate) params: BTreeMap<String, Value>,
    pub(crate) declared_nodes: FxHashSet<String>,
    pub(crate) declared_rels: FxHashSet<String>,
    pub(crate) node_labels: FxHashMap<String, Vec<String>>,
    pub(crate) rel_types: FxHashMap<String, Vec<String>>,
    pub(crate) var_len_rels: FxHashSet<String>,
    pub(crate) with_aliases: FxHashMap<String, String>,
    pub(crate) string_aliases: FxHashSet<String>,
    pub(crate) list_aliases: FxHashSet<String>,
    pub(crate) json_aliases: FxHashSet<String>,
    pub(crate) collect_node_aliases: FxHashMap<String, String>,
    pub(crate) list_comp_aliases: FxHashMap<String, (String, String)>,
    pub(crate) unwind_variables: FxHashSet<String>,
    pub(crate) aggregated_aliases: FxHashSet<String>,
    pub(crate) decomposed_branches: Vec<DecomposedBranch>,
    pub(crate) decomposed_var_to_idx: FxHashMap<String, usize>,
    pub(crate) node_id_source: FxHashMap<String, String>,
    pub(crate) node_ext_id_source: FxHashMap<String, String>,
    pub(crate) node_kind_source: FxHashMap<String, String>,
    pub(crate) node_props_source: FxHashMap<String, String>,
    pub(crate) rel_id_source: FxHashMap<String, String>,
    pub(crate) rel_kind_source: FxHashMap<String, String>,
    pub(crate) rel_props_source: FxHashMap<String, String>,
    pub(crate) rel_from_source: FxHashMap<String, String>,
    pub(crate) rel_to_source: FxHashMap<String, String>,
    pub(crate) lifted_agg_ptrs: FxHashMap<usize, String>,
    pub(crate) ctes: Vec<String>,
    pub(crate) var_aliases: FxHashMap<String, String>,
    pub(crate) from_table: String,
    pub(crate) from_alias: String,
    pub(crate) joins: Vec<JoinModel>,
    pub(crate) var_index: usize,
    pub(crate) param_index: usize,
    pub(crate) param_slots: FxHashMap<String, usize>,
    pub(crate) param_order: Vec<String>,
    pub(crate) has_stage_split: bool,
    pub(crate) last_with_distinct: bool,
    pub(crate) in_return_projection: bool,
    pub(crate) deferred_error: Option<crate::error::CypherError>,
}

impl<'a> Compiler<'a> {
    pub fn new(query: &'a Query<'a>, params: BTreeMap<String, Value>) -> Self {
        Self::with_options(query, params, SchemaConfig::default())
    }

    pub fn with_options(
        query: &'a Query<'a>,
        params: BTreeMap<String, Value>,
        mut cfg: SchemaConfig,
    ) -> Self {
        if cfg.nodes_table.is_empty() {
            cfg.nodes_table = Cow::Borrowed("nodes");
        }
        if cfg.edges_table.is_empty() {
            cfg.edges_table = Cow::Borrowed("edges");
        }
        if cfg.node_id_col.is_empty() {
            cfg.node_id_col = Cow::Borrowed("id");
        }
        if cfg.node_kind_col.is_empty() {
            cfg.node_kind_col = Cow::Borrowed("kind");
        }
        if cfg.node_props_col.is_empty() {
            cfg.node_props_col = Cow::Borrowed("properties");
        }
        if cfg.edge_from_col.is_empty() {
            cfg.edge_from_col = Cow::Borrowed("from_id");
        }
        if cfg.edge_to_col.is_empty() {
            cfg.edge_to_col = Cow::Borrowed("to_id");
        }
        if cfg.edge_kind_col.is_empty() {
            cfg.edge_kind_col = Cow::Borrowed("kind");
        }
        if cfg.edge_props_col.is_empty() {
            cfg.edge_props_col = Cow::Borrowed("properties");
        }
        if cfg.max_path_traversals == 0 {
            cfg.max_path_traversals = DEFAULT_MAX_PATH_TRAVERSALS;
        }

        Self {
            query,
            schema: cfg,
            initial_params: params,
            params: BTreeMap::new(),
            declared_nodes: FxHashSet::default(),
            declared_rels: FxHashSet::default(),
            node_labels: FxHashMap::default(),
            rel_types: FxHashMap::default(),
            var_len_rels: FxHashSet::default(),
            with_aliases: FxHashMap::default(),
            string_aliases: FxHashSet::default(),
            list_aliases: FxHashSet::default(),
            json_aliases: FxHashSet::default(),
            collect_node_aliases: FxHashMap::default(),
            list_comp_aliases: FxHashMap::default(),
            unwind_variables: FxHashSet::default(),
            aggregated_aliases: FxHashSet::default(),
            decomposed_branches: Vec::new(),
            decomposed_var_to_idx: FxHashMap::default(),
            node_id_source: FxHashMap::default(),
            node_ext_id_source: FxHashMap::default(),
            node_kind_source: FxHashMap::default(),
            node_props_source: FxHashMap::default(),
            rel_id_source: FxHashMap::default(),
            rel_kind_source: FxHashMap::default(),
            rel_props_source: FxHashMap::default(),
            rel_from_source: FxHashMap::default(),
            rel_to_source: FxHashMap::default(),
            lifted_agg_ptrs: FxHashMap::default(),
            ctes: Vec::new(),
            var_aliases: FxHashMap::default(),
            from_table: String::new(),
            from_alias: String::new(),
            joins: Vec::new(),
            var_index: 0,
            param_index: 0,
            param_slots: FxHashMap::default(),
            param_order: Vec::new(),
            has_stage_split: false,
            last_with_distinct: false,
            in_return_projection: false,
            deferred_error: None,
        }
    }

    pub(crate) fn record_node_labels(&mut self, var: &str, labels: &[Cow<'a, str>]) {
        if var.is_empty() || labels.is_empty() {
            return;
        }
        let entry = self.node_labels.entry(var.to_string()).or_default();
        for l in labels {
            let s = l.as_ref();
            if !entry.iter().any(|existing| existing == s) {
                entry.push(s.to_string());
            }
        }
    }

    pub(crate) fn record_rel_types(&mut self, var: &str, types: &[Cow<'a, str>]) {
        if var.is_empty() || types.is_empty() {
            return;
        }
        let entry = self.rel_types.entry(var.to_string()).or_default();
        for t in types {
            let s = t.as_ref();
            if !entry.iter().any(|existing| existing == s) {
                entry.push(s.to_string());
            }
        }
    }

    fn collect_declared_labels(&mut self, query: &'a Query<'a>) {
        if self.schema.property_enums.is_empty() {
            return;
        }
        for m in &query.matches {
            for p in &m.paths {
                self.record_node_labels(p.head.variable.as_ref(), &p.head.labels);
                for elem in &p.chain {
                    self.record_rel_types(
                        elem.relationship.variable.as_ref(),
                        &elem.relationship.types,
                    );
                    self.record_node_labels(elem.target.variable.as_ref(), &elem.target.labels);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn escape_var<'b>(&'b self, name: &'b str) -> Cow<'b, str> {
        let resolved = self
            .var_aliases
            .get(name)
            .map(String::as_str)
            .unwrap_or(name);
        if is_reserved_keyword(resolved) {
            Cow::Owned(format!("\"{}\"", resolved.replace('"', "\"\"")))
        } else {
            Cow::Borrowed(resolved)
        }
    }

    pub fn compile(&mut self) -> Result<CompiledQuery> {
        validate_query(&self.schema, self.query)?;
        self.collect_declared_labels(self.query);

        for (k, v) in &self.initial_params {
            self.params.insert(k.clone(), v.clone());
        }

        self.detect_decomposed_optional_matches(self.query);

        let mut where_conditions = Vec::new();
        let mut group_by_columns = Vec::new();
        let mut having_conditions = Vec::new();

        if !self.query.clause_order.is_empty() {
            for pos in 0..self.query.clause_order.len() {
                match self.query.clause_order[pos] {
                    ClauseRef::Match(idx) => {
                        let m = &self.query.matches[idx];
                        if self.is_match_decomposed(m) {
                            continue;
                        }
                        self.last_with_distinct = false;
                        self.process_match_clause(m, &mut where_conditions)?;
                    }
                    ClauseRef::Unwind(idx) => {
                        self.last_with_distinct = false;
                        let u = &self.query.unwinds[idx];
                        self.process_single_unwind(u)?;
                    }
                    ClauseRef::Call(idx) => {
                        self.last_with_distinct = false;
                        let c = &self.query.calls[idx];
                        self.process_single_call(c)?;
                    }
                    ClauseRef::With(idx) => {
                        self.process_single_with_clause(
                            pos,
                            idx,
                            &mut where_conditions,
                            &mut group_by_columns,
                            &mut having_conditions,
                        )?;
                    }
                }
            }
            if !self.aggregated_aliases.is_empty() {
                let mut return_refs = FxHashSet::default();
                for it in &self.query.return_clause.items {
                    self.collect_identifiers(&it.expression, &mut return_refs);
                }
                for ob in &self.query.order_by {
                    self.collect_identifiers(&ob.expression, &mut return_refs);
                }
                if let Some(ref wh) = self.query.r#where {
                    self.collect_identifiers(wh, &mut return_refs);
                }
                let return_uses_agg = return_refs
                    .iter()
                    .any(|&id| self.aggregated_aliases.contains(id));
                let return_has_agg = self
                    .query
                    .return_clause
                    .items
                    .iter()
                    .any(|it| self.has_aggregation(&it.expression));
                let return_needs_stage = return_has_agg
                    || (return_uses_agg
                        && self.query.return_clause.items.iter().any(|it| {
                            self.expr_has_subquery_or_quantifier(&it.expression)
                        }));
                if return_needs_stage {
                    self.process_stage_split_cte(
                        None,
                        self.query.with_clauses.len(),
                        None,
                        None,
                        &[],
                        &[],
                        false,
                        &mut where_conditions,
                        &mut group_by_columns,
                        &mut having_conditions,
                    );
                }
            }
        } else {
            for m in &self.query.matches {
                if self.is_match_decomposed(m) {
                    continue;
                }
                self.process_match_clause(m, &mut where_conditions)?;
            }

            self.process_unwinds(&self.query.unwinds)?;
            self.process_calls(&self.query.calls)?;
            self.process_with_clauses(
                &mut where_conditions,
                &mut group_by_columns,
                &mut having_conditions,
            )?;
        }

        if let Some(ref w) = self.query.r#where {
            let w_sql = self.visit_expression(w)?;
            if !w_sql.is_empty() {
                where_conditions.push(w_sql);
            }
        }

        self.populate_return_group_by(&self.query.return_clause, &mut group_by_columns);

        let select_columns = self.build_select_columns(&self.query.return_clause)?;

        if let Some(err) = self.deferred_error.take() {
            return Err(err);
        }

        let sql = self.assemble_query_sql(
            select_columns,
            where_conditions,
            group_by_columns,
            having_conditions,
        );

        Ok(CompiledQuery {
            sql,
            params: std::mem::take(&mut self.params),
            param_order: std::mem::take(&mut self.param_order),
        })
    }

    fn drain_ready_opt_conjs(
        &self,
        conjs: &mut [OptWhereConj<'a>],
        extra_outer_conjs: &mut Vec<String>,
        pre_existing_vars: &FxHashSet<String>,
        allow_outer_refs: bool,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for c in conjs.iter_mut() {
            if c.used {
                continue;
            }
            let ready = c.vars.iter().all(|&v| {
                self.declared_nodes.contains(v)
                    || self.declared_rels.contains(v)
                    || self.with_aliases.contains_key(v)
                    || self.unwind_variables.contains(v)
            });
            if ready {
                c.used = true;
                let refs_pre = c.vars.iter().any(|&v| pre_existing_vars.contains(v));
                if !allow_outer_refs && refs_pre {
                    extra_outer_conjs.push(c.sql.clone());
                } else {
                    out.push(c.sql.clone());
                }
            }
        }
        out
    }

    fn try_collapse_list_comp_in(
        &mut self,
        expr: &Expr<'a>,
    ) -> Option<(String, String)> {
        let Expr::Binary {
            left,
            op: BinaryOp::In,
            right,
        } = expr
        else {
            return None;
        };
        let Expr::Identifier(alias) = right.as_ref() else {
            return None;
        };
        let (list_var, prop_name) = self.list_comp_aliases.get(alias.as_ref())?.clone();
        let src_node = self
            .collect_node_aliases
            .get(&list_var)
            .cloned()
            .unwrap_or(list_var);
        if !self.declared_nodes.contains(&src_node) || self.node_props_source.contains_key(&src_node)
        {
            return None;
        }
        let lhs_sql = self.visit_expression(left).ok()?;
        let rhs_sql = self.visit_property_access(&src_node, &prop_name);
        Some((format!("({} = {})", lhs_sql, rhs_sql), src_node))
    }

    fn is_node_constrained_in_match(&self, node: &NodePattern<'_>, var_name: &str, m: &MatchClause<'_>) -> bool {
        if !node.labels.is_empty() || !node.properties.is_empty() {
            return true;
        }
        if let Some(ref w) = m.r#where
            && self.get_referenced_identifiers(w).contains(var_name) {
                return true;
            }
        if let Some(ref w) = self.query.r#where
            && self.get_referenced_identifiers(w).contains(var_name) {
                return true;
            }
        false
    }

    fn process_match_clause(
        &mut self,
        m: &'a MatchClause<'a>,
        main_where_conditions: &mut Vec<String>,
    ) -> Result<()> {
        let is_optional = m.is_optional;
        let join_keyword = if is_optional { "LEFT JOIN" } else { "JOIN" };

        let pre_existing_vars: FxHashSet<String> = self
            .declared_nodes
            .iter()
            .chain(self.declared_rels.iter())
            .chain(self.with_aliases.keys())
            .chain(self.unwind_variables.iter())
            .cloned()
            .collect();
        let joins_before = self.joins.len();

        let mut opt_conjs: Vec<OptWhereConj<'a>> = Vec::new();
        let mut collapsed_srcs: Vec<String> = Vec::new();
        if is_optional
            && let Some(ref where_expr) = m.r#where {
                let mut temp_nodes = Vec::new();
                let mut temp_rels = Vec::new();
                for p in &m.paths {
                    if !p.head.variable.is_empty()
                        && !self.declared_nodes.contains(p.head.variable.as_ref())
                    {
                        self.declared_nodes.insert(p.head.variable.to_string());
                        temp_nodes.push(p.head.variable.as_ref());
                    }
                    for step in &p.chain {
                        if !step.relationship.variable.is_empty()
                            && !self.declared_rels.contains(step.relationship.variable.as_ref())
                        {
                            self.declared_rels
                                .insert(step.relationship.variable.to_string());
                            temp_rels.push(step.relationship.variable.as_ref());
                        }
                        if !step.target.variable.is_empty()
                            && !self.declared_nodes.contains(step.target.variable.as_ref())
                        {
                            self.declared_nodes.insert(step.target.variable.to_string());
                            temp_nodes.push(step.target.variable.as_ref());
                        }
                    }
                }
                let mut err_res = Ok(());
                for conj in super::varlen::flatten_and(where_expr) {
                    if let Some((collapsed_sql, src_var)) = self.try_collapse_list_comp_in(conj) {
                        let mut vars = self.get_referenced_identifiers(conj);
                        vars.retain(|v| temp_nodes.contains(v) || temp_rels.contains(v) || pre_existing_vars.contains(*v));
                        collapsed_srcs.push(src_var);
                        opt_conjs.push(OptWhereConj {
                            sql: collapsed_sql,
                            vars,
                            used: false,
                        });
                        continue;
                    }
                    match self.visit_expression(conj) {
                        Ok(w_sql) => {
                            if !w_sql.is_empty() {
                                let mut vars = self.get_referenced_identifiers(conj);
                                vars.retain(|v| {
                                    temp_nodes.contains(v)
                                        || temp_rels.contains(v)
                                        || pre_existing_vars.contains(*v)
                                });
                                opt_conjs.push(OptWhereConj {
                                    sql: w_sql,
                                    vars,
                                    used: false,
                                });
                            }
                        }
                        Err(e) => {
                            err_res = Err(e);
                            break;
                        }
                    }
                }
                for n in temp_nodes {
                    self.declared_nodes.remove(n);
                }
                for r in temp_rels {
                    self.declared_rels.remove(r);
                }
                err_res?;
            }
        let _ = collapsed_srcs;

        let mut outer_extra_on = Vec::new();
        for path in &m.paths {
            self.process_path_pattern(
                m,
                path,
                is_optional,
                join_keyword,
                main_where_conditions,
                &mut opt_conjs,
                &mut outer_extra_on,
                &pre_existing_vars,
            )?;
        }

        // Attach any leftover optional conjuncts (e.g. referencing multiple paths)
        for c in opt_conjs.iter_mut() {
            if !c.used {
                c.used = true;
                outer_extra_on.push(c.sql.clone());
            }
        }

        let can_wrap_paren = is_optional
            && self.joins.len() - joins_before >= 2
            && self.schema.dialect.name() != "clickhouse"
            && self.joins[joins_before + 1..]
                .iter()
                .enumerate()
                .all(|(rel_idx, j)| {
                    if j.on.is_empty() {
                        return false;
                    }
                    // No inner join ON clause may reference pre-existing outer variables.
                    if pre_existing_vars.iter().any(|pv| {
                        let esc = self.escape_var(pv);
                        let needle = format!("{}.", esc);
                        j.on.contains(&needle)
                    }) {
                        return false;
                    }
                    // Invariant: every inner join in a parenthesized `LEFT JOIN (a JOIN b ON ...)`
                    // must join against at least one earlier alias in the parenthesized group,
                    // otherwise SQLite/Postgres materializes a Cartesian product before applying
                    // the outer ON clause.
                    let abs_idx = joins_before + 1 + rel_idx;
                    self.joins[joins_before..abs_idx].iter().any(|prev| {
                        !prev.alias.is_empty() && j.on.contains(&format!("{}.", prev.alias))
                    })
                });

        if can_wrap_paren {
            let opt_joins = self.joins.split_off(joins_before);
            let can_use_sqlite_exists_flat = self.schema.dialect.name() == "sqlite"
                && opt_joins.len() == 2
                && opt_joins[0].table == self.schema.edges_table
                && opt_joins[1].table == self.schema.nodes_table
                && !opt_joins[0].alias.is_empty()
                && !opt_joins[1].alias.is_empty();

            if can_use_sqlite_exists_flat {
                // On SQLite, `LEFT JOIN (edges r JOIN nodes n ON ...) ON ...` forces SQLite to
                // materialize the entire `(r JOIN n)` subquery across the whole database before
                // filtering by the outer anchor. Rewriting single-hop OPTIONAL MATCH into an
                // EXISTS-guarded flat LEFT JOIN preserves exact all-or-nothing OPTIONAL MATCH
                // semantics while letting SQLite use O(deg(anchor)) index lookups with zero
                // subquery materialization.
                let mut rel_join = opt_joins[0].clone();
                let mut node_join = opt_joins[1].clone();

                let mut node_conds = Vec::new();
                if !node_join.on.is_empty() && node_join.on != "1=1" {
                    node_conds.push(node_join.on.clone());
                }
                node_conds.extend(outer_extra_on);
                let combined_node_on = if node_conds.is_empty() {
                    "1=1".to_string()
                } else {
                    node_conds.join(" AND ")
                };

                let exists_guard = format!(
                    "EXISTS (SELECT 1 FROM {} {} WHERE {})",
                    node_join.table, node_join.alias, combined_node_on
                );
                if rel_join.on.is_empty() || rel_join.on == "1=1" {
                    rel_join.on = exists_guard;
                } else {
                    rel_join.on.push_str(" AND ");
                    rel_join.on.push_str(&exists_guard);
                }
                node_join.on = combined_node_on;

                self.joins.push(rel_join);
                self.joins.push(node_join);
            } else {
                let mut inner_sql = String::new();
                let first = &opt_joins[0];
                inner_sql.push_str(&first.table);
                if !first.alias.is_empty() {
                    inner_sql.push(' ');
                    inner_sql.push_str(&first.alias);
                }
                for j in &opt_joins[1..] {
                    inner_sql.push_str("\n  JOIN ");
                    inner_sql.push_str(&j.table);
                    if !j.alias.is_empty() {
                        inner_sql.push(' ');
                        inner_sql.push_str(&j.alias);
                    }
                    if !j.on.is_empty() {
                        inner_sql.push_str(" ON ");
                        inner_sql.push_str(&j.on);
                    }
                }
                let mut outer_conds = Vec::new();
                if !first.on.is_empty() && first.on != "1=1" {
                    outer_conds.push(first.on.clone());
                }
                outer_conds.extend(outer_extra_on);
                let outer_on = if outer_conds.is_empty() {
                    "1=1".to_string()
                } else {
                    outer_conds.join(" AND ")
                };
                self.joins.push(JoinModel {
                    join_type: "LEFT JOIN".to_string(),
                    table: format!("(\n  {}\n)", inner_sql),
                    alias: String::new(),
                    on: outer_on,
                });
            }
        } else if !outer_extra_on.is_empty() && self.joins.len() > joins_before
            && let Some(last) = self.joins.last_mut() {
                if last.on.is_empty() || last.on == "1=1" {
                    last.on = outer_extra_on.join(" AND ");
                } else {
                    last.on.push_str(" AND ");
                    last.on.push_str(&outer_extra_on.join(" AND "));
                }
            }

        if !is_optional
            && let Some(ref where_expr) = m.r#where {
                let w_sql = self.visit_expression(where_expr)?;
                if !w_sql.is_empty() {
                    main_where_conditions.push(w_sql);
                }
            }
        Ok(())
    }

    fn is_path_anchored(&self, path: &PathPattern<'_>) -> bool {
        if !path.head.variable.is_empty()
            && self.declared_nodes.contains(path.head.variable.as_ref())
        {
            return true;
        }
        for step in &path.chain {
            if !step.target.variable.is_empty()
                && self.declared_nodes.contains(step.target.variable.as_ref())
            {
                return true;
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn process_path_pattern(
        &mut self,
        m: &MatchClause<'a>,
        path: &PathPattern<'a>,
        is_optional: bool,
        join_keyword: &str,
        main_where_conditions: &mut Vec<String>,
        opt_conjs: &mut [OptWhereConj<'a>],
        outer_extra_on: &mut Vec<String>,
        pre_existing_vars: &FxHashSet<String>,
    ) -> Result<()> {
        let head_var: Cow<'_, str> = if path.head.variable.is_empty() {
            self.var_index += 1;
            Cow::Owned(format!("_n{}", self.var_index))
        } else {
            Cow::Borrowed(path.head.variable.as_ref())
        };

        if path.chain.is_empty() {
            if !self.declared_nodes.contains(head_var.as_ref()) {
                self.bind_head_node(
                    &path.head,
                    &head_var,
                    is_optional,
                    join_keyword,
                    main_where_conditions,
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    true,
                );
            } else if !path.head.labels.is_empty() || !path.head.properties.is_empty() {
                self.add_node_filters_to_conditions(&path.head, &head_var, main_where_conditions);
            }
            return Ok(());
        }

        // Fast path: anonymous directed single-hop `MATCH ()-[r]->()` or `MATCH ()-[r:TYPE]->()`
        // queries `edges` directly without joining two unconstrained `nodes` aliases.
        if self.from_table.is_empty()
            && !is_optional
            && path.chain.len() == 1
            && path.path_variable.is_empty()
            && !path.is_shortest_path
            && !path.is_all_shortest_paths
            && path.head.variable.is_empty()
            && path.head.labels.is_empty()
            && path.head.properties.is_empty()
        {
            let elem = &path.chain[0];
            let rel = &elem.relationship;
            let tgt = &elem.target;
            if tgt.variable.is_empty()
                && tgt.labels.is_empty()
                && tgt.properties.is_empty()
                && rel.min_hops.is_none()
                && rel.max_hops.is_none()
                && rel.direction != Direction::Undirected
            {
                let rel_var = if rel.variable.is_empty() {
                    self.var_index += 1;
                    format!("_r{}", self.var_index)
                } else {
                    rel.variable.to_string()
                };
                let esc_rel = self.escape_var(&rel_var).into_owned();
                self.from_table = self.schema.edges_table.to_string();
                self.from_alias = esc_rel.clone();
                self.declared_rels.insert(rel_var);
                self.add_rel_filters_to_conditions(rel, &esc_rel, main_where_conditions);
                return Ok(());
            }
        }

        let has_varlen = path.is_shortest_path
            || path.is_all_shortest_paths
            || path
                .chain
                .iter()
                .any(|e| e.relationship.min_hops.is_some() || e.relationship.max_hops.is_some());

        // Pre-populate target variables so constrained-target anchoring can bind a constrained
        // target node as `FROM` when the head node is completely unconstrained.
        let mut target_vars = Vec::with_capacity(path.chain.len());
        for elem in &path.chain {
            let t_var = if elem.target.variable.is_empty() {
                self.var_index += 1;
                format!("_n{}", self.var_index)
            } else {
                elem.target.variable.to_string()
            };
            target_vars.push(t_var);
        }

        if !self.is_path_anchored(path) {
            let head_constrained = self.is_node_constrained_in_match(&path.head, &head_var, m);
            let mut anchored_target: Option<usize> = None;
            if !is_optional && self.from_table.is_empty() && !has_varlen && !head_constrained {
                for (idx, elem) in path.chain.iter().enumerate() {
                    if self.is_node_constrained_in_match(&elem.target, &target_vars[idx], m) {
                        anchored_target = Some(idx);
                        break;
                    }
                }
            }
            if let Some(t_idx) = anchored_target {
                self.bind_head_node(
                    &path.chain[t_idx].target,
                    &target_vars[t_idx],
                    is_optional,
                    join_keyword,
                    main_where_conditions,
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    false,
                );
            } else {
                self.bind_head_node(
                    &path.head,
                    &head_var,
                    is_optional,
                    join_keyword,
                    main_where_conditions,
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    !is_optional || path.chain.is_empty(),
                );
            }
        } else if self.declared_nodes.contains(head_var.as_ref())
            && (!path.head.labels.is_empty() || !path.head.properties.is_empty())
        {
            self.add_node_filters_to_conditions(&path.head, &head_var, main_where_conditions);
        }

        self.process_path_chain(
            path,
            &head_var,
            &target_vars,
            is_optional,
            join_keyword,
            main_where_conditions,
            opt_conjs,
            outer_extra_on,
            pre_existing_vars,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn bind_head_node(
        &mut self,
        head_node: &NodePattern<'a>,
        head_var: &str,
        is_optional: bool,
        join_keyword: &str,
        main_where_conditions: &mut Vec<String>,
        opt_conjs: &mut [OptWhereConj<'a>],
        outer_extra_on: &mut Vec<String>,
        pre_existing_vars: &FxHashSet<String>,
        allow_outer_refs: bool,
    ) {
        let esc_head = self.escape_var(head_var).into_owned();

        let mut conds = Vec::new();
        self.add_node_filters_to_conditions(head_node, head_var, &mut conds);
        self.declared_nodes.insert(head_var.to_string());

        if self.from_table.is_empty() && !is_optional {
            self.from_table = self.schema.nodes_table.to_string();
            self.from_alias = esc_head;
            main_where_conditions.extend(conds);
        } else {
            let mut all_on = conds;
            let extra = self.drain_ready_opt_conjs(
                opt_conjs,
                outer_extra_on,
                pre_existing_vars,
                allow_outer_refs,
            );
            all_on.extend(extra);
            let on_clause = if all_on.is_empty() {
                "1=1".to_string()
            } else {
                all_on.join(" AND ")
            };
            self.joins.push(JoinModel {
                join_type: join_keyword.to_string(),
                table: self.schema.nodes_table.to_string(),
                alias: esc_head,
                on: on_clause,
            });
        }
    }

    #[inline]
    pub(crate) fn get_node_id_sql(&self, var_name: &str) -> String {
        if let Some(src) = self.node_id_source.get(var_name) {
            return src.clone();
        }
        let esc = self.escape_var(var_name);
        let col = &self.schema.node_id_col;
        let mut s = String::with_capacity(esc.len() + 1 + col.len());
        s.push_str(&esc);
        s.push('.');
        s.push_str(col);
        s
    }

    #[inline]
    pub(crate) fn get_node_kind_sql(&self, var_name: &str) -> String {
        if let Some(src) = self.node_kind_source.get(var_name) {
            return src.clone();
        }
        let esc = self.escape_var(var_name);
        let col = &self.schema.node_kind_col;
        let mut s = String::with_capacity(esc.len() + 1 + col.len());
        s.push_str(&esc);
        s.push('.');
        s.push_str(col);
        s
    }

    #[inline]
    pub(crate) fn get_node_external_id_sql(&self, var_name: &str) -> String {
        if let Some(src) = self.node_ext_id_source.get(var_name) {
            return src.clone();
        }
        if !self.node_id_source.contains_key(var_name)
            && let Some(ref ext_col) = self.schema.node_external_id_col
                && !ext_col.is_empty() {
                    let esc = self.escape_var(var_name);
                    let mut s = String::with_capacity(esc.len() + 1 + ext_col.len());
                    s.push_str(&esc);
                    s.push('.');
                    s.push_str(ext_col);
                    return s;
                }
        self.get_node_id_sql(var_name)
    }

    #[inline]
    pub(crate) fn get_decoded_node_kind_sql(&self, var_name: &str) -> String {
        let raw = self.get_node_kind_sql(var_name);
        if let Some(ref fn_name) = self.schema.node_kind_decode_fn
            && !fn_name.is_empty() {
                return format!("{}({})", fn_name, raw);
            }
        raw
    }

    #[inline]
    pub(crate) fn get_decoded_edge_kind_sql(&self, escaped_rel: &str) -> String {
        let unesc = escaped_rel.trim_matches('"');
        let raw = if let Some(src) = self
            .rel_kind_source
            .get(unesc)
            .or_else(|| self.rel_kind_source.get(escaped_rel))
        {
            src.clone()
        } else {
            format!("{}.{}", escaped_rel, self.schema.edge_kind_col)
        };
        if let Some(ref fn_name) = self.schema.edge_kind_decode_fn
            && !fn_name.is_empty() {
                return format!("{}({})", fn_name, raw);
            }
        raw
    }

    #[inline]
    pub(crate) fn get_rel_endpoint_external_id_sql(&self, escaped_rel: &str, fk_col: &str) -> String {
        let unesc = escaped_rel.trim_matches('"');
        let raw_fk = if fk_col == self.schema.edge_from_col.as_ref() {
            self.rel_from_source
                .get(unesc)
                .or_else(|| self.rel_from_source.get(escaped_rel))
                .cloned()
        } else if fk_col == self.schema.edge_to_col.as_ref() {
            self.rel_to_source
                .get(unesc)
                .or_else(|| self.rel_to_source.get(escaped_rel))
                .cloned()
        } else {
            None
        }
        .unwrap_or_else(|| format!("{}.{}", escaped_rel, fk_col));
        if let Some(ref ext_col) = self.schema.node_external_id_col
            && !ext_col.is_empty() && ext_col != &self.schema.node_id_col {
                return format!(
                    "(SELECT {} FROM {} WHERE {} = {})",
                    ext_col,
                    self.schema.nodes_table,
                    self.schema.node_id_col,
                    raw_fk
                );
            }
        raw_fk
    }

    pub(crate) fn render_node_properties_sql(&self, var_name: &str) -> String {
        let props_sql = self.get_node_props_sql(var_name);
        let decoded_props_sql = if self.schema.dialect.name() == "sqlite"
            && let Some(ref decode_fn) = self.schema.node_props_decode_fn
        {
            let kind_sql = self.get_node_kind_sql(var_name);
            format!("json({}({}, json({})))", decode_fn, kind_sql, props_sql)
        } else {
            format!("json({})", props_sql)
        };
        if !self.node_props_source.contains_key(var_name)
            && self.schema.dialect.name() == "sqlite"
            && !self.schema.node_promoted_props.is_empty()
        {
            let esc = self.escape_var(var_name);
            let mut pairs = Vec::new();
            for (prop_key, col_name) in &self.schema.node_promoted_props {
                if col_name.is_empty()
                    || prop_key.eq_ignore_ascii_case("id")
                    || col_name.eq_ignore_ascii_case(&self.schema.node_id_col)
                    || self
                        .schema
                        .node_external_id_col
                        .as_deref()
                        .is_some_and(|ext| col_name.eq_ignore_ascii_case(ext))
                {
                    continue;
                }
                let value_sql = self
                    .schema
                    .node_prop_resolver
                    .as_ref()
                    .and_then(|r| r(&esc, prop_key))
                    .unwrap_or_else(|| format!("{}.{}", esc, col_name));
                pairs.push(format!("'{}', {}", sanitize_sql_literal(prop_key), value_sql));
            }
            if !pairs.is_empty() {
                return format!(
                    "json_patch({}, json_object({}))",
                    decoded_props_sql,
                    pairs.join(", ")
                );
            }
        }
        if self.schema.dialect.name() == "sqlite" && self.schema.node_props_decode_fn.is_some() {
            return decoded_props_sql;
        }
        self.render_entity_properties(&props_sql)
    }

    pub(crate) fn render_edge_properties_sql(
        &self,
        rel_var: &str,
        escaped_rel: &str,
        props_sql: &str,
    ) -> String {
        let base = self.render_entity_properties(props_sql);
        if self.schema.dialect.name() == "sqlite"
            && let Some(ref decode_fn) = self.schema.edge_props_decode_fn
        {
            let resolved = self
                .var_aliases
                .get(rel_var)
                .map(String::as_str)
                .unwrap_or(rel_var);
            let kind_sql = self
                .rel_kind_source
                .get(rel_var)
                .or_else(|| self.rel_kind_source.get(resolved))
                .cloned()
                .unwrap_or_else(|| format!("{}.{}", escaped_rel, self.schema.edge_kind_col));
            return format!("json({}({}, {}))", decode_fn, kind_sql, base);
        }
        base
    }

    #[inline]
    pub(crate) fn get_node_props_sql(&self, var_name: &str) -> String {
        if let Some(src) = self.node_props_source.get(var_name) {
            return src.clone();
        }
        let esc = self.escape_var(var_name);
        let col = &self.schema.node_props_col;
        let mut s = String::with_capacity(esc.len() + 1 + col.len());
        s.push_str(&esc);
        s.push('.');
        s.push_str(col);
        s
    }

    #[allow(clippy::too_many_arguments)]
    fn process_path_chain(
        &mut self,
        path: &PathPattern<'a>,
        head_var: &str,
        target_vars: &[String],
        is_optional: bool,
        join_keyword: &str,
        main_where_conditions: &mut Vec<String>,
        opt_conjs: &mut [OptWhereConj<'a>],
        outer_extra_on: &mut Vec<String>,
        pre_existing_vars: &FxHashSet<String>,
    ) -> Result<()> {
        let mut nodes: Vec<&NodePattern<'a>> = Vec::with_capacity(path.chain.len() + 1);
        let mut vars: Vec<String> = Vec::with_capacity(path.chain.len() + 1);
        nodes.push(&path.head);
        vars.push(head_var.to_string());

        for (i, elem) in path.chain.iter().enumerate() {
            nodes.push(&elem.target);
            vars.push(target_vars[i].clone());
        }

        let mut anchor_index = 0usize;
        for (i, v) in vars.iter().enumerate() {
            if self.declared_nodes.contains(v) {
                anchor_index = i;
                break;
            }
        }

        for i in (0..anchor_index).rev() {
            self.process_path_element_at(
                path,
                i,
                nodes[i],
                &vars[i],
                nodes[i + 1],
                &vars[i + 1],
                is_optional,
                join_keyword,
                main_where_conditions,
                opt_conjs,
                outer_extra_on,
                pre_existing_vars,
            )?;
        }

        for i in anchor_index..path.chain.len() {
            self.process_path_element_at(
                path,
                i,
                nodes[i],
                &vars[i],
                nodes[i + 1],
                &vars[i + 1],
                is_optional,
                join_keyword,
                main_where_conditions,
                opt_conjs,
                outer_extra_on,
                pre_existing_vars,
            )?;
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn process_path_element_at(
        &mut self,
        path: &PathPattern<'a>,
        element_index: usize,
        prev_node: &NodePattern<'a>,
        prev_var: &str,
        target_node: &NodePattern<'a>,
        target_var: &str,
        is_optional: bool,
        join_keyword: &str,
        _main_where_conditions: &mut Vec<String>,
        opt_conjs: &mut [OptWhereConj<'a>],
        outer_extra_on: &mut Vec<String>,
        pre_existing_vars: &FxHashSet<String>,
    ) -> Result<()> {
        let elem = &path.chain[element_index];
        let rel = &elem.relationship;
        let rel_var = if rel.variable.is_empty() {
            self.var_index += 1;
            format!("_r{}", self.var_index)
        } else {
            rel.variable.to_string()
        };

        let prev_declared = self.declared_nodes.contains(prev_var);
        let target_already_declared = self.declared_nodes.contains(target_var);

        if rel.min_hops.is_some()
            || rel.max_hops.is_some()
            || path.is_shortest_path
            || path.is_all_shortest_paths
        {
            let res = self.process_var_len_step(
                prev_node,
                prev_var,
                rel,
                target_node,
                target_var,
                &rel_var,
                prev_declared,
                target_already_declared,
                is_optional,
                join_keyword,
                &[],
                path.is_shortest_path,
                &path.path_variable,
            );
            if res.is_ok() && is_optional {
                let extra = self.drain_ready_opt_conjs(
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    false,
                );
                if !extra.is_empty()
                    && let Some(last) = self.joins.last_mut() {
                        if last.on.is_empty() || last.on == "1=1" {
                            last.on = extra.join(" AND ");
                        } else {
                            last.on.push_str(" AND ");
                            last.on.push_str(&extra.join(" AND "));
                        }
                    }
            }
            return res;
        }

        self.declared_rels.insert(rel_var.clone());
        if !path.path_variable.is_empty() {
            self.var_aliases
                .insert(path.path_variable.to_string(), rel_var.clone());
        }

        let esc_rel = self.escape_var(&rel_var).into_owned();
        let esc_target = self.escape_var(target_var).into_owned();
        let esc_prev = self.escape_var(prev_var).into_owned();
        let prev_id_sql = self.get_node_id_sql(prev_var);
        let target_id_sql = self.get_node_id_sql(target_var);

        let mut rel_on_conds = Vec::new();
        self.add_rel_filters_to_conditions(rel, &esc_rel, &mut rel_on_conds);

        if prev_declared && !target_already_declared {
            let link = match rel.direction {
                Direction::Outgoing => {
                    format!("{}.{} = {}", esc_rel, self.schema.edge_from_col, prev_id_sql)
                }
                Direction::Incoming => {
                    format!("{}.{} = {}", esc_rel, self.schema.edge_to_col, prev_id_sql)
                }
                Direction::Undirected => format!(
                    "({}.{} = {} OR {}.{} = {})",
                    esc_rel,
                    self.schema.edge_from_col,
                    prev_id_sql,
                    esc_rel,
                    self.schema.edge_to_col,
                    prev_id_sql
                ),
            };
            rel_on_conds.insert(0, link);

            if is_optional {
                let extra = self.drain_ready_opt_conjs(
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    false,
                );
                rel_on_conds.extend(extra);
            }

            self.joins.push(JoinModel {
                join_type: join_keyword.to_string(),
                table: self.schema.edges_table.to_string(),
                alias: esc_rel.clone(),
                on: rel_on_conds.join(" AND "),
            });

            let mut target_on_conds = Vec::new();
            match rel.direction {
                Direction::Outgoing => target_on_conds.push(format!(
                    "{} = {}.{}",
                    target_id_sql, esc_rel, self.schema.edge_to_col
                )),
                Direction::Incoming => target_on_conds.push(format!(
                    "{} = {}.{}",
                    target_id_sql, esc_rel, self.schema.edge_from_col
                )),
                Direction::Undirected => {
                    let cond = format!(
                        "{} = CASE WHEN {}.{} = {} THEN {}.{} ELSE {}.{} END",
                        target_id_sql,
                        esc_rel,
                        self.schema.edge_from_col,
                        prev_id_sql,
                        esc_rel,
                        self.schema.edge_to_col,
                        esc_rel,
                        self.schema.edge_from_col
                    );
                    if is_optional
                        && self.schema.dialect.name() != "clickhouse"
                        && pre_existing_vars.contains(prev_var)
                    {
                        // Always retain an outer-independent link between `esc_rel` and
                        // `target_id_sql` inside `target_on_conds` so any parenthesized
                        // `LEFT JOIN (edges JOIN nodes)` can never degrade into a Cartesian
                        // product (`edges × nodes`).
                        target_on_conds.push(format!(
                            "({} = {}.{} OR {} = {}.{})",
                            target_id_sql,
                            esc_rel,
                            self.schema.edge_from_col,
                            target_id_sql,
                            esc_rel,
                            self.schema.edge_to_col
                        ));
                        outer_extra_on.push(cond);
                    } else {
                        target_on_conds.push(cond);
                    }
                }
            }
            self.add_node_filters_to_conditions(target_node, target_var, &mut target_on_conds);
            self.declared_nodes.insert(target_var.to_string());
            if is_optional {
                let extra = self.drain_ready_opt_conjs(
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    false,
                );
                target_on_conds.extend(extra);
            }

            self.joins.push(JoinModel {
                join_type: join_keyword.to_string(),
                table: self.schema.nodes_table.to_string(),
                alias: esc_target,
                on: target_on_conds.join(" AND "),
            });
        } else if !prev_declared && target_already_declared {
            let link = match rel.direction {
                Direction::Outgoing => {
                    format!("{}.{} = {}", esc_rel, self.schema.edge_to_col, target_id_sql)
                }
                Direction::Incoming => format!(
                    "{}.{} = {}",
                    esc_rel, self.schema.edge_from_col, target_id_sql
                ),
                Direction::Undirected => format!(
                    "({}.{} = {} OR {}.{} = {})",
                    esc_rel,
                    self.schema.edge_from_col,
                    target_id_sql,
                    esc_rel,
                    self.schema.edge_to_col,
                    target_id_sql
                ),
            };
            rel_on_conds.insert(0, link);

            if is_optional {
                let extra = self.drain_ready_opt_conjs(
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    false,
                );
                rel_on_conds.extend(extra);
            }

            self.joins.push(JoinModel {
                join_type: join_keyword.to_string(),
                table: self.schema.edges_table.to_string(),
                alias: esc_rel.clone(),
                on: rel_on_conds.join(" AND "),
            });

            let mut prev_on_conds = Vec::new();
            match rel.direction {
                Direction::Outgoing => prev_on_conds.push(format!(
                    "{} = {}.{}",
                    prev_id_sql, esc_rel, self.schema.edge_from_col
                )),
                Direction::Incoming => prev_on_conds.push(format!(
                    "{} = {}.{}",
                    prev_id_sql, esc_rel, self.schema.edge_to_col
                )),
                Direction::Undirected => {
                    let cond = format!(
                        "{} = CASE WHEN {}.{} = {} THEN {}.{} ELSE {}.{} END",
                        prev_id_sql,
                        esc_rel,
                        self.schema.edge_from_col,
                        target_id_sql,
                        esc_rel,
                        self.schema.edge_to_col,
                        esc_rel,
                        self.schema.edge_from_col
                    );
                    if is_optional
                        && self.schema.dialect.name() != "clickhouse"
                        && pre_existing_vars.contains(target_var)
                    {
                        // Always retain an outer-independent link between `esc_rel` and
                        // `prev_id_sql` inside `prev_on_conds` so any parenthesized
                        // `LEFT JOIN (edges JOIN nodes)` can never degrade into a Cartesian
                        // product (`edges × nodes`).
                        prev_on_conds.push(format!(
                            "({} = {}.{} OR {} = {}.{})",
                            prev_id_sql,
                            esc_rel,
                            self.schema.edge_from_col,
                            prev_id_sql,
                            esc_rel,
                            self.schema.edge_to_col
                        ));
                        outer_extra_on.push(cond);
                    } else {
                        prev_on_conds.push(cond);
                    }
                }
            }
            self.add_node_filters_to_conditions(prev_node, prev_var, &mut prev_on_conds);
            self.declared_nodes.insert(prev_var.to_string());
            if is_optional {
                let extra = self.drain_ready_opt_conjs(
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    false,
                );
                prev_on_conds.extend(extra);
            }

            self.joins.push(JoinModel {
                join_type: join_keyword.to_string(),
                table: self.schema.nodes_table.to_string(),
                alias: esc_prev,
                on: prev_on_conds.join(" AND "),
            });
        } else {
            let mut prefix = match rel.direction {
                Direction::Outgoing => vec![
                    format!("{}.{} = {}", esc_rel, self.schema.edge_from_col, prev_id_sql),
                    format!("{} = {}.{}", target_id_sql, esc_rel, self.schema.edge_to_col),
                ],
                Direction::Incoming => vec![
                    format!("{}.{} = {}", esc_rel, self.schema.edge_to_col, prev_id_sql),
                    format!(
                        "{} = {}.{}",
                        target_id_sql, esc_rel, self.schema.edge_from_col
                    ),
                ],
                Direction::Undirected => vec![
                    format!(
                        "({}.{} = {} OR {}.{} = {})",
                        esc_rel,
                        self.schema.edge_from_col,
                        prev_id_sql,
                        esc_rel,
                        self.schema.edge_to_col,
                        prev_id_sql
                    ),
                    format!(
                        "{} = CASE WHEN {}.{} = {} THEN {}.{} ELSE {}.{} END",
                        target_id_sql,
                        esc_rel,
                        self.schema.edge_from_col,
                        prev_id_sql,
                        esc_rel,
                        self.schema.edge_to_col,
                        esc_rel,
                        self.schema.edge_from_col
                    ),
                ],
            };
            prefix.extend(rel_on_conds);
            rel_on_conds = prefix;
            self.add_node_filters_to_conditions(target_node, target_var, &mut rel_on_conds);
            if is_optional {
                let extra = self.drain_ready_opt_conjs(
                    opt_conjs,
                    outer_extra_on,
                    pre_existing_vars,
                    false,
                );
                rel_on_conds.extend(extra);
            }

            self.joins.push(JoinModel {
                join_type: join_keyword.to_string(),
                table: self.schema.edges_table.to_string(),
                alias: esc_rel,
                on: rel_on_conds.join(" AND "),
            });
        }

        Ok(())
    }

    pub(crate) fn compile_rel_type_predicate(
        &self,
        edge_alias: &str,
        types: &[Cow<'_, str>],
    ) -> Option<String> {
        if types.is_empty() {
            return None;
        }
        if let Some(ref resolver) = self.schema.rel_type_resolver {
            let slice: Vec<&str> = types.iter().map(|t| t.as_ref()).collect();
            if let Some(pred) = resolver(edge_alias, &slice) {
                return Some(pred);
            }
        }
        if types.len() == 1 {
            Some(format!(
                "{}.{} = '{}'",
                edge_alias,
                self.schema.edge_kind_col,
                sanitize_sql_literal(&types[0])
            ))
        } else {
            let escaped: Vec<String> = types.iter().map(|t| sanitize_sql_literal(t)).collect();
            Some(format!(
                "{}.{} IN ('{}')",
                edge_alias,
                self.schema.edge_kind_col,
                escaped.join("', '")
            ))
        }
    }

    pub(crate) fn add_rel_filters_to_conditions(
        &mut self,
        rel: &RelationshipPattern<'a>,
        esc_rel: &str,
        rel_on_conds: &mut Vec<String>,
    ) {
        if let Some(pred) = self.compile_rel_type_predicate(esc_rel, &rel.types) {
            rel_on_conds.push(pred);
        }

        if !rel.variable.is_empty() {
            self.record_rel_types(rel.variable.as_ref(), &rel.types);
        }
        let rel_labels: Vec<String> = rel.types.iter().map(|t| t.to_string()).collect();

        for (k, v) in &rel.properties {
            let lower_k = k.to_ascii_lowercase();
            if lower_k != self.schema.edge_kind_col.to_ascii_lowercase()
                && lower_k != "kind"
                && lower_k != "type"
                && lower_k != self.schema.edge_from_col.to_ascii_lowercase()
                && lower_k != "from"
                && lower_k != "from_id"
                && lower_k != self.schema.edge_to_col.to_ascii_lowercase()
                && lower_k != "to"
                && lower_k != "to_id"
            {
                let prop_sql = self.edge_prop_sql(esc_rel, k, false);
                match self.try_compile_inline_enum_filter(&prop_sql, &rel_labels, k, v) {
                    Ok(Some(cond)) => {
                        rel_on_conds.push(cond);
                        continue;
                    }
                    Err(e) => {
                        if self.deferred_error.is_none() {
                            self.deferred_error = Some(e);
                        }
                        continue;
                    }
                    Ok(None) => {}
                }
            }
            match self.visit_expression(v) {
                Ok(val_sql) => {
                    if lower_k == self.schema.edge_kind_col.to_ascii_lowercase()
                        || lower_k == "kind"
                        || lower_k == "type"
                    {
                        rel_on_conds.push(format!(
                            "{}.{} = {}",
                            esc_rel, self.schema.edge_kind_col, val_sql
                        ));
                    } else if lower_k == self.schema.edge_from_col.to_ascii_lowercase()
                        || lower_k == "from"
                        || lower_k == "from_id"
                    {
                        rel_on_conds.push(format!(
                            "{}.{} = {}",
                            esc_rel, self.schema.edge_from_col, val_sql
                        ));
                    } else if lower_k == self.schema.edge_to_col.to_ascii_lowercase()
                        || lower_k == "to"
                        || lower_k == "to_id"
                    {
                        rel_on_conds.push(format!(
                            "{}.{} = {}",
                            esc_rel, self.schema.edge_to_col, val_sql
                        ));
                    } else {
                        let prop_sql = self.edge_prop_sql(esc_rel, k, self.is_numeric_expr(v));
                        rel_on_conds.push(format!("{} = {}", prop_sql, val_sql));
                    }
                }
                Err(e) => {
                    if self.deferred_error.is_none() {
                        self.deferred_error = Some(e);
                    }
                }
            }
        }
    }

    pub(crate) fn compile_node_var_label_predicate(&self, node_var: &str, label: &str) -> String {
        if self.node_kind_source.contains_key(node_var) {
            let kind_sql = self.get_node_kind_sql(node_var);
            let raw_pred = self.compile_node_label_predicate("_col_", label);
            let needle = format!("_col_.{}", self.schema.node_kind_col);
            if raw_pred.contains(&needle) {
                raw_pred.replace(&needle, &kind_sql)
            } else {
                format!("{} = '{}'", kind_sql, sanitize_sql_literal(label))
            }
        } else {
            let n_var = self.escape_var(node_var);
            self.compile_node_label_predicate(&n_var, label)
        }
    }

    pub(crate) fn add_node_filters_to_conditions(
        &mut self,
        node: &NodePattern<'a>,
        node_var: &str,
        conditions: &mut Vec<String>,
    ) {
        let id_sql = self.get_node_id_sql(node_var);

        self.record_node_labels(node_var, &node.labels);
        let node_labels: Vec<String> = node.labels.iter().map(|l| l.to_string()).collect();

        for label in &node.labels {
            conditions.push(self.compile_node_var_label_predicate(node_var, label));
        }

        for (k, v) in &node.properties {
            let lower_k = k.to_ascii_lowercase();
            if lower_k != "id" && lower_k != self.schema.node_id_col.to_ascii_lowercase() {
                let prop_sql = if lower_k == "kind" && self.schema.node_kind_decode_fn.is_some() {
                    let dec_kind = self.get_decoded_node_kind_sql(node_var);
                    let json_kind = self.node_prop_sql(node_var, k, false);
                    format!("COALESCE({}, {})", json_kind, dec_kind)
                } else {
                    self.node_prop_sql(node_var, k, false)
                };
                match self.try_compile_inline_enum_filter(&prop_sql, &node_labels, k, v) {
                    Ok(Some(cond)) => {
                        conditions.push(cond);
                        continue;
                    }
                    Err(e) => {
                        if self.deferred_error.is_none() {
                            self.deferred_error = Some(e);
                        }
                        continue;
                    }
                    Ok(None) => {}
                }
            }
            match self.visit_expression(v) {
                Ok(val_sql) => {
                    if lower_k == "id" {
                        let ext_id_sql = self.get_node_external_id_sql(node_var);
                        conditions.push(format!("{} = {}", ext_id_sql, val_sql));
                    } else if lower_k == self.schema.node_id_col.to_ascii_lowercase() {
                        conditions.push(format!("{} = {}", id_sql, val_sql));
                    } else if lower_k == "kind" && self.schema.node_kind_decode_fn.is_some() {
                        let dec_kind = self.get_decoded_node_kind_sql(node_var);
                        let json_kind = self.node_prop_sql(node_var, k, self.is_numeric_expr(v));
                        conditions.push(format!("COALESCE({}, {}) = {}", json_kind, dec_kind, val_sql));
                    } else if lower_k == self.schema.node_kind_col.to_ascii_lowercase()
                        || lower_k == "kind"
                    {
                        let dec_kind = self.get_decoded_node_kind_sql(node_var);
                        conditions.push(format!("{} = {}", dec_kind, val_sql));
                    } else {
                        let prop_sql = self.node_prop_sql(node_var, k, self.is_numeric_expr(v));
                        conditions.push(format!("{} = {}", prop_sql, val_sql));
                    }
                }
                Err(e) => {
                    if self.deferred_error.is_none() {
                        self.deferred_error = Some(e);
                    }
                }
            }
        }
    }

    #[inline]
    pub(crate) fn compile_node_label_predicate(&self, n_var: &str, label: &str) -> String {
        if let Some(ref resolver) = self.schema.label_resolver
            && let Some(pred) = resolver(n_var, label) {
                return pred;
            }
        let col = &self.schema.node_kind_col;
        let mut s = String::with_capacity(n_var.len() + col.len() + label.len() + 6);
        s.push_str(n_var);
        s.push('.');
        s.push_str(col);
        s.push_str(" = '");
        if label.contains('\'') {
            s.push_str(&sanitize_sql_literal(label));
        } else {
            s.push_str(label);
        }
        s.push('\'');
        s
    }

    pub(crate) fn expr_has_subquery_or_quantifier(&self, expr: &Expr<'_>) -> bool {
        match expr {
            Expr::ListPredicate { .. }
            | Expr::ListComprehension { .. }
            | Expr::PatternComprehension { .. }
            | Expr::ExistsSubquery { .. }
            | Expr::CountSubquery { .. }
            | Expr::Pattern(_)
            | Expr::Reduce { .. } => true,
            Expr::Binary { left, op, right } => {
                matches!(op, BinaryOp::In)
                    || (matches!(op, BinaryOp::Add)
                        && (self.is_list_expr(left) || self.is_list_expr(right)))
                    || self.expr_has_subquery_or_quantifier(left)
                    || self.expr_has_subquery_or_quantifier(right)
            }
            Expr::Unary { operand, .. } | Expr::HasLabel { node: operand, .. } => {
                self.expr_has_subquery_or_quantifier(operand)
            }
            Expr::FunctionCall { args, .. } | Expr::List(args) => {
                args.iter().any(|a| self.expr_has_subquery_or_quantifier(a))
            }
            Expr::Map(entries) => entries
                .iter()
                .any(|(_, v)| self.expr_has_subquery_or_quantifier(v)),
            Expr::Case {
                test,
                when_branches,
                else_expr,
            } => {
                test.as_deref()
                    .is_some_and(|e| self.expr_has_subquery_or_quantifier(e))
                    || when_branches.iter().any(|wb| {
                        self.expr_has_subquery_or_quantifier(&wb.when)
                            || self.expr_has_subquery_or_quantifier(&wb.then)
                    })
                    || else_expr
                        .as_deref()
                        .is_some_and(|e| self.expr_has_subquery_or_quantifier(e))
            }
            Expr::ListSlice { list, from, to } => {
                self.expr_has_subquery_or_quantifier(list)
                    || from
                        .as_deref()
                        .is_some_and(|e| self.expr_has_subquery_or_quantifier(e))
                    || to
                        .as_deref()
                        .is_some_and(|e| self.expr_has_subquery_or_quantifier(e))
            }
            Expr::MapProjection { base, elements } => {
                self.expr_has_subquery_or_quantifier(base)
                    || elements
                        .iter()
                        .any(|el| el.value.as_ref().is_some_and(|v| self.expr_has_subquery_or_quantifier(v)))
            }
            _ => false,
        }
    }

    fn only_top_level_in_uses_derived(
        &self,
        expr: &Expr<'_>,
        derived: &FxHashSet<&str>,
    ) -> bool {
        match expr {
            Expr::Binary {
                left,
                op: BinaryOp::And,
                right,
            } => {
                self.only_top_level_in_uses_derived(left, derived)
                    && self.only_top_level_in_uses_derived(right, derived)
            }
            Expr::Binary {
                left,
                op: BinaryOp::In,
                right,
            } => {
                if let Expr::Identifier(alias) = right.as_ref()
                    && derived.contains(alias.as_ref())
                {
                    let lrefs = self.get_referenced_identifiers(left);
                    return !lrefs.iter().any(|r| derived.contains(r));
                }
                let refs = self.get_referenced_identifiers(expr);
                !refs.iter().any(|r| derived.contains(r))
            }
            _ => {
                let refs = self.get_referenced_identifiers(expr);
                !refs.iter().any(|r| derived.contains(r))
            }
        }
    }

    fn is_collapsible_collect_only_with(&self, with_index: usize, clause_pos: usize) -> bool {
        let with = &self.query.with_clauses[with_index];
        if with.r#where.is_some()
            || with.is_distinct
            || !with.order_by.is_empty()
            || with.skip.is_some()
            || with.limit.is_some()
        {
            return false;
        }
        let mut collect_aliases = FxHashSet::default();
        for item in &with.items {
            if self.has_aggregation(&item.expression) {
                if let Expr::FunctionCall { name, args, .. } = &item.expression
                    && name.eq_ignore_ascii_case("collect")
                    && args.len() == 1
                    && matches!(&args[0], Expr::Identifier(nid) if self.declared_nodes.contains(nid.as_ref()))
                    && !item.alias.is_empty()
                {
                    collect_aliases.insert(item.alias.as_ref());
                    continue;
                }
                return false;
            }
        }
        if collect_aliases.is_empty() {
            return false;
        }
        // Only treat as collapsible if there is a subsequent WITH defining a simple property
        // list comprehension `[x IN bases | x.prop]` over `collect_aliases` and neither alias
        // is referenced outside top-level `lhs IN alias` predicates in OPTIONAL MATCH WHERE.
        let mut derived_list_comps = FxHashSet::default();
        let mut used_in_list_comp = false;
        for c in self.query.clause_order.iter().skip(clause_pos + 1) {
            match c {
                ClauseRef::With(w_idx) => {
                    let nw = &self.query.with_clauses[*w_idx];
                    for it in &nw.items {
                        if let Expr::ListComprehension {
                            variable,
                            list,
                            filter: None,
                            projection: Some(proj),
                        } = &it.expression
                            && let Expr::Identifier(src) = list.as_ref()
                            && collect_aliases.contains(src.as_ref())
                            && let Expr::PropertyAccess {
                                variable: obj_id, ..
                            } = proj.as_ref()
                            && obj_id == variable
                        {
                            used_in_list_comp = true;
                            if !it.alias.is_empty() {
                                derived_list_comps.insert(it.alias.as_ref());
                            }
                            continue;
                        }
                        if let Expr::Identifier(src) = &it.expression
                            && (collect_aliases.contains(src.as_ref())
                                || derived_list_comps.contains(src.as_ref()))
                            && (it.alias.is_empty() || it.alias == *src)
                        {
                            continue;
                        }
                        let refs = self.get_referenced_identifiers(&it.expression);
                        if refs
                            .iter()
                            .any(|r| collect_aliases.contains(r) || derived_list_comps.contains(r))
                        {
                            return false;
                        }
                    }
                    if let Some(ref wh) = nw.r#where {
                        let refs = self.get_referenced_identifiers(wh);
                        if refs
                            .iter()
                            .any(|r| collect_aliases.contains(r) || derived_list_comps.contains(r))
                        {
                            return false;
                        }
                    }
                }
                ClauseRef::Unwind(u_idx) => {
                    let refs = self.get_referenced_identifiers(&self.query.unwinds[*u_idx].expression);
                    if refs
                        .iter()
                        .any(|r| collect_aliases.contains(r) || derived_list_comps.contains(r))
                    {
                        return false;
                    }
                }
                ClauseRef::Match(m_idx) => {
                    let nm = &self.query.matches[*m_idx];
                    if !nm.is_optional {
                        return false;
                    }
                    if let Some(ref wh) = nm.r#where {
                        let refs = self.get_referenced_identifiers(wh);
                        if refs.iter().any(|r| collect_aliases.contains(r)) {
                            return false;
                        }
                        if !self.only_top_level_in_uses_derived(wh, &derived_list_comps) {
                            return false;
                        }
                    }
                }
                ClauseRef::Call(_) => return false,
            }
        }
        if !used_in_list_comp || derived_list_comps.is_empty() {
            return false;
        }
        for it in &self.query.return_clause.items {
            let refs = self.get_referenced_identifiers(&it.expression);
            if refs
                .iter()
                .any(|r| collect_aliases.contains(r) || derived_list_comps.contains(r))
            {
                return false;
            }
        }
        if let Some(ref wh) = self.query.r#where {
            let refs = self.get_referenced_identifiers(wh);
            if refs
                .iter()
                .any(|r| collect_aliases.contains(r) || derived_list_comps.contains(r))
            {
                return false;
            }
        }
        true
    }

    fn process_single_with_clause(
        &mut self,
        clause_pos: usize,
        with_index: usize,
        where_conditions: &mut Vec<String>,
        group_by_columns: &mut Vec<String>,
        having_conditions: &mut Vec<String>,
    ) -> Result<()> {
        let prev_with = if with_index > 0 {
            Some(&self.query.with_clauses[with_index - 1])
        } else {
            None
        };
        let with = &self.query.with_clauses[with_index];

        let mut need_pre_split = false;
        for item in &with.items {
            if self.has_aggregation(&item.expression) {
                let refs = self.get_referenced_identifiers(&item.expression);
                if refs.iter().any(|&id| self.aggregated_aliases.contains(id)) {
                    need_pre_split = true;
                }
                if let Some(pw) = prev_with
                    && !self.has_stage_split
                        && (pw.is_distinct
                            || !pw.order_by.is_empty()
                            || pw.skip.is_some()
                            || pw.limit.is_some())
                    {
                        need_pre_split = true;
                    }
            }
        }

        if need_pre_split {
            self.process_stage_split_cte(
                Some(clause_pos),
                with_index,
                None,
                None,
                &[],
                &[],
                false,
                where_conditions,
                group_by_columns,
                having_conditions,
            );
        }

        let with = &self.query.with_clauses[with_index];
        let mut has_agg = with.items.iter().any(|it| self.has_aggregation(&it.expression));
        self.last_with_distinct = with.is_distinct;

        // If any WITH item wraps an aggregate inside a compound expression (e.g. `collect(b.extends) + [t.extends]`)
        // on SQLite, lift the aggregate calls into a pre-stage CTE so scalar subqueries never nest outer aggregates.
        self.lifted_agg_ptrs.clear();
        let has_compound_agg = has_agg
            && self.schema.dialect.name() == "sqlite"
            && with.items.iter().any(|it| {
                self.has_aggregation(&it.expression) && !Self::is_top_level_agg(&it.expression)
            });
        if has_compound_agg {
            let mut extra_cols: Vec<(String, String)> = Vec::new();
            let mut agg_ptrs: Vec<(usize, String)> = Vec::new();
            let mut extra_non_agg_refs: FxHashSet<&'a str> = FxHashSet::default();
            let mut lift_idx = 0usize;

            for item in &with.items {
                if matches!(item.expression, Expr::Wildcard) {
                    continue;
                }
                if self.has_aggregation(&item.expression) {
                    let mut top_aggs = Vec::new();
                    self.collect_top_aggs(&item.expression, &mut top_aggs);
                    self.collect_non_agg_identifiers(&item.expression, &mut extra_non_agg_refs);
                    for agg_expr in top_aggs {
                        if let Ok(agg_sql) = self.visit_expression(agg_expr) {
                            lift_idx += 1;
                            let col_name = format!("_agg_{}", lift_idx);
                            agg_ptrs.push((agg_expr as *const Expr<'_> as usize, col_name.clone()));
                            extra_cols.push((col_name, agg_sql));
                        }
                    }
                } else if let Some(kind_col) = self.try_indexable_kind_group_key(&item.expression) {
                    group_by_columns.push(kind_col);
                    self.collect_identifiers(&item.expression, &mut extra_non_agg_refs);
                } else if let Expr::Identifier(ref name) = item.expression {
                    extra_non_agg_refs.insert(name.as_ref());
                    if self.declared_nodes.contains(name.as_ref()) {
                        group_by_columns.push(self.get_node_id_sql(name));
                    } else if self.declared_rels.contains(name.as_ref()) {
                        group_by_columns.push(format!("{}.rowid", self.escape_var(name)));
                    } else if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                        group_by_columns.push(expr_sql);
                    }
                } else if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                    group_by_columns.push(expr_sql);
                    self.collect_identifiers(&item.expression, &mut extra_non_agg_refs);
                }
            }
            if let Some(ref w) = with.r#where {
                if self.has_aggregation(w) {
                    let mut w_aggs = Vec::new();
                    self.collect_top_aggs(w, &mut w_aggs);
                    self.collect_non_agg_identifiers(w, &mut extra_non_agg_refs);
                    for agg_expr in w_aggs {
                        if let Ok(agg_sql) = self.visit_expression(agg_expr) {
                            lift_idx += 1;
                            let col_name = format!("_agg_{}", lift_idx);
                            agg_ptrs.push((agg_expr as *const Expr<'_> as usize, col_name.clone()));
                            extra_cols.push((col_name, agg_sql));
                        }
                    }
                } else {
                    self.collect_identifiers(w, &mut extra_non_agg_refs);
                }
            }
            let extra_ref_vec: Vec<&'a str> = extra_non_agg_refs.into_iter().collect();
            let stage_name = format!("_stage_{}", self.ctes.len() + 1);
            // Note: pass cur_with = None and ignore_prev_with = true so stage_model does NOT consume
            // with.order_by/limit/skip/distinct prematurely nor re-apply a previous WITH's modifiers,
            // while projecting all non-agg identifiers needed by with.items and later clauses.
            self.process_stage_split_cte(
                Some(clause_pos + 1),
                with_index,
                None,
                with.r#where.as_ref(),
                &extra_cols,
                &extra_ref_vec,
                true,
                where_conditions,
                group_by_columns,
                having_conditions,
            );
            for (ptr, col_name) in agg_ptrs {
                self.lifted_agg_ptrs
                    .insert(ptr, format!("{}.\"{}\"", stage_name, col_name));
            }
            has_agg = false;
        }

        let with = &self.query.with_clauses[with_index];
        let is_collapsible =
            has_agg && self.is_collapsible_collect_only_with(with_index, clause_pos);

        for item in &with.items {
            if matches!(item.expression, Expr::Wildcard) {
                continue;
            }
            let alias = if !item.alias.is_empty() {
                item.alias.to_string()
            } else if let Expr::Identifier(ref name) = item.expression {
                name.to_string()
            } else {
                String::new()
            };

            if !alias.is_empty() {
                let is_direct_entity = match &item.expression {
                    Expr::Identifier(name) if name.eq_ignore_ascii_case(&alias) => {
                        self.declared_nodes.contains(name.as_ref())
                            || self.declared_rels.contains(name.as_ref())
                    }
                    _ => false,
                };
                if !is_direct_entity {
                    self.in_return_projection = true;
            let expr_res = self.visit_expression(&item.expression);
            self.in_return_projection = false;
            let expr_sql = expr_res?;
                    self.with_aliases.insert(alias.clone(), expr_sql);
                    if self.is_string_expr(&item.expression) {
                        self.string_aliases.insert(alias.clone());
                    } else {
                        self.string_aliases.remove(&alias);
                    }
                    if self.is_list_expr(&item.expression) {
                        self.list_aliases.insert(alias.clone());
                    } else {
                        self.list_aliases.remove(&alias);
                    }
                    if matches!(item.expression, Expr::Map(_)) {
                        self.json_aliases.insert(alias.clone());
                    }
                    if let Expr::FunctionCall { name, args, .. } = &item.expression
                        && name.eq_ignore_ascii_case("collect") && args.len() == 1
                            && let Expr::Identifier(node_id) = &args[0]
                                && self.declared_nodes.contains(node_id.as_ref()) {
                                    self.collect_node_aliases
                                        .insert(alias.clone(), node_id.to_string());
                                }
                    if let Expr::ListComprehension {
                        variable,
                        list,
                        filter: None,
                        projection: Some(proj),
                    } = &item.expression
                        && let Expr::Identifier(list_id) = list.as_ref()
                            && let Expr::PropertyAccess {
                                variable: obj_id,
                                property,
                            } = proj.as_ref()
                                && obj_id == variable {
                                    self.list_comp_aliases.insert(
                                        alias.clone(),
                                        (list_id.to_string(), property.to_string()),
                                    );
                                }
                }
                if self.has_aggregation(&item.expression) && !has_compound_agg {
                    self.aggregated_aliases.insert(alias);
                }
            }

            if has_agg && !is_collapsible {
                if self.has_aggregation(&item.expression) {
                    continue;
                }
                if let Some(kind_col) = self.try_indexable_kind_group_key(&item.expression) {
                    group_by_columns.push(kind_col);
                } else if let Expr::Identifier(ref name) = item.expression {
                    if self.declared_nodes.contains(name.as_ref()) {
                        group_by_columns.push(self.get_node_id_sql(name));
                    } else if self.declared_rels.contains(name.as_ref()) {
                        let d = self.schema.dialect.name();
                        if d == "clickhouse" || d == "postgres" {
                            group_by_columns.push(format!(
                                "{}.{}",
                                self.escape_var(name),
                                self.schema.edge_from_col
                            ));
                        } else {
                            group_by_columns.push(format!("{}.rowid", self.escape_var(name)));
                        }
                    } else if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                        group_by_columns.push(expr_sql);
                    }
                } else if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                    group_by_columns.push(expr_sql);
                }
            }
        }

        let has_more_clauses = clause_pos + 1 < self.query.clause_order.len();
        let has_barrier = has_agg
            || with.is_distinct
            || !with.order_by.is_empty()
            || with.skip.is_some()
            || with.limit.is_some();
        let return_has_agg = self
            .query
            .return_clause
            .items
            .iter()
            .any(|it| self.has_aggregation(&it.expression));
        let where_needs_stage = with.r#where.as_ref().is_some_and(|w| {
            self.expr_has_subquery_or_quantifier(w) && !self.has_aggregation(w)
        });
        let has_order_limit_conflict = (!with.order_by.is_empty()
            || with.skip.is_some()
            || with.limit.is_some())
            && (self.query.with_clauses.len() > 1
                || !self.query.order_by.is_empty()
                || self.query.limit.is_some()
                || self.query.skip.is_some());

        let should_split_here = !is_collapsible
            && ((has_barrier
                && (has_more_clauses
                    || (has_agg && where_needs_stage)
                    || (!has_agg && return_has_agg)
                    || has_order_limit_conflict))
                || (has_agg && where_needs_stage));

        if should_split_here {
            let defer_where = with.r#where.as_ref().is_some_and(|_| where_needs_stage);
            let defer_modifiers = defer_where
                && (!with.order_by.is_empty() || with.limit.is_some() || with.skip.is_some());
            if !defer_where
                && let Some(ref w) = with.r#where
            {
                let w_sql = self.visit_expression(w)?;
                if has_agg {
                    having_conditions.push(w_sql);
                } else {
                    where_conditions.push(w_sql);
                }
            }
            self.process_stage_split_cte(
                Some(clause_pos + 1),
                with_index,
                if defer_modifiers { None } else { Some(with) },
                if defer_where { with.r#where.as_ref() } else { None },
                &[],
                &[],
                defer_modifiers,
                where_conditions,
                group_by_columns,
                having_conditions,
            );
            self.has_stage_split = true;
            if defer_where {
                if let Some(ref w) = self.query.with_clauses[with_index].r#where {
                    let w_sql = self.visit_expression(w)?;
                    if !w_sql.is_empty() {
                        where_conditions.push(w_sql);
                    }
                }
                if defer_modifiers {
                    self.process_stage_split_cte(
                        Some(clause_pos + 1),
                        with_index,
                        Some(&self.query.with_clauses[with_index]),
                        None,
                        &[],
                        &[],
                        false,
                        where_conditions,
                        group_by_columns,
                        having_conditions,
                    );
                }
            }
        } else {
            self.has_stage_split = false;
            if let Some(ref w) = with.r#where {
                let w_sql = self.visit_expression(w)?;
                if has_agg {
                    having_conditions.push(w_sql);
                } else {
                    where_conditions.push(w_sql);
                }
            }
        }

        Ok(())
    }

    fn process_with_clauses(
        &mut self,
        where_conditions: &mut Vec<String>,
        group_by_columns: &mut Vec<String>,
        having_conditions: &mut Vec<String>,
    ) -> Result<()> {
        for with_index in 0..self.query.with_clauses.len() {
            let with = &self.query.with_clauses[with_index];
            let prev_with = if with_index > 0 {
                Some(&self.query.with_clauses[with_index - 1])
            } else {
                None
            };

            let mut is_stage_split = false;
            for item in &with.items {
                if self.has_aggregation(&item.expression) {
                    let refs = self.get_referenced_identifiers(&item.expression);
                    if refs.iter().any(|&id| self.aggregated_aliases.contains(id)) {
                        is_stage_split = true;
                    }
                    if let Some(pw) = prev_with
                        && (pw.is_distinct
                            || !pw.order_by.is_empty()
                            || pw.skip.is_some()
                            || pw.limit.is_some())
                        {
                            is_stage_split = true;
                        }
                }
            }

            if is_stage_split {
                self.process_stage_split_cte(
                    None,
                    with_index,
                    None,
                    None,
                    &[],
                    &[],
                    false,
                    where_conditions,
                    group_by_columns,
                    having_conditions,
                );
            }

            let with = &self.query.with_clauses[with_index];
            let has_agg = with.items.iter().any(|it| self.has_aggregation(&it.expression));

            for item in &with.items {
                if matches!(item.expression, Expr::Wildcard) {
                    continue;
                }
                let alias = if !item.alias.is_empty() {
                    item.alias.to_string()
                } else if let Expr::Identifier(ref name) = item.expression {
                    name.to_string()
                } else {
                    String::new()
                };

                if !alias.is_empty() {
                    let is_direct_entity = match &item.expression {
                        Expr::Identifier(name) if name.eq_ignore_ascii_case(&alias) => {
                            self.declared_nodes.contains(name.as_ref())
                                || self.declared_rels.contains(name.as_ref())
                        }
                        _ => false,
                    };
                    if !is_direct_entity {
                        self.in_return_projection = true;
            let expr_res = self.visit_expression(&item.expression);
            self.in_return_projection = false;
            let expr_sql = expr_res?;
                        self.with_aliases.insert(alias.clone(), expr_sql);
                    }
                    if self.has_aggregation(&item.expression) {
                        self.aggregated_aliases.insert(alias);
                    }
                }

                if has_agg {
                    if self.has_aggregation(&item.expression) {
                        continue;
                    }
                    if let Some(kind_col) = self.try_indexable_kind_group_key(&item.expression) {
                        group_by_columns.push(kind_col);
                    } else if let Expr::Identifier(ref name) = item.expression {
                        if self.declared_nodes.contains(name.as_ref()) {
                            group_by_columns.push(self.get_node_id_sql(name));
                        } else if self.declared_rels.contains(name.as_ref()) {
                            let d = self.schema.dialect.name();
                            if d == "clickhouse" || d == "postgres" {
                                group_by_columns.push(format!(
                                    "{}.{}",
                                    self.escape_var(name),
                                    self.schema.edge_from_col
                                ));
                            } else {
                                group_by_columns.push(format!("{}.rowid", self.escape_var(name)));
                            }
                        } else if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                            group_by_columns.push(expr_sql);
                        }
                    } else if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                        group_by_columns.push(expr_sql);
                    }
                }
            }

            if let Some(ref w) = with.r#where {
                let w_sql = self.visit_expression(w)?;
                if has_agg {
                    having_conditions.push(w_sql);
                } else {
                    where_conditions.push(w_sql);
                }
            }
        }

        if !self.aggregated_aliases.is_empty() {
            let return_has_agg = self
                .query
                .return_clause
                .items
                .iter()
                .any(|it| self.has_aggregation(&it.expression));
            let unwind_refs_agg = self.query.unwinds.iter().any(|u| {
                self.get_referenced_identifiers(&u.expression)
                    .iter()
                    .any(|&id| self.aggregated_aliases.contains(id))
            });
            if return_has_agg || unwind_refs_agg {
                self.process_stage_split_cte(
                    None,
                    self.query.with_clauses.len(),
                    None,
                    None,
                    &[],
                    &[],
                    false,
                    where_conditions,
                    group_by_columns,
                    having_conditions,
                );
            }
        }

        Ok(())
    }

    fn is_top_level_agg(expr: &Expr<'_>) -> bool {
        matches!(
            expr,
            Expr::FunctionCall { name, .. }
                if matches!(
                    name.to_ascii_lowercase().as_str(),
                    "count" | "sum" | "avg" | "min" | "max" | "collect"
                )
        )
    }

    fn collect_top_aggs(&self, expr: &'a Expr<'a>, out: &mut Vec<&'a Expr<'a>>) {
        if Self::is_top_level_agg(expr) {
            out.push(expr);
            return;
        }
        match expr {
            Expr::Binary { left, right, .. } => {
                self.collect_top_aggs(left, out);
                self.collect_top_aggs(right, out);
            }
            Expr::Unary { operand, .. } | Expr::HasLabel { node: operand, .. } => {
                self.collect_top_aggs(operand, out);
            }
            Expr::FunctionCall { args, .. } | Expr::List(args) => {
                for a in args {
                    self.collect_top_aggs(a, out);
                }
            }
            Expr::Map(entries) => {
                for (_, v) in entries {
                    self.collect_top_aggs(v, out);
                }
            }
            Expr::ListPredicate { list, predicate, .. } => {
                self.collect_top_aggs(list, out);
                self.collect_top_aggs(predicate, out);
            }
            Expr::ListComprehension {
                list,
                filter,
                projection,
                ..
            } => {
                self.collect_top_aggs(list, out);
                if let Some(f) = filter {
                    self.collect_top_aggs(f, out);
                }
                if let Some(p) = projection {
                    self.collect_top_aggs(p, out);
                }
            }
            Expr::Case {
                test,
                when_branches,
                else_expr,
            } => {
                if let Some(t) = test {
                    self.collect_top_aggs(t, out);
                }
                for wb in when_branches {
                    self.collect_top_aggs(&wb.when, out);
                    self.collect_top_aggs(&wb.then, out);
                }
                if let Some(e) = else_expr {
                    self.collect_top_aggs(e, out);
                }
            }
            Expr::ListSlice { list, from, to } => {
                self.collect_top_aggs(list, out);
                if let Some(f) = from {
                    self.collect_top_aggs(f, out);
                }
                if let Some(t) = to {
                    self.collect_top_aggs(t, out);
                }
            }
            Expr::Reduce {
                initial,
                list,
                expression,
                ..
            } => {
                self.collect_top_aggs(initial, out);
                self.collect_top_aggs(list, out);
                self.collect_top_aggs(expression, out);
            }
            Expr::MapProjection { base, elements } => {
                self.collect_top_aggs(base, out);
                for el in elements {
                    if let Some(ref v) = el.value {
                        self.collect_top_aggs(v, out);
                    }
                }
            }
            _ => {}
        }
    }

    fn collect_non_agg_identifiers(&self, expr: &'a Expr<'a>, out: &mut FxHashSet<&'a str>) {
        if Self::is_top_level_agg(expr) {
            return;
        }
        match expr {
            Expr::Identifier(name) => {
                out.insert(name.as_ref());
            }
            Expr::PropertyAccess { variable, .. } => {
                out.insert(variable.as_ref());
            }
            Expr::Binary { left, right, .. } => {
                self.collect_non_agg_identifiers(left, out);
                self.collect_non_agg_identifiers(right, out);
            }
            Expr::Unary { operand, .. } | Expr::HasLabel { node: operand, .. } => {
                self.collect_non_agg_identifiers(operand, out);
            }
            Expr::FunctionCall { args, .. } | Expr::List(args) => {
                for a in args {
                    self.collect_non_agg_identifiers(a, out);
                }
            }
            Expr::Map(entries) => {
                for (_, v) in entries {
                    self.collect_non_agg_identifiers(v, out);
                }
            }
            Expr::ListPredicate { list, predicate, .. } => {
                self.collect_non_agg_identifiers(list, out);
                self.collect_non_agg_identifiers(predicate, out);
            }
            Expr::ListComprehension {
                list,
                filter,
                projection,
                ..
            } => {
                self.collect_non_agg_identifiers(list, out);
                if let Some(f) = filter {
                    self.collect_non_agg_identifiers(f, out);
                }
                if let Some(p) = projection {
                    self.collect_non_agg_identifiers(p, out);
                }
            }
            Expr::Reduce {
                initial,
                list,
                expression,
                ..
            } => {
                self.collect_non_agg_identifiers(initial, out);
                self.collect_non_agg_identifiers(list, out);
                self.collect_non_agg_identifiers(expression, out);
            }
            Expr::MapProjection { base, elements } => {
                self.collect_non_agg_identifiers(base, out);
                for el in elements {
                    if let Some(ref v) = el.value {
                        self.collect_non_agg_identifiers(v, out);
                    }
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn process_stage_split_cte(
        &mut self,
        clause_start_pos: Option<usize>,
        with_index: usize,
        cur_with: Option<&WithClause<'a>>,
        extra_refs_expr: Option<&Expr<'a>>,
        extra_stage_cols: &[(String, String)],
        extra_refs: &[&'a str],
        ignore_prev_with: bool,
        where_conditions: &mut Vec<String>,
        group_by_columns: &mut Vec<String>,
        having_conditions: &mut Vec<String>,
    ) {
        let stage_name = format!("_stage_{}", self.ctes.len() + 1);
        let mut remaining_referenced =
            self.collect_remaining_referenced_identifiers(clause_start_pos, with_index);
        if let Some(ex) = extra_refs_expr {
            self.collect_identifiers(ex, &mut remaining_referenced);
        }
        remaining_referenced.extend(extra_refs.iter().copied());
        let prev_with = if !ignore_prev_with && with_index > 0 {
            Some(&self.query.with_clauses[with_index - 1])
        } else {
            None
        };
        let stage_with = cur_with.or(prev_with);

        let mut stage_group_keys = Vec::new();
        if !(stage_with.is_some_and(|sw| sw.is_distinct) && group_by_columns.is_empty()) {
            if !group_by_columns.is_empty() {
                stage_group_keys.extend(group_by_columns.iter().cloned());
            } else if cur_with.is_none()
                && let Some(pw) = prev_with
            {
                for prev_item in &pw.items {
                    if let Expr::Identifier(ref name) = prev_item.expression
                        && self.declared_nodes.contains(name.as_ref())
                    {
                        stage_group_keys.push(self.get_node_id_sql(name));
                    }
                }
            }
        }

        let mut order_items = Vec::new();
        if let Some(sw) = stage_with {
            for ob in &sw.order_by {
                if let Ok(s) = self.visit_expression(&ob.expression) {
                    let dir = if ob.is_desc { "DESC" } else { "ASC" };
                    order_items.push(format!("{} {}", s, dir));
                }
            }
        }

        let mut limit_sql = String::new();
        let mut offset_sql = String::new();
        if let Some(sw) = stage_with
            && (sw.limit.is_some() || sw.skip.is_some())
        {
            if let Some(ref lim) = sw.limit {
                if let Ok(l) = self.visit_expression(lim) {
                    limit_sql = l;
                }
            } else if self.schema.dialect.name() == "sqlite" {
                limit_sql = "-1".to_string();
            }
            if let Some(ref sk) = sw.skip
                && let Ok(s) = self.visit_expression(sk)
            {
                offset_sql = s;
            }
        }

        let mut stage_select_cols = Vec::new();

        let (has_wildcard, projected_names): (bool, FxHashSet<String>) = if let Some(cw) = cur_with {
            let mut hw = false;
            let mut names = FxHashSet::default();
            for it in &cw.items {
                if matches!(it.expression, Expr::Wildcard) {
                    hw = true;
                } else if !it.alias.is_empty() {
                    names.insert(it.alias.to_string());
                } else if let Expr::Identifier(ref id) = it.expression {
                    names.insert(id.to_string());
                }
            }
            (hw, names)
        } else {
            (true, FxHashSet::default())
        };
        let mut keep_nodes = FxHashSet::default();
        let mut keep_rels = FxHashSet::default();
        let mut keep_aliases = FxHashSet::default();

        let nodes_snapshot: Vec<String> = self.declared_nodes.iter().cloned().collect();
        for node in nodes_snapshot {
            let allowed = has_wildcard || projected_names.contains(&node);
            if allowed && remaining_referenced.contains(node.as_str()) {
                let id_expr = self.get_node_id_sql(&node);
                let ext_id_expr = self.get_node_external_id_sql(&node);
                let kind_expr = self.get_node_kind_sql(&node);
                let props_expr = self.render_node_properties_sql(&node);
                stage_select_cols.push(format!("{} AS {}_id", id_expr, node));
                if ext_id_expr != id_expr {
                    stage_select_cols.push(format!("{} AS {}_ext_id", ext_id_expr, node));
                    self.node_ext_id_source
                        .insert(node.clone(), format!("{}.{}_ext_id", stage_name, node));
                } else {
                    self.node_ext_id_source
                        .insert(node.clone(), format!("{}.{}_id", stage_name, node));
                }
                stage_select_cols.push(format!("{} AS {}_kind", kind_expr, node));
                stage_select_cols.push(format!("{} AS {}_properties", props_expr, node));
                self.node_id_source
                    .insert(node.clone(), format!("{}.{}_id", stage_name, node));
                self.node_kind_source
                    .insert(node.clone(), format!("{}.{}_kind", stage_name, node));
                self.node_props_source
                    .insert(node.clone(), format!("{}.{}_properties", stage_name, node));
                keep_nodes.insert(node);
            } else if allowed {
                keep_nodes.insert(node);
            }
        }

        let rels_snapshot: Vec<String> = self.declared_rels.iter().cloned().collect();
        for rel in rels_snapshot {
            let allowed = has_wildcard || projected_names.contains(&rel);
            if allowed && remaining_referenced.contains(rel.as_str()) && !self.var_len_rels.contains(&rel) {
                let esc_rel = self.escape_var(&rel).into_owned();
                let id_expr = if let Some(s) = self
                    .rel_id_source
                    .get(&rel)
                    .or_else(|| self.rel_id_source.get(&esc_rel))
                {
                    s.clone()
                } else if matches!(self.schema.dialect.name(), "postgres" | "clickhouse") {
                    format!(
                        "{}.{} || ':' || {}.{} || ':' || {}.{}",
                        esc_rel,
                        self.schema.edge_from_col,
                        esc_rel,
                        self.schema.edge_kind_col,
                        esc_rel,
                        self.schema.edge_to_col
                    )
                } else {
                    format!("{}.rowid", esc_rel)
                };
                let kind_expr = if let Some(s) = self
                    .rel_kind_source
                    .get(&rel)
                    .or_else(|| self.rel_kind_source.get(&esc_rel))
                {
                    s.clone()
                } else {
                    format!("{}.{}", esc_rel, self.schema.edge_kind_col)
                };
                let props_expr = if let Some(s) = self
                    .rel_props_source
                    .get(&rel)
                    .or_else(|| self.rel_props_source.get(&esc_rel))
                {
                    s.clone()
                } else {
                    format!("{}.{}", esc_rel, self.schema.edge_props_col)
                };
                let from_expr = if let Some(s) = self
                    .rel_from_source
                    .get(&rel)
                    .or_else(|| self.rel_from_source.get(&esc_rel))
                {
                    s.clone()
                } else {
                    format!("{}.{}", esc_rel, self.schema.edge_from_col)
                };
                let to_expr = if let Some(s) = self
                    .rel_to_source
                    .get(&rel)
                    .or_else(|| self.rel_to_source.get(&esc_rel))
                {
                    s.clone()
                } else {
                    format!("{}.{}", esc_rel, self.schema.edge_to_col)
                };
                stage_select_cols.push(format!("{} AS {}_id", id_expr, rel));
                stage_select_cols.push(format!("{} AS {}_kind", kind_expr, rel));
                stage_select_cols.push(format!("{} AS {}_properties", props_expr, rel));
                stage_select_cols.push(format!("{} AS {}_from_id", from_expr, rel));
                stage_select_cols.push(format!("{} AS {}_to_id", to_expr, rel));
                self.rel_id_source
                    .insert(rel.clone(), format!("{}.{}_id", stage_name, rel));
                self.rel_kind_source
                    .insert(rel.clone(), format!("{}.{}_kind", stage_name, rel));
                self.rel_props_source
                    .insert(rel.clone(), format!("{}.{}_properties", stage_name, rel));
                self.rel_from_source
                    .insert(rel.clone(), format!("{}.{}_from_id", stage_name, rel));
                self.rel_to_source
                    .insert(rel.clone(), format!("{}.{}_to_id", stage_name, rel));
                keep_rels.insert(rel);
            } else if allowed {
                keep_rels.insert(rel);
            }
        }

        let unwinds_snapshot: Vec<String> = self.unwind_variables.iter().cloned().collect();
        for uvar in unwinds_snapshot {
            let allowed = has_wildcard || projected_names.contains(&uvar);
            if allowed && remaining_referenced.contains(uvar.as_str()) && !self.with_aliases.contains_key(&uvar) {
                let esc = self.escape_var(&uvar);
                let val_expr = if self.schema.dialect.name() == "clickhouse" {
                    esc.into_owned()
                } else {
                    format!("{}.value", esc)
                };
                let quoted = format!("\"{}\"", uvar.replace('"', "\"\""));
                stage_select_cols.push(format!("{} AS {}", val_expr, quoted));
                self.with_aliases
                    .insert(uvar.clone(), format!("{}.{}", stage_name, quoted));
                keep_aliases.insert(uvar);
            }
        }
        self.unwind_variables.clear();

        let aliases_snapshot: Vec<(String, String)> = self
            .with_aliases
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (alias, expr_sql) in aliases_snapshot {
            let allowed = has_wildcard || projected_names.contains(&alias);
            if remaining_referenced.contains(alias.as_str()) && !keep_aliases.contains(&alias) {
                let quoted = format!("\"{}\"", alias.replace('"', "\"\""));
                stage_select_cols.push(format!("{} AS {}", expr_sql, quoted));
                self.with_aliases
                    .insert(alias.clone(), format!("{}.{}", stage_name, quoted));
                keep_aliases.insert(alias);
            } else if allowed {
                keep_aliases.insert(alias);
            }
        }

        if !has_wildcard {
            self.declared_nodes.retain(|n| keep_nodes.contains(n));
            self.node_id_source.retain(|n, _| keep_nodes.contains(n));
            self.node_ext_id_source.retain(|n, _| keep_nodes.contains(n));
            self.node_kind_source.retain(|n, _| keep_nodes.contains(n));
            self.node_props_source.retain(|n, _| keep_nodes.contains(n));
            self.declared_rels.retain(|r| keep_rels.contains(r));
            self.var_len_rels.retain(|r| keep_rels.contains(r));
            self.rel_id_source.retain(|r, _| keep_rels.contains(r));
            self.rel_kind_source.retain(|r, _| keep_rels.contains(r));
            self.rel_props_source.retain(|r, _| keep_rels.contains(r));
            self.rel_from_source.retain(|r, _| keep_rels.contains(r));
            self.rel_to_source.retain(|r, _| keep_rels.contains(r));
            self.with_aliases.retain(|a, _| keep_aliases.contains(a));
            self.string_aliases.retain(|a| keep_aliases.contains(a));
            self.list_aliases.retain(|a| keep_aliases.contains(a));
            self.json_aliases.retain(|a| keep_aliases.contains(a));
            self.collect_node_aliases.retain(|a, _| keep_aliases.contains(a));
            self.list_comp_aliases.retain(|a, _| keep_aliases.contains(a));
        }

        for (col_name, col_expr) in extra_stage_cols {
            let quoted = format!("\"{}\"", col_name.replace('"', "\"\""));
            stage_select_cols.push(format!("{} AS {}", col_expr, quoted));
        }

        if stage_select_cols.is_empty() {
            stage_select_cols.push("1".to_string());
        }

        let mut seen_group = FxHashSet::default();
        let mut unique_group = Vec::new();
        for g in stage_group_keys {
            if seen_group.insert(g.clone()) {
                unique_group.push(g);
            }
        }

        let mut from_table = std::mem::take(&mut self.from_table);
        let mut from_alias = std::mem::take(&mut self.from_alias);
        let mut joins = std::mem::take(&mut self.joins);
        if from_table.is_empty() && !joins.is_empty() {
            let first = joins.remove(0);
            from_table = first.table;
            from_alias = first.alias;
            if !first.on.is_empty() {
                where_conditions.insert(0, first.on);
            }
        }

        let stage_model = QueryModel {
            ctes: Vec::new(),
            is_distinct: cur_with
                .map(|cw| cw.is_distinct)
                .unwrap_or_else(|| prev_with.is_some_and(|pw| pw.is_distinct)),
            columns: stage_select_cols,
            from_table,
            from_alias,
            joins,
            r#where: where_conditions.join(" AND "),
            group_by: unique_group,
            having: having_conditions.join(" AND "),
            order_by: order_items,
            limit: limit_sql,
            offset: offset_sql,
        };
        let stage_body = render_query(&stage_model);
        let mat = if self.schema.dialect.name() == "sqlite" {
            "MATERIALIZED "
        } else {
            ""
        };
        self.ctes
            .push(format!("{} AS {}(\n{}\n)", stage_name, mat, stage_body));

        self.from_table = stage_name;
        self.from_alias.clear();
        where_conditions.clear();
        group_by_columns.clear();
        having_conditions.clear();
        self.aggregated_aliases.clear();
    }

    fn collect_remaining_referenced_identifiers(
        &self,
        clause_start_pos: Option<usize>,
        with_index: usize,
    ) -> FxHashSet<&'a str> {
        let mut res = FxHashSet::default();
        if let Some(start_pos) = clause_start_pos {
            for c in self.query.clause_order.iter().skip(start_pos) {
                match c {
                    ClauseRef::Match(m_idx) => {
                        let m = &self.query.matches[*m_idx];
                        for p in &m.paths {
                            if !p.head.variable.is_empty() {
                                res.insert(p.head.variable.as_ref());
                            }
                            for (_, v) in &p.head.properties {
                                self.collect_identifiers(v, &mut res);
                            }
                            for el in &p.chain {
                                if !el.relationship.variable.is_empty() {
                                    res.insert(el.relationship.variable.as_ref());
                                }
                                for (_, v) in &el.relationship.properties {
                                    self.collect_identifiers(v, &mut res);
                                }
                                if !el.target.variable.is_empty() {
                                    res.insert(el.target.variable.as_ref());
                                }
                                for (_, v) in &el.target.properties {
                                    self.collect_identifiers(v, &mut res);
                                }
                            }
                        }
                        if let Some(ref wh) = m.r#where {
                            self.collect_identifiers(wh, &mut res);
                        }
                    }
                    ClauseRef::Unwind(u_idx) => {
                        self.collect_identifiers(&self.query.unwinds[*u_idx].expression, &mut res);
                    }
                    ClauseRef::Call(call_idx) => {
                        let sub = &self.query.calls[*call_idx].subquery;
                        for w in &sub.with_clauses {
                            for it in &w.items {
                                self.collect_identifiers(&it.expression, &mut res);
                            }
                            if let Some(ref wh) = w.r#where {
                                self.collect_identifiers(wh, &mut res);
                            }
                        }
                        for m in &sub.matches {
                            if let Some(ref wh) = m.r#where {
                                self.collect_identifiers(wh, &mut res);
                            }
                        }
                        if let Some(ref wh) = sub.r#where {
                            self.collect_identifiers(wh, &mut res);
                        }
                        for it in &sub.return_clause.items {
                            self.collect_identifiers(&it.expression, &mut res);
                        }
                    }
                    ClauseRef::With(w_idx) => {
                        let w = &self.query.with_clauses[*w_idx];
                        for it in &w.items {
                            self.collect_identifiers(&it.expression, &mut res);
                        }
                        if let Some(ref wh) = w.r#where {
                            self.collect_identifiers(wh, &mut res);
                        }
                        for ob in &w.order_by {
                            self.collect_identifiers(&ob.expression, &mut res);
                        }
                    }
                }
            }
        } else {
            for w in self.query.with_clauses.iter().skip(with_index) {
                for it in &w.items {
                    self.collect_identifiers(&it.expression, &mut res);
                }
                if let Some(ref wh) = w.r#where {
                    self.collect_identifiers(wh, &mut res);
                }
                for ob in &w.order_by {
                    self.collect_identifiers(&ob.expression, &mut res);
                }
            }
            for u in &self.query.unwinds {
                self.collect_identifiers(&u.expression, &mut res);
            }
        }
        if let Some(ref wh) = self.query.r#where {
            self.collect_identifiers(wh, &mut res);
        }
        for it in &self.query.return_clause.items {
            self.collect_identifiers(&it.expression, &mut res);
        }
        for ob in &self.query.order_by {
            self.collect_identifiers(&ob.expression, &mut res);
        }
        res
    }

    fn is_reserved_column_alias(&self, alias: &str) -> bool {
        let lower = alias.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "id" | "kind" | "properties" | "from_id" | "to_id" | "rowid"
        ) || lower == self.schema.node_id_col.to_ascii_lowercase()
            || self
                .schema
                .node_external_id_col
                .as_deref()
                .is_some_and(|c| lower == c.to_ascii_lowercase())
            || lower == self.schema.node_kind_col.to_ascii_lowercase()
            || lower == self.schema.node_props_col.to_ascii_lowercase()
            || lower == self.schema.edge_from_col.to_ascii_lowercase()
            || lower == self.schema.edge_to_col.to_ascii_lowercase()
            || lower == self.schema.edge_kind_col.to_ascii_lowercase()
            || lower == self.schema.edge_props_col.to_ascii_lowercase()
            || self
                .schema
                .node_promoted_props
                .values()
                .any(|c| lower == c.to_ascii_lowercase())
            || self
                .schema
                .edge_promoted_props
                .values()
                .any(|c| lower == c.to_ascii_lowercase())
    }

    fn populate_return_group_by(
        &mut self,
        ret: &ReturnClause<'a>,
        group_by_columns: &mut Vec<String>,
    ) {
        if !group_by_columns.is_empty() {
            return;
        }
        let has_agg = ret.items.iter().any(|it| self.has_aggregation(&it.expression));
        if !has_agg {
            return;
        }

        for item in &ret.items {
            if self.has_aggregation(&item.expression) || matches!(item.expression, Expr::Wildcard)
            {
                continue;
            }
            if let Some(kind_col) = self.try_indexable_kind_group_key(&item.expression) {
                group_by_columns.push(kind_col);
            } else if let Some(raw_enum_col) = self.try_raw_enum_group_key(&item.expression) {
                group_by_columns.push(raw_enum_col);
            } else if let Expr::Identifier(ref name) = item.expression {
                if self.declared_nodes.contains(name.as_ref()) {
                    group_by_columns.push(self.get_node_id_sql(name));
                } else if self.declared_rels.contains(name.as_ref()) {
                    let d = self.schema.dialect.name();
                    if d == "clickhouse" || d == "postgres" {
                        group_by_columns.push(format!(
                            "{}.{}",
                            self.escape_var(name),
                            self.schema.edge_from_col
                        ));
                    } else {
                        group_by_columns.push(format!("{}.rowid", self.escape_var(name)));
                    }
                } else if !item.alias.is_empty() && !self.is_reserved_column_alias(&item.alias) {
                    group_by_columns.push(format!("\"{}\"", item.alias));
                } else if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                    group_by_columns.push(expr_sql);
                }
            } else if !item.alias.is_empty() && !self.is_reserved_column_alias(&item.alias) {
                group_by_columns.push(format!("\"{}\"", item.alias));
            } else if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                group_by_columns.push(expr_sql);
            }
        }

        if self.schema.dialect.name() == "postgres" && !self.decomposed_branches.is_empty() {
            let mut seen_roots: FxHashSet<String> = group_by_columns.iter().cloned().collect();
            for branch in &self.decomposed_branches {
                if !branch.root_var.is_empty() && self.declared_nodes.contains(&branch.root_var) {
                    let id_col = self.get_node_id_sql(&branch.root_var);
                    if seen_roots.insert(id_col.clone()) {
                        group_by_columns.push(id_col);
                    }
                }
            }
        }
    }

    /// When a `GROUP BY` key is a bijective decode of an indexed integer `kind` column
    /// (`labels(n)[0]`, `head(labels(n))`, or `type(r)`), returns the raw `kind` column
    /// expression so SQLite can use covering `idx_nodes_kind` / `idx_edges_kind_from_to`.
    fn try_indexable_kind_group_key(&self, expr: &Expr<'_>) -> Option<String> {
        let Expr::FunctionCall { name, args, .. } = expr else {
            return None;
        };
        let lower = name.to_ascii_lowercase();
        if lower == "type" && args.len() == 1 {
            if let Expr::Identifier(ref rel_var) = args[0]
                && self.declared_rels.contains(rel_var.as_ref())
            {
                return Some(format!(
                    "{}.{}",
                    self.escape_var(rel_var),
                    self.schema.edge_kind_col
                ));
            }
            return None;
        }
        let inner_labels = if lower == "item_at" && args.len() == 2 {
            let is_zero = matches!(
                &args[1],
                Expr::Literal(lit)
                    if lit.kind == LiteralKind::Number && lit.is_integer && lit.num_val == 0.0
            );
            if is_zero { Some(&args[0]) } else { None }
        } else if lower == "head" && args.len() == 1 {
            Some(&args[0])
        } else {
            None
        };
        if let Some(Expr::FunctionCall {
            name: inner_name,
            args: inner_args,
            ..
        }) = inner_labels
            && inner_name.eq_ignore_ascii_case("labels")
            && inner_args.len() == 1
            && let Expr::Identifier(ref node_var) = inner_args[0]
            && self.declared_nodes.contains(node_var.as_ref())
        {
            return Some(self.get_node_kind_sql(node_var));
        }
        None
    }

    /// When a `GROUP BY` key is an enum property decoded only for display in `SELECT`
    /// (`ce_enum_decode(...) AS alias`), group by the raw underlying property expression so
    /// SQLite invokes the Rust decode UDF once per distinct group rather than once per row.
    fn try_raw_enum_group_key(&self, expr: &Expr<'_>) -> Option<String> {
        if self.schema.dialect.name() != "sqlite" || self.schema.enum_decode_fn.is_none() {
            return None;
        }
        let Expr::PropertyAccess { variable, property } = expr else {
            return None;
        };
        if !self.is_bound_variable(variable)
            || self.unwind_variables.contains(variable.as_ref())
            || self.with_aliases.contains_key(variable.as_ref())
            || self.var_len_rels.contains(variable.as_ref())
        {
            return None;
        }
        self.resolve_var_property_enum(variable, property)?;
        // `in_return_projection` is false during `populate_return_group_by`, so
        // `visit_property_access` emits the undecoded raw column / `json_extract(...)`.
        Some(self.visit_property_access(variable, property))
    }

    fn format_default_column_alias(expr: &Expr<'_>) -> Option<String> {
        match expr {
            Expr::Identifier(name) => Some(name.to_string()),
            Expr::PropertyAccess { variable, property } => {
                if !variable.is_empty() {
                    Some(format!("{}.{}", variable, property))
                } else {
                    Some(property.to_string())
                }
            }
            Expr::FunctionCall {
                name,
                is_distinct,
                args,
            } => {
                let dist = if *is_distinct { "DISTINCT " } else { "" };
                if args.is_empty() || (args.len() == 1 && matches!(args[0], Expr::Wildcard)) {
                    Some(format!("{}({}*)", name, dist))
                } else {
                    let arg_strs: Vec<String> = args
                        .iter()
                        .map(|a| Self::format_default_column_alias(a).unwrap_or_else(|| "?".to_string()))
                        .collect();
                    Some(format!("{}({}{})", name, dist, arg_strs.join(", ")))
                }
            }
            Expr::ListSlice { list, from, to } => {
                let base = Self::format_default_column_alias(list)?;
                let f = from
                    .as_deref()
                    .and_then(Self::format_default_column_alias)
                    .unwrap_or_default();
                let t = to
                    .as_deref()
                    .and_then(Self::format_default_column_alias)
                    .unwrap_or_default();
                Some(format!("{}[{}..{}]", base, f, t))
            }
            Expr::HasLabel { node, label } => {
                let base = Self::format_default_column_alias(node).unwrap_or_else(|| "expr".to_string());
                Some(format!("{}:{}", base, label))
            }
            Expr::Unary { op, operand } => {
                let inner = Self::format_default_column_alias(operand)?;
                Some(match op {
                    UnaryOp::Not => format!("NOT {}", inner),
                    UnaryOp::Minus => format!("-{}", inner),
                    UnaryOp::Plus => format!("+{}", inner),
                })
            }
            Expr::Parameter(p) => Some(format!("${}", p)),
            Expr::Literal(lit) => Some(match lit.kind {
                LiteralKind::String => format!("'{}'", lit.str_val),
                LiteralKind::Number => {
                    if lit.is_integer {
                        format!("{}", lit.num_val as i64)
                    } else if !lit.raw.is_empty() {
                        lit.raw.to_string()
                    } else {
                        format!("{}", lit.num_val)
                    }
                }
                LiteralKind::Bool => if lit.bool_val { "true" } else { "false" }.to_string(),
                LiteralKind::Null => "null".to_string(),
            }),
            _ => None,
        }
    }

    fn build_select_columns(&mut self, ret: &ReturnClause<'a>) -> Result<Vec<String>> {
        let mut cols = Vec::with_capacity(ret.items.len());
        for item in &ret.items {
            if matches!(item.expression, Expr::Wildcard) {
                cols.push("*".to_string());
                continue;
            }
            self.in_return_projection = true;
            let expr_res = self.visit_expression(&item.expression);
            self.in_return_projection = false;
            let expr_sql = expr_res?;
            let alias: Cow<'_, str> = if !item.alias.is_empty() {
                Cow::Borrowed(item.alias.as_ref())
            } else if let Some(def) = Self::format_default_column_alias(&item.expression) {
                Cow::Owned(def)
            } else {
                Cow::Borrowed("")
            };
            if !alias.is_empty() {
                let mut col = String::with_capacity(expr_sql.len() + alias.len() + 6);
                col.push_str(&expr_sql);
                col.push_str(" AS \"");
                if alias.contains('"') {
                    col.push_str(&alias.replace('"', "\"\""));
                } else {
                    col.push_str(&alias);
                }
                col.push('"');
                cols.push(col);
            } else {
                cols.push(expr_sql);
            }
        }
        Ok(cols)
    }

    fn assemble_query_sql(
        &mut self,
        select_columns: Vec<String>,
        mut where_conditions: Vec<String>,
        group_by_columns: Vec<String>,
        having_conditions: Vec<String>,
    ) -> String {
        let mut seen = FxHashSet::default();
        let mut unique_group = Vec::new();
        for col in group_by_columns {
            if seen.insert(col.clone()) {
                unique_group.push(col);
            }
        }

        let mut effective_order_by = self.query.order_by.clone();
        let mut effective_limit = self.query.limit.clone();
        let mut effective_skip = self.query.skip.clone();
        if self.query.with_clauses.len() == 1 && !self.has_stage_split {
            let last_with = &self.query.with_clauses[0];
            if effective_order_by.is_empty() && !last_with.order_by.is_empty() {
                effective_order_by = last_with.order_by.clone();
            }
            if effective_limit.is_none() && last_with.limit.is_some() {
                effective_limit = last_with.limit.clone();
            }
            if effective_skip.is_none() && last_with.skip.is_some() {
                effective_skip = last_with.skip.clone();
            }
        }

        let mut order_items = Vec::new();
        for item in &effective_order_by {
            if let Ok(expr_sql) = self.visit_expression(&item.expression) {
                let dir = if item.is_desc { "DESC" } else { "ASC" };
                order_items.push(format!("{} {}", expr_sql, dir));
            }
        }

        let mut limit_sql = String::new();
        if let Some(ref lim) = effective_limit {
            if let Ok(l) = self.visit_expression(lim) {
                limit_sql = l;
            }
        } else if effective_skip.is_some() && self.schema.dialect.name() == "sqlite" {
            limit_sql = "-1".to_string();
        }

        let mut offset_sql = String::new();
        if let Some(ref sk) = effective_skip
            && let Ok(s) = self.visit_expression(sk) {
                offset_sql = s;
            }

        let mut from_table = std::mem::take(&mut self.from_table);
        let mut from_alias = std::mem::take(&mut self.from_alias);
        let mut joins = std::mem::take(&mut self.joins);
        if from_table.is_empty() && !joins.is_empty() {
            let first = joins.remove(0);
            from_table = first.table;
            from_alias = first.alias;
            if !first.on.is_empty() {
                where_conditions.insert(0, first.on);
            }
        }

        let model = QueryModel {
            ctes: std::mem::take(&mut self.ctes),
            is_distinct: self.query.return_clause.is_distinct
                || (self.last_with_distinct && !self.has_stage_split),
            columns: select_columns,
            from_table,
            from_alias,
            joins,
            r#where: where_conditions.join(" AND "),
            group_by: unique_group,
            having: having_conditions.join(" AND "),
            order_by: order_items,
            limit: limit_sql,
            offset: offset_sql,
        };

        let base_sql = render_query(&model);
        self.append_unions(base_sql, &self.query.unions)
    }

    fn process_single_unwind(&mut self, u: &UnwindClause<'a>) -> Result<()> {
        let expr_sql = self.visit_expression(&u.expression)?;
        self.with_aliases.remove(u.alias.as_ref());
        self.unwind_variables.insert(u.alias.to_string());
        let esc_alias = self.escape_var(&u.alias).into_owned();
        let is_first = self.from_table.is_empty();
        let (tbl, join_type) = self
            .schema
            .dialect
            .render_unwind(&expr_sql, &esc_alias, is_first);
        if is_first {
            self.from_table = tbl;
            self.from_alias = esc_alias;
        } else {
            self.joins.push(JoinModel {
                join_type: join_type.to_string(),
                table: tbl,
                alias: esc_alias,
                on: String::new(),
            });
        }
        Ok(())
    }

    fn process_unwinds(&mut self, unwinds: &[UnwindClause<'a>]) -> Result<()> {
        for u in unwinds {
            self.process_single_unwind(u)?;
        }
        Ok(())
    }

    fn process_single_call(&mut self, call: &CallClause<'a>) -> Result<()> {
        let mut sub = Compiler::with_options(
            &call.subquery,
            self.initial_params.clone(),
            self.schema.clone(),
        );
        sub.declared_nodes = self.declared_nodes.clone();
        sub.declared_rels = self.declared_rels.clone();
        sub.with_aliases = self.with_aliases.clone();

        let compiled = sub.compile()?;
        for (k, v) in compiled.params {
            self.params.insert(k, v);
        }
        for item in &call.subquery.return_clause.items {
            let alias = if !item.alias.is_empty() {
                item.alias.to_string()
            } else if let Expr::Identifier(ref name) = item.expression {
                name.to_string()
            } else {
                String::new()
            };
            if !alias.is_empty() {
                self.with_aliases
                    .insert(alias, format!("({})", compiled.sql));
            }
        }
        Ok(())
    }

    fn process_calls(&mut self, calls: &[CallClause<'a>]) -> Result<()> {
        for call in calls {
            self.process_single_call(call)?;
        }
        Ok(())
    }

    fn append_unions(&mut self, base_sql: String, unions: &[UnionClause<'a>]) -> String {
        if unions.is_empty() {
            return base_sql;
        }
        let mut out = base_sql;
        for u in unions {
            let mut sub =
                Compiler::with_options(&u.query, self.initial_params.clone(), self.schema.clone());
            if let Ok(compiled) = sub.compile() {
                for (k, v) in compiled.params {
                    self.params.insert(k, v);
                }
                out.push('\n');
                if u.is_all {
                    out.push_str("UNION ALL\n");
                } else {
                    out.push_str("UNION\n");
                }
                out.push_str(&compiled.sql);
            }
        }
        out
    }
}
