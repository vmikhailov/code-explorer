use ce_parsers_shared::{node_text_trimmed, ts_node_slice, ts_node_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxListKind, SyntaxModifiers, UastArena,
};
use tree_sitter::Node;

use super::super::kinds::TsKinds;

pub(crate) fn convert_ts_body_to_uast(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
) -> NodeId {
    convert_node(arena, node, source, k, true)
}

fn convert_node(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    is_root: bool,
) -> NodeId {
    let nid = node.kind_id();
    let span = ts_node_span(node);

    // Prune nested named declarations (classes, interfaces, enums, named function declarations);
    // anonymous callback arrow functions ARE traversed (matching C# Layer3ScopeTreeEnricher).
    if !is_root
        && nid != 0
        && (nid == k.class_declaration
            || nid == k.abstract_class_declaration
            || nid == k.interface_declaration
            || nid == k.type_alias_declaration
            || nid == k.enum_declaration
            || nid == k.function_declaration
            || nid == k.generator_function_declaration
            || nid == k.method_definition)
    {
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.statement_block || nid == k.switch_body {
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.comment {
                    has_comment = true;
                } else if c.is_named() {
                    stmts.push(convert_node(arena, c, source, k, false));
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
            .map(|c| convert_node(arena, c, source, k, false));
        let body = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source, k, false));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|e| convert_node(arena, e, source, k, false));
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

    if k.is_loop_stmt(nid) {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, k, false));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, k, false));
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

    if nid == k.switch_statement {
        let cond = node
            .child_by_field_name("value")
            .map(|c| convert_node(arena, c, source, k, false));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, k, false));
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
            .map(|b| convert_node(arena, b, source, k, false));
        let mut catches = Vec::new();
        let mut finally_block = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.catch_clause {
                    catches.push(convert_node(arena, c, source, k, false));
                } else if cid == k.finally_clause {
                    finally_block = c.child_by_field_name("body").map(|b| {
                        let bid = convert_node(arena, b, source, k, false);
                        if let Some(bnode) = arena.nodes.get_mut(bid.0 as usize) {
                            bnode.span = ts_node_span(c);
                        }
                        bid
                    });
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
            .and_then(|t| {
                let raw = node_text_trimmed(t, source);
                let trimmed = raw.strip_prefix(':').unwrap_or(raw).trim();
                if trimmed.is_empty() || trimmed == "any" || trimmed == "unknown" {
                    None
                } else if raw.starts_with(':') {
                    Some(SourceSlice::new(t.start_byte() + 1, t.end_byte()))
                } else {
                    Some(ts_node_slice(t))
                }
            })
            .unwrap_or(SourceSlice::EMPTY);
        let binding = node
            .child_by_field_name("parameter")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, k, false));
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding,
                body,
            },
        );
    }

    if nid == k.lexical_declaration {
        let is_const = node_text_trimmed(node, source).starts_with("const ");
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
                    kids.push(convert_node(arena, c, source, k, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        let init = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::Initializer,
                    items,
                },
            ))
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

    if nid == k.ternary_expression {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, k, false));
        let cons = node
            .child_by_field_name("consequence")
            .map(|c| convert_node(arena, c, source, k, false));
        let alt = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, source, k, false));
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
            .map(|c| convert_node(arena, c, source, k, false));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, k, false));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.number {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.await_expression {
        let mut operand = None;
        let mut op_slice = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && operand.is_none() {
                    operand = Some(convert_node(arena, c, source, k, false));
                } else if !c.is_named() && c.kind() == "await" {
                    op_slice = ts_node_slice(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op_slice,
                operand,
            },
        );
    }

    if nid == k.string || nid == k.template_string {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.call_expression {
        let fn_expr = node.child_by_field_name("function");
        let (receiver, method) = match fn_expr {
            Some(fe) if fe.kind_id() == k.member_expression => (
                fe.child_by_field_name("object")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                fe.child_by_field_name("property")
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
                        args.push(convert_node(arena, c, source, k, false));
                    }
                    if !ac.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let arg_range = arena.push_children(&args);
        let callee_id = fn_expr.map(|fe| convert_node(arena, fe, source, k, false));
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
                items.push(convert_node(arena, c, source, k, false));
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
