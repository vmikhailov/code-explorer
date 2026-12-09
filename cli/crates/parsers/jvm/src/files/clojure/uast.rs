//! Single-pass typed `u16 kind_id` Tree-sitter Clojure (`arborium-clojure`) CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside `clojure/kinds.rs` and `clojure/uast.rs`.

use std::sync::LazyLock;

use ce_parser_sdk::{ParseResult, node_text_trimmed, parse_tree, subslice_offset, ts_node_slice, ts_node_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, IdentifierRole,
    LiteralSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice,
    SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{ClojureKinds, kinds};

static CLOJURE_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| arborium_clojure::language().into());

/// Parses a Clojure / ClojureScript source file into a canonical [`UastArena`].
pub(crate) fn parse_clojure_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&CLOJURE_LANGUAGE, source, "clojure")?;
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

    if nid == k.list_lit {
        return lower_list(arena, k, node, source);
    }

    if nid == k.str_lit {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.sym_lit {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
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

fn lower_list(arena: &mut UastArena, k: &ClojureKinds, node: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(node);
    let mut cursor = node.walk();
    let named: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
    let Some(&head) = named.first() else {
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: NodeRange::EMPTY,
            },
        );
    };

    if head.kind_id() != k.sym_lit {
        let mut kids = Vec::with_capacity(named.len());
        for &c in &named {
            kids.push(convert_node(arena, c, source));
        }
        let items = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        );
    }

    let op = node_text_trimmed(head, source);
    match op {
        "ns" => {
            let ns_name = named
                .get(1)
                .map(|&n| ts_node_slice(n))
                .unwrap_or(SourceSlice::EMPTY);
            let mut imports = Vec::new();
            for &clause in named.iter().skip(2) {
                extract_ns_requires(arena, k, clause, source, &mut imports);
            }
            let children = arena.push_children(&imports);
            arena.alloc(
                span,
                NodePayload::NamespaceDeclaration {
                    name: ns_name,
                    modifiers: SyntaxModifiers::PUBLIC,
                    is_file_scoped: true,
                    children,
                },
            )
        }
        "defprotocol" | "defrecord" | "deftype" | "definterface" => {
            let name = named
                .get(1)
                .map(|&n| ts_node_slice(n))
                .unwrap_or(SourceSlice::EMPTY);
            let kind = match op {
                "defprotocol" => TypeSyntaxKind::Protocol,
                "defrecord" => TypeSyntaxKind::Record,
                "definterface" => TypeSyntaxKind::Interface,
                _ => TypeSyntaxKind::Class,
            };
            let mut members = Vec::new();
            for &c in named.iter().skip(2) {
                members.push(convert_node(arena, c, source));
            }
            let member_range = arena.push_children(&members);
            arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind,
                    name,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    base_types: NodeRange::EMPTY,
                    members: member_range,
                },
            )
        }
        "defn" | "defn-" | "defmacro" | "defmulti" | "defmethod" => {
            let name = named
                .get(1)
                .map(|&n| ts_node_slice(n))
                .unwrap_or(SourceSlice::EMPTY);
            let mods = if op == "defn-" {
                SyntaxModifiers::PRIVATE
            } else {
                SyntaxModifiers::PUBLIC
            };
            let fn_kind = if op == "defmacro" {
                FunctionSyntaxKind::Macro
            } else {
                FunctionSyntaxKind::Function
            };

            let mut params = Vec::new();
            let mut body_nodes = Vec::new();
            let mut found_params = false;
            for &c in named.iter().skip(2) {
                if !found_params && c.kind_id() == k.vec_lit {
                    found_params = true;
                    extract_param_vec(arena, k, c, source, &mut params);
                } else {
                    body_nodes.push(convert_node(arena, c, source));
                }
            }
            let parameters = arena.push_children(&params);
            let body = if body_nodes.is_empty() {
                None
            } else {
                let stmts = arena.push_children(&body_nodes);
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
                    kind: fn_kind,
                    name,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: mods,
                    annotations: NodeRange::EMPTY,
                    parameters,
                    return_type: None,
                    body,
                },
            )
        }
        "def" => {
            let name = named
                .get(1)
                .map(|&n| ts_node_slice(n))
                .unwrap_or(SourceSlice::EMPTY);
            let init = named.get(2).map(|&c| convert_node(arena, c, source));
            arena.alloc(
                span,
                NodePayload::VariableDeclaration {
                    name,
                    modifiers: SyntaxModifiers::PUBLIC,
                    is_global: true,
                    type_ref: None,
                    initializer: init,
                },
            )
        }
        "if" | "when" | "cond" | "try" | "loop" => {
            let cf_kind = match op {
                "if" | "when" => ControlFlowKind::If,
                "cond" => ControlFlowKind::Switch,
                "try" => ControlFlowKind::Try,
                _ => ControlFlowKind::Loop,
            };
            let mut kids = Vec::new();
            for &c in named.iter().skip(1) {
                kids.push(convert_node(arena, c, source));
            }
            let children = arena.push_children(&kids);
            arena.alloc(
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
            )
        }
        "->" | "->>" => {
            let mut args = Vec::new();
            for &c in named.iter().skip(1) {
                let expr = convert_node(arena, c, source);
                args.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(expr),
                    },
                ));
            }
            let arguments = arena.push_children(&args);
            arena.alloc(
                span,
                NodePayload::CallExpression {
                    kind: CallSyntaxKind::Pipe,
                    semantics: CallValueSemantics::None,
                    callee: None,
                    receiver: SourceSlice::EMPTY,
                    method: ts_node_slice(head),
                    arguments,
                },
            )
        }
        "let" | "do" | "fn" | "quote" | "catch" | "finally" | "recur" => {
            let mut kids = Vec::new();
            for &c in named.iter().skip(1) {
                kids.push(convert_node(arena, c, source));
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
        _ => {
            let (receiver, method) = if let Some((ns_prefix, sym)) = op.rsplit_once('/') {
                let r_off = subslice_offset(source, ns_prefix);
                let m_off = subslice_offset(source, sym);
                (
                    SourceSlice::new(r_off, r_off + ns_prefix.len()),
                    SourceSlice::new(m_off, m_off + sym.len()),
                )
            } else {
                (SourceSlice::EMPTY, ts_node_slice(head))
            };
            let mut args = Vec::new();
            for &c in named.iter().skip(1) {
                let expr = convert_node(arena, c, source);
                args.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(expr),
                    },
                ));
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
    }
}

