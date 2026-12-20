//! Multi-dialect SQL table/CTE/procedure extractor backed by `tokenize_sql`.
//!
//! Ported from C# `BaseSqlParser.cs`: tracks CTE definitions (`WITH cte AS (...)`),
//! skips subqueries and table-valued functions (`ident(...)`), skips temporary tables
//! (`#temp`, `temp_*`, `tmp_*`) and privilege statements (`GRANT`/`REVOKE`/`DENY`),
//! and preserves quoted identifiers (`"order"`, `[group]`, `` `check` ``) without a
//! fragile keyword blacklist.

use std::sync::LazyLock;

use ce_ontology::RelationshipKind;
use rustc_hash::FxHashSet;

use super::tokenizer::{SqlToken, SqlTokenKind, tokenize_sql};
use crate::lexicon::{parse_ini_sections, words_list, words_set};

const SQL_LEXICON_RAW: &str = include_str!("sql_lexicon.txt");

struct SqlLexicon {
    noise_table_names: FxHashSet<&'static str>,
    ddl_block_closes: &'static [&'static str],
    tx_tokens: &'static [&'static str],
    natural_lang_tail_tokens: &'static [&'static str],
    interp_suffix_hints: &'static [&'static str],
    system_catalog_schemas: FxHashSet<&'static str>,
    system_catalog_schema_prefixes: &'static [&'static str],
    system_catalog_table_prefixes: &'static [&'static str],
    migration_history_prefixes: &'static [&'static str],
    migration_history_tables: FxHashSet<&'static str>,
    unqualified_catalog_views: FxHashSet<&'static str>,
    db_config_noise_suffixes: FxHashSet<&'static str>,
}

