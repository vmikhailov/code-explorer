//! Single-pass typed `u16 kind_id` Tree-sitter Rust CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside this module; the CST is dropped immediately before
//! returning `(UastArena, NodeId)`.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, extract_uast_modifiers, first_child_of_kind_id, node_text_trimmed, parse_tree,
    subslice_offset, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, SourceSlice, SyntaxListKind, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{RustKinds, kinds};

static RUST_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_rust::LANGUAGE.into());

ce_parser_sdk::define_node_kinds! {
    struct ExtraRustKinds {
        match_pattern => "match_pattern",
        ordered_field_declaration_list => "ordered_field_declaration_list",
    }
}

static EXTRA_RUST_KINDS: LazyLock<ExtraRustKinds> =
    LazyLock::new(|| ExtraRustKinds::from_language(&RUST_LANGUAGE));

/// Parses a Rust source file into a canonical [`UastArena`].
pub(crate) fn parse_rust_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&RUST_LANGUAGE, source, "rust")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(64));
    let root = convert_rust_file_to_uast(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_rust_file_to_uast(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    lower_item_sequence(arena, root, source, false, &mut kids);
    let children = arena.push_children(&kids);
    let doc_id = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc_id);
    arena.root = Some(doc_id);
    doc_id
}

#[inline]
fn is_rust_comment(nid: u16, k: &RustKinds) -> bool {
    nid == k.line_comment || nid == k.block_comment || nid == k.doc_comment
}

#[inline]
fn slice_sub(source: &str, sub: &str) -> SourceSlice {
    if sub.is_empty() {
        return SourceSlice::EMPTY;
    }
    let off = subslice_offset(source, sub);
    SourceSlice::new(off, off + sub.len())
}

