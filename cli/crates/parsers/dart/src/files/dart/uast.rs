//! Tree-sitter Dart (`arborium-dart`) CST -> [`UastArena`] single-pass lowering.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, node_text_trimmed, parse_tree, subslice_offset,
    ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, SourceSlice, SyntaxListKind, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{DartKinds, kinds};

static DART_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_dart::language().into());

pub(crate) fn parse_dart_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&DART_LANGUAGE, source, "dart")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let kids = convert_declaration_sequence(arena, root, source, k, false);
    let children = arena.push_children(&kids);
    let doc = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    doc
}

/// Converts a container's named children, pairing preceding `@Annotation` siblings with
/// declarations and pairing `*_signature` + `function_body` sibling pairs into single
/// [`NodePayload::FunctionDeclaration`] nodes.
fn convert_declaration_sequence(
    arena: &mut UastArena,
    container: Node<'_>,
    source: &str,
    k: &DartKinds,
    in_type: bool,
) -> Vec<NodeId> {
    let mut named: Vec<Node<'_>> = Vec::new();
    let mut cursor = container.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let cid = c.kind_id();
                if cid != k.comment && cid != k.documentation_comment {
                    named.push(c);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let mut out = Vec::new();
    let mut pending_anns: Vec<NodeId> = Vec::new();
    let mut i = 0;
    while i < named.len() {
        let c = named[i];
        let cid = c.kind_id();

        if cid == k.annotation {
            pending_anns.push(convert_annotation(arena, c, source, k));
            i += 1;
            continue;
        }

        if is_dart_type_decl(cid, k) {
            let anns = arena.push_children(&pending_anns);
            pending_anns.clear();
            out.push(convert_type_decl(arena, c, source, k, anns));
            i += 1;
            continue;
        }

        if is_dart_callable_sig(cid, k) {
            let anns = arena.push_children(&pending_anns);
            pending_anns.clear();
            let body_node = named.get(i + 1).copied().filter(|next| {
                let nkid = next.kind_id();
                nkid == k.function_body || nkid == k.function_expression_body
            });
            if body_node.is_some() {
                i += 1;
            }
            out.push(convert_callable(arena, c, body_node, source, k, anns, in_type));
            i += 1;
            continue;
        }

        if cid == k.declaration {
            let anns = arena.push_children(&pending_anns);
            pending_anns.clear();
            convert_dart_declaration_into(arena, c, source, k, anns, in_type, &mut out);
            i += 1;
            continue;
        }

        pending_anns.clear();
        out.push(convert_node(arena, c, source, in_type));
        i += 1;
    }
    out
}

fn is_dart_type_decl(kid: u16, k: &DartKinds) -> bool {
    kid == k.class_definition
        || kid == k.mixin_declaration
        || kid == k.enum_declaration
        || kid == k.extension_declaration
        || kid == k.extension_type_declaration
        || kid == k.type_alias
}

fn is_dart_callable_sig(kid: u16, k: &DartKinds) -> bool {
    kid == k.method_signature
        || kid == k.function_signature
        || kid == k.constructor_signature
        || kid == k.factory_constructor_signature
        || kid == k.constant_constructor_signature
        || kid == k.getter_signature
        || kid == k.setter_signature
}

fn convert_dart_declaration_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &DartKinds,
    anns: NodeRange,
    in_type: bool,
    out: &mut Vec<NodeId>,
) {
    // A `declaration` in a class body can wrap a field (`initialized_identifier_list`),
    // `static_final_declaration`, or a `method_signature` without body (abstract method).
    let mut cursor = node.walk();
    let mut emitted = false;
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if is_dart_callable_sig(cid, k) {
                out.push(convert_callable(arena, c, None, source, k, anns, in_type));
                emitted = true;
            } else if cid == k.initialized_variable_definition || cid == k.static_final_declaration
            {
                out.push(convert_var_or_field(arena, c, source, k, anns, in_type));
                emitted = true;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    if !emitted {
        out.push(convert_node(arena, node, source, in_type));
    }
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, in_type: bool) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.import_or_export || nid == k.part_directive {
        return convert_import(arena, node, source, k);
    }

    if is_dart_type_decl(nid, k) {
        return convert_type_decl(arena, node, source, k, NodeRange::EMPTY);
    }

    if nid == k.local_function_declaration {
        let sig = node.named_child(0);
        let body = node.named_child(1);
        if let Some(s) = sig {
            return convert_callable(arena, s, body, source, k, NodeRange::EMPTY, false);
        }
    }

    if is_dart_callable_sig(nid, k) {
        return convert_callable(arena, node, None, source, k, NodeRange::EMPTY, in_type);
    }

    if nid == k.enum_constant {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::EnumMember,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: None,
                initializer: None,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.local_variable_declaration
        && let Some(inner) = first_child_of_kind_id(node, k.initialized_variable_definition)
    {
        return convert_var_or_field(arena, inner, source, k, NodeRange::EMPTY, false);
    }

    if nid == k.initialized_variable_definition || nid == k.static_final_declaration {
        return convert_var_or_field(arena, node, source, k, NodeRange::EMPTY, in_type);
    }

    if nid == k.block {
        return convert_block(arena, node, source, k);
    }

    if nid == k.function_body || nid == k.function_expression_body {
        if let Some(blk) = first_child_of_kind_id(node, k.block) {
            return convert_block(arena, blk, source, k);
        }
        return convert_block(arena, node, source, k);
    }

    if nid == k.if_statement {
        let cond = node
            .child_by_field_name("condition")
            .or_else(|| node.named_child(0))
            .map(|c| convert_node(arena, c, source, false));
        let cons = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source, false));
        let alt = node
            .child_by_field_name("alternative")
            .map(|a| convert_node(arena, a, source, false));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition: cond,
                body: cons,
                else_branch: alt,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.for_statement || nid == k.while_statement || nid == k.do_statement {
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

    if nid == k.switch_statement {
        let cond = node
            .child_by_field_name("condition")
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
                    let cbody = first_child_of_kind_id(c, k.block)
                        .or_else(|| {
                            c.next_named_sibling()
                                .filter(|n| n.kind_id() == k.block)
                        })
                        .map(|b| convert_block(arena, b, source, k));
                    catches.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::CatchClause {
                            exception_type: SourceSlice::EMPTY,
                            binding: SourceSlice::EMPTY,
                            body: cbody,
                        },
                    ));
                } else if cid == k.finally_clause {
                    finally_block = first_child_of_kind_id(c, k.block)
                        .or_else(|| {
                            c.next_named_sibling()
                                .filter(|n| n.kind_id() == k.block)
                        })
                        .map(|b| convert_block(arena, b, source, k));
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

    if nid == k.return_statement {
        let expr = node.named_child(0).map(|e| convert_node(arena, e, source, false));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if nid == k.throw_expression {
        let expr = node.named_child(0).map(|e| convert_node(arena, e, source, false));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Throw,
                is_async: false,
                condition: None,
                body: expr,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.constructor_invocation || nid == k.new_expression || nid == k.const_object_expression
    {
        return convert_constructor_call(arena, node, source, k);
    }

    if nid == k.function_expression || nid == k.lambda_expression {
        let params = convert_parameters(arena, node, k);
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters: params,
                body,
            },
        );
    }

    if nid == k.assignment_expression {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or_else(|| arena.intern_str("="));
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source, false));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.logical_and_expression
        || nid == k.logical_or_expression
        || nid == k.equality_expression
        || nid == k.relational_expression
        || nid == k.additive_expression
        || nid == k.multiplicative_expression
    {
        let left = node
            .named_child(0)
            .map(|c| convert_node(arena, c, source, false));
        let (op, right) = if node.named_child_count() >= 3 {
            (
                node.named_child(1)
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                node.named_child(2)
                    .map(|c| convert_node(arena, c, source, false)),
            )
        } else {
            let op_s = if nid == k.logical_and_expression {
                arena.intern_str("&&")
            } else if nid == k.logical_or_expression {
                arena.intern_str("||")
            } else {
                SourceSlice::EMPTY
            };
            (
                op_s,
                node.named_child(1)
                    .map(|c| convert_node(arena, c, source, false)),
            )
        };
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.await_expression {
        let operand = node
            .named_child(0)
            .map(|c| convert_node(arena, c, source, false));
        let op = arena.intern_str("await");
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op,
                operand,
            },
        );
    }

    if nid == k.unary_expression {
        let operand = node
            .named_child(node.named_child_count().saturating_sub(1))
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: SourceSlice::EMPTY,
                operand,
            },
        );
    }

    if nid == k.conditional_expression {
        let cond = node
            .named_child(0)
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

    if nid == k.list_literal || nid == k.set_or_map_literal {
        let kind = if nid == k.list_literal {
            CollectionSyntaxKind::Array
        } else {
            CollectionSyntaxKind::Map
        };
        let mut elems = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    elems.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let elements = arena.push_children(&elems);
        return arena.alloc(span, NodePayload::CollectionExpression { kind, elements });
    }

    if nid == k.pair {
        let key = node
            .child_by_field_name("key")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let value = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source, false));
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value });
    }

    if nid == k.parenthesized_expression {
        let expr = node.named_child(0).map(|e| convert_node(arena, e, source, false));
        return arena.alloc(
            span,
            NodePayload::ParenthesizedExpression { expression: expr },
        );
    }

    if nid == k.string_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.decimal_integer_literal || nid == k.hex_integer_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.decimal_floating_point_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.true_lit || nid == k.false_lit {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Boolean,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.null_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Null,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.this_expr {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::SelfRef,
            },
        );
    }

    if nid == k.super_expr {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::SuperRef,
            },
        );
    }

    if nid == k.identifier || nid == k.type_identifier {
        let role = if nid == k.type_identifier {
            IdentifierRole::Type
        } else {
            IdentifierRole::Symbol
        };
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role,
            },
        );
    }

    // Expressions containing Dart `selector` chains (e.g. `r.get('/api/orders', fetchOrders)`
    // or `http.get(Uri.parse(...))` or `fetchOrders()`): fold selector + argument_part into
    // canonical `CallExpression` nodes!
    convert_selector_chain_or_list(arena, node, source, k)
}

