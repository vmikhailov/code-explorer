//! Multi-dialect SQL table/CTE/procedure extractor backed by `tokenize_sql`.
//!
//! Ported from C# `BaseSqlParser.cs`: tracks CTE definitions (`WITH cte AS (...)`),
//! skips subqueries and table-valued functions (`ident(...)`), skips temporary tables
//! (`#temp`, `temp_*`, `tmp_*`) and privilege statements (`GRANT`/`REVOKE`/`DENY`),
//! and preserves quoted identifiers (`"order"`, `[group]`, `` `check` ``) without a
//! fragile keyword blacklist.

use ce_ontology::RelationshipKind;
use rustc_hash::FxHashSet;

use super::tokenizer::{SqlToken, SqlTokenKind, tokenize_sql};

/// A table name and access relationship (`ReadsFrom` or `WritesTo`) extracted from SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlTableOp {
    pub table_name: String,
    pub is_write: bool,
    pub rel_kind: RelationshipKind,
}

#[inline]
fn is_temp_table(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with('#')
        || lower.starts_with('@')
        || lower.starts_with("temp_")
        || lower.starts_with("tmp_")
}

#[inline]
fn is_valid_table_token(tok: SqlToken<'_>) -> bool {
    match tok.kind {
        SqlTokenKind::QuotedIdentifier => !tok.text.trim().is_empty(),
        SqlTokenKind::Identifier => {
            let t = tok.text;
            !t.is_empty()
                && !t.eq_ignore_ascii_case("dual")
                && !t.eq_ignore_ascii_case("system")
                && !is_temp_table(t)
        }
        _ => false,
    }
}

/// Reads a potentially schema/database-qualified table name (`[db.][schema.]table`),
/// returning `(table_leaf, next_index)` or `None` if the token at `pos` is a subquery,
/// table-valued function (`ident(` when `reject_fn_call` is true), keyword, or temp table.
fn read_table_name<'a>(
    tokens: &[SqlToken<'a>],
    mut pos: usize,
    reject_fn_call: bool,
) -> Option<(&'a str, usize)> {
    // Skip optional clause modifiers before table name (`ONLY`, `LATERAL`, `IF NOT EXISTS`)
    while pos < tokens.len() {
        match tokens[pos].kind {
            SqlTokenKind::Only | SqlTokenKind::Lateral => pos += 1,
            SqlTokenKind::If => {
                pos += 1;
                if pos < tokens.len() && tokens[pos].kind == SqlTokenKind::Not {
                    pos += 1;
                }
                if pos < tokens.len() && tokens[pos].kind == SqlTokenKind::Exists {
                    pos += 1;
                }
            }
            _ => break,
        }
    }
    if pos >= tokens.len() {
        return None;
    }

    let first = tokens[pos];
    if !is_valid_table_token(first) {
        return None;
    }

    // Consume qualified segments: `a.b` or `a.b.c`
    let mut last_tok = first;
    let mut next = pos + 1;
    while next + 1 < tokens.len() && tokens[next].kind == SqlTokenKind::Dot {
        let seg = tokens[next + 1];
        if matches!(seg.kind, SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier) {
            last_tok = seg;
            next += 2;
        } else {
            break;
        }
    }

    // Syntactically skip table-valued functions (`FROM json_each(...)`, `JOIN unnest(...)`)
    if reject_fn_call
        && next < tokens.len()
        && tokens[next].kind == SqlTokenKind::LParen
        && last_tok.kind == SqlTokenKind::Identifier
    {
        return None;
    }

    let leaf = last_tok.text.trim();
    if leaf.is_empty() || is_temp_table(leaf) {
        return None;
    }
    Some((leaf, next))
}

