//! Single-pass typed `u16 kind_id` Tree-sitter Zig CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside this module; the CST is dropped immediately before
//! returning `(UastArena, NodeId)`.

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

use super::kinds::{ZigKinds, kinds};

static ZIG_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_zig::language().into());

/// Parses a Zig source file into a canonical [`UastArena`].
pub(crate) fn parse_zig_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&ZIG_LANGUAGE, source, "zig")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(64));
    let root = convert_zig_file_to_uast(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_zig_file_to_uast(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    lower_children_seq(arena, root, source, false, &mut kids);
    let children = arena.push_children(&kids);
    let doc_id = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc_id);
    arena.root = Some(doc_id);
    doc_id
}

#[inline]
fn is_zig_comment(nid: u16, k: &ZigKinds) -> bool {
    nid == k.line_comment || nid == k.doc_comment || nid == k.container_doc_comment
}

#[inline]
fn slice_sub(source: &str, sub: &str) -> SourceSlice {
    if sub.is_empty() {
        return SourceSlice::EMPTY;
    }
    let off = subslice_offset(source, sub);
    SourceSlice::new(off, off + sub.len())
}

fn extract_zig_modifiers(node: Node<'_>, source: &str) -> SyntaxModifiers {
    let mut mods = SyntaxModifiers::NONE;
    let raw = node_text_trimmed(node, source);
    for tok in raw.split_whitespace().take(4) {
        match tok {
            "pub" => mods.insert(SyntaxModifiers::PUBLIC),
            "const" => mods.insert(SyntaxModifiers::CONST),
            "var" => mods.insert(SyntaxModifiers::MUTABLE),
            "extern" => mods.insert(SyntaxModifiers::EXTERN),
            "export" => mods.insert(SyntaxModifiers::EXPORT),
            "fn" | "struct" | "enum" | "union" => break,
            _ => {}
        }
    }
    mods
}

fn lower_children_seq(
    arena: &mut UastArena,
    parent: Node<'_>,
    source: &str,
    in_container: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = parent.walk();
    if !cursor.goto_first_child() {
        return;
    }
    let mut nodes = Vec::new();
    loop {
        let c = cursor.node();
        if c.is_named() && !is_zig_comment(c.kind_id(), k) {
            nodes.push(c);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    let mut i = 0usize;
    while i < nodes.len() {
        let cur = nodes[i];
        if cur.kind_id() == k.fn_proto {
            let body_node = nodes
                .get(i + 1)
                .copied()
                .filter(|n| n.kind_id() == k.block);
            out.push(lower_fn(arena, cur, body_node, cur, source, in_container));
            i += if body_node.is_some() { 2 } else { 1 };
            continue;
        }
        lower_zig_item(arena, cur, source, in_container, out);
        i += 1;
    }
}

fn lower_zig_item(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_container: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let nid = node.kind_id();

    if nid == k.decl {
        if let Some(proto) = first_child_of_kind_id(node, k.fn_proto) {
            let body = first_child_of_kind_id(node, k.block);
            out.push(lower_fn(arena, proto, body, node, source, in_container));
            return;
        }
        if let Some(vdecl) = first_child_of_kind_id(node, k.var_decl) {
            lower_var_decl(arena, vdecl, Some(node), source, in_container, out);
            return;
        }
        lower_children_seq(arena, node, source, in_container, out);
        return;
    }

    if nid == k.var_decl {
        lower_var_decl(arena, node, None, source, in_container, out);
        return;
    }

    if nid == k.test_decl {
        out.push(lower_test_decl(arena, node, source, k));
        return;
    }

    if nid == k.container_field {
        out.push(lower_container_field(arena, node, source, k));
        return;
    }

    out.push(convert_node(arena, node, source));
}

fn lower_var_decl(
    arena: &mut UastArena,
    vdecl: Node<'_>,
    outer_decl: Option<Node<'_>>,
    source: &str,
    in_container: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let span_node = outer_decl.unwrap_or(vdecl);
    let span = ts_node_span(span_node);
    let mods = extract_zig_modifiers(span_node, source);
    let name_node = first_child_of_kind_id(vdecl, k.identifier);
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);

    // 1. `const Foo = struct { ... };` / `enum { ... }` / `union { ... }` -> TypeDeclaration
    if let Some(container) = find_descendant_by_kid(vdecl, k.container_decl) {
        let ctext = node_text_trimmed(container, source);
        let type_kind = if ctext.starts_with("enum") {
            TypeSyntaxKind::Enum
        } else if ctext.starts_with("union") {
            TypeSyntaxKind::Union
        } else {
            TypeSyntaxKind::Struct
        };
        let mut members_vec = Vec::new();
        lower_children_seq(arena, container, source, true, &mut members_vec);
        let members = arena.push_children(&members_vec);
        let tid = arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: type_kind,
                name,
                modifiers: mods,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members,
            },
        );
        arena.set_parents(members, tid);
        out.push(tid);
        return;
    }

    // 2. `const std = @import("std");` -> ImportDeclaration
    if let Some(import_lit) = find_zig_import_literal(vdecl, source, k) {
        out.push(arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: ts_node_slice(import_lit),
                alias: name,
                modifiers: mods,
                is_reexport: mods.contains(SyntaxModifiers::PUBLIC),
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
        return;
    }

    // 3. Regular `const`/`var` binding
    let init_expr = find_var_decl_initializer(vdecl, k).map(|n| convert_node(arena, n, source));
    if in_container && mods.contains(SyntaxModifiers::CONST) {
        out.push(arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Constant,
                name,
                modifiers: mods,
                type_ref: None,
                initializer: init_expr,
                annotations: NodeRange::EMPTY,
            },
        ));
    } else {
        out.push(arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers: mods,
                is_global: !in_container,
                type_ref: None,
                initializer: init_expr,
            },
        ));
    }
}