fn extract_param_vec(
    arena: &mut UastArena,
    k: &ClojureKinds,
    vec_node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = vec_node.walk();
    let mut is_variadic = false;
    for child in vec_node.named_children(&mut cursor) {
        if child.kind_id() == k.sym_lit {
            let txt = node_text_trimmed(child, source);
            if txt == "&" {
                is_variadic = true;
                continue;
            }
            let mode = if is_variadic {
                is_variadic = false;
                ParameterPassingMode::VariadicArgs
            } else {
                ParameterPassingMode::Value
            };
            out.push(arena.alloc(
                ts_node_span(child),
                NodePayload::ParameterDeclaration {
                    name: ts_node_slice(child),
                    modifiers: SyntaxModifiers::NONE,
                    passing_mode: mode,
                    type_ref: None,
                    default_value: None,
                    pattern: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
        }
    }
}

fn extract_ns_requires(
    arena: &mut UastArena,
    k: &ClojureKinds,
    clause: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    if clause.kind_id() != k.list_lit {
        return;
    }
    let text = node_text_trimmed(clause, source);
    if !text.contains(":require") && !text.contains(":use") && !text.contains(":import") {
        return;
    }
    let mut cursor = clause.walk();
    for child in clause.named_children(&mut cursor) {
        let target_node = if child.kind_id() == k.vec_lit || child.kind_id() == k.list_lit {
            let mut ic = child.walk();
            child
                .named_children(&mut ic)
                .find(|n| n.kind_id() == k.sym_lit)
        } else if child.kind_id() == k.sym_lit {
            Some(child)
        } else {
            None
        };
        if let Some(tn) = target_node {
            let txt = node_text_trimmed(tn, source);
            if !txt.is_empty() && !txt.starts_with(':') {
                out.push(arena.alloc(
                    ts_node_span(tn),
                    NodePayload::ImportDeclaration {
                        source: ts_node_slice(tn),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
        }
    }
}
