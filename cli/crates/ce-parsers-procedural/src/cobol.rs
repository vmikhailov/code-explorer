//! Tree-sitter COBOL parser (`.cob`, `.cbl`, `.cpy`, `.cobol`) powered by `arborium-cobol`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `PROGRAM-ID` programs (`Type` + `EntryPoint`), `COPY` copybook dependencies (`DependsOn`),
//! `SECTION` and paragraph headers (`Function`), `CALL` and `PERFORM` invocations (`Calls`),
//! and `EXEC SQL` / `EXEC CICS` embedded database tables (`Table` + `QueriesDb`) and program links.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_test_file_path,
    line_range, node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser,
    NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static COBOL_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_cobol::language().into());

define_node_kinds! {
    struct CobolKinds {
        call_statement => "call_statement",
        copy_statement => "copy_statement",
        exec_statement => "exec_statement",
        paragraph_header => "paragraph_header",
        perform_procedure => "perform_procedure",
        program_definition => "program_definition",
        program_name => "program_name",
        section_header => "section_header",
        string => "string",
    }
}

static COBOL_KINDS: LazyLock<CobolKinds> =
    LazyLock::new(|| CobolKinds::from_language(&COBOL_LANGUAGE));

/// Tree-sitter COBOL parser (`.cob`, `.cbl`, `.cpy`, `.cobol`).
pub struct CobolParser;

impl LanguageParser for CobolParser {
    fn name(&self) -> &'static str {
        "cobol"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["cob", "cbl", "cpy", "cobol"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.contains("test") && is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = CobolWalk {
            k: &COBOL_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            program_name: None,
            program_id: None,
            current_fn: None,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            seen_imports: FxHashSet::default(),
            seen_calls: FxHashSet::default(),
            pf: &mut pf,
        };
        if let Ok(tree) = parse_tree(&COBOL_LANGUAGE, ctx.source, self.name()) {
            walk.visit(tree.root_node());
        }
        walk.scan_cobol_lines();
        Ok(pf)
    }
}

struct CobolWalk<'a, 'b> {
    k: &'static CobolKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    program_name: Option<String>,
    program_id: Option<String>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl CobolWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.program_name {
            let name = node_text_trimmed(node, self.src).trim_matches(['\'', '"', '.']);
            if !name.is_empty() {
                let type_id = ids::type_id(self.file_path, name);
                let (sl, el) = line_range(node);
                if self.seen_nodes.insert(type_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&type_id, NodeKind::Type, name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("cobol")
                            .with_symbol(name)
                            .with_line_range(sl, el)
                            .with_prop("type_kind", json!("program"))
                            .with_prop("is_test", json!(self.is_test)),
                    );
                }
                self.add_edge(self.file_id, &type_id, RelationshipKind::Contains);

                let ep_id = ids::entrypoint_id(self.project_name, "cobol", name);
                if self.seen_nodes.insert(ep_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::EntryPoint, name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("cobol")
                            .with_line_range(sl, el),
                    );
                }
                self.add_edge(&ep_id, &type_id, RelationshipKind::Calls);

