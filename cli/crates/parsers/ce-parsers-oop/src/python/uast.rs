//! Typed `u16 kind_id` Tree-sitter Python CST -> [`UastArena`] converter.
//!
//! Converts Python function/method bodies into language-agnostic UAST nodes so
//! `ce_uast::enricher::analyze_function_body_scopes` computes `Scope`, `Complexity`,
//! `EmptyCatch`, `MagicNumber`, and `LinearScanInLoop` identically across all languages.

use ce_parsers_shared::{first_child_of_kind_id, node_text_trimmed, ts_node_slice, ts_node_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, LiteralSyntaxKind,
    NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice, SyntaxListKind,
    SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::Node;

use super::kinds::kinds;

/// Converts a full Python file CST (`module`) into `arena` and returns its root `NodeId`.
pub(crate) fn convert_python_file_to_uast(
    arena: &mut UastArena,
    root: Node<'_>,
    source: &str,
) -> NodeId {
    convert_file_node(arena, root, source, 0)
}

fn convert_file_node(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    parent_nid: u16,
) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.module {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let children = convert_file_named_children(arena, node, source, nid);
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: SyntaxModifiers::NONE,
                is_file_scoped: false,
                children,
            },
        );
    }

    if nid == k.import_statement || nid == k.import_from_statement {
        let alias = node
            .child_by_field_name("alias")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let imp_source = node
            .child_by_field_name("module_name")
            .or_else(|| node.child_by_field_name("name"))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let specifiers = convert_file_named_children(arena, node, source, nid);
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias,
                modifiers: SyntaxModifiers::NONE,
                is_wildcard: false,
                is_reexport: false,
                specifiers,
            },
        );
    }

    if nid == k.class_definition {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let members = convert_file_named_children(arena, node, source, nid);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name,
                modifiers: SyntaxModifiers::NONE,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members,
            },
        );
    }

    if nid == k.function_definition {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_file_named_children(arena, node, source, nid);
        let body = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        let modifiers = ce_parsers_shared::extract_uast_modifiers(node, source);
        return arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body,
            },
        );
    }

    if (nid == k.identifier && parent_nid == k.parameters)
        || nid == k.default_parameter
        || nid == k.typed_parameter
        || nid == k.typed_default_parameter
        || nid == k.list_splat_pattern
        || nid == k.dictionary_splat_pattern
    {
        let name = if nid == k.identifier {
            ts_node_slice(node)
        } else {
            node.child_by_field_name("name")
                .or_else(|| first_child_of_kind_id(node, k.identifier))
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY)
        };
        let is_first_cls = name.as_trimmed(source) == "cls"
            && node.parent().is_some_and(|p| {
                p.named_child(0).is_some_and(|first| first.id() == node.id())
            });
        let passing_mode = if is_first_cls {
            ParameterPassingMode::Receiver
        } else if nid == k.list_splat_pattern {
            ParameterPassingMode::VariadicArgs
        } else if nid == k.dictionary_splat_pattern {
            ParameterPassingMode::VariadicKwargs
        } else {
            ParameterPassingMode::Value
        };
        let items = convert_file_named_children(arena, node, source, nid);
        let default_value = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::ParameterDeclaration {
                name,
                modifiers: SyntaxModifiers::NONE,
                passing_mode,
                type_ref: None,
                default_value,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.decorator {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .or_else(|| {
                let call = first_child_of_kind_id(node, k.call)?;
                let func = call.child_by_field_name("function")?;
                if func.kind_id() == k.attribute {
                    func.child_by_field_name("attribute").map(ts_node_slice)
                } else if func.kind_id() == k.dotted_name {
                    Some(SourceSlice::EMPTY)
                } else {
                    Some(ts_node_slice(func))
                }
            })
            .unwrap_or(SourceSlice::EMPTY);
        let arguments = convert_file_named_children(arena, node, source, nid);
        return arena.alloc(span, NodePayload::Annotation { name, arguments });
    }

    if nid == k.call {
        let (receiver, method) = if let Some(func) = node.child_by_field_name("function") {
            if func.kind_id() == k.attribute {
                let recv = func
                    .child_by_field_name("object")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let meth = func
                    .child_by_field_name("attribute")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                (recv, meth)
            } else if func.kind_id() == k.dotted_name {
                (SourceSlice::EMPTY, SourceSlice::EMPTY)
            } else {
                (SourceSlice::EMPTY, ts_node_slice(func))
            }
        } else {
            (SourceSlice::EMPTY, SourceSlice::EMPTY)
        };
        let arguments = convert_file_named_children(arena, node, source, nid);
        return arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Method,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver,
                method,
                arguments,
            },
        );
    }

    if nid == k.lambda {
        let parameters = convert_file_named_children(arena, node, source, nid);
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters,
                body: None,
            },
        );
    }

    if nid == k.return_statement || nid == k.yield_expr {
        let items = convert_file_named_children(arena, node, source, nid);
        let val = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        return arena.alloc(span, NodePayload::ReturnStatement { expression: val });
    }

    if nid == k.except_clause || nid == k.except_group_clause {
        let exception_type = extract_except_type_slice(node);
        let items = convert_file_named_children(arena, node, source, nid);
        let body = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding: SourceSlice::EMPTY,
                body,
            },
        );
    }

    if nid == k.if_statement
        || nid == k.match_statement
        || nid == k.for_statement
        || nid == k.while_statement
        || nid == k.try_statement
        || nid == k.with_statement
        || nid == k.raise_statement
        || nid == k.break_statement
        || nid == k.continue_statement
        || nid == k.pass_statement
        || nid == k.expression_statement
    {
        let cf_kind = if nid == k.if_statement {
            ControlFlowKind::If
        } else if nid == k.match_statement {
            ControlFlowKind::Switch
        } else if nid == k.for_statement || nid == k.while_statement {
            ControlFlowKind::Loop
        } else if nid == k.try_statement {
            ControlFlowKind::Try
        } else if nid == k.with_statement {
            ControlFlowKind::Using
        } else if nid == k.raise_statement {
            ControlFlowKind::Throw
        } else if nid == k.break_statement || nid == k.continue_statement {
            ControlFlowKind::Branch
        } else if nid == k.pass_statement {
            ControlFlowKind::NoOp
        } else {
            ControlFlowKind::Expression
        };
        let children = convert_file_named_children(arena, node, source, nid);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: cf_kind,
                is_async: false,
                condition: None,
                body: None,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    let is_python_fstring = if nid == k.string {
        let bytes = source.as_bytes();
        let s = node.start_byte();
        (s + 2 <= bytes.len() && matches!(bytes[s], b'f' | b'F'))
            || (s + 3 <= bytes.len()
                && matches!(bytes[s], b'r' | b'R')
                && matches!(bytes[s + 1], b'f' | b'F'))
    } else {
        false
    };

    if (!is_python_fstring && nid == k.string)
        || nid == k.string_content
        || nid == k.escape_sequence
        || nid == k.integer
        || nid == k.float
        || nid == k.true_lit
        || nid == k.false_lit
        || nid == k.none_lit
    {
        let lit_kind = if nid == k.integer {
            LiteralSyntaxKind::Integer
        } else if nid == k.float {
            LiteralSyntaxKind::Float
        } else if nid == k.true_lit || nid == k.false_lit {
            LiteralSyntaxKind::Boolean
        } else if nid == k.none_lit {
            LiteralSyntaxKind::Null
        } else {
            LiteralSyntaxKind::String
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, nid));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let lit_id = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: lit_kind,
                value: ts_node_slice(node),
            },
        );
        if kids.is_empty() {
            return lit_id;
        }
        let mut all = Vec::with_capacity(1 + kids.len());
        all.push(lit_id);
        all.extend(kids);
        let items = arena.push_children(&all);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        );
    }

    let items = convert_file_named_children(arena, node, source, nid);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn convert_file_named_children(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    parent_nid: u16,
) -> NodeRange {
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_file_node(arena, c, source, parent_nid));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    arena.push_children(&kids)
}

