//! Single-pass typed `u16 kind_id` Tree-sitter Java CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside `java/kinds.rs` and `java/uast.rs`; the CST is dropped
//! immediately before returning `(UastArena, NodeId)`.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, node_text_trimmed, parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{JavaKinds, kinds};

static JAVA_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_java::LANGUAGE.into());

/// Parses a Java source file into a canonical [`UastArena`].
pub(crate) fn parse_java_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&JAVA_LANGUAGE, source, "java")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(64));
    arena.syntax_errors = ce_parser_sdk::collect_tree_syntax_errors(&tree, source);
    let root = convert_java_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_java_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_comment(c, k) {
                kids.push(convert_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let children = arena.push_children(&kids);
    let doc_id = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc_id);
    arena.root = Some(doc_id);
    doc_id
}

#[inline]
fn is_comment(node: Node<'_>, k: &JavaKinds) -> bool {
    let id = node.kind_id();
    id == k.line_comment || id == k.block_comment
}

fn extract_java_modifiers_and_annotations(
    arena: &mut UastArena,
    decl: Node<'_>,
    source: &str,
    out_anns: &mut Vec<NodeId>,
) -> SyntaxModifiers {
    let k = kinds();
    let mut mods = SyntaxModifiers::NONE;
    let Some(mod_node) = first_child_of_kind_id(decl, k.modifiers) else {
        return mods;
    };
    let mut cursor = mod_node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.annotation || cid == k.marker_annotation {
                out_anns.push(lower_annotation(arena, c, source));
            } else if cid == k.kw_public {
                mods.insert(SyntaxModifiers::PUBLIC);
            } else if cid == k.kw_private {
                mods.insert(SyntaxModifiers::PRIVATE);
            } else if cid == k.kw_protected {
                mods.insert(SyntaxModifiers::PROTECTED);
            } else if cid == k.kw_static {
                mods.insert(SyntaxModifiers::STATIC);
            } else if cid == k.kw_abstract {
                mods.insert(SyntaxModifiers::ABSTRACT);
            } else if cid == k.kw_final || cid == k.kw_sealed {
                mods.insert(SyntaxModifiers::SEALED);
                if cid == k.kw_final {
                    mods.insert(SyntaxModifiers::READONLY);
                }
            } else if cid == k.kw_default {
                mods.insert(SyntaxModifiers::DEFAULT);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    mods
}

fn alloc_type_ref(arena: &mut UastArena, node: Node<'_>) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    if node.kind_id() == k.generic_type {
        let mut type_args = Vec::new();
        if let Some(ta) = first_child_of_kind_id(node, k.type_arguments) {
            let mut ac = ta.walk();
            if ac.goto_first_child() {
                loop {
                    let c = ac.node();
                    if c.is_named() && !is_comment(c, k) {
                        type_args.push(alloc_type_ref(arena, c));
                    }
                    if !ac.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let arg_range = arena.push_children(&type_args);
        return arena.alloc(
            span,
            NodePayload::TypeReference {
                kind: TypeRefKind::Generic,
                name: ts_node_slice(node),
                type_args: arg_range,
            },
        );
    }
    arena.alloc(
        span,
        NodePayload::TypeReference {
            kind: TypeRefKind::Named,
            name: ts_node_slice(node),
            type_args: NodeRange::EMPTY,
        },
    )
}

fn lower_annotation(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_java_ident_child(node, k))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let mut args = Vec::new();
    if let Some(arg_list) = node
        .child_by_field_name("arguments")
        .or_else(|| first_child_of_kind_id(node, k.annotation_argument_list))
    {
        let mut cursor = arg_list.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_comment(c, k) {
                    if c.kind_id() == k.element_value_pair {
                        let key = c
                            .child_by_field_name("key")
                            .map(ts_node_slice)
                            .unwrap_or(SourceSlice::EMPTY);
                        let val = c
                            .child_by_field_name("value")
                            .map(|v| convert_node(arena, v, source));
                        args.push(arena.alloc(
                            ts_node_span(c),
                            NodePayload::Argument {
                                name: key,
                                expression: val,
                            },
                        ));
                    } else {
                        let expr = convert_node(arena, c, source);
                        args.push(arena.alloc(
                            ts_node_span(c),
                            NodePayload::Argument {
                                name: SourceSlice::EMPTY,
                                expression: Some(expr),
                            },
                        ));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let arguments = arena.push_children(&args);
    arena.alloc(span, NodePayload::Annotation { name, arguments })
}

fn collect_base_types(
    arena: &mut UastArena,
    clause: Node<'_>,
    is_interface: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = clause.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() && !is_comment(c, k) {
            if c.kind_id() == k.type_list {
                collect_base_types(arena, c, is_interface, out);
            } else {
                let tr = alloc_type_ref(arena, c);
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::BaseTypeClause {
                        type_ref: tr,
                        is_interface,
                    },
                ));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_formal_parameters(
    arena: &mut UastArena,
    params_node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = params_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if cid == k.formal_parameter || cid == k.receiver_parameter || cid == k.spread_parameter {
            out.push(lower_parameter(arena, c, source));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_parameter(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let nid = node.kind_id();
    let passing_mode = if nid == k.spread_parameter {
        ParameterPassingMode::VariadicArgs
    } else if nid == k.receiver_parameter {
        ParameterPassingMode::Receiver
    } else {
        ParameterPassingMode::Value
    };
    let mut anns = Vec::new();
    let modifiers = extract_java_modifiers_and_annotations(arena, node, source, &mut anns);
    let annotations = arena.push_children(&anns);
    let name = node
        .child_by_field_name("name")
        .or_else(|| {
            first_child_of_kind_id(node, k.variable_declarator)
                .and_then(|vd| vd.child_by_field_name("name"))
        })
        .or_else(|| first_java_ident_child(node, k))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let type_ref = node
        .child_by_field_name("type")
        .or_else(|| {
            let mut c = node.walk();
            node.named_children(&mut c).find(|ch| {
                let cid = ch.kind_id();
                cid == k.type_identifier
                    || cid == k.generic_type
                    || cid == k.scoped_type_identifier
            })
        })
        .map(|t| alloc_type_ref(arena, t));
    arena.alloc(
        span,
        NodePayload::ParameterDeclaration {
            name,
            modifiers,
            passing_mode,
            type_ref,
            default_value: None,
            pattern: None,
            annotations,
        },
    )
}

fn lower_argument_list(
    arena: &mut UastArena,
    arg_list: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = arg_list.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() && !is_comment(c, k) {
            let expr = convert_node(arena, c, source);
            out.push(arena.alloc(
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

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.package_declaration {
        let name = first_child_of_kind_id(node, k.scoped_identifier)
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: SyntaxModifiers::NONE,
                is_file_scoped: true,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.import_declaration {
        let mut is_static = false;
        let mut is_wildcard = false;
        let mut path_start: Option<usize> = None;
        let mut path_end: usize = 0;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.kw_static {
                    is_static = true;
                } else if cid == k.scoped_identifier || cid == k.identifier {
                    if path_start.is_none() {
                        path_start = Some(c.start_byte());
                    }
                    path_end = c.end_byte();
                } else if cid == k.asterisk {
                    is_wildcard = true;
                    path_end = c.end_byte();
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let imp_source = match path_start {
            Some(s) if path_end > s => SourceSlice::new(s, path_end),
            _ => SourceSlice::EMPTY,
        };
        let mods = if is_static {
            SyntaxModifiers::STATIC
        } else {
            SyntaxModifiers::NONE
        };
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias: SourceSlice::EMPTY,
                modifiers: mods,
                is_reexport: false,
                is_wildcard,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.class_declaration
        || nid == k.interface_declaration
        || nid == k.annotation_type_declaration
        || nid == k.record_declaration
        || nid == k.enum_declaration
    {
        return lower_type_decl(arena, node, source);
    }

    if nid == k.method_declaration
        || nid == k.constructor_declaration
        || nid == k.compact_constructor_declaration
    {
        return lower_function_decl(arena, node, source);
    }

    if nid == k.field_declaration
        || nid == k.constant_declaration
        || nid == k.annotation_type_element_declaration
        || nid == k.enum_constant
    {
        return lower_member_decl(arena, node, source);
    }

    if nid == k.local_variable_declaration {
        return lower_local_var_decl(arena, node, source);
    }

    if nid == k.annotation || nid == k.marker_annotation {
        return lower_annotation(arena, node, source);
    }

    if nid == k.formal_parameter || nid == k.receiver_parameter || nid == k.spread_parameter {
        return lower_parameter(arena, node, source);
    }

    if nid == k.block || nid == k.constructor_body || nid == k.switch_block {
        return lower_block(arena, node, source);
    }

    if nid == k.if_statement {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("consequence")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|e| convert_node(arena, e, source));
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
            .or_else(|| node.child_by_field_name("value"))
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source));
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
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.switch_block))
            .map(|b| convert_node(arena, b, source));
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
            .map(|b| convert_node(arena, b, source));
        let mut catches = Vec::new();
        let mut finally_block = None;
        let mut resources = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.catch_clause {
                    catches.push(convert_node(arena, c, source));
                } else if cid == k.finally_clause {
                    finally_block = first_child_of_kind_id(c, k.block)
                        .map(|b| convert_node(arena, b, source));
                } else if c.is_named() && cid != k.block && !is_comment(c, k) {
                    resources.push(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let catch_range = arena.push_children(&catches);
        let extra = arena.push_children(&resources);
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
                children: extra,
            },
        );
    }

    if nid == k.catch_clause {
        let param = first_child_of_kind_id(node, k.catch_formal_parameter);
        let exception_type = param
            .and_then(|p| {
                first_child_of_kind_id(p, k.catch_type).or_else(|| p.child_by_field_name("type"))
            })
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let binding = param
            .and_then(|p| p.child_by_field_name("name"))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source));
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding,
                body,
            },
        );
    }

    if nid == k.synchronized_statement {
        let cond = node
            .child_by_field_name("value")
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Lock,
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

    if nid == k.throw_statement || nid == k.break_statement || nid == k.continue_statement {
        let cf_kind = if nid == k.throw_statement {
            ControlFlowKind::Throw
        } else {
            ControlFlowKind::Branch
        };
        let children = convert_named_children(arena, node, source);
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

    if nid == k.return_statement || nid == k.yield_statement {
        let expr = first_named_non_comment(node, k).map(|c| convert_node(arena, c, source));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if nid == k.expression_statement {
        if let Some(expr) = first_named_non_comment(node, k) {
            return convert_node(arena, expr, source);
        }
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Expression,
                is_async: false,
                condition: None,
                body: None,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.method_invocation
        || nid == k.object_creation_expression
        || nid == k.explicit_constructor_invocation
    {
        return lower_call_expr(arena, node, source);
    }

    if nid == k.lambda_expression {
        let mut params = Vec::new();
        if let Some(p) = node.child_by_field_name("parameters") {
            if p.kind_id() == k.formal_parameters {
                lower_formal_parameters(arena, p, source, &mut params);
            } else {
                params.push(convert_node(arena, p, source));
            }
        }
        let parameters = arena.push_children(&params);
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source));
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters,
                body,
            },
        );
    }

    if nid == k.ternary_expression {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let consequence = node
            .child_by_field_name("consequence")
            .map(|c| convert_node(arena, c, source));
        let alternative = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition,
                consequence,
                alternative,
            },
        );
    }

    if nid == k.binary_expression {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.unary_expression {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let operand = node
            .child_by_field_name("operand")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(span, NodePayload::UnaryExpression { operator, operand });
    }

    if nid == k.assignment_expression {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.field_access {
        let object = node
            .child_by_field_name("object")
            .map(|c| convert_node(arena, c, source));
        let member = node
            .child_by_field_name("field")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::MemberAccessExpression { object, member },
        );
    }

    if nid == k.array_access {
        let object = node
            .child_by_field_name("array")
            .map(|c| convert_node(arena, c, source));
        let index = node
            .child_by_field_name("index")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(span, NodePayload::IndexExpression { object, index });
    }

    if nid == k.cast_expression {
        let target_type = node
            .child_by_field_name("type")
            .map(|t| alloc_type_ref(arena, t));
        let expression = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        return arena.alloc(
            span,
            NodePayload::TypeCastExpression {
                expression,
                target_type,
            },
        );
    }

    if nid == k.parenthesized_expression {
        let expression = first_named_non_comment(node, k).map(|c| convert_node(arena, c, source));
        return arena.alloc(span, NodePayload::ParenthesizedExpression { expression });
    }

    if nid == k.array_initializer || nid == k.element_value_array_initializer {
        let elements = convert_named_children(arena, node, source);
        return arena.alloc(
            span,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Array,
                elements,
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
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: lit_kind,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.identifier || nid == k.this_kw || nid == k.super_kw {
        let role = if nid == k.this_kw {
            IdentifierRole::SelfRef
        } else if nid == k.super_kw {
            IdentifierRole::SuperRef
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

    let items = convert_named_children(arena, node, source);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn lower_type_decl(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);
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

    let mut anns = Vec::new();
    let modifiers = extract_java_modifiers_and_annotations(arena, node, source, &mut anns);
    let annotations = arena.push_children(&anns);

    let mut bases = Vec::new();
    if let Some(sc) = node
        .child_by_field_name("superclass")
        .or_else(|| first_child_of_kind_id(node, k.superclass))
    {
        collect_base_types(arena, sc, false, &mut bases);
    }
    if let Some(ei) = first_child_of_kind_id(node, k.extends_interfaces) {
        collect_base_types(arena, ei, true, &mut bases);
    }
    if let Some(si) = node
        .child_by_field_name("interfaces")
        .or_else(|| first_child_of_kind_id(node, k.super_interfaces))
    {
        collect_base_types(arena, si, true, &mut bases);
    }
    let base_types = arena.push_children(&bases);

    let mut members = Vec::new();
    if nid == k.record_declaration
        && let Some(params) = node
            .child_by_field_name("parameters")
            .or_else(|| first_child_of_kind_id(node, k.formal_parameters))
    {
        lower_formal_parameters(arena, params, source, &mut members);
    }
    if let Some(body) = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.class_body))
        .or_else(|| first_child_of_kind_id(node, k.interface_body))
        .or_else(|| first_child_of_kind_id(node, k.enum_body))
    {
        collect_body_members(arena, body, source, &mut members);
    }
    let member_range = arena.push_children(&members);

    arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind,
            name,
            modifiers,
            annotations,
            base_types,
            members: member_range,
        },
    )
}

fn collect_body_members(
    arena: &mut UastArena,
    body: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = body.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() && !is_comment(c, k) {
            if c.kind_id() == k.enum_body_declarations {
                collect_body_members(arena, c, source, out);
            } else if c.kind_id() == k.enum_constant {
                out.push(convert_node(arena, c, source));
                if let Some(cb) = first_child_of_kind_id(c, k.class_body) {
                    collect_body_members(arena, cb, source, out);
                }
            } else {
                out.push(convert_node(arena, c, source));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_function_decl(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);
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

    let mut anns = Vec::new();
    let modifiers = extract_java_modifiers_and_annotations(arena, node, source, &mut anns);
    let annotations = arena.push_children(&anns);

    let mut params = Vec::new();
    if let Some(fp) = node
        .child_by_field_name("parameters")
        .or_else(|| first_child_of_kind_id(node, k.formal_parameters))
    {
        lower_formal_parameters(arena, fp, source, &mut params);
    }
    let parameters = arena.push_children(&params);

    let return_type = node
        .child_by_field_name("type")
        .map(|t| alloc_type_ref(arena, t));

    let body = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.block))
        .or_else(|| first_child_of_kind_id(node, k.constructor_body))
        .map(|b| convert_node(arena, b, source));

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers,
            annotations,
            parameters,
            return_type,
            body,
        },
    )
}

fn lower_member_decl(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);
    let mut anns = Vec::new();
    let mut modifiers = extract_java_modifiers_and_annotations(arena, node, source, &mut anns);
    let annotations = arena.push_children(&anns);

    let kind = if nid == k.enum_constant {
        MemberSyntaxKind::EnumMember
    } else if nid == k.constant_declaration
        || (modifiers.contains(SyntaxModifiers::STATIC)
            && modifiers.contains(SyntaxModifiers::READONLY))
    {
        modifiers.insert(SyntaxModifiers::CONST);
        MemberSyntaxKind::Constant
    } else {
        MemberSyntaxKind::Field
    };

    let type_ref = node
        .child_by_field_name("type")
        .map(|t| alloc_type_ref(arena, t));

    let mut declarators = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.variable_declarator {
                declarators.push(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    if declarators.len() == 1 {
        let vd = declarators[0];
        let name = vd
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let initializer = vd
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers,
                type_ref,
                initializer,
                annotations,
            },
        );
    }

    if declarators.len() > 1 {
        let mut vars = Vec::with_capacity(declarators.len());
        for vd in declarators {
            let vname = vd
                .child_by_field_name("name")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let vinit = vd
                .child_by_field_name("value")
                .map(|v| convert_node(arena, v, source));
            vars.push(arena.alloc(
                ts_node_span(vd),
                NodePayload::VariableDeclaration {
                    name: vname,
                    modifiers,
                    is_global: false,
                    type_ref,
                    initializer: vinit,
                },
            ));
        }
        let items = arena.push_children(&vars);
        let init_list = arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::Declarations,
                items,
            },
        );
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name: SourceSlice::EMPTY,
                modifiers,
                type_ref,
                initializer: Some(init_list),
                annotations,
            },
        );
    }

    let name = node
        .child_by_field_name("name")
        .or_else(|| first_java_ident_child(node, k))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let initializer = node
        .child_by_field_name("value")
        .map(|v| convert_node(arena, v, source));
    arena.alloc(
        span,
        NodePayload::MemberDeclaration {
            kind,
            name,
            modifiers,
            type_ref,
            initializer,
            annotations,
        },
    )
}

