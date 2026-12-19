//! Pure-Rust UAST SAP ABAP / ABAP Objects file parser (`.abap`, including abapGit
//! `.clas.abap`, `.intf.abap`, `.prog.abap`, `.fugr.abap`).
//!
//! Zero `std::fs`, zero `ce-ontology`, zero `tree_sitter`.

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span, subslice_offset,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, IdentifierRole,
    LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SqlOperationKind,
    SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("abap");

#[derive(Debug, Default, Clone, Copy)]
pub struct AbapParser;

impl FileParser for AbapParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["abap"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.contains(".testclasses.")
            || lower.ends_with("_test.abap")
            || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_abap_to_uast(ctx.source))
    }
}

struct PendingType {
    key_lower: String,
    kind: TypeSyntaxKind,
    name: SourceSlice,
    span: TextSpan,
    modifiers: SyntaxModifiers,
    annotations: Vec<NodeId>,
    base_types: Vec<NodeId>,
    members: Vec<NodeId>,
}

struct PendingFn {
    kind: FunctionSyntaxKind,
    name: SourceSlice,
    span: TextSpan,
    modifiers: SyntaxModifiers,
    body_stmts: Vec<NodeId>,
    owner_type_idx: Option<usize>,
}

fn parse_abap_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(32));
    let mut top_items: Vec<NodeId> = Vec::new();
    let mut pending_types: Vec<PendingType> = Vec::new();
    let mut current_type_idx: Option<usize> = None;
    let mut current_fn: Option<PendingFn> = None;
    let mut current_vis = SyntaxModifiers::PUBLIC;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let line_0 = idx as u32;
        let this_line_start = line_start;
        line_start += raw_line.len();

        // Full-line ABAP comment starts with `*` in column 0.
        if raw_line.starts_with('*') {
            continue;
        }
        let code_raw = strip_abap_comment(raw_line);
        let code = code_raw.trim();
        if code.is_empty() {
            continue;
        }

        let abs_start = this_line_start + (code_raw.len() - code_raw.trim_start().len());
        let sp = line_span(abs_start, abs_start + code.len(), line_0);

        let tokens: Vec<&str> = code
            .split(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ':' | '(' | ')'))
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            continue;
        }
        let kw0 = tokens[0].to_ascii_uppercase();

        match kw0.as_str() {
            "REPORT" | "PROGRAM" => {
                if let Some(&name) = tokens.get(1) {
                    let kw_slice = slice_of(source, tokens[0]);
                    let name_slice = slice_of(source, name);
                    let arg_id = arena.alloc(
                        sp,
                        NodePayload::IdentifierExpression {
                            name: name_slice,
                            role: IdentifierRole::Symbol,
                        },
                    );
                    let args = arena.push_children(&[arg_id]);
                    top_items.push(arena.alloc(
                        sp,
                        NodePayload::Annotation {
                            name: kw_slice,
                            arguments: args,
                        },
                    ));
                }
            }
            "INCLUDE" => {
                if let Some(&target) = tokens.get(1) {
                    top_items.push(arena.alloc(
                        sp,
                        NodePayload::ImportDeclaration {
                            source: slice_of(source, target),
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
                }
            }
            "CLASS" | "INTERFACE" => {
                if let Some(&name) = tokens.get(1) {
                    let upper_code = code.to_ascii_uppercase();
                    if upper_code.contains("DEFERRED") || upper_code.contains("LOAD") {
                        continue;
                    }
                    let key_lower = name.to_ascii_lowercase();
                    let type_idx = if let Some(pos) =
                        pending_types.iter().position(|t| t.key_lower == key_lower)
                    {
                        pending_types[pos].span.end_byte = sp.end_byte;
                        pending_types[pos].span.end_line = sp.end_line;
                        pos
                    } else {
                        let tkind = if kw0 == "INTERFACE" {
                            TypeSyntaxKind::Interface
                        } else {
                            TypeSyntaxKind::Class
                        };
                        let mut mods = SyntaxModifiers::NONE;
                        if upper_code.contains("PUBLIC") {
                            mods.insert(SyntaxModifiers::PUBLIC);
                        }
                        if upper_code.contains("ABSTRACT") {
                            mods.insert(SyntaxModifiers::ABSTRACT);
                        }
                        if upper_code.contains("FINAL") {
                            mods.insert(SyntaxModifiers::SEALED);
                        }
                        let mut anns = Vec::new();
                        if let Some(ft_pos) = upper_code.find("FOR TESTING") {
                            let ft_str = &code[ft_pos..ft_pos + "FOR TESTING".len()];
                            anns.push(arena.alloc(
                                sp,
                                NodePayload::Annotation {
                                    name: slice_of(source, ft_str),
                                    arguments: NodeRange::EMPTY,
                                },
                            ));
                        }
                        pending_types.push(PendingType {
                            key_lower,
                            kind: tkind,
                            name: slice_of(source, name),
                            span: sp,
                            modifiers: mods,
                            annotations: anns,
                            base_types: Vec::new(),
                            members: Vec::new(),
                        });
                        pending_types.len() - 1
                    };

                    for w in tokens.windows(3) {
                        if w[0].eq_ignore_ascii_case("INHERITING")
                            && w[1].eq_ignore_ascii_case("FROM")
                        {
                            let tr = arena.alloc(
                                sp,
                                NodePayload::TypeReference {
                                    kind: TypeRefKind::Named,
                                    name: slice_of(source, w[2]),
                                    type_args: NodeRange::EMPTY,
                                },
                            );
                            pending_types[type_idx].base_types.push(arena.alloc(
                                sp,
                                NodePayload::BaseTypeClause {
                                    type_ref: tr,
                                    is_interface: false,
                                },
                            ));
                        }
                    }

                    current_type_idx = Some(type_idx);
                    current_vis = SyntaxModifiers::PUBLIC;
                }
            }
            "ENDCLASS" | "ENDINTERFACE" => {
                if let Some(pfn) = current_fn.take() {
                    flush_pending_fn(&mut arena, pfn, &mut pending_types, &mut top_items);
                }
                if let Some(tidx) = current_type_idx.take() {
                    pending_types[tidx].span.end_byte = sp.end_byte;
                    pending_types[tidx].span.end_line = sp.end_line;
                }
            }
            "PUBLIC" if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("SECTION")) => {
                current_vis = SyntaxModifiers::PUBLIC;
            }
            "PROTECTED" if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("SECTION")) => {
                current_vis = SyntaxModifiers::PROTECTED;
            }
            "PRIVATE" if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("SECTION")) => {
                current_vis = SyntaxModifiers::PRIVATE;
            }
            "INTERFACES" => {
                if let Some(tidx) = current_type_idx
                    && let Some(&iface) = tokens.get(1)
                {
                    let tr = arena.alloc(
                        sp,
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: slice_of(source, iface),
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    pending_types[tidx].base_types.push(arena.alloc(
                        sp,
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface: true,
                        },
                    ));
                }
            }
            "METHOD" | "FORM" | "FUNCTION" => {
                if let Some(prev) = current_fn.take() {
                    flush_pending_fn(&mut arena, prev, &mut pending_types, &mut top_items);
                }
                if let Some(&name_raw) = tokens.get(1) {
                    let name = name_raw.trim_matches('\'');
                    if !name.is_empty() {
                        let fkind = if kw0 == "METHOD" {
                            FunctionSyntaxKind::Method
                        } else {
                            FunctionSyntaxKind::Function
                        };
                        current_fn = Some(PendingFn {
                            kind: fkind,
                            name: slice_of(source, name),
                            span: sp,
                            modifiers: current_vis,
                            body_stmts: Vec::new(),
                            owner_type_idx: current_type_idx,
                        });
                    }
                }
            }
            "ENDMETHOD" | "ENDFORM" | "ENDFUNCTION" => {
                if let Some(mut pfn) = current_fn.take() {
                    pfn.span.end_byte = sp.end_byte;
                    pfn.span.end_line = sp.end_line;
                    flush_pending_fn(&mut arena, pfn, &mut pending_types, &mut top_items);
                }
            }
            "CALL" => {
                if tokens.len() >= 3
                    && (tokens[1].eq_ignore_ascii_case("FUNCTION")
                        || tokens[1].eq_ignore_ascii_case("METHOD"))
                {
                    let target = tokens[2].trim_matches('\'');
                    let short = target.rsplit(['>', '~']).next().unwrap_or(target);
                    if !short.is_empty() && short.len() <= 80 {
                        let ckind = if tokens[1].eq_ignore_ascii_case("METHOD") {
                            CallSyntaxKind::Method
                        } else {
                            CallSyntaxKind::Function
                        };
                        let call_id = arena.alloc(
                            sp,
                            NodePayload::CallExpression {
                                kind: ckind,
                                semantics: CallValueSemantics::None,
                                callee: None,
                                receiver: SourceSlice::EMPTY,
                                method: slice_of(source, short),
                                arguments: NodeRange::EMPTY,
                            },
                        );
                        push_stmt(call_id, &mut current_fn, &mut top_items);
                    }
                }
            }
            "PERFORM" => {
                if let Some(&target) = tokens.get(1) {
                    let call_id = arena.alloc(
                        sp,
                        NodePayload::CallExpression {
                            kind: CallSyntaxKind::Function,
                            semantics: CallValueSemantics::None,
                            callee: None,
                            receiver: SourceSlice::EMPTY,
                            method: slice_of(source, target),
                            arguments: NodeRange::EMPTY,
                        },
                    );
                    push_stmt(call_id, &mut current_fn, &mut top_items);
                }
            }
            "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "MODIFY" => {
                if extract_abap_opensql_table(&kw0, &tokens).is_some() {
                    let op = match kw0.as_str() {
                        "SELECT" => SqlOperationKind::Select,
                        "INSERT" => SqlOperationKind::Insert,
                        "UPDATE" => SqlOperationKind::Update,
                        "DELETE" => SqlOperationKind::Delete,
                        "MODIFY" => SqlOperationKind::Merge,
                        _ => SqlOperationKind::Unknown,
                    };
                    let sql_id = arena.alloc(
                        sp,
                        NodePayload::SqlStatement {
                            operation: op,
                            raw_sql: slice_of(source, code),
                        },
                    );
                    push_stmt(sql_id, &mut current_fn, &mut top_items);
                }
            }
            "IF" | "LOOP" | "WHILE" | "DO" | "CASE" | "TRY" => {
                let cf_kind = match kw0.as_str() {
                    "IF" => ControlFlowKind::If,
                    "LOOP" | "WHILE" | "DO" => ControlFlowKind::Loop,
                    "CASE" => ControlFlowKind::Switch,
                    "TRY" => ControlFlowKind::Try,
                    _ => ControlFlowKind::Branch,
                };
                let cf_id = arena.alloc(
                    sp,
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
                push_stmt(cf_id, &mut current_fn, &mut top_items);
            }
            _ => {}
        }

        // Capture single-quoted string literals (e.g. outbound HTTP URLs) on any code line.
        collect_abap_string_literals(source, code, sp, &mut arena, &mut current_fn, &mut top_items);
    }

    if let Some(pfn) = current_fn.take() {
        flush_pending_fn(&mut arena, pfn, &mut pending_types, &mut top_items);
    }

    for pt in pending_types {
        let anns = arena.push_children(&pt.annotations);
        let bases = arena.push_children(&pt.base_types);
        let members = arena.push_children(&pt.members);
        top_items.push(arena.alloc(
            pt.span,
            NodePayload::TypeDeclaration {
                kind: pt.kind,
                name: pt.name,
                modifiers: pt.modifiers,
                annotations: anns,
                base_types: bases,
                members,
            },
        ));
    }

    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let children = arena.push_children(&top_items);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    (arena, doc)
}

