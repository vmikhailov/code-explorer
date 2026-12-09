//! Tree-sitter Haskell (`arborium-haskell`) CST -> [`UastArena`] lowering pass.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, is_kind, node_text_trimmed, parse_tree, ts_node_slice,
    ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, IdentifierRole,
    LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::kinds;

static HASKELL_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| arborium_haskell::language().into());

pub(crate) fn parse_haskell_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&HASKELL_LANGUAGE, source, "haskell")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    collect_top_level(arena, root, source, &mut kids);
    let children = arena.push_children(&kids);
    let doc = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    doc
}

fn collect_top_level(arena: &mut UastArena, node: Node<'_>, source: &str, out: &mut Vec<NodeId>) {
    let k = kinds();
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() {
            if is_kind(c, k.header) {
                if let Some(m) = first_child_of_kind_id(c, k.module) {
                    let txt = node_text_trimmed(m, source);
                    if !txt.is_empty() && !txt.contains('\n') {
                        out.push(arena.alloc(
                            ts_node_span(c),
                            NodePayload::NamespaceDeclaration {
                                name: ts_node_slice(m),
                                modifiers: SyntaxModifiers::PUBLIC,
                                is_file_scoped: true,
                                children: NodeRange::EMPTY,
                            },
                        ));
                    }
                }
            } else if is_kind(c, k.imports) || is_kind(c, k.declarations) {
                collect_top_level(arena, c, source, out);
            } else {
                out.push(convert_node(arena, c, source, false));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, in_fn: bool) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);

    if is_kind(node, k.module) {
        let txt = node_text_trimmed(node, source);
        if !txt.is_empty() && !txt.contains('\n') {
            return arena.alloc(
                span,
                NodePayload::NamespaceDeclaration {
                    name: ts_node_slice(node),
                    modifiers: SyntaxModifiers::PUBLIC,
                    is_file_scoped: true,
                    children: NodeRange::EMPTY,
                },
            );
        }
    }

    if is_kind(node, k.import) {
        let target = first_child_of_kind_id(node, k.module)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let alias = node
            .child_by_field_name("alias")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let is_wildcard = node.child_by_field_name("names").is_none();
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: target,
                alias,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(node, k.data_type)
        || is_kind(node, k.newtype)
        || is_kind(node, k.type_synonym)
        || is_kind(node, k.class)
    {
        return convert_type_decl(arena, node, source);
    }

    if is_kind(node, k.instance) {
        return convert_instance_decl(arena, node, source);
    }

    if is_kind(node, k.function) || (!in_fn && is_kind(node, k.bind)) {
        return convert_function_decl(arena, node, source);
    }

    if in_fn && is_kind(node, k.bind) {
        return convert_local_bind(arena, node, source);
    }

    if is_kind(node, k.do_expr) {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c, source, true));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        let body = if kids.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::BlockStatement {
                    statements: items,
                    has_comment: false,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::EffectBlock {
                builder: SourceSlice::EMPTY,
                is_async: false,
                body,
            },
        );
    }

    if is_kind(node, k.apply) {
        return convert_apply(arena, node, source);
    }

    if is_kind(node, k.conditional) {
        let cond = node
            .child_by_field_name("if")
            .map(|n| convert_node(arena, n, source, true));
        let body = node
            .child_by_field_name("then")
            .map(|n| convert_node(arena, n, source, true));
        let else_branch = node
            .child_by_field_name("else")
            .map(|n| convert_node(arena, n, source, true));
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

    if is_kind(node, k.case) {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c, source, true));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let condition = kids.first().copied();
        let rest = if kids.len() > 1 {
            arena.push_children(&kids[1..])
        } else {
            NodeRange::EMPTY
        };
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
                is_async: false,
                condition,
                body: None,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: rest,
            },
        );
    }

    if is_kind(node, k.lambda) {
        let mut params = Vec::new();
        let mut body_kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    if is_kind(c, k.patterns) {
                        collect_pattern_params(arena, c, &mut params);
                    } else {
                        body_kids.push(convert_node(arena, c, source, true));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let param_range = arena.push_children(&params);
        let body = wrap_body(arena, span, body_kids);
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters: param_range,
                body,
            },
        );
    }

    if is_kind(node, k.string) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.integer_lit) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.float_lit) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.char_lit) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Char,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.variable) || is_kind(node, k.qualified) {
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
                kids.push(convert_node(arena, c, source, in_fn));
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

fn convert_type_decl(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let kind = if is_kind(node, k.class) {
        TypeSyntaxKind::Trait
    } else if is_kind(node, k.newtype) {
        TypeSyntaxKind::Record
    } else if is_kind(node, k.type_synonym) {
        TypeSyntaxKind::TypeAlias
    } else {
        TypeSyntaxKind::SumType
    };
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.name))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut members = Vec::new();
    collect_haskell_type_members(arena, node, source, &mut members);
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

