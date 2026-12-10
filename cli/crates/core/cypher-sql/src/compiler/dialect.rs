use std::sync::{Arc, LazyLock};

use super::templates::{
    render_collect_subquery, render_list_comprehension, render_quantifier, render_subquery_ctes,
    ListCompModel, QuantifierModel, SubqueryModel,
};

/// Key-value pair for JSON object / map constructors.
#[derive(Debug, Clone)]
pub struct KeyValuePair {
    pub key: String,
    pub value: String,
}

/// Abstracts SQL differences between database engines (SQLite, ClickHouse, PostgreSQL).
pub trait Dialect: Send + Sync + std::fmt::Debug {
    fn name(&self) -> &'static str;
    fn json_extract(&self, column: &str, property: &str) -> String;
    fn json_extract_number(&self, column: &str, property: &str) -> String;
    fn array_agg(&self, expr: &str, filter: &str, distinct: bool) -> String;
    fn array_literal(&self, items: &[String]) -> String;
    fn json_valid(&self, expr: &str) -> String;
    fn array_length(&self, expr: &str) -> String;
    fn param_placeholder(&self, name: &str, index: usize) -> String;
    fn render_collect_subquery(&self, m: &SubqueryModel) -> String;
    fn render_quantifier(&self, m: &QuantifierModel) -> String;
    fn render_list_comprehension(&self, m: &ListCompModel) -> String;
    fn in_array(&self, val: &str, list: &str) -> String;
    fn json_object(&self, pairs: &[KeyValuePair]) -> String;
    fn render_unwind(&self, expr: &str, alias: &str, is_first: bool) -> (String, &'static str);
}

// --- SQLite Dialect ---

#[derive(Debug, Clone, Copy, Default)]
pub struct SqliteDialect;

static SQLITE_DIALECT: LazyLock<Arc<dyn Dialect>> = LazyLock::new(|| Arc::new(SqliteDialect));
static CLICKHOUSE_DIALECT: LazyLock<Arc<dyn Dialect>> =
    LazyLock::new(|| Arc::new(ClickHouseDialect));
static POSTGRES_DIALECT: LazyLock<Arc<dyn Dialect>> = LazyLock::new(|| Arc::new(PostgresDialect));

pub fn sqlite_dialect() -> Arc<dyn Dialect> {
    Arc::clone(&SQLITE_DIALECT)
}

fn escape_sql_single_quote(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('\'') {
        std::borrow::Cow::Borrowed(s)
    } else {
        std::borrow::Cow::Owned(s.replace('\'', "''"))
    }
}

fn escape_sqlite_json_path_prop(property: &str) -> String {
    if !property.is_empty()
        && property
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return format!("'$.{}'", property);
    }
    let mut out = String::with_capacity(property.len() + 8);
    out.push_str("'$." );
    out.push('"');
    for ch in property.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\'' => out.push_str("''"),
            _ => out.push(ch),
        }
    }
    out.push_str("\"'");
    out
}