fn subslice_span(source: &str, container: Node<'_>, sub: &str) -> TextSpan {
    let base = ts_node_span(container);
    if sub.is_empty() {
        return base;
    }
    let sub_start = subslice_offset(source, sub);
    let sub_end = sub_start + sub.len();
    let base_start = container.start_byte();
    if sub_start < base_start || sub_end > container.end_byte() {
        return base;
    }
    let mut line = base.start_line;
    let mut col = base.start_col;
    for b in source[base_start..sub_start].bytes() {
        if b == b'\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    let start_line = line;
    let start_col = col;
    for b in source[sub_start..sub_end].bytes() {
        if b == b'\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    TextSpan {
        start_byte: sub_start as u32,
        end_byte: sub_end as u32,
        start_line,
        start_col,
        end_line: line,
        end_col: col,
    }
}

fn is_rust_cfg_attr(attr: Node<'_>, source: &str) -> bool {
    let raw = node_text_trimmed(attr, source);
    let inner = raw
        .trim_start_matches("#!")
        .trim_start_matches('#')
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim();
    let head = inner
        .split(['(', '{'])
        .next()
        .unwrap_or(inner)
        .trim();
    let short = head.rsplit("::").next().unwrap_or(head).trim();
    short == "cfg" || short == "cfg_attr"
}

fn strip_rust_generics(raw: &str) -> &str {
    match raw.find('<') {
        Some(idx) => raw[..idx].trim(),
        None => raw.trim(),
    }
}

fn strip_rust_type_prefixes(mut s: &str) -> &str {
    loop {
        let prev = s;
        s = s.trim();
        if let Some(rest) = s.strip_prefix('&') {
            s = rest.trim_start();
            // Strip optional lifetime `'a` or `'_` after `&`
            if let Some(after_quote) = s.strip_prefix('\'') {
                let len = after_quote
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    .count();
                s = after_quote[len..].trim_start();
            }
            if let Some(rest) = s.strip_prefix("mut ") {
                s = rest;
            }
        } else if let Some(rest) = s.strip_prefix("*const ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("*mut ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("dyn ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("mut ") {
            s = rest;
        }
        if s == prev {
            break;
        }
    }
    s.trim()
}

fn rust_short_name(raw: &str) -> &str {
    let stripped = strip_rust_type_prefixes(raw);
    let clean = strip_rust_generics(stripped);
    clean.rsplit("::").next().unwrap_or(clean).trim()
}

fn extract_rust_modifiers(node: Node<'_>, source: &str, k: &RustKinds) -> SyntaxModifiers {
    let mut mods = extract_uast_modifiers(node, source);
    if let Some(fmods) = first_child_of_kind_id(node, k.function_modifiers) {
        let text = node_text_trimmed(fmods, source);
        for tok in text.split_whitespace() {
            match tok {
                "async" => mods.insert(SyntaxModifiers::ASYNC),
                "unsafe" => mods.insert(SyntaxModifiers::UNSAFE),
                "const" => mods.insert(SyntaxModifiers::CONST),
                "extern" => mods.insert(SyntaxModifiers::EXTERN),
                "default" => mods.insert(SyntaxModifiers::DEFAULT),
                _ => {}
            }
        }
    }
    if first_child_of_kind_id(node, k.mutable_specifier).is_some() {
        mods.insert(SyntaxModifiers::MUTABLE);
    }
    mods
}

fn classify_rust_type_ref_kind(node: Node<'_>, k: &RustKinds) -> TypeRefKind {
    let nid = node.kind_id();
    if nid == k.generic_type {
        TypeRefKind::Generic
    } else if nid == k.reference_type {
        TypeRefKind::Reference
    } else if nid == k.pointer_type {
        TypeRefKind::Pointer
    } else if nid == k.array_type {
        TypeRefKind::Array
    } else if nid == k.tuple_type {
        TypeRefKind::Tuple
    } else if nid == k.function_type {
        TypeRefKind::Function
    } else if nid == k.primitive_type {
        TypeRefKind::Predefined
    } else {
        TypeRefKind::Named
    }
}

fn alloc_type_ref(arena: &mut UastArena, node: Node<'_>, k: &RustKinds) -> NodeId {
    arena.alloc(
        ts_node_span(node),
        NodePayload::TypeReference {
            kind: classify_rust_type_ref_kind(node, k),
            name: ts_node_slice(node),
            type_args: NodeRange::EMPTY,
        },
    )
}

/// Walks direct children of a Rust container (`source_file`, `declaration_list`,
/// `field_declaration_list`, `enum_variant_list`), pairing preceding `attribute_item`s
/// with the declaration they annotate.
fn lower_item_sequence(
    arena: &mut UastArena,
    container: Node<'_>,
    source: &str,
    in_impl_or_trait: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = container.walk();
    if !cursor.goto_first_child() {
        return;
    }
    let mut pending_attrs: Vec<Node<'_>> = Vec::new();
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if !c.is_named() || is_rust_comment(cid, k) {
            if !cursor.goto_next_sibling() {
                break;
            }
            continue;
        }
        if cid == k.attribute_item {
            pending_attrs.push(c);
        } else if cid == k.inner_attribute_item {
            lower_attribute_node(arena, c, source, out);
        } else {
            let attrs = std::mem::take(&mut pending_attrs);
            lower_annotated_item(arena, c, source, &attrs, in_impl_or_trait, out);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    // Preserve any trailing unattached attributes
    for attr in pending_attrs {
        lower_attribute_node(arena, attr, source, out);
    }
}

fn lower_attribute_nodes(
    arena: &mut UastArena,
    attrs: &[Node<'_>],
    source: &str,
) -> NodeRange {
    if attrs.is_empty() {
        return NodeRange::EMPTY;
    }
    let mut out = Vec::new();
    for &attr in attrs {
        lower_attribute_node(arena, attr, source, &mut out);
    }
    arena.push_children(&out)
}

/// Lowers a Rust `#[...]` / `#![...]` attribute into one or more zero-copy `Annotation` nodes.
///
/// Expands `#[derive(A, B)]` into individual `Annotation { name: "A" }`, `Annotation { name: "B" }`
/// so `UniversalUastExtractor` and declarative `DecoratorRule`s match derives directly.
fn lower_attribute_node(
    arena: &mut UastArena,
    attr: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let span = ts_node_span(attr);
    let raw_full = node_text_trimmed(attr, source);
    let inner = raw_full
        .trim_start_matches("#!")
        .trim_start_matches('#')
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim();
    if inner.is_empty() {
        return;
    }
    let (attr_name, rest_opt) = match inner.find(['(', '{', '=']) {
        Some(idx) if inner.as_bytes()[idx] == b'=' => {
            (inner[..idx].trim(), Some(inner[idx + 1..].trim()))
        }
        Some(idx) => {
            let close = inner.rfind([')', '}']).unwrap_or(inner.len());
            let body = if close > idx {
                inner[idx + 1..close].trim()
            } else {
                ""
            };
            (inner[..idx].trim(), Some(body))
        }
        None => (inner, None),
    };
    let short = attr_name.rsplit("::").next().unwrap_or(attr_name).trim();
    if short.is_empty() {
        return;
    }

    if short == "derive" {
        if let Some(body) = rest_opt {
            for part in body.split(',') {
                let trait_raw = part.trim();
                if !trait_raw.is_empty() {
                    out.push(arena.alloc(
                        span,
                        NodePayload::Annotation {
                            name: slice_sub(source, trait_raw),
                            arguments: NodeRange::EMPTY,
                        },
                    ));
                }
            }
        }
        return;
    }

    if matches!(
        short,
        "cfg"
            | "cfg_attr"
            | "allow"
            | "deny"
            | "warn"
            | "forbid"
            | "non_exhaustive"
            | "default"
            | "inline"
            | "must_use"
    ) {
        let mut arg_ids = Vec::new();
        if matches!(short, "cfg" | "cfg_attr")
            && let Some(body) = rest_opt
            && !body.is_empty()
        {
            // Keep non-literal Argument wrapper so `hooks.rs` still detects `#[cfg(test)]`
            // without emitting stray string literals (e.g. `#[cfg(feature = "tls")]`).
            arg_ids.push(arena.alloc(
                subslice_span(source, attr, body),
                NodePayload::Argument {
                    name: SourceSlice::EMPTY,
                    expression: None,
                },
            ));
        }
        let arguments = arena.push_children(&arg_ids);
        out.push(arena.alloc(
            span,
            NodePayload::Annotation {
                name: slice_sub(source, short),
                arguments,
            },
        ));
        return;
    }

    let mut arg_ids = Vec::new();
    if let Some(body) = rest_opt {
        for part in split_top_level_commas(body) {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            if let Some((lhs, rhs)) = p.split_once('=') {
                let key = lhs.trim();
                let val = rhs.trim();
                let val_span = subslice_span(source, attr, val);
                let val_node = if val.starts_with('"') && val.ends_with('"') && val.len() >= 2 {
                    arena.alloc(
                        val_span,
                        NodePayload::LiteralExpression {
                            kind: LiteralSyntaxKind::String,
                            value: slice_sub(source, val),
                        },
                    )
                } else {
                    arena.alloc(
                        val_span,
                        NodePayload::IdentifierExpression {
                            name: slice_sub(source, val),
                            role: IdentifierRole::Symbol,
                        },
                    )
                };
                arg_ids.push(arena.alloc(
                    subslice_span(source, attr, p),
                    NodePayload::Argument {
                        name: slice_sub(source, key),
                        expression: Some(val_node),
                    },
                ));
            } else if p.starts_with('"') && p.ends_with('"') && p.len() >= 2 {
                let lit_span = subslice_span(source, attr, p);
                let lit = arena.alloc(
                    lit_span,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: slice_sub(source, p),
                    },
                );
                arg_ids.push(arena.alloc(
                    lit_span,
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(lit),
                    },
                ));
            } else {
                let id_span = subslice_span(source, attr, p);
                let id_node = arena.alloc(
                    id_span,
                    NodePayload::IdentifierExpression {
                        name: slice_sub(source, p),
                        role: IdentifierRole::Symbol,
                    },
                );
                arg_ids.push(arena.alloc(
                    id_span,
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(id_node),
                    },
                ));
            }
        }
    }
    let arguments = arena.push_children(&arg_ids);
    out.push(arena.alloc(
        span,
        NodePayload::Annotation {
            name: slice_sub(source, short),
            arguments,
        },
    ));
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
        } else {
            match b {
                b'"' => in_str = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = (depth - 1).max(0),
                b',' if depth == 0 => {
                    parts.push(&s[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    if start <= s.len() {
        parts.push(&s[start..]);
    }
    parts
}

fn lower_annotated_item(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    attrs: &[Node<'_>],
    in_impl_or_trait: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.mod_item {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let modifiers = extract_rust_modifiers(node, source, k);
        if let Some(body) = node.child_by_field_name("body") {
            let mut kids = Vec::new();
            for &attr in attrs {
                lower_attribute_node(arena, attr, source, &mut kids);
            }
            lower_item_sequence(arena, body, source, false, &mut kids);
            let children = arena.push_children(&kids);
            let ns_id = arena.alloc(
                span,
                NodePayload::NamespaceDeclaration {
                    name,
                    modifiers,
                    is_file_scoped: false,
                    children,
                },
            );
            arena.set_parents(children, ns_id);
            out.push(ns_id);
        } else {
            // External module declaration: `mod foo;`
            out.push(arena.alloc(
                span,
                NodePayload::ImportDeclaration {
                    source: name,
                    alias: SourceSlice::EMPTY,
                    modifiers,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
        return;
    }

    if nid == k.use_declaration || nid == k.extern_crate_declaration {
        let modifiers = extract_rust_modifiers(node, source, k);
        let is_reexport = modifiers.contains(SyntaxModifiers::PUBLIC);
        let arg = node
            .child_by_field_name("argument")
            .or_else(|| node.child_by_field_name("name"));
        let (imp_source, alias, is_wildcard) = match arg {
            Some(a) if a.kind_id() == k.use_as_clause => (
                a.child_by_field_name("path")
                    .map(ts_node_slice)
                    .unwrap_or_else(|| ts_node_slice(a)),
                a.child_by_field_name("alias")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                false,
            ),
            Some(a) if a.kind_id() == k.use_wildcard => {
                let raw = node_text_trimmed(a, source);
                let base = raw.trim_end_matches("::*").trim_end_matches('*').trim();
                (slice_sub(source, base), SourceSlice::EMPTY, true)
            }
            Some(a) => (ts_node_slice(a), SourceSlice::EMPTY, false),
            None => (SourceSlice::EMPTY, SourceSlice::EMPTY, false),
        };
        out.push(arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias,
                modifiers,
                is_reexport,
                is_wildcard,
                specifiers: NodeRange::EMPTY,
            },
        ));
        return;
    }

    if nid == k.struct_item
        || nid == k.enum_item
        || nid == k.trait_item
        || nid == k.type_item
        || nid == k.union_item
    {
        let kind = if nid == k.enum_item {
            TypeSyntaxKind::Enum
        } else if nid == k.trait_item {
            TypeSyntaxKind::Trait
        } else if nid == k.type_item {
            TypeSyntaxKind::TypeAlias
        } else if nid == k.union_item {
            TypeSyntaxKind::Union
        } else {
            TypeSyntaxKind::Struct
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let modifiers = extract_rust_modifiers(node, source, k);
        let annotations = lower_attribute_nodes(arena, attrs, source);

        let mut base_vec = Vec::new();
        if nid == k.trait_item
            && let Some(bounds) = node.child_by_field_name("bounds")
        {
            let mut bc = bounds.walk();
            if bc.goto_first_child() {
                loop {
                    let b = bc.node();
                    let bid = b.kind_id();
                    if bid == k.type_identifier
                        || bid == k.scoped_type_identifier
                        || bid == k.generic_type
                    {
                        let tr = alloc_type_ref(arena, b, k);
                        base_vec.push(arena.alloc(
                            ts_node_span(b),
                            NodePayload::BaseTypeClause {
                                type_ref: tr,
                                is_interface: false,
                            },
                        ));
                    }
                    if !bc.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let base_types = arena.push_children(&base_vec);

        let mut member_vec = Vec::new();
        if let Some(body) = node.child_by_field_name("body") {
            lower_item_sequence(arena, body, source, nid == k.trait_item, &mut member_vec);
        }
        let members = arena.push_children(&member_vec);

        let tid = arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind,
                name,
                modifiers,
                annotations,
                base_types,
                members,
            },
        );
        arena.set_parents(annotations, tid);
        arena.set_parents(base_types, tid);
        arena.set_parents(members, tid);
        out.push(tid);
        return;
    }

    if nid == k.impl_item {
        let target_raw = node
            .child_by_field_name("type")
            .map(|n| node_text_trimmed(n, source))
            .unwrap_or("");
        let target_short = rust_short_name(target_raw);
        let target_type = slice_sub(source, target_short);

        let trait_raw = node
            .child_by_field_name("trait")
            .map(|n| strip_rust_generics(node_text_trimmed(n, source)))
            .unwrap_or("");
        let trait_type = slice_sub(source, trait_raw);

        let annotations = lower_attribute_nodes(arena, attrs, source);
        let mut member_vec = Vec::new();
        if let Some(body) = node.child_by_field_name("body") {
            lower_item_sequence(arena, body, source, true, &mut member_vec);
        }
        let members = arena.push_children(&member_vec);

        let impl_id = arena.alloc(
            span,
            NodePayload::ImplDeclaration {
                target_type,
                trait_type,
                annotations,
                members,
            },
        );
        arena.set_parents(annotations, impl_id);
        arena.set_parents(members, impl_id);
        out.push(impl_id);
        return;
    }

    if nid == k.function_item || nid == k.function_signature_item || nid == k.macro_definition {
        let kind = if nid == k.macro_definition {
            FunctionSyntaxKind::Macro
        } else if in_impl_or_trait {
            FunctionSyntaxKind::Method
        } else {
            FunctionSyntaxKind::Function
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let modifiers = extract_rust_modifiers(node, source, k);
        let annotations = lower_attribute_nodes(arena, attrs, source);

        let mut param_ids = Vec::new();
        if let Some(pl) = node.child_by_field_name("parameters") {
            lower_rust_parameters(arena, pl, source, &mut param_ids);
        }
        let parameters = arena.push_children(&param_ids);
        let return_type = node
            .child_by_field_name("return_type")
            .map(|r| alloc_type_ref(arena, r, k));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source));

        let fn_id = arena.alloc(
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
        );
        arena.set_parents(annotations, fn_id);
        arena.set_parents(parameters, fn_id);
        if let Some(b) = body {
            arena.set_parent(b, fn_id);
        }
        out.push(fn_id);
        return;
    }

    if nid == k.field_declaration
        || nid == k.enum_variant
        || nid == k.const_item
        || nid == k.static_item
    {
        let kind = if nid == k.enum_variant {
            MemberSyntaxKind::EnumMember
        } else if nid == k.const_item {
            MemberSyntaxKind::Constant
        } else {
            MemberSyntaxKind::Field
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_rust_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut modifiers = extract_rust_modifiers(node, source, k);
        if nid == k.const_item {
            modifiers.insert(SyntaxModifiers::CONST);
        }
        if nid == k.static_item {
            modifiers.insert(SyntaxModifiers::STATIC);
        }
        let mut ann_vec = Vec::new();
        for &attr in attrs {
            lower_attribute_node(arena, attr, source, &mut ann_vec);
        }
        let mut variant_members = Vec::new();
        if nid == k.enum_variant
            && let Some(body) = node.child_by_field_name("body")
        {
            if body.kind_id() == EXTRA_RUST_KINDS.ordered_field_declaration_list {
                let mut bc = body.walk();
                if bc.goto_first_child() {
                    loop {
                        let c = bc.node();
                        if c.kind_id() == k.attribute_item && !is_rust_cfg_attr(c, source) {
                            lower_attribute_node(arena, c, source, &mut ann_vec);
                        }
                        if !bc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            } else if body.kind_id() == k.field_declaration_list {
                lower_item_sequence(arena, body, source, false, &mut variant_members);
            }
        }
        let annotations = arena.push_children(&ann_vec);
        let type_ref = node
            .child_by_field_name("type")
            .map(|t| alloc_type_ref(arena, t, k));
        let initializer = if !variant_members.is_empty() {
            let items = arena.push_children(&variant_members);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::Declarations,
                    items,
                },
            ))
        } else {
            node.child_by_field_name("value")
                .map(|v| convert_node(arena, v, source))
        };
        out.push(arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers,
                type_ref,
                initializer,
                annotations,
            },
        ));
        return;
    }

    for &attr in attrs {
        if !is_rust_cfg_attr(attr, source) {
            lower_attribute_node(arena, attr, source, out);
        }
    }
    out.push(convert_node(arena, node, source));
}

fn lower_single_rust_parameter(
    arena: &mut UastArena,
    c: Node<'_>,
    source: &str,
    k: &RustKinds,
) -> NodeId {
    let cid = c.kind_id();
    let pspan = ts_node_span(c);
    let ptext = node_text_trimmed(c, source);
    let passing_mode = if cid == k.self_parameter {
        ParameterPassingMode::Receiver
    } else if cid == k.variadic_parameter {
        ParameterPassingMode::VariadicArgs
    } else if ptext.contains("&mut ") {
        ParameterPassingMode::MutBorrow
    } else if ptext.contains('&') {
        ParameterPassingMode::RefBorrow
    } else {
        ParameterPassingMode::Value
    };
    let (name, pattern) = if cid == k.self_parameter {
        (
            first_child_of_kind_id(c, k.self_kw)
                .map(ts_node_slice)
                .unwrap_or_else(|| ts_node_slice(c)),
            None,
        )
    } else if let Some(pat) = c.child_by_field_name("pattern") {
        let pid = pat.kind_id();
        let raw = node_text_trimmed(pat, source);
        if pid == k.identifier || pid == k.self_kw || raw == "_" {
            (ts_node_slice(pat), None)
        } else if pid == k.mut_pattern {
            let clean = raw.trim_start_matches("mut ").trim();
            (slice_sub(source, clean), None)
        } else {
            (SourceSlice::EMPTY, Some(convert_node(arena, pat, source)))
        }
    } else {
        (
            first_rust_ident_child(c, k)
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY),
            None,
        )
    };
    let type_ref = c
        .child_by_field_name("type")
        .map(|t| alloc_type_ref(arena, t, k));
    arena.alloc(
        pspan,
        NodePayload::ParameterDeclaration {
            name,
            modifiers: extract_rust_modifiers(c, source, k),
            passing_mode,
            type_ref,
            default_value: None,
            pattern,
            annotations: NodeRange::EMPTY,
        },
    )
}

fn lower_rust_parameters(
    arena: &mut UastArena,
    params: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = params.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if cid == k.parameter || cid == k.self_parameter || cid == k.variadic_parameter {
            out.push(lower_single_rust_parameter(arena, c, source, k));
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

    if nid == k.block || nid == k.async_block || nid == k.unsafe_block {
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        let mut pending_attrs: Vec<Node<'_>> = Vec::new();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if is_rust_comment(cid, k) {
                    has_comment = true;
                } else if cid == k.attribute_item {
                    pending_attrs.push(c);
                } else if c.is_named() {
                    let attrs = std::mem::take(&mut pending_attrs);
                    if !attrs.is_empty()
                        || cid == k.function_item
                        || cid == k.struct_item
                        || cid == k.enum_item
                        || cid == k.trait_item
                        || cid == k.impl_item
                        || cid == k.mod_item
                        || cid == k.use_declaration
                        || cid == k.const_item
                        || cid == k.static_item
                    {
                        lower_annotated_item(arena, c, source, &attrs, false, &mut stmts);
                    } else {
                        stmts.push(convert_node(arena, c, source));
                    }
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

    if nid == k.let_declaration {
        let name = node
            .child_by_field_name("pattern")
            .map(|p| {
                let raw = node_text_trimmed(p, source);
                slice_sub(source, raw.trim_start_matches("mut ").trim())
            })
            .unwrap_or(SourceSlice::EMPTY);
        let modifiers = extract_rust_modifiers(node, source, k);
        let type_ref = node
            .child_by_field_name("type")
            .map(|t| alloc_type_ref(arena, t, k));
        let val_node = node.child_by_field_name("value");
        let alt_node = node.child_by_field_name("alternative");
        let initializer = match (val_node, alt_node) {
            (Some(v), Some(a)) => {
                let vid = convert_node(arena, v, source);
                let aid = convert_node(arena, a, source);
                let items = arena.push_children(&[vid, aid]);
                Some(arena.alloc(
                    span,
                    NodePayload::SyntaxList {
                        kind: SyntaxListKind::General,
                        items,
                    },
                ))
            }
            (Some(v), None) => Some(convert_node(arena, v, source)),
            (None, Some(a)) => Some(convert_node(arena, a, source)),
            (None, None) => None,
        };
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers,
                is_global: false,
                type_ref,
                initializer,
            },
        );
    }

    if nid == k.if_expression {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source));
        let else_branch = node.child_by_field_name("alternative").map(|alt| {
            if alt.kind_id() == k.else_clause {
                let mut ac = alt.walk();
                if ac.goto_first_child() {
                    loop {
                        let sub = ac.node();
                        if sub.is_named() && !is_rust_comment(sub.kind_id(), k) {
                            return convert_node(arena, sub, source);
                        }
                        if !ac.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            convert_node(arena, alt, source)
        });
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

    if nid == k.for_expression || nid == k.while_expression || nid == k.loop_expression {
        let condition = node
            .child_by_field_name("condition")
            .or_else(|| node.child_by_field_name("value"))
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source));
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

    if nid == k.match_expression {
        let condition = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        let body = node.child_by_field_name("body").map(|mb| {
            let mut arms = Vec::new();
            let mut has_comment = false;
            let mut cursor = mb.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if is_rust_comment(c.kind_id(), k) {
                        has_comment = true;
                    } else if c.is_named() {
                        arms.push(convert_node(arena, c, source));
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            let statements = arena.push_children(&arms);
            arena.alloc(
                ts_node_span(mb),
                NodePayload::BlockStatement {
                    statements,
                    has_comment,
                },
            )
        });
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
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

    if nid == k.match_arm {
        let mut guard_nodes = Vec::new();
        let condition = node.child_by_field_name("pattern").map(|pat| {
            if pat.kind_id() == EXTRA_RUST_KINDS.match_pattern {
                lower_rust_match_pattern(arena, pat, source, k, &mut guard_nodes)
            } else {
                convert_node(arena, pat, source)
            }
        });
        let val_id = node
            .child_by_field_name("value")
            .map(|val| convert_node(arena, val, source));
        let body = if guard_nodes.is_empty() {
            val_id
        } else {
            if let Some(vid) = val_id {
                guard_nodes.push(vid);
            }
            let statements = arena.push_children(&guard_nodes);
            let bid = arena.alloc(
                span,
                NodePayload::BlockStatement {
                    statements,
                    has_comment: false,
                },
            );
            arena.set_parents(statements, bid);
            Some(bid)
        };
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Branch,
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

    if nid == EXTRA_RUST_KINDS.match_pattern {
        let mut guard_nodes = Vec::new();
        let pat_id = lower_rust_match_pattern(arena, node, source, k, &mut guard_nodes);
        if guard_nodes.is_empty() {
            return pat_id;
        }
        guard_nodes.insert(0, pat_id);
        let items = arena.push_children(&guard_nodes);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        );
    }

    if nid == k.break_expression || nid == k.continue_expression || nid == k.empty_statement {
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: if nid == k.empty_statement {
                    ControlFlowKind::NoOp
                } else {
                    ControlFlowKind::Branch
                },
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

    if nid == k.return_expression {
        let mut expr = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_rust_comment(c.kind_id(), k) {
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

    if nid == k.call_expression {
        return lower_rust_call(arena, node, source, k);
    }

    if nid == k.macro_invocation {
        return lower_rust_macro_invocation(arena, node, source, k);
    }

    if nid == k.closure_expression {
        let mut param_ids = Vec::new();
        if let Some(pl) = node.child_by_field_name("parameters") {
            let mut cursor = pl.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    let cid = c.kind_id();
                    if c.is_named() && !is_rust_comment(cid, k) {
                        if cid == k.parameter {
                            param_ids.push(lower_single_rust_parameter(arena, c, source, k));
                        } else if cid == k.identifier || cid == k.mut_pattern {
                            let (p_name, p_mods) = if cid == k.mut_pattern {
                                let inner = first_rust_ident_child(c, k)
                                    .map(ts_node_slice)
                                    .unwrap_or_else(|| {
                                        let raw_p = node_text_trimmed(c, source);
                                        let rest = raw_p
                                            .strip_prefix("mut")
                                            .map(str::trim_start)
                                            .unwrap_or(raw_p);
                                        let off = ce_parser_sdk::subslice_offset(source, rest);
                                        SourceSlice::new(off, off + rest.len())
                                    });
                                (inner, SyntaxModifiers::MUTABLE)
                            } else {
                                (ts_node_slice(c), SyntaxModifiers::NONE)
                            };
                            param_ids.push(arena.alloc(
                                ts_node_span(c),
                                NodePayload::ParameterDeclaration {
                                    name: p_name,
                                    modifiers: p_mods,
                                    passing_mode: ParameterPassingMode::Value,
                                    type_ref: None,
                                    default_value: None,
                                    pattern: None,
                                    annotations: NodeRange::EMPTY,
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
        let parameters = arena.push_children(&param_ids);
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source));
        let is_async = node_text_trimmed(node, source).starts_with("async");
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async,
                parameters,
                body,
            },
        );
    }

    if nid == k.field_expression {
        let object = node
            .child_by_field_name("value")
            .map(|o| convert_node(arena, o, source));
        let member = node
            .child_by_field_name("field")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(span, NodePayload::MemberAccessExpression { object, member });
    }

    if nid == k.index_expression {
        let mut named = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_rust_comment(c.kind_id(), k) {
                    named.push(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let object = named.first().map(|o| convert_node(arena, *o, source));
        let index = named.get(1).map(|i| convert_node(arena, *i, source));
        return arena.alloc(span, NodePayload::IndexExpression { object, index });
    }

    if nid == k.binary_expression {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|l| convert_node(arena, l, source));
        let right = node
            .child_by_field_name("right")
            .map(|r| convert_node(arena, r, source));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.unary_expression
        || nid == k.await_expression
        || nid == k.reference_expression
        || nid == k.try_expression
    {
        let operator = if nid == k.await_expression {
            let raw = node_text_trimmed(node, source);
            raw.rfind("await")
                .map(|i| slice_sub(source, &raw[i..i + "await".len()]))
                .unwrap_or(SourceSlice::EMPTY)
        } else if nid == k.reference_expression {
            let raw = node_text_trimmed(node, source);
            if raw.starts_with('&') {
                slice_sub(source, &raw[..1])
            } else {
                SourceSlice::EMPTY
            }
        } else if nid == k.try_expression {
            let raw = node_text_trimmed(node, source);
            if raw.ends_with('?') {
                slice_sub(source, &raw[raw.len() - 1..])
            } else {
                SourceSlice::EMPTY
            }
        } else {
            node.child_by_field_name("operator")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY)
        };
        let operand = node
            .child_by_field_name("value")
            .or_else(|| {
                let mut cursor = node.walk();
                if cursor.goto_first_child() {
                    loop {
                        let c = cursor.node();
                        let cid = c.kind_id();
                        if c.is_named()
                            && cid != k.mutable_specifier
                            && !is_rust_comment(cid, k)
                        {
                            return Some(c);
                        }
                        if !cursor.goto_next_sibling() {
                            break;
                        }
                    }
                }
                None
            })
            .map(|o| convert_node(arena, o, source));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression { operator, operand },
        );
    }

    if nid == k.assignment_expression || nid == k.compound_assignment_expr {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|l| convert_node(arena, l, source));
        let right = node
            .child_by_field_name("right")
            .map(|r| convert_node(arena, r, source));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.parenthesized_expression {
        let mut inner = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_rust_comment(c.kind_id(), k) {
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

    if nid == k.type_cast_expression {
        let expression = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        let target_type = node
            .child_by_field_name("type")
            .map(|t| alloc_type_ref(arena, t, k));
        return arena.alloc(
            span,
            NodePayload::TypeCastExpression {
                expression,
                target_type,
            },
        );
    }

    if nid == k.array_expression || nid == k.tuple_expression || nid == k.struct_expression {
        let coll_kind = if nid == k.tuple_expression {
            CollectionSyntaxKind::Tuple
        } else if nid == k.struct_expression {
            CollectionSyntaxKind::Object
        } else {
            CollectionSyntaxKind::Array
        };
        let mut elems = Vec::new();
        let src_container = if nid == k.struct_expression {
            node.child_by_field_name("body").unwrap_or(node)
        } else {
            node
        };
        let mut cursor = src_container.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_rust_comment(c.kind_id(), k) {
                    if c.kind_id() == k.field_initializer {
                        let key = c
                            .child_by_field_name("field")
                            .map(ts_node_slice)
                            .unwrap_or(SourceSlice::EMPTY);
                        let value = c
                            .child_by_field_name("value")
                            .map(|v| convert_node(arena, v, source));
                        elems.push(arena.alloc(
                            ts_node_span(c),
                            NodePayload::KeyValueExpression { key, value },
                        ));
                    } else {
                        elems.push(convert_node(arena, c, source));
                    }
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
                kind: coll_kind,
                elements,
            },
        );
    }

    if nid == k.string_literal
        || nid == k.raw_string_literal
        || nid == k.char_literal
        || nid == k.integer_literal
        || nid == k.float_literal
        || nid == k.boolean_literal
    {
        let lit_kind = if nid == k.raw_string_literal {
            LiteralSyntaxKind::RawString
        } else if nid == k.char_literal {
            LiteralSyntaxKind::Char
        } else if nid == k.integer_literal {
            LiteralSyntaxKind::Integer
        } else if nid == k.float_literal {
            LiteralSyntaxKind::Float
        } else if nid == k.boolean_literal {
            LiteralSyntaxKind::Boolean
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

    if nid == k.identifier
        || nid == k.field_identifier
        || nid == k.type_identifier
        || nid == k.scoped_identifier
        || nid == k.self_kw
        || nid == k.super_kw
    {
        let role = if nid == k.self_kw {
            IdentifierRole::SelfRef
        } else if nid == k.super_kw {
            IdentifierRole::SuperRef
        } else if nid == k.type_identifier {
            IdentifierRole::Type
        } else if nid == k.field_identifier {
            IdentifierRole::Member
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

    if nid == k.expression_statement {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_rust_comment(c.kind_id(), k) {
                    return convert_node(arena, c, source);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_rust_comment(c.kind_id(), k) {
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

fn lower_rust_call(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RustKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let func_node = node.child_by_field_name("function");
    let (call_kind, callee, receiver, method) = if let Some(func) = func_node {
        let callee_id = convert_node(arena, func, source);
        let unwrapped = if func.kind_id() == k.generic_function {
            func.child_by_field_name("function").unwrap_or(func)
        } else {
            func
        };
        let uid = unwrapped.kind_id();
        if uid == k.field_expression {
            let recv = unwrapped
                .child_by_field_name("value")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let meth = unwrapped
                .child_by_field_name("field")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            (CallSyntaxKind::Method, Some(callee_id), recv, meth)
        } else if uid == k.scoped_identifier {
            let recv = unwrapped
                .child_by_field_name("path")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let meth = unwrapped
                .child_by_field_name("name")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            (CallSyntaxKind::Function, Some(callee_id), recv, meth)
        } else {
            (
                CallSyntaxKind::Function,
                Some(callee_id),
                SourceSlice::EMPTY,
                ts_node_slice(unwrapped),
            )
        }
    } else {
        (
            CallSyntaxKind::Function,
            None,
            SourceSlice::EMPTY,
            SourceSlice::EMPTY,
        )
    };

    let mut arg_ids = Vec::new();
    if let Some(arg_list) = node.child_by_field_name("arguments") {
        let mut cursor = arg_list.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_rust_comment(c.kind_id(), k) {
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
    }
    let arguments = arena.push_children(&arg_ids);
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

fn lower_rust_macro_invocation(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RustKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let macro_node = node.child_by_field_name("macro");
    let (callee, receiver, method) = if let Some(mn) = macro_node {
        let callee_id = convert_node(arena, mn, source);
        if mn.kind_id() == k.scoped_identifier {
            let recv = mn
                .child_by_field_name("path")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let meth = mn
                .child_by_field_name("name")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            (Some(callee_id), recv, meth)
        } else {
            (Some(callee_id), SourceSlice::EMPTY, ts_node_slice(mn))
        }
    } else {
        (None, SourceSlice::EMPTY, SourceSlice::EMPTY)
    };

    let meth_str = method.as_trimmed(source);
    let recv_norm = receiver.as_trimmed(source).trim_start_matches("::").trim();
    if meth_str == "matches" && (recv_norm.is_empty() || recv_norm == "std" || recv_norm == "core")
    {
        let mut pattern_arg_ids = Vec::new();
        let mut non_pattern_lits = Vec::new();
        if let Some(tt) = first_child_of_kind_id(node, k.token_tree) {
            collect_matches_macro_args(
                arena,
                tt,
                source,
                k,
                &mut pattern_arg_ids,
                &mut non_pattern_lits,
            );
        }
        let arguments = arena.push_children(&pattern_arg_ids);
        let call_id = arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Macro,
                semantics: CallValueSemantics::None,
                callee,
                receiver,
                method,
                arguments,
            },
        );
        if non_pattern_lits.is_empty() {
            return call_id;
        }
        non_pattern_lits.push(call_id);
        let items = arena.push_children(&non_pattern_lits);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        );
    }

    // Extract string/char literals (including nested token trees) & top-level identifiers inside
    // the macro's `token_tree` so `sqlx::query!("SELECT ...")`, `diesel::table! { users ... }`,
    // and nested macros like `futures::ready!(trace!("..."))` are preserved in UAST.
    let mut arg_ids = Vec::new();
    if let Some(tt) = first_child_of_kind_id(node, k.token_tree) {
        collect_macro_token_tree_args(arena, tt, source, k, true, &mut arg_ids);
    }
    let arguments = arena.push_children(&arg_ids);
    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Macro,
            semantics: CallValueSemantics::None,
            callee,
            receiver,
            method,
            arguments,
        },
    )
}

fn lower_rust_match_pattern(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RustKinds,
    guard_out: &mut Vec<NodeId>,
) -> NodeId {
    let span = ts_node_span(node);
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            let is_guard = cursor.field_name() == Some("condition");
            if c.is_named() && !is_rust_comment(cid, k) {
                if is_guard {
                    guard_out.push(convert_node(arena, c, source));
                } else {
                    let is_direct_non_string_lit = cid == k.char_literal
                        || cid == k.integer_literal
                        || cid == k.boolean_literal;
                    if !is_direct_non_string_lit {
                        kids.push(convert_node(arena, c, source));
                    }
                }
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

fn collect_matches_macro_args(
    arena: &mut UastArena,
    tt: Node<'_>,
    source: &str,
    k: &RustKinds,
    pattern_arg_ids: &mut Vec<NodeId>,
    non_pattern_lits: &mut Vec<NodeId>,
) {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Scrutinee,
        Pattern,
        Guard,
    }

    let mut section = Section::Scrutinee;
    let mut cursor = tt.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        match section {
            Section::Scrutinee => {
                if cid != k.token_tree && !c.is_named() && node_text_trimmed(c, source) == "," {
                    section = Section::Pattern;
                } else if cid == k.token_tree {
                    collect_token_tree_literals(arena, c, source, k, non_pattern_lits);
                } else if cid == k.string_literal
                    || cid == k.raw_string_literal
                    || cid == k.char_literal
                {
                    non_pattern_lits.push(convert_node(arena, c, source));
                }
            }
            Section::Pattern => {
                if cid != k.identifier && !c.is_named() && node_text_trimmed(c, source) == "if" {
                    section = Section::Guard;
                } else if cid == k.token_tree {
                    collect_macro_token_tree_args(arena, c, source, k, false, pattern_arg_ids);
                } else if cid == k.string_literal
                    || cid == k.raw_string_literal
                    || cid == k.char_literal
                    || cid == k.identifier
                    || cid == k.scoped_identifier
                {
                    let expr_id = convert_node(arena, c, source);
                    pattern_arg_ids.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::Argument {
                            name: SourceSlice::EMPTY,
                            expression: Some(expr_id),
                        },
                    ));
                }
            }
            Section::Guard => {
                if cid == k.token_tree {
                    collect_token_tree_literals(arena, c, source, k, non_pattern_lits);
                } else if cid == k.string_literal
                    || cid == k.raw_string_literal
                    || cid == k.char_literal
                {
                    non_pattern_lits.push(convert_node(arena, c, source));
                }
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn collect_token_tree_literals(
    arena: &mut UastArena,
    tt: Node<'_>,
    source: &str,
    k: &RustKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = tt.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if cid == k.token_tree {
            collect_token_tree_literals(arena, c, source, k, out);
        } else if cid == k.string_literal
            || cid == k.raw_string_literal
            || cid == k.char_literal
        {
            out.push(convert_node(arena, c, source));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn is_rust_macro_call_keyword(name: &str) -> bool {
    matches!(
        name,
        "if" | "else"
            | "while"
            | "for"
            | "loop"
            | "match"
            | "fn"
            | "pub"
            | "struct"
            | "enum"
            | "trait"
            | "impl"
            | "type"
            | "use"
            | "mod"
            | "where"
            | "return"
            | "let"
            | "in"
            | "as"
            | "ref"
            | "mut"
            | "move"
            | "async"
            | "unsafe"
            | "const"
            | "static"
            | "extern"
            | "break"
            | "continue"
            | "crate"
            | "self"
            | "super"
            | "Some"
            | "None"
            | "Ok"
            | "Err"
    )
}

fn collect_macro_token_tree_args(
    arena: &mut UastArena,
    tt: Node<'_>,
    source: &str,
    k: &RustKinds,
    top_level: bool,
    arg_ids: &mut Vec<NodeId>,
) {
    let mut children: Vec<Node<'_>> = Vec::new();
    let mut cursor = tt.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if !is_rust_comment(c.kind_id(), k) {
            children.push(c);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }

    let mut i = 0usize;
    while i < children.len() {
        let c = children[i];
        let cid = c.kind_id();
        if cid == k.token_tree {
            let tt_raw = node_text_trimmed(c, source);
            if tt_raw.starts_with('(') && i > 0 {
                // Skip optional turbofish `::<...>` immediately before `(`.
                let mut fn_idx = i - 1;
                if node_text_trimmed(children[fn_idx], source) == ">" {
                    let mut angle_depth = 0i32;
                    let mut scan = fn_idx;
                    let mut found_turbo = None;
                    loop {
                        let tok = node_text_trimmed(children[scan], source);
                        if tok == ">" {
                            angle_depth += 1;
                        } else if tok == "<" {
                            angle_depth -= 1;
                            if angle_depth == 0
                                && scan >= 2
                                && node_text_trimmed(children[scan - 1], source) == "::"
                            {
                                found_turbo = Some(scan - 2);
                                break;
                            }
                        }
                        if scan == 0 {
                            break;
                        }
                        scan -= 1;
                    }
                    if let Some(ti) = found_turbo {
                        fn_idx = ti;
                    }
                }
                let prev = children[fn_idx];
                let prev_id = prev.kind_id();
                let is_ident = prev_id == k.identifier || prev_id == k.field_identifier;
                let adjacent = prev.end_byte() == c.start_byte() || fn_idx < i - 1;
                let preceded_by_fn_kw =
                    fn_idx >= 1 && node_text_trimmed(children[fn_idx - 1], source) == "fn";
                let mname = node_text_trimmed(prev, source);
                if is_ident
                    && adjacent
                    && !preceded_by_fn_kw
                    && !mname.is_empty()
                    && !is_rust_macro_call_keyword(mname)
                {
                    let (call_kind, receiver) = if fn_idx >= 2
                        && node_text_trimmed(children[fn_idx - 1], source) == "."
                    {
                        let dot_start = children[fn_idx - 1].start_byte();
                        let mut rstart = fn_idx - 2;
                        while rstart > 0 {
                            if children[rstart].kind_id() == k.token_tree
                                && node_text_trimmed(children[rstart], source).starts_with('(')
                            {
                                rstart -= 1;
                            } else if rstart >= 2
                                && node_text_trimmed(children[rstart - 1], source) == "."
                            {
                                rstart -= 2;
                            } else {
                                break;
                            }
                        }
                        let start_byte = children[rstart].start_byte();
                        let recv_slice = if start_byte < dot_start {
                            SourceSlice::new(start_byte, dot_start)
                        } else {
                            SourceSlice::EMPTY
                        };
                        (CallSyntaxKind::Method, recv_slice)
                    } else if fn_idx >= 2
                        && node_text_trimmed(children[fn_idx - 1], source) == "::"
                    {
                        let sep_start = children[fn_idx - 1].start_byte();
                        let mut rstart = fn_idx - 2;
                        while rstart >= 2
                            && node_text_trimmed(children[rstart - 1], source) == "::"
                        {
                            rstart -= 2;
                        }
                        let start_byte = children[rstart].start_byte();
                        let recv_slice = if start_byte < sep_start {
                            SourceSlice::new(start_byte, sep_start)
                        } else {
                            SourceSlice::EMPTY
                        };
                        (CallSyntaxKind::Function, recv_slice)
                    } else {
                        (CallSyntaxKind::Function, SourceSlice::EMPTY)
                    };
                    let mut inner_args = Vec::new();
                    collect_macro_token_tree_args(arena, c, source, k, false, &mut inner_args);
                    let arguments = arena.push_children(&inner_args);
                    let call_id = arena.alloc(
                        ts_node_span(prev),
                        NodePayload::CallExpression {
                            kind: call_kind,
                            semantics: CallValueSemantics::None,
                            callee: None,
                            receiver,
                            method: ts_node_slice(prev),
                            arguments,
                        },
                    );
                    arg_ids.push(arena.alloc(
                        ts_node_span(prev),
                        NodePayload::Argument {
                            name: SourceSlice::EMPTY,
                            expression: Some(call_id),
                        },
                    ));
                    i += 1;
                    continue;
                }
            }
            collect_macro_token_tree_args(arena, c, source, k, false, arg_ids);
        } else if cid == k.string_literal
            || cid == k.raw_string_literal
            || cid == k.char_literal
            || (top_level && (cid == k.identifier || cid == k.scoped_identifier))
        {
            let expr_id = convert_node(arena, c, source);
            arg_ids.push(arena.alloc(
                ts_node_span(c),
                NodePayload::Argument {
                    name: SourceSlice::EMPTY,
                    expression: Some(expr_id),
                },
            ));
        }
        i += 1;
    }
}

fn first_rust_ident_child<'a>(node: Node<'a>, k: &RustKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.identifier
                || cid == k.type_identifier
                || cid == k.field_identifier
                || cid == k.self_kw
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
    fn closure_unit_tuple_pattern_does_not_emit_parameter() {
        let src = r#"
fn build(x: Result<(), ()>) {
    let _ = x.map(|()| 1);
    let _ = x.map(|a: (), mut b| b);
}
"#;
        let (arena, root) = parse_rust_to_uast(src).expect("parse Rust");
        let mut closure_params = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::LambdaExpression { parameters, .. } = &n.payload
            {
                let mut names = Vec::new();
                for &pid in arena.children_of(*parameters) {
                    if let Some(pn) = arena.get(pid)
                        && let NodePayload::ParameterDeclaration { name, .. } = &pn.payload
                    {
                        names.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                }
                closure_params.push(names);
            }
            true
        });
        assert_eq!(closure_params.len(), 2);
        assert!(
            closure_params[0].is_empty(),
            "unit tuple_pattern `|()|` must not emit ParameterDeclaration, got {:?}",
            closure_params[0]
        );
        assert_eq!(closure_params[1], vec!["a", "b"]);
    }

    #[test]
    fn extra_rust_node_kinds_resolve() {
        let missing = EXTRA_RUST_KINDS.unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved extra Rust node kinds: {missing:?}"
        );
    }

    #[test]
    fn match_arm_guards_pattern_literals_attr_spans_and_nested_macros() {
        let src = r#"
#[serde(rename_all = "camelCase")]
pub enum Stream<S, T> {
    Plain(#[pin] S),
    Tls(#[pin] T),
}

fn check(r: Result<usize, std::io::Error>) {
    #[project]
    match r {
        Ok(0) => {}
        Err(ref e) if e.is_ready() => {
            outer!(a, b, c, d, e, f, inner!("nested_msg"));
        }
        _ => {}
    }
}
"#;
        let (arena, root) = parse_rust_to_uast(src).expect("parse Rust");
        let mut anns = Vec::new();
        let mut has_guard_call = false;
        let mut has_ok_zero = false;
        let mut has_nested_macro_str = false;
        let mut camel_span = None;
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::Annotation { name, .. } => {
                        anns.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::CallExpression { method, .. }
                        if arena.slice_trimmed(*method, src) == "is_ready" =>
                    {
                        has_guard_call = true;
                    }
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::Integer,
                        value,
                    } if arena.slice_trimmed(*value, src) == "0" => {
                        has_ok_zero = true;
                    }
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value,
                    } => {
                        let v = arena.slice_trimmed(*value, src);
                        if v == "\"nested_msg\"" {
                            has_nested_macro_str = true;
                        } else if v == "\"camelCase\"" {
                            camel_span = Some(n.span);
                        }
                    }
                    _ => {}
                }
            }
            true
        });
        assert!(anns.iter().filter(|a| a.as_str() == "pin").count() == 2, "anns={anns:?}");
        assert!(anns.contains(&"project".to_owned()), "anns={anns:?}");
        assert!(has_guard_call, "match arm guard `e.is_ready()` must be lowered");
        assert!(has_ok_zero, "pattern literal `Ok(0)` must be lowered");
        assert!(has_nested_macro_str, "nested macro string literal must be extracted past 6 args");
        let cs = camel_span.expect("camelCase literal span");
        assert_eq!(cs.start_col, 21, "literal span must start at `\"camelCase\"`, not attr start");
        assert_eq!(cs.end_col, 32);
    }

    #[test]
    fn cfg_builtin_attrs_derive_paths_destructured_params_and_matches_macro() {
        let src = r#"
#[cfg(feature = "tls")]
mod encryption {}

#[cfg(test)]
mod unit_checks {}

#[derive(serde::Deserialize, clap::Parser, Debug)]
#[must_use = "use this config"]
pub struct Config {
    pub host: String,
}

async fn handler(self: Pin<&mut Self>, ctx: Ctx, Path(slug): Path<String>, mut req: Req) -> bool {
    matches!(slug.as_str(), "alpha" | "beta")
}
"#;
        let (arena, root) = parse_rust_to_uast(src).expect("parse Rust");
        let mut anns = Vec::new();
        let mut cfg_arg_spans = Vec::new();
        let mut string_lits = Vec::new();
        let mut param_names = Vec::new();
        let mut has_param_pattern = false;

        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::Annotation { name, arguments } => {
                        let an = arena.slice_trimmed(*name, src).to_owned();
                        if an == "cfg" {
                            for &aid in arena.children_of(*arguments) {
                                if let Some(an_node) = arena.get(aid) {
                                    cfg_arg_spans
                                        .push(an_node.span.slice().as_trimmed(src).to_owned());
                                }
                            }
                        }
                        anns.push(an);
                    }
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value,
                    } => {
                        string_lits.push(arena.slice_trimmed(*value, src).to_owned());
                    }
                    NodePayload::ParameterDeclaration { name, pattern, .. } => {
                        param_names.push(arena.slice_trimmed(*name, src).to_owned());
                        if pattern.is_some() {
                            has_param_pattern = true;
                        }
                    }
                    _ => {}
                }
            }
            true
        });

        assert!(anns.contains(&"serde::Deserialize".to_owned()), "anns={anns:?}");
        assert!(anns.contains(&"clap::Parser".to_owned()), "anns={anns:?}");
        assert!(anns.contains(&"Debug".to_owned()), "anns={anns:?}");
        assert!(anns.contains(&"must_use".to_owned()), "anns={anns:?}");
        assert!(
            cfg_arg_spans.iter().any(|s| s.contains("test")),
            "#[cfg(test)] arg span must remain inspectable by hooks.rs, got {cfg_arg_spans:?}"
        );
        assert_eq!(
            string_lits,
            vec!["\"alpha\"", "\"beta\""],
            "cfg/must_use must not emit string literals, while matches!(...) literals must stay intact"
        );
        assert_eq!(param_names, vec!["self", "ctx", "", "req"]);
        assert!(has_param_pattern, "destructured parameter must populate pattern");
    }

    #[test]
    fn ref_mut_impl_target_strips_prefixes_and_macro_token_tree_extracts_calls() {
        let src = r#"
pub struct Deserializer<R>(R);

impl<'de, 'a, R> MyTrait for &'a mut Deserializer<R> {
    fn deserialize_any(self) {
        let _ = tri!(self.parse_whitespace());
        let _ = tri!(self.read.parse_str(&mut self.buf));
        check_recursion! {
            self.eat_char();
            let _ = SeqAccess::new(self);
        }
    }
}
"#;
        let (arena, root) = parse_rust_to_uast(src).expect("parse Rust");
        let mut impl_targets = Vec::new();
        let mut calls: Vec<(String, String)> = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::ImplDeclaration { target_type, .. } => {
                        impl_targets.push(arena.slice_trimmed(*target_type, src).to_owned());
                    }
                    NodePayload::CallExpression {
                        receiver, method, ..
                    } => {
                        calls.push((
                            arena.slice_trimmed(*receiver, src).to_owned(),
                            arena.slice_trimmed(*method, src).to_owned(),
                        ));
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(impl_targets, vec!["Deserializer"]);
        assert!(calls.contains(&("self".into(), "parse_whitespace".into())), "calls={calls:?}");
        assert!(calls.contains(&("self.read".into(), "parse_str".into())), "calls={calls:?}");
        assert!(calls.contains(&("self".into(), "eat_char".into())), "calls={calls:?}");
        assert!(calls.contains(&("SeqAccess".into(), "new".into())), "calls={calls:?}");
    }
}