/// Converts a Python function or method body CST subtree into `arena` and returns its root `NodeId`.
pub(super) fn convert_python_body_to_uast(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
) -> NodeId {
    convert_node(arena, node, source, true)
}

fn convert_python_block(
    arena: &mut UastArena,
    block: Node<'_>,
    source: &str,
    extra_has_comment: bool,
) -> NodeId {
    let k = kinds();
    let span = ts_node_span(block);
    let mut stmts = Vec::new();
    let mut has_comment = extra_has_comment;
    let mut cursor = block.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.comment {
                has_comment = true;
            } else if cid == k.pass_statement {
                // `pass` does not count as an executable statement for empty-except checks.
            } else if cid == k.expression_statement {
                if node_text_trimmed(c, source) != "..." {
                    stmts.push(convert_node(arena, c, source, false));
                }
            } else if c.is_named() {
                stmts.push(convert_node(arena, c, source, false));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let range = arena.push_children(&stmts);
    arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements: range,
            has_comment,
        },
    )
}

fn extract_except_type_slice(node: Node<'_>) -> SourceSlice {
    let k = kinds();
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return SourceSlice::EMPTY;
    }
    loop {
        let child = cursor.node();
        let cid = child.kind_id();
        if cid == k.as_pattern {
            let mut acur = child.walk();
            if acur.goto_first_child() {
                return ts_node_slice(acur.node());
            }
        } else if cid == k.identifier {
            return ts_node_slice(child);
        } else if cid == k.block {
            break;
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    SourceSlice::EMPTY
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, is_root: bool) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    // Prune nested named definitions (they are analyzed in their own visit_function/visit_class pass).
    if !is_root
        && (nid == k.function_definition
            || nid == k.class_definition
            || nid == k.decorated_definition)
    {
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.block {
        return convert_python_block(arena, node, source, false);
    }

    if nid == k.if_statement {
        let cond = node
            .child_by_field_name("condition")
            .or_else(|| node.child_by_field_name("right"))
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source, false));
        let mut alts = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.elif_clause || cid == k.else_clause {
                    alts.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&alts);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition: cond,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.elif_clause {
        let mut parts = Vec::with_capacity(2);
        if let Some(c) = node.child_by_field_name("condition") {
            parts.push(convert_node(arena, c, source, false));
        }
        if let Some(b) = node.child_by_field_name("consequence") {
            parts.push(convert_node(arena, b, source, false));
        }
        let items = arena.push_children(&parts);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        );
    }

    if nid == k.for_statement || nid == k.while_statement {
        let is_async = nid == k.for_statement
            && node_text_trimmed(node, source).starts_with("async ");
        let cond = node
            .child_by_field_name("condition")
            .or_else(|| node.child_by_field_name("right"))
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|e| convert_node(arena, e, source, false));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
                is_async,
                condition: cond,
                body,
                else_branch,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.match_statement {
        let cond = node
            .child_by_field_name("subject")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
                is_async: false,
                condition: cond,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.with_statement {
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source, false));
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.block && c.kind_id() != k.comment {
                    extra.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Using,
                is_async: false,
                condition: None,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.try_statement {
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source, false));
        let mut catches = Vec::new();
        let mut finally_block = None;
        let mut else_branch = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.except_clause || cid == k.except_group_clause {
                    catches.push(convert_node(arena, c, source, false));
                } else if cid == k.finally_clause {
                    let clause_span = ts_node_span(c);
                    finally_block = first_child_of_kind_id(c, k.block).map(|b| {
                        let inner = convert_python_block(arena, b, source, false);
                        arena.nodes[inner.index()].span = clause_span;
                        inner
                    });
                } else if cid == k.else_clause {
                    if finally_block.is_none() {
                        let clause_span = ts_node_span(c);
                        finally_block = first_child_of_kind_id(c, k.block).map(|b| {
                            let inner = convert_python_block(arena, b, source, false);
                            arena.nodes[inner.index()].span = clause_span;
                            inner
                        });
                    } else {
                        else_branch = Some(convert_node(arena, c, source, false));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let catch_range = arena.push_children(&catches);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Try,
                is_async: false,
                condition: None,
                body,
                else_branch,
                catches: catch_range,
                finally_block,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.except_clause || nid == k.except_group_clause {
        let exception_type = extract_except_type_slice(node);
        let body = first_child_of_kind_id(node, k.block)
            .map(|b| convert_python_block(arena, b, source, false));
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding: SourceSlice::EMPTY,
                body,
            },
        );
    }

    if nid == k.conditional_expression {
        let mut parts = Vec::with_capacity(3);
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    parts.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        // Python syntax: `<consequence> if <condition> else <alternative>`
        let cons = parts.first().copied();
        let cond = parts.get(1).copied();
        let alt = parts.get(2).copied();
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition: cond,
                consequence: cons,
                alternative: alt,
            },
        );
    }

    if nid == k.boolean_operator {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source, false));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.await_expr {
        let op_start = node.start_byte();
        let op_end = (op_start + 5).min(node.end_byte());
        let operand = node
            .named_child(0)
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: SourceSlice::new(op_start, op_end),
                operand,
            },
        );
    }

    if nid == k.string || nid == k.string_content || nid == k.escape_sequence {
        let mut kids = Vec::new();
        let mut has_interpolation = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    if c.kind() == "interpolation" {
                        has_interpolation = true;
                    }
                    kids.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let is_fstr = nid == k.string
            && (has_interpolation || {
                let raw = node_text_trimmed(node, source);
                let plen = raw.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
                raw[..plen].bytes().any(|b| b == b'f' || b == b'F')
            });
        if !is_fstr {
            let lit = arena.alloc(
                span,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: ts_node_slice(node),
                },
            );
            if kids.is_empty() {
                return lit;
            }
            kids.insert(0, lit);
        }
        let range = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: range,
            },
        );
    }

    if nid == k.integer {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.float {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.call {
        let fn_expr = node.child_by_field_name("function");
        let (receiver, method) = match fn_expr {
            Some(fe) if fe.kind_id() == k.attribute => (
                fe.child_by_field_name("object")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                fe.child_by_field_name("attribute")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
            ),
            Some(fe) => (SourceSlice::EMPTY, ts_node_slice(fe)),
            None => (SourceSlice::EMPTY, SourceSlice::EMPTY),
        };
        let mut args = Vec::new();
        if let Some(arg_list) = node.child_by_field_name("arguments") {
            let mut ac = arg_list.walk();
            if ac.goto_first_child() {
                loop {
                    let c = ac.node();
                    if c.is_named() {
                        args.push(convert_node(arena, c, source, false));
                    }
                    if !ac.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let arg_range = arena.push_children(&args);
        let callee_id = fn_expr.map(|fe| convert_node(arena, fe, source, false));
        return arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: if receiver.is_empty() {
                    CallSyntaxKind::Function
                } else {
                    CallSyntaxKind::Method
                },
                semantics: CallValueSemantics::None,
                callee: callee_id,
                receiver,
                method,
                arguments: arg_range,
            },
        );
    }

    let mut items = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                items.push(convert_node(arena, c, source, false));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let range = arena.push_children(&items);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items: range,
        },
    )
}
