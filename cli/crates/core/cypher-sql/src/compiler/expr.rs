use std::borrow::Cow;

use rustc_hash::FxHashSet;

use crate::ast::*;
use crate::error::{CypherError, Result};

use super::compiler::Compiler;
use super::dialect::KeyValuePair;
use super::schema::{EnumSchema, PropertyDefault};
use super::templates::{
    render_count_subquery, render_exists_subquery, ListCompModel, QuantifierModel, SubqueryModel,
};
use super::validation::sanitize_sql_literal;

pub(crate) fn try_get_int_literal(expr: &Expr<'_>) -> Option<i64> {
    match expr {
        Expr::Literal(lit) if lit.kind == LiteralKind::Number && lit.is_integer => {
            Some(lit.num_val as i64)
        }
        Expr::Unary {
            op: UnaryOp::Minus,
            operand,
        } => match operand.as_ref() {
            Expr::Literal(lit) if lit.kind == LiteralKind::Number && lit.is_integer => {
                Some(-(lit.num_val as i64))
            }
            _ => None,
        },
        _ => None,
    }
}

fn escape_like_pattern(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '%' => out.push_str("\\%"),
            '_' => out.push_str("\\_"),
            other => out.push(other),
        }
    }
    out
}

fn format_enum_in_predicate(
    lhs_sql: &str,
    codes: &[i64],
    strs: &[String],
    negated: bool,
    is_to_lower: bool,
) -> String {
    if is_to_lower {
        let mut items: Vec<String> = Vec::with_capacity(codes.len() + strs.len());
        for c in codes {
            items.push(format!("'{c}'"));
        }
        for s in strs {
            let low = format!("'{}'", sanitize_sql_literal(&s.to_ascii_lowercase()));
            if !items.contains(&low) {
                items.push(low);
            }
        }
        if negated {
            format!("(LOWER({lhs_sql}) NOT IN ({}))", items.join(", "))
        } else {
            format!("(LOWER({lhs_sql}) IN ({}))", items.join(", "))
        }
    } else {
        let mut items: Vec<String> = Vec::with_capacity(codes.len() + strs.len());
        for c in codes {
            items.push(c.to_string());
        }
        for s in strs {
            let lit = format!("'{}'", sanitize_sql_literal(s));
            if !items.contains(&lit) {
                items.push(lit);
            }
        }
        if negated {
            format!("({lhs_sql} NOT IN ({}))", items.join(", "))
        } else {
            format!("({lhs_sql} IN ({}))", items.join(", "))
        }
    }
}

