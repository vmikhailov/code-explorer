//! Single-pass typed `u16 kind_id` Tree-sitter Kotlin CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside `kotlin/kinds.rs` and `kotlin/uast.rs`; the CST is dropped
//! immediately before returning `(UastArena, NodeId)`.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, node_text_trimmed, parse_tree, subslice_offset,
    ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, IdentifierRole,
    LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{KotlinKinds, kinds};

static KOTLIN_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_kotlin::LANGUAGE.into());

/// Parses a Kotlin source file into a canonical [`UastArena`].
pub(crate) fn parse_kotlin_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&KOTLIN_LANGUAGE, source, "kotlin")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(64));
    arena.syntax_errors = ce_parser_sdk::collect_tree_syntax_errors(&tree, source);
    let root = convert_kotlin_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_kotlin_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.import_list {
                let mut ic = c.walk();
                if ic.goto_first_child() {
                    loop {
                        let imp = ic.node();
                        if imp.is_named() && !is_comment(imp, k) {
                            kids.push(convert_node(arena, imp, source, false));
                        }
                        if !ic.goto_next_sibling() {
                            break;
                        }
                    }
                }
            } else if c.is_named() && !is_comment(c, k) {
                kids.push(convert_node(arena, c, source, false));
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
fn is_comment(node: Node<'_>, k: &KotlinKinds) -> bool {
    let id = node.kind_id();
    id == k.line_comment || id == k.multiline_comment
}

#[inline]
fn is_type_kind(id: u16, k: &KotlinKinds) -> bool {
    id == k.user_type
        || id == k.nullable_type
        || id == k.not_nullable_type
        || id == k.function_type
        || id == k.parenthesized_type
}

#[inline]
fn is_binary_expr(id: u16, k: &KotlinKinds) -> bool {
    id == k.disjunction_expression
        || id == k.conjunction_expression
        || id == k.equality_expression
        || id == k.comparison_expression
        || id == k.additive_expression
        || id == k.multiplicative_expression
        || id == k.elvis_expression
        || id == k.range_expression
        || id == k.infix_expression
}

fn unwrap_navigation_member<'a>(node: Node<'a>, k: &KotlinKinds) -> Node<'a> {
    if node.kind_id() == k.navigation_suffix {
        first_child_of_kind_id(node, k.simple_identifier)
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .unwrap_or(node)
    } else {
        node
    }
}

