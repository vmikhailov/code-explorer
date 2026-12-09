//! Tree-sitter F# (`arborium-fsharp`) CST -> [`UastArena`] lowering pass.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, node_text_trimmed, parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind,
    UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::kinds;

static FSHARP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_fsharp::language().into());

pub(crate) fn parse_fsharp_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&FSHARP_LANGUAGE, source, "fsharp")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_node(arena, c, source));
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

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.namespace || nid == k.named_module || nid == k.module_defn {
        let name = first_child_of_kind_id(node, k.long_identifier)
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                is_file_scoped: nid == k.namespace || nid == k.named_module,
                children,
            },
        );
    }

    if nid == k.import_decl {
        let target = first_child_of_kind_id(node, k.long_identifier)
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: target,
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.type_definition {
        let (kind, name_slice) = if let Some(inner) = first_child_of_kind_id(node, k.record_type_defn) {
            (TypeSyntaxKind::Record, extract_fsharp_type_name(inner))
        } else if let Some(inner) = first_child_of_kind_id(node, k.union_type_defn) {
            (TypeSyntaxKind::Enum, extract_fsharp_type_name(inner))
        } else if let Some(inner) = first_child_of_kind_id(node, k.enum_type_defn) {
            (TypeSyntaxKind::Enum, extract_fsharp_type_name(inner))
        } else if let Some(inner) = first_child_of_kind_id(node, k.interface_type_defn) {
            (TypeSyntaxKind::Interface, extract_fsharp_type_name(inner))
        } else if let Some(inner) = first_child_of_kind_id(node, k.type_abbrev_defn) {
            (TypeSyntaxKind::TypeAlias, extract_fsharp_type_name(inner))
        } else {
            (TypeSyntaxKind::Class, extract_fsharp_type_name(node))
        };
        let mut bases = Vec::new();
        let mut members = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    if c.kind_id() == k.class_inherits_decl
                        || c.kind_id() == k.interface_implementation
                    {
                        if let Some(id_node) = first_child_of_kind_id(c, k.long_identifier)
                            .or_else(|| first_child_of_kind_id(c, k.identifier))
                        {
                            let tr = arena.alloc(
                                ts_node_span(id_node),
                                NodePayload::TypeReference {
                                    kind: TypeRefKind::Named,
                                    name: ts_node_slice(id_node),
                                    type_args: NodeRange::EMPTY,
                                },
                            );
                            bases.push(arena.alloc(
                                ts_node_span(c),
                                NodePayload::BaseTypeClause {
                                    type_ref: tr,
                                    is_interface: c.kind_id() == k.interface_implementation,
                                },
                            ));
                        }
                    } else {
                        members.push(convert_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let base_types = arena.push_children(&bases);
        let member_range = arena.push_children(&members);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind,
                name: name_slice,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types,
                members: member_range,
            },
        );
    }

    if nid == k.function_or_value_defn || nid == k.member_defn || nid == k.method_or_prop_defn {
        let name = first_child_of_kind_id(node, k.function_declaration_left)
            .and_then(|lhs| {
                first_child_of_kind_id(lhs, k.long_identifier_or_op)
                    .or_else(|| first_child_of_kind_id(lhs, k.identifier))
            })
            .or_else(|| first_child_of_kind_id(node, k.long_identifier_or_op))
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut mods = SyntaxModifiers::PUBLIC;
        if node_text_trimmed(node, source).starts_with("let rec") {
            mods.insert(SyntaxModifiers::RECURSIVE);
        }
        let mut anns = Vec::new();
        let mut body_kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    let cid = c.kind_id();
                    if cid == k.attribute
                        || cid == k.attributes
                        || cid == k.type_attribute
                        || cid == k.type_attributes
                    {
                        collect_fsharp_attributes(arena, c, &mut anns);
                    } else {
                        body_kids.push(convert_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let annotations = arena.push_children(&anns);
        let body = if body_kids.is_empty() {
            None
        } else {
            let items = arena.push_children(&body_kids);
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
                kind: if nid == k.member_defn || nid == k.method_or_prop_defn {
                    FunctionSyntaxKind::Method
                } else {
                    FunctionSyntaxKind::Function
                },
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers: mods,
                annotations,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body,
            },
        );
    }

    if nid == k.application_expression {
        let mut kids = Vec::new();
        let mut callee_slice = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    if callee_slice.is_empty() {
                        callee_slice = ts_node_slice(c);
                    }
                    kids.push(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let arguments = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: callee_slice,
                arguments,
            },
        );
    }

    if nid == k.attribute {
        let name = first_child_of_kind_id(node, k.long_identifier)
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or_else(|| ts_node_slice(node));
        return arena.alloc(
            span,
            NodePayload::Annotation {
                name,
                arguments: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.string {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let items = arena.push_children(&kids);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn collect_fsharp_attributes(arena: &mut UastArena, node: Node<'_>, out: &mut Vec<NodeId>) {
    let k = kinds();
    if node.kind_id() == k.attribute {
        let name = first_child_of_kind_id(node, k.long_identifier)
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or_else(|| ts_node_slice(node));
        out.push(arena.alloc(
            ts_node_span(node),
            NodePayload::Annotation {
                name,
                arguments: NodeRange::EMPTY,
            },
        ));
        return;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                collect_fsharp_attributes(arena, c, out);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn extract_fsharp_type_name(node: Node<'_>) -> SourceSlice {
    let k = kinds();
    if let Some(tn) = first_child_of_kind_id(node, k.type_name) {
        return first_child_of_kind_id(tn, k.identifier)
            .or_else(|| first_child_of_kind_id(tn, k.long_identifier))
            .map(ts_node_slice)
            .unwrap_or_else(|| ts_node_slice(tn));
    }
    if let Some(id) = first_child_of_kind_id(node, k.identifier) {
        return ts_node_slice(id);
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let nested = extract_fsharp_type_name(c);
                if !nested.is_empty() {
                    return nested;
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    SourceSlice::EMPTY
}