impl<'a> Compiler<'a> {
    pub(crate) fn visit_expression(&mut self, expr: &Expr<'a>) -> Result<String> {
        if let Some(lifted) = self.lifted_agg_ptrs.get(&(expr as *const Expr<'_> as usize)) {
            return Ok(lifted.clone());
        }
        match expr {
            Expr::Identifier(name) => Ok(self.visit_identifier(name)),
            Expr::PropertyAccess { variable, property } => {
                if let Some(res) = self.try_resolve_enum_constant(variable, property) {
                    let (_, code, _) = res?;
                    return Ok(code.to_string());
                }
                Ok(self.visit_property_access(variable, property))
            }
            Expr::Literal(lit) => Ok(self.visit_literal(lit)),
            Expr::Parameter(name) => {
                let idx = if let Some(&i) = self.param_slots.get(name.as_ref()) {
                    i
                } else {
                    self.param_index += 1;
                    let i = self.param_index;
                    self.param_slots.insert(name.to_string(), i);
                    self.param_order.push(name.to_string());
                    i
                };
                Ok(self.schema.dialect.param_placeholder(name, idx))
            }
            Expr::Binary { left, op, right } => self.visit_binary(left, *op, right),
            Expr::Unary { op, operand } => self.visit_unary(*op, operand),
            Expr::FunctionCall {
                name,
                is_distinct,
                args,
            } => self.visit_function_call(name, *is_distinct, args),
            Expr::List(items) => self.visit_list(items),
            Expr::Map(entries) => self.visit_map(entries),
            Expr::Wildcard => Ok("*".to_string()),
            Expr::Pattern(path) => self.visit_pattern_expr(path),
            Expr::PatternComprehension {
                path,
                filter,
                projection,
            } => self.visit_pattern_comprehension(path, filter.as_deref(), projection),
            Expr::ListPredicate {
                quantifier,
                variable,
                list,
                predicate,
            } => self.visit_list_predicate(quantifier, variable, list, predicate),
            Expr::ListComprehension {
                variable,
                list,
                filter,
                projection,
            } => self.visit_list_comprehension(
                variable,
                list,
                filter.as_deref(),
                projection.as_deref(),
            ),
            Expr::Case {
                test,
                when_branches,
                else_expr,
            } => self.visit_case(test.as_deref(), when_branches, else_expr.as_deref()),
            Expr::HasLabel { node, label } => self.visit_has_label(node, label),
            Expr::MapProjection { base, elements } => self.visit_map_projection(base, elements),
            Expr::Reduce {
                initial,
                list,
                ..
            } => self.visit_reduce(initial, list),
            Expr::ListSlice { list, from, to } => {
                self.visit_list_slice(list, from.as_deref(), to.as_deref())
            }
            Expr::ExistsSubquery {
                matches,
                r#where,
                full_query,
            } => self.compile_correlated_subquery(
                full_query.as_deref(),
                matches,
                r#where.as_deref(),
                true,
            ),
            Expr::CountSubquery {
                matches,
                r#where,
                full_query,
            } => self.compile_correlated_subquery(
                full_query.as_deref(),
                matches,
                r#where.as_deref(),
                false,
            ),
        }
    }

    pub(crate) fn visit_identifier(&self, name: &str) -> String {
        if let Some(alias_sql) = self.with_aliases.get(name) {
            return alias_sql.clone();
        }
        let resolved = self
            .var_aliases
            .get(name)
            .map(String::as_str)
            .unwrap_or(name);
        let escaped = self.escape_var(name);
        if self.unwind_variables.contains(name) {
            if self.schema.dialect.name() == "clickhouse" {
                return escaped.into_owned();
            }
            return format!("{}.value", escaped);
        }
        if self.declared_nodes.contains(name) {
            return self.schema.dialect.json_object(&[
                KeyValuePair {
                    key: "id".to_string(),
                    value: self.get_node_external_id_sql(name),
                },
                KeyValuePair {
                    key: "kind".to_string(),
                    value: self.get_decoded_node_kind_sql(name),
                },
                KeyValuePair {
                    key: "properties".to_string(),
                    value: self.render_node_properties_sql(name),
                },
            ]);
        }
        if self.var_len_rels.contains(name) || self.var_len_rels.contains(resolved) {
            return self.schema.dialect.json_object(&[
                KeyValuePair {
                    key: "from".to_string(),
                    value: format!("{}.start_id", escaped),
                },
                KeyValuePair {
                    key: "to".to_string(),
                    value: format!("{}.end_id", escaped),
                },
                KeyValuePair {
                    key: "depth".to_string(),
                    value: format!("{}.depth", escaped),
                },
            ]);
        }
        if self.declared_rels.contains(name) || self.declared_rels.contains(resolved) {
            let props = self
                .rel_props_source
                .get(name)
                .or_else(|| self.rel_props_source.get(resolved))
                .cloned()
                .unwrap_or_else(|| format!("{}.{}", escaped, self.schema.edge_props_col));
            return self.schema.dialect.json_object(&[
                KeyValuePair {
                    key: "type".to_string(),
                    value: self.get_decoded_edge_kind_sql(&escaped),
                },
                KeyValuePair {
                    key: "from".to_string(),
                    value: self.get_rel_endpoint_external_id_sql(&escaped, &self.schema.edge_from_col),
                },
                KeyValuePair {
                    key: "to".to_string(),
                    value: self.get_rel_endpoint_external_id_sql(&escaped, &self.schema.edge_to_col),
                },
                KeyValuePair {
                    key: "properties".to_string(),
                    value: self.render_edge_properties_sql(name, &escaped, &props),
                },
            ]);
        }
        escaped.into_owned()
    }

    pub(crate) fn node_prop_sql(&self, node_var: &str, prop_name: &str, numeric: bool) -> String {
        if !self.node_props_source.contains_key(node_var) {
            if let Some(ref resolver) = self.schema.node_prop_resolver
                && let Some(expr) = resolver(&self.escape_var(node_var), prop_name)
            {
                return expr;
            }
            if !self.schema.node_promoted_props.is_empty()
                && let Some(col) = self.schema.node_promoted_props.get(prop_name)
                && !col.is_empty()
            {
                return format!("{}.{}", self.escape_var(node_var), col);
            }
        }
        let props_sql = self.get_node_props_sql(node_var);
        let raw = if numeric {
            self.schema.dialect.json_extract_number(&props_sql, prop_name)
        } else {
            self.schema.dialect.json_extract(&props_sql, prop_name)
        };
        self.wrap_property_default(node_var, prop_name, &props_sql, raw)
    }

    pub(crate) fn edge_prop_sql(&self, edge_alias: &str, prop_name: &str, numeric: bool) -> String {
        self.edge_prop_sql_for_var(edge_alias, edge_alias, prop_name, numeric)
    }

    fn edge_prop_sql_for_var(
        &self,
        edge_var: &str,
        edge_alias: &str,
        prop_name: &str,
        numeric: bool,
    ) -> String {
        if let Some(src) = self.rel_props_source.get(edge_var) {
            let raw = if numeric {
                self.schema.dialect.json_extract_number(src, prop_name)
            } else {
                self.schema.dialect.json_extract(src, prop_name)
            };
            return self.wrap_property_default(edge_var, prop_name, src, raw);
        }
        if !self.schema.edge_promoted_props.is_empty()
            && let Some(col) = self.schema.edge_promoted_props.get(prop_name)
            && !col.is_empty()
        {
            return format!("{}.{}", edge_alias, col);
        }
        let props_sql = format!("{}.{}", edge_alias, self.schema.edge_props_col);
        let raw = if numeric {
            self.schema.dialect.json_extract_number(&props_sql, prop_name)
        } else {
            self.schema.dialect.json_extract(&props_sql, prop_name)
        };
        self.wrap_property_default(edge_var, prop_name, &props_sql, raw)
    }

    pub(crate) fn visit_property_access(&self, variable: &str, property: &str) -> String {
        self.visit_property_access_typed(variable, property, false)
    }

    fn visit_property_access_typed(&self, variable: &str, prop_name: &str, numeric: bool) -> String {
        let v = self.escape_var(variable);
        let extract = |col: &str, prop: &str| {
            if numeric {
                self.schema.dialect.json_extract_number(col, prop)
            } else {
                self.schema.dialect.json_extract(col, prop)
            }
        };

        if self.unwind_variables.contains(variable) {
            let val_col = if self.schema.dialect.name() == "clickhouse" {
                v.into_owned()
            } else {
                format!("{}.value", v)
            };
            if prop_name.eq_ignore_ascii_case("id") {
                return format!(
                    "COALESCE({}, {})",
                    self.schema.dialect.json_extract(&val_col, "id"),
                    val_col
                );
            }
            if prop_name.eq_ignore_ascii_case("kind") {
                return format!(
                    "COALESCE({}, {})",
                    self.schema.dialect.json_extract(&val_col, "kind"),
                    val_col
                );
            }
            let props_nested = self.schema.dialect.json_extract(&val_col, "properties");
            return format!(
                "COALESCE({}, {})",
                extract(&props_nested, prop_name),
                extract(&val_col, prop_name)
            );
        }

        if let Some(with_sql) = self.with_aliases.get(variable) {
            let props_nested = self.schema.dialect.json_extract(with_sql, "properties");
            return format!(
                "COALESCE({}, {})",
                extract(&props_nested, prop_name),
                extract(with_sql, prop_name)
            );
        }

        if self.var_len_rels.contains(variable) {
            return match prop_name.to_ascii_lowercase().as_str() {
                "from" | "from_id" | "start_id" => format!("{}.start_id", v),
                "to" | "to_id" | "end_id" => format!("{}.end_id", v),
                _ => format!("{}.depth", v),
            };
        }

        if self.declared_rels.contains(variable) {
            return match prop_name.to_ascii_lowercase().as_str() {
                "id" => {
                    if let Some(src) = self.rel_id_source.get(variable) {
                        return src.clone();
                    }
                    let d = self.schema.dialect.name();
                    if d == "postgres" || d == "clickhouse" {
                        format!(
                            "{}.{} || ':' || {}.{} || ':' || {}.{}",
                            v,
                            self.schema.edge_from_col,
                            v,
                            self.schema.edge_kind_col,
                            v,
                            self.schema.edge_to_col
                        )
                    } else {
                        format!("{}.rowid", v)
                    }
                }
                "kind" | "type" => self.get_decoded_edge_kind_sql(&v),
                "from" | "from_id" => {
                    self.get_rel_endpoint_external_id_sql(&v, &self.schema.edge_from_col)
                }
                "to" | "to_id" => {
                    self.get_rel_endpoint_external_id_sql(&v, &self.schema.edge_to_col)
                }
                "properties" => {
                    if let Some(src) = self.rel_props_source.get(variable) {
                        self.render_edge_properties_sql(variable, &v, src)
                    } else {
                        let p = format!("{}.{}", v, self.schema.edge_props_col);
                        self.render_edge_properties_sql(variable, &v, &p)
                    }
                }
                _ => {
                    let raw = self.edge_prop_sql_for_var(variable, &v, prop_name, numeric);
                    if self.in_return_projection
                        && !numeric
                        && self.schema.dialect.name() == "sqlite"
                        && let Some(ref decode_fn) = self.schema.enum_decode_fn
                        && let Some(es) = self.resolve_var_property_enum(variable, prop_name)
                    {
                        format!(
                            "{}('{}', {})",
                            decode_fn,
                            sanitize_sql_literal(es.name.as_ref()),
                            raw
                        )
                    } else {
                        raw
                    }
                }
            };
        }

        match prop_name.to_ascii_lowercase().as_str() {
            "id" => self.get_node_external_id_sql(variable),
            "kind" => {
                let props_sql = self.get_node_props_sql(variable);
                let kind_sql = self.get_decoded_node_kind_sql(variable);
                let raw_json_kind = self.schema.dialect.json_extract(&props_sql, "kind");
                let prop_kind = if self.in_return_projection
                    && !numeric
                    && self.schema.dialect.name() == "sqlite"
                {
                    if let Some(ref decode_fn) = self.schema.enum_decode_fn
                        && let Some(es) = self.resolve_var_property_enum(variable, "kind")
                    {
                        format!(
                            "{}('{}', {})",
                            decode_fn,
                            sanitize_sql_literal(es.name.as_ref()),
                            raw_json_kind
                        )
                    } else if let Some(ref prop_decode_fn) = self.schema.node_prop_decode_fn {
                        format!(
                            "{}({}, 'kind', {})",
                            prop_decode_fn,
                            self.get_node_kind_sql(variable),
                            raw_json_kind
                        )
                    } else {
                        raw_json_kind
                    }
                } else {
                    raw_json_kind
                };
                format!("COALESCE({}, {})", prop_kind, kind_sql)
            }
            "properties" => self.render_node_properties_sql(variable),
            _ => {
                let raw = self.node_prop_sql(variable, prop_name, numeric);
                if self.in_return_projection
                    && !numeric
                    && self.schema.dialect.name() == "sqlite"
                    && let Some(ref decode_fn) = self.schema.enum_decode_fn
                    && let Some(es) = self.resolve_var_property_enum(variable, prop_name)
                {
                    format!(
                        "{}('{}', {})",
                        decode_fn,
                        sanitize_sql_literal(es.name.as_ref()),
                        raw
                    )
                } else {
                    raw
                }
            }
        }
    }

    #[inline]
    pub(crate) fn is_bound_variable(&self, name: &str) -> bool {
        self.declared_nodes.contains(name)
            || self.declared_rels.contains(name)
            || self.var_len_rels.contains(name)
            || self.with_aliases.contains_key(name)
            || self.unwind_variables.contains(name)
            || self.node_labels.contains_key(name)
            || self.rel_types.contains_key(name)
            || self.var_aliases.contains_key(name)
    }

    pub(crate) fn resolve_var_property_enum(
        &self,
        variable: &str,
        prop_name: &str,
    ) -> Option<&EnumSchema> {
        if self.schema.property_enums.is_empty() {
            return None;
        }
        let resolved = self
            .var_aliases
            .get(variable)
            .map(String::as_str)
            .unwrap_or(variable);
        let empty: &[String] = &[];
        let labels = if self.declared_rels.contains(variable)
            || self.declared_rels.contains(resolved)
        {
            self.rel_types
                .get(variable)
                .or_else(|| self.rel_types.get(resolved))
                .map(Vec::as_slice)
                .unwrap_or(empty)
        } else {
            self.node_labels
                .get(variable)
                .or_else(|| self.node_labels.get(resolved))
                .map(Vec::as_slice)
                .unwrap_or(empty)
        };
        self.schema.find_property_enum(labels, prop_name)
    }

    pub(crate) fn resolve_var_property_default(
        &self,
        variable: &str,
        prop_name: &str,
    ) -> Option<&PropertyDefault> {
        if self.schema.property_defaults.is_empty() {
            return None;
        }
        let resolved = self
            .var_aliases
            .get(variable)
            .map(String::as_str)
            .unwrap_or(variable);
        let empty: &[String] = &[];
        let labels = if self.declared_rels.contains(variable)
            || self.declared_rels.contains(resolved)
        {
            self.rel_types
                .get(variable)
                .or_else(|| self.rel_types.get(resolved))
                .map(Vec::as_slice)
                .unwrap_or(empty)
        } else {
            self.node_labels
                .get(variable)
                .or_else(|| self.node_labels.get(resolved))
                .map(Vec::as_slice)
                .unwrap_or(empty)
        };
        self.schema.find_property_default(labels, prop_name)
    }

    fn wrap_property_default(
        &self,
        var: &str,
        prop_name: &str,
        props_sql: &str,
        raw_sql: String,
    ) -> String {
        let Some(default) = self.resolve_var_property_default(var, prop_name) else {
            return raw_sql;
        };
        format!(
            "CASE WHEN {} IS NOT NULL THEN COALESCE({}, {}) END",
            props_sql,
            raw_sql,
            default.to_sql_literal()
        )
    }

    /// Resolves `EnumName.Variant` when `variable` is not a bound graph variable and matches
    /// a registered `EnumSchema`. Returns `Some(Err(...))` on unknown variants.
    pub(crate) fn try_resolve_enum_constant(
        &self,
        variable: &str,
        property: &str,
    ) -> Option<Result<(String, i64, Option<String>)>> {
        if self.schema.enum_schemas.is_empty() || self.is_bound_variable(variable) {
            return None;
        }
        let es = self.schema.find_enum(variable)?;
        match es.resolve_variant(property) {
            Some(code) => Some(Ok((
                es.name.to_string(),
                code,
                es.canonical_name(code).map(str::to_owned),
            ))),
            None => Some(Err(CypherError::Compile(format!(
                "Unknown variant '{}' for enum '{}'",
                property, variable
            )))),
        }
    }

    /// Compiles an inline `{prop: val}` property filter on a node or edge pattern when `prop`
    /// is a registered enum property and `val` is an enum constant or string literal.
    pub(crate) fn try_compile_inline_enum_filter(
        &self,
        prop_sql: &str,
        labels: &[String],
        prop_name: &str,
        val: &Expr<'a>,
    ) -> Result<Option<String>> {
        let Some(es) = self.schema.find_property_enum(labels, prop_name) else {
            return Ok(None);
        };
        let Some((code, str_vals)) = self.resolve_enum_rhs_item(val, es)? else {
            return Ok(None);
        };
        Ok(Some(format_enum_in_predicate(
            prop_sql,
            &[code],
            &str_vals,
            false,
            false,
        )))
    }

    fn extract_enum_expr_info(&self, expr: &Expr<'a>) -> Option<(String, bool)> {
        if self.schema.property_enums.is_empty() {
            return None;
        }
        match expr {
            Expr::PropertyAccess { variable, property }
                if self.is_bound_variable(variable) =>
            {
                self.resolve_var_property_enum(variable, property)
                    .map(|es| (es.name.to_string(), false))
            }
            Expr::FunctionCall { name, args, .. } if name.eq_ignore_ascii_case("coalesce") => {
                for arg in args {
                    if let Some((enum_name, is_lower)) = self.extract_enum_expr_info(arg) {
                        return Some((enum_name, is_lower));
                    }
                }
                None
            }
            Expr::FunctionCall { name, args, .. }
                if name.eq_ignore_ascii_case("tolower") && args.len() == 1 =>
            {
                self.extract_enum_expr_info(&args[0])
                    .map(|(enum_name, _)| (enum_name, true))
            }
            _ => None,
        }
    }

    fn resolve_enum_rhs_item(
        &self,
        expr: &Expr<'a>,
        es: &EnumSchema,
    ) -> Result<Option<(i64, Vec<String>)>> {
        match expr {
            Expr::PropertyAccess { variable, property } => {
                if let Some(res) = self.try_resolve_enum_constant(variable, property) {
                    let (const_enum, code, canonical) = res?;
                    if const_enum != es.name.as_ref() {
                        return Err(CypherError::Compile(format!(
                            "Enum mismatch: expected '{}', got '{}.{}'",
                            es.name, variable, property
                        )));
                    }
                    let mut strs = Vec::new();
                    if let Some(c) = canonical {
                        strs.push(c);
                    }
                    return Ok(Some((code, strs)));
                }
                Ok(None)
            }
            Expr::Literal(lit) if lit.kind == LiteralKind::String => {
                let raw = lit.str_val.as_ref();
                let Some(code) = es.resolve_string_literal(raw) else {
                    return Ok(None);
                };
                let mut strs = vec![raw.to_string()];
                if let Some(c) = es.canonical_name(code)
                    && !strs.iter().any(|s| s == c)
                {
                    strs.push(c.to_string());
                }
                Ok(Some((code, strs)))
            }
            _ => Ok(None),
        }
    }

    fn compile_enum_lhs(&mut self, expr: &Expr<'a>, enum_name: &str) -> Result<String> {
        let prev = self.in_return_projection;
        self.in_return_projection = false;
        let res = match expr {
            Expr::FunctionCall { name, args, .. }
                if name.eq_ignore_ascii_case("tolower") && args.len() == 1 =>
            {
                self.compile_enum_lhs(&args[0], enum_name)
            }
            Expr::FunctionCall { name, args, .. } if name.eq_ignore_ascii_case("coalesce") => {
                let mut compiled_args = Vec::with_capacity(args.len());
                for arg in args {
                    if let Expr::Literal(lit) = arg
                        && lit.kind == LiteralKind::String
                        && let Some(es) = self.schema.find_enum(enum_name)
                        && let Some(code) = es.resolve_string_literal(&lit.str_val)
                    {
                        compiled_args.push(code.to_string());
                        continue;
                    }
                    compiled_args.push(self.visit_expression(arg)?);
                }
                Ok(format!("COALESCE({})", compiled_args.join(", ")))
            }
            _ => self.visit_expression(expr),
        };
        self.in_return_projection = prev;
        res
    }

    fn try_compile_enum_binary(
        &mut self,
        left: &Expr<'a>,
        op: BinaryOp,
        right: &Expr<'a>,
    ) -> Option<Result<String>> {
        if self.schema.enum_schemas.is_empty()
            || !matches!(op, BinaryOp::Eq | BinaryOp::Neq | BinaryOp::In)
        {
            return None;
        }

        // Determine (lhs_expr, rhs_expr, enum_name, is_to_lower).
        let (lhs_expr, rhs_expr, enum_name, is_to_lower) =
            if let Some((ename, is_low)) = self.extract_enum_expr_info(left) {
                (left, right, ename, is_low)
            } else if matches!(op, BinaryOp::Eq | BinaryOp::Neq)
                && let Some((ename, is_low)) = self.extract_enum_expr_info(right)
            {
                (right, left, ename, is_low)
            } else if matches!(op, BinaryOp::Eq | BinaryOp::Neq)
                && let Expr::PropertyAccess { variable, property } = right
                && let Some(res) = self.try_resolve_enum_constant(variable, property)
            {
                match res {
                    Ok((ename, _, _)) => (left, right, ename, false),
                    Err(e) => return Some(Err(e)),
                }
            } else if matches!(op, BinaryOp::Eq | BinaryOp::Neq)
                && let Expr::PropertyAccess { variable, property } = left
                && let Some(res) = self.try_resolve_enum_constant(variable, property)
            {
                match res {
                    Ok((ename, _, _)) => (right, left, ename, false),
                    Err(e) => return Some(Err(e)),
                }
            } else if op == BinaryOp::In
                && let Expr::List(items) = right
                && let Some(Expr::PropertyAccess { variable, property }) = items.first()
                && let Some(res) = self.try_resolve_enum_constant(variable, property)
            {
                match res {
                    Ok((ename, _, _)) => (left, right, ename, false),
                    Err(e) => return Some(Err(e)),
                }
            } else {
                return None;
            };

        let es = self.schema.find_enum(&enum_name)?.clone();
        let mut codes: Vec<i64> = Vec::new();
        let mut strs: Vec<String> = Vec::new();

        match op {
            BinaryOp::Eq | BinaryOp::Neq => {
                match self.resolve_enum_rhs_item(rhs_expr, &es) {
                    Ok(Some((code, svals))) => {
                        codes.push(code);
                        strs.extend(svals);
                    }
                    Ok(None) => return None,
                    Err(e) => return Some(Err(e)),
                }
            }
            BinaryOp::In => {
                let Expr::List(items) = rhs_expr else {
                    return None;
                };
                if items.is_empty() {
                    return None;
                }
                for it in items {
                    match self.resolve_enum_rhs_item(it, &es) {
                        Ok(Some((code, svals))) => {
                            if !codes.contains(&code) {
                                codes.push(code);
                            }
                            for s in svals {
                                if !strs.contains(&s) {
                                    strs.push(s);
                                }
                            }
                        }
                        Ok(None) => {
                            if let Expr::Literal(lit) = it
                                && lit.kind == LiteralKind::String
                            {
                                let raw = lit.str_val.to_string();
                                if !strs.contains(&raw) {
                                    strs.push(raw);
                                }
                            } else {
                                return None;
                            }
                        }
                        Err(e) => return Some(Err(e)),
                    }
                }
                if codes.is_empty() {
                    return None;
                }
            }
            _ => return None,
        }

        let lhs_sql = match self.compile_enum_lhs(lhs_expr, &enum_name) {
            Ok(s) => s,
            Err(e) => return Some(Err(e)),
        };

        Some(Ok(format_enum_in_predicate(
            &lhs_sql,
            &codes,
            &strs,
            op == BinaryOp::Neq,
            is_to_lower,
        )))
    }

    pub(crate) fn is_numeric_expr(&self, expr: &Expr<'_>) -> bool {
        match expr {
            Expr::Literal(lit) => lit.kind == LiteralKind::Number,
            Expr::Unary { op, .. } => matches!(op, UnaryOp::Minus | UnaryOp::Plus),
            Expr::Binary { op, .. } => matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Mod
                    | BinaryOp::Power
            ),
            Expr::FunctionCall { name, .. } => matches!(
                name.to_ascii_lowercase().as_str(),
                "count" | "sum" | "avg" | "size" | "length" | "tointeger" | "toint" | "tofloat"
            ),
            _ => false,
        }
    }