fn extract_kotlin_modifiers_and_annotations(
    arena: &mut UastArena,
    decl: Node<'_>,
    source: &str,
    out_anns: &mut Vec<NodeId>,
) -> SyntaxModifiers {
    let k = kinds();
    let mut mods = SyntaxModifiers::NONE;
    let Some(mod_node) = first_child_of_kind_id(decl, k.modifiers) else {
        return mods;
    };
    let mut cursor = mod_node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.annotation {
                out_anns.push(lower_annotation(arena, c, source));
            } else {
                match node_text_trimmed(c, source) {
                    "public" => mods.insert(SyntaxModifiers::PUBLIC),
                    "private" => mods.insert(SyntaxModifiers::PRIVATE),
                    "protected" => mods.insert(SyntaxModifiers::PROTECTED),
                    "internal" => mods.insert(SyntaxModifiers::INTERNAL),
                    "abstract" | "expect" => mods.insert(SyntaxModifiers::ABSTRACT),
                    "override" => mods.insert(SyntaxModifiers::OVERRIDE),
                    "sealed" | "final" => mods.insert(SyntaxModifiers::SEALED),
                    "data" => mods.insert(SyntaxModifiers::DATA),
                    "const" => mods.insert(SyntaxModifiers::CONST),
                    "suspend" => mods.insert(SyntaxModifiers::ASYNC),
                    "external" => mods.insert(SyntaxModifiers::EXTERN),
                    _ => {}
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    mods
}

fn lower_annotation(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name_slice = find_annotation_name(node, k, source);
    let mut args = Vec::new();
    collect_value_arguments(arena, node, source, &mut args);
    let arguments = arena.push_children(&args);
    arena.alloc(
        span,
        NodePayload::Annotation {
            name: name_slice,
            arguments,
        },
    )
}

fn find_annotation_name(node: Node<'_>, k: &KotlinKinds, source: &str) -> SourceSlice {
    if let Some(ut) = first_descendant_of_kind(node, k.user_type) {
        return ts_node_slice(ut);
    }
    if let Some(id) = first_descendant_of_kind(node, k.type_identifier)
        .or_else(|| first_descendant_of_kind(node, k.simple_identifier))
        .or_else(|| first_descendant_of_kind(node, k.identifier))
    {
        return ts_node_slice(id);
    }
    let raw = node_text_trimmed(node, source);
    let stripped = raw.trim_start_matches('@');
    let head = stripped.split(['(', ' ', '\t', '\n']).next().unwrap_or("");
    if head.is_empty() {
        SourceSlice::EMPTY
    } else {
        let off = subslice_offset(source, head);
        SourceSlice::new(off, off + head.len())
    }
}

fn collect_value_arguments(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let Some(va_list) = first_descendant_of_kind(node, k.value_arguments) else {
        return;
    };
    let mut cursor = va_list.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.value_argument {
                out.push(lower_value_argument(arena, c, source));
            } else if c.is_named() && !is_comment(c, k) {
                let expr = convert_node(arena, c, source, false);
                out.push(arena.alloc(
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

fn lower_value_argument(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let mut named_children = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_comment(c, k) {
                named_children.push(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    if named_children.len() >= 2
        && (named_children[0].kind_id() == k.simple_identifier
            || named_children[0].kind_id() == k.identifier)
    {
        let name = ts_node_slice(named_children[0]);
        let expr = convert_node(arena, named_children[1], source, false);
        return arena.alloc(
            span,
            NodePayload::Argument {
                name,
                expression: Some(expr),
            },
        );
    }
    let expr = named_children
        .first()
        .map(|&c| convert_node(arena, c, source, false));
    arena.alloc(
        span,
        NodePayload::Argument {
            name: SourceSlice::EMPTY,
            expression: expr,
        },
    )
}

fn alloc_type_ref(arena: &mut UastArena, node: Node<'_>) -> NodeId {
    let k = kinds();
    let kind = if node.kind_id() == k.nullable_type {
        TypeRefKind::Nullable
    } else if node.kind_id() == k.function_type {
        TypeRefKind::Function
    } else if first_descendant_of_kind(node, k.type_arguments).is_some() {
        TypeRefKind::Generic
    } else {
        TypeRefKind::Named
    };
    arena.alloc(
        ts_node_span(node),
        NodePayload::TypeReference {
            kind,
            name: ts_node_slice(node),
            type_args: NodeRange::EMPTY,
        },
    )
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, in_type: bool) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.package_header {
        let name = first_child_of_kind_id(node, k.identifier)
            .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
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

    if nid == k.import_header {
        let text = node_text_trimmed(node, source);
        let after_kw = text.strip_prefix("import").map(str::trim).unwrap_or(text);
        let (path_str, alias_str) = match after_kw.split_once(" as ") {
            Some((p, a)) => (p.trim(), a.trim()),
            None => (after_kw.trim(), ""),
        };
        let is_wildcard = path_str.ends_with(".*");
        let imp_source = if path_str.is_empty() {
            SourceSlice::EMPTY
        } else {
            let off = subslice_offset(source, path_str);
            SourceSlice::new(off, off + path_str.len())
        };
        let alias = if alias_str.is_empty() {
            SourceSlice::EMPTY
        } else {
            let off = subslice_offset(source, alias_str);
            SourceSlice::new(off, off + alias_str.len())
        };
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.class_declaration || nid == k.object_declaration || nid == k.companion_object {
        return lower_type_decl(arena, node, source);
    }

    if nid == k.function_declaration {
        return lower_function_decl(arena, node, source, in_type);
    }

    if nid == k.property_declaration {
        return lower_property_decl(arena, node, source, in_type);
    }

    if nid == k.annotation {
        return lower_annotation(arena, node, source);
    }

    if nid == k.statements {
        return lower_block(arena, node, source);
    }

    if nid == k.control_structure_body {
        if let Some(stmts) = first_child_of_kind_id(node, k.statements) {
            return lower_block(arena, stmts, source);
        }
        return lower_block(arena, node, source);
    }

    if nid == k.if_expression {
        let cond_node = node.child_by_field_name("condition");
        let cond_range = cond_node.map(|c| (c.start_byte(), c.end_byte()));
        let cond = cond_node.map(|c| convert_node(arena, c, source, false));
        let mut body = node
            .child_by_field_name("consequence")
            .map(|c| convert_node(arena, c, source, false));
        let mut else_branch = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, source, false));
        if body.is_none() {
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named()
                        && !is_comment(c, k)
                        && cond_range != Some((c.start_byte(), c.end_byte()))
                    {
                        if body.is_none() {
                            body = Some(convert_node(arena, c, source, false));
                        } else if else_branch.is_none() {
                            else_branch = Some(convert_node(arena, c, source, false));
                        }
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition: cond,
                body,
                else_branch,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.for_statement || nid == k.while_statement || nid == k.do_while_statement {
        let cond_node = node.child_by_field_name("condition");
        let cond_range = cond_node.map(|c| (c.start_byte(), c.end_byte()));
        let body_node = first_child_of_kind_id(node, k.control_structure_body)
            .or_else(|| first_child_of_kind_id(node, k.statements))
            .or_else(|| {
                let mut last = None;
                let mut cursor = node.walk();
                if cursor.goto_first_child() {
                    loop {
                        let c = cursor.node();
                        let cid = c.kind_id();
                        if c.is_named()
                            && !is_comment(c, k)
                            && cid != k.variable_declaration
                            && cid != k.annotation
                            && cond_range != Some((c.start_byte(), c.end_byte()))
                        {
                            last = Some(c);
                        }
                        if !cursor.goto_next_sibling() {
                            break;
                        }
                    }
                }
                last
            });
        let body_range = body_node.map(|b| (b.start_byte(), b.end_byte()));
        let mut loop_children = Vec::new();
        let mut lowered_for_iter = false;
        if nid == k.for_statement
            && let Some(vdecl) = first_child_of_kind_id(node, k.variable_declaration)
            && let Some(vname_node) = first_child_of_kind_id(vdecl, k.simple_identifier)
                .or_else(|| first_child_of_kind_id(vdecl, k.identifier))
        {
            let mut iter_node = None;
            let mut seen_vdecl = false;
            let mut cursor = node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.id() == vdecl.id() {
                        seen_vdecl = true;
                    } else if seen_vdecl
                        && c.is_named()
                        && !is_comment(c, k)
                        && c.kind_id() != k.annotation
                        && body_range != Some((c.start_byte(), c.end_byte()))
                    {
                        iter_node = Some(c);
                        break;
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            if let Some(iter_n) = iter_node {
                let iter_id = convert_node(arena, iter_n, source, false);
                let idx_expr = arena.alloc(
                    ts_node_span(iter_n),
                    NodePayload::IndexExpression {
                        object: Some(iter_id),
                        index: None,
                    },
                );
                let vtype = first_type_child(vdecl, k).map(|t| alloc_type_ref(arena, t));
                loop_children.push(arena.alloc(
                    ts_node_span(vdecl),
                    NodePayload::VariableDeclaration {
                        name: ts_node_slice(vname_node),
                        modifiers: SyntaxModifiers::NONE,
                        is_global: false,
                        type_ref: vtype,
                        initializer: Some(idx_expr),
                    },
                ));
                lowered_for_iter = true;
            }
        }
        let cond = if lowered_for_iter {
            None
        } else {
            cond_node.map(|c| convert_node(arena, c, source, false))
        };
        let body = body_node.map(|b| convert_node(arena, b, source, false));
        let children = arena.push_children(&loop_children);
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
                children,
            },
        );
    }

    if nid == k.when_expression {
        let cond = first_child_of_kind_id(node, k.when_subject)
            .map(|s| convert_node(arena, s, source, false));
        let mut entries = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_comment(c, k) {
                    has_comment = true;
                } else if c.kind_id() == k.when_entry {
                    entries.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let range = arena.push_children(&entries);
        let body = Some(arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment,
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

    if nid == k.when_entry {
        let mut conds = Vec::new();
        let mut body = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_comment(c, k) {
                    if c.kind_id() == k.control_structure_body {
                        body = Some(convert_node(arena, c, source, false));
                    } else {
                        conds.push(convert_node(arena, c, source, false));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let condition = if conds.len() == 1 {
            Some(conds[0])
        } else if conds.len() > 1 {
            let items = arena.push_children(&conds);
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

    if nid == k.try_expression {
        let body = first_child_of_kind_id(node, k.statements)
            .map(|b| convert_node(arena, b, source, false));
        let mut catches = Vec::new();
        let mut finally_block = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.catch_block {
                    catches.push(convert_node(arena, c, source, false));
                } else if cid == k.finally_block {
                    finally_block = first_child_of_kind_id(c, k.statements)
                        .map(|b| convert_node(arena, b, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let catch_range = arena.push_children(&catches);
        return arena.alloc(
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
        );
    }

    if nid == k.catch_block {
        let mut exception_type = SourceSlice::EMPTY;
        let mut binding = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if (cid == k.simple_identifier || cid == k.identifier) && binding.is_empty() {
                    binding = ts_node_slice(c);
                } else if is_type_kind(cid, k) {
                    exception_type = ts_node_slice(c);
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let body = first_child_of_kind_id(node, k.statements)
            .map(|b| convert_node(arena, b, source, false));
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding,
                body,
            },
        );
    }

    if nid == k.call_expression {
        return lower_call_expr(arena, node, source);
    }

    if nid == k.lambda_literal || nid == k.annotated_lambda {
        let lam_node = if nid == k.annotated_lambda {
            first_child_of_kind_id(node, k.lambda_literal).unwrap_or(node)
        } else {
            node
        };
        let body_id = first_child_of_kind_id(lam_node, k.statements)
            .map(|b| convert_node(arena, b, source, false))
            .or_else(|| {
                let items = convert_named_children(arena, lam_node, source, false);
                if items.is_empty() {
                    None
                } else {
                    Some(arena.alloc(
                        span,
                        NodePayload::BlockStatement {
                            statements: items,
                            has_comment: false,
                        },
                    ))
                }
            });
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters: NodeRange::EMPTY,
                body: body_id,
            },
        );
    }

    if nid == k.as_expression {
        let mut expr = None;
        let mut target_type = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_comment(c, k) {
                    if expr.is_none() {
                        expr = Some(convert_node(arena, c, source, false));
                    } else if target_type.is_none() && is_type_kind(c.kind_id(), k) {
                        target_type = Some(alloc_type_ref(arena, c));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::TypeCastExpression {
                expression: expr,
                target_type,
            },
        );
    }

    if is_binary_expr(nid, k) {
        let mut left = None;
        let mut right = None;
        let mut operator = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_comment(c, k) {
                    // skip
                } else if !c.is_named() {
                    if left.is_some() && operator.is_empty() {
                        operator = ts_node_slice(c);
                    }
                } else if left.is_none() {
                    left = Some(convert_node(arena, c, source, false));
                } else if nid == k.infix_expression
                    && operator.is_empty()
                    && c.kind_id() == k.simple_identifier
                {
                    operator = ts_node_slice(c);
                } else {
                    right = Some(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.navigation_expression {
        let mut obj = None;
        let mut member = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_comment(c, k) {
                    if obj.is_none() {
                        obj = Some(convert_node(arena, c, source, false));
                    } else {
                        member = ts_node_slice(unwrap_navigation_member(c, k));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::MemberAccessExpression {
                object: obj,
                member,
            },
        );
    }

    if nid == k.string_literal {
        let is_raw = node_text_trimmed(node, source).contains("\"\"\"");
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: if is_raw {
                    LiteralSyntaxKind::RawString
                } else {
                    LiteralSyntaxKind::String
                },
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.integer_literal
        || nid == k.long_literal
        || nid == k.hex_literal
        || nid == k.bin_literal
        || nid == k.unsigned_literal
    {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.real_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.boolean_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Boolean,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.null_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Null,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.character_literal {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Char,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.simple_identifier || nid == k.identifier || nid == k.type_identifier {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    let items = convert_named_children(arena, node, source, in_type);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn lower_type_decl(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    let mut anns = Vec::new();
    let modifiers = extract_kotlin_modifiers_and_annotations(arena, node, source, &mut anns);
    let annotations = arena.push_children(&anns);

    let name = if nid == k.companion_object {
        first_child_of_kind_id(node, k.type_identifier)
            .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
            .map(ts_node_slice)
            .unwrap_or_else(|| arena.intern_str("Companion"))
    } else {
        node.child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.type_identifier))
            .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY)
    };

    let kind = if nid == k.companion_object {
        TypeSyntaxKind::CompanionObject
    } else if nid == k.object_declaration {
        TypeSyntaxKind::ObjectSingleton
    } else {
        let header = node_text_trimmed(node, source)
            .split('{')
            .next()
            .unwrap_or("");
        if header.contains("interface ") {
            TypeSyntaxKind::Interface
        } else if header.contains("enum class") {
            TypeSyntaxKind::Enum
        } else if modifiers.contains(SyntaxModifiers::DATA) {
            TypeSyntaxKind::Record
        } else {
            TypeSyntaxKind::Class
        }
    };

    let mut bases = Vec::new();
    let mut members = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.delegation_specifier {
                lower_delegation_specifier(arena, c, source, &mut bases);
            } else if cid == k.primary_constructor {
                collect_primary_ctor_members(arena, c, source, &mut members);
            } else if cid == k.class_body || cid == k.enum_class_body {
                let mut bc = c.walk();
                if bc.goto_first_child() {
                    loop {
                        let m = bc.node();
                        if m.is_named() && !is_comment(m, k) {
                            members.push(convert_node(arena, m, source, true));
                        }
                        if !bc.goto_next_sibling() {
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

fn lower_delegation_specifier(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let type_node = first_descendant_of_kind(node, k.user_type).unwrap_or(node);
    let raw = node_text_trimmed(node, source);
    let is_interface = !raw.contains('(');
    let tr = alloc_type_ref(arena, type_node);
    out.push(arena.alloc(
        ts_node_span(node),
        NodePayload::BaseTypeClause {
            type_ref: tr,
            is_interface,
        },
    ));
}

fn collect_primary_ctor_members(
    arena: &mut UastArena,
    ctor: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = ctor.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.kind_id() == k.class_parameter {
            let mut anns = Vec::new();
            let mut mods = extract_kotlin_modifiers_and_annotations(arena, c, source, &mut anns);
            let annotations = arena.push_children(&anns);
            let txt = node_text_trimmed(c, source);
            let is_prop = txt.contains("val ") || txt.contains("var ");
            if txt.contains("val ") {
                mods.insert(SyntaxModifiers::READONLY);
            } else if txt.contains("var ") {
                mods.insert(SyntaxModifiers::MUTABLE);
            }
            let name = first_child_of_kind_id(c, k.simple_identifier)
                .or_else(|| first_child_of_kind_id(c, k.identifier))
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let type_ref = first_type_child(c, k).map(|t| alloc_type_ref(arena, t));
            if is_prop {
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Property,
                        name,
                        modifiers: mods,
                        type_ref,
                        initializer: None,
                        annotations,
                    },
                ));
            } else {
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name,
                        modifiers: mods,
                        passing_mode: ParameterPassingMode::Value,
                        type_ref,
                        default_value: None,
                        pattern: None,
                        annotations,
                    },
                ));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_function_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let mut anns = Vec::new();
    let modifiers = extract_kotlin_modifiers_and_annotations(arena, node, source, &mut anns);
    let annotations = arena.push_children(&anns);

    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
        .or_else(|| first_child_of_kind_id(node, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut params = Vec::new();
    if let Some(fvp) = first_child_of_kind_id(node, k.function_value_parameters) {
        let mut pending_anns = Vec::new();
        let mut pc = fvp.walk();
        if pc.goto_first_child() {
            loop {
                let c = pc.node();
                let cid = c.kind_id();
                if cid == k.parameter_modifiers {
                    let mut mc = c.walk();
                    if mc.goto_first_child() {
                        loop {
                            let m = mc.node();
                            if m.kind_id() == k.annotation {
                                pending_anns.push(lower_annotation(arena, m, source));
                            }
                            if !mc.goto_next_sibling() {
                                break;
                            }
                        }
                    }
                } else if cid == k.parameter {
                    let pname = first_child_of_kind_id(c, k.simple_identifier)
                        .or_else(|| first_child_of_kind_id(c, k.identifier))
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    let ptype = first_type_child(c, k).map(|t| alloc_type_ref(arena, t));
                    let p_anns = arena.push_children(&pending_anns);
                    pending_anns.clear();
                    params.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::ParameterDeclaration {
                            name: pname,
                            modifiers: SyntaxModifiers::NONE,
                            passing_mode: ParameterPassingMode::Value,
                            type_ref: ptype,
                            default_value: None,
                            pattern: None,
                            annotations: p_anns,
                        },
                    ));
                }
                if !pc.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let parameters = arena.push_children(&params);

    // Receiver type (extension function) is attached via `receiver` field (or appears as a type
    // before `function_value_parameters`); return type appears after `function_value_parameters`.
    let mut seen_params = false;
    let mut receiver_type = node
        .child_by_field_name("receiver")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let mut return_type = None;
    let mut body = None;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.function_value_parameters {
                seen_params = true;
            } else if cid == k.function_body {
                body = first_child_of_kind_id(c, k.statements)
                    .map(|b| convert_node(arena, b, source, false))
                    .or_else(|| Some(convert_node(arena, c, source, false)));
            } else if !seen_params && receiver_type.is_empty() && is_type_kind(cid, k) {
                receiver_type = ts_node_slice(c);
            } else if seen_params && return_type.is_none() && is_type_kind(cid, k) {
                return_type = Some(alloc_type_ref(arena, c));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: if in_type {
                FunctionSyntaxKind::Method
            } else {
                FunctionSyntaxKind::Function
            },
            name,
            receiver_type,
            modifiers,
            annotations,
            parameters,
            return_type,
            body,
        },
    )
}

fn lower_property_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let mut anns = Vec::new();
    let mut modifiers = extract_kotlin_modifiers_and_annotations(arena, node, source, &mut anns);
    let annotations = arena.push_children(&anns);
    let text = node_text_trimmed(node, source);
    if text.starts_with("val ") || text.contains(" val ") {
        modifiers.insert(SyntaxModifiers::READONLY);
    } else if text.starts_with("var ") || text.contains(" var ") {
        modifiers.insert(SyntaxModifiers::MUTABLE);
    }

    let var_decl = first_child_of_kind_id(node, k.variable_declaration);
    let name = var_decl
        .and_then(|vd| {
            first_child_of_kind_id(vd, k.simple_identifier)
                .or_else(|| first_child_of_kind_id(vd, k.identifier))
        })
        .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
        .or_else(|| first_child_of_kind_id(node, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let type_ref = var_decl
        .and_then(|vd| first_type_child(vd, k))
        .or_else(|| first_type_child(node, k))
        .map(|t| alloc_type_ref(arena, t));

    // Initializer is any named expression child after `variable_declaration`.
    let mut seen_var = false;
    let mut init = None;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.variable_declaration {
                seen_var = true;
            } else if seen_var && c.is_named() && !is_comment(c, k) {
                init = Some(convert_node(arena, c, source, false));
                break;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    if in_type {
        let kind = if modifiers.contains(SyntaxModifiers::CONST) {
            MemberSyntaxKind::Constant
        } else {
            MemberSyntaxKind::Property
        };
        arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers,
                type_ref,
                initializer: init,
                annotations,
            },
        )
    } else {
        arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers,
                is_global: false,
                type_ref,
                initializer: init,
            },
        )
    }
}

fn lower_block(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_comment(c, k) {
                has_comment = true;
            } else if c.is_named() {
                stmts.push(convert_node(arena, c, source, false));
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

fn lower_call_expr(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let fn_expr = node.child(0);
    let (receiver, method) = match fn_expr {
        Some(fe) if fe.kind_id() == k.navigation_expression => {
            let mut recv = SourceSlice::EMPTY;
            let mut meth = SourceSlice::EMPTY;
            let mut fc = fe.walk();
            if fc.goto_first_child() {
                let mut first = true;
                loop {
                    let c = fc.node();
                    if c.is_named() && !is_comment(c, k) {
                        if first {
                            recv = ts_node_slice(c);
                            first = false;
                        } else {
                            meth = ts_node_slice(unwrap_navigation_member(c, k));
                        }
                    }
                    if !fc.goto_next_sibling() {
                        break;
                    }
                }
            }
            (recv, meth)
        }
        Some(fe) => (SourceSlice::EMPTY, ts_node_slice(fe)),
        None => (SourceSlice::EMPTY, SourceSlice::EMPTY),
    };

    let mut args = Vec::new();
    let suffix_container = first_child_of_kind_id(node, k.call_suffix).unwrap_or(node);
    if let Some(arg_list) = first_child_of_kind_id(suffix_container, k.value_arguments) {
        let mut ac = arg_list.walk();
        if ac.goto_first_child() {
            loop {
                let c = ac.node();
                if c.kind_id() == k.value_argument {
                    args.push(lower_value_argument(arena, c, source));
                } else if c.is_named() && !is_comment(c, k) {
                    let expr = convert_node(arena, c, source, false);
                    args.push(arena.alloc(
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

    let mut tc = suffix_container.walk();
    if tc.goto_first_child() {
        loop {
            let c = tc.node();
            let cid = c.kind_id();
            if cid == k.annotated_lambda || cid == k.lambda_literal {
                let lam = convert_node(arena, c, source, false);
                args.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(lam),
                    },
                ));
            }
            if !tc.goto_next_sibling() {
                break;
            }
        }
    }

    let arguments = arena.push_children(&args);
    let callee = fn_expr.map(|fe| convert_node(arena, fe, source, false));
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

fn convert_named_children(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
) -> NodeRange {
    let k = kinds();
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_comment(c, k) {
                kids.push(convert_node(arena, c, source, in_type));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    arena.push_children(&kids)
}

fn first_type_child<'a>(node: Node<'a>, k: &KotlinKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if is_type_kind(cid, k) {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn first_descendant_of_kind<'a>(node: Node<'a>, kind_id: u16) -> Option<Node<'a>> {
    if kind_id == 0 {
        return None;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == kind_id {
                return Some(c);
            }
            if let Some(found) = first_descendant_of_kind(c, kind_id) {
                return Some(found);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}