fn flush_pending_fn(
    arena: &mut UastArena,
    pfn: PendingFn,
    pending_types: &mut [PendingType],
    top_items: &mut Vec<NodeId>,
) {
    let body = if pfn.body_stmts.is_empty() {
        None
    } else {
        let statements = arena.push_children(&pfn.body_stmts);
        Some(arena.alloc(
            pfn.span,
            NodePayload::BlockStatement {
                statements,
                has_comment: false,
            },
        ))
    };
    let fn_id = arena.alloc(
        pfn.span,
        NodePayload::FunctionDeclaration {
            kind: pfn.kind,
            name: pfn.name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: pfn.modifiers,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body,
        },
    );
    if let Some(tidx) = pfn.owner_type_idx
        && let Some(pt) = pending_types.get_mut(tidx)
    {
        pt.members.push(fn_id);
    } else {
        top_items.push(fn_id);
    }
}

fn push_stmt(id: NodeId, current_fn: &mut Option<PendingFn>, top_items: &mut Vec<NodeId>) {
    if let Some(pfn) = current_fn.as_mut() {
        pfn.body_stmts.push(id);
    } else {
        top_items.push(id);
    }
}

fn collect_abap_string_literals(
    source: &str,
    code: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    current_fn: &mut Option<PendingFn>,
    top_items: &mut Vec<NodeId>,
) {
    let mut rest = code;
    while let Some(start) = rest.find('\'') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('\'') else { break };
        let lit = &after[..end];
        if lit.starts_with("http://") || lit.starts_with("https://") {
            let lit_id = arena.alloc(
                sp,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: slice_of(source, lit),
                },
            );
            push_stmt(lit_id, current_fn, top_items);
        }
        rest = &after[end + 1..];
    }
}

