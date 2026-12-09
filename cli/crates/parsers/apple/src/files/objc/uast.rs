//! Tree-sitter Objective-C (`arborium-objc`) CST -> [`UastArena`] lowering pass.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, is_kind, node_text_trimmed, parse_tree, ts_node_slice,
    ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, IdentifierRole,
    LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{ObjcKinds, kinds};

static OBJC_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_objc::language().into());

pub(crate) fn parse_objc_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&OBJC_LANGUAGE, source, "objc")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(root);
    let k = kinds();
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_kind(c, k.comment) {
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
    let span = ts_node_span(node);

    if is_kind(node, k.preproc_include) {
        let target = first_child_of_kind_id(node, k.system_lib_string)
            .or_else(|| first_child_of_kind_id(node, k.string_literal))
            .map(|n| strip_delimiters(n, source))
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

    if is_kind(node, k.module_import) {
        let target = first_child_of_kind_id(node, k.identifier)
            .map(ts_node_slice)
            .unwrap_or_else(|| {
                let s = node.start_byte();
                let e = node.end_byte();
                let raw = source.get(s..e).unwrap_or("");
                let trimmed = raw
                    .strip_prefix("@import")
                    .unwrap_or(raw)
                    .trim()
                    .trim_end_matches(';')
                    .trim();
                let off = (trimmed.as_ptr() as usize).saturating_sub(source.as_ptr() as usize);
                SourceSlice::new(off, off + trimmed.len())
            });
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

    if is_kind(node, k.class_interface)
        || is_kind(node, k.class_implementation)
        || is_kind(node, k.protocol_declaration)
    {
        return lower_objc_type(arena, node, source, k);
    }

    if is_kind(node, k.method_definition) || is_kind(node, k.method_declaration) {
        return lower_objc_method(arena, node, source, k);
    }

    if is_kind(node, k.function_definition) {
        return lower_c_function(arena, node, source, k);
    }

    if is_kind(node, k.property_declaration) {
        return lower_property(arena, node, source, k);
    }

    if is_kind(node, k.declaration) {
        let ty = node.child_by_field_name("type").map(|t| {
            arena.alloc(
                ts_node_span(t),
                NodePayload::TypeReference {
                    kind: if is_kind(t, k.primitive_type) {
                        TypeRefKind::Predefined
                    } else {
                        TypeRefKind::Named
                    },
                    name: ts_node_slice(t),
                    type_args: NodeRange::EMPTY,
                },
            )
        });
        let decl = node.child_by_field_name("declarator");
        let (name, init) = match decl {
            Some(d) if is_kind(d, k.init_declarator) => {
                let n = d
                    .child_by_field_name("declarator")
                    .and_then(|inner| find_first_identifier(inner, k))
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let v = d
                    .child_by_field_name("value")
                    .map(|val| convert_node(arena, val, source, false));
                (n, v)
            }
            Some(d) => (
                find_first_identifier(d, k)
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                None,
            ),
            None => (SourceSlice::EMPTY, None),
        };
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers: SyntaxModifiers::NONE,
                is_global: !in_type,
                type_ref: ty,
                initializer: init,
            },
        );
    }

    if is_kind(node, k.compound_statement) {
        return lower_block(arena, node, source, k);
    }

    if is_kind(node, k.if_statement) {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source, false));
        let else_branch = node
            .child_by_field_name("alternative")
            .map(|a| convert_node(arena, a, source, false));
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

    if is_kind(node, k.for_statement)
        || is_kind(node, k.while_statement)
        || is_kind(node, k.do_statement)
    {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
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
                children: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(node, k.switch_statement) {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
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

    if is_kind(node, k.try_statement) {
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, false));
        let mut catches = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_kind(c, k.catch_clause) {
                    let cbody = first_child_of_kind_id(c, k.compound_statement)
                        .map(|b| lower_block(arena, b, source, k));
                    catches.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::CatchClause {
                            exception_type: SourceSlice::EMPTY,
                            binding: SourceSlice::EMPTY,
                            body: cbody,
                        },
                    ));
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
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(node, k.return_statement) {
        let expr = first_named_non_comment(node, k)
            .map(|e| convert_node(arena, e, source, false));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if is_kind(node, k.message_expression) {
        return lower_message_send(arena, node, source, k);
    }

    if is_kind(node, k.call_expression) {
        return lower_c_call(arena, node, source, k);
    }

    if is_kind(node, k.binary_expression) {
        let left = node
            .child_by_field_name("left")
            .map(|l| convert_node(arena, l, source, false));
        let right = node
            .child_by_field_name("right")
            .map(|r| convert_node(arena, r, source, false));
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if is_kind(node, k.assignment_expression) {
        let left = node
            .child_by_field_name("left")
            .map(|l| convert_node(arena, l, source, false));
        let right = node
            .child_by_field_name("right")
            .map(|r| convert_node(arena, r, source, false));
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if is_kind(node, k.unary_expression) {
        let operand = node
            .child_by_field_name("argument")
            .or_else(|| first_named_non_comment(node, k))
            .map(|a| convert_node(arena, a, source, false));
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op,
                operand,
            },
        );
    }

    if is_kind(node, k.field_expression) {
        let obj = node
            .child_by_field_name("argument")
            .map(|o| convert_node(arena, o, source, false));
        let member = node
            .child_by_field_name("field")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::MemberAccessExpression {
                object: obj,
                member,
            },
        );
    }

    if is_kind(node, k.parenthesized_expression) {
        let inner = first_named_non_comment(node, k)
            .map(|e| convert_node(arena, e, source, false));
        return arena.alloc(span, NodePayload::ParenthesizedExpression { expression: inner });
    }

    if is_kind(node, k.string_literal) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.number_literal) {
        let txt = node_text_trimmed(node, source);
        let kind = if txt.contains('.') {
            LiteralSyntaxKind::Float
        } else {
            LiteralSyntaxKind::Integer
        };
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.identifier) {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    if is_kind(node, k.expression_statement)
        && let Some(inner) = first_named_non_comment(node, k)
    {
        return convert_node(arena, inner, source, in_type);
    }

    let kids = convert_named_children(arena, node, source, in_type, k);
    let items = arena.push_children(&kids);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn lower_objc_type(arena: &mut UastArena, node: Node<'_>, source: &str, k: &ObjcKinds) -> NodeId {
    let span = ts_node_span(node);
    let mut ident_nodes = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.identifier) || is_kind(c, k.type_identifier) {
                ident_nodes.push(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let name = ident_nodes
        .first()
        .map(|n| ts_node_slice(*n))
        .unwrap_or(SourceSlice::EMPTY);

    let kind = if is_kind(node, k.protocol_declaration) {
        TypeSyntaxKind::Protocol
    } else if is_kind(node, k.class_interface) {
        TypeSyntaxKind::Interface
    } else {
        TypeSyntaxKind::Class
    };

    let mut bases = Vec::new();
    let super_node = node.child_by_field_name("superclass").or_else(|| {
        let first_line = node_text_trimmed(node, source).lines().next().unwrap_or("");
        if first_line.contains(':') {
            ident_nodes.get(1).copied()
        } else {
            None
        }
    });
    if let Some(sup) = super_node {
        let tr = arena.alloc(
            ts_node_span(sup),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(sup),
                type_args: NodeRange::EMPTY,
            },
        );
        bases.push(arena.alloc(
            ts_node_span(sup),
            NodePayload::BaseTypeClause {
                type_ref: tr,
                is_interface: false,
            },
        ));
    }

    if let Some(plist) = find_descendant_by_kid(node, k.protocol_reference_list) {
        let mut pc = plist.walk();
        if pc.goto_first_child() {
            loop {
                let p = pc.node();
                if is_kind(p, k.identifier) || is_kind(p, k.type_identifier) {
                    let tr = arena.alloc(
                        ts_node_span(p),
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: ts_node_slice(p),
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    bases.push(arena.alloc(
                        ts_node_span(p),
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface: true,
                        },
                    ));
                }
                if !pc.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let base_types = arena.push_children(&bases);

    let mut members = Vec::new();
    let mut mc = node.walk();
    if mc.goto_first_child() {
        loop {
            let c = mc.node();
            if c.is_named()
                && !is_kind(c, k.comment)
                && !is_kind(c, k.identifier)
                && !is_kind(c, k.type_identifier)
                && !is_kind(c, k.protocol_reference_list)
            {
                members.push(convert_node(arena, c, source, true));
            }
            if !mc.goto_next_sibling() {
                break;
            }
        }
    }
    let member_range = arena.push_children(&members);

    let tid = arena.alloc(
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
    arena.set_parents(base_types, tid);
    arena.set_parents(member_range, tid);
    tid
}

fn lower_objc_method(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &ObjcKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let mut mods = SyntaxModifiers::PUBLIC;
    if node_text_trimmed(node, source).starts_with('+') {
        mods.insert(SyntaxModifiers::STATIC);
    }

    let mut name = SourceSlice::EMPTY;
    let mut params = Vec::new();
    let mut body = None;

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.identifier) && name.is_empty() {
                name = ts_node_slice(c);
            } else if is_kind(c, k.method_parameter) {
                if name.is_empty()
                    && let Some(id) = first_child_of_kind_id(c, k.identifier)
                {
                    name = ts_node_slice(id);
                }
                let pname = last_identifier_in(c, k)
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                params.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name: pname,
                        modifiers: SyntaxModifiers::NONE,
                        passing_mode: ParameterPassingMode::Value,
                        type_ref: None,
                        default_value: None,
                        pattern: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            } else if is_kind(c, k.compound_statement) {
                body = Some(lower_block(arena, c, source, k));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let parameters = arena.push_children(&params);
    let fn_id = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Method,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations: NodeRange::EMPTY,
            parameters,
            return_type: None,
            body,
        },
    );
    arena.set_parents(parameters, fn_id);
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn lower_c_function(arena: &mut UastArena, node: Node<'_>, source: &str, k: &ObjcKinds) -> NodeId {
    let span = ts_node_span(node);
    let decl = find_descendant_by_kid(node, k.function_declarator);
    let name = decl
        .and_then(|d| first_child_of_kind_id(d, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut params = Vec::new();
    if let Some(d) = decl
        && let Some(plist) = first_child_of_kind_id(d, k.parameter_list)
    {
        let mut pc = plist.walk();
        if pc.goto_first_child() {
            loop {
                let p = pc.node();
                if is_kind(p, k.parameter_declaration) {
                    let pname = find_first_identifier(p, k)
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    params.push(arena.alloc(
                        ts_node_span(p),
                        NodePayload::ParameterDeclaration {
                            name: pname,
                            modifiers: SyntaxModifiers::NONE,
                            passing_mode: ParameterPassingMode::Value,
                            type_ref: None,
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
    let parameters = arena.push_children(&params);
    let body = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.compound_statement))
        .map(|b| lower_block(arena, b, source, k));

    let fn_id = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters,
            return_type: None,
            body,
        },
    );
    arena.set_parents(parameters, fn_id);
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn lower_property(arena: &mut UastArena, node: Node<'_>, _source: &str, k: &ObjcKinds) -> NodeId {
    let span = ts_node_span(node);
    let name = last_identifier_in(node, k)
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let type_ref = find_descendant_by_kid(node, k.type_identifier).map(|t| {
        arena.alloc(
            ts_node_span(t),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(t),
                type_args: NodeRange::EMPTY,
            },
        )
    });
    arena.alloc(
        span,
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::Property,
            name,
            modifiers: SyntaxModifiers::PUBLIC,
            type_ref,
            initializer: None,
            annotations: NodeRange::EMPTY,
        },
    )
}

fn lower_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &ObjcKinds) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.comment) {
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
    let bid = arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements,
            has_comment,
        },
    );
    arena.set_parents(statements, bid);
    bid
}

fn lower_message_send(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &ObjcKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let recv_node = node.child_by_field_name("receiver");
    let meth_node = node.child_by_field_name("method");
    let receiver = recv_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let method = meth_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);

    let mut args = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let is_recv = recv_node.is_some_and(|r| r.id() == c.id());
            let is_meth = meth_node.is_some_and(|m| m.id() == c.id());
            if c.is_named() && !is_kind(c, k.comment) && !is_recv && !is_meth {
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
    let cid = arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Method,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver,
            method,
            arguments,
        },
    );
    arena.set_parents(arguments, cid);
    cid
}

fn lower_c_call(arena: &mut UastArena, node: Node<'_>, source: &str, k: &ObjcKinds) -> NodeId {
    let span = ts_node_span(node);
    let fn_node = node.child_by_field_name("function");
    let (kind, receiver, method, callee) = match fn_node {
        Some(f) if is_kind(f, k.field_expression) => {
            let recv = f
                .child_by_field_name("argument")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let meth = f
                .child_by_field_name("field")
                .map(ts_node_slice)
                .unwrap_or_else(|| ts_node_slice(f));
            let c = convert_node(arena, f, source, false);
            (CallSyntaxKind::Method, recv, meth, Some(c))
        }
        Some(f) => {
            let meth = ts_node_slice(f);
            let c = convert_node(arena, f, source, false);
            (CallSyntaxKind::Function, SourceSlice::EMPTY, meth, Some(c))
        }
        None => (
            CallSyntaxKind::Function,
            SourceSlice::EMPTY,
            SourceSlice::EMPTY,
            None,
        ),
    };

    let mut args = Vec::new();
    if let Some(alist) = node
        .child_by_field_name("arguments")
        .or_else(|| first_child_of_kind_id(node, k.argument_list))
    {
        let mut cursor = alist.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c, k.comment) {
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
    let cid = arena.alloc(
        span,
        NodePayload::CallExpression {
            kind,
            semantics: CallValueSemantics::None,
            callee,
            receiver,
            method,
            arguments,
        },
    );
    arena.set_parents(arguments, cid);
    cid
}

fn strip_delimiters(node: Node<'_>, source: &str) -> SourceSlice {
    let s = node.start_byte();
    let e = node.end_byte();
    let raw = source.get(s..e).unwrap_or("");
    let start_trim = if raw.starts_with('"') || raw.starts_with('<') {
        1
    } else {
        0
    };
    let end_trim = if raw.ends_with('"') || raw.ends_with('>') {
        1
    } else {
        0
    };
    if s + start_trim < e.saturating_sub(end_trim) {
        SourceSlice::new(s + start_trim, e - end_trim)
    } else {
        ts_node_slice(node)
    }
}

fn find_descendant_by_kid<'a>(node: Node<'a>, target_kid: u16) -> Option<Node<'a>> {
    if is_kind(node, target_kid) {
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

fn find_first_identifier<'a>(node: Node<'a>, k: &ObjcKinds) -> Option<Node<'a>> {
    find_descendant_by_kid(node, k.identifier)
}

fn last_identifier_in<'a>(node: Node<'a>, k: &ObjcKinds) -> Option<Node<'a>> {
    let mut last = None;
    collect_last_id(node, k.identifier, &mut last);
    last
}

fn collect_last_id<'a>(node: Node<'a>, id_kid: u16, out: &mut Option<Node<'a>>) {
    if is_kind(node, id_kid) {
        *out = Some(node);
        return;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            collect_last_id(cursor.node(), id_kid, out);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn first_named_non_comment<'a>(node: Node<'a>, k: &ObjcKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_kind(c, k.comment) {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn convert_named_children(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
    k: &ObjcKinds,
) -> Vec<NodeId> {
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_kind(c, k.comment) {
                kids.push(convert_node(arena, c, source, in_type));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    kids
}
