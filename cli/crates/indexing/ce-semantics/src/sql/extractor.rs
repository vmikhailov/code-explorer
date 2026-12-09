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

/// A table name, optional SQL database/catalog and schema/dataset, and access relationship (`ReadsFrom` or `WritesTo`) extracted from SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlTableOp {
    pub database: Option<String>,
    pub schema: Option<String>,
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

fn is_plausible_sql_schema(seg: &str) -> bool {
    seg.len() >= 2
        && seg.len() <= 64
        && !seg.contains('$')
        && !seg.contains('{')
        && !seg.contains('}')
        && !seg.contains(' ')
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Reads a potentially schema/database-qualified table name (`[db.][schema.]table`),
/// returning `(db_opt, schema_opt, table_leaf, next_index)` or `None` if the token at `pos` is a subquery,
/// table-valued function (`ident(` when `reject_fn_call` is true), keyword, or temp table.
fn skip_printf_or_template_prefix(tokens: &[SqlToken<'_>], mut pos: usize) -> usize {
    if matches!(tokens[pos].text, "%" | "*") {
        if pos + 2 < tokens.len()
            && tokens[pos + 1].kind == SqlTokenKind::Dot
            && is_valid_table_token(tokens[pos + 2])
        {
            pos += 2;
        } else if tokens[pos].text == "%"
            && pos + 3 < tokens.len()
            && tokens[pos + 1].kind == SqlTokenKind::Identifier
            && tokens[pos + 1].text.len() == 1
            && tokens[pos + 2].kind == SqlTokenKind::Dot
            && is_valid_table_token(tokens[pos + 3])
        {
            pos += 3;
        }
    }
    if tokens[pos].text.starts_with('{') {
        let mut p = pos;
        while p < tokens.len() && tokens[p].text.bytes().all(|b| b == b'{') {
            p += 1;
        }
        if p < tokens.len()
            && matches!(
                tokens[p].kind,
                SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
            )
        {
            p += 1;
            while p < tokens.len() && tokens[p].text.bytes().all(|b| b == b'}') {
                p += 1;
            }
            if p + 1 < tokens.len()
                && tokens[p].kind == SqlTokenKind::Dot
                && is_valid_table_token(tokens[p + 1])
            {
                pos = p + 1;
            }
        }
    }
    pos
}

fn read_table_name<'a>(
    tokens: &[SqlToken<'a>],
    mut pos: usize,
    reject_fn_call: bool,
) -> Option<(Option<&'a str>, Option<&'a str>, &'a str, usize)> {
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

    // Skip Go/C printf format-specifier, wildcard, or `{DB_NAME}.table` template schema prefixes
    pos = skip_printf_or_template_prefix(tokens, pos);

    let first = tokens[pos];
    let is_leading_param_qualifier = first.kind == SqlTokenKind::Parameter
        && pos + 2 < tokens.len()
        && tokens[pos + 1].kind == SqlTokenKind::Dot
        && matches!(
            tokens[pos + 2].kind,
            SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
        );
    if !is_valid_table_token(first) && !is_leading_param_qualifier {
        return None;
    }

    // Consume qualified segments: `a.b` or `a.b.c`
    let mut prev_prev_tok: Option<SqlToken<'a>> = None;
    let mut prev_tok: Option<SqlToken<'a>> = None;
    let mut last_tok = first;
    let mut next = pos + 1;
    while next + 1 < tokens.len() && tokens[next].kind == SqlTokenKind::Dot {
        let seg = tokens[next + 1];
        if matches!(seg.kind, SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier) {
            prev_prev_tok = prev_tok;
            prev_tok = Some(last_tok);
            last_tok = seg;
            next += 2;
        } else if seg.kind == SqlTokenKind::Parameter {
            return None;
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

    let raw_leaf = last_tok.text.trim();
    // Handle BigQuery backtick-quoted multi-part identifiers (e.g. `` `proj.dataset.table` `` or `` `dataset.table` ``).
    let (db_opt, schema_opt, leaf) = if raw_leaf.contains('.') {
        let mut parts = raw_leaf.rsplit('.');
        let tbl = parts.next().unwrap_or("").trim();
        let sch = parts.next().map(str::trim).filter(|s| is_plausible_sql_schema(s));
        let db = parts.next().map(str::trim).filter(|s| is_plausible_sql_schema(s));
        (db, sch, tbl)
    } else {
        let sch = prev_tok
            .map(|t| t.text.trim())
            .filter(|s| is_plausible_sql_schema(s));
        let db = prev_prev_tok.and_then(|t| {
            let raw = t.text.trim();
            if t.kind == SqlTokenKind::Parameter {
                let inner = raw
                    .strip_prefix("${")
                    .and_then(|s| s.strip_suffix('}'))
                    .unwrap_or(raw)
                    .trim();
                is_plausible_sql_schema(inner).then_some(inner)
            } else {
                is_plausible_sql_schema(raw).then_some(raw)
            }
        });
        (db, sch, raw_leaf)
    };

    if leaf.is_empty() || is_temp_table(leaf) {
        return None;
    }
    Some((db_opt, schema_opt, leaf, next))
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

/// Returns `true` if `sql` looks like a genuine SQL DDL/DML statement (matching C# `NestedSqlParser.TryParseSql`).
fn is_scalar_select_head(tok: Option<&SqlToken<'_>>) -> bool {
    let Some(t) = tok else {
        return false;
    };
    if matches!(t.kind, SqlTokenKind::LParen | SqlTokenKind::StringLiteral) {
        return true;
    }
    if t.text.bytes().next().is_some_and(|b| b.is_ascii_digit() || b == b'@') {
        return true;
    }
    let up = t.text.to_ascii_uppercase();
    "COUNT|NOW|TRUE|FALSE|NULL".split('|').any(|k| k == up) || up.starts_with("CURRENT_")
}

pub fn looks_like_sql(raw: &str) -> bool {
    let trimmed = raw.trim();
    let starts_with_select =
        trimmed.len() >= 8 && trimmed.as_bytes()[..6].eq_ignore_ascii_case(b"SELECT");
    let min_len = if starts_with_select { 8 } else { 12 };
    if trimmed.len() < min_len || trimmed.len() > 16_384 {
        return false;
    }
    if trimmed.ends_with('.')
        || trimmed.ends_with('!')
        || trimmed.contains("</")
        || trimmed.contains("/>")
        || trimmed.contains("&nbsp;")
    {
        return false;
    }
    if let Some(first_word_end) = trimmed.find(|c: char| !c.is_ascii_alphabetic())
        && trimmed[first_word_end..].starts_with(':')
    {
        return false;
    }
    let pre = preprocess_template_sql(trimmed);
    let tokens = tokenize_sql(&pre);
    let min_toks = if starts_with_select { 2 } else { 3 };
    if tokens.len() < min_toks {
        return false;
    }
    let Some(first_stmt_tok) = tokens
        .iter()
        .find(|t| !matches!(t.kind, SqlTokenKind::Explain))
    else {
        return false;
    };
    match first_stmt_tok.kind {
        SqlTokenKind::With => {
            tokens.iter().any(|t| t.kind == SqlTokenKind::As)
                && tokens.iter().any(|t| {
                    matches!(
                        t.kind,
                        SqlTokenKind::Select
                            | SqlTokenKind::Insert
                            | SqlTokenKind::Update
                            | SqlTokenKind::Delete
                            | SqlTokenKind::Merge
                    )
                })
        }
        SqlTokenKind::Select => {
            let has_from_tbl = tokens
                .iter()
                .enumerate()
                .any(|(idx, t)| t.kind == SqlTokenKind::From && read_table_name(&tokens, idx + 1, true).is_some());
            has_from_tbl || is_scalar_select_head(tokens.get(1))
        }
        SqlTokenKind::Insert | SqlTokenKind::Replace => {
            tokens
                .iter()
                .enumerate()
                .any(|(idx, t)| t.kind == SqlTokenKind::Into && read_table_name(&tokens, idx + 1, false).is_some())
        }
        SqlTokenKind::Update => {
            let mut idx = 1usize;
            while idx < tokens.len()
                && matches!(
                    tokens[idx].kind,
                    SqlTokenKind::Or | SqlTokenKind::Ignore | SqlTokenKind::Replace
                )
            {
                idx += 1;
            }
            if let Some((_, _, _, next)) = read_table_name(&tokens, idx, false) {
                return tokens.get(next).is_some_and(|t| t.kind == SqlTokenKind::Set);
            }
            false
        }
        SqlTokenKind::Delete => {
            let direct_from = tokens.get(1).is_some_and(|t| t.kind == SqlTokenKind::From)
                && read_table_name(&tokens, 2, false).is_some();
            let alias_from = tokens.get(1).is_some_and(|t| t.kind == SqlTokenKind::Identifier)
                && tokens.get(2).is_some_and(|t| t.kind == SqlTokenKind::From)
                && read_table_name(&tokens, 3, false).is_some();
            direct_from || alias_from
        }
        SqlTokenKind::Merge => {
            let mut idx = 1usize;
            if tokens.get(idx).is_some_and(|t| t.kind == SqlTokenKind::Into) {
                idx += 1;
            }
            read_table_name(&tokens, idx, false).is_some()
                && tokens.iter().any(|t| {
                    t.kind == SqlTokenKind::As || t.text.eq_ignore_ascii_case("USING")
                })
        }
        SqlTokenKind::Truncate => {
            tokens.get(1).is_some_and(|t| t.kind == SqlTokenKind::Table)
                && read_table_name(&tokens, 2, false).is_some()
        }
        SqlTokenKind::Call | SqlTokenKind::Exec | SqlTokenKind::Execute => {
            read_table_name(&tokens, 1, false).is_some()
        }
        SqlTokenKind::Create | SqlTokenKind::Alter | SqlTokenKind::Drop => {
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
                || !matches!(
                    tokens[idx].kind,
                    SqlTokenKind::Table
                        | SqlTokenKind::View
                        | SqlTokenKind::Procedure
                        | SqlTokenKind::Proc
                        | SqlTokenKind::Function
                )
            {
                return false;
            }
            read_table_name(&tokens, idx + 1, false).is_some()
        }
        _ => false,
    }
}

/// Normalizes template interpolation placeholders matching `NestedSqlParser.CleanQueryText`:
/// - `foo_${suffix}` -> `foo_*`
/// - `${IDENT}` -> `IDENT`
/// - dbt `{{ ref('model') }}` -> `model`, `{{ ref('pkg', 'model') }}` -> `pkg.model`
/// - dbt `{{ source('schema', 'table') }}` -> `schema.table`
pub fn preprocess_template_sql(sql: &str) -> std::borrow::Cow<'_, str> {
    if !sql.contains("${") && !sql.contains("{{") {
        return std::borrow::Cow::Borrowed(sql);
    }
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len()
            && bytes[i] == b'$'
            && bytes[i + 1] == b'{'
            && let Some(rel_close) = sql[i + 2..].find('}')
        {
            let inner = sql[i + 2..i + 2 + rel_close].trim();
            let preceded_by_ident_sep = out.ends_with('_') || out.ends_with('-');
            if preceded_by_ident_sep {
                if !out.ends_with('*') {
                    out.push('*');
                }
            } else {
                out.push_str(inner);
            }
            i += 2 + rel_close + 1;
            continue;
        }
        if i + 1 < bytes.len()
            && bytes[i] == b'{'
            && bytes[i + 1] == b'{'
            && let Some(rel_close) = sql[i + 2..].find("}}")
        {
            let inner = sql[i + 2..i + 2 + rel_close].trim();
            if let Some(resolved) = resolve_dbt_template_expr(inner) {
                out.push_str(&resolved);
                i += 2 + rel_close + 2;
                continue;
            }
        }
        let ch = sql[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    std::borrow::Cow::Owned(out)
}

fn resolve_dbt_template_expr(inner: &str) -> Option<String> {
    let trimmed = inner.trim_matches('-').trim();
    let (fn_name, rest) = trimmed.split_once('(')?;
    let fn_name = fn_name.trim();
    if !fn_name.eq_ignore_ascii_case("ref") && !fn_name.eq_ignore_ascii_case("source") {
        return None;
    }
    let arg_body = rest.rsplit_once(')')?.0;
    let mut args = Vec::new();
    for part in arg_body.split(',') {
        let p = part.trim();
        let unquoted = p
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .or_else(|| p.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(u) = unquoted {
            args.push(u);
        }
    }
    match args.as_slice() {
        [single] => Some((*single).to_owned()),
        [first, second, ..] => Some(format!("{first}.{second}")),
        _ => None,
    }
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
        _ => None,
    }
}

/// Ports C# `NestedSqlParser.CleanQueryText`: unescapes literal escape sequences,
/// normalizes `${...}` table suffix templates and backtick multipart identifiers,
/// while preserving line breaks and internal whitespace 1-to-1 for deterministic SHA-256 query IDs.
pub fn clean_nested_sql_query_text(text: &str) -> String {
    let mut cleaned = text.trim();
    let p_len = cleaned
        .bytes()
        .take(2)
        .take_while(|b| matches!(b.to_ascii_lowercase(), b'f' | b'r' | b'b' | b'u'))
        .count();
    if p_len > 0 && cleaned.as_bytes().get(p_len).is_some_and(|b| matches!(b, b'"' | b'\'')) {
        cleaned = &cleaned[p_len..];
    }
    if cleaned.len() >= 6
        && ((cleaned.starts_with("\"\"\"") && cleaned.ends_with("\"\"\""))
            || (cleaned.starts_with("'''") && cleaned.ends_with("'''")))
    {
        cleaned = cleaned[3..cleaned.len() - 3].trim();
    }
    while cleaned.len() >= 2
        && ((cleaned.starts_with('"') && cleaned.ends_with('"'))
            || (cleaned.starts_with('\'') && cleaned.ends_with('\''))
            || (cleaned.starts_with('`') && cleaned.ends_with('`')))
    {
        cleaned = cleaned[1..cleaned.len() - 1].trim();
    }
    let unescaped = unescape_sql_literal_escapes(cleaned);
    normalize_interpolations_and_backticks(&unescaped)
}

fn unescape_sql_literal_escapes(cleaned: &str) -> String {
    let mut out = String::with_capacity(cleaned.len());
    let bytes = cleaned.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let rep = match bytes[i + 1] {
                b'n' => Some('\n'),
                b'r' => Some('\r'),
                b't' => Some('\t'),
                b'"' => Some('"'),
                b'\'' => Some('\''),
                b'`' => Some('`'),
                b'$' => Some('$'),
                _ => None,
            };
            if let Some(ch) = rep {
                out.push(ch);
                i += 2;
                continue;
            }
        }
        let ch = cleaned[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalize_interpolations_and_backticks(src: &str) -> String {
    let mut stage = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let is_dollar_brace = bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{');
        let open_pos = if is_dollar_brace { Some(i + 2) } else { None };
        if let Some(start_inner) = open_pos
            && let Some(rel_end) = src[start_inner..].find('}')
        {
            let inner = src[start_inner..start_inner + rel_end].trim();
            let prev_ch = stage.as_bytes().last().copied();
            let next_ch = bytes.get(start_inner + rel_end + 1).copied();
            let low_inner = inner.to_ascii_lowercase();
            let is_suffix_var = low_inner.contains("suffix")
                || low_inner.contains("date")
                || low_inner.contains("part")
                || low_inner.contains("shard");
            if matches!(prev_ch, Some(b'_' | b'-'))
                || matches!(next_ch, Some(b'_' | b'-'))
                || is_suffix_var
            {
                if !stage.ends_with("_*") {
                    stage.push('*');
                }
            } else {
                stage.push_str(inner);
            }
            i = start_inner + rel_end + 1;
            continue;
        }
        let ch = src[i..].chars().next().unwrap_or(' ');
        stage.push(ch);
        i += ch.len_utf8();
    }

    if !stage.contains('`') {
        return stage;
    }
    let mut out = String::with_capacity(stage.len() + 8);
    let mut rest = stage.as_str();
    while let Some(open) = rest.find('`') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('`') {
            let content = &after[..close];
            if content.contains('.') {
                for (idx, seg) in content.split('.').enumerate() {
                    if idx > 0 {
                        out.push('.');
                    }
                    let t = seg.trim_matches(['[', ']', '`', '\'', '"']);
                    out.push('[');
                    out.push_str(t);
                    out.push(']');
                }
            } else {
                let t = content.trim_matches(['[', ']', '`', '\'', '"']);
                out.push('[');
                out.push_str(t);
                out.push(']');
            }
            rest = &after[close + 1..];
        } else {
            out.push('`');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Formats a canonical SQL `Query` display name matching C# (`"{OP} Query: {clean}"`).
pub fn format_sql_query_name(sql: &str) -> String {
    let prefix = classify_sql_query_name(sql);
    let clean = clean_nested_sql_query_text(sql);
    if clean.is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix}: {clean}")
    }
}

/// Extracts SQL table operations including BigQuery `EXTERNAL_QUERY("...", "SELECT ...")`
/// embedded SQL arguments, matching C# `NestedSqlParser.ExtractSqlDependencies`.
pub fn extract_sql_table_ops_nested(sql: &str) -> Vec<SqlTableOp> {
    let mut ops = extract_sql_table_ops(sql);
    let upper = sql.to_ascii_uppercase();
    if let Some(pos) = upper.find("EXTERNAL_QUERY") {
        let mut rest = &sql[pos..];
        loop {
            if let Some(lp) = rest.find('(')
                && let Some(comma) = rest[lp + 1..].find(',')
            {
                let arg2 = rest[lp + 1 + comma + 1..].trim_start();
                if let Some(q) = arg2.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                    let body = &arg2[1..];
                    let mut end_idx = None;
                    let bytes = body.as_bytes();
                    let mut k = 0usize;
                    while k < bytes.len() {
                        if bytes[k] == b'\\' && k + 1 < bytes.len() {
                            k += 2;
                            continue;
                        }
                        if bytes[k] == q as u8 {
                            end_idx = Some(k);
                            break;
                        }
                        k += 1;
                    }
                    if let Some(ei) = end_idx {
                        let inner = body[..ei].replace("\\\"", "\"").replace("\\'", "'");
                        for sub in extract_sql_table_ops(&inner) {
                            if !ops.iter().any(|e| {
                                e.table_name.eq_ignore_ascii_case(&sub.table_name)
                                    && e.schema == sub.schema
                                    && e.is_write == sub.is_write
                            }) {
                                ops.push(sub);
                            }
                        }
                    }
                }
            }
            let after_kw = &rest["EXTERNAL_QUERY".len()..];
            let after_up = after_kw.to_ascii_uppercase();
            if let Some(next_rel) = after_up.find("EXTERNAL_QUERY") {
                rest = &after_kw[next_rel..];
            } else {
                break;
            }
        }
    }
    ops
}

/// Extracts `(table_name, ReadsFrom | WritesTo)` pairs from a SQL string using a real
/// multi-dialect tokenizer and CTE-aware state machine.
fn is_sql_noise_table_name(lower: &str) -> bool {
    matches!(
        lower,
        "row"
            | "rows"
            | "when"
            | "then"
            | "else"
            | "end"
            | "case"
            | "select"
            | "from"
            | "where"
            | "join"
            | "inner"
            | "left"
            | "right"
            | "full"
            | "outer"
            | "cross"
            | "on"
            | "as"
            | "in"
            | "is"
            | "not"
            | "and"
            | "or"
            | "null"
            | "true"
            | "false"
            | "values"
            | "set"
            | "into"
            | "group"
            | "order"
            | "by"
            | "having"
            | "limit"
            | "offset"
            | "union"
            | "all"
            | "distinct"
            | "exists"
            | "unnest"
            | "lateral"
            | "dual"
            | "over"
            | "partition"
            | "range"
            | "groups"
            | "current"
            | "preceding"
            | "following"
            | "unbounded"
            | "tablesample"
            | "pivot"
            | "unpivot"
            | "qualify"
            | "window"
            | "fetch"
            | "next"
            | "only"
            | "with"
            | "recursive"
            | "interval"
            | "date"
            | "time"
            | "timestamp"
            | "datetime"
            | "string"
            | "int64"
            | "float64"
            | "bool"
            | "json"
            | "struct"
            | "array"
            | "bytes"
            | "numeric"
            | "bignumeric"
            | "varchar"
            | "nvarchar"
            | "bigint"
            | "integer"
            | "decimal"
            | "boolean"
            | "text"
            | "using"
            | "default"
            | "primary"
            | "foreign"
            | "key"
            | "index"
            | "constraint"
            | "check"
            | "unique"
            | "cascade"
            | "restrict"
            | "conflict"
            | "returning"
            | "except"
            | "intersect"
            | "top"
            | "for"
            | "update"
            | "share"
            | "nowait"
            | "skip"
            | "locked"
            | "begin"
            | "commit"
            | "rollback"
            | "transaction"
            | "declare"
            | "cursor"
            | "create"
            | "alter"
            | "drop"
            | "truncate"
            | "table"
            | "view"
            | "schema"
            | "database"
            | "function"
            | "procedure"
            | "trigger"
            | "sequence"
            | "type"
            | "enum"
            | "domain"
            | "extension"
            | "grant"
            | "revoke"
            | "deny"
            | "public"
            | "information_schema"
            | "pg_catalog"
            | "sys"
            | "temp"
            | "temporary"
    )
}

pub fn extract_sql_table_ops(sql: &str) -> Vec<SqlTableOp> {
    let pre = preprocess_template_sql(sql);
    let tokens = tokenize_sql(&pre);
    let len = tokens.len();
    if len < 2 {
        return Vec::new();
    }

    let cte_names = collect_cte_names(&tokens);
    let mut out: Vec<SqlTableOp> = Vec::new();
    let mut seen: FxHashSet<(Option<String>, Option<String>, String, RelationshipKind)> =
        FxHashSet::default();

    let has_interp = sql.contains("${");
    let is_unresolved_interp = |ident: &str, allow_project: bool| -> bool {
        if !has_interp || ident.is_empty() {
            return false;
        }
        if allow_project && ident.to_ascii_lowercase().contains("project") {
            return false;
        }
        let exact = format!("${{{ident}}}");
        let spaced = format!("{{ {ident} }}");
        sql.contains(&exact) || sql.contains(&spaced)
    };

    let mut push_op =
        |db: Option<&str>, schema: Option<&str>, name: &str, rel_kind: RelationshipKind| {
            let lower = name.to_ascii_lowercase();
            if name.len() <= 1
                || name.starts_with('_')
                || is_sql_noise_table_name(&lower)
                || cte_names.contains(&lower)
                || is_temp_table(name)
                || is_unresolved_interp(name, false)
                || schema.is_some_and(|s| is_unresolved_interp(s, false))
                || db.is_some_and(|d| is_unresolved_interp(d, true))
            {
                return;
            }
            let db_lower = db.map(str::to_ascii_lowercase);
            let sch_lower = schema.map(str::to_ascii_lowercase);
            if seen.insert((db_lower, sch_lower, lower, rel_kind)) {
                out.push(SqlTableOp {
                    database: db.map(str::to_owned),
                    schema: schema.map(str::to_owned),
                    table_name: name.to_owned(),
                    is_write: matches!(
                        rel_kind,
                        RelationshipKind::WritesTo | RelationshipKind::Defines
                    ),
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
                    && let Some((db, sch, tbl, next)) = read_table_name(&tokens, i, false)
                {
                    push_op(db, sch, tbl, RelationshipKind::WritesTo);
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
                    if let Some((db, sch, tbl, mut next)) = read_table_name(&tokens, i, true) {
                        push_op(db, sch, tbl, rel);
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
                if let Some((db, sch, tbl, next)) = read_table_name(&tokens, i, true) {
                    push_op(db, sch, tbl, RelationshipKind::ReadsFrom);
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
                if let Some((db, sch, tbl, next)) = read_table_name(&tokens, i, false) {
                    push_op(db, sch, tbl, RelationshipKind::WritesTo);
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
                if let Some((db, sch, tbl, next)) = read_table_name(&tokens, i, false) {
                    push_op(db, sch, tbl, RelationshipKind::WritesTo);
                    i = next;
                }
            }
            SqlTokenKind::Merge => {
                in_delete_stmt = false;
                i += 1;
                if i < len && tokens[i].kind == SqlTokenKind::Into {
                    i += 1;
                }
                if let Some((db, sch, tbl, next)) = read_table_name(&tokens, i, false) {
                    push_op(db, sch, tbl, RelationshipKind::WritesTo);
                    i = next;
                }
            }
            SqlTokenKind::Truncate => {
                in_delete_stmt = false;
                i += 1;
                if i < len && tokens[i].kind == SqlTokenKind::Table {
                    i += 1;
                }
                if let Some((db, sch, tbl, next)) = read_table_name(&tokens, i, false) {
                    push_op(db, sch, tbl, RelationshipKind::WritesTo);
                    i = next;
                }
            }
            SqlTokenKind::Create | SqlTokenKind::Alter | SqlTokenKind::Drop => {
                in_delete_stmt = false;
                let ddl_rel = if kind == SqlTokenKind::Create {
                    RelationshipKind::Defines
                } else {
                    RelationshipKind::WritesTo
                };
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
                    if let Some((db, sch, tbl, next)) = read_table_name(&tokens, i, false) {
                        if !is_temp_ddl {
                            push_op(db, sch, tbl, ddl_rel);
                        }
                        i = next;
                    }
                } else if kind == SqlTokenKind::Create
                    && i < len
                    && (tokens[i].kind == SqlTokenKind::Index
                        || (tokens[i].text.eq_ignore_ascii_case("UNIQUE")
                            && i + 1 < len
                            && tokens[i + 1].kind == SqlTokenKind::Index))
                {
                    // `CREATE [UNIQUE] INDEX [CONCURRENTLY] [IF NOT EXISTS] [idx] ON <table> (...)`
                    while i < len
                        && !matches!(
                            tokens[i].kind,
                            SqlTokenKind::On | SqlTokenKind::Semicolon | SqlTokenKind::LParen
                        )
                    {
                        i += 1;
                    }
                    if i < len && tokens[i].kind == SqlTokenKind::On {
                        i += 1;
                        if let Some((db, sch, tbl, next)) = read_table_name(&tokens, i, false) {
                            push_op(db, sch, tbl, RelationshipKind::WritesTo);
                            i = next;
                        }
                    }
                }
            }
            SqlTokenKind::StringLiteral if tokens[i].text.starts_with('$') => {
                // Recurse into PostgreSQL dollar-quoted procedure/function bodies (`AS $$ ... $$` or `AS $BODY$ ... $BODY$`).
                let raw = tokens[i].text;
                if let Some(second_dollar) = raw[1..].find('$') {
                    let delim = &raw[..=second_dollar + 1];
                    let inner = raw.strip_prefix(delim).unwrap_or(raw);
                    let inner = inner.strip_suffix(delim).unwrap_or(inner);
                    for sub_op in extract_sql_table_ops(inner) {
                        push_op(
                            sub_op.database.as_deref(),
                            sub_op.schema.as_deref(),
                            &sub_op.table_name,
                            sub_op.rel_kind,
                        );
                    }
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
        if tokens[i].kind == SqlTokenKind::Create {
            let mut j = i + 1;
            while j < len && matches!(tokens[j].kind, SqlTokenKind::Or | SqlTokenKind::Replace) {
                j += 1;
            }
            if j < len
                && matches!(
                    tokens[j].kind,
                    SqlTokenKind::Procedure | SqlTokenKind::Proc | SqlTokenKind::Function
                )
            {
                j += 1;
                if let Some((_db, _sch, proc_name, next)) = read_table_name(&tokens, j, false) {
                    let clean = proc_name
                        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'))
                        .rsplit('.')
                        .next()
                        .unwrap_or(proc_name)
                        .trim();
                    let lower = clean.to_ascii_lowercase();
                    if !clean.is_empty() && seen.insert(lower) {
                        out.push(clean.to_owned());
                    }
                    i = next;
                    continue;
                }
            }
        }
        if matches!(
            tokens[i].kind,
            SqlTokenKind::Exec | SqlTokenKind::Execute | SqlTokenKind::Call
        ) {
            let is_execute = tokens[i].kind == SqlTokenKind::Execute;
            i += 1;
            if is_execute
                && i < len
                && matches!(
                    tokens[i].kind,
                    SqlTokenKind::Function | SqlTokenKind::Procedure | SqlTokenKind::Proc
                )
            {
                i += 1;
            }
            if let Some((_db, _sch, proc_name, next)) = read_table_name(&tokens, i, false) {
                let clean = proc_name
                    .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'))
                    .rsplit('.')
                    .next()
                    .unwrap_or(proc_name)
                    .trim();
                let lower = clean.to_ascii_lowercase();
                if !clean.is_empty() && seen.insert(lower) {
                    out.push(clean.to_owned());
                }
                i = next;
                continue;
            }
        }
        i += 1;
    }

    out
}

const BQ_DIALECT_MARKERS: &[&str] = &[
    "_TABLE_SUFFIX",
    "SAFE_DIVIDE",
    "TIMESTAMP_SUB",
    "DATE_SUB",
    "FLOAT64",
    "INT64",
    "EXTERNAL_QUERY(",
    "FORMAT_DATE(",
];

const CH_DIALECT_MARKERS: &[&str] = &[
    "MergeTree",
    "toDateTime(",
    "toStartOfInterval(",
    "argMax(",
];

/// Infers an analytics SQL engine (`"BigQuery"` or `"ClickHouse"`) directly from SQL syntax markers
/// (e.g. backticked `` `dataset.table` ``, `_TABLE_SUFFIX`, `SAFE_DIVIDE`, `UNNEST`, `MergeTree`).
pub fn infer_sql_dialect(sql: &str) -> Option<&'static str> {
    if sql.contains('`') {
        let mut rest = sql;
        while let Some(open) = rest.find('`') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('`') else {
                break;
            };
            let inside = &after[..close];
            if inside.contains('.') && !inside.contains(' ') {
                return Some("BigQuery");
            }
            rest = &after[close + 1..];
        }
    }
    let upper = sql.to_ascii_uppercase();
    if BQ_DIALECT_MARKERS.iter().any(|m| upper.contains(m)) {
        return Some("BigQuery");
    }
    if CH_DIALECT_MARKERS
        .iter()
        .any(|m| sql.contains(m) || upper.contains(&m.to_ascii_uppercase()))
    {
        return Some("ClickHouse");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_create_table_alter_table_and_multiline_comments() {
        let migration = r#"
-- Leading comment explaining why user is quoted
create table if not exists "user"
(
    user_id uuid primary key,
    username text not null
);

-- Cousin table
create table article_favorite
(
    article_id uuid not null,
    user_id uuid not null
);

alter table article_favorite add column created_at timestamptz;
"#;
        let ops = extract_sql_table_ops(migration);
        assert!(ops
            .iter()
            .any(|op| op.table_name == "user" && op.rel_kind == RelationshipKind::Defines));
        assert!(ops.iter().any(|op| {
            op.table_name == "article_favorite" && op.rel_kind == RelationshipKind::Defines
        }));
        assert!(ops.iter().any(|op| {
            op.table_name == "article_favorite" && op.rel_kind == RelationshipKind::WritesTo
        }));
    }

    #[test]
    fn extracts_from_join_with_inline_comments_and_escaped_quotes() {
        let query = "select username, exists(select 1 from follow) -- SQLx non-null hint\nfrom \"user\" inner join article on article.user_id = \"user\".user_id";
        let ops = extract_sql_table_ops(query);
        for tbl in ["follow", "user", "article"] {
            assert!(
                ops.iter()
                    .any(|op| op.table_name == tbl && op.rel_kind == RelationshipKind::ReadsFrom),
                "missing ReadsFrom table `{tbl}` in {ops:?}"
            );
        }

        let escaped = r#"insert into \"user\" (username) values ($1)"#;
        let escaped_ops = extract_sql_table_ops(escaped);
        assert!(escaped_ops
            .iter()
            .any(|op| op.table_name == "user" && op.rel_kind == RelationshipKind::WritesTo));
    }

    #[test]
    fn skips_dbt_jinja_comments_and_extracts_ref_and_source_tables() {
        let dbt_sql = r#"
with source as (
    {#-
    Normally we would select from the table here, but we are using seeds to load
    our data in this project
    #}
    select * from {{ ref('raw_customers') }}
    join {{ source('jaffle_shop', 'orders') }} on 1 = 1
)
select * from source
"#;
        let ops = extract_sql_table_ops(dbt_sql);
        assert!(
            !ops.iter().any(|op| op.table_name.eq_ignore_ascii_case("the")),
            "Jinja comment leaked false table: {ops:?}"
        );
        assert!(
            ops.iter().any(|op| op.table_name == "raw_customers" && op.rel_kind == RelationshipKind::ReadsFrom),
            "missing dbt ref table `raw_customers`: {ops:?}"
        );
        assert!(
            ops.iter().any(|op| {
                op.schema.as_deref() == Some("jaffle_shop")
                    && op.table_name == "orders"
                    && op.rel_kind == RelationshipKind::ReadsFrom
            }),
            "missing dbt source table `jaffle_shop.orders`: {ops:?}"
        );
    }

    #[test]
    fn insert_string_literals_with_from_phrase_never_emit_false_tables() {
        let sql = r#"INSERT INTO "Track" ("Name", "Composer") VALUES (N'From Here To Eternity', N'Jerry Cantrell; Tony Rombola'), (N'From The Inside', N'Linkin Park')"#;
        let ops = extract_sql_table_ops(sql);
        assert_eq!(ops.len(), 1, "expected only Track table, got {ops:?}");
        assert_eq!(ops[0].table_name, "Track");
        assert_eq!(ops[0].rel_kind, RelationshipKind::WritesTo);
    }
}