fn lower_local_var_decl(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let mut anns = Vec::new();
    let mut modifiers = extract_java_modifiers_and_annotations(arena, node, source, &mut anns);
    if modifiers.contains(SyntaxModifiers::READONLY) {
        modifiers.insert(SyntaxModifiers::CONST);
    }
    let type_ref = node
        .child_by_field_name("type")
        .map(|t| alloc_type_ref(arena, t));

    if let Some(vd) = first_child_of_kind_id(node, k.variable_declarator) {
        let name = vd
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let initializer = vd
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        return arena.alloc(
            ts_node_span(vd),
            NodePayload::VariableDeclaration {
                name,
                modifiers,
                is_global: false,
                type_ref,
                initializer,
            },
        );
    }
    arena.alloc(
        span,
        NodePayload::VariableDeclaration {
            name: SourceSlice::EMPTY,
            modifiers,
            is_global: false,
            type_ref,
            initializer: None,
        },
    )
}

fn lower_block(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_comment(c, k) {
                has_comment = true;
            } else if c.is_named() {
                stmts.push(convert_node(arena, c, source));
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

fn lower_call_expr(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);
    let call_kind = if nid == k.method_invocation {
        CallSyntaxKind::Method
    } else if nid == k.explicit_constructor_invocation {
        let txt = node_text_trimmed(node, source);
        if txt.starts_with("super") {
            CallSyntaxKind::SuperConstructor
        } else {
            CallSyntaxKind::ThisConstructor
        }
    } else {
        CallSyntaxKind::Constructor
    };

    let obj_node = node.child_by_field_name("object");
    let receiver = obj_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let callee = obj_node.map(|o| convert_node(arena, o, source));
    let method = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("type"))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut args = Vec::new();
    if let Some(arg_list) = node
        .child_by_field_name("arguments")
        .or_else(|| first_child_of_kind_id(node, k.argument_list))
    {
        lower_argument_list(arena, arg_list, source, &mut args);
    }
    if nid == k.object_creation_expression
        && let Some(body) = first_child_of_kind_id(node, k.class_body)
    {
        args.push(convert_node(arena, body, source));
    }
    let arguments = arena.push_children(&args);

    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: call_kind,
            semantics: CallValueSemantics::None,
            callee,
            receiver,
            method,
            arguments,
        },
    )
}

