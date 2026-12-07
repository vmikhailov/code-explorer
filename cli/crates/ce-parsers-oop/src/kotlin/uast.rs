//! Typed `u16 kind_id` Tree-sitter Kotlin CST -> [`UastArena`] converter.
//!
//! Lowers Kotlin function/method bodies into language-agnostic UAST nodes so
//! `ce_uast::enricher::analyze_function_body_scopes` computes `Scope`, `Complexity`,
//! `EmptyCatch`, `MagicNumber`, and `LinearScanInLoop` identically across all languages.

use ce_parsers_shared::{
    first_child_of_kind_id, node_text_trimmed, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxListKind, SyntaxModifiers, UastArena,
};
use tree_sitter::Node;

use super::kinds::kinds;

/// Converts a Kotlin function/method body CST subtree into `arena` and returns its root `NodeId`.
pub(super) fn convert_kotlin_body_to_uast(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
) -> NodeId {
    convert_node(arena, node, source, true)
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, is_root: bool) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    // Prune nested named declarations (classes, objects, nested functions);
    // anonymous lambdas ARE traversed so scopes inside trailing lambdas are captured.
    if !is_root
        && (nid == k.class_declaration
            || nid == k.object_declaration
            || nid == k.companion_object
            || nid == k.function_declaration)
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
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.line_comment || cid == k.block_comment {
                    has_comment = true;
                } else if c.is_named() {
                    stmts.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let range = arena.push_children(&stmts);
        return arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment,
            },
        );
    }

    if nid == k.if_expression {
        let cond_node = node.child_by_field_name("condition");
        let cond_range = cond_node.map(|c| (c.start_byte(), c.end_byte()));
        let cond = cond_node.map(|c| convert_node(arena, c, source, false));

        let mut body = None;
        let mut else_branch = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named()
                    && cid != k.line_comment
                    && cid != k.block_comment
                    && cond_range != Some((c.start_byte(), c.end_byte()))
                {
                    if body.is_none() {
                        body = Some(convert_node(arena, c, source, false));
                    } else if else_branch.is_none() {
                        else_branch = Some(convert_node(arena, c, source, false));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }

        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition: cond,
                body,
                else_branch,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.for_statement || nid == k.while_statement || nid == k.do_while_statement {
        let cond_node = node.child_by_field_name("condition");
        let cond_range = cond_node.map(|c| (c.start_byte(), c.end_byte()));
        let cond = cond_node.map(|c| convert_node(arena, c, source, false));
        let body_node = first_child_of_kind_id(node, k.block).or_else(|| {
            let mut last = None;
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    let cid = c.kind_id();
                    if c.is_named()
                        && cid != k.line_comment
                        && cid != k.block_comment
                        && cid != k.variable_declaration
                        && cid != k.annotation
                        && cond_range != Some((c.start_byte(), c.end_byte()))
                    {
                        last = Some(c);
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            last
        });
        let body = body_node.map(|b| convert_node(arena, b, source, false));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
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

    if nid == k.when_expression {
        let cond = first_child_of_kind_id(node, k.when_subject)
            .map(|s| convert_node(arena, s, source, false));
        let mut entries = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.line_comment || cid == k.block_comment {
                    has_comment = true;
                } else if cid == k.when_entry {
                    entries.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let range = arena.push_children(&entries);
        let body = Some(arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment,
            },
        ));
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

    if nid == k.try_expression {
        let body = first_child_of_kind_id(node, k.block)
            .map(|b| convert_node(arena, b, source, false));
        let mut catches = Vec::new();
        let mut finally_block = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.catch_block {
                    catches.push(convert_node(arena, c, source, false));
                } else if cid == k.finally_block {
                    finally_block = first_child_of_kind_id(c, k.block)
                        .map(|b| convert_node(arena, b, source, false));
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
                else_branch: None,
                catches: catch_range,
                finally_block,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.catch_block {
        let mut exception_type = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.user_type || cid == k.nullable_type || cid == k.type_ {
                    exception_type = ts_node_slice(c);
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let body = first_child_of_kind_id(node, k.block)
            .map(|b| convert_node(arena, b, source, false));
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding: SourceSlice::EMPTY,
                body,
            },
        );
    }

    if nid == k.property_declaration {
        let text = node_text_trimmed(node, source);
        let is_const = text.starts_with("const ") || text.contains(" const ");
        let mods = if is_const {
            SyntaxModifiers::CONST
        } else {
            SyntaxModifiers::NONE
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let init = if kids.len() == 1 {
            Some(kids[0])
        } else if !kids.is_empty() {
            let items = arena.push_children(&kids);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::Initializer,
                    items,
                },
            ))
        } else {
            None
        };
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name: SourceSlice::EMPTY,
                modifiers: mods,
                is_global: false,
                type_ref: None,
                initializer: init,
            },
        );
    }

    if nid == k.binary_expression {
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

    if nid == k.number_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.float_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.call_expression {
        let fn_expr = node.child(0);
        let (receiver, method) = match fn_expr {
            Some(fe) if fe.kind_id() == k.navigation_expression => {
                let mut recv = SourceSlice::EMPTY;
                let mut meth = SourceSlice::EMPTY;
                let mut fc = fe.walk();
                if fc.goto_first_child() {
                    let mut first = true;
                    loop {
                        let c = fc.node();
                        if c.is_named() {
                            if first {
                                recv = ts_node_slice(c);
                                first = false;
                            } else {
                                meth = ts_node_slice(c);
                            }
                        }
                        if !fc.goto_next_sibling() {
                            break;
                        }
                    }
                }
                (recv, meth)
            }
            Some(fe) => (SourceSlice::EMPTY, ts_node_slice(fe)),
            None => (SourceSlice::EMPTY, SourceSlice::EMPTY),
        };

        let mut args = Vec::new();
        if let Some(arg_list) = first_child_of_kind_id(node, k.value_arguments) {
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
        // Include trailing lambda arguments so nested scopes inside lambdas are traversed.
        let mut tc = node.walk();
        if tc.goto_first_child() {
            loop {
                let c = tc.node();
                let cid = c.kind_id();
                if cid == k.annotated_lambda || cid == k.lambda_literal {
                    args.push(convert_node(arena, c, source, false));
                }
                if !tc.goto_next_sibling() {
                    break;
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

    // Generic container: recurse into named children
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
