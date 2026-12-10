use rustc_hash::FxHashSet;

use crate::ast::*;

use super::compiler::Compiler;
use super::templates::{render_count_subquery, SubqueryModel};

#[derive(Debug, Clone)]
pub(crate) struct DecomposedBranch {
    pub match_idx: usize,
    pub root_var: String,
    pub is_compiled: bool,
}

impl<'a> Compiler<'a> {
    pub(crate) fn detect_decomposed_optional_matches(&mut self, query: &'a Query<'a>) {
        let optional_count = query.matches.iter().filter(|m| m.is_optional).count();
        if optional_count < 2 {
            return;
        }

        let min_eligible_match_idx = if !query.clause_order.is_empty() {
            let last_barrier = query.clause_order.iter().rposition(|c| {
                matches!(
                    c,
                    ClauseRef::With(_) | ClauseRef::Unwind(_) | ClauseRef::Call(_)
                )
            });
            match last_barrier {
                Some(pos) => query.clause_order[..pos]
                    .iter()
                    .filter(|c| matches!(c, ClauseRef::Match(_)))
                    .count(),
                None => 0,
            }
        } else {
            0
        };

        let mut declared_so_far: FxHashSet<&str> = FxHashSet::default();
        for (idx, m) in query.matches.iter().enumerate() {
            if !m.is_optional || idx < min_eligible_match_idx {
                for path in &m.paths {
                    if !path.head.variable.is_empty() {
                        declared_so_far.insert(path.head.variable.as_ref());
                    }
                    for elem in &path.chain {
                        if !elem.relationship.variable.is_empty() {
                            declared_so_far.insert(elem.relationship.variable.as_ref());
                        }
                        if !elem.target.variable.is_empty() {
                            declared_so_far.insert(elem.target.variable.as_ref());
                        }
                    }
                }
            }
        }

        let mut candidate_branches: Vec<(usize, &str, Vec<&str>)> = Vec::new();

        for (match_idx, m) in query.matches.iter().enumerate() {
            if match_idx < min_eligible_match_idx || !m.is_optional || m.paths.len() != 1 {
                continue;
            }
            let path = &m.paths[0];
            let head_var = path.head.variable.as_ref();
            if head_var.is_empty() || !declared_so_far.contains(head_var) || path.chain.is_empty() {
                continue;
            }

            let mut introduced: Vec<&str> = Vec::new();
            let mut references_other_optional = false;

            for elem in &path.chain {
                if !elem.relationship.variable.is_empty() {
                    let v = elem.relationship.variable.as_ref();
                    if declared_so_far.contains(v) {
                        references_other_optional = true;
                    } else if !introduced.contains(&v) {
                        introduced.push(v);
                    }
                }
                if !elem.target.variable.is_empty() {
                    let v = elem.target.variable.as_ref();
                    if declared_so_far.contains(v) {
                        references_other_optional = true;
                    } else if !introduced.contains(&v) {
                        introduced.push(v);
                    }
                }
            }

            if references_other_optional || introduced.is_empty() {
                continue;
            }

            let all_aggregated = introduced
                .iter()
                .all(|&v| !has_variable_outside_aggregation(query, match_idx, v));

            if all_aggregated {
                candidate_branches.push((match_idx, head_var, introduced));
            }
        }

        if candidate_branches.len() >= 2 {
            for (match_idx, head_var, introduced) in candidate_branches {
                let idx = self.decomposed_branches.len();
                for v in introduced {
                    self.decomposed_var_to_idx.insert(v.to_string(), idx);
                }
                self.decomposed_branches.push(DecomposedBranch {
                    match_idx,
                    root_var: head_var.to_string(),
                    is_compiled: false,
                });
            }
        }
    }

