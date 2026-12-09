//! Single-pass typed `u16 kind_id` Tree-sitter Groovy (`arborium-groovy`) CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside `groovy/kinds.rs` and `groovy/uast.rs`.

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

use super::kinds::kinds;

static GROOVY_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_groovy::language().into());

/// Parses a Groovy / Gradle / Jenkinsfile source file into a canonical [`UastArena`].
pub(crate) fn parse_groovy_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&GROOVY_LANGUAGE, source, "groovy")?;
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

    if nid == k.groovy_package {
        let text = node_text_trimmed(node, source);
        let pkg = text
            .strip_prefix("package")
            .unwrap_or(text)
            .trim()
            .trim_end_matches(';')
            .trim();
        let name = if pkg.is_empty() {
            SourceSlice::EMPTY
        } else {
            let off = subslice_offset(source, pkg);
            SourceSlice::new(off, off + pkg.len())
        };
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

    if nid == k.groovy_import {
        let text = node_text_trimmed(node, source);
        let after_import = text.strip_prefix("import").unwrap_or(text).trim();
        let (is_static, rest) = match after_import.strip_prefix("static") {
            Some(r) => (true, r.trim()),
            None => (false, after_import),
        };
        let rest = rest.trim_end_matches(';').trim();
        let (target, alias_str) = match rest.split_once(" as ") {
            Some((t, a)) => (t.trim(), a.trim()),
            None => (rest, ""),
        };
        let imp_source = if target.is_empty() {
            SourceSlice::EMPTY
        } else {
            let off = subslice_offset(source, target);
            SourceSlice::new(off, off + target.len())
        };
        let alias = if alias_str.is_empty() {
            SourceSlice::EMPTY
        } else {
            let off = subslice_offset(source, alias_str);
            SourceSlice::new(off, off + alias_str.len())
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
                alias,
                modifiers: mods,
                is_reexport: false,
                is_wildcard: target.ends_with(".*"),
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.class_definition {
        return lower_class_def(arena, node, source);
    }

    if nid == k.function_definition || nid == k.function_declaration {
        return lower_function(arena, node, source, in_type);
    }

    if nid == k.annotation {
        return lower_annotation(arena, node, source);
    }

    if nid == k.function_call || nid == k.juxt_function_call {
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

fn lower_class_def(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.identifier));
    let name_str = name_node
        .map(|n| node_text_trimmed(n, source))
        .unwrap_or("");
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);

    let text = node_text_trimmed(node, source);
    let header = text.split('{').next().unwrap_or(text);
    let kind = if header.contains("interface ") {
        TypeSyntaxKind::Interface
    } else if header.contains("trait ") {
        TypeSyntaxKind::Trait
    } else if header.contains("enum ") {
        TypeSyntaxKind::Enum
    } else {
        TypeSyntaxKind::Class
    };

    let mut anns = Vec::new();
    let mut members = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                if c.kind_id() == k.annotation {
                    anns.push(lower_annotation(arena, c, source));
                } else if Some(c.id()) != name_node.map(|n| n.id()) {
                    members.push(convert_node(arena, c, source, true));
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let mut bases = Vec::new();
    for (kw, is_iface) in [("extends", false), ("implements", true)] {
        if let Some(idx) = header.find(kw) {
            let rest = &header[idx + kw.len()..];
            let clause = rest
                .split("implements")
                .next()
                .unwrap_or(rest)
                .split("extends")
                .next()
                .unwrap_or(rest);
            for part in clause.split(',') {
                let base = part.split('<').next().unwrap_or(part).trim();
                if !base.is_empty() && base != name_str {
                    let off = subslice_offset(source, base);
                    let tr = arena.alloc(
                        span,
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: SourceSlice::new(off, off + base.len()),
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    bases.push(arena.alloc(
                        span,
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface: is_iface,
                        },
                    ));
                }
            }
        }
    }

    let modifiers = extract_uast_modifiers(node, source);
    let annotations = arena.push_children(&anns);
    let base_types = arena.push_children(&bases);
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

fn lower_function(arena: &mut UastArena, node: Node<'_>, source: &str, in_type: bool) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name_node = node
        .child_by_field_name("function")
        .or_else(|| node.child_by_field_name("name"))
        .or_else(|| first_child_of_kind_id(node, k.identifier));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);

    let mut anns = Vec::new();
    let mut body_kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                if c.kind_id() == k.annotation {
                    anns.push(lower_annotation(arena, c, source));
                } else if Some(c.id()) != name_node.map(|n| n.id()) {
                    body_kids.push(convert_node(arena, c, source, false));
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let modifiers = extract_uast_modifiers(node, source);
    let annotations = arena.push_children(&anns);
    let body = if body_kids.is_empty() {
        None
    } else {
        let stmts = arena.push_children(&body_kids);
        Some(arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: stmts,
                has_comment: false,
            },
        ))
    };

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
            annotations,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body,
        },
    )
}

fn lower_annotation(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let raw = node_text_trimmed(node, source);
    let stripped = raw.trim_start_matches('@');
    let head = stripped.split(['(', ' ', '\t', '\n']).next().unwrap_or("");
    let name = if head.is_empty() {
        first_child_of_kind_id(node, k.identifier)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY)
    } else {
        let off = subslice_offset(source, head);
        SourceSlice::new(off, off + head.len())
    };
    let mut args = Vec::new();
    collect_annotation_strings(arena, node, &mut args);
    let arguments = arena.push_children(&args);
    arena.alloc(span, NodePayload::Annotation { name, arguments })
}

fn collect_annotation_strings(
    arena: &mut UastArena,
    node: Node<'_>,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.string {
                let lit = arena.alloc(
                    ts_node_span(c),
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: ts_node_slice(c),
                    },
                );
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(lit),
                    },
                ));
            } else if c.is_named() {
                collect_annotation_strings(arena, c, out);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn lower_call(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let fn_node = node
        .child_by_field_name("function")
        .or_else(|| first_child_of_kind_id(node, k.dotted_identifier))
        .or_else(|| first_child_of_kind_id(node, k.identifier));

    let (receiver, method) = match fn_node {
        Some(fn_n) => {
            let txt = node_text_trimmed(fn_n, source);
            if let Some((recv, meth)) = txt.rsplit_once('.') {
                let r_off = subslice_offset(source, recv.trim());
                let m_off = subslice_offset(source, meth.trim());
                (
                    SourceSlice::new(r_off, r_off + recv.trim().len()),
                    SourceSlice::new(m_off, m_off + meth.trim().len()),
                )
            } else {
                (SourceSlice::EMPTY, ts_node_slice(fn_n))
            }
        }
        None => (SourceSlice::EMPTY, SourceSlice::EMPTY),
    };

    let mut args = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && Some(c.id()) != fn_node.map(|n| n.id()) {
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

    let arguments = arena.push_children(&args);
    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: if receiver.is_empty() {
                CallSyntaxKind::Function
            } else {
                CallSyntaxKind::Method
            },
            semantics: CallValueSemantics::None,
            callee: None,
            receiver,
            method,
            arguments,
        },
    )
}