fn escape_clickhouse_str(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('\'') && !s.contains('\\') {
        std::borrow::Cow::Borrowed(s)
    } else {
        std::borrow::Cow::Owned(s.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

impl Dialect for SqliteDialect {
    fn name(&self) -> &'static str {
        "sqlite"
    }

    #[inline]
    fn json_extract(&self, column: &str, property: &str) -> String {
        let path = escape_sqlite_json_path_prop(property);
        let mut s = String::with_capacity(column.len() + path.len() + 16);
        s.push_str("json_extract(");
        s.push_str(column);
        s.push_str(", ");
        s.push_str(&path);
        s.push(')');
        s
    }

    #[inline]
    fn json_extract_number(&self, column: &str, property: &str) -> String {
        self.json_extract(column, property)
    }

    fn array_agg(&self, expr: &str, filter: &str, distinct: bool) -> String {
        let d = if distinct { "DISTINCT " } else { "" };
        if !filter.is_empty() {
            format!("json_group_array({}{}) FILTER (WHERE {})", d, expr, filter)
        } else {
            format!("json_group_array({}{})", d, expr)
        }
    }

    fn array_literal(&self, items: &[String]) -> String {
        format!("json_array({})", items.join(", "))
    }

    fn json_valid(&self, expr: &str) -> String {
        format!("json_valid({})", expr)
    }

    fn array_length(&self, expr: &str) -> String {
        format!(
            "CASE WHEN json_valid({}) THEN json_array_length({}) ELSE length({}) END",
            expr, expr, expr
        )
    }

    fn param_placeholder(&self, name: &str, _index: usize) -> String {
        format!("@{}", name)
    }

    fn render_collect_subquery(&self, m: &SubqueryModel) -> String {
        render_collect_subquery(m)
    }

    fn render_quantifier(&self, m: &QuantifierModel) -> String {
        render_quantifier(m)
    }

    fn render_list_comprehension(&self, m: &ListCompModel) -> String {
        render_list_comprehension(m)
    }

    fn in_array(&self, val: &str, list: &str) -> String {
        format!("{} IN (SELECT value FROM json_each({}))", val, list)
    }

    fn json_object(&self, pairs: &[KeyValuePair]) -> String {
        let parts: Vec<String> = pairs
            .iter()
            .flat_map(|p| {
                [
                    format!("'{}'", escape_sql_single_quote(&p.key)),
                    p.value.clone(),
                ]
            })
            .collect();
        format!("json_object({})", parts.join(", "))
    }

    fn render_unwind(&self, expr: &str, _alias: &str, is_first: bool) -> (String, &'static str) {
        let tbl = format!("json_each({})", expr);
        if is_first {
            (tbl, "")
        } else {
            (tbl, "CROSS JOIN")
        }
    }
}

// --- ClickHouse Dialect ---

#[derive(Debug, Clone, Copy, Default)]
pub struct ClickHouseDialect;

pub fn clickhouse_dialect() -> Arc<dyn Dialect> {
    Arc::clone(&CLICKHOUSE_DIALECT)
}

impl Dialect for ClickHouseDialect {
    fn name(&self) -> &'static str {
        "clickhouse"
    }

    fn json_extract(&self, column: &str, property: &str) -> String {
        format!(
            "JSONExtractString({}, '{}')",
            column,
            escape_clickhouse_str(property)
        )
    }

    fn json_extract_number(&self, column: &str, property: &str) -> String {
        format!(
            "JSONExtractFloat({}, '{}')",
            column,
            escape_clickhouse_str(property)
        )
    }

    fn array_agg(&self, expr: &str, filter: &str, distinct: bool) -> String {
        if distinct {
            if !filter.is_empty() {
                format!("groupArrayDistinctIf({}, {})", expr, filter)
            } else {
                format!("groupArrayDistinct({})", expr)
            }
        } else if !filter.is_empty() {
            format!("groupArrayIf({}, {})", expr, filter)
        } else {
            format!("groupArray({})", expr)
        }
    }

    fn array_literal(&self, items: &[String]) -> String {
        format!("[{}]", items.join(", "))
    }

    fn json_valid(&self, expr: &str) -> String {
        format!("isValidJSON({})", expr)
    }

    fn array_length(&self, expr: &str) -> String {
        format!("length({})", expr)
    }

    fn param_placeholder(&self, name: &str, _index: usize) -> String {
        format!("{{{}:String}}", name)
    }

    fn in_array(&self, val: &str, list: &str) -> String {
        let trimmed = list.trim();
        if trimmed.starts_with('[') {
            format!("has({}, {})", trimmed, val)
        } else {
            format!(
                "has(JSONExtract({}, 'Array(String)'), toString({}))",
                list, val
            )
        }
    }

    fn render_collect_subquery(&self, m: &SubqueryModel) -> String {
        let cte_prefix = render_subquery_ctes(&m.ctes);
        let d = if m.distinct { "Distinct" } else { "" };
        let agg = format!(
            "groupArray{}If({}, {} != '')",
            d, m.projection, m.projection
        );
        let where_clause = if m.r#where.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", m.r#where)
        };
        format!(
            "({}SELECT {} FROM {}{})",
            cte_prefix, agg, m.from_joins, where_clause
        )
    }

    fn render_quantifier(&self, m: &QuantifierModel) -> String {
        let src = format!(
            "(SELECT arrayJoin(JSONExtract({}, 'Array(String)')) AS {})",
            m.list, m.var
        );
        match m.quantifier.as_str() {
            "none" => format!("(NOT EXISTS (SELECT 1 FROM {} WHERE {}))", src, m.predicate),
            "all" => format!(
                "(NOT EXISTS (SELECT 1 FROM {} WHERE NOT ({})))",
                src, m.predicate
            ),
            "single" => format!(
                "((SELECT count(1) FROM {} WHERE {}) = 1)",
                src, m.predicate
            ),
            _ => format!("(EXISTS (SELECT 1 FROM {} WHERE {}))", src, m.predicate),
        }
    }

    fn render_list_comprehension(&self, m: &ListCompModel) -> String {
        let filter = if m.filter.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", m.filter)
        };
        format!(
            "(SELECT groupArray({}) FROM (SELECT arrayJoin(JSONExtract({}, 'Array(String)')) AS {}){})",
            m.projection, m.list, m.var, filter
        )
    }

    fn json_object(&self, pairs: &[KeyValuePair]) -> String {
        let parts: Vec<String> = pairs
            .iter()
            .flat_map(|p| {
                [
                    format!("'{}'", escape_clickhouse_str(&p.key)),
                    format!("toString({})", p.value),
                ]
            })
            .collect();
        format!("map({})", parts.join(", "))
    }

    fn render_unwind(&self, expr: &str, alias: &str, is_first: bool) -> (String, &'static str) {
        let subq = format!("(SELECT arrayJoin({}) AS {})", expr, alias);
        if is_first {
            (subq, "")
        } else {
            (subq, "CROSS JOIN")
        }
    }
}

