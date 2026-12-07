use ce_parsers_shared::{first_child_of_kind_id, node_text, ts_node_slice, ts_node_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxListKind, SyntaxModifiers, UastArena,
};
use tree_sitter::Node;

use super::super::kinds::kinds;

pub(crate) fn convert_csharp_body_to_uast(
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

    // Do not descend into nested local functions or lambdas when lowering a function body
    // for scope/complexity (matches C# Layer3ScopeTreeEnricher pruning for C#).
    if !is_root && (nid == k.local_function_statement || nid == k.lambda_expression) {
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.block || nid == k.switch_body {
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.comment {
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

    if nid == k.if_statement {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("consequence")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source, false));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|e| convert_node(arena, e, source, false));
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

    if nid == k.for_statement
        || nid == k.foreach_statement
        || nid == k.while_statement
        || nid == k.do_statement
    {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source, false));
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

    if nid == k.switch_statement || nid == k.switch_expression {
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.switch_body))
            .map(|b| convert_node(arena, b, source, false));
        let mut extra = Vec::new();
        if body.is_none() {
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named() {
                        extra.push(convert_node(arena, c, source, false));
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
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
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.catch_clause {
                    catches.push(convert_node(arena, c, source, false));
                } else if cid == k.finally_clause {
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

    if nid == k.catch_clause {
        let exception_type = first_child_of_kind_id(node, k.catch_declaration)
            .and_then(|decl| {
                decl.child_by_field_name("type").or_else(|| {
                    let mut dc = decl.walk();
                    if dc.goto_first_child() {
                        loop {
                            let c = dc.node();
                            if c.is_named() && c.kind_id() != k.comment {
                                return Some(c);
                            }
                            if !dc.goto_next_sibling() {
                                break;
                            }
                        }
                    }
                    None
                })
            })
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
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

    if nid == k.local_declaration_statement {
        let is_const = node_text(node, source).contains("const ");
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

    if nid == k.conditional_expression {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let cons = node
            .child_by_field_name("consequence")
            .map(|c| convert_node(arena, c, source, false));
        let alt = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, source, false));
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

    if nid == k.integer_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.real_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.invocation_expression {
        let fn_expr = node.child_by_field_name("function");
        let (receiver, method) = match fn_expr {
            Some(fe) if fe.kind_id() == k.member_access_expression => (
                fe.child_by_field_name("expression")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                fe.child_by_field_name("name")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
            ),
            Some(fe) => (SourceSlice::EMPTY, ts_node_slice(fe)),
            None => (SourceSlice::EMPTY, SourceSlice::EMPTY),
        };
        let mut args = Vec::new();
        if let Some(arg_list) = node
            .child_by_field_name("arguments")
            .or_else(|| first_child_of_kind_id(node, k.argument_list))
        {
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