type SqlSyntaxTuple = (
    FxHashSet<&'static str>,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);

type SqlCatalogTuple = (
    FxHashSet<&'static str>,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
    FxHashSet<&'static str>,
    FxHashSet<&'static str>,
    FxHashSet<&'static str>,
);

impl SqlLexicon {
    fn load() -> Self {
        let sections = parse_ini_sections(SQL_LEXICON_RAW);
        let (
            noise_table_names,
            ddl_block_closes,
            tx_tokens,
            natural_lang_tail_tokens,
            interp_suffix_hints,
        ) = Self::load_syntax_rules(&sections);
        let (
            system_catalog_schemas,
            system_catalog_schema_prefixes,
            system_catalog_table_prefixes,
            migration_history_prefixes,
            migration_history_tables,
            unqualified_catalog_views,
            db_config_noise_suffixes,
        ) = Self::load_catalog_rules(&sections);
        Self {
            noise_table_names,
            ddl_block_closes,
            tx_tokens,
            natural_lang_tail_tokens,
            interp_suffix_hints,
            system_catalog_schemas,
            system_catalog_schema_prefixes,
            system_catalog_table_prefixes,
            migration_history_prefixes,
            migration_history_tables,
            unqualified_catalog_views,
            db_config_noise_suffixes,
        }
    }

    fn load_syntax_rules(sections: &crate::lexicon::Sections) -> SqlSyntaxTuple {
        (
            words_set(sections, "sql_noise_table_names"),
            words_list(sections, "sql_ddl_block_closes"),
            words_list(sections, "sql_tx_tokens"),
            words_list(sections, "sql_natural_lang_tail_tokens"),
            words_list(sections, "sql_interp_suffix_hints"),
        )
    }

    fn load_catalog_rules(sections: &crate::lexicon::Sections) -> SqlCatalogTuple {
        (
            words_set(sections, "sql_system_catalog_schemas"),
            words_list(sections, "sql_system_catalog_schema_prefixes"),
            words_list(sections, "sql_system_catalog_table_prefixes"),
            words_list(sections, "sql_migration_history_prefixes"),
            words_set(sections, "sql_migration_history_tables"),
            words_set(sections, "sql_unqualified_catalog_views"),
            words_set(sections, "db_config_noise_suffixes"),
        )
    }
}

static SQL_LEXICON: LazyLock<SqlLexicon> = LazyLock::new(SqlLexicon::load);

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
    let t = tok.text.trim();
    if t.is_empty()
        || t.contains('{')
        || t.contains('}')
        || t.contains('$')
    {
        return false;
    }
    match tok.kind {
        SqlTokenKind::QuotedIdentifier => true,
        SqlTokenKind::Identifier => {
            !t.ends_with('_')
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
    pos: usize,
    reject_fn_call: bool,
) -> Option<(Option<&'a str>, Option<&'a str>, &'a str, usize)> {
    let (db, sch, leaf, next, _) = read_table_name_quoted(tokens, pos, reject_fn_call)?;
    Some((db, sch, leaf, next))
}

type ParsedTableName<'a> = (Option<&'a str>, Option<&'a str>, &'a str, usize, bool);

fn read_table_name_quoted<'a>(
    tokens: &[SqlToken<'a>],
    mut pos: usize,
    reject_fn_call: bool,
) -> Option<ParsedTableName<'a>> {
    // Skip optional clause modifiers before table name (`ONLY`, `LATERAL`, `IF NOT EXISTS` / `IF NOT EXIST`)
    while pos < tokens.len() {
        match tokens[pos].kind {
            SqlTokenKind::Only | SqlTokenKind::Lateral => pos += 1,
            SqlTokenKind::If => {
                pos += 1;
                if pos < tokens.len() && tokens[pos].kind == SqlTokenKind::Not {
                    pos += 1;
                }
                if pos < tokens.len()
                    && (tokens[pos].kind == SqlTokenKind::Exists
                        || tokens[pos].text.eq_ignore_ascii_case("EXIST"))
                {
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

    let is_quoted = last_tok.kind == SqlTokenKind::QuotedIdentifier;
    if leaf.is_empty()
        || is_temp_table(leaf)
        || (!is_quoted && leaf.ends_with('_'))
    {
        return None;
    }
    Some((db_opt, schema_opt, leaf, next, is_quoted))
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

fn is_ui_or_natural_language(trimmed: &str, tokens: &[SqlToken<'_>]) -> bool {
    if trimmed.ends_with('.') || trimmed.ends_with('!') {
        return true;
    }
    if trimmed.ends_with('?') && !trimmed.contains('=') && !trimmed.contains('(') {
        return true;
    }
    if let Some(first_word_end) = trimmed.find(|c: char| !c.is_ascii_alphabetic())
        && trimmed[first_word_end..].starts_with(':')
    {
        return true;
    }
    if !trimmed.contains([';', '\n', ',', '*', '(', '=', '_', '.'])
        && let Some(first) = tokens.first()
        && matches!(first.kind, SqlTokenKind::Select | SqlTokenKind::Delete)
        && first.text.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && first.text.chars().skip(1).any(|c| c.is_ascii_lowercase())
        && tokens
            .iter()
            .any(|t| t.kind == SqlTokenKind::From && t.text == "from")
        && !tokens.iter().any(|t| {
            matches!(
                t.kind,
                SqlTokenKind::Where
                    | SqlTokenKind::Join
                    | SqlTokenKind::StraightJoin
                    | SqlTokenKind::Into
                    | SqlTokenKind::Set
                    | SqlTokenKind::Union
            ) || SQL_LEXICON
                .natural_lang_tail_tokens
                .iter()
                .any(|kw| t.text.eq_ignore_ascii_case(kw))
        })
    {
        return true;
    }
    false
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

fn has_balanced_parens(tokens: &[SqlToken<'_>]) -> bool {
    let mut depth = 0i32;
    for t in tokens {
        match t.kind {
            SqlTokenKind::LParen => depth += 1,
            SqlTokenKind::RParen => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn is_valid_proc_call_tail(trimmed: &str, tokens: &[SqlToken<'_>], next: usize) -> bool {
    if next >= tokens.len() {
        return true;
    }
    let tail = &tokens[next..];
    // Reject hyphenated English phrases like "Execute Read-Only OpenCypher Query".
    if trimmed.contains('-') && !trimmed.contains(['(', ';', '@', '\'']) {
        return false;
    }
    // Accept standard SQL call syntax: parens `proc(...)`, semicolon terminator, named/positional
    // params (`@p`, `:p`, `$1`, `?`), assignments (`=`), comma lists, or literal arguments.
    tail.iter().any(|t| {
        matches!(
            t.kind,
            SqlTokenKind::LParen
                | SqlTokenKind::Semicolon
                | SqlTokenKind::Comma
                | SqlTokenKind::StringLiteral
        ) || t.text.starts_with(['@', ':', '$', '?'])
            || t.text == "="
            || t.text.bytes().next().is_some_and(|b| b.is_ascii_digit())
    })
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
    if is_ui_or_natural_language(trimmed, &tokens) {
        return false;
    }
    // Valid SQL `SELECT` requires a non-empty projection list before `FROM`;
    // `"select from empty iterator"` / `"select from menu"` is English prose.
    if tokens.first().is_some_and(|t| t.kind == SqlTokenKind::Select)
        && tokens.get(1).is_some_and(|t| t.kind == SqlTokenKind::From)
    {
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
            has_from_tbl || (is_scalar_select_head(tokens.get(1)) && has_balanced_parens(&tokens))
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
            let Some((_, _, _, next)) = read_table_name(&tokens, 1, false) else {
                return false;
            };
            is_valid_proc_call_tail(trimmed, &tokens, next)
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

/// Returns `true` when `raw` starts with a SQL DML/DDL statement keyword (used when folding
/// partial string concatenations such as `"SELECT * FROM " + tbl + " WHERE ..."`).
pub fn starts_with_sql_lead(raw: &str) -> bool {
    let trimmed = raw.trim_start();
    if trimmed.len() < 4 || trimmed.len() > 16_384 {
        return false;
    }
    let tokens = tokenize_sql(trimmed);
    let Some(first) = tokens
        .iter()
        .find(|t| !matches!(t.kind, SqlTokenKind::Explain))
    else {
        return false;
    };
    matches!(
        first.kind,
        SqlTokenKind::Select
            | SqlTokenKind::Insert
            | SqlTokenKind::Update
            | SqlTokenKind::Delete
            | SqlTokenKind::With
            | SqlTokenKind::Merge
            | SqlTokenKind::Create
            | SqlTokenKind::Alter
            | SqlTokenKind::Drop
            | SqlTokenKind::Truncate
            | SqlTokenKind::Replace
            | SqlTokenKind::Call
            | SqlTokenKind::Exec
            | SqlTokenKind::Execute
    )
}

/// Normalizes template interpolation placeholders matching `NestedSqlParser.CleanQueryText`:
/// - `foo_${suffix}` -> `foo_*`
/// - `${IDENT}` -> `IDENT`
/// - dbt `{{ ref('model') }}` -> `model`, `{{ ref('pkg', 'model') }}` -> `pkg.model`
/// - dbt `{{ source('schema', 'table') }}` -> `schema.table`
pub fn preprocess_template_sql(sql: &str) -> std::borrow::Cow<'_, str> {
    if !sql.contains("${") && !sql.contains("{{") && !sql.contains('{') {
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
        if bytes[i] == b'{'
            && bytes.get(i + 1) != Some(&b'{')
            && (out.ends_with('_') || out.ends_with('-'))
            && let Some(rel_close) = sql[i + 1..].find('}')
        {
            let inner = &sql[i + 1..i + 1 + rel_close];
            if !inner.is_empty()
                && inner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                if !out.ends_with('*') {
                    out.push('*');
                }
                i += 1 + rel_close + 1;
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
            let is_suffix_var = SQL_LEXICON
                .interp_suffix_hints
                .iter()
                .any(|h| low_inner.contains(h));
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
    let clean = clean_nested_sql_query_text(sql);
    let prefix = classify_sql_query_name(&clean);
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
#[inline]
pub fn is_sql_noise_table_name(lower: &str) -> bool {
    SQL_LEXICON.noise_table_names.contains(lower)
}

/// Collects T-SQL / PL-SQL cursor names declared via `DECLARE <name> [INSENSITIVE|SCROLL] CURSOR`.
fn collect_cursor_names<'a>(tokens: &[SqlToken<'a>]) -> FxHashSet<String> {
    let mut names = FxHashSet::default();
    let len = tokens.len();
    for i in 0..len {
        if tokens[i].text.eq_ignore_ascii_case("DECLARE")
            && i + 2 < len
            && matches!(
                tokens[i + 1].kind,
                SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
            )
        {
            let name = tokens[i + 1].text;
            let limit = (i + 6).min(len);
            if (i + 2..limit).any(|k| tokens[k].text.eq_ignore_ascii_case("CURSOR")) {
                names.insert(name.to_ascii_lowercase());
            }
        }
    }
    names
}

/// Resolves T-SQL `UPDATE <alias> SET ... FROM <RealTable> [AS] <alias>` by scanning the
/// current statement's `FROM` / `JOIN` clauses for a matching table alias.
fn resolve_tsql_update_target_alias<'a>(
    tokens: &[SqlToken<'a>],
    start: usize,
    target_alias: &str,
) -> Option<(Option<&'a str>, Option<&'a str>, &'a str, bool)> {
    let len = tokens.len();
    let mut k = start;
    let mut depth = 0usize;
    while k < len {
        match tokens[k].kind {
            SqlTokenKind::LParen => {
                depth += 1;
                k += 1;
            }
            SqlTokenKind::RParen => {
                depth = depth.saturating_sub(1);
                k += 1;
            }
            SqlTokenKind::Semicolon
            | SqlTokenKind::Select
            | SqlTokenKind::Insert
            | SqlTokenKind::Update
            | SqlTokenKind::Delete
            | SqlTokenKind::Merge
            | SqlTokenKind::Create
            | SqlTokenKind::Alter
            | SqlTokenKind::Drop
                if depth == 0 =>
            {
                break;
            }
            SqlTokenKind::From | SqlTokenKind::Join | SqlTokenKind::StraightJoin if depth == 0 => {
                k += 1;
                while let Some((db, sch, tbl, mut next, quoted)) =
                    read_table_name_quoted(tokens, k, true)
                {
                    let mut alias: Option<&str> = None;
                    if next < len && tokens[next].kind == SqlTokenKind::As {
                        next += 1;
                        if next < len
                            && matches!(
                                tokens[next].kind,
                                SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
                            )
                        {
                            alias = Some(tokens[next].text);
                            next += 1;
                        }
                    } else if next < len && tokens[next].kind == SqlTokenKind::Identifier {
                        alias = Some(tokens[next].text);
                        next += 1;
                    }
                    if let Some(al) = alias
                        && al.eq_ignore_ascii_case(target_alias)
                    {
                        return Some((db, sch, tbl, quoted));
                    }
                    if next < len && tokens[next].kind == SqlTokenKind::Comma {
                        k = next + 1;
                        continue;
                    }
                    k = next;
                    break;
                }
            }
            _ => {
                k += 1;
            }
        }
    }
    None
}

pub fn extract_sql_table_ops(sql: &str) -> Vec<SqlTableOp> {
    let trimmed = sql.trim();
    let pre = preprocess_template_sql(sql);
    let tokens = tokenize_sql(&pre);
    let len = tokens.len();
    if len < 2 || is_ui_or_natural_language(trimmed, &tokens) {
        return Vec::new();
    }

    let cte_names = collect_cte_names(&tokens);
    let cursor_names = collect_cursor_names(&tokens);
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
        |db: Option<&str>,
         schema: Option<&str>,
         name: &str,
         rel_kind: RelationshipKind,
         is_quoted: bool| {
            let lower = name.to_ascii_lowercase();
            let is_system_schema = schema.is_some_and(|s| {
                let sl = s.to_ascii_lowercase();
                matches!(
                    sl.as_str(),
                    "information_schema" | "pg_catalog" | "pg_toast" | "performance_schema" | "sys"
                )
            });
            let has_template_chars = name
                .bytes()
                .any(|b| matches!(b, b'{' | b'}' | b'$' | b'%' | b' ' | b'\t' | b'\r' | b'\n'));
            if name.len() <= 1
                || name.starts_with('_')
                || has_template_chars
                || is_system_schema
                || (!is_quoted && is_sql_noise_table_name(&lower))
                || (!is_quoted && name.ends_with('_'))
                || cte_names.contains(&lower)
                || cursor_names.contains(&lower)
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
    let mut allow_using_source = false;

    while i < len {
        let kind = tokens[i].kind;
        match kind {
            SqlTokenKind::Semicolon => {
                in_delete_stmt = false;
                allow_using_source = false;
                i += 1;
            }
            // Skip privilege statements (`GRANT/REVOKE/DENY ...`) until semicolon
            SqlTokenKind::Grant | SqlTokenKind::Revoke | SqlTokenKind::Deny => {
                allow_using_source = false;
                while i < len && tokens[i].kind != SqlTokenKind::Semicolon {
                    i += 1;
                }
            }
            SqlTokenKind::Select => {
                in_delete_stmt = false;
                allow_using_source = false;
                i += 1;
            }
            SqlTokenKind::Delete => {
                // Skip referential integrity clauses (`ON DELETE CASCADE` / `ON DELETE SET NULL`)
                if i >= 1 && tokens[i - 1].text.eq_ignore_ascii_case("ON") {
                    i += 1;
                    continue;
                }
                // Require SQL `DELETE ... FROM <tbl>` (allowing modifiers like `TOP (20)` or an alias)
                // so English prose like `"Are you sure you want to delete the rate?"` never emits `WritesTo`.
                let mut scan = i + 1;
                let mut paren_depth = 0usize;
                let mut has_from = false;
                let mut steps = 0usize;
                while scan < len && steps < 10 {
                    match tokens[scan].kind {
                        SqlTokenKind::LParen => paren_depth += 1,
                        SqlTokenKind::RParen => paren_depth = paren_depth.saturating_sub(1),
                        SqlTokenKind::From if paren_depth == 0 => {
                            has_from = true;
                            break;
                        }
                        SqlTokenKind::Semicolon
                        | SqlTokenKind::Where
                        | SqlTokenKind::Set
                        | SqlTokenKind::Select
                        | SqlTokenKind::Insert
                        | SqlTokenKind::Update
                        | SqlTokenKind::Create
                        | SqlTokenKind::Alter
                        | SqlTokenKind::Drop
                            if paren_depth == 0 =>
                        {
                            break;
                        }
                        _ => {}
                    }
                    scan += 1;
                    steps += 1;
                }
                if has_from {
                    in_delete_stmt = true;
                    allow_using_source = true;
                }
                i += 1;
            }
            SqlTokenKind::From => {
                // Skip T-SQL / PL-SQL cursor fetches (`FETCH [NEXT|PRIOR|FIRST|LAST|...] FROM <cursor>`).
                let is_cursor_fetch = (i.saturating_sub(4)..i)
                    .any(|k| tokens[k].kind == SqlTokenKind::Fetch);
                if is_cursor_fetch {
                    i += 1;
                    if i < len
                        && matches!(
                            tokens[i].kind,
                            SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
                        )
                    {
                        i += 1;
                    }
                    continue;
                }
                let rel = if in_delete_stmt {
                    in_delete_stmt = false;
                    RelationshipKind::WritesTo
                } else {
                    RelationshipKind::ReadsFrom
                };
                i += 1;
                // Handle `FROM a [AS alias], b [AS alias]`
                loop {
                    if let Some((db, sch, tbl, mut next, quoted)) =
                        read_table_name_quoted(&tokens, i, true)
                    {
                        push_op(db, sch, tbl, rel, quoted);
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
                if let Some((db, sch, tbl, next, quoted)) = read_table_name_quoted(&tokens, i, true)
                {
                    push_op(db, sch, tbl, RelationshipKind::ReadsFrom, quoted);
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
                if let Some((db, sch, tbl, next, quoted)) =
                    read_table_name_quoted(&tokens, i, false)
                {
                    push_op(db, sch, tbl, RelationshipKind::WritesTo, quoted);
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
                if let Some((db, sch, tbl, next, quoted)) =
                    read_table_name_quoted(&tokens, i, false)
                {
                    // T-SQL `UPDATE <alias> SET ... FROM <RealTable> [AS] <alias>` (including
                    // bracket-quoted `UPDATE [OU] ... FROM [dbo].[OrganizationUser] AS OU`)
                    // targets an alias declared in the statement's `FROM`/`JOIN` clause.
                    if db.is_none()
                        && sch.is_none()
                        && let Some((rdb, rsch, rtbl, rquoted)) =
                            resolve_tsql_update_target_alias(&tokens, next, tbl)
                    {
                        push_op(rdb, rsch, rtbl, RelationshipKind::WritesTo, rquoted);
                    } else {
                        push_op(db, sch, tbl, RelationshipKind::WritesTo, quoted);
                    }
                    i = next;
                }
            }
            SqlTokenKind::Merge => {
                in_delete_stmt = false;
                allow_using_source = true;
                i += 1;
                if i < len && tokens[i].kind == SqlTokenKind::Into {
                    i += 1;
                }
                if let Some((db, sch, tbl, next, quoted)) =
                    read_table_name_quoted(&tokens, i, false)
                {
                    push_op(db, sch, tbl, RelationshipKind::WritesTo, quoted);
                    i = next;
                }
            }
            SqlTokenKind::Using if allow_using_source => {
                allow_using_source = false;
                i += 1;
                if i < len
                    && tokens[i].kind != SqlTokenKind::LParen
                    && let Some((db, sch, tbl, next, quoted)) =
                        read_table_name_quoted(&tokens, i, true)
                {
                    push_op(db, sch, tbl, RelationshipKind::ReadsFrom, quoted);
                    i = next;
                }
            }
            SqlTokenKind::Truncate => {
                in_delete_stmt = false;
                i += 1;
                if i < len && tokens[i].kind == SqlTokenKind::Table {
                    i += 1;
                }
                if let Some((db, sch, tbl, next, quoted)) =
                    read_table_name_quoted(&tokens, i, false)
                {
                    push_op(db, sch, tbl, RelationshipKind::WritesTo, quoted);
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
                    if let Some((db, sch, tbl, next, quoted)) =
                        read_table_name_quoted(&tokens, i, false)
                    {
                        if !is_temp_ddl {
                            push_op(db, sch, tbl, ddl_rel, quoted);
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
                        if let Some((db, sch, tbl, next, quoted)) =
                            read_table_name_quoted(&tokens, i, false)
                        {
                            push_op(db, sch, tbl, RelationshipKind::WritesTo, quoted);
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
                            true,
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
        let is_perform = tokens[i].kind == SqlTokenKind::Identifier
            && tokens[i].text.eq_ignore_ascii_case("PERFORM");
        if is_perform
            || matches!(
                tokens[i].kind,
                SqlTokenKind::Exec | SqlTokenKind::Execute | SqlTokenKind::Call
            )
        {
            let is_execute = tokens[i].kind == SqlTokenKind::Execute;
            let is_call = tokens[i].kind == SqlTokenKind::Call;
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
                // Reject plain-English hyphenated phrases ("Execute Read-Only ...") and
                // non-SQL prose starting with "Call ..." ("Call to undefined method ..."):
                // ANSI SQL `CALL` syntax requires `(` or `;` (or end-of-statement) after the target.
                if (next < len && tokens[next].text == "-")
                    || (is_call && next < len && !matches!(tokens[next].text, "(" | ";"))
                {
                    i = next;
                    continue;
                }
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

/// Optional SQL schema + table name pair.
pub type QualifiedTableKey = (Option<String>, String);

/// Structural SQL DDL relationships extracted from `CREATE`/`ALTER` statements.
#[derive(Debug, Default, Clone)]
pub struct SqlDdlRelations {
    /// Foreign-key edges `(source_table, target_table)` from `REFERENCES`.
    pub fk_references: Vec<(QualifiedTableKey, QualifiedTableKey)>,
    /// View / CTAS lineage `(view_or_target_table, source_table)` (`Table -[:READS_FROM]-> Table`).
    pub view_reads: Vec<(QualifiedTableKey, QualifiedTableKey)>,
    /// Trigger bindings `((schema, table_name), procedure_name)` (`Table -[:TRIGGERS]-> Procedure`).
    pub table_triggers: Vec<(QualifiedTableKey, String)>,
    /// Trigger names created via `CREATE TRIGGER <name>` (with `sub_kind = "trigger"`).
    pub trigger_names: Vec<String>,
    /// Stored procedure table accesses `(proc_name, schema, table_name, rel_kind)`.
    pub proc_table_ops: Vec<(String, Option<String>, String, RelationshipKind)>,
    /// Stored procedure -> procedure calls `(caller_proc, callee_proc)`.
    pub proc_calls: Vec<(String, String)>,
}

fn advance_ddl_stmt_end(tokens: &[SqlToken<'_>], start: usize, is_block_routine: bool) -> usize {
    let len = tokens.len();
    let mut stmt_end = start + 1;
    let mut block_depth: usize = 0;
    while stmt_end < len {
        let tk = &tokens[stmt_end];
        if tk.kind == SqlTokenKind::Semicolon {
            if block_depth == 0 {
                break;
            }
        } else if is_block_routine && tk.kind == SqlTokenKind::Identifier {
            if tk.text.eq_ignore_ascii_case("BEGIN") {
                let is_tx = stmt_end + 1 < len
                    && tokens[stmt_end + 1].kind == SqlTokenKind::Identifier
                    && SQL_LEXICON
                        .tx_tokens
                        .iter()
                        .any(|tx| tokens[stmt_end + 1].text.eq_ignore_ascii_case(tx));
                if !is_tx {
                    block_depth += 1;
                }
            } else if block_depth > 0 && tk.text.eq_ignore_ascii_case("CASE") {
                block_depth += 1;
            } else if block_depth > 0 && tk.text.eq_ignore_ascii_case("END") {
                let next_tk = tokens.get(stmt_end + 1);
                let closes_untracked_ctrl = next_tk.is_some_and(|n| {
                    n.kind == SqlTokenKind::If
                        || SQL_LEXICON
                            .ddl_block_closes
                            .iter()
                            .any(|kw| n.text.eq_ignore_ascii_case(kw))
                });
                if closes_untracked_ctrl {
                    stmt_end += 1;
                } else if next_tk.is_some_and(|n| n.text.eq_ignore_ascii_case("CASE")) {
                    block_depth -= 1;
                    stmt_end += 1;
                } else {
                    block_depth -= 1;
                }
            }
        }
        stmt_end += 1;
    }
    stmt_end
}

fn slice_sql_tokens<'a>(sql: &'a str, tokens: &[SqlToken<'a>], from_idx: usize, to_excl: usize) -> Option<&'a str> {
    if from_idx >= to_excl || to_excl > tokens.len() {
        return None;
    }
    let base_ptr = sql.as_ptr() as usize;
    let s = (tokens[from_idx].text.as_ptr() as usize).checked_sub(base_ptr)?;
    let last = &tokens[to_excl - 1].text;
    let e = (last.as_ptr() as usize).checked_sub(base_ptr)? + last.len();
    (s <= e && e <= sql.len()).then(|| &sql[s..e])
}

fn extract_table_ddl_relations(
    sql: &str,
    tokens: &[SqlToken<'_>],
    j: usize,
    stmt_end: usize,
    is_create: bool,
    rels: &mut SqlDdlRelations,
) {
    let Some((_db, sch, tbl, mut k)) = read_table_name(&tokens[..stmt_end], j, false) else {
        return;
    };
    let src_key = (sch.map(str::to_owned), tbl.to_owned());
    while k < stmt_end {
        if tokens[k].text.eq_ignore_ascii_case("REFERENCES") {
            k += 1;
            if let Some((_tdb, tsch, ttbl, next)) = read_table_name(&tokens[..stmt_end], k, false) {
                if !ttbl.eq_ignore_ascii_case(&src_key.1) {
                    rels.fk_references.push((
                        src_key.clone(),
                        (tsch.map(str::to_owned), ttbl.to_owned()),
                    ));
                }
                k = next;
                continue;
            }
        } else if is_create
            && tokens[k].kind == SqlTokenKind::As
            && k + 1 < stmt_end
            && matches!(
                tokens[k + 1].kind,
                SqlTokenKind::Select | SqlTokenKind::With | SqlTokenKind::LParen
            )
        {
            if let Some(body) = slice_sql_tokens(sql, tokens, k + 1, stmt_end) {
                for op in extract_sql_table_ops(body) {
                    if op.rel_kind == RelationshipKind::ReadsFrom
                        && !op.table_name.eq_ignore_ascii_case(&src_key.1)
                    {
                        rels.view_reads
                            .push((src_key.clone(), (op.schema, op.table_name)));
                    }
                }
            }
            break;
        }
        k += 1;
    }
}

/// Extracts DDL-level foreign-key references, view/CTAS reads, table triggers, and
/// stored-procedure table/procedure relationships from raw SQL.
pub fn extract_sql_ddl_relations(sql: &str) -> SqlDdlRelations {
    let mut rels = SqlDdlRelations::default();
    let tokens = tokenize_sql(sql);
    let len = tokens.len();
    let slice_tokens = |from_idx: usize, to_excl: usize| slice_sql_tokens(sql, &tokens, from_idx, to_excl);
    let mut i = 0usize;

    while i < len {
        // Scan statement-by-statement (`;`-delimited) starting at `CREATE` or `ALTER`.
        if !matches!(tokens[i].kind, SqlTokenKind::Create | SqlTokenKind::Alter) {
            i += 1;
            continue;
        }
        let stmt_start = i;
        let is_create = tokens[i].kind == SqlTokenKind::Create;

        let mut j = stmt_start + 1;
        let mut is_temp = false;
        while j < len
            && matches!(
                tokens[j].kind,
                SqlTokenKind::Or
                    | SqlTokenKind::Replace
                    | SqlTokenKind::Temporary
                    | SqlTokenKind::Temp
                    | SqlTokenKind::External
                    | SqlTokenKind::Materialized
            )
        {
            if matches!(tokens[j].kind, SqlTokenKind::Temporary | SqlTokenKind::Temp) {
                is_temp = true;
            }
            j += 1;
        }

        let is_block_routine = is_create
            && j < len
            && matches!(
                tokens[j].kind,
                SqlTokenKind::Procedure
                    | SqlTokenKind::Proc
                    | SqlTokenKind::Function
                    | SqlTokenKind::Trigger
            );
        let stmt_end = advance_ddl_stmt_end(&tokens, i, is_block_routine);

        if j < stmt_end && !is_temp {
            match tokens[j].kind {
                SqlTokenKind::Table => {
                    extract_table_ddl_relations(sql, &tokens, j + 1, stmt_end, is_create, &mut rels);
                }
                SqlTokenKind::View if is_create => {
                    j += 1;
                    if let Some((_db, sch, view_tbl, mut k)) =
                        read_table_name(&tokens[..stmt_end], j, false)
                    {
                        let view_key = (sch.map(str::to_owned), view_tbl.to_owned());
                        while k < stmt_end && tokens[k].kind != SqlTokenKind::As {
                            k += 1;
                        }
                        if let Some(body) = slice_tokens(k + 1, stmt_end) {
                            for op in extract_sql_table_ops(body) {
                                if op.rel_kind == RelationshipKind::ReadsFrom
                                    && !op.table_name.eq_ignore_ascii_case(&view_key.1)
                                {
                                    rels.view_reads
                                        .push((view_key.clone(), (op.schema, op.table_name)));
                                }
                            }
                        }
                    }
                }
                SqlTokenKind::Trigger if is_create => {
                    j += 1;
                    let mut trigger_name: Option<String> = None;
                    let mut k = j;
                    if let Some((_db, _sch, tname, next)) =
                        read_table_name(&tokens[..stmt_end], j, false)
                    {
                        let clean = tname
                            .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'))
                            .rsplit('.')
                            .next()
                            .unwrap_or(tname)
                            .trim();
                        if !clean.is_empty() {
                            rels.trigger_names.push(clean.to_owned());
                            trigger_name = Some(clean.to_owned());
                        }
                        k = next;
                    }
                    let mut target_tbl: Option<(Option<String>, String)> = None;
                    let mut has_exec = false;
                    let mut body_start_idx: Option<usize> = None;
                    while k < stmt_end {
                        if tokens[k].kind == SqlTokenKind::On && target_tbl.is_none() {
                            if let Some((_db, sch, tbl, next)) =
                                read_table_name(&tokens[..stmt_end], k + 1, false)
                            {
                                target_tbl = Some((sch.map(str::to_owned), tbl.to_owned()));
                                k = next;
                                continue;
                            }
                        } else if target_tbl.is_some()
                            && body_start_idx.is_none()
                            && (tokens[k].kind == SqlTokenKind::As
                                || tokens[k].text.eq_ignore_ascii_case("BEGIN"))
                        {
                            body_start_idx = Some(k + 1);
                        } else if matches!(
                            tokens[k].kind,
                            SqlTokenKind::Execute | SqlTokenKind::Exec | SqlTokenKind::Call
                        ) {
                            has_exec = true;
                            let mut p = k + 1;
                            if p < stmt_end
                                && matches!(
                                    tokens[p].kind,
                                    SqlTokenKind::Procedure | SqlTokenKind::Proc | SqlTokenKind::Function
                                )
                            {
                                p += 1;
                            }
                            if let Some((_db, _sch, pname, next)) =
                                read_table_name(&tokens[..stmt_end], p, false)
                            {
                                let clean = pname
                                    .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'))
                                    .rsplit('.')
                                    .next()
                                    .unwrap_or(pname)
                                    .trim();
                                if !clean.is_empty() {
                                    if let Some(ref tbl_key) = target_tbl {
                                        rels.table_triggers
                                            .push((tbl_key.clone(), clean.to_owned()));
                                    }
                                    if let Some(ref trig) = trigger_name
                                        && !trig.eq_ignore_ascii_case(clean)
                                    {
                                        rels.proc_calls.push((trig.clone(), clean.to_owned()));
                                    }
                                }
                                k = next;
                                continue;
                            }
                        }
                        k += 1;
                    }
                    if !has_exec
                        && let (Some(trig), Some(tbl_key)) = (trigger_name, target_tbl)
                    {
                        rels.table_triggers.push((tbl_key, trig.clone()));
                        if let Some(bs) = body_start_idx
                            && let Some(body) = slice_tokens(bs, stmt_end)
                        {
                            for op in extract_sql_table_ops(body) {
                                if matches!(
                                    op.rel_kind,
                                    RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                                ) {
                                    rels.proc_table_ops.push((
                                        trig.clone(),
                                        op.schema,
                                        op.table_name,
                                        op.rel_kind,
                                    ));
                                }
                            }
                            for called in extract_sql_called_procedures(body) {
                                if !called.eq_ignore_ascii_case(&trig) {
                                    rels.proc_calls.push((trig.clone(), called));
                                }
                            }
                        }
                    }
                }
                SqlTokenKind::Procedure | SqlTokenKind::Proc | SqlTokenKind::Function if is_create => {
                    j += 1;
                    if let Some((_db, _sch, pname, k)) =
                        read_table_name(&tokens[..stmt_end], j, false)
                    {
                        let proc_clean = pname
                            .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'))
                            .rsplit('.')
                            .next()
                            .unwrap_or(pname)
                            .trim();
                        if !proc_clean.is_empty()
                            && let Some(body) = slice_tokens(k, stmt_end)
                        {
                            for op in extract_sql_table_ops(body) {
                                if matches!(
                                    op.rel_kind,
                                    RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                                ) {
                                    rels.proc_table_ops.push((
                                        proc_clean.to_owned(),
                                        op.schema,
                                        op.table_name,
                                        op.rel_kind,
                                    ));
                                }
                            }
                            for called in extract_sql_called_procedures(body) {
                                if !called.eq_ignore_ascii_case(proc_clean) {
                                    rels.proc_calls.push((proc_clean.to_owned(), called));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        i = stmt_end.saturating_add(1);
    }

    rels
}

/// Returns `true` for SQL system/metadata schemas (`pg_*`, `information_schema`, `performance_schema`, `sys`, `mysql`).
#[inline]
pub fn is_system_catalog_schema(schema: &str) -> bool {
    let low = schema.trim().to_ascii_lowercase();
    SQL_LEXICON.system_catalog_schemas.contains(low.as_str())
        || SQL_LEXICON
            .system_catalog_schema_prefixes
            .iter()
            .any(|p| low.starts_with(p))
}

/// Returns `true` for system catalog table prefixes (`pg_*`, `sqlite_*`, `pragma_*`).
#[inline]
pub fn is_system_catalog_table_prefix(tbl_low: &str) -> bool {
    let low = tbl_low.trim().to_ascii_lowercase();
    SQL_LEXICON
        .system_catalog_table_prefixes
        .iter()
        .any(|p| low.starts_with(p))
}

/// Returns `true` for schema-migration tracking tables (`databasechangelog*`, `__efmigrationshistory`,
/// `flyway_schema_history`, `schema_migrations`, `alembic_version`, `typeorm_migrations`).
#[inline]
pub fn is_migration_history_table_name(tbl_low: &str) -> bool {
    let low = tbl_low.trim().to_ascii_lowercase();
    SQL_LEXICON.migration_history_tables.contains(low.as_str())
        || SQL_LEXICON
            .migration_history_prefixes
            .iter()
            .any(|p| low.starts_with(p))
}

/// Returns `true` for unqualified SQL metadata/catalog view names (`tables`, `columns`, `schemata`,
/// `key_column_usage`, `table_constraints`, `routines`, `dual`).
#[inline]
pub fn is_unqualified_catalog_view_name(tbl_low: &str) -> bool {
    let low = tbl_low.trim().to_ascii_lowercase();
    SQL_LEXICON.unqualified_catalog_views.contains(low.as_str())
}

/// Returns `true` when a config key/leaf token is a database configuration stopword/suffix
/// (`self`, `url`, `uri`, `src`, `string`, `driver-class-name`, `templateconnectionurl`,
/// `template-connection-url`). Checks both the full normalized token and its dotted leaf suffix.
#[inline]
pub fn is_db_config_noise_suffix(token: &str) -> bool {
    let low = token.trim().trim_start_matches('.').to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    if SQL_LEXICON.db_config_noise_suffixes.contains(low.as_str()) {
        return true;
    }
    if let Some((_, leaf)) = low.rsplit_once('.') {
        return SQL_LEXICON.db_config_noise_suffixes.contains(leaf);
    }
    false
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