fn convert_selector_chain_or_list(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &DartKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let mut children: Vec<Node<'_>> = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let cid = c.kind_id();
                if cid != k.comment && cid != k.documentation_comment {
                    children.push(c);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let has_selector = children.iter().any(|c| c.kind_id() == k.selector);
    if has_selector && children.len() >= 2 {
        return fold_dart_selector_chain(arena, &children, span, source, k);
    }

    if node.kind_id() == k.expression_statement && children.len() == 1 {
        return convert_node(arena, children[0], source, false);
    }

    let mut items = Vec::with_capacity(children.len());
    for c in children {
        items.push(convert_node(arena, c, source, false));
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

fn fold_dart_selector_chain(
    arena: &mut UastArena,
    children: &[Node<'_>],
    outer_span: TextSpan,
    source: &str,
    k: &DartKinds,
) -> NodeId {
    let mut current_id = convert_node(arena, children[0], source, false);
    let mut current_text = node_text_trimmed(children[0], source);
    let mut current_slice = ts_node_slice(children[0]);
    let mut i = 1;

    while i < children.len() {
        let c = children[i];
        if c.kind_id() == k.selector {
            if let Some(arg_part) = first_child_of_kind_id(c, k.argument_part) {
                // Direct call: `foo(args)`
                let args = convert_dart_arguments(arena, arg_part, source, k);
                let call_span = merge_spans(arena.get(current_id).map(|n| n.span).unwrap_or(outer_span), ts_node_span(c));
                current_id = arena.alloc(
                    call_span,
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Function,
                        semantics: CallValueSemantics::None,
                        callee: Some(current_id),
                        receiver: SourceSlice::EMPTY,
                        method: current_slice,
                        arguments: args,
                    },
                );
                current_text = "";
                current_slice = SourceSlice::EMPTY;
                i += 1;
                continue;
            }

            let raw_sel = node_text_trimmed(c, source);
            let member_str = raw_sel.trim_start_matches(['.', '?', '!']).trim();
            let member_slice = if member_str.is_empty() {
                SourceSlice::EMPTY
            } else {
                let off = subslice_offset(source, member_str);
                SourceSlice::new(off, off + member_str.len())
            };

            // Check if the next sibling is `selector(argument_part)` -> method call `recv.method(args)`!
            if let Some(&next) = children.get(i + 1)
                && next.kind_id() == k.selector
                && let Some(arg_part) = first_child_of_kind_id(next, k.argument_part)
            {
                let args = convert_dart_arguments(arena, arg_part, source, k);
                let recv_slice = if current_text.is_empty() {
                    SourceSlice::EMPTY
                } else {
                    current_slice
                };
                let call_span = merge_spans(
                    arena.get(current_id).map(|n| n.span).unwrap_or(outer_span),
                    ts_node_span(next),
                );
                current_id = arena.alloc(
                    call_span,
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Method,
                        semantics: CallValueSemantics::None,
                        callee: Some(current_id),
                        receiver: recv_slice,
                        method: member_slice,
                        arguments: args,
                    },
                );
                current_text = "";
                current_slice = SourceSlice::EMPTY;
                i += 2;
                continue;
            }

            // Otherwise plain member access `obj.member`
            let ma_span = merge_spans(
                arena.get(current_id).map(|n| n.span).unwrap_or(outer_span),
                ts_node_span(c),
            );
            current_id = arena.alloc(
                ma_span,
                NodePayload::MemberAccessExpression {
                    object: Some(current_id),
                    member: member_slice,
                },
            );
            current_text = member_str;
            current_slice = member_slice;
            i += 1;
            continue;
        }

        // Fallback sibling
        let extra = convert_node(arena, c, source, false);
        let items = arena.push_children(&[current_id, extra]);
        current_id = arena.alloc(
            outer_span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        );
        i += 1;
    }

    current_id
}

fn convert_dart_arguments(
    arena: &mut UastArena,
    arg_part: Node<'_>,
    source: &str,
    k: &DartKinds,
) -> NodeRange {
    let args_container = first_child_of_kind_id(arg_part, k.arguments).unwrap_or(arg_part);
    let mut args = Vec::new();
    let mut cursor = args_container.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.named_argument {
                let label = first_child_of_kind_id(c, k.identifier)
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let val = c
                    .named_child(c.named_child_count().saturating_sub(1))
                    .map(|v| convert_node(arena, v, source, false));
                args.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: label,
                        expression: val,
                    },
                ));
            } else if cid == k.argument {
                let val = c
                    .named_child(0)
                    .map(|v| convert_node(arena, v, source, false));
                args.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: val,
                    },
                ));
            } else if c.is_named() {
                let expr = convert_node(arena, c, source, false);
                args.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(expr),
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    arena.push_children(&args)
}

