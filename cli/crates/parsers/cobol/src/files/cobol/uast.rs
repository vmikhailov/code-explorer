//! Tree-sitter COBOL (`arborium-cobol`) + dialect-tolerant fixed/free-format CST -> [`UastArena`]
//! lowering pass.

use std::collections::HashSet;
use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, is_kind, line_span, node_text_trimmed, parse_tree,
    subslice_offset, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SqlOperationKind, SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::kinds;

static COBOL_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_cobol::language().into());

pub(crate) fn parse_cobol_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(32));
    let mut builder = CobolUastBuilder {
        source,
        arena: &mut arena,
        program: None,
        imports: Vec::new(),
        paragraphs: Vec::new(),
        top_stmts: Vec::new(),
        current_para_idx: None,
        seen_imports: HashSet::new(),
        seen_calls: HashSet::new(),
        seen_sql_lines: HashSet::new(),
    };

    if let Ok(tree) = parse_tree(&COBOL_LANGUAGE, source, "cobol") {
        builder.visit_ts(tree.root_node());
    }
    builder.scan_cobol_lines();
    let root = builder.finish();
    Ok((arena, root))
}

struct PendingProgram {
    name: SourceSlice,
    span: TextSpan,
    ann_id: NodeId,
}

struct PendingParagraph {
    name: SourceSlice,
    span: TextSpan,
    body_stmts: Vec<NodeId>,
}

struct CobolUastBuilder<'a> {
    source: &'a str,
    arena: &'a mut UastArena,
    program: Option<PendingProgram>,
    imports: Vec<NodeId>,
    paragraphs: Vec<PendingParagraph>,
    top_stmts: Vec<NodeId>,
    current_para_idx: Option<usize>,
    seen_imports: HashSet<String>,
    seen_calls: HashSet<(Option<usize>, String)>,
    seen_sql_lines: HashSet<u32>,
}

