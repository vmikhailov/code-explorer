/// Structured data for rendering a complete SQL query.
#[derive(Debug, Clone, Default)]
pub struct QueryModel {
    pub ctes: Vec<String>,
    pub is_distinct: bool,
    pub columns: Vec<String>,
    pub from_table: String,
    pub from_alias: String,
    pub joins: Vec<JoinModel>,
    pub r#where: String,
    pub group_by: Vec<String>,
    pub having: String,
    pub order_by: Vec<String>,
    pub limit: String,
    pub offset: String,
}

/// A single SQL JOIN clause.
#[derive(Debug, Clone)]
pub struct JoinModel {
    pub join_type: String,
    pub table: String,
    pub alias: String,
    pub on: String,
}

/// Parameters for rendering correlated subqueries.
#[derive(Debug, Clone, Default)]
pub struct SubqueryModel {
    pub ctes: Vec<String>,
    pub distinct: bool,
    pub projection: String,
    pub target: String,
    pub from_joins: String,
    pub r#where: String,
}

/// Renders an optional `WITH RECURSIVE ... ` prefix for correlated subqueries.
pub(crate) fn render_subquery_ctes(ctes: &[String]) -> String {
    if ctes.is_empty() {
        return String::new();
    }
    let mut s = String::from("WITH RECURSIVE ");
    for (i, cte) in ctes.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(cte);
    }
    s.push(' ');
    s
}

/// Parameters for rendering `any()`, `all()`, `none()`, `single()`.
#[derive(Debug, Clone, Default)]
pub struct QuantifierModel {
    pub quantifier: String,
    pub list: String,
    pub var: String,
    pub predicate: String,
}

/// Parameters for rendering list comprehensions.
#[derive(Debug, Clone, Default)]
pub struct ListCompModel {
    pub list: String,
    pub var: String,
    pub filter: String,
    pub projection: String,
}

/// Renders a full SQL query from `QueryModel`.
pub fn render_query(m: &QueryModel) -> String {
    let mut out = String::with_capacity(256);
    if !m.ctes.is_empty() {
        out.push_str("WITH RECURSIVE\n");
        for (i, cte) in m.ctes.iter().enumerate() {
            if i > 0 {
                out.push_str(",\n");
            }
            out.push_str(cte);
        }
        out.push('\n');
    }
    out.push_str("SELECT ");
    if m.is_distinct {
        out.push_str("DISTINCT ");
    }
    for (i, col) in m.columns.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(col);
    }
    if !m.from_table.is_empty() {
        out.push_str("\nFROM ");
        out.push_str(&m.from_table);
        if !m.from_alias.is_empty() {
            out.push(' ');
            out.push_str(&m.from_alias);
        }
    }
    for j in &m.joins {
        out.push('\n');
        out.push_str(&j.join_type);
        out.push(' ');
        out.push_str(&j.table);
        if !j.alias.is_empty() {
            out.push(' ');
            out.push_str(&j.alias);
        }
        if !j.on.is_empty() {
            out.push_str(" ON ");
            out.push_str(&j.on);
        }
    }
    if !m.r#where.is_empty() {
        out.push_str("\nWHERE ");
        out.push_str(&m.r#where);
    }
    if !m.group_by.is_empty() {
        out.push_str("\nGROUP BY ");
        for (i, g) in m.group_by.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(g);
        }
    }
    if !m.having.is_empty() {
        out.push_str("\nHAVING ");
        out.push_str(&m.having);
    }
    if !m.order_by.is_empty() {
        out.push_str("\nORDER BY ");
        for (i, o) in m.order_by.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(o);
        }
    }
    if !m.limit.is_empty() {
        out.push_str("\nLIMIT ");
        out.push_str(&m.limit);
    }
    if !m.offset.is_empty() {
        out.push_str("\nOFFSET ");
        out.push_str(&m.offset);
    }
    out
}

/// Renders a correlated `collect()` subquery for SQLite.
pub fn render_collect_subquery(m: &SubqueryModel) -> String {
    let cte_prefix = render_subquery_ctes(&m.ctes);
    let mut s = String::with_capacity(
        64 + cte_prefix.len() + m.projection.len() * 2 + m.from_joins.len() + m.r#where.len(),
    );
    s.push('(');
    s.push_str(&cte_prefix);
    s.push_str("SELECT json_group_array(");
    if m.distinct {
        s.push_str("DISTINCT ");
    }
    s.push_str(&m.projection);
    s.push_str(") FILTER (WHERE ");
    s.push_str(&m.projection);
    s.push_str(" IS NOT NULL) FROM ");
    s.push_str(&m.from_joins);
    if !m.r#where.is_empty() {
        s.push_str(" WHERE ");
        s.push_str(&m.r#where);
    }
    s.push(')');
    s
}

/// Renders a correlated `count()` subquery.
pub fn render_count_subquery(m: &SubqueryModel) -> String {
    let cte_prefix = render_subquery_ctes(&m.ctes);
    let mut s = String::with_capacity(
        40 + cte_prefix.len() + m.target.len() + m.from_joins.len() + m.r#where.len(),
    );
    s.push('(');
    s.push_str(&cte_prefix);
    s.push_str("SELECT COUNT(");
    if m.distinct {
        s.push_str("DISTINCT ");
    }
    s.push_str(&m.target);
    s.push_str(") FROM ");
    s.push_str(&m.from_joins);
    if !m.r#where.is_empty() {
        s.push_str(" WHERE ");
        s.push_str(&m.r#where);
    }
    s.push(')');
    s
}

/// Renders a correlated `EXISTS(...)` subquery.
pub fn render_exists_subquery(m: &SubqueryModel) -> String {
    let cte_prefix = render_subquery_ctes(&m.ctes);
    let where_clause = if m.r#where.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", m.r#where)
    };
    format!(
        "(EXISTS ({}SELECT 1 FROM {}{}))",
        cte_prefix, m.from_joins, where_clause
    )
}

/// Renders `any`/`all`/`none`/`single` quantifier expression for SQLite.
pub fn render_quantifier(m: &QuantifierModel) -> String {
    let src = format!(
        "json_each(CASE WHEN json_valid({}) THEN {} ELSE '[]' END) AS {}",
        m.list, m.list, m.var
    );
    match m.quantifier.as_str() {
        "none" => format!("(NOT EXISTS (SELECT 1 FROM {} WHERE {}))", src, m.predicate),
        "all" => format!(
            "(NOT EXISTS (SELECT 1 FROM {} WHERE NOT ({})))",
            src, m.predicate
        ),
        "single" => format!(
            "((SELECT COUNT(1) FROM {} WHERE {}) = 1)",
            src, m.predicate
        ),
        _ => format!("(EXISTS (SELECT 1 FROM {} WHERE {}))", src, m.predicate),
    }
}

/// Renders list comprehension expression for SQLite.
pub fn render_list_comprehension(m: &ListCompModel) -> String {
    let filter = if m.filter.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", m.filter)
    };
    format!(
        "(SELECT json_group_array({}) FROM json_each(CASE WHEN json_valid({}) THEN {} ELSE '[]' END) AS {}{})",
        m.projection, m.list, m.list, m.var, filter
    )
}