/// Collects CTE names defined in `WITH [RECURSIVE] cte1 [(cols)] AS (...), cte2 AS (...)`.
fn collect_cte_names(tokens: &[SqlToken<'_>]) -> FxHashSet<String> {
    let mut ctes = FxHashSet::default();
    let len = tokens.len();
    let mut i = 0usize;

    while i < len {
        if tokens[i].kind != SqlTokenKind::With {
            i += 1;
            continue;
        }
        i += 1;
        if i < len && tokens[i].kind == SqlTokenKind::Recursive {
            i += 1;
        }

        loop {
            if i >= len {
                break;
            }
            let name_tok = tokens[i];
            if !matches!(
                name_tok.kind,
                SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
            ) {
                break;
            }
            let mut j = i + 1;
            // Optional column list `cte(a, b)`
            if j < len && tokens[j].kind == SqlTokenKind::LParen {
                j = skip_balanced_parens(tokens, j);
            }
            if j < len && tokens[j].kind == SqlTokenKind::As {
                j += 1;
                // Optional `MATERIALIZED` / `NOT MATERIALIZED`
                if j < len && tokens[j].kind == SqlTokenKind::Not {
                    j += 1;
                }
                if j < len && tokens[j].kind == SqlTokenKind::Materialized {
                    j += 1;
                }
                if j < len && tokens[j].kind == SqlTokenKind::LParen {
                    ctes.insert(name_tok.text.to_ascii_lowercase());
                    j = skip_balanced_parens(tokens, j);
                    if j < len && tokens[j].kind == SqlTokenKind::Comma {
                        i = j + 1;
                        continue;
                    }
                    i = j;
                    break;
                }
            }
            break;
        }
    }

    ctes
}

fn skip_balanced_parens(tokens: &[SqlToken<'_>], open_idx: usize) -> usize {
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < tokens.len() {
        match tokens[i].kind {
            SqlTokenKind::LParen => depth += 1,
            SqlTokenKind::RParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    tokens.len()
}

/// Returns `true` if `sql` looks like a genuine SQL DDL/DML statement (not Cypher or prose).
pub fn looks_like_sql(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.len() < 12 || trimmed.len() > 16_384 {
        return false;
    }
    let tokens = tokenize_sql(trimmed);
    if tokens.len() < 3 {
        return false;
    }
    // Reject Cypher queries and require the statement to start with a real SQL verb
    // (prevents JS template literals like `... ${foo.join().replace()} ...` from matching).
    let first_stmt_tok = tokens
        .iter()
        .find(|t| !matches!(t.kind, SqlTokenKind::With | SqlTokenKind::Recursive | SqlTokenKind::Explain));
    let Some(lead) = first_stmt_tok else {
        return false;
    };
    let lead_is_verb = matches!(
        lead.kind,
        SqlTokenKind::Select
            | SqlTokenKind::Insert
            | SqlTokenKind::Update
            | SqlTokenKind::Delete
            | SqlTokenKind::Merge
            | SqlTokenKind::Create
            | SqlTokenKind::Alter
            | SqlTokenKind::Drop
            | SqlTokenKind::Truncate
            | SqlTokenKind::Replace
    );
    if !lead_is_verb && tokens[0].kind != SqlTokenKind::With {
        return false;
    }
    if matches!(
        tokens[0].kind,
        SqlTokenKind::Create | SqlTokenKind::Alter | SqlTokenKind::Drop
    ) {
        let mut idx = 1usize;
        while idx < tokens.len()
            && matches!(
                tokens[idx].kind,
                SqlTokenKind::Or
                    | SqlTokenKind::Replace
                    | SqlTokenKind::Temporary
                    | SqlTokenKind::Temp
                    | SqlTokenKind::External
                    | SqlTokenKind::Materialized
            )
        {
            idx += 1;
        }
        if idx >= tokens.len()
            || !matches!(tokens[idx].kind, SqlTokenKind::Table | SqlTokenKind::View)
        {
            return false;
        }
    }
    tokens.iter().any(|t| {
        matches!(
            t.kind,
            SqlTokenKind::From
                | SqlTokenKind::Into
                | SqlTokenKind::Set
                | SqlTokenKind::Table
                | SqlTokenKind::View
                | SqlTokenKind::Join
                | SqlTokenKind::Values
        )
    })
}

/// Classifies a SQL statement into a canonical query display name matching C# (`SELECT Query`, etc.).
pub fn classify_sql_query_name(sql: &str) -> &'static str {
    let tokens = tokenize_sql(sql);
    for tok in &tokens {
        if tok.kind == SqlTokenKind::Explain {
            continue;
        }
        if let Some(label) = classify_dml_query_token(tok.kind)
            .or_else(|| classify_ddl_query_token(tok.kind))
        {
            return label;
        }
    }
    "SQL Query"
}

fn classify_dml_query_token(kind: SqlTokenKind) -> Option<&'static str> {
    match kind {
        SqlTokenKind::Select => Some("SELECT Query"),
        SqlTokenKind::Insert => Some("INSERT Query"),
        SqlTokenKind::Update => Some("UPDATE Query"),
        SqlTokenKind::Delete => Some("DELETE Query"),
        SqlTokenKind::Merge => Some("MERGE Query"),
        SqlTokenKind::With => Some("WITH Query"),
        _ => None,
    }
}

fn classify_ddl_query_token(kind: SqlTokenKind) -> Option<&'static str> {
    match kind {
        SqlTokenKind::Create => Some("CREATE Query"),
        SqlTokenKind::Alter => Some("ALTER Query"),
        SqlTokenKind::Drop => Some("DROP Query"),
        SqlTokenKind::Truncate => Some("TRUNCATE Query"),
        SqlTokenKind::Replace => Some("REPLACE Query"),
        _ => None,
    }
}

/// Formats a canonical SQL `Query` display name matching C# (`"{OP} Query: {clean}"`),
/// collapsing runs of whitespace to single spaces.
pub fn format_sql_query_name(sql: &str) -> String {
    let prefix = classify_sql_query_name(sql);
    let mut clean = String::with_capacity(sql.len().min(256));
    let mut prev_ws = false;
    for ch in sql.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                clean.push(' ');
                prev_ws = true;
            }
        } else {
            clean.push(ch);
            prev_ws = false;
        }
    }
    if clean.is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix}: {clean}")
    }
}

