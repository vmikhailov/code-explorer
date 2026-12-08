//! Typed `u16 kind_id` Tree-sitter Java CST -> [`UastArena`] converter.
//!
//! Converts Java method/constructor bodies into language-agnostic UAST nodes so
//! `ce_uast::enricher::analyze_function_body_scopes` computes `Scope`, `Complexity`,
//! `EmptyCatch`, `MagicNumber`, and `LinearScanInLoop` identically across all languages.

use ce_parsers_shared::{first_child_of_kind_id, node_text, ts_node_slice, ts_node_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, LiteralSyntaxKind,
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice,
    SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::Node;

use super::kinds::{JavaKinds, kinds};

/// Converts a full Java file CST (`program`) into `arena` and returns its root `NodeId`.
pub(crate) fn convert_java_file_to_uast(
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

    if nid == k.package_declaration {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_java_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let children = convert_file_named_children(arena, node, source);
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: ce_parsers_shared::extract_uast_modifiers(node, source),
                is_file_scoped: false,
                children,
            },
        );
    }

    if nid == k.import_declaration {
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
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias,
                modifiers: ce_parsers_shared::extract_uast_modifiers(node, source),
                is_wildcard: false,
                is_reexport: false,
                specifiers,
            },
        );
    }

    if nid == k.class_declaration
        || nid == k.interface_declaration
        || nid == k.annotation_type_declaration
        || nid == k.record_declaration
        || nid == k.enum_declaration
    {
        let kind = if nid == k.interface_declaration || nid == k.annotation_type_declaration {
            TypeSyntaxKind::Interface
        } else if nid == k.record_declaration {
            TypeSyntaxKind::Record
        } else if nid == k.enum_declaration {
            TypeSyntaxKind::Enum
        } else {
            TypeSyntaxKind::Class
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_java_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let members = convert_file_named_children(arena, node, source);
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

    if nid == k.method_declaration
        || nid == k.constructor_declaration
        || nid == k.compact_constructor_declaration
    {
        let kind = if nid == k.method_declaration {
            FunctionSyntaxKind::Method
        } else {
            FunctionSyntaxKind::Constructor
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_java_ident_child(node, k))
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

    if nid == k.formal_parameter || nid == k.receiver_parameter || nid == k.spread_parameter {
        let passing_mode = if nid == k.spread_parameter {
            ParameterPassingMode::VariadicArgs
        } else {
            ParameterPassingMode::Value
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_java_ident_child(node, k))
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
        || nid == k.annotation_type_element_declaration
        || nid == k.constant_declaration
        || nid == k.enum_constant
    {
        let kind = if nid == k.constant_declaration {
            MemberSyntaxKind::Constant
        } else if nid == k.enum_constant {
            MemberSyntaxKind::EnumMember
        } else {
            MemberSyntaxKind::Field
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_java_ident_child(node, k))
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
        let modifiers = ce_parsers_shared::extract_uast_modifiers(node, source);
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

    if nid == k.variable_declarator {
        let name = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let items = convert_file_named_children(arena, node, source);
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

    if nid == k.annotation || nid == k.marker_annotation {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_java_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let arguments = convert_file_named_children(arena, node, source);
        return arena.alloc(span, NodePayload::Annotation { name, arguments });
    }

    if nid == k.method_invocation
        || nid == k.object_creation_expression
        || nid == k.explicit_constructor_invocation
    {
        let call_kind = if nid == k.method_invocation {
            CallSyntaxKind::Method
        } else if nid == k.explicit_constructor_invocation {
            CallSyntaxKind::ThisConstructor
        } else {
            CallSyntaxKind::Constructor
        };
        let receiver = node
            .child_by_field_name("object")
            .filter(|o| o.kind() != "class_literal")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let method = node
            .child_by_field_name("name")
            .or_else(|| node.child_by_field_name("type"))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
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

    if nid == k.lambda_expression {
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

    if nid == k.return_statement || nid == k.yield_statement {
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

    if nid == k.catch_clause {
        let exception_type = first_child_of_kind_id(node, k.catch_formal_parameter)
            .and_then(|cfp| {
                cfp.child_by_field_name("name")
                    .or_else(|| first_java_ident_child(cfp, k))
            })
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
        || nid == k.switch_expression
        || nid == k.for_statement
        || nid == k.enhanced_for_statement
        || nid == k.while_statement
        || nid == k.do_statement
        || nid == k.try_statement
        || nid == k.try_with_resources_statement
        || nid == k.throw_statement
        || nid == k.break_statement
        || nid == k.continue_statement
        || nid == k.synchronized_statement
        || nid == k.expression_statement
    {
        let cf_kind = if nid == k.if_statement {
            ControlFlowKind::If
        } else if nid == k.switch_expression {
            ControlFlowKind::Switch
        } else if nid == k.for_statement
            || nid == k.enhanced_for_statement
            || nid == k.while_statement
            || nid == k.do_statement
        {
            ControlFlowKind::Loop
        } else if nid == k.try_statement || nid == k.try_with_resources_statement {
            ControlFlowKind::Try
        } else if nid == k.throw_statement {
            ControlFlowKind::Throw
        } else if nid == k.break_statement || nid == k.continue_statement {
            ControlFlowKind::Branch
        } else if nid == k.synchronized_statement {
            ControlFlowKind::Lock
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
        || nid == k.character_literal
        || nid == k.decimal_integer_literal
        || nid == k.hex_integer_literal
        || nid == k.octal_integer_literal
        || nid == k.binary_integer_literal
        || nid == k.decimal_floating_point_literal
        || nid == k.hex_floating_point_literal
        || nid == k.true_lit
        || nid == k.false_lit
        || nid == k.null_literal
    {
        let lit_kind = if nid == k.character_literal {
            LiteralSyntaxKind::Char
        } else if nid == k.decimal_integer_literal
            || nid == k.hex_integer_literal
            || nid == k.octal_integer_literal
            || nid == k.binary_integer_literal
        {
            LiteralSyntaxKind::Integer
        } else if nid == k.decimal_floating_point_literal || nid == k.hex_floating_point_literal {
            LiteralSyntaxKind::Float
        } else if nid == k.true_lit || nid == k.false_lit {
            LiteralSyntaxKind::Boolean
        } else if nid == k.null_literal {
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

fn first_java_ident_child<'a>(node: Node<'a>, k: &JavaKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.identifier
                || cid == k.type_identifier
                || cid == k.this_kw
                || cid == k.super_kw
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

/// Converts a Java method or constructor body CST subtree into `arena` and returns its root `NodeId`.
pub(super) fn convert_java_body_to_uast(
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

    // Prune nested named type/method declarations (analyzed in their own walker pass).
    if !is_root
        && (nid == k.class_declaration
            || nid == k.interface_declaration
            || nid == k.enum_declaration
            || nid == k.record_declaration
            || nid == k.annotation_type_declaration
            || nid == k.method_declaration
            || nid == k.constructor_declaration)
    {
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.block || nid == k.constructor_body || nid == k.switch_block {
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
        || nid == k.enhanced_for_statement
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

    if nid == k.switch_expression {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.switch_block))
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

    if nid == k.try_statement || nid == k.try_with_resources_statement {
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
        let exception_type = first_child_of_kind_id(node, k.catch_formal_parameter)
            .and_then(|param| {
                first_child_of_kind_id(param, k.catch_type)
                    .or_else(|| param.child_by_field_name("type"))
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

    if nid == k.local_variable_declaration {
        let is_const = node_text(node, source).contains("final ");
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

    if nid == k.ternary_expression {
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

    if nid == k.string_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.decimal_integer_literal
        || nid == k.hex_integer_literal
        || nid == k.octal_integer_literal
        || nid == k.binary_integer_literal
    {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.decimal_floating_point_literal || nid == k.hex_floating_point_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.method_invocation {
        let obj_node = node.child_by_field_name("object");
        let name_node = node.child_by_field_name("name");
        let receiver = obj_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let method = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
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
        let callee_id = obj_node.map(|o| convert_node(arena, o, source, false));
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
