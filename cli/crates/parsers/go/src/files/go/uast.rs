//! Single-pass typed `u16 kind_id` Tree-sitter Go CST -> [`UastArena`] converter.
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
    ParameterPassingMode, SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{GoKinds, kinds};

static GO_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_go::LANGUAGE.into());

/// Parses a Go source file into a canonical [`UastArena`].
pub(crate) fn parse_go_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&GO_LANGUAGE, source, "go")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(64));
    let root = convert_go_file_to_uast(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_go_file_to_uast(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                lower_top_level_or_decl(arena, c, source, true, &mut kids);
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
fn go_visibility_modifier(name: &str) -> SyntaxModifiers {
    match name.chars().next() {
        Some(c) if c.is_uppercase() => SyntaxModifiers::PUBLIC,
        _ => SyntaxModifiers::INTERNAL,
    }
}

#[inline]
fn slice_sub(source: &str, sub: &str) -> SourceSlice {
    if sub.is_empty() {
        return SourceSlice::EMPTY;
    }
    let off = subslice_offset(source, sub);
    SourceSlice::new(off, off + sub.len())
}

fn classify_go_type_ref_kind(node: Node<'_>, k: &GoKinds) -> TypeRefKind {
    let nid = node.kind_id();
    if nid == k.pointer_type {
        TypeRefKind::Pointer
    } else if nid == k.slice_type {
        TypeRefKind::Slice
    } else if nid == k.array_type {
        TypeRefKind::Array
    } else if nid == k.channel_type {
        TypeRefKind::Channel
    } else if nid == k.function_type {
        TypeRefKind::Function
    } else if nid == k.generic_type {
        TypeRefKind::Generic
    } else {
        TypeRefKind::Named
    }
}

fn alloc_type_ref(arena: &mut UastArena, node: Node<'_>, k: &GoKinds) -> NodeId {
    arena.alloc(
        ts_node_span(node),
        NodePayload::TypeReference {
            kind: classify_go_type_ref_kind(node, k),
            name: ts_node_slice(node),
            type_args: NodeRange::EMPTY,
        },
    )
}

fn lower_top_level_or_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    is_global: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let nid = node.kind_id();

    if nid == k.import_declaration {
        lower_import_declaration(arena, node, source, out);
        return;
    }
    if nid == k.type_declaration {
        lower_type_declaration(arena, node, source, out);
        return;
    }
    if nid == k.const_declaration {
        lower_const_declaration(arena, node, source, out);
        return;
    }
    if nid == k.var_declaration {
        lower_var_declaration(arena, node, source, is_global, out);
        return;
    }
    if nid == k.short_var_declaration {
        lower_short_var_declaration(arena, node, source, out);
        return;
    }

    out.push(convert_node(arena, node, source));
}

fn lower_import_declaration(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut stack = vec![node];
    while let Some(cur) = stack.pop() {
        let cid = cur.kind_id();
        if cid == k.import_spec {
            let alias_node = cur.child_by_field_name("name");
            let alias = alias_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
            let is_wildcard = alias_node.is_some_and(|n| node_text_trimmed(n, source) == ".");
            let imp_source = cur
                .child_by_field_name("path")
                .or_else(|| first_child_of_kind_id(cur, k.interpreted_string_literal))
                .or_else(|| first_child_of_kind_id(cur, k.raw_string_literal))
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            out.push(arena.alloc(
                ts_node_span(cur),
                NodePayload::ImportDeclaration {
                    source: imp_source,
                    alias,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard,
                    specifiers: NodeRange::EMPTY,
                },
            ));
            continue;
        }
        let mut children = Vec::new();
        let mut cursor = cur.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && (c.kind_id() == k.import_spec || c.kind_id() == k.import_spec_list)
                {
                    children.push(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        for c in children.into_iter().rev() {
            stack.push(c);
        }
    }
}

fn lower_type_declaration(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let spec = cursor.node();
        let sid = spec.kind_id();
        if sid == k.type_spec || sid == k.type_alias {
            out.push(lower_type_spec(arena, spec, source, sid == k.type_alias));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_type_spec(
    arena: &mut UastArena,
    spec: Node<'_>,
    source: &str,
    is_alias: bool,
) -> NodeId {
    let k = kinds();
    let span = ts_node_span(spec);
    let name_node = spec
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(spec, k.type_identifier));
    let name_str = name_node.map(|n| node_text_trimmed(n, source)).unwrap_or("");
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let modifiers = go_visibility_modifier(name_str);

    let type_node = spec.child_by_field_name("type");
    let mut base_vec = Vec::new();
    let mut member_vec = Vec::new();

    let kind = if is_alias {
        TypeSyntaxKind::TypeAlias
    } else if let Some(tn) = type_node {
        let tid = tn.kind_id();
        if tid == k.struct_type {
            lower_struct_body(arena, tn, source, &mut base_vec, &mut member_vec);
            TypeSyntaxKind::Struct
        } else if tid == k.interface_type {
            lower_interface_body(arena, tn, source, &mut base_vec, &mut member_vec);
            TypeSyntaxKind::Interface
        } else {
            TypeSyntaxKind::TypeAlias
        }
    } else {
        TypeSyntaxKind::Struct
    };

    let base_types = arena.push_children(&base_vec);
    let members = arena.push_children(&member_vec);
    let id = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind,
            name,
            modifiers,
            annotations: NodeRange::EMPTY,
            base_types,
            members,
        },
    );
    arena.set_parents(base_types, id);
    arena.set_parents(members, id);
    id
}

fn lower_struct_body(
    arena: &mut UastArena,
    struct_node: Node<'_>,
    source: &str,
    out_bases: &mut Vec<NodeId>,
    out_members: &mut Vec<NodeId>,
) {
    let k = kinds();
    let Some(field_list) = first_child_of_kind_id(struct_node, k.field_declaration_list) else {
        return;
    };
    let mut cursor = field_list.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.field_declaration {
            let fspan = ts_node_span(child);
            let type_node = child.child_by_field_name("type");
            let tag_node = child.child_by_field_name("tag");

            let mut field_names = Vec::new();
            let mut fc = child.walk();
            if fc.goto_first_child() {
                loop {
                    let fn_node = fc.node();
                    if fn_node.kind_id() == k.field_identifier {
                        field_names.push(fn_node);
                    }
                    if !fc.goto_next_sibling() {
                        break;
                    }
                }
            }

            if field_names.is_empty() {
                // Embedded struct (anonymous field) -> BaseTypeClause
                if let Some(tn) = type_node {
                    let clean_slice = extract_clean_go_type_slice(tn, source);
                    let tr = arena.alloc(
                        ts_node_span(tn),
                        NodePayload::TypeReference {
                            kind: classify_go_type_ref_kind(tn, k),
                            name: clean_slice,
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    out_bases.push(arena.alloc(
                        fspan,
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface: false,
                        },
                    ));
                }
            } else {
                for fname_node in field_names {
                    let fname_str = node_text_trimmed(fname_node, source);
                    let mods = go_visibility_modifier(fname_str);
                    let type_ref = type_node.map(|tn| alloc_type_ref(arena, tn, k));
                    let annotations = if let Some(tag) = tag_node {
                        let tag_lit = arena.alloc(
                            ts_node_span(tag),
                            NodePayload::LiteralExpression {
                                kind: LiteralSyntaxKind::RawString,
                                value: ts_node_slice(tag),
                            },
                        );
                        let args = arena.push_children(&[tag_lit]);
                        let ann = arena.alloc(
                            ts_node_span(tag),
                            NodePayload::Annotation {
                                name: ts_node_slice(tag),
                                arguments: args,
                            },
                        );
                        arena.push_children(&[ann])
                    } else {
                        NodeRange::EMPTY
                    };
                    out_members.push(arena.alloc(
                        fspan,
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Field,
                            name: ts_node_slice(fname_node),
                            modifiers: mods,
                            type_ref,
                            initializer: None,
                            annotations,
                        },
                    ));
                }
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_interface_body(
    arena: &mut UastArena,
    iface_node: Node<'_>,
    source: &str,
    out_bases: &mut Vec<NodeId>,
    out_members: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = iface_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        let cid = child.kind_id();
        if cid == k.method_elem {
            let mspan = ts_node_span(child);
            let name_node = child
                .child_by_field_name("name")
                .or_else(|| first_child_of_kind_id(child, k.field_identifier));
            let name_str = name_node.map(|n| node_text_trimmed(n, source)).unwrap_or("");
            let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
            let mut param_ids = Vec::new();
            if let Some(pl) = child.child_by_field_name("parameters") {
                lower_parameter_list(arena, pl, source, false, &mut param_ids);
            }
            let parameters = arena.push_children(&param_ids);
            let return_type = child
                .child_by_field_name("result")
                .map(|r| alloc_type_ref(arena, r, k));
            out_members.push(arena.alloc(
                mspan,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Method,
                    name,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: go_visibility_modifier(name_str),
                    annotations: NodeRange::EMPTY,
                    parameters,
                    return_type,
                    body: None,
                },
            ));
        } else if cid == k.type_elem || cid == k.type_identifier || cid == k.qualified_type {
            let clean_slice = extract_clean_go_type_slice(child, source);
            if !clean_slice.is_empty() {
                let tr = arena.alloc(
                    ts_node_span(child),
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Named,
                        name: clean_slice,
                        type_args: NodeRange::EMPTY,
                    },
                );
                out_bases.push(arena.alloc(
                    ts_node_span(child),
                    NodePayload::BaseTypeClause {
                        type_ref: tr,
                        is_interface: true,
                    },
                ));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_const_declaration(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.const_spec {
            lower_const_or_var_spec(arena, child, source, true, true, out);
        } else if child.is_named() && child.kind_id() != k.comment {
            lower_const_declaration(arena, child, source, out);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_var_declaration(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    is_global: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.var_spec {
            lower_const_or_var_spec(arena, child, source, false, is_global, out);
        } else if child.kind_id() == k.var_spec_list {
            lower_var_declaration(arena, child, source, is_global, out);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_const_or_var_spec(
    arena: &mut UastArena,
    spec: Node<'_>,
    source: &str,
    is_const: bool,
    is_global: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let span = ts_node_span(spec);
    let type_node = spec.child_by_field_name("type");

    let mut names = Vec::new();
    let mut values = Vec::new();
    let mut passed_eq = false;
    let mut sc = spec.walk();
    if sc.goto_first_child() {
        loop {
            let part = sc.node();
            let pid = part.kind_id();
            if pid == k.eq {
                passed_eq = true;
            } else if !passed_eq && pid == k.identifier {
                names.push(part);
            } else if pid == k.expression_list {
                passed_eq = true;
                let mut ec = part.walk();
                if ec.goto_first_child() {
                    loop {
                        let en = ec.node();
                        if en.is_named() && en.kind_id() != k.comment {
                            values.push(en);
                        }
                        if !ec.goto_next_sibling() {
                            break;
                        }
                    }
                }
            } else if passed_eq && part.is_named() && pid != k.comment {
                values.push(part);
            }
            if !sc.goto_next_sibling() {
                break;
            }
        }
    }

    for (i, name_node) in names.into_iter().enumerate() {
        let nstr = node_text_trimmed(name_node, source);
        let mut mods = go_visibility_modifier(nstr);
        if is_const {
            mods.insert(SyntaxModifiers::CONST);
        }
        if is_global {
            mods.insert(SyntaxModifiers::STATIC);
        }
        let type_ref = type_node.map(|tn| alloc_type_ref(arena, tn, k));
        let initializer = values.get(i).map(|v| convert_node(arena, *v, source));
        if is_const {
            out.push(arena.alloc(
                span,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Constant,
                    name: ts_node_slice(name_node),
                    modifiers: mods,
                    type_ref,
                    initializer,
                    annotations: NodeRange::EMPTY,
                },
            ));
        } else {
            out.push(arena.alloc(
                span,
                NodePayload::VariableDeclaration {
                    name: ts_node_slice(name_node),
                    modifiers: mods,
                    is_global,
                    type_ref,
                    initializer,
                },
            ));
        }
    }
}

fn lower_short_var_declaration(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let span = ts_node_span(node);
    let mut names = Vec::new();
    if let Some(left) = node.child_by_field_name("left") {
        if left.kind_id() == k.expression_list {
            let mut lc = left.walk();
            if lc.goto_first_child() {
                loop {
                    let ln = lc.node();
                    if ln.kind_id() == k.identifier {
                        names.push(ln);
                    }
                    if !lc.goto_next_sibling() {
                        break;
                    }
                }
            }
        } else if left.kind_id() == k.identifier {
            names.push(left);
        }
    }
    let mut values = Vec::new();
    if let Some(right) = node.child_by_field_name("right") {
        if right.kind_id() == k.expression_list {
            let mut rc = right.walk();
            if rc.goto_first_child() {
                loop {
                    let rn = rc.node();
                    if rn.is_named() && rn.kind_id() != k.comment {
                        values.push(rn);
                    }
                    if !rc.goto_next_sibling() {
                        break;
                    }
                }
            }
        } else if right.is_named() {
            values.push(right);
        }
    }

    if names.is_empty() {
        return;
    }

    // If RHS is a single multi-return call expression (e.g. `res, err := doWork()`), attach it
    // only to the first binding so the call is never duplicated in the UAST!
    for (i, name_node) in names.into_iter().enumerate() {
        let initializer = values.get(i).map(|v| convert_node(arena, *v, source));
        out.push(arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name: ts_node_slice(name_node),
                modifiers: SyntaxModifiers::NONE,
                is_global: false,
                type_ref: None,
                initializer,
            },
        ));
    }
}

fn lower_parameter_list(
    arena: &mut UastArena,
    param_list: Node<'_>,
    _source: &str,
    is_receiver: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = param_list.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        let cid = child.kind_id();
        if cid == k.parameter_declaration || cid == k.variadic_parameter_declaration {
            let pspan = ts_node_span(child);
            let passing_mode = if is_receiver {
                ParameterPassingMode::Receiver
            } else if cid == k.variadic_parameter_declaration {
                ParameterPassingMode::VariadicArgs
            } else {
                ParameterPassingMode::Value
            };
            let type_node = child.child_by_field_name("type");
            let mut names = Vec::new();
            let mut pc = child.walk();
            if pc.goto_first_child() {
                loop {
                    let pn = pc.node();
                    if pn.kind_id() == k.identifier {
                        names.push(pn);
                    }
                    if !pc.goto_next_sibling() {
                        break;
                    }
                }
            }
            if names.is_empty() {
                let type_ref = type_node.map(|tn| alloc_type_ref(arena, tn, k));
                out.push(arena.alloc(
                    pspan,
                    NodePayload::ParameterDeclaration {
                        name: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        passing_mode,
                        type_ref,
                        default_value: None,
                        pattern: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            } else {
                for n in names {
                    let type_ref = type_node.map(|tn| alloc_type_ref(arena, tn, k));
                    out.push(arena.alloc(
                        pspan,
                        NodePayload::ParameterDeclaration {
                            name: ts_node_slice(n),
                            modifiers: SyntaxModifiers::NONE,
                            passing_mode,
                            type_ref,
                            default_value: None,
                            pattern: None,
                            annotations: NodeRange::EMPTY,
                        },
                    ));
                }
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn extract_clean_go_type_slice(type_node: Node<'_>, source: &str) -> SourceSlice {
    let raw = node_text_trimmed(type_node, source);
    let s = raw.trim_start_matches('*').trim();
    let clean = match s.find('[') {
        Some(idx) => s[..idx].trim(),
        None => s,
    };
    slice_sub(source, clean)
}

fn extract_go_receiver_type_slice(receiver: Node<'_>, source: &str) -> SourceSlice {
    let k = kinds();
    let mut cursor = receiver.walk();
    if !cursor.goto_first_child() {
        return SourceSlice::EMPTY;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.parameter_declaration
            && let Some(t) = child.child_by_field_name("type")
        {
            return extract_clean_go_type_slice(t, source);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    SourceSlice::EMPTY
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.package_clause {
        let name = first_child_of_kind_id(node, k.package_identifier)
            .or_else(|| node.child_by_field_name("name"))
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

    if nid == k.function_declaration || nid == k.method_declaration {
        let is_method = nid == k.method_declaration;
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_go_ident_child(node, k));
        let name_str = name_node.map(|n| node_text_trimmed(n, source)).unwrap_or("");
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let receiver_type = if is_method {
            node.child_by_field_name("receiver")
                .map(|r| extract_go_receiver_type_slice(r, source))
                .unwrap_or(SourceSlice::EMPTY)
        } else {
            SourceSlice::EMPTY
        };

        let mut param_ids = Vec::new();
        if is_method && let Some(recv) = node.child_by_field_name("receiver") {
            lower_parameter_list(arena, recv, source, true, &mut param_ids);
        }
        if let Some(pl) = node.child_by_field_name("parameters") {
            lower_parameter_list(arena, pl, source, false, &mut param_ids);
        }
        let parameters = arena.push_children(&param_ids);
        let return_type = node
            .child_by_field_name("result")
            .map(|r| alloc_type_ref(arena, r, k));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source));

        let fn_id = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: if is_method {
                    FunctionSyntaxKind::Method
                } else {
                    FunctionSyntaxKind::Function
                },
                name,
                receiver_type,
                modifiers: go_visibility_modifier(name_str),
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
        return fn_id;
    }

    if nid == k.block {
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.comment {
                    has_comment = true;
                } else if c.is_named() {
                    lower_top_level_or_decl(arena, c, source, false, &mut stmts);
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

    if nid == k.if_statement {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|e| convert_node(arena, e, source));
        let mut extra = Vec::new();
        if let Some(init) = node.child_by_field_name("initializer") {
            lower_top_level_or_decl(arena, init, source, false, &mut extra);
        }
        let children = arena.push_children(&extra);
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
                children,
            },
        );
    }

    if nid == k.for_statement {
        let body_node = node.child_by_field_name("body");
        let body_id = body_node.map(|b| b.id());
        let body = body_node.map(|b| convert_node(arena, b, source));
        let mut condition = None;
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && Some(c.id()) != body_id && c.kind_id() != k.comment {
                    if c.kind_id() == k.for_clause {
                        if let Some(cond) = c.child_by_field_name("condition") {
                            condition = Some(convert_node(arena, cond, source));
                        }
                        if let Some(init) = c.child_by_field_name("initializer") {
                            lower_top_level_or_decl(arena, init, source, false, &mut extra);
                        }
                        if let Some(upd) = c.child_by_field_name("update") {
                            extra.push(convert_node(arena, upd, source));
                        }
                    } else if c.kind_id() == k.range_clause {
                        if let Some(right) = c.child_by_field_name("right") {
                            let right_id = convert_node(arena, right, source);
                            let mut left_idents = Vec::new();
                            if let Some(left) = c.child_by_field_name("left") {
                                if left.kind_id() == k.expression_list {
                                    let mut lc = left.walk();
                                    if lc.goto_first_child() {
                                        loop {
                                            let ln = lc.node();
                                            if ln.kind_id() == k.identifier {
                                                left_idents.push(ln);
                                            }
                                            if !lc.goto_next_sibling() {
                                                break;
                                            }
                                        }
                                    }
                                } else if left.kind_id() == k.identifier {
                                    left_idents.push(left);
                                }
                            }
                            if left_idents.len() == 2
                                && node_text_trimmed(left_idents[1], source) != "_"
                            {
                                let idx_expr = arena.alloc(
                                    ts_node_span(right),
                                    NodePayload::IndexExpression {
                                        object: Some(right_id),
                                        index: None,
                                    },
                                );
                                extra.push(arena.alloc(
                                    ts_node_span(c),
                                    NodePayload::VariableDeclaration {
                                        name: ts_node_slice(left_idents[1]),
                                        modifiers: SyntaxModifiers::NONE,
                                        is_global: false,
                                        type_ref: None,
                                        initializer: Some(idx_expr),
                                    },
                                ));
                            } else {
                                extra.push(right_id);
                            }
                        }
                    } else if condition.is_none() {
                        condition = Some(convert_node(arena, c, source));
                    } else {
                        extra.push(convert_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&extra);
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
                children,
            },
        );
    }

    if nid == k.expression_switch_statement
        || nid == k.type_switch_statement
        || nid == k.select_statement
    {
        let mut cases = Vec::new();
        let mut extra = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.comment {
                    has_comment = true;
                } else if cid == k.expression_case
                    || cid == k.type_case
                    || cid == k.communication_case
                    || cid == k.default_case
                {
                    cases.push(convert_node(arena, c, source));
                } else if c.is_named() {
                    extra.push(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let case_range = arena.push_children(&cases);
        let switch_body = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: case_range,
                has_comment,
            },
        );
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
                is_async: false,
                condition: None,
                body: Some(switch_body),
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.expression_case
        || nid == k.type_case
        || nid == k.communication_case
        || nid == k.default_case
    {
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.comment {
                    has_comment = true;
                } else if c.is_named() {
                    lower_top_level_or_decl(arena, c, source, false, &mut stmts);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let statements = arena.push_children(&stmts);
        return arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements,
                has_comment,
            },
        );
    }

    if nid == k.go_statement || nid == k.defer_statement {
        let is_go = nid == k.go_statement;
        let mut body = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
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
                kind: if is_go {
                    ControlFlowKind::Goroutine
                } else {
                    ControlFlowKind::Defer
                },
                is_async: is_go,
                condition: None,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.break_statement
        || nid == k.continue_statement
        || nid == k.goto_statement
        || nid == k.fallthrough_statement
        || nid == k.empty_statement
    {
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

    if nid == k.return_statement {
        let mut exprs = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    if c.kind_id() == k.expression_list {
                        let mut ec = c.walk();
                        if ec.goto_first_child() {
                            loop {
                                let en = ec.node();
                                if en.is_named() && en.kind_id() != k.comment {
                                    exprs.push(convert_node(arena, en, source));
                                }
                                if !ec.goto_next_sibling() {
                                    break;
                                }
                            }
                        }
                    } else {
                        exprs.push(convert_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let expression = if exprs.len() == 1 {
            Some(exprs[0])
        } else if !exprs.is_empty() {
            let items = arena.push_children(&exprs);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::Expressions,
                    items,
                },
            ))
        } else {
            None
        };
        return arena.alloc(span, NodePayload::ReturnStatement { expression });
    }

    if nid == k.call_expression {
        let func_node = node.child_by_field_name("function");
        let (call_kind, callee, receiver, method) = if let Some(func) = func_node {
            let callee_id = convert_node(arena, func, source);
            if func.kind_id() == k.selector_expression {
                let recv = func
                    .child_by_field_name("operand")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let meth = func
                    .child_by_field_name("field")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                (CallSyntaxKind::Method, Some(callee_id), recv, meth)
            } else {
                (
                    CallSyntaxKind::Function,
                    Some(callee_id),
                    SourceSlice::EMPTY,
                    ts_node_slice(func),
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
                    if c.is_named() && c.kind_id() != k.comment {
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
        return arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: call_kind,
                semantics: CallValueSemantics::None,
                callee,
                receiver,
                method,
                arguments,
            },
        );
    }

    if nid == k.func_literal {
        let mut param_ids = Vec::new();
        if let Some(pl) = node.child_by_field_name("parameters") {
            lower_parameter_list(arena, pl, source, false, &mut param_ids);
        }
        let parameters = arena.push_children(&param_ids);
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

    if nid == k.selector_expression {
        let object = node
            .child_by_field_name("operand")
            .map(|o| convert_node(arena, o, source));
        let member = node
            .child_by_field_name("field")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(span, NodePayload::MemberAccessExpression { object, member });
    }

    if nid == k.index_expression {
        let object = node
            .child_by_field_name("operand")
            .map(|o| convert_node(arena, o, source));
        let index = node
            .child_by_field_name("index")
            .map(|i| convert_node(arena, i, source));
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

    if nid == k.unary_expression {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let operand = node
            .child_by_field_name("operand")
            .map(|o| convert_node(arena, o, source));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression { operator, operand },
        );
    }

    if nid == k.assignment_statement {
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
                if c.is_named() && c.kind_id() != k.comment {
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

    if nid == k.composite_literal {
        let type_node = node.child_by_field_name("type");
        let coll_kind = match type_node.map(|t| t.kind_id()) {
            Some(tid) if tid == k.slice_type || tid == k.array_type => CollectionSyntaxKind::Array,
            Some(tid) if tid == k.map_type => CollectionSyntaxKind::Map,
            _ => CollectionSyntaxKind::Object,
        };
        let mut elems = Vec::new();
        if let Some(body) = node.child_by_field_name("body") {
            let mut cursor = body.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named() && c.kind_id() != k.comment {
                        elems.push(convert_node(arena, c, source));
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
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

    if nid == k.literal_value {
        let mut elems = Vec::new();
        let mut has_keyed = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    if c.kind_id() == k.keyed_element {
                        has_keyed = true;
                    }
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
                kind: if has_keyed {
                    CollectionSyntaxKind::Object
                } else {
                    CollectionSyntaxKind::Array
                },
                elements,
            },
        );
    }

    if nid == k.keyed_element {
        let mut named = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    named.push(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let key = named.first().map(|n| ts_node_slice(*n)).unwrap_or(SourceSlice::EMPTY);
        let value = named.get(1).map(|n| convert_node(arena, *n, source));
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value });
    }

    if nid == k.type_conversion_expression || nid == k.type_assertion_expression {
        let expression = node
            .child_by_field_name("operand")
            .map(|o| convert_node(arena, o, source));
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

    if nid == k.interpreted_string_literal
        || nid == k.raw_string_literal
        || nid == k.rune_literal
        || nid == k.int_literal
        || nid == k.float_literal
        || nid == k.true_lit
        || nid == k.false_lit
        || nid == k.nil_lit
    {
        let lit_kind = if nid == k.raw_string_literal {
            LiteralSyntaxKind::RawString
        } else if nid == k.rune_literal {
            LiteralSyntaxKind::Char
        } else if nid == k.int_literal {
            LiteralSyntaxKind::Integer
        } else if nid == k.float_literal {
            LiteralSyntaxKind::Float
        } else if nid == k.true_lit || nid == k.false_lit {
            LiteralSyntaxKind::Boolean
        } else if nid == k.nil_lit {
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

    if nid == k.identifier || nid == k.field_identifier || nid == k.type_identifier {
        let role = if nid == k.type_identifier {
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

    if nid == k.expression_statement || nid == k.literal_element || nid == k.variadic_argument {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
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
            if c.is_named() && c.kind_id() != k.comment {
                lower_top_level_or_decl(arena, c, source, false, &mut kids);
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

fn first_go_ident_child<'a>(node: Node<'a>, k: &GoKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.identifier
                || cid == k.package_identifier
                || cid == k.type_identifier
                || cid == k.field_identifier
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
    fn package_level_grouped_and_single_vars_are_static_and_interface_methods_preserved() {
        let src = r#"package cron

var singleVar = 1

var (
	seconds = 59
	Minutes = 60
)

type Schedule interface {
	Next(t int) int
}

func run() {
	var localSingle = 1
	var (
		localGrouped = 2
	)
	_ = localSingle + localGrouped
}
"#;
        let (arena, root) = parse_go_to_uast(src).expect("parse Go");
        let mut vars = Vec::new();
        let mut iface_methods = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::VariableDeclaration {
                        name,
                        modifiers,
                        is_global,
                        ..
                    } => {
                        vars.push((
                            arena.slice_trimmed(*name, src).to_owned(),
                            *is_global,
                            modifiers.contains(SyntaxModifiers::STATIC),
                            modifiers.contains(SyntaxModifiers::PUBLIC),
                        ));
                    }
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Method,
                        name,
                        ..
                    } => {
                        iface_methods.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });

        assert_eq!(
            vars,
            vec![
                ("singleVar".to_owned(), true, true, false),
                ("seconds".to_owned(), true, true, false),
                ("Minutes".to_owned(), true, true, true),
                ("localSingle".to_owned(), false, false, false),
                ("localGrouped".to_owned(), false, false, false),
            ]
        );
        assert_eq!(iface_methods, vec!["Next"]);
    }
}