fn strip_abap_comment(line: &str) -> &str {
    let mut in_single = false;
    for (i, b) in line.bytes().enumerate() {
        if b == b'\'' {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            return &line[..i];
        }
    }
    line
}

fn extract_abap_opensql_table<'a>(kw0: &str, tokens: &[&'a str]) -> Option<&'a str> {
    let has_kw = |kw: &str| tokens.iter().any(|t| t.eq_ignore_ascii_case(kw));
    let has_kw_pair = |a: &str, b: &str| {
        tokens
            .windows(2)
            .any(|w| w[0].eq_ignore_ascii_case(a) && w[1].eq_ignore_ascii_case(b))
    };
    let candidate = match kw0 {
        "SELECT" => tokens
            .windows(2)
            .find(|w| w[0].eq_ignore_ascii_case("FROM"))
            .map(|w| w[1]),
        "INSERT" => {
            // ABAP internal-table operations (`INSERT wa INTO TABLE itab`,
            // `INSERT LINES OF ...`, `INSERT INITIAL LINE ...`) mutate in-memory
            // tables, not database tables. OpenSQL uses `INSERT INTO dbtab` or
            // `INSERT dbtab FROM ...`.
            if has_kw_pair("INTO", "TABLE")
                || has_kw_pair("LINES", "OF")
                || has_kw_pair("INITIAL", "LINE")
                || has_kw("INDEX")
            {
                return None;
            }
            if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("INTO")) {
                tokens.get(2).copied()
            } else if has_kw("FROM") {
                tokens.get(1).copied()
            } else {
                None
            }
        }
        "DELETE" => {
            if has_kw_pair("ADJACENT", "DUPLICATES") || has_kw("INDEX") {
                return None;
            }
            if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("FROM")) {
                tokens.get(2).copied()
            } else {
                None
            }
        }
        "UPDATE" => tokens.get(1).copied(),
        "MODIFY" => {
            // ABAP internal-table `MODIFY itab INDEX ... / TRANSPORTING ...` or
            // `MODIFY TABLE itab` are in-memory operations; OpenSQL requires `FROM`.
            if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("TABLE"))
                || has_kw("INDEX")
                || has_kw("TRANSPORTING")
                || has_kw("ASSIGNING")
                || !has_kw("FROM")
            {
                return None;
            }
            tokens.get(1).copied()
        }
        _ => None,
    }?;

    let clean = candidate.trim_matches(|c| c == '(' || c == ')');
    if clean.is_empty()
        || clean.starts_with('@')
        || clean.starts_with('<')
        || matches!(
            clean.to_ascii_uppercase().as_str(),
            "TABLE" | "INTERNAL" | "SCREEN" | "CURRENT" | "LINE" | "REPORT" | "MEMORY" | "INITIAL"
        )
    {
        return None;
    }
    Some(clean)
}

#[inline]
fn slice_of(source: &str, sub: &str) -> SourceSlice {
    if sub.is_empty() {
        return SourceSlice::EMPTY;
    }
    let off = subslice_offset(source, sub);
    SourceSlice::new(off, off + sub.len())
}