// --- PostgreSQL Dialect ---

#[derive(Debug, Clone, Copy, Default)]
pub struct PostgresDialect;

pub fn postgres_dialect() -> Arc<dyn Dialect> {
    Arc::clone(&POSTGRES_DIALECT)
}

impl Dialect for PostgresDialect {
    fn name(&self) -> &'static str {
        "postgres"
    }

    fn json_extract(&self, column: &str, property: &str) -> String {
        format!(
            "(({})::jsonb->>'{}')",
            column,
            escape_sql_single_quote(property)
        )
    }

    fn json_extract_number(&self, column: &str, property: &str) -> String {
        format!(
            "CAST((({})::jsonb->>'{}') AS DOUBLE PRECISION)",
            column,
            escape_sql_single_quote(property)
        )
    }

    fn array_agg(&self, expr: &str, filter: &str, distinct: bool) -> String {
        let d = if distinct { "DISTINCT " } else { "" };
        if !filter.is_empty() {
            format!(
                "COALESCE(jsonb_agg({}{}) FILTER (WHERE {}), '[]'::jsonb)",
                d, expr, filter
            )
        } else {
            format!("COALESCE(jsonb_agg({}{}), '[]'::jsonb)", d, expr)
        }
    }

    fn array_literal(&self, items: &[String]) -> String {
        format!("jsonb_build_array({})", items.join(", "))
    }

    fn json_valid(&self, expr: &str) -> String {
        format!("(pg_typeof({})::text IN ('json', 'jsonb'))", expr)
    }

    fn array_length(&self, expr: &str) -> String {
        format!(
            "CASE WHEN jsonb_typeof(to_jsonb({})) = 'array' THEN jsonb_array_length(to_jsonb({})) ELSE length(({})::text) END",
            expr, expr, expr
        )
    }

    fn param_placeholder(&self, _name: &str, index: usize) -> String {
        format!("${}", index)
    }

    fn in_array(&self, val: &str, list: &str) -> String {
        format!(
            "CAST({} AS TEXT) IN (SELECT jsonb_array_elements_text(({})::jsonb))",
            val, list
        )
    }

    fn render_collect_subquery(&self, m: &SubqueryModel) -> String {
        let cte_prefix = render_subquery_ctes(&m.ctes);
        let d = if m.distinct { "DISTINCT " } else { "" };
        let where_clause = if m.r#where.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", m.r#where)
        };
        format!(
            "({}SELECT COALESCE(jsonb_agg({}{}) FILTER (WHERE {} IS NOT NULL), '[]'::jsonb) FROM {}{})",
            cte_prefix, d, m.projection, m.projection, m.from_joins, where_clause
        )
    }

    fn render_quantifier(&self, m: &QuantifierModel) -> String {
        let from = format!(
            "jsonb_array_elements_text(CASE WHEN jsonb_typeof(({})::jsonb) = 'array' THEN ({})::jsonb ELSE '[]'::jsonb END) AS {}(value)",
            m.list, m.list, m.var
        );
        match m.quantifier.as_str() {
            "none" => format!("(NOT EXISTS (SELECT 1 FROM {} WHERE {}))", from, m.predicate),
            "all" => format!(
                "(NOT EXISTS (SELECT 1 FROM {} WHERE NOT ({})))",
                from, m.predicate
            ),
            "single" => format!(
                "((SELECT COUNT(1) FROM {} WHERE {}) = 1)",
                from, m.predicate
            ),
            _ => format!("(EXISTS (SELECT 1 FROM {} WHERE {}))", from, m.predicate),
        }
    }

    fn render_list_comprehension(&self, m: &ListCompModel) -> String {
        let from = format!(
            "jsonb_array_elements_text(CASE WHEN jsonb_typeof(({})::jsonb) = 'array' THEN ({})::jsonb ELSE '[]'::jsonb END) AS {}(value)",
            m.list, m.list, m.var
        );
        let filter = if m.filter.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", m.filter)
        };
        format!(
            "(SELECT COALESCE(jsonb_agg({}), '[]'::jsonb) FROM {}{})",
            m.projection, from, filter
        )
    }

    fn json_object(&self, pairs: &[KeyValuePair]) -> String {
        let parts: Vec<String> = pairs
            .iter()
            .flat_map(|p| [format!("'{}'", p.key), p.value.clone()])
            .collect();
        format!("jsonb_build_object({})", parts.join(", "))
    }

    fn render_unwind(&self, expr: &str, _alias: &str, is_first: bool) -> (String, &'static str) {
        let tbl = format!(
            "(SELECT jsonb_array_elements_text(({})::jsonb) AS value)",
            expr
        );
        if is_first {
            (tbl, "")
        } else {
            (tbl, "CROSS JOIN LATERAL")
        }
    }
}