fn convert_constructor_call(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &DartKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let text = node_text_trimmed(node, source);
    let callee_raw = text
        .trim_start_matches("new ")
        .trim_start_matches("const ")
        .split('(')
        .next()
        .map(str::trim)
        .unwrap_or("");
    let method = if callee_raw.is_empty() {
        SourceSlice::EMPTY
    } else {
        let off = subslice_offset(source, callee_raw);
        SourceSlice::new(off, off + callee_raw.len())
    };
    let args = first_child_of_kind_id(node, k.arguments)
        .or_else(|| first_child_of_kind_id(node, k.argument_part))
        .map(|a| convert_dart_arguments(arena, a, source, k))
        .unwrap_or(NodeRange::EMPTY);

    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Constructor,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::EMPTY,
            method,
            arguments: args,
        },
    )
}

fn convert_import(arena: &mut UastArena, node: Node<'_>, source: &str, k: &DartKinds) -> NodeId {
    let span = ts_node_span(node);
    let is_reexport = first_child_of_kind_id(node, k.library_export).is_some()
        || node_text_trimmed(node, source).starts_with("export ");
    let mut target = SourceSlice::EMPTY;
    find_first_string_slice(node, k.string_literal, source, &mut target);
    arena.alloc(
        span,
        NodePayload::ImportDeclaration {
            source: target,
            alias: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            is_reexport,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    )
}

fn convert_annotation(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &DartKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let args = first_child_of_kind_id(node, k.arguments)
        .map(|a| convert_dart_arguments(arena, a, source, k))
        .unwrap_or(NodeRange::EMPTY);
    arena.alloc(
        span,
        NodePayload::Annotation {
            name,
            arguments: args,
        },
    )
}

fn convert_type_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &DartKinds,
    annotations: NodeRange,
) -> NodeId {
    let span = ts_node_span(node);
    let nid = node.kind_id();
    let kind = if nid == k.mixin_declaration {
        TypeSyntaxKind::Trait
    } else if nid == k.enum_declaration {
        TypeSyntaxKind::Enum
    } else if nid == k.type_alias {
        TypeSyntaxKind::TypeAlias
    } else {
        TypeSyntaxKind::Class
    };

    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut mods = SyntaxModifiers::PUBLIC;
    let raw = node_text_trimmed(node, source);
    if raw.starts_with("abstract ") {
        mods.insert(SyntaxModifiers::ABSTRACT);
    }
    if raw.starts_with("sealed ") {
        mods.insert(SyntaxModifiers::SEALED);
    }

    let mut bases = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.superclass || cid == k.interfaces || cid == k.mixins {
                collect_dart_base_types(arena, c, cid == k.interfaces, source, k, &mut bases);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let base_types = arena.push_children(&bases);

    let body_node = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.class_body))
        .or_else(|| first_child_of_kind_id(node, k.enum_body))
        .or_else(|| first_child_of_kind_id(node, k.extension_body));
    let member_ids = if let Some(body) = body_node {
        convert_declaration_sequence(arena, body, source, k, true)
    } else {
        Vec::new()
    };
    let members = arena.push_children(&member_ids);

    arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind,
            name,
            modifiers: mods,
            annotations,
            base_types,
            members,
        },
    )
}

