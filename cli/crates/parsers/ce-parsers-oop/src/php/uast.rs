//! Typed `u16 kind_id` Tree-sitter PHP CST -> [`UastArena`] converter.
//!
//! Lowers PHP function/method bodies into language-agnostic UAST nodes so
//! `ce_uast::enricher::analyze_function_body_scopes` computes `Scope`, `Complexity`,
//! `EmptyCatch`, `MagicNumber`, and `LinearScanInLoop` identically across all languages.

use ce_parsers_shared::{first_child_of_kind_id, ts_node_slice, ts_node_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxListKind, SyntaxModifiers, UastArena,
};
use tree_sitter::Node;

use super::kinds::kinds;

/// Converts a PHP function/method body CST subtree into `arena` and returns its root `NodeId`.
pub(super) fn convert_php_body_to_uast(
    arena: &mut UastArena,
    node: Node<'_>,
    _source: &str,
) -> NodeId {
    convert_node(arena, node, true)
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, is_root: bool) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    // Prune nested named declarations (classes, interfaces, traits, enums, named functions/methods);
    // anonymous closures and arrow functions ARE traversed.
    if !is_root
        && (nid == k.class_declaration
            || nid == k.interface_declaration
            || nid == k.trait_declaration
            || nid == k.enum_declaration
            || nid == k.function_definition
            || nid == k.method_declaration)
    {
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.compound_statement || nid == k.switch_block {
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.comment {
                    has_comment = true;
                } else if c.is_named() {
                    stmts.push(convert_node(arena, c, false));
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

    if nid == k.if_statement {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, false));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
            .map(|b| convert_node(arena, b, false));
        let mut alts = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.else_if_clause || cid == k.else_clause {
                    alts.push(convert_node(arena, c, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let (else_branch, extra_children) = if alts.len() == 1 {
            (Some(alts[0]), NodeRange::EMPTY)
        } else if !alts.is_empty() {
            let first = alts[0];
            let rest = arena.push_children(&alts[1..]);
            (Some(first), rest)
        } else {
            (None, NodeRange::EMPTY)
        };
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
                children: extra_children,
            },
        );
    }

    if nid == k.else_if_clause {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, false));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
            .map(|b| convert_node(arena, b, false));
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
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.for_statement
        || nid == k.foreach_statement
        || nid == k.while_statement
        || nid == k.do_statement
    {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, false));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
            .map(|b| convert_node(arena, b, false));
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

    if nid == k.switch_statement || nid == k.match_expression {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, false));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.switch_block))
            .map(|b| convert_node(arena, b, false));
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

    if nid == k.try_statement {
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
            .map(|b| convert_node(arena, b, false));
        let mut catches = Vec::new();
        let mut finally_block = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.catch_clause {
                    catches.push(convert_node(arena, c, false));
                } else if cid == k.finally_clause {
                    finally_block = c
                        .child_by_field_name("body")
                        .or_else(|| first_child_of_kind_id(c, k.compound_statement))
                        .map(|b| convert_node(arena, b, false));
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

    if nid == k.catch_clause {
        let exception_type = node
            .child_by_field_name("type")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
            .map(|b| convert_node(arena, b, false));
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding: SourceSlice::EMPTY,
                body,
            },
        );
    }

    if nid == k.const_declaration {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c, false));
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
                modifiers: SyntaxModifiers::CONST,
                is_global: false,
                type_ref: None,
                initializer: init,
            },
        );
    }

    if nid == k.conditional_expression {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, false));
        let cons = node
            .child_by_field_name("body")
            .map(|c| convert_node(arena, c, false));
        let alt = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, false));
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition: cond,
                consequence: cons,
                alternative: alt,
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
            .map(|c| convert_node(arena, c, false));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, false));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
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

    if nid == k.function_call_expression
        || nid == k.member_call_expression
        || nid == k.nullsafe_member_call_expression
        || nid == k.scoped_call_expression
    {
        let (receiver, method, callee_node) = if nid == k.scoped_call_expression {
            (
                node.child_by_field_name("scope")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                node.child_by_field_name("name")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                node.child_by_field_name("scope"),
            )
        } else if nid == k.member_call_expression || nid == k.nullsafe_member_call_expression {
            let obj = node.child_by_field_name("object");
            (
                obj.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                node.child_by_field_name("name")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                obj,
            )
        } else {
            let func = node
                .child_by_field_name("function")
                .or_else(|| node.child_by_field_name("name"));
            (
                SourceSlice::EMPTY,
                func.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                func,
            )
        };

        let mut args = Vec::new();
        if let Some(arg_list) = node
            .child_by_field_name("arguments")
            .or_else(|| first_child_of_kind_id(node, k.arguments))
        {
            let mut ac = arg_list.walk();
            if ac.goto_first_child() {
                loop {
                    let c = ac.node();
                    if c.is_named() {
                        args.push(convert_node(arena, c, false));
                    }
                    if !ac.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let arg_range = arena.push_children(&args);
        let callee_id = callee_node.map(|ce| convert_node(arena, ce, false));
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
                items.push(convert_node(arena, c, false));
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
