//! Tree-sitter SQL DDL/DML parser (`.sql`) powered by `tree-sitter-sequel`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `CREATE [OR REPLACE] TABLE / VIEW / MATERIALIZED VIEW / PROCEDURE / FUNCTION / TRIGGER / INDEX`,
//! `ALTER TABLE`, `REFERENCES` foreign keys -> `DependsOn`, and `SELECT`/`INSERT`/`UPDATE`/`DELETE`
//! inside views, procedures, and triggers -> `ReadsFrom`/`WritesTo`.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, extract_sql_table_ops, ids, line_range,
    node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static SQL_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_sequel::LANGUAGE.into());

define_node_kinds! {
    struct SqlKinds {
        alter_table => "alter_table",
        create_function => "create_function",
        create_index => "create_index",
        create_materialized_view => "create_materialized_view",
        create_procedure => "create_procedure",
        create_table => "create_table",
        create_trigger => "create_trigger",
        create_view => "create_view",
        identifier => "identifier",
        keyword_create => "keyword_create",
        keyword_materialized => "keyword_materialized",
        keyword_on => "keyword_on",
        keyword_references => "keyword_references",
        keyword_temp => "keyword_temp",
        keyword_temporary => "keyword_temporary",
        keyword_trigger => "keyword_trigger",
        object_reference => "object_reference",
    }
}

static SQL_KINDS: LazyLock<SqlKinds> = LazyLock::new(|| SqlKinds::from_language(&SQL_LANGUAGE));

/// Tree-sitter SQL DDL/DML parser (`.sql`).
pub struct SqlParser;

impl LanguageParser for SqlParser {
    fn name(&self) -> &'static str {
        "sql"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["sql", "ddl", "psql", "plsql"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let Ok(tree) = parse_tree(&SQL_LANGUAGE, ctx.source, self.name()) else {
            // Large semicolon-less T-SQL dump scripts can exceed the Tree-sitter parse budget;
            // fall back to linear SQL table-op extraction so tables & lineage are still captured.
            let mut seen = FxHashSet::default();
            for op in extract_sql_table_ops(ctx.source) {
                let tid = ids::table_id(&op.table_name);
                if seen.insert(tid.clone()) {
                    pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("sql"),
                    );
                }
                pf.add_edge(ExtractedEdge::new(&file_id, &tid, op.rel_kind));
            }
            return Ok(pf);
        };

