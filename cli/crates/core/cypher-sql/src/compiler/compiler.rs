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
    )
}

/// Compiles a Cypher AST into SQL using structured models.
pub struct Compiler<'a> {
    pub(crate) query: &'a Query<'a>,
    pub(crate) schema: SchemaConfig,
    pub(crate) initial_params: BTreeMap<String, Value>,
    pub(crate) params: BTreeMap<String, Value>,
    pub(crate) declared_nodes: FxHashSet<String>,
    pub(crate) declared_rels: FxHashSet<String>,
    pub(crate) var_len_rels: FxHashSet<String>,
    pub(crate) with_aliases: FxHashMap<String, String>,
    pub(crate) unwind_variables: FxHashSet<String>,
    pub(crate) aggregated_aliases: FxHashSet<String>,
    pub(crate) decomposed_branches: Vec<DecomposedBranch>,
    pub(crate) decomposed_var_to_idx: FxHashMap<String, usize>,
    pub(crate) node_id_source: FxHashMap<String, String>,
    pub(crate) node_ext_id_source: FxHashMap<String, String>,
    pub(crate) node_kind_source: FxHashMap<String, String>,
    pub(crate) node_props_source: FxHashMap<String, String>,
    pub(crate) ctes: Vec<String>,
    pub(crate) var_aliases: FxHashMap<String, String>,
    pub(crate) from_table: String,
    pub(crate) from_alias: String,
    pub(crate) joins: Vec<JoinModel>,
    pub(crate) var_index: usize,
    pub(crate) param_index: usize,
    pub(crate) param_slots: FxHashMap<String, usize>,
    pub(crate) param_order: Vec<String>,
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
            var_len_rels: FxHashSet::default(),
            with_aliases: FxHashMap::default(),
            unwind_variables: FxHashSet::default(),
            aggregated_aliases: FxHashSet::default(),
            decomposed_branches: Vec::new(),
            decomposed_var_to_idx: FxHashMap::default(),
            node_id_source: FxHashMap::default(),
            node_ext_id_source: FxHashMap::default(),
            node_kind_source: FxHashMap::default(),
            node_props_source: FxHashMap::default(),
            ctes: Vec::new(),
            var_aliases: FxHashMap::default(),
            from_table: String::new(),
            from_alias: String::new(),
            joins: Vec::new(),
            var_index: 0,
            param_index: 0,
            param_slots: FxHashMap::default(),
            param_order: Vec::new(),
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

        for (k, v) in &self.initial_params {
            self.params.insert(k.clone(), v.clone());
        }

        self.detect_decomposed_optional_matches(self.query);

        let mut where_conditions = Vec::new();
        let mut group_by_columns = Vec::new();
        let mut having_conditions = Vec::new();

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

        if let Some(ref w) = self.query.r#where {
            let w_sql = self.visit_expression(w)?;
            if !w_sql.is_empty() {
                where_conditions.push(w_sql);
            }
        }

        self.populate_return_group_by(&self.query.return_clause, &mut group_by_columns);

        let select_columns = self.build_select_columns(&self.query.return_clause)?;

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

    fn process_match_clause(
        &mut self,
        m: &MatchClause<'a>,
        main_where_conditions: &mut Vec<String>,
    ) -> Result<()> {
        let is_optional = m.is_optional;
        let join_keyword = if is_optional { "LEFT JOIN" } else { "JOIN" };

        let mut optional_where_extra = Vec::new();
        if is_optional {
            if let Some(ref where_expr) = m.r#where {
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
                    match self.visit_expression(conj) {
                        Ok(w_sql) => {
                            if !w_sql.is_empty() {
                                optional_where_extra.push(w_sql);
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
        }

        for path in &m.paths {
            self.process_path_pattern(
                path,
                is_optional,
                join_keyword,
                main_where_conditions,
                &optional_where_extra,
            )?;
        }

        if !is_optional {
            if let Some(ref where_expr) = m.r#where {
                let w_sql = self.visit_expression(where_expr)?;
                if !w_sql.is_empty() {
                    main_where_conditions.push(w_sql);
                }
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

    fn process_path_pattern(
        &mut self,
        path: &PathPattern<'a>,
        is_optional: bool,
        join_keyword: &str,
        main_where_conditions: &mut Vec<String>,
        optional_where_extra: &[String],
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
                    optional_where_extra,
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

        if !self.is_path_anchored(path) {
            self.bind_head_node(
                &path.head,
                &head_var,
                is_optional,
                join_keyword,
                main_where_conditions,
                optional_where_extra,
            );
        } else if self.declared_nodes.contains(head_var.as_ref())
            && (!path.head.labels.is_empty() || !path.head.properties.is_empty())
        {
            self.add_node_filters_to_conditions(&path.head, &head_var, main_where_conditions);
        }

        self.process_path_chain(
            path,
            &head_var,
            is_optional,
            join_keyword,
            main_where_conditions,
            optional_where_extra,
        )
    }

    fn bind_head_node(
        &mut self,
        head_node: &NodePattern<'a>,
        head_var: &str,
        is_optional: bool,
        join_keyword: &str,
        main_where_conditions: &mut Vec<String>,
        optional_where_extra: &[String],
    ) {
        let esc_head = self.escape_var(head_var).into_owned();

        let mut conds = Vec::new();
        self.add_node_filters_to_conditions(head_node, head_var, &mut conds);

        if self.from_table.is_empty() && !is_optional {
            self.from_table = self.schema.nodes_table.to_string();
            self.from_alias = esc_head;
            main_where_conditions.extend(conds);
        } else {
            let mut all_on = conds;
            all_on.extend(optional_where_extra.iter().cloned());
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

        self.declared_nodes.insert(head_var.to_string());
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
        if !self.node_id_source.contains_key(var_name) {
            if let Some(ref ext_col) = self.schema.node_external_id_col {
                if !ext_col.is_empty() {
                    let esc = self.escape_var(var_name);
                    let mut s = String::with_capacity(esc.len() + 1 + ext_col.len());
                    s.push_str(&esc);
                    s.push('.');
                    s.push_str(ext_col);
                    return s;
                }
            }
        }
        self.get_node_id_sql(var_name)
    }

    #[inline]
    pub(crate) fn get_decoded_node_kind_sql(&self, var_name: &str) -> String {
        let raw = self.get_node_kind_sql(var_name);
        if let Some(ref fn_name) = self.schema.node_kind_decode_fn {
            if !fn_name.is_empty() {
                return format!("{}({})", fn_name, raw);
            }
        }
        raw
    }

    #[inline]
    pub(crate) fn get_decoded_edge_kind_sql(&self, escaped_rel: &str) -> String {
        let raw = format!("{}.{}", escaped_rel, self.schema.edge_kind_col);
        if let Some(ref fn_name) = self.schema.edge_kind_decode_fn {
            if !fn_name.is_empty() {
                return format!("{}({})", fn_name, raw);
            }
        }
        raw
    }

    #[inline]
    pub(crate) fn get_rel_endpoint_external_id_sql(&self, escaped_rel: &str, fk_col: &str) -> String {
        if let Some(ref ext_col) = self.schema.node_external_id_col {
            if !ext_col.is_empty() && ext_col != &self.schema.node_id_col {
                return format!(
                    "(SELECT {} FROM {} WHERE {} = {}.{})",
                    ext_col,
                    self.schema.nodes_table,
                    self.schema.node_id_col,
                    escaped_rel,
                    fk_col
                );
            }
        }
        format!("{}.{}", escaped_rel, fk_col)
    }

    pub(crate) fn render_node_properties_sql(&self, var_name: &str) -> String {
        let props_sql = self.get_node_props_sql(var_name);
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
                pairs.push(format!("'{}', {}.{}", sanitize_sql_literal(prop_key), esc, col_name));
            }
            if !pairs.is_empty() {
                return format!(
                    "json_patch(json({}), json_object({}))",
                    props_sql,
                    pairs.join(", ")
                );
            }
        }
        self.render_entity_properties(&props_sql)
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

    fn process_path_chain(
        &mut self,
        path: &PathPattern<'a>,
        head_var: &str,
        is_optional: bool,
        join_keyword: &str,
        main_where_conditions: &mut Vec<String>,
        optional_where_extra: &[String],
    ) -> Result<()> {
        let mut nodes: Vec<&NodePattern<'a>> = Vec::with_capacity(path.chain.len() + 1);
        let mut vars: Vec<String> = Vec::with_capacity(path.chain.len() + 1);
        nodes.push(&path.head);
        vars.push(head_var.to_string());

        for elem in &path.chain {
            nodes.push(&elem.target);
            let t_var = if elem.target.variable.is_empty() {
                self.var_index += 1;
                format!("_n{}", self.var_index)
            } else {
                elem.target.variable.to_string()
            };
            vars.push(t_var);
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
                optional_where_extra,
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
                optional_where_extra,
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
        optional_where_extra: &[String],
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
            return self.process_var_len_step(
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
                optional_where_extra,
                path.is_shortest_path,
                &path.path_variable,
            );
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

            let mut target_extra = Vec::new();
            let target_dot = format!("{}.", esc_target);
            for cond in optional_where_extra {
                if !cond.contains(&target_dot) {
                    rel_on_conds.push(cond.clone());
                } else {
                    target_extra.push(cond.clone());
                }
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
                Direction::Undirected => target_on_conds.push(format!(
                    "{} = CASE WHEN {}.{} = {} THEN {}.{} ELSE {}.{} END",
                    target_id_sql,
                    esc_rel,
                    self.schema.edge_from_col,
                    prev_id_sql,
                    esc_rel,
                    self.schema.edge_to_col,
                    esc_rel,
                    self.schema.edge_from_col
                )),
            }
            self.add_node_filters_to_conditions(target_node, target_var, &mut target_on_conds);
            target_on_conds.extend(target_extra);

            self.joins.push(JoinModel {
                join_type: join_keyword.to_string(),
                table: self.schema.nodes_table.to_string(),
                alias: esc_target,
                on: target_on_conds.join(" AND "),
            });
            self.declared_nodes.insert(target_var.to_string());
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

            let mut prev_extra = Vec::new();
            let prev_dot = format!("{}.", esc_prev);
            for cond in optional_where_extra {
                if !cond.contains(&prev_dot) {
                    rel_on_conds.push(cond.clone());
                } else {
                    prev_extra.push(cond.clone());
                }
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
                Direction::Undirected => prev_on_conds.push(format!(
                    "{} = CASE WHEN {}.{} = {} THEN {}.{} ELSE {}.{} END",
                    prev_id_sql,
                    esc_rel,
                    self.schema.edge_from_col,
                    target_id_sql,
                    esc_rel,
                    self.schema.edge_to_col,
                    esc_rel,
                    self.schema.edge_from_col
                )),
            }
            self.add_node_filters_to_conditions(prev_node, prev_var, &mut prev_on_conds);
            prev_on_conds.extend(prev_extra);

            self.joins.push(JoinModel {
                join_type: join_keyword.to_string(),
                table: self.schema.nodes_table.to_string(),
                alias: esc_prev,
                on: prev_on_conds.join(" AND "),
            });
            self.declared_nodes.insert(prev_var.to_string());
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
            rel_on_conds.extend(optional_where_extra.iter().cloned());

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

        for (k, v) in &rel.properties {
            if let Ok(val_sql) = self.visit_expression(v) {
                let lower_k = k.to_ascii_lowercase();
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
        }
    }

    pub(crate) fn add_node_filters_to_conditions(
        &mut self,
        node: &NodePattern<'a>,
        node_var: &str,
        conditions: &mut Vec<String>,
    ) {
        let id_sql = self.get_node_id_sql(node_var);
        let kind_sql = self.get_node_kind_sql(node_var);
        let n_var = self.escape_var(node_var).into_owned();

        for label in &node.labels {
            if self.node_kind_source.contains_key(node_var) {
                conditions.push(format!("{} = '{}'", kind_sql, sanitize_sql_literal(label)));
            } else {
                conditions.push(self.compile_node_label_predicate(&n_var, label));
            }
        }

        for (k, v) in &node.properties {
            if let Ok(val_sql) = self.visit_expression(v) {
                let lower_k = k.to_ascii_lowercase();
                if lower_k == "id" {
                    let ext_id_sql = self.get_node_external_id_sql(node_var);
                    conditions.push(format!("{} = {}", ext_id_sql, val_sql));
                } else if lower_k == self.schema.node_id_col.to_ascii_lowercase() {
                    conditions.push(format!("{} = {}", id_sql, val_sql));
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
        }
    }

    #[inline]
    pub(crate) fn compile_node_label_predicate(&self, n_var: &str, label: &str) -> String {
        if let Some(ref resolver) = self.schema.label_resolver {
            if let Some(pred) = resolver(n_var, label) {
                return pred;
            }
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
                    if let Some(pw) = prev_with {
                        if pw.is_distinct
                            || !pw.order_by.is_empty()
                            || pw.skip.is_some()
                            || pw.limit.is_some()
                        {
                            is_stage_split = true;
                        }
                    }
                }
            }

            if is_stage_split {
                self.process_stage_split_cte(
                    with_index,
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
                        let expr_sql = self.visit_expression(&item.expression)?;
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
                    self.query.with_clauses.len(),
                    where_conditions,
                    group_by_columns,
                    having_conditions,
                );
            }
        }

        Ok(())
    }

    fn process_stage_split_cte(
        &mut self,
        with_index: usize,
        where_conditions: &mut Vec<String>,
        group_by_columns: &mut Vec<String>,
        having_conditions: &mut Vec<String>,
    ) {
        let stage_name = format!("_stage_{}", self.ctes.len() + 1);
        let remaining_referenced = self.collect_remaining_referenced_identifiers(with_index);
        let mut stage_select_cols = Vec::new();

        let nodes_snapshot: Vec<String> = self.declared_nodes.iter().cloned().collect();
        for node in nodes_snapshot {
            if remaining_referenced.contains(node.as_str()) {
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
            }
        }

        let aliases_snapshot: Vec<(String, String)> = self
            .with_aliases
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (alias, expr_sql) in aliases_snapshot {
            if remaining_referenced.contains(alias.as_str()) {
                let quoted = format!("\"{}\"", alias.replace('"', "\"\""));
                stage_select_cols.push(format!("{} AS {}", expr_sql, quoted));
                self.with_aliases
                    .insert(alias, format!("{}.{}", stage_name, quoted));
            }
        }

        if stage_select_cols.is_empty() {
            stage_select_cols.push("1".to_string());
        }

        let prev_with = if with_index > 0 {
            Some(&self.query.with_clauses[with_index - 1])
        } else {
            None
        };
        let cur_with = self.query.with_clauses.get(with_index);

        let mut stage_group_keys = Vec::new();
        if !(prev_with.is_some_and(|pw| pw.is_distinct) && group_by_columns.is_empty()) {
            if let Some(pw) = prev_with {
                for prev_item in &pw.items {
                    if let Expr::Identifier(ref name) = prev_item.expression {
                        if self.declared_nodes.contains(name.as_ref()) {
                            stage_group_keys.push(format!(
                                "{}.{}",
                                self.escape_var(name),
                                self.schema.node_id_col
                            ));
                        }
                    }
                }
            }
            if stage_group_keys.is_empty() {
                stage_group_keys.extend(group_by_columns.iter().cloned());
            }
        }

        let mut seen_group = FxHashSet::default();
        let mut unique_group = Vec::new();
        for g in stage_group_keys {
            if seen_group.insert(g.clone()) {
                unique_group.push(g);
            }
        }

        let mut order_items = Vec::new();
        if let Some(pw) = prev_with {
            for ob in &pw.order_by {
                if let Ok(s) = self.visit_expression(&ob.expression) {
                    let dir = if ob.is_desc { "DESC" } else { "ASC" };
                    order_items.push(format!("{} {}", s, dir));
                }
            }
        }

        let mut limit_sql = String::new();
        let mut offset_sql = String::new();
        if let Some(pw) = prev_with {
            if pw.limit.is_some() || pw.skip.is_some() {
                if let Some(ref lim) = pw.limit {
                    if let Ok(l) = self.visit_expression(lim) {
                        limit_sql = l;
                    }
                } else {
                    limit_sql = "-1".to_string();
                }
                if let Some(ref sk) = pw.skip {
                    if let Ok(s) = self.visit_expression(sk) {
                        offset_sql = s;
                    }
                }
            }
        }

        let stage_model = QueryModel {
            ctes: Vec::new(),
            is_distinct: prev_with.is_some_and(|pw| pw.is_distinct)
                || cur_with.is_some_and(|cw| cw.is_distinct),
            columns: stage_select_cols,
            from_table: self.from_table.clone(),
            from_alias: self.from_alias.clone(),
            joins: std::mem::take(&mut self.joins),
            r#where: where_conditions.join(" AND "),
            group_by: unique_group,
            having: having_conditions.join(" AND "),
            order_by: order_items,
            limit: limit_sql,
            offset: offset_sql,
        };
        let stage_body = render_query(&stage_model);
        self.ctes
            .push(format!("{} AS (\n{}\n)", stage_name, stage_body));

        self.from_table = stage_name;
        self.from_alias.clear();
        where_conditions.clear();
        group_by_columns.clear();
        having_conditions.clear();
        self.aggregated_aliases.clear();
    }

    fn collect_remaining_referenced_identifiers(&self, with_index: usize) -> FxHashSet<&'a str> {
        let mut res = FxHashSet::default();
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
            || lower == self.schema.node_kind_col.to_ascii_lowercase()
            || lower == self.schema.node_props_col.to_ascii_lowercase()
            || lower == self.schema.edge_from_col.to_ascii_lowercase()
            || lower == self.schema.edge_to_col.to_ascii_lowercase()
            || lower == self.schema.edge_kind_col.to_ascii_lowercase()
            || lower == self.schema.edge_props_col.to_ascii_lowercase()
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
            let expr_sql = self.visit_expression(&item.expression)?;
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
        if self.query.with_clauses.len() == 1 {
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
        if let Some(ref sk) = effective_skip {
            if let Ok(s) = self.visit_expression(sk) {
                offset_sql = s;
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

        let model = QueryModel {
            ctes: std::mem::take(&mut self.ctes),
            is_distinct: self.query.return_clause.is_distinct,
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

    fn process_unwinds(&mut self, unwinds: &[UnwindClause<'a>]) -> Result<()> {
        for u in unwinds {
            self.unwind_variables.insert(u.alias.to_string());
            let expr_sql = self.visit_expression(&u.expression)?;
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
        }
        Ok(())
    }

    fn process_calls(&mut self, calls: &[CallClause<'a>]) -> Result<()> {
        for call in calls {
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
