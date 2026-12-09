//! Single-pass typed `u16 kind_id` Tree-sitter Scala CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside `scala/kinds.rs` and `scala/uast.rs`.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, extract_uast_modifiers, first_child_of_kind_id, node_text_trimmed, parse_tree,
    subslice_offset, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind,
    UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{ScalaKinds, kinds};

static SCALA_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_scala::LANGUAGE.into());

/// Parses a Scala source file into a canonical [`UastArena`].
pub(crate) fn parse_scala_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&SCALA_LANGUAGE, source, "scala")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(48));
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
                kids.push(convert_node(arena, c, source, false));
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

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, in_type: bool) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.package_clause {
        let name = first_child_of_kind_id(node, k.package_identifier)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let body = node.child_by_field_name("body");
        let is_file_scoped = body.is_none();
        let children = match body {
            Some(b) => {
                let mut kids = Vec::new();
                let mut cursor = b.walk();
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
                arena.push_children(&kids)
            }
            None => NodeRange::EMPTY,
        };
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: SyntaxModifiers::NONE,
                is_file_scoped,
                children,
            },
        );
    }

    if nid == k.import_declaration {
        let raw = node_text_trimmed(node, source);
        let stripped = raw.strip_prefix("import ").unwrap_or(raw).trim();
        let imp_source = if stripped.is_empty() {
            SourceSlice::EMPTY
        } else {
            let off = subslice_offset(source, stripped);
            SourceSlice::new(off, off + stripped.len())
        };
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: stripped.ends_with("._") || stripped.ends_with(".*"),
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.class_definition
        || nid == k.trait_definition
        || nid == k.object_definition
        || nid == k.enum_definition
    {
        return lower_type_def(arena, node, source);
    }

    if nid == k.function_definition || nid == k.function_declaration {
        return lower_function(arena, node, source, in_type);
    }

    if nid == k.call_expression {
        return lower_call(arena, node, source);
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
                kids.push(convert_node(arena, c, source, in_type));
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

fn lower_type_def(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut modifiers = extract_uast_modifiers(node, source);
    let kind = if nid == k.trait_definition {
        TypeSyntaxKind::Trait
    } else if nid == k.object_definition {
        TypeSyntaxKind::ObjectSingleton
    } else if nid == k.enum_definition {
        TypeSyntaxKind::Enum
    } else if node_text_trimmed(node, source).starts_with("case ") {
        modifiers.insert(SyntaxModifiers::DATA);
        TypeSyntaxKind::Record
    } else {
        TypeSyntaxKind::Class
    };

    let mut bases = Vec::new();
    if let Some(ext) = first_child_of_kind_id(node, k.extends_clause) {
        collect_scala_bases(arena, k, ext, &mut bases);
    }
    let base_types = arena.push_children(&bases);

    let mut members = Vec::new();
    if let Some(body) = node.child_by_field_name("body") {
        let mut cursor = body.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    members.push(convert_node(arena, c, source, true));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let member_range = arena.push_children(&members);

    arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind,
            name,
            modifiers,
            annotations: NodeRange::EMPTY,
            base_types,
            members: member_range,
        },
    )
}

fn collect_scala_bases(
    arena: &mut UastArena,
    k: &ScalaKinds,
    node: Node<'_>,
    out: &mut Vec<NodeId>,
) {
    if node.kind_id() == k.type_identifier {
        let sp = ts_node_span(node);
        let tr = arena.alloc(
            sp,
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(node),
                type_args: NodeRange::EMPTY,
            },
        );
        out.push(arena.alloc(
            sp,
            NodePayload::BaseTypeClause {
                type_ref: tr,
                is_interface: false,
            },
        ));
        return;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                collect_scala_bases(arena, k, c, out);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn lower_function(arena: &mut UastArena, node: Node<'_>, source: &str, in_type: bool) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let modifiers = extract_uast_modifiers(node, source);
    let return_type = node.child_by_field_name("return_type").map(|rt| {
        arena.alloc(
            ts_node_span(rt),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(rt),
                type_args: NodeRange::EMPTY,
            },
        )
    });
    let body = node
        .child_by_field_name("body")
        .map(|b| convert_node(arena, b, source, false));

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: if in_type {
                FunctionSyntaxKind::Method
            } else {
                FunctionSyntaxKind::Function
            },
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type,
            body,
        },
    )
}

fn lower_call(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(node);
    let fn_node = node.child_by_field_name("function");
    let (receiver, method) = match fn_node {
        Some(fn_n) => {
            let raw = node_text_trimmed(fn_n, source);
            if let Some((recv, meth)) = raw.rsplit_once('.') {
                let r_trim = recv.trim();
                let m_trim = meth.trim();
                let r_off = subslice_offset(source, r_trim);
                let m_off = subslice_offset(source, m_trim);
                (
                    SourceSlice::new(r_off, r_off + r_trim.len()),
                    SourceSlice::new(m_off, m_off + m_trim.len()),
                )
            } else {
                (SourceSlice::EMPTY, ts_node_slice(fn_n))
            }
        }
        None => (SourceSlice::EMPTY, SourceSlice::EMPTY),
    };

    let mut args = Vec::new();
    if let Some(arg_node) = node.child_by_field_name("arguments") {
        let mut cursor = arg_node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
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
    }
    let arguments = arena.push_children(&args);
    let callee = fn_node.map(|f| convert_node(arena, f, source, false));

    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: if receiver.is_empty() {
                CallSyntaxKind::Function
            } else {
                CallSyntaxKind::Method
            },
            semantics: CallValueSemantics::None,
            callee,
            receiver,
            method,
            arguments,
        },
    )
}