        let mut walk = SqlWalk {
            k: &SQL_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            temp_tables: FxHashSet::default(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct SqlWalk<'a, 'b> {
    k: &'static SqlKinds,
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    temp_tables: FxHashSet<String>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> SqlWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn add_edge_once(&mut self, from: &str, to: &str, kind: RelationshipKind) {
        let key = (from.to_owned(), to.to_owned(), kind);
        if self.seen_edges.insert(key) {
            self.pf.add_edge(ExtractedEdge::new(from, to, kind));
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = self.k;
        let kid = node.kind_id();

        if kid == k.create_table {
            self.handle_create_table(node);
            return;
        }
        if kid == k.create_view || kid == k.create_materialized_view {
            self.handle_create_view(node);
            return;
        }
        if kid == k.alter_table {
            self.handle_alter_table(node);
            return;
        }
        if kid == k.create_procedure || kid == k.create_function {
            self.handle_create_routine(node);
            return;
        }
        if kid == k.create_trigger {
            self.handle_create_trigger(node);
            return;
        }
        if kid == k.create_index {
            self.handle_create_index(node);
            return;
        }
        if node.is_error()
            && has_descendant_kind_id(node, k.keyword_create)
            && has_descendant_kind_id(node, k.keyword_trigger)
        {
            self.handle_create_trigger(node);
            return;
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_create_table(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(name) = extract_first_object_name(k, node, self.src) else {
            return;
        };
        if has_descendant_kind_id(node, k.keyword_temp)
            || has_descendant_kind_id(node, k.keyword_temporary)
        {
            self.temp_tables.insert(name.to_ascii_lowercase());
            return;
        }
        let (start, end) = line_range(node);
        let table_id = ids::table_id(&name);
        let table_node = ExtractedNode::new(&table_id, NodeKind::Table, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("sql")
            .with_line_range(start, end)
            .with_prop("table_type", json!("table"));

        if self.add_node_once(table_node) {
            self.add_edge_once(self.file_id, &table_id, RelationshipKind::Contains);
        }

        self.wire_foreign_keys(node, &table_id);
    }

    fn handle_create_view(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(name) = extract_first_object_name(k, node, self.src) else {
            return;
        };
        let is_mat = node.kind_id() == k.create_materialized_view
            || has_descendant_kind_id(node, k.keyword_materialized);
        let table_type = if is_mat { "materialized_view" } else { "view" };
        let (start, end) = line_range(node);
        let view_id = ids::table_id(&name);
        let view_node = ExtractedNode::new(&view_id, NodeKind::Table, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("sql")
            .with_line_range(start, end)
            .with_prop("table_type", json!(table_type));

        if self.add_node_once(view_node) {
            self.add_edge_once(self.file_id, &view_id, RelationshipKind::Contains);
        }

        let body_sql = node_text_trimmed(node, self.src);
        self.wire_dml_lineage(body_sql, &view_id, Some(&name));
    }

    fn handle_alter_table(&mut self, node: Node<'_>) {
        let Some(name) = extract_first_object_name(self.k, node, self.src) else {
            return;
        };
        let (start, end) = line_range(node);
        let table_id = ids::table_id(&name);
        let table_node = ExtractedNode::new(&table_id, NodeKind::Table, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("sql")
            .with_line_range(start, end)
            .with_prop("table_type", json!("table"));

        if self.add_node_once(table_node) {
            self.add_edge_once(self.file_id, &table_id, RelationshipKind::Contains);
        }

        self.wire_foreign_keys(node, &table_id);
    }

    fn handle_create_routine(&mut self, node: Node<'_>) {
        let Some(name) = extract_first_object_name(self.k, node, self.src) else {
            return;
        };
        let routine_kind = if node.kind_id() == self.k.create_function {
            "function"
        } else {
            "procedure"
        };
        let (start, end) = line_range(node);
        let proc_id = ids::symbol_id(self.file_path, NodeKind::Procedure, &name);
        let proc_node = ExtractedNode::new(&proc_id, NodeKind::Procedure, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("sql")
            .with_line_range(start, end)
            .with_prop("routine_kind", json!(routine_kind));

        if self.add_node_once(proc_node) {
            self.add_edge_once(self.file_id, &proc_id, RelationshipKind::Contains);
        }

        let body_sql = node_text_trimmed(node, self.src);
        self.wire_dml_lineage(body_sql, &proc_id, None);
    }

    fn handle_create_trigger(&mut self, node: Node<'_>) {
        let k = self.k;
        let refs = collect_direct_and_shallow_object_refs(k, node, self.src);
        let Some(trig_name) = find_object_after_keyword_id(k, node, k.keyword_trigger, self.src)
            .or_else(|| refs.first().cloned())
        else {
            return;
        };
        let (start, end) = line_range(node);
        let trig_id = ids::symbol_id(self.file_path, NodeKind::Procedure, &trig_name);
        let trig_node = ExtractedNode::new(&trig_id, NodeKind::Procedure, trig_name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("sql")
            .with_line_range(start, end)
            .with_prop("routine_kind", json!("trigger"));

        if self.add_node_once(trig_node) {
            self.add_edge_once(self.file_id, &trig_id, RelationshipKind::Contains);
        }

        if let Some(target_table) = find_object_after_keyword_id(k, node, k.keyword_on, self.src)
            .or_else(|| refs.get(1).cloned())
        {
            let target_id = ids::table_id(&target_table);
            self.add_node_once(
                ExtractedNode::new(&target_id, NodeKind::Table, target_table.as_str())
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("sql")
                    .with_prop("table_type", json!("table")),
            );
            self.add_edge_once(&target_id, &trig_id, RelationshipKind::Triggers);
        }

        let body_sql = node_text_trimmed(node, self.src);
        self.wire_dml_lineage(body_sql, &trig_id, None);
    }

    fn handle_create_index(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(name) = extract_first_object_name(k, node, self.src) else {
            return;
        };
        let (start, end) = line_range(node);
        let idx_id = ids::member_id(self.file_path, &name);
        let idx_node = ExtractedNode::new(&idx_id, NodeKind::Member, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("sql")
            .with_line_range(start, end)
            .with_prop("member_kind", json!("index"));

        if self.add_node_once(idx_node) {
            self.add_edge_once(self.file_id, &idx_id, RelationshipKind::Contains);
        }

        if let Some(table_name) = find_object_after_keyword_id(k, node, k.keyword_on, self.src) {
            let table_id = ids::table_id(&table_name);
            self.add_node_once(
                ExtractedNode::new(&table_id, NodeKind::Table, table_name.as_str())
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("sql")
                    .with_prop("table_type", json!("table")),
            );
            self.add_edge_once(&table_id, &idx_id, RelationshipKind::HasMember);
        }
    }

    fn wire_foreign_keys(&mut self, node: Node<'_>, owner_table_id: &str) {
        let mut fk_targets = Vec::new();
        collect_fk_references(self.k, node, self.src, &mut fk_targets);
        for target_table in fk_targets {
            let target_id = ids::table_id(&target_table);
            if target_id == owner_table_id {
                continue;
            }
            self.add_node_once(
                ExtractedNode::new(&target_id, NodeKind::Table, target_table.as_str())
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("sql")
                    .with_prop("table_type", json!("table")),
            );
            self.add_edge_once(owner_table_id, &target_id, RelationshipKind::DependsOn);
        }
    }

    fn wire_dml_lineage(&mut self, sql_body: &str, owner_id: &str, skip_self_name: Option<&str>) {
        for op in extract_sql_table_ops(sql_body) {
            if skip_self_name.is_some_and(|s| s.eq_ignore_ascii_case(&op.table_name)) {
                continue;
            }
            if self.temp_tables.contains(&op.table_name.to_ascii_lowercase()) {
                continue;
            }
            let target_id = ids::table_id(&op.table_name);
            self.add_node_once(
                ExtractedNode::new(&target_id, NodeKind::Table, op.table_name.as_str())
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("sql")
                    .with_prop("table_type", json!("table")),
            );
            self.add_edge_once(owner_id, &target_id, op.rel_kind);
        }
    }
}

fn clean_sql_ident(raw: &str) -> String {
    let cleaned = raw
        .trim()
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'));
    cleaned
        .rsplit('.')
        .next()
        .unwrap_or(cleaned)
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'))
        .to_owned()
}

fn is_ident_or_obj(k: &SqlKinds, kid: u16) -> bool {
    kid == k.object_reference || kid == k.identifier
}

fn extract_first_object_name(k: &SqlKinds, node: Node<'_>, src: &str) -> Option<String> {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if is_ident_or_obj(k, child.kind_id()) {
            let name = clean_sql_ident(node_text_trimmed(child, src));
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

fn find_object_after_keyword_id(
    k: &SqlKinds,
    node: Node<'_>,
    keyword_id: u16,
    src: &str,
) -> Option<String> {
    let mut seen_kw = false;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let kid = child.kind_id();
        if kid == keyword_id {
            seen_kw = true;
            continue;
        }
        if seen_kw && is_ident_or_obj(k, kid) {
            let name = clean_sql_ident(node_text_trimmed(child, src));
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

fn collect_direct_and_shallow_object_refs(k: &SqlKinds, node: Node<'_>, src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if is_ident_or_obj(k, child.kind_id()) {
            let name = clean_sql_ident(node_text_trimmed(child, src));
            if !name.is_empty() {
                out.push(name);
            }
        }
    }
    out
}

fn has_descendant_kind_id(node: Node<'_>, target_id: u16) -> bool {
    if node.kind_id() == target_id {
        return true;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if has_descendant_kind_id(child, target_id) {
            return true;
        }
    }
    false
}

fn collect_fk_references(k: &SqlKinds, node: Node<'_>, src: &str, out: &mut Vec<String>) {
    let mut seen_ref_kw = false;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let kid = child.kind_id();
        if kid == k.keyword_references {
            seen_ref_kw = true;
            continue;
        }
        if seen_ref_kw && is_ident_or_obj(k, kid) {
            let name = clean_sql_ident(node_text_trimmed(child, src));
            if !name.is_empty() {
                out.push(name);
            }
            seen_ref_kw = false;
            continue;
        }
        collect_fk_references(k, child, src, out);
    }
}

#[cfg(test)]
#[path = "sql_tests.rs"]
mod tests;