/// Extracts `(table_name, ReadsFrom | WritesTo)` pairs from a SQL string using a real
/// multi-dialect tokenizer and CTE-aware state machine.
pub fn extract_sql_table_ops(sql: &str) -> Vec<SqlTableOp> {
    let tokens = tokenize_sql(sql);
    let len = tokens.len();
    if len < 2 {
        return Vec::new();
    }

    let cte_names = collect_cte_names(&tokens);
    let mut out: Vec<SqlTableOp> = Vec::new();
    let mut seen: FxHashSet<(String, RelationshipKind)> = FxHashSet::default();

    let mut push_op = |name: &str, rel_kind: RelationshipKind| {
        let lower = name.to_ascii_lowercase();
        if cte_names.contains(&lower) || is_temp_table(name) {
            return;
        }
        if seen.insert((lower, rel_kind)) {
            out.push(SqlTableOp {
                table_name: name.to_owned(),
                is_write: rel_kind == RelationshipKind::WritesTo,
                rel_kind,
            });
        }
    };

    let mut i = 0usize;
    let mut in_delete_stmt = false;

    while i < len {
        let kind = tokens[i].kind;
        match kind {
            SqlTokenKind::Semicolon => {
                in_delete_stmt = false;
                i += 1;
            }
            // Skip privilege statements (`GRANT/REVOKE/DENY ...`) until semicolon
            SqlTokenKind::Grant | SqlTokenKind::Revoke | SqlTokenKind::Deny => {
                while i < len && tokens[i].kind != SqlTokenKind::Semicolon {
                    i += 1;
                }
            }
            SqlTokenKind::Select => {
                in_delete_stmt = false;
                i += 1;
            }
            SqlTokenKind::Delete => {
                // Skip referential integrity clauses (`ON DELETE CASCADE` / `ON DELETE SET NULL`)
                if i >= 1 && tokens[i - 1].text.eq_ignore_ascii_case("ON") {
                    i += 1;
                    continue;
                }
                in_delete_stmt = true;
                i += 1;
                // `DELETE table_name` (without FROM)
                if i < len
                    && tokens[i].kind != SqlTokenKind::From
                    && let Some((tbl, next)) = read_table_name(&tokens, i, false)
                {
                    push_op(tbl, RelationshipKind::WritesTo);
                    i = next;
                }
            }
            SqlTokenKind::From => {
                let rel = if in_delete_stmt {
                    in_delete_stmt = false;
                    RelationshipKind::WritesTo
                } else {
                    RelationshipKind::ReadsFrom
                };
                i += 1;
                // Handle `FROM a [AS alias], b [AS alias]`
                loop {
                    if let Some((tbl, mut next)) = read_table_name(&tokens, i, true) {
                        push_op(tbl, rel);
                        // Skip optional alias (`AS alias` or bare `alias`)
                        if next < len && tokens[next].kind == SqlTokenKind::As {
                            next += 1;
                            if next < len
                                && matches!(
                                    tokens[next].kind,
                                    SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
                                )
                            {
                                next += 1;
                            }
                        } else if next < len && tokens[next].kind == SqlTokenKind::Identifier {
                            next += 1;
                        }
                        if next < len && tokens[next].kind == SqlTokenKind::Comma {
                            i = next + 1;
                            continue;
                        }
                        i = next;
                    }
                    break;
                }
            }
            SqlTokenKind::Join | SqlTokenKind::StraightJoin => {
                i += 1;
                if let Some((tbl, next)) = read_table_name(&tokens, i, true) {
                    push_op(tbl, RelationshipKind::ReadsFrom);
                    i = next;
                }
            }
            SqlTokenKind::Insert | SqlTokenKind::Replace => {
                in_delete_stmt = false;
                i += 1;
                // Skip `OR IGNORE` / `OR REPLACE` / `IGNORE` / `INTO`
                while i < len
                    && matches!(
                        tokens[i].kind,
                        SqlTokenKind::Or
                            | SqlTokenKind::Ignore
                            | SqlTokenKind::Replace
                            | SqlTokenKind::Into
                    )
                {
                    i += 1;
                }
                if let Some((tbl, next)) = read_table_name(&tokens, i, false) {
                    push_op(tbl, RelationshipKind::WritesTo);
                    i = next;
                }
            }
            SqlTokenKind::Update => {
                // Skip row-locking & FK clauses (`FOR UPDATE`, `FOR NO KEY UPDATE`, `ON UPDATE CASCADE`)
                let is_for_update = (i >= 1
                    && (tokens[i - 1].kind == SqlTokenKind::For
                        || tokens[i - 1].text.eq_ignore_ascii_case("ON")))
                    || (i >= 3 && tokens[i - 3].kind == SqlTokenKind::For);
                in_delete_stmt = false;
                i += 1;
                if is_for_update {
                    continue;
                }
                while i < len
                    && matches!(
                        tokens[i].kind,
                        SqlTokenKind::Or | SqlTokenKind::Ignore | SqlTokenKind::Replace
                    )
                {
                    i += 1;
                }
                if let Some((tbl, next)) = read_table_name(&tokens, i, false) {
                    push_op(tbl, RelationshipKind::WritesTo);
                    i = next;
                }
            }
            SqlTokenKind::Merge => {
                in_delete_stmt = false;
                i += 1;
                if i < len && tokens[i].kind == SqlTokenKind::Into {
                    i += 1;
                }
                if let Some((tbl, next)) = read_table_name(&tokens, i, false) {
                    push_op(tbl, RelationshipKind::WritesTo);
                    i = next;
                }
            }
            SqlTokenKind::Truncate => {
                in_delete_stmt = false;
                i += 1;
                if i < len && tokens[i].kind == SqlTokenKind::Table {
                    i += 1;
                }
                if let Some((tbl, next)) = read_table_name(&tokens, i, false) {
                    push_op(tbl, RelationshipKind::WritesTo);
                    i = next;
                }
            }
            SqlTokenKind::Create | SqlTokenKind::Alter | SqlTokenKind::Drop => {
                in_delete_stmt = false;
                i += 1;
                let mut is_temp_ddl = false;
                while i < len
                    && matches!(
                        tokens[i].kind,
                        SqlTokenKind::Or
                            | SqlTokenKind::Replace
                            | SqlTokenKind::Temporary
                            | SqlTokenKind::Temp
                            | SqlTokenKind::External
                            | SqlTokenKind::Materialized
                    )
                {
                    if matches!(tokens[i].kind, SqlTokenKind::Temporary | SqlTokenKind::Temp) {
                        is_temp_ddl = true;
                    }
                    i += 1;
                }
                if i < len && matches!(tokens[i].kind, SqlTokenKind::Table | SqlTokenKind::View) {
                    i += 1;
                    if let Some((tbl, next)) = read_table_name(&tokens, i, false) {
                        if !is_temp_ddl {
                            push_op(tbl, RelationshipKind::WritesTo);
                        }
                        i = next;
                    }
                }
            }
            SqlTokenKind::StringLiteral if tokens[i].text.starts_with("$$") => {
                // Recurse into PostgreSQL dollar-quoted procedure/function bodies (`AS $$ ... $$`).
                let raw = tokens[i].text;
                let inner = raw.strip_prefix("$$").unwrap_or(raw);
                let inner = inner.strip_suffix("$$").unwrap_or(inner);
                for sub_op in extract_sql_table_ops(inner) {
                    push_op(&sub_op.table_name, sub_op.rel_kind);
                }
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    out
}

/// Extracts stored procedure names invoked via `EXEC` / `EXECUTE` / `CALL`.
pub fn extract_sql_called_procedures(sql: &str) -> Vec<String> {
    let tokens = tokenize_sql(sql);
    let len = tokens.len();
    let mut out = Vec::new();
    let mut seen = FxHashSet::default();
    let mut i = 0usize;

    while i < len {
        if matches!(
            tokens[i].kind,
            SqlTokenKind::Exec | SqlTokenKind::Execute | SqlTokenKind::Call
        ) {
            i += 1;
            if let Some((proc_name, next)) = read_table_name(&tokens, i, false) {
                let lower = proc_name.to_ascii_lowercase();
                if seen.insert(lower) {
                    out.push(proc_name.to_owned());
                }
                i = next;
                continue;
            }
        }
        i += 1;
    }

    out
}
