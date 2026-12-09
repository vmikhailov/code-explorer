//! Tree-sitter PHP (`tree-sitter-php`) CST -> [`UastArena`] single-pass lowering.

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

use super::kinds::{PhpKinds, kinds};

static PHP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_php::LANGUAGE_PHP.into());

pub(crate) fn parse_php_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&PHP_LANGUAGE, source, "php")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let cid = c.kind_id();
                if cid != k.php_tag && cid != k.text && cid != k.comment {
                    convert_item_into(arena, c, source, &mut kids);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let children = arena.push_children(&kids);
    let doc = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    doc
}

fn convert_item_into(arena: &mut UastArena, node: Node<'_>, source: &str, out: &mut Vec<NodeId>) {
    let k = kinds();
    let nid = node.kind_id();
    if nid == k.namespace_use_declaration {
        convert_use_declaration_into(arena, node, source, out);
        return;
    }
    if nid == k.property_declaration {
        convert_property_declaration_into(arena, node, source, out);
        return;
    }
    if nid == k.const_declaration {
        convert_const_declaration_into(arena, node, source, out);
        return;
    }
    out.push(convert_node(arena, node, source));
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.expression_statement
        && let Some(expr) = node.named_child(0)
    {
        return convert_node(arena, expr, source);
    }

    if nid == k.namespace_definition {
        return convert_namespace(arena, node, source, k);
    }

    if nid == k.namespace_use_declaration {
        let mut items = Vec::new();
        convert_use_declaration_into(arena, node, source, &mut items);
        if items.len() == 1 {
            return items[0];
        }
        let range = arena.push_children(&items);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::Imports,
                items: range,
            },
        );
    }

    if nid == k.include_expression
        || nid == k.include_once_expression
        || nid == k.require_expression
        || nid == k.require_once_expression
    {
        return convert_include(arena, node, source, k);
    }

    if nid == k.class_declaration
        || nid == k.interface_declaration
        || nid == k.trait_declaration
        || nid == k.enum_declaration
    {
        return convert_type_decl(arena, node, source, k);
    }

    if nid == k.method_declaration || nid == k.function_definition {
        return convert_function_decl(arena, node, source, k);
    }

    if nid == k.property_declaration {
        let mut items = Vec::new();
        convert_property_declaration_into(arena, node, source, &mut items);
        if items.len() == 1 {
            return items[0];
        }
        let range = arena.push_children(&items);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::Declarations,
                items: range,
            },
        );
    }

    if nid == k.const_declaration {
        let mut items = Vec::new();
        convert_const_declaration_into(arena, node, source, &mut items);
        if items.len() == 1 {
            return items[0];
        }
        let range = arena.push_children(&items);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::Declarations,
                items: range,
            },
        );
    }

    if nid == k.enum_case {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.name))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let init = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        let anns = collect_php_annotations(arena, node, source, k);
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::EnumMember,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: None,
                initializer: init,
                annotations: anns,
            },
        );
    }

    if nid == k.compound_statement || nid == k.switch_block || nid == k.colon_block {
        return convert_block(arena, node, source, k);
    }

    if nid == k.if_statement {
        return convert_if(arena, node, source, k);
    }

    if nid == k.else_if_clause {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
            .map(|b| convert_node(arena, b, source));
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

    if nid == k.else_clause
        && let Some(body) = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
    {
        return convert_node(arena, body, source);
    }

    if nid == k.for_statement
        || nid == k.foreach_statement
        || nid == k.while_statement
        || nid == k.do_statement
    {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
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

    if nid == k.switch_statement || nid == k.match_expression {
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

    if nid == k.try_statement {
        return convert_try(arena, node, source, k);
    }

    if nid == k.catch_clause {
        let exception_type = node
            .child_by_field_name("type")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let binding = node
            .child_by_field_name("name")
            .map(|n| strip_leading_dollar_slice(n, source))
            .unwrap_or(SourceSlice::EMPTY);
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.compound_statement))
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

    if nid == k.return_statement {
        let expr = node.named_child(0).map(|c| convert_node(arena, c, source));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if nid == k.throw_expression {
        let expr = node.named_child(0).map(|c| convert_node(arena, c, source));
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

    if nid == k.function_call_expression
        || nid == k.member_call_expression
        || nid == k.nullsafe_member_call_expression
        || nid == k.scoped_call_expression
        || nid == k.object_creation_expression
    {
        return convert_call(arena, node, source, k);
    }

    if nid == k.anonymous_function || nid == k.arrow_function {
        let params = convert_parameters(arena, node, source, k);
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source));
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

    if nid == k.assignment_expression
        || nid == k.augmented_assignment_expression
        || nid == k.reference_assignment_expression
    {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or_else(|| arena.intern_str("="));
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator: op,
                left,
                right,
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
            .map(|c| convert_node(arena, c, source));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.unary_op_expression {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let operand = node
            .child_by_field_name("argument")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op,
                operand,
            },
        );
    }

    if nid == k.conditional_expression {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let cons = node
            .child_by_field_name("body")
            .map(|c| convert_node(arena, c, source));
        let alt = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition: cond,
                consequence: cons,
                alternative: alt,
            },
        );
    }

    if nid == k.cast_expression {
        let target_type = node
            .child_by_field_name("type")
            .map(|t| convert_type_ref(arena, t, source, k));
        let expr = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        return arena.alloc(
            span,
            NodePayload::TypeCastExpression {
                expression: expr,
                target_type,
            },
        );
    }

    if nid == k.member_access_expression
        || nid == k.nullsafe_member_access_expression
        || nid == k.scoped_property_access_expression
    {
        let obj = node
            .child_by_field_name("object")
            .or_else(|| node.child_by_field_name("scope"))
            .map(|o| convert_node(arena, o, source));
        let member = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::MemberAccessExpression {
                object: obj,
                member,
            },
        );
    }

    if nid == k.subscript_expression {
        let obj = node.named_child(0).map(|o| convert_node(arena, o, source));
        let idx = node.named_child(1).map(|i| convert_node(arena, i, source));
        return arena.alloc(
            span,
            NodePayload::IndexExpression {
                object: obj,
                index: idx,
            },
        );
    }

    if nid == k.array_creation_expression {
        let mut elems = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    elems.push(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let elements = arena.push_children(&elems);
        return arena.alloc(
            span,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Array,
                elements,
            },
        );
    }

    if nid == k.array_element_initializer {
        let count = node.named_child_count();
        if count >= 2 {
            let key = node
                .named_child(0)
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let value = node.named_child(1).map(|v| convert_node(arena, v, source));
            return arena.alloc(span, NodePayload::KeyValueExpression { key, value });
        } else if let Some(val) = node.named_child(0) {
            return convert_node(arena, val, source);
        }
    }

    if nid == k.parenthesized_expression {
        let expr = node.named_child(0).map(|e| convert_node(arena, e, source));
        return arena.alloc(
            span,
            NodePayload::ParenthesizedExpression { expression: expr },
        );
    }

    if nid == k.string || nid == k.encapsed_string {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.heredoc || nid == k.nowdoc {
        let val = first_child_of_kind_id(node, k.heredoc_body)
            .or_else(|| first_child_of_kind_id(node, k.nowdoc_body))
            .map(ts_node_slice)
            .unwrap_or_else(|| ts_node_slice(node));
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::RawString,
                value: val,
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

    if nid == k.boolean {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Boolean,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.null {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Null,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.variable_name {
        let name = strip_leading_dollar_slice(node, source);
        let role = if node_text_trimmed(node, source) == "$this" {
            IdentifierRole::SelfRef
        } else {
            IdentifierRole::Symbol
        };
        return arena.alloc(span, NodePayload::IdentifierExpression { name, role });
    }

    if nid == k.name || nid == k.qualified_name {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    // Generic fallback container
    let mut items = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                convert_item_into(arena, c, source, &mut items);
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

fn convert_namespace(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PhpKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.namespace_name))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let body = node.child_by_field_name("body");
    let is_file_scoped = body.is_none();
    let mut kids = Vec::new();
    if let Some(b) = body {
        let mut cursor = b.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    convert_item_into(arena, c, source, &mut kids);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let children = arena.push_children(&kids);
    arena.alloc(
        span,
        NodePayload::NamespaceDeclaration {
            name,
            modifiers: SyntaxModifiers::PUBLIC,
            is_file_scoped,
            children,
        },
    )
}

fn convert_use_declaration_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let prefix = first_child_of_kind_id(node, k.namespace_name)
        .map(|n| node_text_trimmed(n, source).trim_start_matches('\\'))
        .unwrap_or("");

    let mut found = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.namespace_use_clause {
                found = true;
                emit_use_clause(arena, c, prefix, source, out);
            } else if cid == k.namespace_use_group {
                let mut gc = c.walk();
                if gc.goto_first_child() {
                    loop {
                        let g = gc.node();
                        if g.kind_id() == k.namespace_use_clause {
                            found = true;
                            emit_use_clause(arena, g, prefix, source, out);
                        }
                        if !gc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    if !found && !prefix.is_empty() {
        let src_slice = arena.intern_str(prefix);
        out.push(arena.alloc(
            ts_node_span(node),
            NodePayload::ImportDeclaration {
                source: src_slice,
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
    }
}

fn emit_use_clause(
    arena: &mut UastArena,
    clause: Node<'_>,
    prefix: &str,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let raw = node_text_trimmed(clause, source);
    let target = raw
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_start_matches('\\');
    if target.is_empty() {
        return;
    }
    let src_slice = if prefix.is_empty() {
        let off = subslice_offset(source, target);
        SourceSlice::new(off, off + target.len())
    } else {
        arena.intern_str(&format!("{prefix}\\{target}"))
    };
    let alias = clause
        .child_by_field_name("alias")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    out.push(arena.alloc(
        ts_node_span(clause),
        NodePayload::ImportDeclaration {
            source: src_slice,
            alias,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    ));
}

fn convert_include(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PhpKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let mut target = SourceSlice::EMPTY;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.string || cid == k.encapsed_string {
                let raw = node_text_trimmed(c, source);
                let unq = raw.trim_matches(|ch| ch == '\'' || ch == '"');
                if !unq.is_empty() {
                    let off = subslice_offset(source, unq);
                    target = SourceSlice::new(off, off + unq.len());
                }
                break;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    arena.alloc(
        span,
        NodePayload::ImportDeclaration {
            source: target,
            alias: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    )
}

fn convert_type_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PhpKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let nid = node.kind_id();
    let kind = if nid == k.interface_declaration {
        TypeSyntaxKind::Interface
    } else if nid == k.trait_declaration {
        TypeSyntaxKind::Trait
    } else if nid == k.enum_declaration {
        TypeSyntaxKind::Enum
    } else {
        TypeSyntaxKind::Class
    };

    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.name))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mods = extract_php_modifiers(node, source, k, SyntaxModifiers::PUBLIC);
    let annotations = collect_php_annotations(arena, node, source, k);

    let mut bases = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.base_clause || cid == k.class_interface_clause {
                let is_iface = cid == k.class_interface_clause;
                collect_base_types(arena, c, is_iface, source, k, &mut bases);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let base_types = arena.push_children(&bases);

    let mut member_ids = Vec::new();
    if let Some(body) = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.declaration_list))
        .or_else(|| first_child_of_kind_id(node, k.enum_declaration_list))
    {
        let mut bc = body.walk();
        if bc.goto_first_child() {
            loop {
                let c = bc.node();
                if c.is_named() && c.kind_id() != k.comment {
                    convert_item_into(arena, c, source, &mut member_ids);
                }
                if !bc.goto_next_sibling() {
                    break;
                }
            }
        }
    }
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

fn collect_base_types(
    arena: &mut UastArena,
    clause: Node<'_>,
    is_interface: bool,
    source: &str,
    k: &PhpKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = clause.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && (c.kind_id() == k.name || c.kind_id() == k.qualified_name) {
                let raw = node_text_trimmed(c, source).trim_start_matches('\\');
                if !raw.is_empty() {
                    let off = subslice_offset(source, raw);
                    let tr = arena.alloc(
                        ts_node_span(c),
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: SourceSlice::new(off, off + raw.len()),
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
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn convert_function_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PhpKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.name));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_str = name_node.map(|n| node_text_trimmed(n, source)).unwrap_or("");
    let kind = if name_str == "__construct" {
        FunctionSyntaxKind::Constructor
    } else if node.kind_id() == k.method_declaration {
        FunctionSyntaxKind::Method
    } else {
        FunctionSyntaxKind::Function
    };
    let mods = extract_php_modifiers(node, source, k, SyntaxModifiers::PUBLIC);
    let annotations = collect_php_annotations(arena, node, source, k);
    let parameters = convert_parameters(arena, node, source, k);
    let return_type = node
        .child_by_field_name("return_type")
        .map(|rt| convert_type_ref(arena, rt, source, k));
    let body = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.compound_statement))
        .map(|b| convert_node(arena, b, source));

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations,
            parameters,
            return_type,
            body,
        },
    )
}

fn convert_parameters(
    arena: &mut UastArena,
    fn_node: Node<'_>,
    source: &str,
    k: &PhpKinds,
) -> NodeRange {
    let Some(params_node) = fn_node
        .child_by_field_name("parameters")
        .or_else(|| first_child_of_kind_id(fn_node, k.formal_parameters))
    else {
        return NodeRange::EMPTY;
    };
    let mut out = Vec::new();
    let mut cursor = params_node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.simple_parameter
                || cid == k.variadic_parameter
                || cid == k.property_promotion_parameter
            {
                let name = c
                    .child_by_field_name("name")
                    .or_else(|| first_child_of_kind_id(c, k.variable_name))
                    .map(|n| strip_leading_dollar_slice(n, source))
                    .unwrap_or(SourceSlice::EMPTY);
                let passing_mode = if cid == k.variadic_parameter {
                    ParameterPassingMode::VariadicArgs
                } else if c.child_by_field_name("reference_modifier").is_some()
                    || first_child_of_kind_id(c, k.reference_modifier).is_some()
                {
                    ParameterPassingMode::Ref
                } else {
                    ParameterPassingMode::Value
                };
                let type_ref = c
                    .child_by_field_name("type")
                    .map(|t| convert_type_ref(arena, t, source, k));
                let default_value = c
                    .child_by_field_name("default_value")
                    .map(|d| convert_node(arena, d, source));
                let mods = extract_php_modifiers(c, source, k, SyntaxModifiers::NONE);
                let anns = collect_php_annotations(arena, c, source, k);
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name,
                        modifiers: mods,
                        passing_mode,
                        type_ref,
                        default_value,
                        pattern: None,
                        annotations: anns,
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    arena.push_children(&out)
}

fn convert_property_declaration_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mods = extract_php_modifiers(node, source, k, SyntaxModifiers::PUBLIC);
    let type_node = node.child_by_field_name("type");
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.property_element {
                let name = c
                    .child_by_field_name("name")
                    .or_else(|| first_child_of_kind_id(c, k.variable_name))
                    .map(|n| strip_leading_dollar_slice(n, source))
                    .unwrap_or(SourceSlice::EMPTY);
                let init = c
                    .child_by_field_name("default_value")
                    .map(|d| convert_node(arena, d, source));
                let type_ref = type_node.map(|t| convert_type_ref(arena, t, source, k));
                let anns = collect_php_annotations(arena, node, source, k);
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name,
                        modifiers: mods,
                        type_ref,
                        initializer: init,
                        annotations: anns,
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn convert_const_declaration_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut mods = extract_php_modifiers(node, source, k, SyntaxModifiers::PUBLIC);
    mods.insert(SyntaxModifiers::CONST);
    let type_node = node.child_by_field_name("type");
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.const_element {
                let name = first_child_of_kind_id(c, k.name)
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let init = c.named_child(1).map(|v| convert_node(arena, v, source));
                let type_ref = type_node.map(|t| convert_type_ref(arena, t, source, k));
                let anns = collect_php_annotations(arena, node, source, k);
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Constant,
                        name,
                        modifiers: mods,
                        type_ref,
                        initializer: init,
                        annotations: anns,
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn convert_type_ref(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PhpKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let nid = node.kind_id();
    let kind = if nid == k.optional_type {
        TypeRefKind::Nullable
    } else if nid == k.union_type {
        TypeRefKind::Union
    } else if nid == k.primitive_type {
        TypeRefKind::Predefined
    } else {
        TypeRefKind::Named
    };
    let raw = node_text_trimmed(node, source).trim_start_matches(['?', '\\']);
    let name = if raw.is_empty() {
        SourceSlice::EMPTY
    } else {
        let off = subslice_offset(source, raw);
        SourceSlice::new(off, off + raw.len())
    };
    arena.alloc(
        span,
        NodePayload::TypeReference {
            kind,
            name,
            type_args: NodeRange::EMPTY,
        },
    )
}

fn convert_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &PhpKinds) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.comment {
                has_comment = true;
            } else if c.is_named() {
                convert_item_into(arena, c, source, &mut stmts);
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

fn convert_if(arena: &mut UastArena, node: Node<'_>, source: &str, k: &PhpKinds) -> NodeId {
    let span = ts_node_span(node);
    let cond = node
        .child_by_field_name("condition")
        .map(|c| convert_node(arena, c, source));
    let body = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.compound_statement))
        .map(|b| convert_node(arena, b, source));
    let mut alts = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.else_if_clause || cid == k.else_clause {
                alts.push(convert_node(arena, c, source));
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
    arena.alloc(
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
    )
}

fn convert_try(arena: &mut UastArena, node: Node<'_>, source: &str, k: &PhpKinds) -> NodeId {
    let span = ts_node_span(node);
    let body = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.compound_statement))
        .map(|b| convert_node(arena, b, source));
    let mut catches = Vec::new();
    let mut finally_block = None;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.catch_clause {
                catches.push(convert_node(arena, c, source));
            } else if cid == k.finally_clause {
                finally_block = c
                    .child_by_field_name("body")
                    .or_else(|| first_child_of_kind_id(c, k.compound_statement))
                    .map(|b| convert_node(arena, b, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let catch_range = arena.push_children(&catches);
    arena.alloc(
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
    )
}

fn convert_call(arena: &mut UastArena, node: Node<'_>, source: &str, k: &PhpKinds) -> NodeId {
    let span = ts_node_span(node);
    let nid = node.kind_id();
    let (kind, receiver, method, callee_node) = if nid == k.object_creation_expression {
        let cls = first_child_of_kind_id(node, k.qualified_name)
            .or_else(|| first_child_of_kind_id(node, k.name))
            .or_else(|| node.named_child(0));
        (
            CallSyntaxKind::Constructor,
            SourceSlice::EMPTY,
            cls.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
            cls,
        )
    } else if nid == k.scoped_call_expression {
        let scope = node.child_by_field_name("scope");
        (
            CallSyntaxKind::Method,
            scope.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
            node.child_by_field_name("name")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY),
            scope,
        )
    } else if nid == k.member_call_expression || nid == k.nullsafe_member_call_expression {
        let obj = node.child_by_field_name("object");
        (
            CallSyntaxKind::Method,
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
            CallSyntaxKind::Function,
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
        collect_arguments(arena, arg_list, source, k, &mut args);
    }
    let arg_range = arena.push_children(&args);
    let callee_id = callee_node.map(|ce| convert_node(arena, ce, source));

    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind,
            semantics: CallValueSemantics::None,
            callee: callee_id,
            receiver,
            method,
            arguments: arg_range,
        },
    )
}

fn collect_arguments(
    arena: &mut UastArena,
    arg_list: Node<'_>,
    source: &str,
    k: &PhpKinds,
    out: &mut Vec<NodeId>,
) {
    let mut ac = arg_list.walk();
    if ac.goto_first_child() {
        loop {
            let c = ac.node();
            if c.kind_id() == k.argument {
                let arg_name = c
                    .child_by_field_name("name")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let val_node = c
                    .named_child(c.named_child_count().saturating_sub(1))
                    .unwrap_or(c);
                let expr = if val_node.id() == c.id() {
                    None
                } else {
                    Some(convert_node(arena, val_node, source))
                };
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: arg_name,
                        expression: expr,
                    },
                ));
            } else if c.is_named() {
                let expr = convert_node(arena, c, source);
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(expr),
                    },
                ));
            }
            if !ac.goto_next_sibling() {
                break;
            }
        }
    }
}

fn collect_php_annotations(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PhpKinds,
) -> NodeRange {
    let mut anns = Vec::new();

    // 1. PHP 8 attributes (`#[Route('/users', methods: ['GET'])]`)
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.attribute_list {
                collect_attribute_list(arena, c, source, k, &mut anns);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    // 2. Preceding PHPDoc docblock (`/** @Route("/users") @ORM\Entity @ORM\Table(name="users") */`)
    if let Some(prev) = node.prev_sibling()
        && prev.kind_id() == k.comment
    {
        extract_phpdoc_annotations(arena, prev, source, &mut anns);
    }

    arena.push_children(&anns)
}

fn collect_attribute_list(
    arena: &mut UastArena,
    list: Node<'_>,
    source: &str,
    k: &PhpKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = list.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.attribute_group {
                collect_attribute_list(arena, c, source, k, out);
            } else if cid == k.attribute {
                let name = first_child_of_kind_id(c, k.qualified_name)
                    .or_else(|| first_child_of_kind_id(c, k.name))
                    .map(|n| {
                        let raw = node_text_trimmed(n, source).trim_start_matches('\\');
                        let off = subslice_offset(source, raw);
                        SourceSlice::new(off, off + raw.len())
                    })
                    .unwrap_or(SourceSlice::EMPTY);
                let mut args = Vec::new();
                if let Some(params) = c
                    .child_by_field_name("parameters")
                    .or_else(|| first_child_of_kind_id(c, k.arguments))
                {
                    collect_arguments(arena, params, source, k, &mut args);
                }
                let arg_range = arena.push_children(&args);
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Annotation {
                        name,
                        arguments: arg_range,
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn extract_phpdoc_annotations(
    arena: &mut UastArena,
    comment_node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let text = node_text_trimmed(comment_node, source);
    if !text.contains('@') {
        return;
    }
    let sp = ts_node_span(comment_node);
    for line in text.lines() {
        let t = line
            .trim()
            .trim_start_matches("/**")
            .trim_end_matches("*/")
            .trim_start_matches('*')
            .trim();
        let Some(rest) = t.strip_prefix('@') else {
            continue;
        };
        let name_end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '\\')
            .unwrap_or(rest.len());
        let tag = &rest[..name_end];
        if tag.is_empty() {
            continue;
        }
        let simple = tag.rsplit('\\').next().unwrap_or(tag);
        if !matches!(
            simple,
            "Route" | "Entity" | "Table" | "IsGranted" | "Security" | "Test" | "test"
        ) {
            continue;
        }
        let tag_off = subslice_offset(source, tag);
        let name_slice = SourceSlice::new(tag_off, tag_off + tag.len());
        let tail = rest[name_end..].trim();
        let mut args = Vec::new();
        if let Some(inner) = tail
            .strip_prefix('(')
            .and_then(|s| s.rsplit_once(')').map(|(a, _)| a))
        {
            parse_docblock_args(arena, sp, source, inner, &mut args);
        }
        let arg_range = arena.push_children(&args);
        out.push(arena.alloc(
            sp,
            NodePayload::Annotation {
                name: name_slice,
                arguments: arg_range,
            },
        ));
    }
}

fn parse_docblock_args(
    arena: &mut UastArena,
    sp: TextSpan,
    source: &str,
    inner: &str,
    out: &mut Vec<NodeId>,
) {
    for part in split_top_level_commas(inner) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let (arg_name, val_str) = if let Some((k, v)) = p.split_once('=') {
            let kt = k.trim();
            if !kt.is_empty() && kt.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                let k_off = subslice_offset(source, kt);
                (SourceSlice::new(k_off, k_off + kt.len()), v.trim())
            } else {
                (SourceSlice::EMPTY, p)
            }
        } else {
            (SourceSlice::EMPTY, p)
        };
        let v_off = subslice_offset(source, val_str);
        let val_slice = SourceSlice::new(v_off, v_off + val_str.len());
        let lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: val_slice,
            },
        );
        out.push(arena.alloc(
            sp,
            NodePayload::Argument {
                name: arg_name,
                expression: Some(lit),
            },
        ));
    }
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => in_quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&s[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start <= s.len() {
        parts.push(&s[start..]);
    }
    parts
}

fn extract_php_modifiers(
    node: Node<'_>,
    source: &str,
    k: &PhpKinds,
    default_vis: SyntaxModifiers,
) -> SyntaxModifiers {
    let mut mods = SyntaxModifiers::NONE;
    let mut has_vis = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.visibility_modifier {
                has_vis = true;
                match node_text_trimmed(c, source) {
                    "public" => mods.insert(SyntaxModifiers::PUBLIC),
                    "protected" => mods.insert(SyntaxModifiers::PROTECTED),
                    "private" => mods.insert(SyntaxModifiers::PRIVATE),
                    _ => {}
                }
            } else if cid == k.static_modifier {
                mods.insert(SyntaxModifiers::STATIC);
            } else if cid == k.abstract_modifier {
                mods.insert(SyntaxModifiers::ABSTRACT);
            } else if cid == k.final_modifier {
                mods.insert(SyntaxModifiers::SEALED);
            } else if cid == k.readonly_modifier {
                mods.insert(SyntaxModifiers::READONLY);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    if !has_vis {
        mods.insert(default_vis);
    }
    mods
}

fn strip_leading_dollar_slice(node: Node<'_>, source: &str) -> SourceSlice {
    let start = node.start_byte();
    let end = node.end_byte();
    if source.as_bytes().get(start) == Some(&b'$') && start < end {
        SourceSlice::new(start + 1, end)
    } else {
        SourceSlice::new(start, end)
    }
}