fn collect_dart_base_types(
    arena: &mut UastArena,
    clause: Node<'_>,
    is_interface: bool,
    source: &str,
    k: &DartKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = clause.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.type_identifier {
                let raw = node_text_trimmed(c, source);
                if !raw.is_empty() {
                    let tr = arena.alloc(
                        ts_node_span(c),
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: ts_node_slice(c),
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    out.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface,
                        },
                    ));
                }
            } else {
                collect_dart_base_types(arena, c, is_interface, source, k, out);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn convert_callable(
    arena: &mut UastArena,
    sig_node: Node<'_>,
    body_node: Option<Node<'_>>,
    source: &str,
    k: &DartKinds,
    annotations: NodeRange,
    in_type: bool,
) -> NodeId {
    let mut span = ts_node_span(sig_node);
    if let Some(b) = body_node {
        span = merge_spans(span, ts_node_span(b));
    }

    let name = extract_dart_callable_name_slice(sig_node, k).unwrap_or(SourceSlice::EMPTY);
    let sid = sig_node.kind_id();
    let kind = if sid == k.constructor_signature
        || sid == k.factory_constructor_signature
        || sid == k.constant_constructor_signature
    {
        FunctionSyntaxKind::Constructor
    } else if in_type || sid == k.method_signature {
        FunctionSyntaxKind::Method
    } else {
        FunctionSyntaxKind::Function
    };

    let mut mods = SyntaxModifiers::PUBLIC;
    let sig_text = node_text_trimmed(sig_node, source);
    if sig_text.starts_with("static ") {
        mods.insert(SyntaxModifiers::STATIC);
    }
    if let Some(b) = body_node
        && node_text_trimmed(b, source).starts_with("async")
    {
        mods.insert(SyntaxModifiers::ASYNC);
    }

    let parameters = convert_parameters(arena, sig_node, k);
    let body = body_node.map(|b| convert_node(arena, b, source, false));

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations,
            parameters,
            return_type: None,
            body,
        },
    )
}