fn lower_container_field(
    arena: &mut UastArena,
    node: Node<'_>,
    _source: &str,
    k: &ZigKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let name_node = first_child_of_kind_id(node, k.identifier);
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_id = name_node.map(|n| n.id());

    let mut type_ref = None;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && Some(c.id()) != name_id && !is_zig_comment(c.kind_id(), k) {
                type_ref = Some(arena.alloc(
                    ts_node_span(c),
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Named,
                        name: ts_node_slice(c),
                        type_args: NodeRange::EMPTY,
                    },
                ));
                break;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    arena.alloc(
        span,
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::Field,
            name,
            modifiers: SyntaxModifiers::PUBLIC,
            type_ref,
            initializer: None,
            annotations: NodeRange::EMPTY,
        },
    )
}

fn lower_fn(
    arena: &mut UastArena,
    proto: Node<'_>,
    body_node: Option<Node<'_>>,
    outer: Node<'_>,
    source: &str,
    in_container: bool,
) -> NodeId {
    let k = kinds();
    let mut span = ts_node_span(outer);
    if let Some(b) = body_node {
        let bs = ts_node_span(b);
        if bs.end_byte > span.end_byte {
            span.end_byte = bs.end_byte;
            span.end_line = bs.end_line;
            span.end_col = bs.end_col;
        }
    }

    let name_node = first_child_of_kind_id(proto, k.identifier);
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let mods = extract_zig_modifiers(outer, source);

    let mut param_ids = Vec::new();
    if let Some(plist) = first_child_of_kind_id(proto, k.param_decl_list) {
        let mut pc = plist.walk();
        if pc.goto_first_child() {
            loop {
                let p = pc.node();
                if p.kind_id() == k.param_decl {
                    let pname = first_child_of_kind_id(p, k.identifier)
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    let ptype = first_child_of_kind_id(p, k.param_type).map(|pt| {
                        arena.alloc(
                            ts_node_span(pt),
                            NodePayload::TypeReference {
                                kind: TypeRefKind::Named,
                                name: ts_node_slice(pt),
                                type_args: NodeRange::EMPTY,
                            },
                        )
                    });
                    param_ids.push(arena.alloc(
                        ts_node_span(p),
                        NodePayload::ParameterDeclaration {
                            name: pname,
                            modifiers: SyntaxModifiers::NONE,
                            passing_mode: ParameterPassingMode::Value,
                            type_ref: ptype,
                            default_value: None,
                            pattern: None,
                            annotations: NodeRange::EMPTY,
                        },
                    ));
                }
                if !pc.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let parameters = arena.push_children(&param_ids);

    // Return type is typically the last named child of `FnProto` after `ParamDeclList`.
    let return_type = find_fn_return_type(proto, k).map(|rt| {
        arena.alloc(
            ts_node_span(rt),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(rt),
                type_args: NodeRange::EMPTY,
            },
        )
    });

    let body = body_node.map(|b| convert_node(arena, b, source));
    let fn_id = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: if in_container {
                FunctionSyntaxKind::Method
            } else {
                FunctionSyntaxKind::Function
            },
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations: NodeRange::EMPTY,
            parameters,
            return_type,
            body,
        },
    );
    arena.set_parents(parameters, fn_id);
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn lower_test_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &ZigKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let raw = node_text_trimmed(node, source);
    let test_kw_slice = raw
        .get(..4)
        .filter(|s| *s == "test")
        .map(|s| slice_sub(source, s))
        .unwrap_or(SourceSlice::EMPTY);
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: test_kw_slice,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let name = first_child_of_kind_id(node, k.string_lit)
        .or_else(|| first_child_of_kind_id(node, k.identifier))
        .map(|n| {
            let t = node_text_trimmed(n, source).trim_matches('"');
            slice_sub(source, t)
        })
        .unwrap_or(test_kw_slice);
    let body = first_child_of_kind_id(node, k.block).map(|b| convert_node(arena, b, source));
    let fn_id = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            annotations,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body,
        },
    );
    arena.set_parents(annotations, fn_id);
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.block || nid == k.block_expr {
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_zig_comment(c.kind_id(), k) {
                    has_comment = true;
                } else if c.is_named() {
                    lower_zig_item(arena, c, source, false, &mut stmts);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let statements = arena.push_children(&stmts);
        let bid = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements,
                has_comment,
            },
        );
        arena.set_parents(statements, bid);
        return bid;
    }

    if nid == k.statement || nid == k.block_expr_stmt {
        let raw = node_text_trimmed(node, source);
        if raw.starts_with("return") {
            let mut expr = None;
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                        expr = Some(convert_node(arena, c, source));
                        break;
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
        }
        if raw.starts_with("defer") || raw.starts_with("errdefer") {
            let mut body = None;
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                        body = Some(convert_node(arena, c, source));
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
        let mut kids = Vec::new();
        lower_children_seq(arena, node, source, false, &mut kids);
        if kids.len() == 1 {
            return kids[0];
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

    if nid == k.if_stmt || nid == k.if_expr {
        let mut named = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                    named.push(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let condition = named.first().map(|c| convert_node(arena, *c, source));
        let body = named.get(1).map(|b| convert_node(arena, *b, source));
        let else_branch = named.get(2).map(|e| convert_node(arena, *e, source));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition,
                body,
                else_branch,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.while_stmt
        || nid == k.while_expr
        || nid == k.for_stmt
        || nid == k.for_expr
        || nid == k.loop_stmt
        || nid == k.loop_expr
    {
        let mut named = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                    named.push(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let condition = named.first().map(|c| convert_node(arena, *c, source));
        let body = named.get(1).map(|b| convert_node(arena, *b, source));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
                is_async: false,
                condition,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.switch_expr {
        let mut cond = None;
        let mut prongs = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                    if c.kind_id() == k.switch_prong {
                        prongs.push(convert_node(arena, c, source));
                    } else if cond.is_none() {
                        cond = Some(convert_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let statements = arena.push_children(&prongs);
        let body = Some(arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements,
                has_comment: false,
            },
        ));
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

    if nid == k.suffix_expr {
        if let Some(import_lit) = find_zig_import_literal(node, source, k) {
            return arena.alloc(
                span,
                NodePayload::ImportDeclaration {
                    source: ts_node_slice(import_lit),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            );
        }
        if let Some(call_id) = try_lower_zig_call(arena, node, source, k, span) {
            return call_id;
        }
    }

    if nid == k.assign_expr {
        let mut named = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                    named.push(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let left = named.first().map(|n| convert_node(arena, *n, source));
        let right = named.last().filter(|_| named.len() >= 2).map(|n| convert_node(arena, *n, source));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator: SourceSlice::EMPTY,
                left,
                right,
            },
        );
    }

    if nid == k.binary_expr {
        let mut named = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                    named.push(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let left = named.first().map(|n| convert_node(arena, *n, source));
        let (operator, right) = if named.len() >= 3 {
            (ts_node_slice(named[1]), Some(convert_node(arena, named[2], source)))
        } else {
            (
                SourceSlice::EMPTY,
                named.get(1).map(|n| convert_node(arena, *n, source)),
            )
        };
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.unary_expr {
        let mut named = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                    named.push(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let operand = named.last().map(|n| convert_node(arena, *n, source));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: SourceSlice::EMPTY,
                operand,
            },
        );
    }

    if nid == k.grouped_expr {
        let mut inner = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                    inner = Some(convert_node(arena, c, source));
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::ParenthesizedExpression { expression: inner },
        );
    }

    if nid == k.init_list {
        let mut elems = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_zig_comment(c.kind_id(), k) {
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
                kind: CollectionSyntaxKind::Object,
                elements,
            },
        );
    }

    if nid == k.field_init {
        let key = first_child_of_kind_id(node, k.identifier)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut val = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.identifier && !is_zig_comment(c.kind_id(), k) {
                    val = Some(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value: val });
    }

    if nid == k.string_lit
        || nid == k.line_string
        || nid == k.char_lit
        || nid == k.int_lit
        || nid == k.float_lit
    {
        let lit_kind = if nid == k.line_string {
            LiteralSyntaxKind::RawString
        } else if nid == k.char_lit {
            LiteralSyntaxKind::Char
        } else if nid == k.int_lit {
            LiteralSyntaxKind::Integer
        } else if nid == k.float_lit {
            LiteralSyntaxKind::Float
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

    if nid == k.identifier {
        let txt = node_text_trimmed(node, source);
        if txt == "true" || txt == "false" {
            return arena.alloc(
                span,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Boolean,
                    value: ts_node_slice(node),
                },
            );
        }
        if txt == "null" || txt == "undefined" {
            return arena.alloc(
                span,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Null,
                    value: ts_node_slice(node),
                },
            );
        }
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    let mut kids = Vec::new();
    lower_children_seq(arena, node, source, false, &mut kids);
    if kids.len() == 1 {
        return kids[0];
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

fn try_lower_zig_call(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &ZigKinds,
    span: TextSpan,
) -> Option<NodeId> {
    let args_node = find_descendant_by_kid(node, k.fn_call_args)?;
    let is_builtin = first_child_of_kind_id(node, k.builtin_id).is_some();
    let raw = node_text_trimmed(node, source);
    let head = raw.split('(').next()?.trim();
    if head.is_empty() {
        return None;
    }

    let (receiver, method) = match head.rsplit_once('.') {
        Some((r, m)) if !m.is_empty() => (slice_sub(source, r.trim()), slice_sub(source, m.trim())),
        _ => (SourceSlice::EMPTY, slice_sub(source, head)),
    };

    let mut arg_ids = Vec::new();
    let mut cursor = args_node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_zig_comment(c.kind_id(), k) {
                let expr_id = convert_node(arena, c, source);
                arg_ids.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(expr_id),
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let arguments = arena.push_children(&arg_ids);
    Some(arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: if is_builtin {
                CallSyntaxKind::Macro
            } else if receiver.is_empty() {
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
    ))
}

fn find_zig_import_literal<'a>(node: Node<'a>, source: &str, k: &ZigKinds) -> Option<Node<'a>> {
    let raw = node_text_trimmed(node, source);
    if !raw.contains("@import") {
        return None;
    }
    let builtin = find_descendant_by_kid(node, k.builtin_id)?;
    if node_text_trimmed(builtin, source) != "@import" {
        return None;
    }
    find_descendant_by_kid(node, k.string_lit)
}

fn find_var_decl_initializer<'a>(vdecl: Node<'a>, k: &ZigKinds) -> Option<Node<'a>> {
    let mut seen_eq = false;
    let mut cursor = vdecl.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if !c.is_named() && c.kind_id() == k.eq_tok {
                seen_eq = true;
            } else if seen_eq && c.is_named() && !is_zig_comment(c.kind_id(), k) {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn find_fn_return_type<'a>(proto: Node<'a>, k: &ZigKinds) -> Option<Node<'a>> {
    let mut seen_params = false;
    let mut cursor = proto.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.param_decl_list {
                seen_params = true;
            } else if seen_params && c.is_named() && !is_zig_comment(c.kind_id(), k) {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn find_descendant_by_kid<'a>(node: Node<'a>, target_kid: u16) -> Option<Node<'a>> {
    if target_kid == 0 {
        return None;
    }
    if node.kind_id() == target_kid {
        return Some(node);
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            if let Some(found) = find_descendant_by_kid(cursor.node(), target_kid) {
                return Some(found);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}