fn collect_haskell_type_members(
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
        let c = cursor.node();
        if c.is_named() {
            if is_kind(c, k.data_constructors) {
                collect_haskell_type_members(arena, c, source, out);
            } else if is_kind(c, k.data_constructor) {
                if let Some(ctor) = first_child_of_kind_id(c, k.constructor)
                    .or_else(|| first_child_of_kind_id(c, k.name))
                {
                    out.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Variant,
                            name: ts_node_slice(ctor),
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: None,
                            initializer: None,
                            annotations: NodeRange::EMPTY,
                        },
                    ));
                }
                collect_haskell_type_members(arena, c, source, out);
            } else if is_kind(c, k.record) {
                collect_haskell_type_members(arena, c, source, out);
            } else if is_kind(c, k.field) {
                if let Some(fvar) = first_child_of_kind_id(c, k.variable) {
                    out.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Field,
                            name: ts_node_slice(fvar),
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: None,
                            initializer: None,
                            annotations: NodeRange::EMPTY,
                        },
                    ));
                }
            } else if is_kind(c, k.signature) {
                if let Some(mname) = c
                    .child_by_field_name("name")
                    .or_else(|| first_child_of_kind_id(c, k.variable))
                {
                    out.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::FunctionDeclaration {
                            kind: FunctionSyntaxKind::Method,
                            name: ts_node_slice(mname),
                            receiver_type: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations: NodeRange::EMPTY,
                            parameters: NodeRange::EMPTY,
                            return_type: None,
                            body: None,
                        },
                    ));
                }
            } else if is_kind(c, k.function) {
                out.push(convert_function_decl(arena, c, source));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn convert_instance_decl(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let trait_type = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.name))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let target_type = node
        .child_by_field_name("patterns")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut members = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && (is_kind(c, k.function) || is_kind(c, k.bind)) {
                members.push(convert_function_decl(arena, c, source));
            } else if c.is_named() && is_kind(c, k.declarations) {
                let mut inner = c.walk();
                if inner.goto_first_child() {
                    loop {
                        let d = inner.node();
                        if d.is_named() && (is_kind(d, k.function) || is_kind(d, k.bind)) {
                            members.push(convert_function_decl(arena, d, source));
                        }
                        if !inner.goto_next_sibling() {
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
    let member_range = arena.push_children(&members);
    arena.alloc(
        span,
        NodePayload::ImplDeclaration {
            target_type,
            trait_type,
            annotations: NodeRange::EMPTY,
            members: member_range,
        },
    )
}

fn convert_function_decl(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.variable));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_id = name_node.map(|n| n.id());

    let mut params = Vec::new();
    let mut body_kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && Some(c.id()) != name_id {
                if is_kind(c, k.patterns) {
                    collect_pattern_params(arena, c, &mut params);
                } else {
                    body_kids.push(convert_node(arena, c, source, true));
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let param_range = arena.push_children(&params);
    let body = wrap_body(arena, span, body_kids);
    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: param_range,
            return_type: None,
            body,
        },
    )
}

fn convert_local_bind(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.variable));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_id = name_node.map(|n| n.id());

    let mut init_kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && Some(c.id()) != name_id {
                init_kids.push(convert_node(arena, c, source, true));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let initializer = wrap_body(arena, span, init_kids);
    arena.alloc(
        span,
        NodePayload::VariableDeclaration {
            name,
            modifiers: SyntaxModifiers::NONE,
            is_global: false,
            type_ref: None,
            initializer,
        },
    )
}

fn convert_apply(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(node);
    let mut fn_node_opt = node.child_by_field_name("function");
    let mut arg_nodes = Vec::new();

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                if fn_node_opt.is_none() {
                    fn_node_opt = Some(c);
                } else if fn_node_opt.is_some_and(|f| f.id() != c.id()) {
                    arg_nodes.push(c);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let (callee, method) = match fn_node_opt {
        Some(f) => {
            let cid = convert_node(arena, f, source, true);
            (Some(cid), ts_node_slice(f))
        }
        None => (None, SourceSlice::EMPTY),
    };

    let mut args = Vec::with_capacity(arg_nodes.len());
    for a in arg_nodes {
        let a_span = ts_node_span(a);
        let expr = convert_node(arena, a, source, true);
        args.push(arena.alloc(
            a_span,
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
            kind: CallSyntaxKind::Function,
            semantics: CallValueSemantics::None,
            callee,
            receiver: SourceSlice::EMPTY,
            method,
            arguments,
        },
    )
}

fn collect_pattern_params(arena: &mut UastArena, pat_node: Node<'_>, out: &mut Vec<NodeId>) {
    let k = kinds();
    let mut cursor = pat_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() {
            if is_kind(c, k.variable) {
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name: ts_node_slice(c),
                        modifiers: SyntaxModifiers::NONE,
                        passing_mode: ParameterPassingMode::Value,
                        type_ref: None,
                        default_value: None,
                        pattern: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            } else {
                collect_pattern_params(arena, c, out);
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn wrap_body(arena: &mut UastArena, span: ce_uast::TextSpan, kids: Vec<NodeId>) -> Option<NodeId> {
    if kids.is_empty() {
        None
    } else if kids.len() == 1 {
        Some(kids[0])
    } else {
        let items = arena.push_children(&kids);
        Some(arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        ))
    }
}
