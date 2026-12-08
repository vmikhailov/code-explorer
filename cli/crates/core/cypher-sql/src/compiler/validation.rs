use crate::ast::*;
use crate::error::{CypherError, Result};

use super::schema::SchemaConfig;

/// Checks if an identifier contains only valid ASCII alphanumeric and underscore characters
/// and starts with an ASCII letter or underscore.
pub fn is_safe_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Returns an error if the identifier contains invalid or potentially unsafe characters.
pub fn validate_identifier(kind: &str, name: &str) -> Result<()> {
    if !is_safe_identifier(name) {
        return Err(CypherError::Validation(format!(
            "invalid {} identifier {:?}: only alphanumeric characters and underscores are permitted",
            kind, name
        )));
    }
    Ok(())
}

/// Escapes single quotes in SQL string literals.
pub fn sanitize_sql_literal(s: &str) -> String {
    s.replace('\'', "''")
}

pub fn validate_query(schema: &SchemaConfig, q: &Query<'_>) -> Result<()> {
    for (prop, col) in &schema.node_promoted_props {
        validate_identifier("promoted node property", prop)?;
        validate_identifier("promoted node column", col)?;
    }
    for (prop, col) in &schema.edge_promoted_props {
        validate_identifier("promoted edge property", prop)?;
        validate_identifier("promoted edge column", col)?;
    }

    for m in &q.matches {
        validate_match(m)?;
    }
    for w in &q.with_clauses {
        validate_with(w)?;
    }
    for u in &q.unwinds {
        validate_identifier("alias", &u.alias)?;
        validate_expr(&u.expression)?;
    }
    for call in &q.calls {
        validate_query(schema, &call.subquery)?;
    }
    for u in &q.unions {
        validate_query(schema, &u.query)?;
    }
    if let Some(ref w) = q.r#where {
        validate_expr(w)?;
    }
    for item in &q.return_clause.items {
        if !item.alias.is_empty() {
            validate_identifier("alias", &item.alias)?;
        }
        validate_expr(&item.expression)?;
    }
    for ob in &q.order_by {
        validate_expr(&ob.expression)?;
    }
    if let Some(ref s) = q.skip {
        validate_expr(s)?;
    }
    if let Some(ref l) = q.limit {
        validate_expr(l)?;
    }
    Ok(())
}

fn validate_match(m: &MatchClause<'_>) -> Result<()> {
    for p in &m.paths {
        validate_path_pattern(p)?;
    }
    if let Some(ref w) = m.r#where {
        validate_expr(w)?;
    }
    Ok(())
}

fn validate_with(w: &WithClause<'_>) -> Result<()> {
    for item in &w.items {
        if !item.alias.is_empty() {
            validate_identifier("alias", &item.alias)?;
        }
        validate_expr(&item.expression)?;
    }
    if let Some(ref wh) = w.r#where {
        validate_expr(wh)?;
    }
    for ob in &w.order_by {
        validate_expr(&ob.expression)?;
    }
    if let Some(ref s) = w.skip {
        validate_expr(s)?;
    }
    if let Some(ref l) = w.limit {
        validate_expr(l)?;
    }
    Ok(())
}

fn validate_path_pattern(p: &PathPattern<'_>) -> Result<()> {
    validate_node_pattern(&p.head)?;
    for elem in &p.chain {
        validate_rel_pattern(&elem.relationship)?;
        validate_node_pattern(&elem.target)?;
    }
    Ok(())
}

fn validate_node_pattern(node: &NodePattern<'_>) -> Result<()> {
    if !node.variable.is_empty() {
        validate_identifier("variable", &node.variable)?;
    }
    for l in &node.labels {
        validate_identifier("label", l)?;
    }
    for (k, v) in &node.properties {
        validate_identifier("property", k)?;
        validate_expr(v)?;
    }
    Ok(())
}