    pub(crate) fn visit_expression_contextual(
        &mut self,
        expr: &Expr<'a>,
        numeric: bool,
    ) -> Result<String> {
        if numeric
            && let Expr::PropertyAccess { variable, property } = expr {
                return Ok(self.visit_property_access_typed(variable, property, true));
            }
        self.visit_expression(expr)
    }

    fn visit_literal(&self, lit: &LiteralExpr<'_>) -> String {
        match lit.kind {
            LiteralKind::String => {
                let mut s = String::with_capacity(lit.str_val.len() + 2);
                s.push('\'');
                if lit.str_val.contains('\'') {
                    s.push_str(&lit.str_val.replace('\'', "''"));
                } else {
                    s.push_str(&lit.str_val);
                }
                s.push('\'');
                s
            }
            LiteralKind::Number => {
                if lit.is_integer {
                    format!("{}", lit.num_val as i64)
                } else if !lit.raw.is_empty() {
                    lit.raw.to_string()
                } else {
                    format!("{}", lit.num_val)
                }
            }
            LiteralKind::Bool => {
                if lit.bool_val {
                    "1".to_string()
                } else {
                    "0".to_string()
                }
            }
            LiteralKind::Null => "NULL".to_string(),
        }
    }

    fn extract_declared_rel_kind_var<'b>(&self, expr: &'b Expr<'_>) -> Option<&'b str> {
        match expr {
            Expr::FunctionCall { name, args, .. }
                if name.eq_ignore_ascii_case("type") && args.len() == 1 =>
            {
                if let Expr::Identifier(ref var) = args[0]
                    && self.declared_rels.contains(var.as_ref()) {
                        return Some(var.as_ref());
                    }
                None
            }
            Expr::PropertyAccess { variable, property }
                if (property.eq_ignore_ascii_case("type")
                    || property.eq_ignore_ascii_case("kind"))
                    && self.declared_rels.contains(variable.as_ref()) =>
            {
                Some(variable.as_ref())
            }
            _ => None,
        }
    }

    fn try_compile_fast_rel_kind_binary(
        &self,
        left: &Expr<'_>,
        op: BinaryOp,
        right: &Expr<'_>,
    ) -> Option<String> {
        let resolver = self.schema.rel_type_resolver.as_ref()?;
        match op {
            BinaryOp::Eq | BinaryOp::Neq => {
                let (rel_var, lit_str) = if let (Some(rv), Expr::Literal(lit)) =
                    (self.extract_declared_rel_kind_var(left), right)
                {
                    if lit.kind != LiteralKind::String {
                        return None;
                    }
                    (rv, lit.str_val.as_ref())
                } else if let (Expr::Literal(lit), Some(rv)) =
                    (left, self.extract_declared_rel_kind_var(right))
                {
                    if lit.kind != LiteralKind::String {
                        return None;
                    }
                    (rv, lit.str_val.as_ref())
                } else {
                    return None;
                };
                let esc = self.escape_var(rel_var);
                let pred = resolver(&esc, &[lit_str])?;
                if op == BinaryOp::Eq {
                    Some(format!("({})", pred))
                } else {
                    Some(format!("(NOT ({}))", pred))
                }
            }
            BinaryOp::In => {
                let rel_var = self.extract_declared_rel_kind_var(left)?;
                let Expr::List(items) = right else {
                    return None;
                };
                if items.is_empty() {
                    return None;
                }
                let mut labels = Vec::with_capacity(items.len());
                for it in items {
                    if let Expr::Literal(lit) = it
                        && lit.kind == LiteralKind::String {
                            labels.push(lit.str_val.as_ref());
                            continue;
                        }
                    return None;
                }
                let esc = self.escape_var(rel_var);
                let pred = resolver(&esc, &labels)?;
                Some(format!("({})", pred))
            }
            _ => None,
        }
    }

    pub(crate) fn is_list_expr(&self, expr: &Expr<'_>) -> bool {
        match expr {
            Expr::List(_)
            | Expr::ListComprehension { .. }
            | Expr::ListSlice { .. }
            | Expr::PatternComprehension { .. } => true,
            Expr::FunctionCall { name, .. } => matches!(
                name.to_ascii_lowercase().as_str(),
                "collect" | "labels" | "keys" | "nodes" | "relationships" | "tail" | "range" | "split"
            ),
            Expr::Identifier(name) => self.list_aliases.contains(name.as_ref()),
            Expr::Binary {
                op: BinaryOp::Add,
                left,
                right,
            } => self.is_list_expr(left) || self.is_list_expr(right),
            _ => false,
        }
    }

    pub(crate) fn is_string_expr(&self, expr: &Expr<'_>) -> bool {
        if self.is_list_expr(expr) {
            return false;
        }
        match expr {
            Expr::Literal(lit) => lit.kind == LiteralKind::String,
            Expr::FunctionCall { name, .. } => matches!(
                name.to_ascii_lowercase().as_str(),
                "tostring"
                    | "tolower"
                    | "toupper"
                    | "trim"
                    | "ltrim"
                    | "rtrim"
                    | "replace"
                    | "reverse"
                    | "substring"
                    | "left"
                    | "right"
                    | "type"
            ),
            Expr::Identifier(name) => self.string_aliases.contains(name.as_ref()),
            Expr::Binary {
                op: BinaryOp::Add,
                left,
                right,
            } => self.is_string_expr(left) || self.is_string_expr(right),
            _ => false,
        }
    }

    pub(crate) fn is_json_value_expr(&self, expr: &Expr<'_>) -> bool {
        if self.is_list_expr(expr) {
            return true;
        }
        match expr {
            Expr::Map(_) | Expr::MapProjection { .. } => true,
            Expr::FunctionCall { name, .. } => name.eq_ignore_ascii_case("properties"),
            Expr::Identifier(name) => {
                self.json_aliases.contains(name.as_ref())
                    || self.declared_nodes.contains(name.as_ref())
                    || self.declared_rels.contains(name.as_ref())
            }
            _ => false,
        }
    }