impl<'a> CobolUastBuilder<'a> {
    fn visit_ts(&mut self, node: Node<'_>) {
        let k = kinds();
        let span = ts_node_span(node);

        if is_kind(node, k.program_name) {
            let text = node_text_trimmed(node, self.source);
            let name = text.trim_matches(['\'', '"', '.']);
            if !name.is_empty() && self.program.is_none() {
                let ann_name = self.arena.intern_str("cobol:program");
                let ann_id = self.arena.alloc(
                    span,
                    NodePayload::Annotation {
                        name: ann_name,
                        arguments: NodeRange::EMPTY,
                    },
                );
                self.program = Some(PendingProgram {
                    name: slice_of(self.source, name),
                    span,
                    ann_id,
                });
            }
            return;
        }

        if is_kind(node, k.copy_statement) {
            let text = node_text_trimmed(node, self.source);
            if let Some(target) = text
                .split_whitespace()
                .nth(1)
                .map(|s| s.trim_matches(['\'', '"', '.']))
                .filter(|s| !s.is_empty())
                && self.seen_imports.insert(target.to_ascii_uppercase())
            {
                self.imports.push(self.arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: slice_of(self.source, target),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
            return;
        }

        if is_kind(node, k.section_header) || is_kind(node, k.paragraph_header) {
            let text = node_text_trimmed(node, self.source);
            let name = text
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('.');
            if !name.is_empty() && !is_non_proc_section(name) {
                self.enter_paragraph(name, span);
            }
            return;
        }

        if is_kind(node, k.call_statement) {
            let target = first_child_of_kind_id(node, k.string)
                .map(|n| node_text_trimmed(n, self.source).trim_matches(['\'', '"']))
                .or_else(|| {
                    node_text_trimmed(node, self.source)
                        .split_whitespace()
                        .nth(1)
                        .map(|s| s.trim_matches(['\'', '"', '.']))
                });
            if let Some(t) = target.filter(|s| !s.is_empty() && s.len() <= 80) {
                self.push_call(t, span);
            }
            return;
        }

        if is_kind(node, k.perform_procedure) {
            let target = node_text_trimmed(node, self.source)
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('.');
            if !target.is_empty() && target.len() <= 80 {
                self.push_call(target, span);
            }
            return;
        }

        if is_kind(node, k.exec_statement) {
            let text = node_text_trimmed(node, self.source);
            self.handle_exec_text(text, span);
            return;
        }

        if is_kind(node, k.if_header) || is_kind(node, k.evaluate_header) {
            let cf_kind = if is_kind(node, k.evaluate_header) {
                ControlFlowKind::Switch
            } else {
                ControlFlowKind::If
            };
            let id = self.arena.alloc(
                span,
                NodePayload::ControlFlowStatement {
                    kind: cf_kind,
                    is_async: false,
                    condition: None,
                    body: None,
                    else_branch: None,
                    catches: NodeRange::EMPTY,
                    finally_block: None,
                    children: NodeRange::EMPTY,
                },
            );
            self.push_stmt(id);
        }

        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                self.visit_ts(cursor.node());
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    fn scan_cobol_lines(&mut self) {
        let mut in_procedure = false;
        let mut exec_sql_start: Option<(usize, u32)> = None;
        let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(self.source);

        for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
            let line_0 = idx as u32;
            let this_line_start = line_start;
            line_start += raw_line.len();

            // Fixed-format comment indicator `*` or `/` in column 7 (index 6).
            if raw_line.len() > 6 && matches!(raw_line.as_bytes()[6], b'*' | b'/') {
                continue;
            }
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with("*>") || trimmed.starts_with('*') {
                continue;
            }
            let abs_start = this_line_start + (raw_line.len() - raw_line.trim_start().len());
            let sp = line_span(abs_start, abs_start + trimmed.len(), line_0);
            let upper = trimmed.to_ascii_uppercase();

            if upper.contains("PROCEDURE DIVISION") {
                in_procedure = true;
                continue;
            }

            if upper.contains("EXEC SQL") && exec_sql_start.is_none() {
                exec_sql_start = Some((abs_start, line_0));
            }
            if let Some((sql_start, start_l0)) = exec_sql_start {
                if upper.contains("END-EXEC") {
                    let sql_end = abs_start + trimmed.len();
                    let block = &self.source[sql_start..sql_end];
                    let block_span = TextSpan {
                        start_byte: sql_start as u32,
                        end_byte: sql_end as u32,
                        start_line: start_l0,
                        start_col: 0,
                        end_line: line_0,
                        end_col: trimmed.len() as u32,
                    };
                    self.push_sql(block, block_span);
                    exec_sql_start = None;
                }
                continue;
            }

            if upper.contains("EXEC CICS") {
                self.handle_exec_text(trimmed, sp);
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
                if !name.is_empty() && self.program.is_none() {
                    let ann_name = self.arena.intern_str("cobol:program");
                    let ann_id = self.arena.alloc(
                        sp,
                        NodePayload::Annotation {
                            name: ann_name,
                            arguments: NodeRange::EMPTY,
                        },
                    );
                    self.program = Some(PendingProgram {
                        name: slice_of(self.source, name),
                        span: sp,
                        ann_id,
                    });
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
                    self.imports.push(self.arena.alloc(
                        sp,
                        NodePayload::ImportDeclaration {
                            source: slice_of(self.source, target),
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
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
                    self.push_call(target, sp);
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
                    self.push_call(target, sp);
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
                    "EXIT"
                        | "CONTINUE"
                        | "GOBACK"
                        | "END-IF"
                        | "END-PERFORM"
                        | "END-EVALUATE"
                ) {
                    self.enter_paragraph(para, sp);
                }
            }
        }
    }

    fn enter_paragraph(&mut self, name: &'a str, span: TextSpan) {
        let key = name.to_ascii_uppercase();
        if let Some(existing_idx) = self
            .paragraphs
            .iter()
            .position(|p| self.arena.slice_trimmed(p.name, self.source).eq_ignore_ascii_case(&key))
        {
            self.current_para_idx = Some(existing_idx);
            return;
        }
        self.paragraphs.push(PendingParagraph {
            name: slice_of(self.source, name),
            span,
            body_stmts: Vec::new(),
        });
        self.current_para_idx = Some(self.paragraphs.len() - 1);
    }

    fn push_call(&mut self, target: &'a str, span: TextSpan) {
        if !self
            .seen_calls
            .insert((self.current_para_idx, target.to_ascii_uppercase()))
        {
            return;
        }
        let call_id = self.arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: slice_of(self.source, target),
                arguments: NodeRange::EMPTY,
            },
        );
        self.push_stmt(call_id);
    }

    fn handle_exec_text(&mut self, text: &'a str, span: TextSpan) {
        let upper = text.to_ascii_uppercase();
        if upper.contains("EXEC SQL") {
            self.push_sql(text, span);
        } else if upper.contains("EXEC CICS")
            && let Some(idx) = upper.find("PROGRAM(")
        {
            let rest = &text[idx + "PROGRAM(".len()..];
            if let Some(end) = rest.find(')') {
                let prog = rest[..end].trim().trim_matches(['\'', '"']);
                if !prog.is_empty() {
                    self.push_call(prog, span);
                }
            }
        }
    }

    fn push_sql(&mut self, raw: &'a str, span: TextSpan) {
        if !self.seen_sql_lines.insert(span.start_line) {
            return;
        }
        let upper = raw.to_ascii_uppercase();
        let op = if upper.contains("SELECT ") {
            SqlOperationKind::Select
        } else if upper.contains("INSERT ") {
            SqlOperationKind::Insert
        } else if upper.contains("UPDATE ") {
            SqlOperationKind::Update
        } else if upper.contains("DELETE ") {
            SqlOperationKind::Delete
        } else {
            SqlOperationKind::Unknown
        };
        let id = self.arena.alloc(
            span,
            NodePayload::SqlStatement {
                operation: op,
                raw_sql: slice_of(self.source, raw),
            },
        );
        self.push_stmt(id);
    }

    fn push_stmt(&mut self, id: NodeId) {
        if let Some(pidx) = self.current_para_idx
            && let Some(para) = self.paragraphs.get_mut(pidx)
        {
            para.body_stmts.push(id);
        } else {
            self.top_stmts.push(id);
        }
    }

    fn finish(self) -> NodeId {
        let mut para_ids = Vec::with_capacity(self.paragraphs.len());
        for p in self.paragraphs {
            let body = if p.body_stmts.is_empty() {
                None
            } else {
                let stmts = self.arena.push_children(&p.body_stmts);
                Some(self.arena.alloc(
                    p.span,
                    NodePayload::BlockStatement {
                        statements: stmts,
                        has_comment: false,
                    },
                ))
            };
            para_ids.push(self.arena.alloc(
                p.span,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name: p.name,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body,
                },
            ));
        }

        let mut doc_kids = self.imports;
        if let Some(prog) = self.program {
            let mut members = para_ids;
            members.extend(self.top_stmts);
            let anns = self.arena.push_children(&[prog.ann_id]);
            let member_range = self.arena.push_children(&members);
            doc_kids.push(self.arena.alloc(
                prog.span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Class,
                    name: prog.name,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: anns,
                    base_types: NodeRange::EMPTY,
                    members: member_range,
                },
            ));
        } else {
            doc_kids.extend(para_ids);
            doc_kids.extend(self.top_stmts);
        }

        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: self.source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: self.source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let children = self.arena.push_children(&doc_kids);
        let doc = self.arena.alloc(doc_span, NodePayload::Document { children });
        self.arena.set_parents(children, doc);
        self.arena.root = Some(doc);
        doc
    }
}

fn is_non_proc_section(name: &str) -> bool {
    matches!(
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
}

#[inline]
fn slice_of(source: &str, sub: &str) -> SourceSlice {
    if sub.is_empty() {
        return SourceSlice::EMPTY;
    }
    let off = subslice_offset(source, sub);
    SourceSlice::new(off, off + sub.len())
}