fn validate_rel_pattern(rel: &RelationshipPattern<'_>) -> Result<()> {
    if let Some(min) = rel.min_hops {
        if min < 0 {
            return Err(CypherError::Validation(
                "negative variable-length relationship bounds are invalid".to_string(),
            ));
        }
    }
    if !rel.variable.is_empty() {
        validate_identifier("variable", &rel.variable)?;
    }
    for t in &rel.types {
        validate_identifier("relationship type", t)?;
    }
    for (k, v) in &rel.properties {
        validate_identifier("property", k)?;
        validate_expr(v)?;
    }
    Ok(())
}

fn validate_expr(expr: &Expr<'_>) -> Result<()> {
    match expr {
        Expr::Identifier(name) => validate_identifier("variable", name),
        Expr::PropertyAccess { variable, property } => {
            if !variable.is_empty() {
                validate_identifier("variable", variable)?;
            }
            validate_identifier("property", property)
        }
        Expr::Parameter(name) => validate_identifier("parameter", name),
        Expr::FunctionCall { name, args, .. } => {
            validate_identifier("function", name)?;
            for arg in args {
                validate_expr(arg)?;
            }
            Ok(())
        }
        Expr::Binary { left, right, .. } => {
            validate_expr(left)?;
            validate_expr(right)
        }
        Expr::Unary { operand, .. } => validate_expr(operand),
        Expr::List(items) => {
            for item in items {
                validate_expr(item)?;
            }
            Ok(())
        }
        Expr::Map(entries) => {
            for (k, v) in entries {
                validate_identifier("property", k)?;
                validate_expr(v)?;
            }
            Ok(())
        }
        Expr::Pattern(path) => validate_path_pattern(path),
        Expr::PatternComprehension {
            path,
            filter,
            projection,
        } => {
            validate_path_pattern(path)?;
            if let Some(f) = filter {
                validate_expr(f)?;
            }
            validate_expr(projection)
        }
        Expr::ListPredicate {
            variable,
            list,
            predicate,
            ..
        } => {
            if !variable.is_empty() {
                validate_identifier("variable", variable)?;
            }
            validate_expr(list)?;
            validate_expr(predicate)
        }
        Expr::ListComprehension {
            variable,
            list,
            filter,
            projection,
        } => {
            if !variable.is_empty() {
                validate_identifier("variable", variable)?;
            }
            validate_expr(list)?;
            if let Some(f) = filter {
                validate_expr(f)?;
            }
            if let Some(p) = projection {
                validate_expr(p)?;
            }
            Ok(())
        }
        Expr::Case {
            test,
            when_branches,
            else_expr,
        } => {
            if let Some(t) = test {
                validate_expr(t)?;
            }
            for b in when_branches {
                validate_expr(&b.when)?;
                validate_expr(&b.then)?;
            }
            if let Some(el) = else_expr {
                validate_expr(el)?;
            }
            Ok(())
        }
        Expr::HasLabel { node, label } => {
            validate_expr(node)?;
            validate_identifier("label", label)
        }
        Expr::MapProjection { base, elements } => {
            validate_expr(base)?;
            for elem in elements {
                if !elem.is_all_props {
                    validate_identifier("property", &elem.property_name)?;
                    if let Some(ref val) = elem.value {
                        validate_expr(val)?;
                    }
                }
            }
            Ok(())
        }
        Expr::Reduce {
            accumulator,
            initial,
            variable,
            list,
            expression,
        } => {
            validate_identifier("variable", accumulator)?;
            validate_identifier("variable", variable)?;
            validate_expr(initial)?;
            validate_expr(list)?;
            validate_expr(expression)
        }
        Expr::ListSlice { list, from, to } => {
            validate_expr(list)?;
            if let Some(f) = from {
                validate_expr(f)?;
            }
            if let Some(t) = to {
                validate_expr(t)?;
            }
            Ok(())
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
        } => {
            if let Some(fq) = full_query {
                validate_query(&SchemaConfig::default(), fq)?;
                return Ok(());
            }
            for m in matches {
                validate_match(m)?;
            }
            if let Some(w) = r#where {
                validate_expr(w)?;
            }
            Ok(())
        }
        Expr::Literal(_) | Expr::Wildcard => Ok(()),
    }
}