    fn extract_declared_node_kind_var<'b>(&self, expr: &'b Expr<'_>) -> Option<&'b str> {
        let inner_labels = match expr {
            Expr::FunctionCall { name, args, .. }
                if name.eq_ignore_ascii_case("item_at") && args.len() == 2 =>
            {
                let is_zero = matches!(
                    &args[1],
                    Expr::Literal(lit)
                        if lit.kind == LiteralKind::Number && lit.is_integer && lit.num_val == 0.0
                );
                if is_zero {
                    Some(&args[0])
                } else {
                    None
                }
            }
            Expr::FunctionCall { name, args, .. }
                if name.eq_ignore_ascii_case("head") && args.len() == 1 =>
            {
                Some(&args[0])
            }
            _ => None,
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
            && !self.node_kind_source.contains_key(node_var.as_ref())
        {
            return Some(node_var.as_ref());
        }
        None
    }

    fn try_compile_fast_node_kind_binary(
        &self,
        left: &Expr<'_>,
        op: BinaryOp,
        right: &Expr<'_>,
    ) -> Option<String> {
        let resolver = self.schema.label_resolver.as_ref()?;
        match op {
            BinaryOp::Eq | BinaryOp::Neq => {
                let (node_var, lit_str) = if let (Some(nv), Expr::Literal(lit)) =
                    (self.extract_declared_node_kind_var(left), right)
                {
                    if lit.kind != LiteralKind::String {
                        return None;
                    }
                    (nv, lit.str_val.as_ref())
                } else if let (Expr::Literal(lit), Some(nv)) =
                    (left, self.extract_declared_node_kind_var(right))
                {
                    if lit.kind != LiteralKind::String {
                        return None;
                    }
                    (nv, lit.str_val.as_ref())
                } else {
                    return None;
                };
                let esc = self.escape_var(node_var);
                if !lit_str.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
                    return None;
                }
                let pred = resolver(&esc, lit_str)?;
                let prefix_eq = format!("{}.{} = ", esc, self.schema.node_kind_col);
                if !pred.starts_with(&prefix_eq) {
                    return None;
                }
                if op == BinaryOp::Eq {
                    Some(format!("({})", pred))
                } else {
                    Some(format!("(NOT ({}))", pred))
                }
            }
            BinaryOp::In => {
                let node_var = self.extract_declared_node_kind_var(left)?;
                let Expr::List(items) = right else {
                    return None;
                };
                if items.is_empty() {
                    return None;
                }
                let esc = self.escape_var(node_var);
                let prefix_eq = format!("{}.{} = ", esc, self.schema.node_kind_col);
                let mut merged_ids: Vec<String> = Vec::new();
                for it in items {
                    let Expr::Literal(lit) = it else {
                        return None;
                    };
                    if lit.kind != LiteralKind::String
                        || !lit
                            .str_val
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_uppercase)
                    {
                        return None;
                    }
                    let pred = resolver(&esc, lit.str_val.as_ref())?;
                    let id = pred.strip_prefix(&prefix_eq)?.trim();
                    if id.is_empty() {
                        return None;
                    }
                    if !merged_ids.iter().any(|x| x == id) {
                        merged_ids.push(id.to_string());
                    }
                }
                if !merged_ids.is_empty() {
                    Some(format!(
                        "({}.{} IN ({}))",
                        esc,
                        self.schema.node_kind_col,
                        merged_ids.join(", ")
                    ))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn visit_binary(&mut self, left: &Expr<'a>, op: BinaryOp, right: &Expr<'a>) -> Result<String> {
        let prev_in_return = self.in_return_projection;
        if op != BinaryOp::Add {
            self.in_return_projection = false;
        }
        let res = self.visit_binary_inner(left, op, right);
        self.in_return_projection = prev_in_return;
        res
    }

    fn visit_binary_inner(&mut self, left: &Expr<'a>, op: BinaryOp, right: &Expr<'a>) -> Result<String> {
        if let Some(fast) = self.try_compile_fast_rel_kind_binary(left, op, right) {
            return Ok(fast);
        }
        if let Some(fast) = self.try_compile_fast_node_kind_binary(left, op, right) {
            return Ok(fast);
        }
        if let Some(fast) = self.try_compile_enum_binary(left, op, right) {
            return fast;
        }

        if matches!(op, BinaryOp::Is | BinaryOp::IsNot)
            && matches!(
                right,
                Expr::Literal(LiteralExpr {
                    kind: LiteralKind::Null,
                    ..
                })
            )
            && let Expr::Identifier(name) = left
            && !self.with_aliases.contains_key(name.as_ref())
            && !self.unwind_variables.contains(name.as_ref())
        {
            let resolved = self
                .var_aliases
                .get(name.as_ref())
                .map(String::as_str)
                .unwrap_or(name.as_ref());
            let target_sql = if self.declared_nodes.contains(name.as_ref()) {
                Some(self.get_node_id_sql(name))
            } else if self.var_len_rels.contains(name.as_ref())
                || self.var_len_rels.contains(resolved)
            {
                Some(format!("{}.start_id", self.escape_var(name)))
            } else if self.declared_rels.contains(name.as_ref())
                || self.declared_rels.contains(resolved)
            {
                let col = self
                    .rel_from_source
                    .get(name.as_ref())
                    .or_else(|| self.rel_from_source.get(resolved))
                    .cloned()
                    .unwrap_or_else(|| {
                        format!("{}.{}", self.escape_var(name), self.schema.edge_from_col)
                    });
                Some(col)
            } else {
                None
            };
            if let Some(col_sql) = target_sql {
                return Ok(if op == BinaryOp::Is {
                    format!("({} IS NULL)", col_sql)
                } else {
                    format!("({} IS NOT NULL)", col_sql)
                });
            }
        }

        let is_list_add = op == BinaryOp::Add && (self.is_list_expr(left) || self.is_list_expr(right));
        let is_str_add =
            op == BinaryOp::Add && !is_list_add && (self.is_string_expr(left) || self.is_string_expr(right));

        let is_arith = !is_list_add
            && !is_str_add
            && matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Mod
                    | BinaryOp::Power
            );
        let is_comp = matches!(
            op,
            BinaryOp::Eq
                | BinaryOp::Neq
                | BinaryOp::Lt
                | BinaryOp::Lte
                | BinaryOp::Gt
                | BinaryOp::Gte
        );

        let left_numeric = is_arith || (is_comp && self.is_numeric_expr(right));
        let right_numeric = is_arith || (is_comp && self.is_numeric_expr(left));

        let left_sql = self.visit_expression_contextual(left, left_numeric)?;
        let right_sql = self.visit_expression_contextual(right, right_numeric)?;

        Ok(match op {
            BinaryOp::Eq => format!("({} = {})", left_sql, right_sql),
            BinaryOp::Neq => format!("({} != {})", left_sql, right_sql),
            BinaryOp::Lt => format!("({} < {})", left_sql, right_sql),
            BinaryOp::Lte => format!("({} <= {})", left_sql, right_sql),
            BinaryOp::Gt => format!("({} > {})", left_sql, right_sql),
            BinaryOp::Gte => format!("({} >= {})", left_sql, right_sql),
            BinaryOp::And => format!("({} AND {})", left_sql, right_sql),
            BinaryOp::Or => format!("({} OR {})", left_sql, right_sql),
            BinaryOp::Xor => format!(
                "(CASE WHEN ({l}) IS NULL OR ({r}) IS NULL THEN NULL ELSE ((CASE WHEN {l} THEN 1 ELSE 0 END) != (CASE WHEN {r} THEN 1 ELSE 0 END)) END)",
                l = left_sql,
                r = right_sql
            ),
            BinaryOp::Add => {
                if is_list_add {
                    let left_is_list = self.is_list_expr(left);
                    let right_is_list = self.is_list_expr(right);
                    match self.schema.dialect.name() {
                        "clickhouse" => {
                            let l = if left_is_list {
                                left_sql.clone()
                            } else {
                                format!("[{}]", left_sql)
                            };
                            let r = if right_is_list {
                                right_sql.clone()
                            } else {
                                format!("[{}]", right_sql)
                            };
                            format!("arrayConcat({}, {})", l, r)
                        }
                        "postgres" => {
                            let l = if left_is_list {
                                format!("({})::jsonb", left_sql)
                            } else {
                                format!("jsonb_build_array({})", left_sql)
                            };
                            let r = if right_is_list {
                                format!("({})::jsonb", right_sql)
                            } else {
                                format!("jsonb_build_array({})", right_sql)
                            };
                            format!("({} || {})", l, r)
                        }
                        _ => {
                            let wrap_arr = |s: &str, known_list: bool| {
                                if known_list {
                                    format!(
                                        "CASE WHEN json_valid({s}) AND json_type({s}) = 'array' THEN {s} ELSE json_array({s}) END"
                                    )
                                } else {
                                    format!("json_array({s})")
                                }
                            };
                            let l_arr = wrap_arr(&left_sql, left_is_list);
                            let r_arr = wrap_arr(&right_sql, right_is_list);
                            format!(
                                "(CASE WHEN ({l}) IS NULL OR ({r}) IS NULL THEN NULL ELSE (SELECT COALESCE(json_group_array(CASE WHEN type IN ('object', 'array') THEN json(value) ELSE value END), '[]') FROM (SELECT value, type FROM json_each({la}) UNION ALL SELECT value, type FROM json_each({ra}))) END)",
                                l = left_sql,
                                r = right_sql,
                                la = l_arr,
                                ra = r_arr
                            )
                        }
                    }
                } else if is_str_add {
                    if self.schema.dialect.name() == "clickhouse" {
                        format!("concat({}, {})", left_sql, right_sql)
                    } else {
                        format!("({} || {})", left_sql, right_sql)
                    }
                } else {
                    format!("({} + {})", left_sql, right_sql)
                }
            }
            BinaryOp::Sub => format!("({} - {})", left_sql, right_sql),
            BinaryOp::Mul => format!("({} * {})", left_sql, right_sql),
            BinaryOp::Div => format!("({} / {})", left_sql, right_sql),
            BinaryOp::Mod => format!("({} % {})", left_sql, right_sql),
            BinaryOp::In => {
                if let Expr::Identifier(name) = left
                    && self.declared_nodes.contains(name.as_ref())
                    && !self.with_aliases.contains_key(name.as_ref())
                    && !self.unwind_variables.contains(name.as_ref())
                    && self.schema.dialect.name() == "sqlite"
                {
                    let is_nodes_call = matches!(
                        right,
                        Expr::FunctionCall { name: fn_name, .. } if fn_name.eq_ignore_ascii_case("nodes")
                    );
                    if is_nodes_call {
                        let nid_sql = self.get_node_id_sql(name);
                        format!("({} IN (SELECT value FROM json_each({})))", nid_sql, right_sql)
                    } else {
                        let ext_id = self.get_node_external_id_sql(name);
                        format!(
                            "({} IN (SELECT CASE WHEN type = 'object' THEN json_extract(value, '$.id') ELSE value END FROM json_each({})))",
                            ext_id, right_sql
                        )
                    }
                } else {
                    format!("({})", self.schema.dialect.in_array(&left_sql, &right_sql))
                }
            }
            BinaryOp::StartsWith => {
                let pat = self.compile_like_pattern(right, &right_sql);
                format!("({} LIKE ({} || '%') ESCAPE '\\')", left_sql, pat)
            }
            BinaryOp::EndsWith => {
                let pat = self.compile_like_pattern(right, &right_sql);
                format!("({} LIKE ('%' || {}) ESCAPE '\\')", left_sql, pat)
            }
            BinaryOp::Contains => {
                let pat = self.compile_like_pattern(right, &right_sql);
                format!("({} LIKE ('%' || {} || '%') ESCAPE '\\')", left_sql, pat)
            }
            BinaryOp::RegexMatch => match self.schema.dialect.name() {
                "clickhouse" => format!("match({}, {})", left_sql, right_sql),
                "postgres" => format!("({} ~ {})", left_sql, right_sql),
                _ => format!(
                    "(CASE WHEN ({l}) IS NULL OR ({r}) IS NULL THEN NULL ELSE (regexp({r}, {l}) = 1) END)",
                    l = left_sql,
                    r = right_sql
                ),
            },
            BinaryOp::Is => format!("({} IS {})", left_sql, right_sql),
            BinaryOp::IsNot => format!("({} IS NOT {})", left_sql, right_sql),
            BinaryOp::Power => {
                if self.schema.dialect.name() == "clickhouse" {
                    format!("pow({}, {})", left_sql, right_sql)
                } else {
                    format!("power({}, {})", left_sql, right_sql)
                }
            }
        })
    }

    fn compile_like_pattern(&self, expr: &Expr<'_>, default_sql: &str) -> String {
        if let Expr::Literal(lit) = expr
            && lit.kind == LiteralKind::String {
                return format!("'{}'", sanitize_sql_literal(&escape_like_pattern(&lit.str_val)));
            }
        default_sql.to_string()
    }

    fn visit_unary(&mut self, op: UnaryOp, operand: &Expr<'a>) -> Result<String> {
        let op_sql = self.visit_expression(operand)?;
        Ok(match op {
            UnaryOp::Not => format!("(NOT ({}))", op_sql),
            UnaryOp::Minus => format!("(-({}))", op_sql),
            UnaryOp::Plus => format!("(+({}))", op_sql),
        })
    }

    fn visit_list(&mut self, items: &[Expr<'a>]) -> Result<String> {
        let mut compiled = Vec::with_capacity(items.len());
        for it in items {
            compiled.push(self.visit_expression(it)?);
        }
        Ok(self.schema.dialect.array_literal(&compiled))
    }

    fn visit_map(&mut self, entries: &[(Cow<'a, str>, Expr<'a>)]) -> Result<String> {
        let mut pairs = Vec::with_capacity(entries.len());
        let is_sqlite = self.schema.dialect.name() == "sqlite";
        for (k, v) in entries {
            let mut v_sql = self.visit_expression(v)?;
            if is_sqlite && self.is_json_value_expr(v) {
                v_sql = format!(
                    "CASE WHEN json_valid({v}) THEN json({v}) ELSE {v} END",
                    v = v_sql
                );
            }
            pairs.push(KeyValuePair {
                key: sanitize_sql_literal(k),
                value: v_sql,
            });
        }
        Ok(self.schema.dialect.json_object(&pairs))
    }

    pub(crate) fn visit_pattern_expr(&mut self, path: &PathPattern<'a>) -> Result<String> {
        let (ctes, from_joins, conditions) = self.build_subquery_path(path, "_pe");
        Ok(render_exists_subquery(&SubqueryModel {
            ctes,
            from_joins,
            r#where: conditions.join(" AND "),
            ..Default::default()
        }))
    }

    fn visit_pattern_comprehension(
        &mut self,
        path: &PathPattern<'a>,
        filter: Option<&Expr<'a>>,
        projection: &Expr<'a>,
    ) -> Result<String> {
        let (ctes, from_joins, mut conditions) = self.build_subquery_path(path, "_pc");

        let mut added_nodes: Vec<&str> = Vec::new();
        let mut added_rels: Vec<&str> = Vec::new();
        if !path.head.variable.is_empty()
            && !self.declared_nodes.contains(path.head.variable.as_ref())
        {
            self.declared_nodes.insert(path.head.variable.to_string());
            added_nodes.push(path.head.variable.as_ref());
        }
        for elem in &path.chain {
            if !elem.relationship.variable.is_empty()
                && !self
                    .declared_rels
                    .contains(elem.relationship.variable.as_ref())
            {
                self.declared_rels
                    .insert(elem.relationship.variable.to_string());
                added_rels.push(elem.relationship.variable.as_ref());
            }
            if !elem.target.variable.is_empty()
                && !self.declared_nodes.contains(elem.target.variable.as_ref())
            {
                self.declared_nodes.insert(elem.target.variable.to_string());
                added_nodes.push(elem.target.variable.as_ref());
            }
        }

        let res = (|| -> Result<String> {
            if let Some(f) = filter {
                let f_sql = self.visit_expression(f)?;
                if !f_sql.is_empty() {
                    conditions.push(f_sql);
                }
            }
            let proj_sql = self.visit_expression(projection)?;
            Ok(self.schema.dialect.render_collect_subquery(&SubqueryModel {
                ctes,
                projection: proj_sql,
                from_joins,
                r#where: conditions.join(" AND "),
                ..Default::default()
            }))
        })();

        for n in added_nodes {
            self.declared_nodes.remove(n);
        }
        for r in added_rels {
            self.declared_rels.remove(r);
        }
        res
    }

    fn visit_list_predicate(
        &mut self,
        quantifier: &str,
        variable: &str,
        list: &Expr<'a>,
        predicate: &Expr<'a>,
    ) -> Result<String> {
        let list_sql = self.visit_expression(list)?;
        self.unwind_variables.insert(variable.to_string());
        let where_res = self.visit_expression(predicate);
        self.unwind_variables.remove(variable);
        let where_sql = where_res?;

        let esc_var = self.escape_var(variable).into_owned();
        Ok(self.schema.dialect.render_quantifier(&QuantifierModel {
            quantifier: quantifier.to_string(),
            list: list_sql,
            var: esc_var,
            predicate: where_sql,
        }))
    }

    fn visit_list_comprehension(
        &mut self,
        variable: &str,
        list: &Expr<'a>,
        filter: Option<&Expr<'a>>,
        projection: Option<&Expr<'a>>,
    ) -> Result<String> {
        let list_sql = self.visit_expression(list)?;
        self.unwind_variables.insert(variable.to_string());

        let filter_sql = if let Some(f) = filter {
            self.visit_expression(f).unwrap_or_default()
        } else {
            String::new()
        };

        let esc_var = self.escape_var(variable).into_owned();
        let mut proj_sql = if self.schema.dialect.name() == "clickhouse" {
            esc_var.clone()
        } else {
            format!("{}.value", esc_var)
        };
        if let Some(p) = projection
            && let Ok(p_sql) = self.visit_expression(p) {
                proj_sql = p_sql;
            }
        self.unwind_variables.remove(variable);

        Ok(self
            .schema
            .dialect
            .render_list_comprehension(&ListCompModel {
                list: list_sql,
                var: esc_var,
                filter: filter_sql,
                projection: proj_sql,
            }))
    }

    fn visit_case(
        &mut self,
        test: Option<&Expr<'a>>,
        when_branches: &[CaseWhen<'a>],
        else_expr: Option<&Expr<'a>>,
    ) -> Result<String> {
        let prev_in_return = self.in_return_projection;
        let mut out = String::from("CASE");
        if let Some(t) = test {
            self.in_return_projection = false;
            let t_res = self.visit_expression(t);
            self.in_return_projection = prev_in_return;
            if let Ok(t_sql) = t_res {
                out.push(' ');
                out.push_str(&t_sql);
            }
        }
        for branch in when_branches {
            self.in_return_projection = false;
            let w_res = self.visit_expression(&branch.when);
            self.in_return_projection = prev_in_return;
            let w_sql = w_res?;
            let t_sql = self.visit_expression(&branch.then)?;
            out.push_str(" WHEN ");
            out.push_str(&w_sql);
            out.push_str(" THEN ");
            out.push_str(&t_sql);
        }
        if let Some(el) = else_expr {
            let e_sql = self.visit_expression(el)?;
            out.push_str(" ELSE ");
            out.push_str(&e_sql);
        }
        out.push_str(" END");
        Ok(out)
    }

    fn visit_has_label(&mut self, node: &Expr<'a>, label: &str) -> Result<String> {
        if let Expr::Identifier(name) = node {
            return Ok(self.compile_node_var_label_predicate(name.as_ref(), label));
        }
        let expr_sql = self.visit_expression(node)?;
        Ok(self.compile_node_label_predicate(&expr_sql, label))
    }

    fn visit_map_projection(
        &mut self,
        base: &Expr<'a>,
        elements: &[MapProjectionElement<'a>],
    ) -> Result<String> {
        let (raw_var, base_var, is_declared_node) = if let Expr::Identifier(name) = base {
            (
                name.to_string(),
                self.escape_var(name).into_owned(),
                self.declared_nodes.contains(name.as_ref()),
            )
        } else {
            (String::new(), self.visit_expression(base)?, false)
        };

        let mut pairs = Vec::new();
        for elem in elements {
            if elem.is_all_props {
                continue;
            }
            if let Some(ref val) = elem.value {
                let val_sql = self.visit_expression(val)?;
                pairs.push(KeyValuePair {
                    key: elem.property_name.to_string(),
                    value: val_sql,
                });
            } else {
                let lp = elem.property_name.to_ascii_lowercase();
                let prop_sql = if lp == self.schema.node_id_col.to_ascii_lowercase() || lp == "id" {
                    if is_declared_node {
                        self.get_node_id_sql(&raw_var)
                    } else {
                        format!("{}.{}", base_var, self.schema.node_id_col)
                    }
                } else if lp == self.schema.node_kind_col.to_ascii_lowercase() || lp == "kind" {
                    if is_declared_node {
                        self.get_node_kind_sql(&raw_var)
                    } else {
                        format!("{}.{}", base_var, self.schema.node_kind_col)
                    }
                } else if is_declared_node {
                    self.node_prop_sql(&raw_var, &elem.property_name, false)
                } else if let Some(ref resolver) = self.schema.node_prop_resolver
                    && let Some(expr) = resolver(&base_var, elem.property_name.as_ref())
                {
                    expr
                } else if let Some(col) = self
                    .schema
                    .node_promoted_props
                    .get(elem.property_name.as_ref())
                {
                    format!("{}.{}", base_var, col)
                } else {
                    self.schema.dialect.json_extract(
                        &format!("{}.{}", base_var, self.schema.node_props_col),
                        &elem.property_name,
                    )
                };
                pairs.push(KeyValuePair {
                    key: elem.property_name.to_string(),
                    value: prop_sql,
                });
            }
        }
        Ok(self.schema.dialect.json_object(&pairs))
    }

    fn visit_reduce(&mut self, initial: &Expr<'a>, list: &Expr<'a>) -> Result<String> {
        let list_sql = self.visit_expression(list)?;
        let init_sql = self.visit_expression(initial)?;
        if self.schema.dialect.name() == "clickhouse" {
            if list_sql.trim().starts_with('[') {
                return Ok(format!("({} + arraySum({}))", init_sql, list_sql));
            }
            return Ok(format!(
                "({} + arraySum(JSONExtract({}, 'Array(Float64)')))",
                init_sql, list_sql
            ));
        }
        Ok(format!(
            "({} + COALESCE((SELECT sum(value) FROM json_each({})), 0))",
            init_sql, list_sql
        ))
    }

    pub(crate) fn visit_list_slice(
        &mut self,
        list: &Expr<'a>,
        from: Option<&Expr<'a>>,
        to: Option<&Expr<'a>>,
    ) -> Result<String> {
        let list_sql = self.visit_expression(list)?;

        if self.schema.dialect.name() == "postgres" {
            let mut conds = Vec::new();
            if let Some(f) = from {
                let from_sql = self.visit_expression(f)?;
                if let Some(from_int) = try_get_int_literal(f) {
                    if from_int < 0 {
                        conds.push(format!(
                            "(_ord - 1) >= (jsonb_array_length(({})::jsonb) + ({}))",
                            list_sql, from_int
                        ));
                    } else {
                        conds.push(format!("(_ord - 1) >= {}", from_int));
                    }
                } else {
                    conds.push(format!(
                        "(_ord - 1) >= (CASE WHEN ({}) < 0 THEN jsonb_array_length(({})::jsonb) + ({}) ELSE ({}) END)",
                        from_sql, list_sql, from_sql, from_sql
                    ));
                }
            }
            if let Some(t) = to {
                let to_sql = self.visit_expression(t)?;
                if let Some(to_int) = try_get_int_literal(t) {
                    if to_int < 0 {
                        conds.push(format!(
                            "(_ord - 1) < (jsonb_array_length(({})::jsonb) + ({}))",
                            list_sql, to_int
                        ));
                    } else {
                        conds.push(format!("(_ord - 1) < {}", to_int));
                    }
                } else {
                    conds.push(format!(
                        "(_ord - 1) < (CASE WHEN ({}) < 0 THEN jsonb_array_length(({})::jsonb) + ({}) ELSE ({}) END)",
                        to_sql, list_sql, to_sql, to_sql
                    ));
                }
            }
            let where_clause = if conds.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", conds.join(" AND "))
            };
            return Ok(format!(
                "COALESCE((SELECT jsonb_agg(_val ORDER BY _ord) FROM jsonb_array_elements(({})::jsonb) WITH ORDINALITY AS _s(_val, _ord){}), '[]'::jsonb)",
                list_sql, where_clause
            ));
        }

        let mut conds = Vec::new();
        if let Some(f) = from {
            let from_sql = self.visit_expression(f)?;
            if let Some(from_int) = try_get_int_literal(f) {
                if from_int < 0 {
                    conds.push(format!(
                        "CAST(key AS INTEGER) >= (json_array_length({}) + ({}))",
                        list_sql, from_int
                    ));
                } else {
                    conds.push(format!("CAST(key AS INTEGER) >= {}", from_int));
                }
            } else {
                conds.push(format!(
                    "CAST(key AS INTEGER) >= (CASE WHEN ({}) < 0 THEN json_array_length({}) + ({}) ELSE ({}) END)",
                    from_sql, list_sql, from_sql, from_sql
                ));
            }
        }
        if let Some(t) = to {
            let to_sql = self.visit_expression(t)?;
            if let Some(to_int) = try_get_int_literal(t) {
                if to_int < 0 {
                    conds.push(format!(
                        "CAST(key AS INTEGER) < (json_array_length({}) + ({}))",
                        list_sql, to_int
                    ));
                } else {
                    conds.push(format!("CAST(key AS INTEGER) < {}", to_int));
                }
            } else {
                conds.push(format!(
                    "CAST(key AS INTEGER) < (CASE WHEN ({}) < 0 THEN json_array_length({}) + ({}) ELSE ({}) END)",
                    to_sql, list_sql, to_sql, to_sql
                ));
            }
        }
        let where_clause = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        Ok(format!(
            "COALESCE((SELECT json_group_array(value) FROM json_each({}){}), json_array())",
            list_sql, where_clause
        ))
    }

    fn compile_correlated_subquery(
        &mut self,
        sub_query: Option<&Query<'a>>,
        matches: &[MatchClause<'a>],
        where_expr: Option<&Expr<'a>>,
        is_exists: bool,
    ) -> Result<String> {
        let Some(sq) = sub_query else {
            let mut ctes = Vec::new();
            let mut from_parts = Vec::new();
            let mut all_conds = Vec::new();
            let mut added_nodes: Vec<&str> = Vec::new();
            let mut added_rels: Vec<&str> = Vec::new();

            let res = (|| -> Result<String> {
                for m in matches {
                    for p in &m.paths {
                        let (path_ctes, fj, conds) = self.build_subquery_path(p, "_sq");
                        ctes.extend(path_ctes);
                        if !fj.is_empty() {
                            from_parts.push(fj);
                        }
                        all_conds.extend(conds);

                        if !p.head.variable.is_empty()
                            && !self.declared_nodes.contains(p.head.variable.as_ref())
                        {
                            self.declared_nodes.insert(p.head.variable.to_string());
                            added_nodes.push(p.head.variable.as_ref());
                        }
                        for elem in &p.chain {
                            if !elem.relationship.variable.is_empty()
                                && !self
                                    .declared_rels
                                    .contains(elem.relationship.variable.as_ref())
                            {
                                self.declared_rels
                                    .insert(elem.relationship.variable.to_string());
                                added_rels.push(elem.relationship.variable.as_ref());
                            }
                            if !elem.target.variable.is_empty()
                                && !self.declared_nodes.contains(elem.target.variable.as_ref())
                            {
                                self.declared_nodes.insert(elem.target.variable.to_string());
                                added_nodes.push(elem.target.variable.as_ref());
                            }
                        }
                    }
                    if let Some(ref mw) = m.r#where {
                        let w_sql = self.visit_expression(mw)?;
                        if !w_sql.is_empty() {
                            all_conds.push(w_sql);
                        }
                    }
                }

                if let Some(w) = where_expr {
                    let w_sql = self.visit_expression(w)?;
                    if !w_sql.is_empty() {
                        all_conds.push(w_sql);
                    }
                }

                let from_joins = from_parts.join(" CROSS JOIN ");
                let where_sql = all_conds.join(" AND ");

                if is_exists {
                    Ok(render_exists_subquery(&SubqueryModel {
                        ctes,
                        from_joins,
                        r#where: where_sql,
                        ..Default::default()
                    }))
                } else {
                    Ok(render_count_subquery(&SubqueryModel {
                        ctes,
                        target: "*".to_string(),
                        from_joins,
                        r#where: where_sql,
                        ..Default::default()
                    }))
                }
            })();

            for n in added_nodes {
                self.declared_nodes.remove(n);
            }
            for r in added_rels {
                self.declared_rels.remove(r);
            }
            return res;
        };

        let mut q_copy = sq.clone();
        if q_copy.return_clause.items.is_empty() {
            q_copy.return_clause = ReturnClause {
                is_distinct: false,
                items: vec![ProjectionItem {
                    expression: Expr::Literal(LiteralExpr {
                        kind: LiteralKind::Number,
                        raw: Cow::Borrowed("1"),
                        str_val: Cow::Borrowed(""),
                        num_val: 1.0,
                        is_integer: true,
                        bool_val: false,
                    }),
                    alias: Cow::Borrowed(""),
                }],
            };
        }

        let mut sub =
            Compiler::with_options(&q_copy, self.initial_params.clone(), self.schema.clone());
        sub.var_index = self.var_index + 100;
        sub.param_index = self.param_index;
        sub.param_slots = self.param_slots.clone();
        sub.param_order = self.param_order.clone();
        sub.declared_nodes = self.declared_nodes.clone();
        sub.declared_rels = self.declared_rels.clone();
        sub.var_len_rels = self.var_len_rels.clone();
        sub.unwind_variables = self.unwind_variables.clone();
        sub.with_aliases = self.with_aliases.clone();
        sub.var_aliases = self.var_aliases.clone();
        sub.node_id_source = self.node_id_source.clone();
        sub.node_kind_source = self.node_kind_source.clone();
        sub.node_props_source = self.node_props_source.clone();

        let compiled_sub = sub.compile()?;
        self.var_index = sub.var_index;
        self.param_index = sub.param_index;
        self.param_slots = sub.param_slots;
        self.param_order = sub.param_order;

        if is_exists {
            Ok(format!("EXISTS ({})", compiled_sub.sql))
        } else {
            Ok(format!("(SELECT COUNT(*) FROM ({}) _sq)", compiled_sub.sql))
        }
    }

    pub(crate) fn build_subquery_path(
        &mut self,
        path: &PathPattern<'a>,
        prefix: &str,
    ) -> (Vec<String>, String, Vec<String>) {
        // When a correlated subquery path has an unbound head and an outer-correlated tail
        // (e.g. `NOT EXISTS((:Function)-[:CALLS]->(es))`), reversing the path anchors the
        // `CROSS JOIN` chain on the outer-correlated node (`es`) so SQLite starts from
        // `edges` via `idx_edges_to_kind_from` instead of scanning every head node in `nodes`.
        let head_is_outer_raw = !path.head.variable.is_empty()
            && self.declared_nodes.contains(path.head.variable.as_ref());
        let tail_is_outer_raw = path.chain.last().is_some_and(|last| {
            !last.target.variable.is_empty()
                && self.declared_nodes.contains(last.target.variable.as_ref())
        });
        let reversed_owned;
        let path = if !head_is_outer_raw && tail_is_outer_raw {
            reversed_owned = reverse_path_pattern(path);
            &reversed_owned
        } else {
            path
        };

        let mut ctes = Vec::new();
        let mut conditions = Vec::new();
        let mut from_joins = String::new();

        let raw_head_var = path.head.variable.as_ref();
        let head_is_outer = !raw_head_var.is_empty() && self.declared_nodes.contains(raw_head_var);

        let actual_head_var = if !raw_head_var.is_empty() {
            self.escape_var(raw_head_var).into_owned()
        } else {
            self.var_index += 1;
            format!("{}_h{}", prefix, self.var_index)
        };

        if !head_is_outer {
            from_joins.push_str(&self.schema.nodes_table);
            from_joins.push(' ');
            from_joins.push_str(&actual_head_var);
            self.add_node_filters_to_conditions(&path.head, &actual_head_var, &mut conditions);
        } else if path.chain.is_empty() {
            self.var_index += 1;
            let inner_head = format!("{}_h{}", prefix, self.var_index);
            from_joins.push_str(&self.schema.nodes_table);
            from_joins.push(' ');
            from_joins.push_str(&inner_head);
            conditions.push(format!(
                "{}.{} = {}",
                inner_head,
                self.schema.node_id_col,
                self.get_node_id_sql(raw_head_var)
            ));
            self.add_node_filters_to_conditions(&path.head, &inner_head, &mut conditions);
        }

        let mut prev_var = actual_head_var;
        let mut prev_raw_var = raw_head_var;
        let mut prev_is_outer = head_is_outer;

        for elem in &path.chain {
            let raw_rel_var = elem.relationship.variable.as_ref();
            let rel_var = if !raw_rel_var.is_empty() && !self.declared_rels.contains(raw_rel_var) {
                self.escape_var(raw_rel_var).into_owned()
            } else {
                self.var_index += 1;
                format!("{}_r{}", prefix, self.var_index)
            };

            let target_node = &elem.target;
            let raw_target_var = target_node.variable.as_ref();
            let target_is_outer =
                !raw_target_var.is_empty() && self.declared_nodes.contains(raw_target_var);

            let actual_target_var = if !raw_target_var.is_empty() {
                self.escape_var(raw_target_var).into_owned()
            } else {
                self.var_index += 1;
                format!("{}_t{}", prefix, self.var_index)
            };

            let prev_id_src = if prev_is_outer && !prev_raw_var.is_empty() {
                self.get_node_id_sql(prev_raw_var)
            } else {
                format!("{}.{}", prev_var, self.schema.node_id_col)
            };
            let target_id_src = if target_is_outer && !raw_target_var.is_empty() {
                self.get_node_id_sql(raw_target_var)
            } else {
                format!("{}.{}", actual_target_var, self.schema.node_id_col)
            };

            let is_var_len =
                elem.relationship.min_hops.is_some() || elem.relationship.max_hops.is_some();

            if is_var_len {
                let min_hops = elem.relationship.min_hops.unwrap_or(1);
                let max_hops = elem.relationship.max_hops.unwrap_or(10);
                let is_undirected = elem.relationship.direction == Direction::Undirected;

                let edges_source = if is_undirected {
                    format!(
                        "(SELECT {}, {}, {}, {} FROM {} UNION ALL SELECT {} AS {}, {} AS {}, {}, {} FROM {})",
                        self.schema.edge_from_col,
                        self.schema.edge_to_col,
                        self.schema.edge_kind_col,
                        self.schema.edge_props_col,
                        self.schema.edges_table,
                        self.schema.edge_to_col,
                        self.schema.edge_from_col,
                        self.schema.edge_from_col,
                        self.schema.edge_to_col,
                        self.schema.edge_kind_col,
                        self.schema.edge_props_col,
                        self.schema.edges_table
                    )
                } else {
                    self.schema.edges_table.to_string()
                };

                let mut edge_filter_conds = Vec::new();
                if let Some(pred) = self.compile_rel_type_predicate("e", &elem.relationship.types) {
                    edge_filter_conds.push(pred);
                }
                for (k, v) in &elem.relationship.properties {
                    if let Ok(val_sql) = self.visit_expression(v) {
                        let lk = k.to_ascii_lowercase();
                        if lk == self.schema.edge_kind_col.to_ascii_lowercase()
                            || lk == "kind"
                            || lk == "type"
                        {
                            edge_filter_conds
                                .push(format!("e.{} = {}", self.schema.edge_kind_col, val_sql));
                        } else if lk == self.schema.edge_from_col.to_ascii_lowercase()
                            || lk == "from"
                            || lk == "from_id"
                        {
                            edge_filter_conds
                                .push(format!("e.{} = {}", self.schema.edge_from_col, val_sql));
                        } else if lk == self.schema.edge_to_col.to_ascii_lowercase()
                            || lk == "to"
                            || lk == "to_id"
                        {
                            edge_filter_conds
                                .push(format!("e.{} = {}", self.schema.edge_to_col, val_sql));
                        } else {
                            let prop_sql = self.edge_prop_sql("e", k, self.is_numeric_expr(v));
                            edge_filter_conds.push(format!("{} = {}", prop_sql, val_sql));
                        }
                    }
                }
                let edge_filter_sql = edge_filter_conds.join(" AND ");

                self.var_index += 1;
                let cte_name = format!("{}_vl{}", prefix, self.var_index);

                let anchor_on_prev = prev_is_outer;
                let anchor_on_target = !anchor_on_prev && target_is_outer;
                let traverse_forward = if anchor_on_prev {
                    elem.relationship.direction == Direction::Outgoing || is_undirected
                } else if anchor_on_target {
                    elem.relationship.direction == Direction::Incoming
                } else {
                    elem.relationship.direction == Direction::Outgoing || is_undirected
                };

                let rec_join_kw = if self.schema.dialect.name() == "sqlite" {
                    "CROSS JOIN"
                } else {
                    "JOIN"
                };
                let union_kw = if self.schema.dialect.name() == "clickhouse" {
                    "UNION ALL"
                } else {
                    "UNION"
                };

                let (seed_sql, recursive_sql) = if traverse_forward {
                    let seed = if min_hops == 0 && (anchor_on_prev || anchor_on_target) {
                        let anchor_id = if anchor_on_prev {
                            &prev_id_src
                        } else {
                            &target_id_src
                        };
                        format!("SELECT {}, {}, 0", anchor_id, anchor_id)
                    } else {
                        let mut seed_where = Vec::new();
                        if anchor_on_prev {
                            seed_where.push(format!("e.{} = {}", self.schema.edge_from_col, prev_id_src));
                        } else if anchor_on_target {
                            seed_where.push(format!("e.{} = {}", self.schema.edge_from_col, target_id_src));
                        }
                        if !edge_filter_sql.is_empty() {
                            seed_where.push(edge_filter_sql.clone());
                        }
                        let where_clause = if seed_where.is_empty() {
                            String::new()
                        } else {
                            format!(" WHERE {}", seed_where.join(" AND "))
                        };
                        format!(
                            "SELECT e.{}, e.{}, 1 FROM {} e{}",
                            self.schema.edge_from_col,
                            self.schema.edge_to_col,
                            edges_source,
                            where_clause
                        )
                    };
                    let mut rec_join = format!("e.{} = v.end_id", self.schema.edge_from_col);
                    if !edge_filter_sql.is_empty() {
                        rec_join.push_str(" AND ");
                        rec_join.push_str(&edge_filter_sql);
                    }
                    let rec = format!(
                        "SELECT v.start_id, e.{}, v.depth + 1 FROM {} v {} {} e ON {} WHERE v.depth < {}",
                        self.schema.edge_to_col, cte_name, rec_join_kw, edges_source, rec_join, max_hops
                    );
                    (seed, rec)
                } else {
                    let seed = if min_hops == 0 && (anchor_on_prev || anchor_on_target) {
                        let anchor_id = if anchor_on_prev {
                            &prev_id_src
                        } else {
                            &target_id_src
                        };
                        format!("SELECT {}, {}, 0", anchor_id, anchor_id)
                    } else {
                        let mut seed_where = Vec::new();
                        if anchor_on_prev {
                            seed_where.push(format!("e.{} = {}", self.schema.edge_to_col, prev_id_src));
                        } else if anchor_on_target {
                            seed_where.push(format!("e.{} = {}", self.schema.edge_to_col, target_id_src));
                        }
                        if !edge_filter_sql.is_empty() {
                            seed_where.push(edge_filter_sql.clone());
                        }
                        let where_clause = if seed_where.is_empty() {
                            String::new()
                        } else {
                            format!(" WHERE {}", seed_where.join(" AND "))
                        };
                        format!(
                            "SELECT e.{}, e.{}, 1 FROM {} e{}",
                            self.schema.edge_from_col,
                            self.schema.edge_to_col,
                            edges_source,
                            where_clause
                        )
                    };
                    let mut rec_join = format!("e.{} = v.start_id", self.schema.edge_to_col);
                    if !edge_filter_sql.is_empty() {
                        rec_join.push_str(" AND ");
                        rec_join.push_str(&edge_filter_sql);
                    }
                    let rec = format!(
                        "SELECT e.{}, v.end_id, v.depth + 1 FROM {} v {} {} e ON {} WHERE v.depth < {}",
                        self.schema.edge_from_col, cte_name, rec_join_kw, edges_source, rec_join, max_hops
                    );
                    (seed, rec)
                };

                ctes.push(format!(
                    "{}(start_id, end_id, depth) AS ({} {} {})",
                    cte_name, seed_sql, union_kw, recursive_sql
                ));

                if !from_joins.is_empty() {
                    from_joins.push_str(" CROSS JOIN ");
                }
                from_joins.push_str(&cte_name);
                from_joins.push(' ');
                from_joins.push_str(&rel_var);
                if !target_is_outer {
                    from_joins.push_str(" CROSS JOIN ");
                    from_joins.push_str(&self.schema.nodes_table);
                    from_joins.push(' ');
                    from_joins.push_str(&actual_target_var);
                }
                self.add_node_filters_to_conditions(target_node, &actual_target_var, &mut conditions);

                conditions.push(format!("{}.depth >= {}", rel_var, min_hops));
                if elem.relationship.direction == Direction::Outgoing || is_undirected {
                    if !anchor_on_prev {
                        conditions.push(format!("{}.start_id = {}", rel_var, prev_id_src));
                    }
                    conditions.push(format!("{} = {}.end_id", target_id_src, rel_var));
                } else {
                    if !anchor_on_prev {
                        conditions.push(format!("{}.end_id = {}", rel_var, prev_id_src));
                    }
                    conditions.push(format!("{} = {}.start_id", target_id_src, rel_var));
                }

                prev_var = actual_target_var;
                prev_raw_var = raw_target_var;
                prev_is_outer = target_is_outer;
                continue;
            }

            if !target_is_outer {
                if !from_joins.is_empty() {
                    from_joins.push_str(" CROSS JOIN ");
                }
                from_joins.push_str(&self.schema.edges_table);
                from_joins.push(' ');
                from_joins.push_str(&rel_var);
                from_joins.push_str(" CROSS JOIN ");
                from_joins.push_str(&self.schema.nodes_table);
                from_joins.push(' ');
                from_joins.push_str(&actual_target_var);
                self.add_node_filters_to_conditions(target_node, &actual_target_var, &mut conditions);
            } else {
                if !from_joins.is_empty() {
                    from_joins.push_str(" CROSS JOIN ");
                }
                from_joins.push_str(&self.schema.edges_table);
                from_joins.push(' ');
                from_joins.push_str(&rel_var);
                self.add_node_filters_to_conditions(target_node, &actual_target_var, &mut conditions);
            }

            match elem.relationship.direction {
                Direction::Outgoing => {
                    conditions.push(format!(
                        "{}.{} = {}",
                        rel_var, self.schema.edge_from_col, prev_id_src
                    ));
                    conditions.push(format!(
                        "{} = {}.{}",
                        target_id_src, rel_var, self.schema.edge_to_col
                    ));
                }
                Direction::Incoming => {
                    conditions.push(format!(
                        "{}.{} = {}",
                        rel_var, self.schema.edge_to_col, prev_id_src
                    ));
                    conditions.push(format!(
                        "{} = {}.{}",
                        target_id_src, rel_var, self.schema.edge_from_col
                    ));
                }
                Direction::Undirected => {
                    conditions.push(format!(
                        "({}.{} = {} OR {}.{} = {})",
                        rel_var,
                        self.schema.edge_from_col,
                        prev_id_src,
                        rel_var,
                        self.schema.edge_to_col,
                        prev_id_src
                    ));
                    conditions.push(format!(
                        "{} = CASE WHEN {}.{} = {} THEN {}.{} ELSE {}.{} END",
                        target_id_src,
                        rel_var,
                        self.schema.edge_from_col,
                        prev_id_src,
                        rel_var,
                        self.schema.edge_to_col,
                        rel_var,
                        self.schema.edge_from_col
                    ));
                }
            }

            if let Some(pred) =
                self.compile_rel_type_predicate(&rel_var, &elem.relationship.types)
            {
                conditions.push(pred);
            }

            for (k, v) in &elem.relationship.properties {
                if let Ok(val_sql) = self.visit_expression(v) {
                    let lk = k.to_ascii_lowercase();
                    if lk == self.schema.edge_kind_col.to_ascii_lowercase()
                        || lk == "kind"
                        || lk == "type"
                    {
                        conditions.push(format!(
                            "{}.{} = {}",
                            rel_var, self.schema.edge_kind_col, val_sql
                        ));
                    } else if lk == self.schema.edge_from_col.to_ascii_lowercase()
                        || lk == "from"
                        || lk == "from_id"
                    {
                        conditions.push(format!(
                            "{}.{} = {}",
                            rel_var, self.schema.edge_from_col, val_sql
                        ));
                    } else if lk == self.schema.edge_to_col.to_ascii_lowercase()
                        || lk == "to"
                        || lk == "to_id"
                    {
                        conditions.push(format!(
                            "{}.{} = {}",
                            rel_var, self.schema.edge_to_col, val_sql
                        ));
                    } else {
                        let prop_sql = self.edge_prop_sql(&rel_var, k, false);
                        conditions.push(format!("{} = {}", prop_sql, val_sql));
                    }
                }
            }

            prev_var = actual_target_var;
            prev_raw_var = raw_target_var;
            prev_is_outer = target_is_outer;
        }

        (ctes, from_joins, conditions)
    }

    pub(crate) fn has_aggregation(&self, expr: &Expr<'_>) -> bool {
        match expr {
            Expr::FunctionCall { name, args, .. } => {
                if matches!(
                    name.to_ascii_lowercase().as_str(),
                    "count" | "collect" | "sum" | "avg" | "min" | "max"
                ) {
                    return true;
                }
                args.iter().any(|a| self.has_aggregation(a))
            }
            Expr::Binary { left, right, .. } => {
                self.has_aggregation(left) || self.has_aggregation(right)
            }
            Expr::Unary { operand, .. } => self.has_aggregation(operand),
            Expr::List(items) => items.iter().any(|it| self.has_aggregation(it)),
            Expr::ListSlice { list, from, to } => {
                self.has_aggregation(list)
                    || from.as_deref().is_some_and(|f| self.has_aggregation(f))
                    || to.as_deref().is_some_and(|t| self.has_aggregation(t))
            }
            Expr::Case {
                test,
                when_branches,
                else_expr,
            } => {
                test.as_deref().is_some_and(|t| self.has_aggregation(t))
                    || else_expr.as_deref().is_some_and(|e| self.has_aggregation(e))
                    || when_branches
                        .iter()
                        .any(|w| self.has_aggregation(&w.when) || self.has_aggregation(&w.then))
            }
            Expr::ListComprehension {
                list,
                filter,
                projection,
                ..
            } => {
                self.has_aggregation(list)
                    || filter.as_deref().is_some_and(|f| self.has_aggregation(f))
                    || projection
                        .as_deref()
                        .is_some_and(|p| self.has_aggregation(p))
            }
            Expr::ListPredicate {
                list, predicate, ..
            } => self.has_aggregation(list) || self.has_aggregation(predicate),
            Expr::Reduce {
                initial,
                list,
                expression,
                ..
            } => {
                self.has_aggregation(initial)
                    || self.has_aggregation(list)
                    || self.has_aggregation(expression)
            }
            Expr::Map(entries) => entries.iter().any(|(_, v)| self.has_aggregation(v)),
            Expr::MapProjection { base, elements } => {
                self.has_aggregation(base)
                    || elements
                        .iter()
                        .any(|el| el.value.as_ref().is_some_and(|v| self.has_aggregation(v)))
            }
            _ => false,
        }
    }

    pub(crate) fn get_referenced_identifiers<'b>(&self, expr: &'b Expr<'b>) -> FxHashSet<&'b str> {
        let mut set = FxHashSet::default();
        self.collect_identifiers(expr, &mut set);
        set
    }

    pub(crate) fn collect_identifiers<'b>(&self, expr: &'b Expr<'b>, set: &mut FxHashSet<&'b str>) {
        match expr {
            Expr::Identifier(name) => {
                set.insert(name.as_ref());
            }
            Expr::PropertyAccess { variable, .. } => {
                set.insert(variable.as_ref());
            }
            Expr::Binary { left, right, .. } => {
                self.collect_identifiers(left, set);
                self.collect_identifiers(right, set);
            }
            Expr::Unary { operand, .. } => self.collect_identifiers(operand, set),
            Expr::FunctionCall { args, .. } => {
                for a in args {
                    self.collect_identifiers(a, set);
                }
            }
            Expr::List(items) => {
                for a in items {
                    self.collect_identifiers(a, set);
                }
            }
            Expr::ListSlice { list, from, to } => {
                self.collect_identifiers(list, set);
                if let Some(f) = from {
                    self.collect_identifiers(f, set);
                }
                if let Some(t) = to {
                    self.collect_identifiers(t, set);
                }
            }
            Expr::Case {
                test,
                when_branches,
                else_expr,
            } => {
                if let Some(t) = test {
                    self.collect_identifiers(t, set);
                }
                for w in when_branches {
                    self.collect_identifiers(&w.when, set);
                    self.collect_identifiers(&w.then, set);
                }
                if let Some(e) = else_expr {
                    self.collect_identifiers(e, set);
                }
            }
            Expr::ListComprehension {
                list,
                filter,
                projection,
                ..
            } => {
                self.collect_identifiers(list, set);
                if let Some(f) = filter {
                    self.collect_identifiers(f, set);
                }
                if let Some(p) = projection {
                    self.collect_identifiers(p, set);
                }
            }
            Expr::ListPredicate {
                list, predicate, ..
            } => {
                self.collect_identifiers(list, set);
                self.collect_identifiers(predicate, set);
            }
            Expr::Reduce {
                initial,
                list,
                expression,
                ..
            } => {
                self.collect_identifiers(initial, set);
                self.collect_identifiers(list, set);
                self.collect_identifiers(expression, set);
            }
            Expr::Map(entries) => {
                for (_, v) in entries {
                    self.collect_identifiers(v, set);
                }
            }
            Expr::MapProjection { base, elements } => {
                self.collect_identifiers(base, set);
                for el in elements {
                    if let Some(ref v) = el.value {
                        self.collect_identifiers(v, set);
                    }
                }
            }
            Expr::HasLabel { node, .. } => self.collect_identifiers(node, set),
            Expr::PatternComprehension {
                path,
                filter,
                projection,
            } => {
                if !path.head.variable.is_empty() {
                    set.insert(path.head.variable.as_ref());
                }
                for elem in &path.chain {
                    if !elem.relationship.variable.is_empty() {
                        set.insert(elem.relationship.variable.as_ref());
                    }
                    if !elem.target.variable.is_empty() {
                        set.insert(elem.target.variable.as_ref());
                    }
                }
                if let Some(f) = filter {
                    self.collect_identifiers(f, set);
                }
                self.collect_identifiers(projection, set);
            }
            Expr::ExistsSubquery {
                matches,
                r#where,
                full_query,
            }
            | Expr::CountSubquery {
                matches,
                r#where,
                full_query,
            } => self.collect_subquery_identifiers(
                full_query.as_deref(),
                matches,
                r#where.as_deref(),
                set,
            ),
            Expr::Pattern(path) => {
                if !path.head.variable.is_empty() {
                    set.insert(path.head.variable.as_ref());
                }
                for (_, v) in &path.head.properties {
                    self.collect_identifiers(v, set);
                }
                for elem in &path.chain {
                    if !elem.relationship.variable.is_empty() {
                        set.insert(elem.relationship.variable.as_ref());
                    }
                    for (_, v) in &elem.relationship.properties {
                        self.collect_identifiers(v, set);
                    }
                    if !elem.target.variable.is_empty() {
                        set.insert(elem.target.variable.as_ref());
                    }
                    for (_, v) in &elem.target.properties {
                        self.collect_identifiers(v, set);
                    }
                }
            }
            _ => {}
        }
    }

    fn collect_subquery_identifiers<'b>(
        &self,
        sub_query: Option<&'b Query<'b>>,
        matches: &'b [MatchClause<'b>],
        where_expr: Option<&'b Expr<'b>>,
        set: &mut FxHashSet<&'b str>,
    ) {
        for m in matches {
            for p in &m.paths {
                if !p.head.variable.is_empty() {
                    set.insert(p.head.variable.as_ref());
                }
                for elem in &p.chain {
                    if !elem.relationship.variable.is_empty() {
                        set.insert(elem.relationship.variable.as_ref());
                    }
                    if !elem.target.variable.is_empty() {
                        set.insert(elem.target.variable.as_ref());
                    }
                }
            }
            if let Some(ref mw) = m.r#where {
                self.collect_identifiers(mw, set);
            }
        }
        if let Some(w) = where_expr {
            self.collect_identifiers(w, set);
        }
        if let Some(sq) = sub_query {
            for m in &sq.matches {
                for p in &m.paths {
                    if !p.head.variable.is_empty() {
                        set.insert(p.head.variable.as_ref());
                    }
                    for elem in &p.chain {
                        if !elem.relationship.variable.is_empty() {
                            set.insert(elem.relationship.variable.as_ref());
                        }
                        if !elem.target.variable.is_empty() {
                            set.insert(elem.target.variable.as_ref());
                        }
                    }
                }
                if let Some(ref mw) = m.r#where {
                    self.collect_identifiers(mw, set);
                }
            }
            if let Some(ref sw) = sq.r#where {
                self.collect_identifiers(sw, set);
            }
        }
    }
}


fn reverse_path_pattern<'a>(path: &PathPattern<'a>) -> PathPattern<'a> {
    let Some(last_elem) = path.chain.last() else {
        return path.clone();
    };
    let new_head = last_elem.target.clone();
    let mut new_chain = Vec::with_capacity(path.chain.len());
    for i in (0..path.chain.len()).rev() {
        let mut rel = path.chain[i].relationship.clone();
        rel.direction = match rel.direction {
            Direction::Outgoing => Direction::Incoming,
            Direction::Incoming => Direction::Outgoing,
            Direction::Undirected => Direction::Undirected,
        };
        let target = if i == 0 {
            path.head.clone()
        } else {
            path.chain[i - 1].target.clone()
        };
        new_chain.push(PathElement {
            relationship: rel,
            target,
        });
    }
    PathPattern {
        head: new_head,
        chain: new_chain,
        path_variable: path.path_variable.clone(),
        is_shortest_path: path.is_shortest_path,
        is_all_shortest_paths: path.is_all_shortest_paths,
    }
}
