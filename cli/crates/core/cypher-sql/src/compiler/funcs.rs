use std::borrow::Cow;

use crate::ast::*;
use crate::error::{CypherError, Result};

use super::compiler::Compiler;
use super::expr::try_get_int_literal;

impl<'a> Compiler<'a> {
    pub(crate) fn visit_function_call(
        &mut self,
        name: &str,
        is_distinct: bool,
        args: &[Expr<'a>],
    ) -> Result<String> {
        let distinct_str = if is_distinct { "DISTINCT " } else { "" };

        if let Some(decomposed) = self.try_compile_decomposed_aggregation(name, is_distinct, args) {
            return Ok(decomposed);
        }

        let lower = name.to_ascii_lowercase();

        if let Some(res) = self.compile_graph_function(&lower, name, args) {
            return res;
        }
        if let Some(res) = self.compile_aggregate_function(&lower, name, is_distinct, args, distinct_str) {
            return res;
        }
        if let Some(res) = self.compile_scalar_function(&lower, name, args) {
            return res;
        }

        self.compile_default_function_call(name, args, distinct_str)
    }

    fn compile_graph_function(
        &mut self,
        lower: &str,
        orig_name: &str,
        args: &[Expr<'a>],
    ) -> Option<Result<String>> {
        match lower {
            "id" | "elementid" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "{}() takes exactly 1 argument, got {}",
                        orig_name,
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    return Some(Ok(self.visit_property_access(name, "id")));
                }
                Some(Err(CypherError::Compile(format!(
                    "{}() expects a node or relationship variable",
                    orig_name
                ))))
            }

            "type" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "type() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    if self.declared_rels.contains(name.as_ref()) {
                        return Some(Ok(self.visit_property_access(name, "type")));
                    }
                    if let Some(alias_sql) = self.with_aliases.get(name.as_ref()) {
                        return Some(Ok(format!(
                            "COALESCE({}, {})",
                            self.schema.dialect.json_extract(alias_sql, "type"),
                            self.schema.dialect.json_extract(alias_sql, "kind")
                        )));
                    }
                }
                Some(self.visit_expression(&args[0]).map(|arg_sql| {
                    self.schema.dialect.json_extract(&arg_sql, "type")
                }))
            }

            "startnode" | "start_node" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "{}() takes exactly 1 argument, got {}",
                        orig_name,
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    if self.declared_rels.contains(name.as_ref()) {
                        return Some(Ok(self.visit_property_access(name, "from_id")));
                    }
                    if let Some(alias_sql) = self.with_aliases.get(name.as_ref()) {
                        return Some(Ok(format!(
                            "COALESCE({}, {})",
                            self.schema.dialect.json_extract(alias_sql, "from"),
                            self.schema.dialect.json_extract(alias_sql, "from_id")
                        )));
                    }
                }
                Some(self.visit_expression(&args[0]).map(|arg_sql| {
                    format!(
                        "COALESCE({}, {})",
                        self.schema.dialect.json_extract(&arg_sql, "from"),
                        self.schema.dialect.json_extract(&arg_sql, "from_id")
                    )
                }))
            }

            "endnode" | "end_node" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "{}() takes exactly 1 argument, got {}",
                        orig_name,
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    if self.declared_rels.contains(name.as_ref()) {
                        return Some(Ok(self.visit_property_access(name, "to_id")));
                    }
                    if let Some(alias_sql) = self.with_aliases.get(name.as_ref()) {
                        return Some(Ok(format!(
                            "COALESCE({}, {})",
                            self.schema.dialect.json_extract(alias_sql, "to"),
                            self.schema.dialect.json_extract(alias_sql, "to_id")
                        )));
                    }
                }
                Some(self.visit_expression(&args[0]).map(|arg_sql| {
                    format!(
                        "COALESCE({}, {})",
                        self.schema.dialect.json_extract(&arg_sql, "to"),
                        self.schema.dialect.json_extract(&arg_sql, "to_id")
                    )
                }))
            }

            "properties" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "properties() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    if self.declared_nodes.contains(name.as_ref()) {
                        return Some(Ok(self.render_node_properties_sql(name)));
                    }
                    if self.declared_rels.contains(name.as_ref()) {
                        let props =
                            format!("{}.{}", self.escape_var(name), self.schema.edge_props_col);
                        return Some(Ok(self.render_entity_properties(&props)));
                    }
                    if let Some(alias_sql) = self.with_aliases.get(name.as_ref()) {
                        return Some(Ok(format!(
                            "COALESCE({}, {})",
                            self.schema.dialect.json_extract(alias_sql, "properties"),
                            alias_sql
                        )));
                    }
                }
                Some(
                    self.visit_expression(&args[0])
                        .map(|arg_sql| self.render_entity_properties(&arg_sql)),
                )
            }

            "labels" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "labels() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    if let Some(ref resolver) = self.schema.labels_expr_resolver {
                        let raw_kind = if self.declared_nodes.contains(name.as_ref()) {
                            self.get_node_kind_sql(name)
                        } else {
                            format!("{}.{}", self.escape_var(name), self.schema.node_kind_col)
                        };
                        let props_sql = if self.declared_nodes.contains(name.as_ref()) {
                            self.get_node_props_sql(name)
                        } else {
                            format!("{}.{}", self.escape_var(name), self.schema.node_props_col)
                        };
                        return Some(Ok(resolver(&raw_kind, &props_sql)));
                    }
                    let kind = if self.declared_nodes.contains(name.as_ref()) {
                        self.get_decoded_node_kind_sql(name)
                    } else {
                        format!("{}.{}", self.escape_var(name), self.schema.node_kind_col)
                    };
                    return Some(Ok(self.schema.dialect.array_literal(&[kind])));
                }
                Some(Err(CypherError::Compile(
                    "labels() expects a node variable".to_string(),
                )))
            }

            "exists" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "exists() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Pattern(ref pat) = args[0] {
                    return Some(self.visit_pattern_expr(pat));
                }
                Some(
                    self.visit_expression(&args[0])
                        .map(|arg_sql| format!("({} IS NOT NULL)", arg_sql)),
                )
            }

            "keys" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "keys() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                let target_sql = if let Expr::Identifier(ref name) = args[0] {
                    if self.declared_nodes.contains(name.as_ref()) {
                        Ok(self.get_node_props_sql(name))
                    } else if self.declared_rels.contains(name.as_ref()) {
                        Ok(format!(
                            "{}.{}",
                            self.escape_var(name),
                            self.schema.edge_props_col
                        ))
                    } else {
                        self.visit_expression(&args[0])
                    }
                } else {
                    self.visit_expression(&args[0])
                };
                Some(target_sql.map(|src| match self.schema.dialect.name() {
                    "clickhouse" => format!("JSONExtractKeys({})", src),
                    "postgres" => format!(
                        "(SELECT COALESCE(jsonb_agg(_k), '[]'::jsonb) FROM jsonb_object_keys(({})::jsonb) AS _k)",
                        src
                    ),
                    _ => format!("(SELECT json_group_array(key) FROM json_each({}))", src),
                }))
            }

            "nodes" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "nodes() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    let resolved = self
                        .var_aliases
                        .get(name.as_ref())
                        .map(String::as_str)
                        .unwrap_or(name.as_ref());
                    let v = self.escape_var(name);
                    if self.var_len_rels.contains(name.as_ref())
                        || self.var_len_rels.contains(resolved)
                    {
                        return Some(Ok(self.schema.dialect.array_literal(&[
                            format!("{}.start_id", v),
                            format!("{}.end_id", v),
                        ])));
                    }
                    if self.declared_rels.contains(resolved) {
                        return Some(Ok(self.schema.dialect.array_literal(&[
                            format!("{}.{}", v, self.schema.edge_from_col),
                            format!("{}.{}", v, self.schema.edge_to_col),
                        ])));
                    }
                    return Some(Ok(self.schema.dialect.array_literal(&[
                        format!("{}.start_id", v),
                        format!("{}.end_id", v),
                    ])));
                }
                Some(self.visit_expression(&args[0]))
            }

            "relationships" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "relationships() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    let resolved = self
                        .var_aliases
                        .get(name.as_ref())
                        .map(String::as_str)
                        .unwrap_or(name.as_ref());
                    if self.var_len_rels.contains(name.as_ref())
                        || self.var_len_rels.contains(resolved)
                        || self.declared_rels.contains(resolved)
                    {
                        let item_sql = self.visit_identifier(name);
                        return Some(Ok(self.schema.dialect.array_literal(&[item_sql])));
                    }
                }
                Some(
                    self.visit_expression(&args[0])
                        .map(|s| self.schema.dialect.array_literal(&[s])),
                )
            }

            _ => None,
        }
    }

    fn compile_aggregate_function(
        &mut self,
        lower: &str,
        orig_name: &str,
        is_distinct: bool,
        args: &[Expr<'a>],
        distinct_str: &str,
    ) -> Option<Result<String>> {
        match lower {
            "count" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "count() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if matches!(args[0], Expr::Wildcard) {
                    return Some(Ok(format!("COUNT({}*)", distinct_str)));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    if self.declared_nodes.contains(name.as_ref()) {
                        return Some(Ok(format!(
                            "COUNT({}{})",
                            distinct_str,
                            self.get_node_id_sql(name)
                        )));
                    }
                    if self.declared_rels.contains(name.as_ref()) {
                        let v = self.escape_var(name);
                        if self.var_len_rels.contains(name.as_ref()) {
                            return Some(Ok(format!("COUNT({}{}.depth)", distinct_str, v)));
                        }
                        let d = self.schema.dialect.name();
                        if d == "clickhouse" || d == "postgres" {
                            return Some(Ok(format!(
                                "COUNT({}{}.{})",
                                distinct_str, v, self.schema.edge_from_col
                            )));
                        }
                        return Some(Ok(format!("COUNT({}{}.rowid)", distinct_str, v)));
                    }
                }
                Some(
                    self.visit_expression(&args[0])
                        .map(|arg_sql| format!("COUNT({}{})", distinct_str, arg_sql)),
                )
            }

            "collect" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "collect() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                Some(self.visit_expression(&args[0]).map(|inner_sql| {
                    let filter = format!("{} IS NOT NULL", inner_sql);
                    self.schema
                        .dialect
                        .array_agg(&inner_sql, &filter, is_distinct)
                }))
            }

            "sum" | "avg" | "min" | "max" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "{}() takes exactly 1 argument, got {}",
                        orig_name,
                        args.len()
                    ))));
                }
                let numeric = lower == "sum" || lower == "avg";
                Some(
                    self.visit_expression_contextual(&args[0], numeric)
                        .map(|arg_sql| format!("{}({}{})", orig_name, distinct_str, arg_sql)),
                )
            }

            _ => None,
        }
    }

    fn compile_scalar_function(
        &mut self,
        lower: &str,
        orig_name: &str,
        args: &[Expr<'a>],
    ) -> Option<Result<String>> {
        match lower {
            "coalesce" => {
                let mut compiled = Vec::with_capacity(args.len());
                for arg in args {
                    match self.visit_expression(arg) {
                        Ok(s) => compiled.push(s),
                        Err(e) => return Some(Err(e)),
                    }
                }
                Some(Ok(format!("COALESCE({})", compiled.join(", "))))
            }

            "tolower" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "toLower() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                Some(
                    self.visit_expression(&args[0])
                        .map(|s| format!("lower({})", s)),
                )
            }

            "toupper" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "toUpper() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                Some(
                    self.visit_expression(&args[0])
                        .map(|s| format!("upper({})", s)),
                )
            }

            "tostring" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "toString() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                Some(self.visit_expression(&args[0]).map(|s| {
                    if self.schema.dialect.name() == "clickhouse" {
                        format!("toString({})", s)
                    } else {
                        format!("CAST({} AS TEXT)", s)
                    }
                }))
            }

            "tointeger" | "toint" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "{}() takes exactly 1 argument, got {}",
                        orig_name,
                        args.len()
                    ))));
                }
                Some(self.visit_expression_contextual(&args[0], true).map(|s| {
                    if self.schema.dialect.name() == "clickhouse" {
                        format!("toInt64OrZero({})", s)
                    } else {
                        format!("CAST({} AS INTEGER)", s)
                    }
                }))
            }

            "tofloat" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "toFloat() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                Some(self.visit_expression_contextual(&args[0], true).map(|s| {
                    if self.schema.dialect.name() == "clickhouse" {
                        format!("toFloat64OrZero({})", s)
                    } else {
                        format!("CAST({} AS REAL)", s)
                    }
                }))
            }

            "toboolean" | "tobool" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "{}() takes exactly 1 argument, got {}",
                        orig_name,
                        args.len()
                    ))));
                }
                Some(self.visit_expression(&args[0]).map(|s| {
                    match self.schema.dialect.name() {
                        "clickhouse" => format!(
                            "(CASE WHEN lower(toString({s})) IN ('true', '1') THEN 1 WHEN lower(toString({s})) IN ('false', '0') THEN 0 ELSE NULL END)"
                        ),
                        "postgres" => format!(
                            "(CASE WHEN lower(CAST({s} AS TEXT)) IN ('true', '1') THEN TRUE WHEN lower(CAST({s} AS TEXT)) IN ('false', '0') THEN FALSE ELSE NULL END)"
                        ),
                        _ => format!(
                            "(CASE WHEN lower(CAST({s} AS TEXT)) IN ('true', '1') THEN 1 WHEN lower(CAST({s} AS TEXT)) IN ('false', '0') THEN 0 ELSE NULL END)"
                        ),
                    }
                }))
            }

            "substring" => {
                if args.len() < 2 || args.len() > 3 {
                    return Some(Err(CypherError::Compile(format!(
                        "substring() takes 2 or 3 arguments, got {}",
                        args.len()
                    ))));
                }
                let s_sql = match self.visit_expression(&args[0]) {
                    Ok(v) => v,
                    Err(e) => return Some(Err(e)),
                };
                let start_sql = match self.visit_expression_contextual(&args[1], true) {
                    Ok(v) => v,
                    Err(e) => return Some(Err(e)),
                };
                if args.len() == 3 {
                    let len_sql = match self.visit_expression_contextual(&args[2], true) {
                        Ok(v) => v,
                        Err(e) => return Some(Err(e)),
                    };
                    Some(Ok(match self.schema.dialect.name() {
                        "clickhouse" => {
                            format!("substringUTF8({}, ({}) + 1, {})", s_sql, start_sql, len_sql)
                        }
                        "postgres" => {
                            format!("substring({} FROM ({}) + 1 FOR {})", s_sql, start_sql, len_sql)
                        }
                        _ => format!("substr({}, ({}) + 1, {})", s_sql, start_sql, len_sql),
                    }))
                } else {
                    Some(Ok(match self.schema.dialect.name() {
                        "clickhouse" => format!("substringUTF8({}, ({}) + 1)", s_sql, start_sql),
                        "postgres" => format!("substring({} FROM ({}) + 1)", s_sql, start_sql),
                        _ => format!("substr({}, ({}) + 1)", s_sql, start_sql),
                    }))
                }
            }

            "left" => {
                if args.len() != 2 {
                    return Some(Err(CypherError::Compile(format!(
                        "left() takes exactly 2 arguments, got {}",
                        args.len()
                    ))));
                }
                let s_sql = match self.visit_expression(&args[0]) {
                    Ok(v) => v,
                    Err(e) => return Some(Err(e)),
                };
                let n_sql = match self.visit_expression_contextual(&args[1], true) {
                    Ok(v) => v,
                    Err(e) => return Some(Err(e)),
                };
                Some(Ok(match self.schema.dialect.name() {
                    "clickhouse" => format!("substringUTF8({}, 1, {})", s_sql, n_sql),
                    "postgres" => format!("left({}, {})", s_sql, n_sql),
                    _ => format!("substr({}, 1, {})", s_sql, n_sql),
                }))
            }

            "right" => {
                if args.len() != 2 {
                    return Some(Err(CypherError::Compile(format!(
                        "right() takes exactly 2 arguments, got {}",
                        args.len()
                    ))));
                }
                let s_sql = match self.visit_expression(&args[0]) {
                    Ok(v) => v,
                    Err(e) => return Some(Err(e)),
                };
                let n_sql = match self.visit_expression_contextual(&args[1], true) {
                    Ok(v) => v,
                    Err(e) => return Some(Err(e)),
                };
                Some(Ok(match self.schema.dialect.name() {
                    "clickhouse" => format!("rightUTF8({}, {})", s_sql, n_sql),
                    "postgres" => format!("right({}, {})", s_sql, n_sql),
                    _ => format!(
                        "(CASE WHEN ({s}) IS NULL OR ({n}) IS NULL THEN NULL WHEN ({n}) <= 0 THEN '' ELSE substr({s}, -({n})) END)",
                        s = s_sql,
                        n = n_sql
                    ),
                }))
            }

            "length" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "length() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    let v = self.escape_var(name);
                    if self.var_len_rels.contains(name.as_ref())
                        || self.var_len_rels.contains(v.as_ref())
                        || self.declared_rels.contains(name.as_ref())
                        || self.var_aliases.contains_key(name.as_ref())
                    {
                        return Some(Ok(format!("{}.depth", v)));
                    }
                }
                Some(
                    self.visit_expression(&args[0])
                        .map(|s| format!("length({})", s)),
                )
            }

            "size" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "size() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Identifier(ref name) = args[0] {
                    let v = self.escape_var(name);
                    if self.var_len_rels.contains(name.as_ref())
                        || self.var_len_rels.contains(v.as_ref())
                    {
                        return Some(Ok(format!("{}.depth", v)));
                    }
                }
                Some(
                    self.visit_expression(&args[0])
                        .map(|s| self.schema.dialect.array_length(&s)),
                )
            }

            "item_at" => {
                if args.len() != 2 {
                    return Some(Err(CypherError::Compile(format!(
                        "item_at() takes exactly 2 arguments, got {}",
                        args.len()
                    ))));
                }
                if let Expr::Literal(ref lit) = args[1]
                    && lit.kind == LiteralKind::String {
                        let prop_name = &lit.str_val;
                        if let Expr::FunctionCall {
                            name: ref inner_name,
                            args: ref inner_args,
                            ..
                        } = args[0]
                            && inner_args.len() == 1 {
                                let inner_lower = inner_name.to_ascii_lowercase();
                                if matches!(
                                    inner_lower.as_str(),
                                    "startnode" | "start_node" | "endnode" | "end_node"
                                )
                                    && let Expr::Identifier(ref rel_id) = inner_args[0]
                                        && self.declared_rels.contains(rel_id.as_ref()) {
                                            let col_name = if inner_lower == "endnode"
                                                || inner_lower == "end_node"
                                            {
                                                &self.schema.edge_to_col
                                            } else {
                                                &self.schema.edge_from_col
                                            };
                                            let node_id_expr =
                                                format!("{}.{}", self.escape_var(rel_id), col_name);
                                            let lp = prop_name.to_ascii_lowercase();
                                            if lp == "id"
                                                || lp == self.schema.node_id_col.to_ascii_lowercase()
                                            {
                                                return Some(Ok(node_id_expr));
                                            }
                                            if lp == "kind"
                                                || lp == "label"
                                                || lp
                                                    == self
                                                        .schema
                                                        .node_kind_col
                                                        .to_ascii_lowercase()
                                            {
                                                return Some(Ok(format!(
                                                    "(SELECT _sn.{} FROM {} _sn WHERE _sn.{} = {})",
                                                    self.schema.node_kind_col,
                                                    self.schema.nodes_table,
                                                    self.schema.node_id_col,
                                                    node_id_expr
                                                )));
                                            }
                                            if lp == "properties"
                                                || lp
                                                    == self
                                                        .schema
                                                        .node_props_col
                                                        .to_ascii_lowercase()
                                            {
                                                return Some(Ok(format!(
                                                    "(SELECT _sn.{} FROM {} _sn WHERE _sn.{} = {})",
                                                    self.schema.node_props_col,
                                                    self.schema.nodes_table,
                                                    self.schema.node_id_col,
                                                    node_id_expr
                                                )));
                                            }
                                            let prop_expr = if let Some(ref resolver) =
                                                self.schema.node_prop_resolver
                                                && let Some(expr) = resolver("_sn", prop_name.as_ref())
                                            {
                                                expr
                                            } else if let Some(col) =
                                                self.schema.node_promoted_props.get(prop_name.as_ref())
                                            {
                                                format!("_sn.{}", col)
                                            } else {
                                                self.schema.dialect.json_extract(
                                                    &format!("_sn.{}", self.schema.node_props_col),
                                                    prop_name,
                                                )
                                            };
                                            return Some(Ok(format!(
                                                "(SELECT {} FROM {} _sn WHERE _sn.{} = {})",
                                                prop_expr,
                                                self.schema.nodes_table,
                                                self.schema.node_id_col,
                                                node_id_expr
                                            )));
                                        }
                            }
                        if let Expr::Identifier(ref var_id) = args[0]
                            && (self.declared_nodes.contains(var_id.as_ref())
                                || self.declared_rels.contains(var_id.as_ref()))
                            {
                                return Some(Ok(self.visit_property_access(var_id, prop_name)));
                            }
                        return Some(self.visit_expression(&args[0]).map(|container_sql| {
                            self.schema.dialect.json_extract(&container_sql, prop_name)
                        }));
                    }

                // Fast path: `labels(n)[0]` is always the primary decoded node kind
                // (avoids `json_array` / `json_extract` and touching `n.properties`).
                if try_get_int_literal(&args[1]) == Some(0)
                    && let Expr::FunctionCall {
                        name: ref inner_name,
                        args: ref inner_args,
                        ..
                    } = args[0]
                    && inner_name.eq_ignore_ascii_case("labels")
                    && inner_args.len() == 1
                    && let Expr::Identifier(ref node_var) = inner_args[0]
                    && self.declared_nodes.contains(node_var.as_ref())
                {
                    return Some(Ok(self.get_decoded_node_kind_sql(node_var)));
                }

                let container_sql = match self.visit_expression(&args[0]) {
                    Ok(s) => s,
                    Err(e) => return Some(Err(e)),
                };
                let dialect = self.schema.dialect.name();
                if dialect == "clickhouse" {
                    return Some(self.visit_expression(&args[1]).map(|idx_sql| {
                        format!("arrayElement({}, ({}) + 1)", container_sql, idx_sql)
                    }));
                }
                if dialect == "postgres" {
                    return Some(self.visit_expression(&args[1]).map(|idx_sql| {
                        format!("(({})::jsonb->>CAST({} AS INTEGER))", container_sql, idx_sql)
                    }));
                }
                if let Some(idx_int) = try_get_int_literal(&args[1]) {
                    if idx_int < 0 {
                        return Some(Ok(format!(
                            "json_extract({}, '$[#{}]')",
                            container_sql, idx_int
                        )));
                    }
                    return Some(Ok(format!(
                        "json_extract({}, '$[{}]')",
                        container_sql, idx_int
                    )));
                }
                Some(self.visit_expression(&args[1]).map(|idx_sql| {
                    format!("json_extract({}, '$[' || ({}) || ']')", container_sql, idx_sql)
                }))
            }

            "head" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "head() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                if let Expr::FunctionCall {
                    name: ref inner_name,
                    args: ref inner_args,
                    ..
                } = args[0]
                    && inner_name.eq_ignore_ascii_case("labels")
                    && inner_args.len() == 1
                    && let Expr::Identifier(ref node_var) = inner_args[0]
                    && self.declared_nodes.contains(node_var.as_ref())
                {
                    return Some(Ok(self.get_decoded_node_kind_sql(node_var)));
                }
                Some(self.visit_expression(&args[0]).map(|list_sql| {
                    match self.schema.dialect.name() {
                        "clickhouse" => format!("arrayElement({}, 1)", list_sql),
                        "postgres" => format!("(({})::jsonb->>0)", list_sql),
                        _ => format!("json_extract({}, '$[0]')", list_sql),
                    }
                }))
            }

            "last" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "last() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                Some(self.visit_expression(&args[0]).map(|list_sql| {
                    match self.schema.dialect.name() {
                        "clickhouse" => format!("arrayElement({}, -1)", list_sql),
                        "postgres" => format!("(({})::jsonb->>-1)", list_sql),
                        _ => format!("json_extract({}, '$[#-1]')", list_sql),
                    }
                }))
            }

            "tail" => {
                if args.len() != 1 {
                    return Some(Err(CypherError::Compile(format!(
                        "tail() takes exactly 1 argument, got {}",
                        args.len()
                    ))));
                }
                let one = Expr::Literal(LiteralExpr {
                    kind: LiteralKind::Number,
                    raw: Cow::Borrowed("1"),
                    str_val: Cow::Borrowed(""),
                    num_val: 1.0,
                    is_integer: true,
                    bool_val: false,
                });
                Some(self.visit_list_slice(&args[0], Some(&one), None))
            }

            _ => None,
        }
    }

    fn compile_default_function_call(
        &mut self,
        name: &str,
        args: &[Expr<'a>],
        distinct_str: &str,
    ) -> Result<String> {
        let mut arg_strings = Vec::with_capacity(args.len());
        for arg in args {
            arg_strings.push(self.visit_expression(arg)?);
        }
        Ok(format!(
            "{}({}{})",
            name,
            distinct_str,
            arg_strings.join(", ")
        ))
    }

    pub(crate) fn render_entity_properties(&self, expr: &str) -> String {
        if self.schema.dialect.name() == "sqlite" {
            format!("json({})", expr)
        } else {
            expr.to_string()
        }
    }
}
