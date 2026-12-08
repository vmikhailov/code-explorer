//! Typed `u16 kind_id` Tree-sitter Rust CST -> [`UastArena`] converter.
//!
//! Converts Rust function/method bodies into language-agnostic UAST nodes so
//! `ce_uast::enricher::analyze_function_body_scopes` computes `Scope`, `Complexity`,
//! `MagicNumber`, and `LinearScanInLoop` identically across all languages.

use ce_parsers_shared::{
    extract_uast_modifiers, first_child_of_kind_id, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, LiteralSyntaxKind,
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice,
    SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::Node;

use super::kinds::{RustKinds, kinds};

/// Converts a full Rust file CST (`source_file`) into `arena` and returns its root `NodeId`.
pub(crate) fn convert_rust_file_to_uast(
    arena: &mut UastArena,
    root: Node<'_>,
    source: &str,
) -> NodeId {
    convert_file_node(arena, root, source)
}

fn convert_file_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.mod_item {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let children = convert_file_named_children(arena, node, source);
        let modifiers = extract_uast_modifiers(node, source);
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers,
                is_file_scoped: false,
                children,
            },
        );
    }

    if nid == k.use_declaration || nid == k.extern_crate_declaration {
        let alias = node
            .child_by_field_name("alias")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let imp_source = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.scoped_identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let specifiers = convert_file_named_children(arena, node, source);
        let modifiers = extract_uast_modifiers(node, source);
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias,
                modifiers,
                is_wildcard: false,
                is_reexport: false,
                specifiers,
            },
        );
    }

    if nid == k.struct_item
        || nid == k.enum_item
        || nid == k.trait_item
        || nid == k.type_item
        || nid == k.union_item
    {
        let kind = if nid == k.enum_item {
            TypeSyntaxKind::Enum
        } else if nid == k.trait_item {
            TypeSyntaxKind::Trait
        } else if nid == k.type_item {
            TypeSyntaxKind::TypeAlias
        } else if nid == k.union_item {
            TypeSyntaxKind::Union
        } else {
            TypeSyntaxKind::Struct
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let members = convert_file_named_children(arena, node, source);
        let modifiers = extract_uast_modifiers(node, source);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind,
                name,
                modifiers,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members,
            },
        );
    }

    if nid == k.function_item || nid == k.function_signature_item || nid == k.macro_definition {
        let kind = if nid == k.macro_definition {
            FunctionSyntaxKind::Macro
        } else {
            FunctionSyntaxKind::Function
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_file_named_children(arena, node, source);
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
        let modifiers = extract_uast_modifiers(node, source);
        return arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind,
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

    if nid == k.parameter || nid == k.self_parameter || nid == k.variadic_parameter {
        let passing_mode = if nid == k.self_parameter {
            ParameterPassingMode::Receiver
        } else if nid == k.variadic_parameter {
            ParameterPassingMode::VariadicArgs
        } else {
            ParameterPassingMode::Value
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_file_named_children(arena, node, source);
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

    if nid == k.field_declaration
        || nid == k.enum_variant
        || nid == k.const_item
        || nid == k.static_item
    {
        let kind = if nid == k.enum_variant {
            MemberSyntaxKind::EnumMember
        } else if nid == k.const_item {
            MemberSyntaxKind::Constant
        } else {
            MemberSyntaxKind::Field
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_file_named_children(arena, node, source);
        let init = if items.is_empty() {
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
        let modifiers = extract_uast_modifiers(node, source);
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers,
                type_ref: None,
                initializer: init,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.attribute_item || nid == k.inner_attribute_item {
        let mut name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        if name.is_empty() {
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named()
                        && let Some(id) = first_rust_ident_child(c, k)
                    {
                        name = ts_node_slice(id);
                        break;
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let arguments = convert_file_named_children(arena, node, source);
        return arena.alloc(span, NodePayload::Annotation { name, arguments });
    }

    if nid == k.call_expression || nid == k.macro_invocation {
        let call_kind = if nid == k.macro_invocation {
            CallSyntaxKind::Macro
        } else {
            CallSyntaxKind::Method
        };
        let fn_node = node
            .child_by_field_name("function")
            .or_else(|| node.child_by_field_name("macro"));
        let (receiver, method) = if let Some(func) = fn_node {
            if func.kind_id() == k.field_expression || func.kind_id() == k.scoped_identifier {
                let recv = func
                    .child_by_field_name("value")
                    .or_else(|| func.child_by_field_name("path"))
                    .filter(|r| {
                        let rid = r.kind_id();
                        rid != k.if_expression
                            && rid != k.match_expression
                            && rid != k.block
                            && rid != k.loop_expression
                            && rid != k.while_expression
                            && rid != k.for_expression
                    })
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let meth = func
                    .child_by_field_name("field")
                    .or_else(|| func.child_by_field_name("name"))
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                (recv, meth)
            } else {
                (SourceSlice::EMPTY, ts_node_slice(func))
            }
        } else {
            (SourceSlice::EMPTY, SourceSlice::EMPTY)
        };
        let arguments = convert_file_named_children(arena, node, source);
        return arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: call_kind,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver,
                method,
                arguments,
            },
        );
    }

    if nid == k.closure_expression {
        let parameters = convert_file_named_children(arena, node, source);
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

    if nid == k.return_expression {
        let items = convert_file_named_children(arena, node, source);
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

    if nid == k.if_expression
        || nid == k.match_expression
        || nid == k.loop_expression
        || nid == k.while_expression
        || nid == k.for_expression
        || nid == k.break_expression
        || nid == k.continue_expression
        || nid == k.empty_statement
        || nid == k.expression_statement
    {
        let cf_kind = if nid == k.if_expression {
            ControlFlowKind::If
        } else if nid == k.match_expression {
            ControlFlowKind::Switch
        } else if nid == k.loop_expression
            || nid == k.while_expression
            || nid == k.for_expression
        {
            ControlFlowKind::Loop
        } else if nid == k.break_expression || nid == k.continue_expression {
            ControlFlowKind::Branch
        } else if nid == k.empty_statement {
            ControlFlowKind::NoOp
        } else {
            ControlFlowKind::Expression
        };
        let children = convert_file_named_children(arena, node, source);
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

    if nid == k.string_literal
        || nid == k.raw_string_literal
        || nid == k.char_literal
        || nid == k.integer_literal
        || nid == k.float_literal
        || nid == k.boolean_literal
    {
        let lit_kind = if nid == k.raw_string_literal {
            LiteralSyntaxKind::RawString
        } else if nid == k.char_literal {
            LiteralSyntaxKind::Char
        } else if nid == k.integer_literal {
            LiteralSyntaxKind::Integer
        } else if nid == k.float_literal {
            LiteralSyntaxKind::Float
        } else if nid == k.boolean_literal {
            LiteralSyntaxKind::Boolean
        } else {
            LiteralSyntaxKind::String
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source));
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

    let items = convert_file_named_children(arena, node, source);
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
) -> NodeRange {
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_file_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    arena.push_children(&kids)
}

fn first_rust_ident_child<'a>(node: Node<'a>, k: &RustKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.identifier
                || cid == k.type_identifier
                || cid == k.field_identifier
                || cid == k.self_kw
                || cid == k.super_kw
                || cid == k.crate_kw
            {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

/// Converts a Rust function or method body CST subtree into `arena` and returns its root `NodeId`.
pub(super) fn convert_rust_body_to_uast(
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

    // Prune nested named item declarations (analyzed in their own walker pass).
    if !is_root
        && (nid == k.function_item
            || nid == k.struct_item
            || nid == k.enum_item
            || nid == k.trait_item
            || nid == k.impl_item
            || nid == k.mod_item)
    {
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.block || nid == k.match_block {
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

    if nid == k.if_expression {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, false));
        let body = node
            .child_by_field_name("consequence")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, false));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|e| convert_node(arena, e, false));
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

    if nid == k.for_expression || nid == k.while_expression || nid == k.loop_expression {
        let cond = node
            .child_by_field_name("condition")
            .or_else(|| node.child_by_field_name("value"))
            .map(|c| convert_node(arena, c, false));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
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

    if nid == k.match_expression {
        let cond = node
            .child_by_field_name("value")
            .map(|c| convert_node(arena, c, false));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.match_block))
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

    if nid == k.await_expression {
        let mut operand = None;
        let mut op_slice = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && operand.is_none() {
                    operand = Some(convert_node(arena, c, false));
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

    if nid == k.const_item {
        let init = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, false));
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name: node
                    .child_by_field_name("name")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                modifiers: SyntaxModifiers::CONST,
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

    if nid == k.string_literal || nid == k.raw_string_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: if nid == k.raw_string_literal {
                    LiteralSyntaxKind::RawString
                } else {
                    LiteralSyntaxKind::String
                },
                value: ts_node_slice(node),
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
        let fn_expr = node.child_by_field_name("function");
        let (receiver, method) = match fn_expr {
            Some(fe) if fe.kind_id() == k.field_expression => (
                fe.child_by_field_name("value")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                fe.child_by_field_name("field")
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
                        args.push(convert_node(arena, c, false));
                    }
                    if !ac.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let arg_range = arena.push_children(&args);
        let callee_id = fn_expr.map(|fe| convert_node(arena, fe, false));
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
