//! Single-pass typed `u16 kind_id` Tree-sitter Python CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside this module (and sibling `kinds.rs`); the CST is dropped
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

use super::kinds::kinds;

static PYTHON_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_python::LANGUAGE.into());

/// Parses a Python source buffer (`.py`, `.pyi`) into a canonical [`UastArena`].
pub(crate) fn parse_python_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&PYTHON_LANGUAGE, source, "python")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(64));
    let root = convert_module(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_module(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                lower_stmt_into(arena, c, source, false, true, &mut kids);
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

fn lower_stmt_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_class: bool,
    is_top_level: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let nid = node.kind_id();

    if nid == k.import_statement {
        lower_import_statement(arena, node, out);
        return;
    }
    if nid == k.import_from_statement {
        out.push(lower_import_from(arena, node, source));
        return;
    }
    if nid == k.decorated_definition {
        out.push(lower_decorated_definition(arena, node, source, in_class));
        return;
    }
    if nid == k.class_definition {
        out.push(lower_class_definition(arena, node, source, Vec::new()));
        return;
    }
    if nid == k.function_definition {
        out.push(lower_function_definition(
            arena,
            node,
            source,
            in_class,
            Vec::new(),
        ));
        return;
    }
    if nid == k.expression_statement
        && let Some(assign) = first_child_of_kind_id(node, k.assignment)
    {
        if in_class {
            if assign.child_by_field_name("right").is_some() {
                out.push(lower_class_field(arena, assign, source));
                return;
            }
        } else if is_top_level
            && let Some(left) = assign.child_by_field_name("left")
            && left.kind_id() == k.identifier
        {
            out.push(lower_var_assignment(arena, assign, source, true));
            return;
        }
    }
    out.push(convert_node(arena, node, source, in_class));
}

fn lower_import_statement(arena: &mut UastArena, node: Node<'_>, out: &mut Vec<NodeId>) {
    let k = kinds();
    let span = ts_node_span(node);
    let mut emitted = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.dotted_name {
                out.push(arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: ts_node_slice(c),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
                emitted = true;
            } else if cid == k.aliased_import {
                let imp_src = c
                    .child_by_field_name("name")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let alias = c
                    .child_by_field_name("alias")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ImportDeclaration {
                        source: imp_src,
                        alias,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
                emitted = true;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    if !emitted {
        let imp_src = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        out.push(arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_src,
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
    }
}

fn lower_import_from(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let mod_node = node
        .child_by_field_name("module_name")
        .or_else(|| first_child_of_kind_id(node, k.relative_import));
    let mod_id = mod_node.map(|n| n.id());
    let imp_source = mod_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);

    let mut is_wildcard = false;
    let mut alias = SourceSlice::EMPTY;
    let mut spec_ids = Vec::new();

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if c.is_named() && cid != k.comment && Some(c.id()) != mod_id {
                if cid == k.wildcard_import {
                    is_wildcard = true;
                } else if cid == k.aliased_import {
                    if alias.is_empty() {
                        alias = c
                            .child_by_field_name("alias")
                            .map(ts_node_slice)
                            .unwrap_or(SourceSlice::EMPTY);
                    }
                    if let Some(n) = c.child_by_field_name("name") {
                        spec_ids.push(arena.alloc(
                            ts_node_span(n),
                            NodePayload::IdentifierExpression {
                                name: ts_node_slice(n),
                                role: IdentifierRole::Symbol,
                            },
                        ));
                    }
                } else {
                    spec_ids.push(convert_node(arena, c, source, false));
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let specifiers = arena.push_children(&spec_ids);
    arena.alloc(
        span,
        NodePayload::ImportDeclaration {
            source: imp_source,
            alias,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard,
            specifiers,
        },
    )
}

fn lower_decorated_definition(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_class: bool,
) -> NodeId {
    let k = kinds();
    let mut dec_ids = Vec::new();
    let mut def_node = None;

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.decorator {
                dec_ids.push(lower_decorator(arena, c, source));
            } else if cid == k.class_definition || cid == k.function_definition {
                def_node = Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    if let Some(def) = def_node {
        if def.kind_id() == k.class_definition {
            return lower_class_definition(arena, def, source, dec_ids);
        }
        return lower_function_definition(arena, def, source, in_class, dec_ids);
    }

    let items = arena.push_children(&dec_ids);
    arena.alloc(
        ts_node_span(node),
        NodePayload::SyntaxList {
            kind: SyntaxListKind::Attributes,
            items,
        },
    )
}

fn lower_decorator(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let mut name = SourceSlice::EMPTY;
    let mut arg_ids = Vec::new();

    if let Some(call) = first_child_of_kind_id(node, k.call) {
        if let Some(func) = call.child_by_field_name("function") {
            name = ts_node_slice(func);
        }
        if let Some(args) = call.child_by_field_name("arguments") {
            lower_call_arguments(arena, args, source, &mut arg_ids);
        }
    } else if let Some(expr) = node.named_child(0) {
        name = ts_node_slice(expr);
    }

    let arguments = arena.push_children(&arg_ids);
    arena.alloc(span, NodePayload::Annotation { name, arguments })
}

fn lower_class_definition(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    mut dec_ids: Vec<NodeId>,
) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.identifier));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_str = name.as_trimmed(source);

    let mut mods = python_visibility_modifier(name_str);
    let mut base_ids = Vec::new();
    let mut kwarg_ids = Vec::new();

    if let Some(supers) = node.child_by_field_name("superclasses") {
        let mut cursor = supers.walk();
        if cursor.goto_first_child() {
            loop {
                let arg = cursor.node();
                let aid = arg.kind_id();
                if aid == k.identifier || aid == k.attribute {
                    let raw = node_text_trimmed(arg, source);
                    if !raw.is_empty() && raw != "object" {
                        let tr = arena.alloc(
                            ts_node_span(arg),
                            NodePayload::TypeReference {
                                kind: TypeRefKind::Named,
                                name: ts_node_slice(arg),
                                type_args: NodeRange::EMPTY,
                            },
                        );
                        base_ids.push(arena.alloc(
                            ts_node_span(arg),
                            NodePayload::BaseTypeClause {
                                type_ref: tr,
                                is_interface: false,
                            },
                        ));
                    }
                } else if aid == k.subscript
                    && let Some(val) = arg.child_by_field_name("value")
                {
                    let tr = arena.alloc(
                        ts_node_span(arg),
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Generic,
                            name: ts_node_slice(val),
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    base_ids.push(arena.alloc(
                        ts_node_span(arg),
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface: false,
                        },
                    ));
                } else if aid == k.keyword_argument
                    && let (Some(kn), Some(val)) = (
                        arg.child_by_field_name("name"),
                        arg.child_by_field_name("value"),
                    )
                {
                    let val_id = convert_node(arena, val, source, false);
                    let arg_id = arena.alloc(
                        ts_node_span(arg),
                        NodePayload::Argument {
                            name: ts_node_slice(kn),
                            expression: Some(val_id),
                        },
                    );
                    if node_text_trimmed(kn, source) == "table" {
                        // Preserve `class Hero(SQLModel, table=True)` as a class annotation.
                        let args = arena.push_children(&[arg_id]);
                        dec_ids.push(arena.alloc(
                            ts_node_span(arg),
                            NodePayload::Annotation {
                                name: ts_node_slice(kn),
                                arguments: args,
                            },
                        ));
                    } else {
                        kwarg_ids.push(arg_id);
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    // Check if class inherits from ABC / Protocol
    for &bid in &base_ids {
        if let Some(bn) = arena.get(bid)
            && let NodePayload::BaseTypeClause { type_ref, .. } = &bn.payload
            && let Some(trn) = arena.get(*type_ref)
            && let NodePayload::TypeReference { name: bname, .. } = &trn.payload
        {
            let b = bname.as_trimmed(source);
            let leaf = b.rsplit('.').next().unwrap_or(b);
            if leaf == "ABC" || leaf == "ABCMeta" {
                mods.insert(SyntaxModifiers::ABSTRACT);
            }
        }
    }

    let mut member_ids = kwarg_ids;
    if let Some(body) = node.child_by_field_name("body") {
        let mut cursor = body.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment && c.kind_id() != k.pass_statement {
                    lower_stmt_into(arena, c, source, true, false, &mut member_ids);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    let annotations = arena.push_children(&dec_ids);
    let base_types = arena.push_children(&base_ids);
    let members = arena.push_children(&member_ids);
    arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name,
            modifiers: mods,
            annotations,
            base_types,
            members,
        },
    )
}

fn lower_class_field(arena: &mut UastArena, assign: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(assign);
    let name = assign
        .child_by_field_name("left")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let name_str = name.as_trimmed(source);
    let mut mods = python_visibility_modifier(name_str);
    if !name_str.is_empty() && name_str.chars().all(|c| !c.is_lowercase()) {
        mods.insert(SyntaxModifiers::CONST);
    }
    let type_ref = assign.child_by_field_name("type").map(|t| {
        arena.alloc(
            ts_node_span(t),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(t),
                type_args: NodeRange::EMPTY,
            },
        )
    });
    let initializer = assign
        .child_by_field_name("right")
        .map(|r| convert_node(arena, r, source, false));
    arena.alloc(
        span,
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::Field,
            name,
            modifiers: mods,
            type_ref,
            initializer,
            annotations: NodeRange::EMPTY,
        },
    )
}

fn lower_var_assignment(
    arena: &mut UastArena,
    assign: Node<'_>,
    source: &str,
    is_global: bool,
) -> NodeId {
    let span = ts_node_span(assign);
    let name = assign
        .child_by_field_name("left")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let name_str = name.as_trimmed(source);
    let mut mods = SyntaxModifiers::NONE;
    if !name_str.is_empty() && name_str.chars().all(|c| !c.is_lowercase()) {
        mods.insert(SyntaxModifiers::CONST);
    }
    let type_ref = assign.child_by_field_name("type").map(|t| {
        arena.alloc(
            ts_node_span(t),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(t),
                type_args: NodeRange::EMPTY,
            },
        )
    });
    let initializer = assign
        .child_by_field_name("right")
        .map(|r| convert_node(arena, r, source, false));
    arena.alloc(
        span,
        NodePayload::VariableDeclaration {
            name,
            modifiers: mods,
            is_global,
            type_ref,
            initializer,
        },
    )
}

fn lower_function_definition(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_class: bool,
    dec_ids: Vec<NodeId>,
) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.identifier));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_str = name.as_trimmed(source);

    let mut mods = python_visibility_modifier(name_str);
    if node_text_trimmed(node, source).starts_with("async ") {
        mods.insert(SyntaxModifiers::ASYNC);
    }
    for &did in &dec_ids {
        if let Some(dn) = arena.get(did)
            && let NodePayload::Annotation { name: aname, .. } = &dn.payload
            && matches!(aname.as_trimmed(source), "staticmethod" | "classmethod")
        {
            mods.insert(SyntaxModifiers::STATIC);
        }
    }

    let kind = if in_class && name_str == "__init__" {
        FunctionSyntaxKind::Constructor
    } else if in_class {
        FunctionSyntaxKind::Method
    } else {
        FunctionSyntaxKind::Function
    };

    let mut param_ids = Vec::new();
    if let Some(params_node) = node.child_by_field_name("parameters") {
        lower_parameter_list(arena, params_node, source, &mut param_ids);
    }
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
        .map(|b| convert_python_block(arena, b, source));

    let annotations = arena.push_children(&dec_ids);
    let parameters = arena.push_children(&param_ids);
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

fn lower_parameter_list(
    arena: &mut UastArena,
    params_node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut idx = 0usize;
    let mut cursor = params_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if c.is_named()
            && cid != k.comment
            && cid != k.keyword_separator
            && cid != k.positional_separator
        {
            out.push(lower_parameter(arena, c, source, idx == 0));
            idx += 1;
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_parameter(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    is_first: bool,
) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    let splat_node = if nid == k.typed_parameter {
        first_child_of_kind_id(node, k.list_splat_pattern)
            .or_else(|| first_child_of_kind_id(node, k.dictionary_splat_pattern))
    } else {
        None
    };

    let name = if nid == k.identifier {
        ts_node_slice(node)
    } else if let Some(sp) = splat_node {
        first_child_of_kind_id(sp, k.identifier)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY)
    } else {
        node.child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY)
    };
    let name_str = name.as_trimmed(source);

    let passing_mode = if is_first && matches!(name_str, "self" | "cls") {
        ParameterPassingMode::Receiver
    } else if nid == k.list_splat_pattern
        || splat_node.is_some_and(|s| s.kind_id() == k.list_splat_pattern)
    {
        ParameterPassingMode::VariadicArgs
    } else if nid == k.dictionary_splat_pattern
        || splat_node.is_some_and(|s| s.kind_id() == k.dictionary_splat_pattern)
    {
        ParameterPassingMode::VariadicKwargs
    } else {
        ParameterPassingMode::Value
    };

    let type_ref = node.child_by_field_name("type").map(|t| {
        arena.alloc(
            ts_node_span(t),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(t),
                type_args: NodeRange::EMPTY,
            },
        )
    });
    let default_value = node
        .child_by_field_name("value")
        .map(|v| convert_node(arena, v, source, false));

    arena.alloc(
        span,
        NodePayload::ParameterDeclaration {
            name,
            modifiers: SyntaxModifiers::NONE,
            passing_mode,
            type_ref,
            default_value,
            pattern: None,
            annotations: NodeRange::EMPTY,
        },
    )
}

fn lower_call_arguments(
    arena: &mut UastArena,
    args_node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = args_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if c.is_named() && cid != k.comment {
            if cid == k.keyword_argument {
                let name = c
                    .child_by_field_name("name")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let expression = c
                    .child_by_field_name("value")
                    .map(|v| convert_node(arena, v, source, false));
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument { name, expression },
                ));
            } else {
                let expression = Some(convert_node(arena, c, source, false));
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression,
                    },
                ));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn convert_python_block(arena: &mut UastArena, block: Node<'_>, source: &str) -> NodeId {
    convert_python_block_with_options(arena, block, source, false, false)
}