fn extract_dart_callable_name_slice(node: Node<'_>, k: &DartKinds) -> Option<SourceSlice> {
    if let Some(n) = node.child_by_field_name("name") {
        return Some(ts_node_slice(n));
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.identifier {
                return Some(ts_node_slice(c));
            }
            if is_dart_callable_sig(cid, k)
                && let Some(inner) = extract_dart_callable_name_slice(c, k)
            {
                return Some(inner);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn convert_parameters(arena: &mut UastArena, fn_node: Node<'_>, k: &DartKinds) -> NodeRange {
    let mut out = Vec::new();
    collect_dart_params_recursive(arena, fn_node, k, &mut out);
    arena.push_children(&out)
}

fn collect_dart_params_recursive(
    arena: &mut UastArena,
    node: Node<'_>,
    k: &DartKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.formal_parameter {
                let name = c
                    .child_by_field_name("name")
                    .or_else(|| first_child_of_kind_id(c, k.identifier))
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let type_ref = first_child_of_kind_id(c, k.type_identifier).map(|t| {
                    arena.alloc(
                        ts_node_span(t),
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: ts_node_slice(t),
                            type_args: NodeRange::EMPTY,
                        },
                    )
                });
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name,
                        modifiers: SyntaxModifiers::NONE,
                        passing_mode: ParameterPassingMode::Value,
                        type_ref,
                        default_value: None,
                        pattern: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            } else if cid == k.formal_parameter_list
                || cid == k.optional_formal_parameters
                || is_dart_callable_sig(cid, k)
            {
                collect_dart_params_recursive(arena, c, k, out);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn convert_var_or_field(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &DartKinds,
    annotations: NodeRange,
    in_type: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let init = node
        .child_by_field_name("value")
        .map(|v| convert_node(arena, v, source, false));
    let type_ref = first_child_of_kind_id(node, k.type_identifier).map(|t| {
        arena.alloc(
            ts_node_span(t),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(t),
                type_args: NodeRange::EMPTY,
            },
        )
    });
    if in_type {
        arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Field,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref,
                initializer: init,
                annotations,
            },
        )
    } else {
        arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers: SyntaxModifiers::NONE,
                is_global: false,
                type_ref,
                initializer: init,
            },
        )
    }
}