    pub(crate) fn is_match_decomposed(&self, m: &MatchClause<'_>) -> bool {
        if !m.is_optional || self.decomposed_var_to_idx.is_empty() {
            return false;
        }
        for path in &m.paths {
            for elem in &path.chain {
                if !elem.target.variable.is_empty()
                    && self
                        .decomposed_var_to_idx
                        .contains_key(elem.target.variable.as_ref())
                {
                    return true;
                }
                if !elem.relationship.variable.is_empty()
                    && self
                        .decomposed_var_to_idx
                        .contains_key(elem.relationship.variable.as_ref())
                {
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn try_compile_decomposed_aggregation(
        &mut self,
        name: &str,
        is_distinct: bool,
        args: &[Expr<'a>],
    ) -> Option<String> {
        if args.len() != 1 || self.decomposed_var_to_idx.is_empty() {
            return None;
        }

        let referenced = self.get_referenced_identifiers(&args[0]);
        let branch_idx = referenced
            .iter()
            .find_map(|&id| self.decomposed_var_to_idx.get(id).copied())?;

        let match_idx = self.decomposed_branches[branch_idx].match_idx;
        let branch_match = &self.query.matches[match_idx];
        let branch_path = &branch_match.paths[0];

        let (ctes, from_joins, mut conditions) = self.build_subquery_path(branch_path, "_dec");

        let mut added_nodes: Vec<&str> = Vec::new();
        let mut added_rels: Vec<&str> = Vec::new();

        if !branch_path.head.variable.is_empty()
            && !self
                .declared_nodes
                .contains(branch_path.head.variable.as_ref())
        {
            self.declared_nodes
                .insert(branch_path.head.variable.to_string());
            added_nodes.push(branch_path.head.variable.as_ref());
        }

        for elem in &branch_path.chain {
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
                && !self
                    .declared_nodes
                    .contains(elem.target.variable.as_ref())
            {
                self.declared_nodes
                    .insert(elem.target.variable.to_string());
                added_nodes.push(elem.target.variable.as_ref());
            }
        }

        if let Some(ref w) = branch_match.r#where
            && let Ok(w_sql) = self.visit_expression(w)
                && !w_sql.is_empty() {
                    conditions.push(w_sql);
                }

        let proj_sql = self.visit_expression(&args[0]).unwrap_or_default();

        for n in added_nodes {
            self.declared_nodes.remove(n);
        }
        for r in added_rels {
            self.declared_rels.remove(r);
        }

        let where_sql = conditions.join(" AND ");
        self.decomposed_branches[branch_idx].is_compiled = true;

        if name.eq_ignore_ascii_case("collect") {
            return Some(self.schema.dialect.render_collect_subquery(&SubqueryModel {
                ctes,
                distinct: is_distinct,
                projection: proj_sql,
                target: String::new(),
                from_joins,
                r#where: where_sql,
            }));
        }

        if name.eq_ignore_ascii_case("count") {
            let count_target = if matches!(args[0], Expr::Wildcard) {
                "*"
            } else {
                "1"
            };
            return Some(render_count_subquery(&SubqueryModel {
                ctes,
                distinct: is_distinct,
                projection: String::new(),
                target: count_target.to_string(),
                from_joins,
                r#where: where_sql,
            }));
        }

        None
    }
}

fn has_variable_outside_aggregation(
    query: &Query<'_>,
    current_match_idx: usize,
    var_name: &str,
) -> bool {
    for (idx, m) in query.matches.iter().enumerate() {
        if idx == current_match_idx {
            continue;
        }
        if let Some(ref w) = m.r#where
            && has_variable(w, var_name) {
                return true;
            }
        for p in &m.paths {
            if p.head.variable == var_name {
                return true;
            }
            for elem in &p.chain {
                if elem.relationship.variable == var_name || elem.target.variable == var_name {
                    return true;
                }
            }
        }
    }

    if let Some(ref w) = query.r#where
        && has_variable_outside_aggregation_expr(w, var_name, false) {
            return true;
        }

    let mut carried_aliases: FxHashSet<&str> = FxHashSet::default();
    for with in &query.with_clauses {
        if let Some(ref w) = with.r#where {
            if has_variable_outside_aggregation_expr(w, var_name, false) {
                return true;
            }
            if carried_aliases.iter().any(|&a| has_variable(w, a)) {
                return true;
            }
        }

        for item in &with.items {
            if has_variable_outside_aggregation_expr(&item.expression, var_name, false) {
                return true;
            }
            if carried_aliases
                .iter()
                .any(|&a| has_variable(&item.expression, a))
            {
                return true;
            }
            if !item.alias.is_empty() && has_variable(&item.expression, var_name) {
                carried_aliases.insert(item.alias.as_ref());
            }
        }
    }

    if !carried_aliases.is_empty() {
        for &alias in &carried_aliases {
            for item in &query.return_clause.items {
                if has_variable_outside_aggregation_expr(&item.expression, alias, false) {
                    return true;
                }
            }
        }
    }

    for item in &query.return_clause.items {
        if has_variable_outside_aggregation_expr(&item.expression, var_name, false) {
            return true;
        }
    }

    for item in &query.order_by {
        if has_variable_outside_aggregation_expr(&item.expression, var_name, false) {
            return true;
        }
    }

    false
}

fn has_variable(expr: &Expr<'_>, var_name: &str) -> bool {
    match expr {
        Expr::Identifier(name) => name.eq_ignore_ascii_case(var_name),
        Expr::PropertyAccess { variable, .. } => variable.eq_ignore_ascii_case(var_name),
        Expr::Binary { left, right, .. } => {
            has_variable(left, var_name) || has_variable(right, var_name)
        }
        Expr::Unary { operand, .. } => has_variable(operand, var_name),
        Expr::FunctionCall { args, .. } => args.iter().any(|a| has_variable(a, var_name)),
        Expr::List(items) => items.iter().any(|it| has_variable(it, var_name)),
        Expr::Map(entries) => entries.iter().any(|(_, v)| has_variable(v, var_name)),
        Expr::Case {
            test,
            when_branches,
            else_expr,
        } => {
            test.as_deref().is_some_and(|t| has_variable(t, var_name))
                || when_branches
                    .iter()
                    .any(|w| has_variable(&w.when, var_name) || has_variable(&w.then, var_name))
                || else_expr
                    .as_deref()
                    .is_some_and(|e| has_variable(e, var_name))
        }
        Expr::ListComprehension {
            list,
            filter,
            projection,
            ..
        } => {
            has_variable(list, var_name)
                || filter.as_deref().is_some_and(|f| has_variable(f, var_name))
                || projection
                    .as_deref()
                    .is_some_and(|p| has_variable(p, var_name))
        }
        Expr::ListPredicate {
            list, predicate, ..
        } => has_variable(list, var_name) || has_variable(predicate, var_name),
        Expr::ListSlice { list, from, to } => {
            has_variable(list, var_name)
                || from.as_deref().is_some_and(|f| has_variable(f, var_name))
                || to.as_deref().is_some_and(|t| has_variable(t, var_name))
        }
        Expr::Reduce {
            initial,
            list,
            expression,
            ..
        } => {
            has_variable(initial, var_name)
                || has_variable(list, var_name)
                || has_variable(expression, var_name)
        }
        Expr::MapProjection { base, elements } => {
            has_variable(base, var_name)
                || elements
                    .iter()
                    .any(|el| el.value.as_ref().is_some_and(|v| has_variable(v, var_name)))
        }
        Expr::HasLabel { node, .. } => has_variable(node, var_name),
        _ => false,
    }
}

fn has_variable_outside_aggregation_expr(expr: &Expr<'_>, var_name: &str, inside_agg: bool) -> bool {
    match expr {
        Expr::FunctionCall { name, args, .. } => {
            let next_inside =
                inside_agg || name.eq_ignore_ascii_case("collect") || name.eq_ignore_ascii_case("count");
            args.iter()
                .any(|a| has_variable_outside_aggregation_expr(a, var_name, next_inside))
        }
        Expr::Identifier(name) => name.eq_ignore_ascii_case(var_name) && !inside_agg,
        Expr::PropertyAccess { variable, .. } => {
            variable.eq_ignore_ascii_case(var_name) && !inside_agg
        }
        Expr::Binary { left, right, .. } => {
            has_variable_outside_aggregation_expr(left, var_name, inside_agg)
                || has_variable_outside_aggregation_expr(right, var_name, inside_agg)
        }
        Expr::Unary { operand, .. } => {
            has_variable_outside_aggregation_expr(operand, var_name, inside_agg)
        }
        Expr::List(items) => items
            .iter()
            .any(|it| has_variable_outside_aggregation_expr(it, var_name, inside_agg)),
        Expr::ListSlice { list, from, to } => {
            has_variable_outside_aggregation_expr(list, var_name, inside_agg)
                || from
                    .as_deref()
                    .is_some_and(|f| has_variable_outside_aggregation_expr(f, var_name, inside_agg))
                || to
                    .as_deref()
                    .is_some_and(|t| has_variable_outside_aggregation_expr(t, var_name, inside_agg))
        }
        Expr::Map(entries) => entries
            .iter()
            .any(|(_, v)| has_variable_outside_aggregation_expr(v, var_name, inside_agg)),
        Expr::Case {
            test,
            when_branches,
            else_expr,
        } => {
            test.as_deref()
                .is_some_and(|t| has_variable_outside_aggregation_expr(t, var_name, inside_agg))
                || when_branches.iter().any(|w| {
                    has_variable_outside_aggregation_expr(&w.when, var_name, inside_agg)
                        || has_variable_outside_aggregation_expr(&w.then, var_name, inside_agg)
                })
                || else_expr
                    .as_deref()
                    .is_some_and(|e| has_variable_outside_aggregation_expr(e, var_name, inside_agg))
        }
        Expr::ListComprehension {
            list,
            filter,
            projection,
            ..
        } => {
            has_variable_outside_aggregation_expr(list, var_name, inside_agg)
                || filter
                    .as_deref()
                    .is_some_and(|f| has_variable_outside_aggregation_expr(f, var_name, inside_agg))
                || projection
                    .as_deref()
                    .is_some_and(|p| has_variable_outside_aggregation_expr(p, var_name, inside_agg))
        }
        Expr::ListPredicate {
            list, predicate, ..
        } => {
            has_variable_outside_aggregation_expr(list, var_name, inside_agg)
                || has_variable_outside_aggregation_expr(predicate, var_name, inside_agg)
        }
        Expr::Reduce {
            initial,
            list,
            expression,
            ..
        } => {
            has_variable_outside_aggregation_expr(initial, var_name, inside_agg)
                || has_variable_outside_aggregation_expr(list, var_name, inside_agg)
                || has_variable_outside_aggregation_expr(expression, var_name, inside_agg)
        }
        Expr::MapProjection { base, elements } => {
            has_variable_outside_aggregation_expr(base, var_name, inside_agg)
                || elements.iter().any(|el| {
                    el.value
                        .as_ref()
                        .is_some_and(|v| has_variable_outside_aggregation_expr(v, var_name, inside_agg))
                })
        }
        Expr::HasLabel { node, .. } => {
            has_variable_outside_aggregation_expr(node, var_name, inside_agg)
        }
        _ => false,
    }
}
