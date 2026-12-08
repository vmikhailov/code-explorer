//! SQL DDL/DML file parser (`.sql`) aligned 1-to-1 with C# `SqlFileParser.cs`.
//!
//! Emits:
//! - `DataSet`: `ws:file:<rel_path>:dataset:<schema_lower>` (`File -[:CONTAINS]-> DataSet`)
//! - `Table`: `<dataset_id>:table:<table_lower>` for DDL (`CREATE TABLE`, `ALTER TABLE`, `CREATE [MATERIALIZED] VIEW`)
//! - `Procedure`: `<dataset_id>:procedure:<proc_lower>` for `CREATE PROCEDURE / FUNCTION / TRIGGER`
//! - `Query`: `ws:file:<rel_path>:query:<1..N>` (or `<proc_id>:query:<1..N>` inside routines) with
//!   display name `"{VERB} Query #{N}"` for top-level / routine-body DML statements (`SELECT`,
//!   `INSERT`, `UPDATE`, `DELETE`, `MERGE`, `EXEC` / `CALL`).

use ce_parsers_shared::sql::{SqlToken, SqlTokenKind, tokenize_sql};
use ce_parsers_shared::{
    ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile,
    RelationshipKind, UnresolvedRef, extract_file_node, extract_sql_called_procedures,
    extract_sql_table_ops, ids,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

/// SQL DDL/DML file parser (`.sql`).
pub struct SqlParser;

impl LanguageParser for SqlParser {
    fn name(&self) -> &'static str {
        "sql"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["sql"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        let file_id = format!("ws:file:{}", ctx.file_path);
        let mut file_node = extract_file_node(ctx, self.name());
        file_node.id.clone_from(&file_id);
        pf.add_node(file_node);

        let mut builder = SqlFileBuilder {
            rel_path: ctx.file_path,
            file_id: &file_id,
            datasets: FxHashMap::default(),
            tables: FxHashMap::default(),
            procedures: FxHashMap::default(),
            seen_edges: FxHashSet::default(),
            query_counter: 0,
            pf: &mut pf,
        };
        builder.parse_script(ctx.source);
        Ok(pf)
    }
}

struct SqlFileBuilder<'a, 'b> {
    rel_path: &'a str,
    file_id: &'a str,
    datasets: FxHashMap<String, String>,
    tables: FxHashMap<String, String>,
    procedures: FxHashMap<String, String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    query_counter: usize,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> SqlFileBuilder<'a, 'b> {
    fn add_edge_once(&mut self, from: &str, to: &str, kind: RelationshipKind) {
        let key = (from.to_owned(), to.to_owned(), kind);
        if self.seen_edges.insert(key) {
            self.pf.add_edge(ExtractedEdge::new(from, to, kind));
        }
    }

    fn get_or_create_dataset(&mut self, raw_schema: Option<&str>) -> String {
        let schema = raw_schema
            .map(clean_ident_segment)
            .filter(|s| !s.is_empty() && is_valid_sql_ident(s) && !s.eq_ignore_ascii_case("id"))
            .unwrap_or("dbo");
        let key = schema.to_ascii_lowercase();
        if let Some(existing) = self.datasets.get(&key) {
            return existing.clone();
        }
        let ds_id = ids::sql_file_dataset_id(self.rel_path, schema);
        self.pf.add_node(
            ExtractedNode::new(&ds_id, NodeKind::DataSet, schema)
                .with_path(self.rel_path)
                .with_file_path(self.rel_path)
                .with_language("sql"),
        );
        self.add_edge_once(self.file_id, &ds_id, RelationshipKind::Contains);
        self.datasets.insert(key, ds_id.clone());
        ds_id
    }

    fn get_or_create_table(&mut self, schema: Option<&str>, table_name: &str, sub_kind: &str) -> String {
        let ds_id = self.get_or_create_dataset(schema);
        let key = table_name.to_ascii_lowercase();
        if let Some(existing) = self.tables.get(&key) {
            return existing.clone();
        }
        let tbl_id = ids::sql_file_table_id(&ds_id, table_name);
        self.pf.add_node(
            ExtractedNode::new(&tbl_id, NodeKind::Table, table_name)
                .with_path(self.rel_path)
                .with_file_path(self.rel_path)
                .with_language("sql")
                .with_prop("schema", json!(schema.unwrap_or("dbo")))
                .with_prop("sub_kind", json!(sub_kind))
                .with_prop("table_type", json!(sub_kind)),
        );
        self.add_edge_once(&ds_id, &tbl_id, RelationshipKind::Contains);
        self.tables.insert(key, tbl_id.clone());
        tbl_id
    }

    fn parse_script(&mut self, sql_text: &str) {
        for stmt in split_top_level_sql_statements(sql_text) {
            self.process_statement(stmt, None, false);
        }
    }

    fn process_statement(&mut self, stmt: &str, enclosing_proc_id: Option<&str>, in_begin_block: bool) {
        let tokens = tokenize_sql(stmt);
        if tokens.is_empty() || tokens[0].text.starts_with('#') {
            return;
        }
        if tokens[0].text.eq_ignore_ascii_case("BEGIN")
            && tokens.len() > 2
            && !tokens[1].text.eq_ignore_ascii_case("TRANSACTION")
            && !tokens[1].text.eq_ignore_ascii_case("WORK")
            && tokens[1].kind != SqlTokenKind::Semicolon
        {
            if let Some(inner) = extract_routine_body(stmt, &tokens) {
                for sub_stmt in split_top_level_sql_statements(&inner) {
                    self.process_statement(sub_stmt, enclosing_proc_id, true);
                }
            }
            return;
        }
        if let Some(ctrl_inner) = extract_control_flow_body(stmt, &tokens) {
            for sub_stmt in split_top_level_sql_statements(ctrl_inner) {
                self.process_statement(sub_stmt, enclosing_proc_id, in_begin_block);
            }
            return;
        }
        if tokens[0].text.eq_ignore_ascii_case("ELSE")
            || tokens[0].text.eq_ignore_ascii_case("ELSEIF")
            || tokens[0].text.eq_ignore_ascii_case("ELSIF")
        {
            if let Some(after) = skip_else_header(stmt, &tokens) {
                self.process_statement(after, enclosing_proc_id, in_begin_block);
            }
            return;
        }
        let first = tokens[0].kind;
        if first == SqlTokenKind::Create {
            self.process_create_statement(stmt, &tokens, in_begin_block);
        } else if first == SqlTokenKind::Alter {
            self.process_alter_statement(&tokens);
        } else if matches!(
            first,
            SqlTokenKind::Select
                | SqlTokenKind::With
                | SqlTokenKind::Insert
                | SqlTokenKind::Replace
                | SqlTokenKind::Update
                | SqlTokenKind::Delete
                | SqlTokenKind::Merge
                | SqlTokenKind::Exec
                | SqlTokenKind::Execute
                | SqlTokenKind::Call
        ) {
            let sql_file_prefix = format!("ws:file:{}", self.rel_path);
            let id_parent = enclosing_proc_id.unwrap_or(sql_file_prefix.as_str());
            let edge_parent = enclosing_proc_id.unwrap_or(self.file_id);
            self.emit_query_node(stmt, &tokens, id_parent, edge_parent);
        }
    }

    fn process_create_statement(&mut self, stmt: &str, tokens: &[SqlToken<'_>], in_begin_block: bool) {
        let mut i = 1usize;
        let mut is_mat_view = false;
        let mut is_temp = false;
        while i < tokens.len()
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
            if tokens[i].kind == SqlTokenKind::Materialized {
                is_mat_view = true;
            } else if matches!(tokens[i].kind, SqlTokenKind::Temporary | SqlTokenKind::Temp) {
                is_temp = true;
            }
            i += 1;
        }
        if i < tokens.len() && tokens[i].text.eq_ignore_ascii_case("UNIQUE") {
            i += 1;
        }
        let Some(kw_tok) = tokens.get(i) else {
            return;
        };
        let kw_upper = kw_tok.text.to_ascii_uppercase();
        i += 1;
        i = skip_if_not_exists(tokens, i);

        match kw_upper.as_str() {
            "SCHEMA" => {
                if let Some((_, name, _)) = read_qualified_object(tokens, i)
                    && is_valid_sql_ident(&name)
                {
                    let _ = self.get_or_create_dataset(Some(&name));
                }
            }
            "TABLE" | "VIEW" => {
                let Some((schema, name, next_idx)) = read_qualified_object(tokens, i) else {
                    return;
                };
                if !is_valid_sql_ident(&name) {
                    return;
                }
                let _ = (is_temp, in_begin_block);
                let sub_kind = if kw_upper == "VIEW" {
                    if is_mat_view { "materialized_view" } else { "view" }
                } else {
                    "table"
                };
                let tid = self.get_or_create_table(schema.as_deref(), &name, sub_kind);
                self.emit_fk_references(&tokens[next_idx..], &tid);
                let tbl_id_opt = Some(tid);

                // `CREATE VIEW ... AS SELECT ...` or `CREATE TABLE t (...) / PARTITION BY ... AS SELECT ...`
                // (In `BaseSqlParser`, `CREATE TABLE t AS ...` where `AS` is immediately at `next_idx` consumes `AS` as alias!)
                let allow_as_select =
                    kw_upper == "VIEW" || tokens.get(next_idx).map(|t| t.kind) != Some(SqlTokenKind::As);
                if allow_as_select
                    && let Some(as_pos) = tokens[next_idx..]
                        .iter()
                        .position(|t| t.kind == SqlTokenKind::As)
                {
                    let after_as_idx = next_idx + as_pos + 1;
                    if tokens
                        .get(after_as_idx)
                        .is_some_and(|t| matches!(t.kind, SqlTokenKind::Select | SqlTokenKind::With))
                    {
                        let as_byte = tok_byte_offset(stmt, &tokens[after_as_idx]);
                        let select_sql = &stmt[as_byte..];
                        if let Some(ref tbl_id) = tbl_id_opt {
                            for op in extract_sql_table_ops(select_sql) {
                                if !op.table_name.eq_ignore_ascii_case(&name)
                                    && is_valid_sql_ident(&op.table_name)
                                {
                                    self.pf.add_unresolved(UnresolvedRef::new(
                                        tbl_id,
                                        &op.table_name,
                                        RelationshipKind::ReadsFrom,
                                    ));
                                }
                            }
                        }
                        let sql_file_prefix = format!("ws:file:{}", self.rel_path);
                        let file_id = self.file_id;
                        self.emit_query_node(select_sql, &tokens[after_as_idx..], &sql_file_prefix, file_id);
                    }
                }
            }
            "PROCEDURE" | "FUNCTION" | "TRIGGER" => {
                let Some((schema, proc_name, _)) = read_qualified_object(tokens, i) else {
                    return;
                };
                if !is_valid_sql_ident(&proc_name) {
                    return;
                }
                let routine_kind = kw_upper.to_ascii_lowercase();
                let ds_id = self.get_or_create_dataset(schema.as_deref());
                let key = proc_name.to_ascii_lowercase();
                let proc_id = if let Some(existing) = self.procedures.get(&key) {
                    existing.clone()
                } else {
                    let pid = ids::sql_file_procedure_id(&ds_id, &proc_name);
                    self.pf.add_node(
                        ExtractedNode::new(&pid, NodeKind::Procedure, &proc_name)
                            .with_path(self.rel_path)
                            .with_file_path(self.rel_path)
                            .with_language("sql")
                            .with_prop("schema", json!(schema.as_deref().unwrap_or("dbo")))
                            .with_prop("sub_kind", json!(routine_kind))
                            .with_prop("routine_kind", json!(routine_kind)),
                    );
                    self.add_edge_once(&ds_id, &pid, RelationshipKind::Contains);
                    self.procedures.insert(key, pid.clone());
                    pid
                };

                if let Some(body) = extract_routine_body(stmt, &tokens[i..]) {
                    let mut proc_reads = FxHashSet::default();
                    let mut proc_writes = FxHashSet::default();
                    let mut proc_calls = FxHashSet::default();
                    for body_stmt in split_top_level_sql_statements(&body) {
                        for op in extract_sql_table_ops(body_stmt) {
                            if !is_valid_sql_ident(&op.table_name) {
                                continue;
                            }
                            let low = op.table_name.to_ascii_lowercase();
                            if op.is_write {
                                if proc_writes.insert(low) {
                                    self.pf.add_unresolved(UnresolvedRef::new(
                                        &proc_id,
                                        &op.table_name,
                                        RelationshipKind::WritesTo,
                                    ));
                                }
                            } else if proc_reads.insert(low) {
                                self.pf.add_unresolved(UnresolvedRef::new(
                                    &proc_id,
                                    &op.table_name,
                                    RelationshipKind::ReadsFrom,
                                ));
                            }
                        }
                        for p in extract_sql_called_procedures(body_stmt) {
                            if is_valid_sql_ident(&p) && proc_calls.insert(p.to_ascii_lowercase()) {
                                self.pf.add_unresolved(UnresolvedRef::new(
                                    &proc_id,
                                    &p,
                                    RelationshipKind::Calls,
                                ));
                            }
                        }
                        self.process_statement(body_stmt, Some(&proc_id), false);
                    }
                }
            }
            _ => {}
        }
    }

    fn process_alter_statement(&mut self, tokens: &[SqlToken<'_>]) {
        if tokens.get(1).map(|t| t.kind) != Some(SqlTokenKind::Table) {
            return;
        }
        let i = skip_if_not_exists(tokens, 2);
        let Some((schema, name, next_idx)) = read_qualified_object(tokens, i) else {
            return;
        };
        if !is_valid_sql_ident(&name) {
            return;
        }
        let tbl_id = self.get_or_create_table(schema.as_deref(), &name, "table");
        self.emit_fk_references(&tokens[next_idx..], &tbl_id);
    }

    fn emit_fk_references(&mut self, tokens: &[SqlToken<'_>], source_table_id: &str) {
        let mut idx = 0usize;
        let mut seen = FxHashSet::default();
        while idx < tokens.len() {
            if tokens[idx].text.eq_ignore_ascii_case("REFERENCES")
                && let Some((_, target, next)) = read_qualified_object(tokens, idx + 1)
                && is_valid_sql_ident(&target)
                && seen.insert(target.to_ascii_lowercase())
            {
                self.pf.add_unresolved(UnresolvedRef::new(
                    source_table_id,
                    &target,
                    RelationshipKind::DependsOn,
                ));
                idx = next;
                continue;
            }
            idx += 1;
        }
    }

    fn emit_query_node(
        &mut self,
        stmt: &str,
        tokens: &[SqlToken<'_>],
        id_parent: &str,
        edge_parent: &str,
    ) {
        let lead_kind = find_main_dml_token(tokens).unwrap_or(tokens[0].kind);
        let verb = match lead_kind {
            SqlTokenKind::Select => "SELECT",
            SqlTokenKind::Insert | SqlTokenKind::Replace => "INSERT",
            SqlTokenKind::Update => "UPDATE",
            SqlTokenKind::Delete => "DELETE",
            SqlTokenKind::Merge => "MERGE",
            SqlTokenKind::Exec | SqlTokenKind::Execute | SqlTokenKind::Call => "EXEC",
            _ => return,
        };
        let table_ops = extract_sql_table_ops(stmt);
        let called_procs = extract_sql_called_procedures(stmt);
        let valid_tables: Vec<&str> = table_ops
            .iter()
            .map(|t| t.table_name.as_str())
            .filter(|t| is_valid_sql_ident(t))
            .collect();
        let valid_procs: Vec<&str> = called_procs
            .iter()
            .map(String::as_str)
            .filter(|p| is_valid_sql_ident(p))
            .collect();
        let has_placeholder_tbl = table_ops.is_empty()
            && tokens.windows(2).any(|w| {
                matches!(w[0].kind, SqlTokenKind::From | SqlTokenKind::Join)
                    && matches!(
                        w[1].kind,
                        SqlTokenKind::QuotedIdentifier | SqlTokenKind::Identifier
                    )
                    && !w[1].text.eq_ignore_ascii_case("unnest")
                    && !w[1].text.eq_ignore_ascii_case("external_query")
            });
        if valid_tables.is_empty() && valid_procs.is_empty() && !has_placeholder_tbl {
            return;
        }
        self.query_counter += 1;
        let q_id = ids::sql_file_query_id(id_parent, self.query_counter);
        let q_name = format!("{verb} Query #{}", self.query_counter);
        self.pf.add_node(
            ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
                .with_path(self.rel_path)
                .with_file_path(self.rel_path)
                .with_language("sql")
                .with_prop("verb", json!(verb))
                .with_prop("raw_sql", json!(format!("{verb} Query"))),
        );
        self.add_edge_once(edge_parent, &q_id, RelationshipKind::Contains);

        let mut seen_tbl = FxHashSet::default();
        for t in valid_tables {
            if seen_tbl.insert(t.to_ascii_lowercase()) {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &q_id,
                    t,
                    RelationshipKind::DependsOn,
                ));
            }
        }
        let mut seen_proc = FxHashSet::default();
        for p in valid_procs {
            if seen_proc.insert(p.to_ascii_lowercase()) {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &q_id,
                    p,
                    RelationshipKind::Calls,
                ));
            }
        }
    }
}

fn find_main_dml_token(tokens: &[SqlToken<'_>]) -> Option<SqlTokenKind> {
    if tokens.first().map(|t| t.kind) != Some(SqlTokenKind::With) {
        return tokens.first().map(|t| t.kind);
    }
    let mut i = 1usize;
    if tokens.get(i).map(|t| t.kind) == Some(SqlTokenKind::Recursive) {
        i += 1;
    }
    while i < tokens.len() {
        // CTE name: `ident` or quoted ident
        i += 1;
        // Optional CTE column list: `(col1, col2)`
        if tokens.get(i).map(|t| t.kind) == Some(SqlTokenKind::LParen) {
            i = skip_balanced_parens(tokens, i);
        }
        if tokens.get(i).map(|t| t.kind) != Some(SqlTokenKind::As) {
            return None;
        }
        i += 1;
        // Optional `[NOT] MATERIALIZED`
        if tokens.get(i).map(|t| t.kind) == Some(SqlTokenKind::Not) {
            i += 1;
        }
        if tokens.get(i).map(|t| t.kind) == Some(SqlTokenKind::Materialized) {
            i += 1;
        }
        if tokens.get(i).map(|t| t.kind) != Some(SqlTokenKind::LParen) {
            return None;
        }
        let cte_start = i + 1;
        i = skip_balanced_parens(tokens, i);
        // Match `BaseSqlParser.ParseSelect`: `SELECT * EXCEPT (...)` inside a CTE breaks `ParseSelect`
        // before the CTE's closing `)`, causing `TryParseNextStatement` to return `null`.
        if tokens[cte_start..i.saturating_sub(1)]
            .windows(2)
            .any(|w| w[0].kind == SqlTokenKind::Except && w[1].kind == SqlTokenKind::LParen)
        {
            return None;
        }
        if tokens.get(i).map(|t| t.kind) == Some(SqlTokenKind::Comma) {
            i += 1;
            continue;
        }
        return tokens.get(i).map(|t| t.kind);
    }
    None
}

fn skip_balanced_parens(tokens: &[SqlToken<'_>], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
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
    i
}

fn skip_if_not_exists(tokens: &[SqlToken<'_>], mut i: usize) -> usize {
    if tokens.get(i).map(|t| t.kind) == Some(SqlTokenKind::If) {
        i += 1;
        if tokens.get(i).map(|t| t.kind) == Some(SqlTokenKind::Not) {
            i += 1;
        }
        if tokens.get(i).map(|t| t.kind) == Some(SqlTokenKind::Exists) {
            i += 1;
        }
    }
    i
}

fn read_qualified_object(
    tokens: &[SqlToken<'_>],
    mut pos: usize,
) -> Option<(Option<String>, String, usize)> {
    // Support `{DB_NAME}.table`, `{{BIG_QUERY_DATASET}}.table`, `${tracker.main_query_result}`, `${TABLE_NAME}`
    let mut segs: Vec<String> = Vec::with_capacity(3);
    if tokens.get(pos).is_some_and(|t| t.text == "$" || t.text == "{" || t.text.starts_with("${") || t.text.starts_with("{{")) {
        while tokens.get(pos).is_some_and(|t| t.text == "$" || t.text == "{") {
            pos += 1;
        }
        while let Some(tok) = tokens.get(pos) {
            if tok.text == "}" {
                pos += 1;
                continue;
            }
            if tok.kind == SqlTokenKind::Dot {
                pos += 1;
                continue;
            }
            if matches!(
                tok.kind,
                SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
            ) || (tok.kind == SqlTokenKind::Parameter && tok.text.starts_with("${"))
            {
                for part in clean_ident_segment(tok.text).split('.') {
                    let clean = clean_ident_segment(part);
                    if !clean.is_empty() {
                        segs.push(clean.to_owned());
                    }
                }
                pos += 1;
                while tokens.get(pos).is_some_and(|t| t.text == "}") {
                    pos += 1;
                }
                if tokens.get(pos).is_some_and(|t| t.kind == SqlTokenKind::Dot) {
                    pos += 1;
                    continue;
                }
            }
            break;
        }
        if !segs.is_empty() {
            let leaf = segs.pop()?;
            let schema = segs.pop();
            return Some((schema, leaf, pos));
        }
    }
    let first = *tokens.get(pos)?;
    if !matches!(
        first.kind,
        SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
    ) {
        return None;
    }
    for part in first.text.split('.') {
        let clean = clean_ident_segment(part);
        if !clean.is_empty() {
            segs.push(clean.to_owned());
        }
    }
    let mut next = pos + 1;
    while next + 1 < tokens.len() && tokens[next].kind == SqlTokenKind::Dot {
        let seg_tok = tokens[next + 1];
        if matches!(
            seg_tok.kind,
            SqlTokenKind::Identifier | SqlTokenKind::QuotedIdentifier
        ) {
            for part in seg_tok.text.split('.') {
                let clean = clean_ident_segment(part);
                if !clean.is_empty() {
                    segs.push(clean.to_owned());
                }
            }
            next += 2;
        } else {
            break;
        }
    }
    let leaf = segs.pop()?;
    let schema = segs.pop();
    Some((schema, leaf, next))
}

fn clean_ident_segment(raw: &str) -> &str {
    raw.trim()
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']' | '{' | '}' | '$'))
        .trim()
}

fn is_valid_sql_ident(name: &str) -> bool {
    let raw_t = name.trim();
    if raw_t.starts_with('@') {
        return false;
    }
    let trimmed = clean_ident_segment(raw_t);
    let low = trimmed.to_ascii_lowercase();
    trimmed.len() > 1
        && !trimmed.starts_with('@')
        && !low.starts_with("temp_")
        && !low.starts_with("tmp_")
        && !trimmed.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && !trimmed.contains('(')
        && !trimmed.contains(')')
        && !trimmed.contains('{')
        && !trimmed.contains('$')
}

fn tok_byte_offset(base: &str, tok: &SqlToken<'_>) -> usize {
    (tok.text.as_ptr() as usize).saturating_sub(base.as_ptr() as usize)
}

fn extract_control_flow_body<'a>(stmt: &'a str, tokens: &[SqlToken<'_>]) -> Option<&'a str> {
    let first = tokens.first()?;
    if first.text.eq_ignore_ascii_case("WHILE") || first.kind == SqlTokenKind::For {
        for tok in tokens.iter().skip(1) {
            if tok.text.eq_ignore_ascii_case("DO") {
                let start = tok_byte_offset(stmt, tok) + tok.text.len();
                let tail = stmt.get(start..)?.trim().trim_end_matches(';').trim();
                let body = strip_trailing_end_kw(tail, first.text);
                return Some(body);
            }
        }
    } else if first.kind == SqlTokenKind::If {
        for tok in tokens.iter().skip(1) {
            if tok.text.eq_ignore_ascii_case("THEN") {
                let start = tok_byte_offset(stmt, tok) + tok.text.len();
                let tail = stmt.get(start..)?.trim().trim_end_matches(';').trim();
                let body = strip_trailing_end_kw(tail, "IF");
                return Some(body);
            }
        }
    } else if first.text.eq_ignore_ascii_case("LOOP") {
        let start = tok_byte_offset(stmt, first) + first.text.len();
        let tail = stmt.get(start..)?.trim().trim_end_matches(';').trim();
        let body = strip_trailing_end_kw(tail, "LOOP");
        return Some(body);
    }
    None
}

fn strip_trailing_end_kw<'a>(tail: &'a str, kw: &str) -> &'a str {
    let t = tail.trim();
    if t.len() > kw.len() + 3 && t[t.len() - kw.len()..].eq_ignore_ascii_case(kw) {
        let before = t[..t.len() - kw.len()].trim_end();
        if before.len() >= 3 && before[before.len() - 3..].eq_ignore_ascii_case("END") {
            return before[..before.len() - 3].trim();
        }
    }
    t
}

fn skip_else_header<'a>(stmt: &'a str, tokens: &[SqlToken<'_>]) -> Option<&'a str> {
    let first = tokens.first()?;
    if first.text.eq_ignore_ascii_case("ELSE") {
        let start = tok_byte_offset(stmt, first) + first.text.len();
        return stmt.get(start..).map(str::trim).filter(|s| !s.is_empty());
    }
    for tok in tokens.iter().skip(1) {
        if tok.text.eq_ignore_ascii_case("THEN") {
            let start = tok_byte_offset(stmt, tok) + tok.text.len();
            return stmt.get(start..).map(str::trim).filter(|s| !s.is_empty());
        }
    }
    None
}

fn extract_routine_body(stmt: &str, tokens_from_name: &[SqlToken<'_>]) -> Option<String> {
    for tok in tokens_from_name {
        if tok.kind == SqlTokenKind::StringLiteral && tok.text.starts_with('$') {
            let raw = tok.text;
            if let Some(second_dollar) = raw[1..].find('$') {
                let delim = &raw[..=second_dollar + 1];
                let inner = raw.strip_prefix(delim).unwrap_or(raw);
                let inner = inner.strip_suffix(delim).unwrap_or(inner);
                return Some(inner.to_owned());
            }
        }
    }
    for tok in tokens_from_name {
        if tok.text.eq_ignore_ascii_case("BEGIN") {
            let after_begin = tok_byte_offset(stmt, tok) + tok.text.len();
            if after_begin < stmt.len() {
                let tail = stmt[after_begin..].trim();
                let body = tail.strip_suffix(';').unwrap_or(tail).trim();
                let body = if body.len() >= 3 && body[body.len() - 3..].eq_ignore_ascii_case("END")
                {
                    &body[..body.len() - 3]
                } else {
                    body
                };
                return Some(body.to_owned());
            }
        }
    }
    for tok in tokens_from_name {
        if tok.kind == SqlTokenKind::Execute {
            let start = tok_byte_offset(stmt, tok);
            return stmt.get(start..).map(|s| s.trim().to_owned());
        }
    }
    None
}

fn is_in_hash_line_comment(src: &str, tok_off: usize) -> bool {
    let line_start = src[..tok_off].rfind('\n').map_or(0, |p| p + 1);
    src[line_start..tok_off].trim_start().starts_with('#')
}

/// Splits a SQL script into top-level semicolon-delimited statements while keeping
/// `BEGIN ... END`, `CASE ... END`, `$$ ... $$`, quotes, and comments intact.
fn split_top_level_sql_statements(src: &str) -> Vec<&str> {
    let tokens = tokenize_sql(src);
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stmt_start = 0usize;
    let mut block_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut i = 0usize;

    while i < tokens.len() {
        let tok = tokens[i];
        let tok_off = tok_byte_offset(src, &tok);
        if is_in_hash_line_comment(src, tok_off) {
            i += 1;
            continue;
        }
        match tok.kind {
            SqlTokenKind::LParen => paren_depth += 1,
            SqlTokenKind::RParen => paren_depth = paren_depth.saturating_sub(1),
            SqlTokenKind::Semicolon if block_depth == 0 && paren_depth == 0 => {
                let end = tok_off + 1;
                let slice = src[stmt_start..end].trim();
                if !slice.is_empty() {
                    out.push(slice);
                }
                stmt_start = end;
            }
            SqlTokenKind::Create if block_depth == 0 && paren_depth == 0 => {
                let off = tok_off;
                let prev_non_ws = src[stmt_start..off].trim();
                if !prev_non_ws.is_empty()
                    && !prev_non_ws.starts_with('#')
                    && src[stmt_start..off].contains('\n')
                {
                    out.push(prev_non_ws);
                    stmt_start = off;
                }
            }
            _ if paren_depth == 0 => {
                let upper = tok.text.to_ascii_uppercase();
                if upper == "BEGIN" {
                    let next_is_tx = tokens.get(i + 1).is_some_and(|nt| {
                        nt.kind == SqlTokenKind::Semicolon
                            || nt.text.eq_ignore_ascii_case("TRANSACTION")
                            || nt.text.eq_ignore_ascii_case("WORK")
                    });
                    if !next_is_tx {
                        block_depth += 1;
                    }
                } else if upper == "CASE"
                    || (matches!(upper.as_str(), "WHILE" | "LOOP")
                        && tokens.get(i - 1).is_none_or(|pt| !pt.text.eq_ignore_ascii_case("END")))
                    || (tok.kind == SqlTokenKind::If
                        && tokens.get(i - 1).is_none_or(|pt| {
                            !pt.text.eq_ignore_ascii_case("END")
                                && !matches!(
                                    pt.kind,
                                    SqlTokenKind::Table
                                        | SqlTokenKind::View
                                        | SqlTokenKind::Index
                                        | SqlTokenKind::Exists
                                )
                        })
                        && tokens.get(i + 1).is_none_or(|nt| nt.kind != SqlTokenKind::LParen)
                        && tokens[i + 1..]
                            .iter()
                            .take(24)
                            .any(|nt| nt.text.eq_ignore_ascii_case("THEN")))
                {
                    block_depth += 1;
                } else if upper == "ELSE" && block_depth == 0 {
                    let off = tok_byte_offset(src, &tok);
                    let prev_non_ws = src[stmt_start..off].trim();
                    if !prev_non_ws.is_empty() {
                        out.push(prev_non_ws);
                        stmt_start = off;
                    }
                } else if upper == "END" {
                    block_depth = block_depth.saturating_sub(1);
                }
            }
            _ => {}
        }
        i += 1;
    }

    if stmt_start < src.len() {
        let tail = src[stmt_start..].trim();
        if !tail.is_empty() {
            out.push(tail);
        }
    }
    out
}

#[cfg(test)]
#[path = "sql_tests.rs"]
mod tests;