fn convert_named_children(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeRange {
    let k = kinds();
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_comment(c, k) {
                kids.push(convert_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    arena.push_children(&kids)
}

fn first_named_non_comment<'a>(node: Node<'a>, k: &JavaKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_comment(c, k) {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_errors_populated_only_on_malformed_java() {
        let valid = "class Ok { int m() { return 42; } }\n";
        let (valid_arena, _) = parse_java_to_uast(valid).expect("parse valid Java");
        assert!(
            valid_arena.syntax_errors.is_empty(),
            "expected no syntax errors on valid Java, got {:?}",
            valid_arena.syntax_errors
        );

        let broken = "class Broken { void m( { int x = ; } }\n";
        let (broken_arena, _) = parse_java_to_uast(broken).expect("parse broken Java");
        assert!(
            !broken_arena.syntax_errors.is_empty(),
            "expected syntax errors on malformed Java"
        );
    }

    #[test]
    fn enum_constant_body_methods_are_collected() {
        let src = concat!(
            "enum Policy {\n",
            "    UPPER {\n",
            "        @Override String apply(String s) { return helper(s); }\n",
            "    };\n",
            "    static String helper(String s) { return s; }\n",
            "    abstract String apply(String s);\n",
            "}\n",
        );
        let (arena, _) = parse_java_to_uast(src).expect("parse Java enum with constant body");
        assert!(arena.syntax_errors.is_empty());
        let apply_count = arena
            .nodes
            .iter()
            .filter(|n| matches!(
                n.payload,
                NodePayload::FunctionDeclaration { name, .. } if name.as_trimmed(src) == "apply"
            ))
            .count();
        assert_eq!(apply_count, 2, "must collect both enum-constant body apply() and abstract apply()");
    }
}
