//! Tree-sitter VB.NET (`arborium-vb`) CST -> [`UastArena`] lowering pass.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, node_text_trimmed, parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::kinds;

static VB_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_vb::language().into());

pub(crate) fn parse_vb_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&VB_LANGUAGE, source, "vbnet")?;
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

    if nid == k.imports_statement {
        let target = first_child_of_kind_id(node, k.namespace_name)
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

    if nid == k.namespace_block {
        let name = first_child_of_kind_id(node, k.namespace_name)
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
                is_file_scoped: false,
                children,
            },
        );
    }

    if nid == k.class_block
        || nid == k.interface_block
        || nid == k.structure_block
        || nid == k.module_block
        || nid == k.enum_block
    {
        let kind = if nid == k.interface_block {
            TypeSyntaxKind::Interface
        } else if nid == k.structure_block {
            TypeSyntaxKind::Struct
        } else if nid == k.enum_block {
            TypeSyntaxKind::Enum
        } else if nid == k.module_block {
            TypeSyntaxKind::ObjectSingleton
        } else {
            TypeSyntaxKind::Class
        };
        let name = find_vb_decl_name(node, source);
        let mut bases = Vec::new();
        let mut members = Vec::new();
        collect_vb_bases(arena, node, source, &mut bases);
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_vb_base_node(c) {
                    members.push(convert_node(arena, c, source));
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
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types,
                members: member_range,
            },
        );
    }

    if nid == k.method_declaration || nid == k.constructor_declaration {
        let name = find_vb_decl_name(node, source);
        let mut anns = Vec::new();
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    if c.kind_id() == k.attribute {
                        anns.push(convert_node(arena, c, source));
                    } else if c.kind().contains("attribute") {
                        collect_vb_attributes(arena, c, source, &mut anns);
                    } else {
                        kids.push(convert_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let annotations = arena.push_children(&anns);
        let body = if kids.is_empty() {
            None
        } else {
            let items = arena.push_children(&kids);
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
                kind: if nid == k.constructor_declaration {
                    FunctionSyntaxKind::Constructor
                } else {
                    FunctionSyntaxKind::Method
                },
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body,
            },
        );
    }

    if nid == k.property_declaration {
        let name = find_vb_decl_name(node, source);
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Property,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: None,
                initializer: None,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.attribute {
        let name = first_child_of_kind_id(node, k.identifier)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut args = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    args.push(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let arguments = arena.push_children(&args);
        return arena.alloc(span, NodePayload::Annotation { name, arguments });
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

fn is_vb_base_node(node: Node<'_>) -> bool {
    let k = kinds();
    let kind = node.kind();
    node.kind_id() == k.inherits_clause
        || node.kind_id() == k.implements_clause
        || kind.contains("inherit")
        || kind.contains("implement")
}

fn collect_vb_bases(
    arena: &mut UastArena,
    type_node: Node<'_>,
    source: &str,
    bases: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = type_node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let cid = c.kind_id();
                if is_vb_base_node(c) {
                    let base_name = find_vb_decl_name(c, source);
                    if !base_name.is_empty() {
                        let tr = arena.alloc(
                            ts_node_span(c),
                            NodePayload::TypeReference {
                                kind: TypeRefKind::Named,
                                name: base_name,
                                type_args: NodeRange::EMPTY,
                            },
                        );
                        bases.push(arena.alloc(
                            ts_node_span(c),
                            NodePayload::BaseTypeClause {
                                type_ref: tr,
                                is_interface: cid == k.implements_clause
                                    || c.kind().contains("implement"),
                            },
                        ));
                    }
                } else if cid != k.class_block
                    && cid != k.interface_block
                    && cid != k.structure_block
                    && cid != k.module_block
                    && cid != k.enum_block
                    && cid != k.method_declaration
                    && cid != k.constructor_declaration
                {
                    collect_vb_bases(arena, c, source, bases);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    // arborium-vb does not always emit `inherits_clause` / `implements_clause` CST nodes;
    // supplement with header-line `Inherits` / `Implements` clauses inside the VB frontend
    // so the emitted UAST always carries canonical `BaseTypeClause` nodes.
    if bases.is_empty() {
        let block_text = node_text_trimmed(type_node, source);
        let base_span = ts_node_span(type_node);
        for raw_line in block_text.lines().skip(1) {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('\'') {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            let (rest, is_interface) = if lower.starts_with("inherits ") {
                (&trimmed["inherits ".len()..], false)
            } else if lower.starts_with("implements ") {
                (&trimmed["implements ".len()..], true)
            } else {
                break;
            };
            for part in rest.split(',') {
                let base = part.split('(').next().unwrap_or(part).trim();
                if !base.is_empty() {
                    let off = ce_parser_sdk::subslice_offset(source, base);
                    let tr = arena.alloc(
                        base_span,
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: SourceSlice::new(off, off + base.len()),
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    bases.push(arena.alloc(
                        base_span,
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface,
                        },
                    ));
                }
            }
        }
    }
}

fn collect_vb_attributes(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    if node.kind_id() == k.attribute {
        out.push(convert_node(arena, node, source));
        return;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                collect_vb_attributes(arena, c, source, out);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn find_vb_decl_name(node: Node<'_>, source: &str) -> SourceSlice {
    let k = kinds();
    if let Some(id) = first_child_of_kind_id(node, k.identifier) {
        return ts_node_slice(id);
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named()
                && let Some(id) = first_child_of_kind_id(c, k.identifier)
                && !node_text_trimmed(id, source).is_empty()
            {
                return ts_node_slice(id);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    SourceSlice::EMPTY
}