                self.program_name = Some(name.to_owned());
                self.program_id = Some(type_id);
            }
            return;
        }

        if kid == self.k.copy_statement {
            let text = node_text_trimmed(node, self.src);
            if let Some(target) = text
                .split_whitespace()
                .nth(1)
                .map(|s| s.trim_matches(['\'', '"', '.']))
                .filter(|s| !s.is_empty())
            {
                let line = node.start_position().row as u32 + 1;
                if self.seen_imports.insert(target.to_ascii_uppercase()) {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                            .with_line(line),
                    );
                }
            }
            return;
        }

        if kid == self.k.section_header || kid == self.k.paragraph_header {
            let text = node_text_trimmed(node, self.src);
            let name = text
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('.');
            if !name.is_empty()
                && !matches!(
                    name.to_ascii_uppercase().as_str(),
                    "WORKING-STORAGE"
                        | "LOCAL-STORAGE"
                        | "LINKAGE"
                        | "FILE"
                        | "CONFIGURATION"
                        | "INPUT-OUTPUT"
                        | "FILE-CONTROL"
                        | "I-O-CONTROL"
                )
            {
                let qualified = if let Some(ref prog) = self.program_name {
                    format!("{prog}.{name}")
                } else {
                    name.to_owned()
                };
                let fn_id = ids::function_id(self.file_path, &qualified);
                let (sl, el) = line_range(node);
                let owner = self
                    .program_id
                    .as_deref()
                    .unwrap_or(self.file_id)
                    .to_owned();
                if self.seen_nodes.insert(fn_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&fn_id, NodeKind::Function, name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("cobol")
                            .with_symbol(&qualified)
                            .with_line_range(sl, el)
                            .with_prop("is_test", json!(self.is_test)),
                    );
                }
                self.add_edge(&owner, &fn_id, RelationshipKind::Contains);
                self.current_fn = Some(fn_id);
            }
            return;
        }

        if kid == self.k.call_statement {
            let target = first_child_of_kind_id(node, self.k.string)
                .map(|n| node_text_trimmed(n, self.src).trim_matches(['\'', '"']))
                .or_else(|| {
                    node_text_trimmed(node, self.src)
                        .split_whitespace()
                        .nth(1)
                        .map(|s| s.trim_matches(['\'', '"', '.']))
                });
            if let Some(t) = target.filter(|s| !s.is_empty() && s.len() <= 80) {
                let src_id = self
                    .current_fn
                    .as_deref()
                    .or(self.program_id.as_deref())
                    .unwrap_or(self.file_id)
                    .to_owned();
                let line = node.start_position().row as u32 + 1;
                if self.seen_calls.insert((src_id.clone(), t.to_owned())) {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&src_id, t, RelationshipKind::Calls).with_line(line),
                    );
                }
            }
            return;
        }

        if kid == self.k.perform_procedure {
            let target = node_text_trimmed(node, self.src)
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('.');
            if !target.is_empty() && target.len() <= 80 {
                let src_id = self
                    .current_fn
                    .as_deref()
                    .or(self.program_id.as_deref())
                    .unwrap_or(self.file_id)
                    .to_owned();
                let line = node.start_position().row as u32 + 1;
                if self.seen_calls.insert((src_id.clone(), target.to_owned())) {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&src_id, target, RelationshipKind::Calls)
                            .with_line(line),
                    );
                }
            }
            return;
        }

        if kid == self.k.exec_statement {
            self.extract_exec(node);
            return;
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn extract_exec(&mut self, node: Node<'_>) {
        let text = node_text_trimmed(node, self.src);
        let upper = text.to_ascii_uppercase();
        let line = node.start_position().row as u32 + 1;
        let src_id = self
            .current_fn
            .as_deref()
            .or(self.program_id.as_deref())
            .unwrap_or(self.file_id)
            .to_owned();

        if upper.contains("EXEC SQL") {
            let tokens: Vec<&str> = text
                .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';'))
                .filter(|t| !t.is_empty())
                .collect();
            for w in tokens.windows(2) {
                let k = w[0].to_ascii_uppercase();
                if matches!(k.as_str(), "FROM" | "INTO" | "UPDATE" | "JOIN") {
                    let tbl = w[1].trim_matches(['"', '\'', '`']);
                    if !tbl.is_empty() && !tbl.starts_with(':') {
                        let tbl_id = ids::table_id(tbl);
                        if self.seen_nodes.insert(tbl_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&tbl_id, NodeKind::Table, tbl)
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("cobol")
                                    .with_line_range(line, line)
                                    .with_prop("orm", json!("exec_sql")),
                            );
                        }
                        self.add_edge(&src_id, &tbl_id, RelationshipKind::QueriesDb);
                    }
                }
            }
        } else if upper.contains("EXEC CICS")
            && let Some(idx) = upper.find("PROGRAM(")
        {
            let rest = &text[idx + "PROGRAM(".len()..];
            if let Some(end) = rest.find(')') {
                let prog = rest[..end].trim().trim_matches(['\'', '"']);
                if !prog.is_empty() && self.seen_calls.insert((src_id.clone(), prog.to_owned())) {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&src_id, prog, RelationshipKind::Calls).with_line(line),
                    );
                }
            }
        }
    }

    fn add_edge(&mut self, from: &str, to: &str, kind: RelationshipKind) {
        if self
            .seen_edges
            .insert((from.to_owned(), to.to_owned(), kind))
        {
            self.pf.add_edge(ExtractedEdge::new(from, to, kind));
        }
    }

    /// Dialect-tolerant line scan for fixed-format (IBM z/OS) and free-format (GnuCOBOL)
    /// constructs (`PROGRAM-ID`, `COPY`, `CALL`, `PERFORM`, `EXEC SQL`, `EXEC CICS`, paragraphs).
    fn scan_cobol_lines(&mut self) {
        let mut in_procedure = false;
        let mut in_exec_sql = false;

        for (idx, raw_line) in self.src.lines().enumerate() {
            let line_no = idx as u32 + 1;
            // Fixed-format comment indicator `*` or `/` in column 7 (index 6)
            if raw_line.len() > 6 && matches!(raw_line.as_bytes()[6], b'*' | b'/') {
                continue;
            }
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with("*>") || trimmed.starts_with('*') {
                continue;
            }
            let upper = trimmed.to_ascii_uppercase();

            if upper.contains("PROCEDURE DIVISION") {
                in_procedure = true;
                continue;
            }
            if upper.contains("END-EXEC") {
                in_exec_sql = false;
                continue;
            }
            if upper.contains("EXEC SQL") {
                in_exec_sql = true;
            }
            if in_exec_sql {
                let tokens: Vec<&str> = trimmed
                    .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';'))
                    .filter(|t| !t.is_empty())
                    .collect();
                let src_id = self
                    .current_fn
                    .as_deref()
                    .or(self.program_id.as_deref())
                    .unwrap_or(self.file_id)
                    .to_owned();
                for w in tokens.windows(2) {
                    let kw = w[0].to_ascii_uppercase();
                    if matches!(kw.as_str(), "FROM" | "INTO" | "UPDATE" | "JOIN") {
                        let tbl = w[1].trim_matches(['"', '\'', '`', '.']);
                        if !tbl.is_empty() && !tbl.starts_with(':') {
                            let tbl_id = ids::table_id(tbl);
                            if self.seen_nodes.insert(tbl_id.clone()) {
                                self.pf.add_node(
                                    ExtractedNode::new(&tbl_id, NodeKind::Table, tbl)
                                        .with_path(self.file_path)
                                        .with_file_path(self.file_path)
                                        .with_language("cobol")
                                        .with_line_range(line_no, line_no)
                                        .with_prop("orm", json!("exec_sql")),
                                );
                            }
                            self.add_edge(&src_id, &tbl_id, RelationshipKind::QueriesDb);
                        }
                    }
                }
                continue;
            }

            if let Some(pos) = upper.find("PROGRAM-ID") {
                let rest = &trimmed[pos + "PROGRAM-ID".len()..];
                let name = rest
                    .trim_start_matches(['.', ' ', '\t'])
                    .split(|c: char| c.is_whitespace() || c == '.')
                    .next()
                    .unwrap_or("")
                    .trim_matches(['\'', '"']);
                if !name.is_empty() {
                    let type_id = ids::type_id(self.file_path, name);
                    if self.seen_nodes.insert(type_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&type_id, NodeKind::Type, name)
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("cobol")
                                .with_symbol(name)
                                .with_line_range(line_no, line_no)
                                .with_prop("type_kind", json!("program"))
                                .with_prop("is_test", json!(self.is_test)),
                        );
                    }
                    self.add_edge(self.file_id, &type_id, RelationshipKind::Contains);
                    let ep_id = ids::entrypoint_id(self.project_name, "cobol", name);
                    if self.seen_nodes.insert(ep_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, name)
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("cobol")
                                .with_line_range(line_no, line_no),
                        );
                    }
                    self.add_edge(&ep_id, &type_id, RelationshipKind::Calls);
                    self.program_name = Some(name.to_owned());
                    self.program_id = Some(type_id);
                }
                continue;
            }

            if upper.starts_with("COPY ") {
                if let Some(target) = trimmed
                    .split_whitespace()
                    .nth(1)
                    .map(|s| s.trim_matches(['\'', '"', '.']))
                    .filter(|s| !s.is_empty())
                    && self.seen_imports.insert(target.to_ascii_uppercase())
                {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
                continue;
            }

            if upper.starts_with("CALL ") {
                if let Some(target) = trimmed
                    .split_whitespace()
                    .nth(1)
                    .map(|s| s.trim_matches(['\'', '"', '.']))
                    .filter(|s| !s.is_empty() && s.len() <= 80)
                {
                    let src_id = self
                        .current_fn
                        .as_deref()
                        .or(self.program_id.as_deref())
                        .unwrap_or(self.file_id)
                        .to_owned();
                    if self.seen_calls.insert((src_id.clone(), target.to_owned())) {
                        self.pf.add_unresolved(
                            UnresolvedRef::new(&src_id, target, RelationshipKind::Calls)
                                .with_line(line_no),
                        );
                    }
                }
                continue;
            }

            if upper.starts_with("PERFORM ") {
                if let Some(target) = trimmed
                    .split_whitespace()
                    .nth(1)
                    .map(|s| s.trim_end_matches('.'))
                    .filter(|s| {
                        !s.is_empty()
                            && !matches!(
                                s.to_ascii_uppercase().as_str(),
                                "UNTIL" | "VARYING" | "WITH" | "TEST" | "TIMES"
                            )
                    })
                {
                    let src_id = self
                        .current_fn
                        .as_deref()
                        .or(self.program_id.as_deref())
                        .unwrap_or(self.file_id)
                        .to_owned();
                    if self.seen_calls.insert((src_id.clone(), target.to_owned())) {
                        self.pf.add_unresolved(
                            UnresolvedRef::new(&src_id, target, RelationshipKind::Calls)
                                .with_line(line_no),
                        );
                    }
                }
                continue;
            }

            if in_procedure
                && trimmed.ends_with('.')
                && !trimmed.contains(' ')
                && trimmed.len() >= 3
                && trimmed.len() <= 64
            {
                let para = trimmed.trim_end_matches('.');
                if !matches!(
                    para.to_ascii_uppercase().as_str(),
                    "EXIT" | "CONTINUE" | "GOBACK" | "END-IF" | "END-PERFORM" | "END-EVALUATE"
                ) {
                    let qualified = if let Some(ref prog) = self.program_name {
                        format!("{prog}.{para}")
                    } else {
                        para.to_owned()
                    };
                    let fn_id = ids::function_id(self.file_path, &qualified);
                    let owner = self
                        .program_id
                        .as_deref()
                        .unwrap_or(self.file_id)
                        .to_owned();
                    if self.seen_nodes.insert(fn_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&fn_id, NodeKind::Function, para)
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("cobol")
                                .with_symbol(&qualified)
                                .with_line_range(line_no, line_no)
                                .with_prop("is_test", json!(self.is_test)),
                        );
                    }
                    self.add_edge(&owner, &fn_id, RelationshipKind::Contains);
                    self.current_fn = Some(fn_id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cobol_program_copybook_paragraphs_and_calls() {
        let src = "\
       IDENTIFICATION DIVISION.
       PROGRAM-ID. ORDERPROC.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       COPY ORDERREC.
       PROCEDURE DIVISION.
       MAIN-PARA.
           PERFORM VALIDATE-ORDER.
           CALL 'BILLINGSVC'.
           STOP RUN.
       VALIDATE-ORDER.
           DISPLAY 'OK'.
";
        let ctx = ParseContext::new("src/ORDERPROC.cbl", src);
        let pf = CobolParser.parse(&ctx).expect("COBOL parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "ORDERPROC"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "ORDERPROC"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "MAIN-PARA"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "VALIDATE-ORDER"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "ORDERREC"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "BILLINGSVC"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "VALIDATE-ORDER"));
    }
}