fn convert_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &DartKinds) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.comment || cid == k.documentation_comment {
                has_comment = true;
            } else if c.is_named() {
                stmts.push(convert_node(arena, c, source, false));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let statements = arena.push_children(&stmts);
    arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements,
            has_comment,
        },
    )
}

fn find_first_string_slice(
    node: Node<'_>,
    string_kid: u16,
    source: &str,
    out: &mut SourceSlice,
) {
    if !out.is_empty() {
        return;
    }
    if node.kind_id() == string_kid {
        let raw = node_text_trimmed(node, source);
        let stripped = raw
            .strip_prefix('r')
            .unwrap_or(raw)
            .trim_matches(|c| c == '\'' || c == '"');
        if !stripped.is_empty() {
            let off = subslice_offset(source, stripped);
            *out = SourceSlice::new(off, off + stripped.len());
        }
        return;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            find_first_string_slice(cursor.node(), string_kid, source, out);
            if !out.is_empty() || !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn merge_spans(a: TextSpan, b: TextSpan) -> TextSpan {
    TextSpan {
        start_byte: a.start_byte.min(b.start_byte),
        end_byte: a.end_byte.max(b.end_byte),
        start_line: a.start_line.min(b.start_line),
        start_col: a.start_col,
        end_line: a.end_line.max(b.end_line),
        end_col: b.end_col,
    }
}