fn convert_python_block_with_options(
    arena: &mut UastArena,
    block: Node<'_>,
    source: &str,
    extra_has_comment: bool,
    skip_ellipsis: bool,
) -> NodeId {
    let k = kinds();
    let span = ts_node_span(block);
    let mut stmts = Vec::new();
    let mut has_comment = extra_has_comment;
    let mut cursor = block.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.comment {
                has_comment = true;
            } else if cid == k.pass_statement {
                // `pass` does not count as an executable statement for empty-except checks.
            } else if cid == k.expression_statement {
                if !skip_ellipsis || node_text_trimmed(c, source) != "..." {
                    lower_stmt_into(arena, c, source, false, false, &mut stmts);
                }
            } else if c.is_named() {
                lower_stmt_into(arena, c, source, false, false, &mut stmts);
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

fn extract_except_type_slice(node: Node<'_>) -> (SourceSlice, SourceSlice) {
    let k = kinds();
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return (SourceSlice::EMPTY, SourceSlice::EMPTY);
    }
    loop {
        let child = cursor.node();
        let cid = child.kind_id();
        if cid == k.as_pattern {
            let exc = child.named_child(0).map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
            let bind = child.named_child(1).map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
            return (exc, bind);
        } else if cid == k.identifier || cid == k.attribute || cid == k.tuple {
            return (ts_node_slice(child), SourceSlice::EMPTY);
        } else if cid == k.block {
            break;
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    (SourceSlice::EMPTY, SourceSlice::EMPTY)
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, in_class: bool) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.block {
        return convert_python_block(arena, node, source);
    }

    if nid == k.decorated_definition {
        return lower_decorated_definition(arena, node, source, in_class);
    }
    if nid == k.class_definition {
        return lower_class_definition(arena, node, source, Vec::new());
    }
    if nid == k.function_definition {
        return lower_function_definition(arena, node, source, in_class, Vec::new());
    }
    if nid == k.decorator {
        return lower_decorator(arena, node, source);
    }

    if nid == k.if_statement {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source, false));
        let mut alts = Vec::new();
        let mut else_branch = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.elif_clause {
                    alts.push(convert_node(arena, c, source, false));
                } else if cid == k.else_clause {
                    let b = first_child_of_kind_id(c, k.block)
                        .map(|blk| convert_python_block(arena, blk, source));
                    if alts.is_empty() && else_branch.is_none() {
                        else_branch = b;
                    } else if let Some(bid) = b {
                        alts.push(bid);
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&alts);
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

    if nid == k.elif_clause {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source, false));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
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

    if nid == k.for_statement || nid == k.while_statement {
        let is_async =
            nid == k.for_statement && node_text_trimmed(node, source).starts_with("async ");
        let mut loop_children = Vec::new();
        let condition = if nid == k.for_statement
            && let Some(left) = node.child_by_field_name("left")
            && left.kind_id() == k.identifier
            && let Some(right) = node.child_by_field_name("right")
        {
            let right_id = convert_node(arena, right, source, false);
            let idx_expr = arena.alloc(
                ts_node_span(right),
                NodePayload::IndexExpression {
                    object: Some(right_id),
                    index: None,
                },
            );
            loop_children.push(arena.alloc(
                ts_node_span(left),
                NodePayload::VariableDeclaration {
                    name: ts_node_slice(left),
                    modifiers: SyntaxModifiers::NONE,
                    is_global: false,
                    type_ref: None,
                    initializer: Some(idx_expr),
                },
            ));
            None
        } else {
            node.child_by_field_name("condition")
                .or_else(|| node.child_by_field_name("right"))
                .map(|c| convert_node(arena, c, source, false))
        };
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|e| convert_node(arena, e, source, false));
        let children = arena.push_children(&loop_children);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
                is_async,
                condition,
                body,
                else_branch,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.match_statement {
        let condition = node
            .child_by_field_name("subject")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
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

    if nid == k.with_statement {
        let is_async = node_text_trimmed(node, source).starts_with("async ");
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source, false));
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.block && c.kind_id() != k.comment {
                    extra.push(convert_node(arena, c, source, false));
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
                kind: ControlFlowKind::Using,
                is_async,
                condition: None,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.try_statement {
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_node(arena, b, source, false));
        let mut catches_vec = Vec::new();
        let mut finally_block = None;
        let mut else_branch = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.except_clause || cid == k.except_group_clause {
                    catches_vec.push(convert_node(arena, c, source, false));
                } else if cid == k.finally_clause {
                    let clause_span = ts_node_span(c);
                    finally_block = first_child_of_kind_id(c, k.block).map(|b| {
                        let inner = convert_python_block(arena, b, source);
                        if let Some(n) = arena.nodes.get_mut(inner.index()) {
                            n.span = clause_span;
                        }
                        inner
                    });
                } else if cid == k.else_clause {
                    else_branch = first_child_of_kind_id(c, k.block)
                        .map(|b| convert_python_block(arena, b, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let catches = arena.push_children(&catches_vec);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Try,
                is_async: false,
                condition: None,
                body,
                else_branch,
                catches,
                finally_block,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.except_clause || nid == k.except_group_clause {
        let (exception_type, binding) = extract_except_type_slice(node);
        let has_leading_comment = first_child_of_kind_id(node, k.comment).is_some();
        let body = first_child_of_kind_id(node, k.block).map(|b| {
            convert_python_block_with_options(arena, b, source, has_leading_comment, true)
        });
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding,
                body,
            },
        );
    }

    if nid == k.raise_statement
        || nid == k.break_statement
        || nid == k.continue_statement
        || nid == k.pass_statement
        || nid == k.expression_statement
    {
        let cf_kind = if nid == k.raise_statement {
            ControlFlowKind::Throw
        } else if nid == k.break_statement || nid == k.continue_statement {
            ControlFlowKind::Branch
        } else if nid == k.pass_statement {
            ControlFlowKind::NoOp
        } else {
            ControlFlowKind::Expression
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    kids.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&kids);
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

    if nid == k.return_statement || nid == k.yield_expr {
        let expr = node
            .named_child(0)
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if nid == k.call {
        let fn_node = node.child_by_field_name("function");
        let (receiver, method) = match fn_node {
            Some(func) if func.kind_id() == k.attribute => (
                func.child_by_field_name("object")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                func.child_by_field_name("attribute")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
            ),
            Some(func) => (SourceSlice::EMPTY, ts_node_slice(func)),
            None => (SourceSlice::EMPTY, SourceSlice::EMPTY),
        };
        let call_kind = if receiver.is_empty() {
            let m = method.as_trimmed(source);
            if m.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) {
                CallSyntaxKind::Constructor
            } else {
                CallSyntaxKind::Function
            }
        } else {
            CallSyntaxKind::Method
        };
        let callee = fn_node.map(|f| convert_node(arena, f, source, false));
        let mut arg_ids = Vec::new();
        if let Some(args_node) = node.child_by_field_name("arguments") {
            lower_call_arguments(arena, args_node, source, &mut arg_ids);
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

    if nid == k.assignment || nid == k.augmented_assignment {
        if nid == k.assignment
            && node.child_by_field_name("type").is_some()
            && let Some(left_node) = node.child_by_field_name("left")
            && (left_node.kind_id() == k.identifier
                || (left_node.kind_id() == k.attribute
                    && node_text_trimmed(left_node, source).starts_with("self.")))
        {
            return lower_var_assignment(arena, node, source, false);
        }
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source, false));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.lambda {
        let mut param_ids = Vec::new();
        if let Some(params_node) = node.child_by_field_name("parameters") {
            lower_parameter_list(arena, params_node, source, &mut param_ids);
        }
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
        let parameters = arena.push_children(&param_ids);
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

    if nid == k.conditional_expression {
        // Python syntax: `<consequence> if <condition> else <alternative>`
        let mut parts = Vec::with_capacity(3);
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    parts.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition: parts.get(1).copied(),
                consequence: parts.first().copied(),
                alternative: parts.get(2).copied(),
            },
        );
    }

    if nid == k.boolean_operator || nid == k.binary_operator || nid == k.comparison_operator {
        let operator = node
            .child_by_field_name("operator")
            .or_else(|| node.child_by_field_name("operators"))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        if nid == k.comparison_operator && node.named_child_count() > 2 {
            let mut acc: Option<NodeId> = None;
            let mut cur_op = operator;
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if cursor.field_name() == Some("operators") {
                        cur_op = ts_node_slice(c);
                    } else if c.is_named() && c.kind_id() != k.comment {
                        let cid = convert_node(arena, c, source, false);
                        acc = Some(match acc {
                            None => cid,
                            Some(prev) => arena.alloc(
                                span,
                                NodePayload::BinaryExpression {
                                    operator: cur_op,
                                    left: Some(prev),
                                    right: Some(cid),
                                },
                            ),
                        });
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            if let Some(root_bin) = acc {
                return root_bin;
            }
        }
        let left = node
            .child_by_field_name("left")
            .or_else(|| node.named_child(0))
            .map(|c| convert_node(arena, c, source, false));
        let right = node
            .child_by_field_name("right")
            .or_else(|| node.named_child(1))
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.await_expr {
        let op_start = node.start_byte();
        let op_end = (op_start + 5).min(node.end_byte());
        let operand = node
            .named_child(0)
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: SourceSlice::new(op_start, op_end),
                operand,
            },
        );
    }

    if nid == k.unary_operator || nid == k.not_operator {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or_else(|| {
                if nid == k.not_operator {
                    SourceSlice::new(node.start_byte(), (node.start_byte() + 3).min(node.end_byte()))
                } else {
                    SourceSlice::EMPTY
                }
            });
        let operand = node
            .child_by_field_name("argument")
            .or_else(|| node.named_child(0))
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression { operator, operand },
        );
    }

    if nid == k.attribute {
        let object = node
            .child_by_field_name("object")
            .map(|o| convert_node(arena, o, source, false));
        let member = node
            .child_by_field_name("attribute")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::MemberAccessExpression { object, member },
        );
    }

    if nid == k.subscript {
        let val_node = node.child_by_field_name("value");
        let val_id = val_node.map(|v| v.id());
        let object = val_node.map(|o| convert_node(arena, o, source, false));
        let mut idx_kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment && Some(c.id()) != val_id {
                    idx_kids.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let index = if idx_kids.len() == 1 {
            Some(idx_kids[0])
        } else if !idx_kids.is_empty() {
            let items = arena.push_children(&idx_kids);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        } else {
            None
        };
        return arena.alloc(span, NodePayload::IndexExpression { object, index });
    }

    if nid == k.parenthesized_expression {
        let expression = node
            .named_child(0)
            .map(|e| convert_node(arena, e, source, false));
        return arena.alloc(span, NodePayload::ParenthesizedExpression { expression });
    }

    if nid == k.list || nid == k.tuple || nid == k.dictionary || nid == k.set {
        let col_kind = if nid == k.dictionary {
            CollectionSyntaxKind::Map
        } else if nid == k.tuple {
            CollectionSyntaxKind::Tuple
        } else if nid == k.set {
            CollectionSyntaxKind::Set
        } else {
            CollectionSyntaxKind::Array
        };
        let mut elems = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    elems.push(convert_node(arena, c, source, false));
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
                kind: col_kind,
                elements,
            },
        );
    }

    if nid == k.pair {
        let key = node
            .child_by_field_name("key")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let value = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source, false));
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value });
    }

    if nid == k.concatenated_string {
        let mut has_interp = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.string && is_python_fstring(c, source) {
                    has_interp = true;
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        if has_interp {
            let mut parts = Vec::new();
            let mut part_cursor = node.walk();
            if part_cursor.goto_first_child() {
                loop {
                    let c = part_cursor.node();
                    if c.is_named() && c.kind_id() != k.comment {
                        parts.push(convert_node(arena, c, source, false));
                    }
                    if !part_cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            let range = arena.push_children(&parts);
            return arena.alloc(span, NodePayload::InterpolatedStringExpression { parts: range });
        }
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.string {
        if is_python_fstring(node, source) {
            let mut parts = Vec::new();
            let mut part_cursor = node.walk();
            if part_cursor.goto_first_child() {
                loop {
                    let c = part_cursor.node();
                    if c.kind_id() == k.interpolation {
                        parts.push(convert_node(arena, c, source, false));
                    } else if c.kind_id() == k.string_content {
                        // Preserve raw `string_content` span for interpolated value resolution
                        // without emitting standalone `LiteralExpression` nodes (matching `ce1`).
                        parts.push(arena.alloc(
                            ts_node_span(c),
                            NodePayload::SyntaxList {
                                kind: SyntaxListKind::General,
                                items: NodeRange::EMPTY,
                            },
                        ));
                    }
                    if !part_cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            let range = arena.push_children(&parts);
            return arena.alloc(span, NodePayload::InterpolatedStringExpression { parts: range });
        }
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.integer
        || nid == k.float
        || nid == k.true_lit
        || nid == k.false_lit
        || nid == k.none_lit
    {
        let lit_kind = if nid == k.integer {
            LiteralSyntaxKind::Integer
        } else if nid == k.float {
            LiteralSyntaxKind::Float
        } else if nid == k.true_lit || nid == k.false_lit {
            LiteralSyntaxKind::Boolean
        } else {
            LiteralSyntaxKind::Null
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
        let role = if txt == "self" || txt == "cls" {
            IdentifierRole::SelfRef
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

    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                kids.push(convert_node(arena, c, source, false));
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

#[inline]
fn is_python_fstring(node: Node<'_>, source: &str) -> bool {
    let k = kinds();
    if first_child_of_kind_id(node, k.interpolation).is_some() {
        return true;
    }
    let bytes = source.as_bytes();
    let start = node.start_byte();
    let end = node.end_byte();
    if start + 2 <= end {
        let b0 = bytes[start];
        if matches!(b0, b'f' | b'F') {
            return true;
        }
        if start + 3 <= end
            && matches!(b0, b'r' | b'R')
            && matches!(bytes[start + 1], b'f' | b'F')
        {
            return true;
        }
    }
    false
}

#[inline]
fn python_visibility_modifier(name: &str) -> SyntaxModifiers {
    if name.starts_with("__") && name.ends_with("__") {
        SyntaxModifiers::PUBLIC
    } else if name.starts_with("__") {
        SyntaxModifiers::PRIVATE
    } else if name.starts_with('_') {
        SyntaxModifiers::PROTECTED
    } else {
        SyntaxModifiers::PUBLIC
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_dict_bare_annotations_class_kwargs_and_multi_subscripts() {
        let src = r#"
class Details(TypedDict, total=False):
    wait: float
    __tablename__ = "details"

_MaybeLogger = Union[str, logging.Logger, None]
_WaitGenerator = Callable[..., Generator[float, None, None]]
"#;
        let (arena, root) = parse_python_to_uast(src).expect("parse Python");
        let mut members = Vec::new();
        let mut annotations = Vec::new();
        let mut null_lits = 0usize;
        let mut bool_lits = 0usize;
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::MemberDeclaration { name, .. } => {
                        members.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::Annotation { name, .. } => {
                        annotations.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::Null,
                        ..
                    } => null_lits += 1,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::Boolean,
                        ..
                    } => bool_lits += 1,
                    _ => {}
                }
            }
            true
        });
        assert_eq!(members, vec!["__tablename__"]);
        assert!(annotations.is_empty(), "total=False must not emit Annotation, got {annotations:?}");
        assert_eq!(bool_lits, 1, "total=False must preserve False literal");
        assert_eq!(null_lits, 3, "multi-arg subscripts must preserve all None literals");
    }

    #[test]
    fn inline_ellipsis_stub_emits_expression_control_flow() {
        let src = "def log(self, msg: str) -> None: ...\n";
        let (arena, root) = parse_python_to_uast(src).expect("parse Python");
        let mut expr_cf = 0usize;
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id)
                && matches!(
                    n.payload,
                    NodePayload::ControlFlowStatement {
                        kind: ControlFlowKind::Expression,
                        ..
                    }
                )
            {
                expr_cf += 1;
            }
            true
        });
        assert_eq!(expr_cf, 1, "inline `...` stub body must emit ControlFlow[Expression]");
    }

    #[test]
    fn fstring_string_content_does_not_emit_standalone_literals() {
        let src = r#"
def fmt(name, n):
    plain = "kept"
    a = f"Hello '{name}', count={str(n)}!"
    b = f"static_fstring"
    c = (
        "prefix "
        f"mid {n} tail"
    )
    return a, b, c
"#;
        let (arena, root) = parse_python_to_uast(src).expect("parse Python");
        let mut string_lits = Vec::new();
        let mut interp_count = 0usize;
        let mut calls = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value,
                    } => {
                        string_lits.push(arena.slice_trimmed(*value, src).to_owned());
                    }
                    NodePayload::InterpolatedStringExpression { .. } => interp_count += 1,
                    NodePayload::CallExpression { method, .. } => {
                        calls.push(arena.slice_trimmed(*method, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(
            string_lits,
            vec!["\"kept\"", "\"prefix \""],
            "f-string string_content must not emit LiteralExpression, got {string_lits:?}"
        );
        assert!(interp_count >= 3, "expected InterpolatedStringExpression nodes, got {interp_count}");
        assert_eq!(calls, vec!["str"], "interpolated call expression must be preserved");
    }
}
