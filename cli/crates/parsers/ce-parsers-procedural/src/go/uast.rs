//! Typed `u16 kind_id` Tree-sitter Go CST -> [`UastArena`] converter.
//!
//! Converts Go function/method bodies into language-agnostic UAST nodes so
//! `ce_uast::enricher::analyze_function_body_scopes` computes `Scope`, `Complexity`,
//! `MagicNumber`, and `LinearScanInLoop` identically across all languages.

use ce_parsers_shared::{first_child_of_kind_id, ts_node_slice, ts_node_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, LiteralSyntaxKind,
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice,
    SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::Node;

use super::kinds::{GoKinds, kinds};

/// Converts a full Go file CST (`source_file`) into `arena` and returns its root `NodeId`.
pub(crate) fn convert_go_file_to_uast(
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

    if nid == k.package_clause {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_go_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let children = convert_named_children(arena, node, source, nid);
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

    if nid == k.import_declaration || nid == k.import_spec {
        let alias = node
            .child_by_field_name("alias")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let imp_source = node
            .child_by_field_name("path")
            .or_else(|| first_child_of_kind_id(node, k.interpreted_string_literal))
            .or_else(|| first_child_of_kind_id(node, k.raw_string_literal))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let specifiers = convert_named_children(arena, node, source, nid);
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

    if nid == k.type_spec
        || nid == k.struct_type
        || (nid == k.interface_type && parent_nid == k.type_spec)
    {
        let kind = if nid == k.interface_type {
            TypeSyntaxKind::Interface
        } else {
            TypeSyntaxKind::Struct
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_go_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let members = convert_named_children(arena, node, source, nid);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind,
                name,
                modifiers: SyntaxModifiers::NONE,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members,
            },
        );
    }

    if nid == k.function_declaration || nid == k.method_declaration {
        let kind = if nid == k.method_declaration {
            FunctionSyntaxKind::Method
        } else {
            FunctionSyntaxKind::Function
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_go_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_named_children(arena, node, source, nid);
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
            NodePayload::FunctionDeclaration {
                kind,
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body,
            },
        );
    }

    if nid == k.parameter_declaration || nid == k.variadic_parameter_declaration {
        let is_go_receiver = node.parent().is_some_and(|p| {
            p.parent().is_some_and(|gp| {
                gp.kind_id() == k.method_declaration
                    && gp
                        .child_by_field_name("receiver")
                        .is_some_and(|r| r.id() == p.id())
            })
        });
        let passing_mode = if is_go_receiver {
            ParameterPassingMode::Receiver
        } else if nid == k.variadic_parameter_declaration {
            ParameterPassingMode::VariadicArgs
        } else {
            ParameterPassingMode::Value
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_go_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_named_children(arena, node, source, nid);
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

    if nid == k.field_declaration || nid == k.const_spec {
        let kind = if nid == k.const_spec {
            MemberSyntaxKind::Constant
        } else {
            MemberSyntaxKind::Field
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_go_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_named_children(arena, node, source, nid);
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
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers: SyntaxModifiers::NONE,
                type_ref: None,
                initializer: init,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.var_spec {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_go_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_named_children(arena, node, source, nid);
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
                name,
                modifiers: SyntaxModifiers::NONE,
                is_global: false,
                type_ref: None,
                initializer: init,
            },
        );
    }

    if nid == k.call_expression {
        let (receiver, method) = if let Some(func) = node.child_by_field_name("function") {
            if func.kind_id() == k.selector_expression {
                let recv = func
                    .child_by_field_name("operand")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let meth = func
                    .child_by_field_name("field")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                (recv, meth)
            } else {
                (SourceSlice::EMPTY, ts_node_slice(func))
            }
        } else {
            (SourceSlice::EMPTY, SourceSlice::EMPTY)
        };
        let arguments = convert_named_children(arena, node, source, nid);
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

    if nid == k.func_literal {
        let parameters = convert_named_children(arena, node, source, nid);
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

    if nid == k.return_statement {
        let items = convert_named_children(arena, node, source, nid);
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

    if nid == k.if_statement
        || nid == k.expression_switch_statement
        || nid == k.type_switch_statement
        || nid == k.select_statement
        || nid == k.for_statement
        || nid == k.defer_statement
        || nid == k.go_statement
        || nid == k.break_statement
        || nid == k.continue_statement
        || nid == k.goto_statement
        || nid == k.fallthrough_statement
        || nid == k.empty_statement
        || nid == k.expression_statement
    {
        let cf_kind = if nid == k.if_statement {
            ControlFlowKind::If
        } else if nid == k.expression_switch_statement
            || nid == k.type_switch_statement
            || nid == k.select_statement
        {
            ControlFlowKind::Switch
        } else if nid == k.for_statement {
            ControlFlowKind::Loop
        } else if nid == k.defer_statement {
            ControlFlowKind::Defer
        } else if nid == k.go_statement {
            ControlFlowKind::Goroutine
        } else if nid == k.break_statement
            || nid == k.continue_statement
            || nid == k.goto_statement
            || nid == k.fallthrough_statement
        {
            ControlFlowKind::Branch
        } else if nid == k.empty_statement {
            ControlFlowKind::NoOp
        } else {
            ControlFlowKind::Expression
        };
        let children = convert_named_children(arena, node, source, nid);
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

    if nid == k.interpreted_string_literal
        || nid == k.raw_string_literal
        || nid == k.rune_literal
        || nid == k.int_literal
        || nid == k.float_literal
        || nid == k.true_lit
        || nid == k.false_lit
        || nid == k.nil_lit
    {
        let lit_kind = if nid == k.raw_string_literal {
            LiteralSyntaxKind::RawString
        } else if nid == k.rune_literal {
            LiteralSyntaxKind::Char
        } else if nid == k.int_literal {
            LiteralSyntaxKind::Integer
        } else if nid == k.float_literal {
            LiteralSyntaxKind::Float
        } else if nid == k.true_lit || nid == k.false_lit {
            LiteralSyntaxKind::Boolean
        } else if nid == k.nil_lit {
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

    let items = convert_named_children(arena, node, source, nid);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn convert_named_children(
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

fn first_go_ident_child<'a>(node: Node<'a>, k: &GoKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.identifier
                || cid == k.package_identifier
                || cid == k.type_identifier
                || cid == k.field_identifier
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

/// Converts a Go function or method body CST subtree into `arena` and returns its root `NodeId`.
pub(super) fn convert_go_body_to_uast(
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

    if !is_root && (nid == k.function_declaration || nid == k.method_declaration) {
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
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, false));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|e| convert_node(arena, e, false));
        let mut extra = Vec::new();
        if let Some(init) = node.child_by_field_name("initializer") {
            extra.push(convert_node(arena, init, false));
        }
        let children = arena.push_children(&extra);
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
                children,
            },
        );
    }

    if nid == k.for_statement {
        let body_node = node.child_by_field_name("body");
        let body_start = body_node.map(|b| b.start_byte());
        let body = body_node.map(|b| convert_node(arena, b, false));
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && Some(c.start_byte()) != body_start {
                    extra.push(convert_node(arena, c, false));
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
                kind: ControlFlowKind::Loop,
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

    if nid == k.expression_switch_statement || nid == k.type_switch_statement {
        let mut cases = Vec::new();
        let mut extra = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.comment {
                    has_comment = true;
                } else if cid == k.expression_case || cid == k.type_case || cid == k.default_case {
                    cases.push(convert_node(arena, c, false));
                } else if c.is_named() {
                    extra.push(convert_node(arena, c, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let case_range = arena.push_children(&cases);
        let switch_body = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: case_range,
                has_comment,
            },
        );
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
                is_async: false,
                condition: None,
                body: Some(switch_body),
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.select_statement {
        let mut items = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.comment {
                    has_comment = true;
                } else if c.is_named() {
                    items.push(convert_node(arena, c, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let case_range = arena.push_children(&items);
        let switch_body = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: case_range,
                has_comment,
            },
        );
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
                is_async: false,
                condition: None,
                body: Some(switch_body),
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.go_statement {
        let mut body = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    body = Some(convert_node(arena, c, false));
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Goroutine,
                is_async: true,
                condition: None,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.defer_statement {
        let mut body = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    body = Some(convert_node(arena, c, false));
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Defer,
                is_async: false,
                condition: None,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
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

    if nid == k.interpreted_string_literal || nid == k.raw_string_literal {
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

    if nid == k.int_literal {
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
            Some(fe) if fe.kind_id() == k.selector_expression => (
                fe.child_by_field_name("operand")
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
