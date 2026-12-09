//! Tree-sitter Erlang (`arborium-erlang`) CST -> [`UastArena`] lowering pass.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, is_kind, parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{ErlangKinds, kinds};

static ERLANG_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_erlang::language().into());

pub(crate) fn parse_erlang_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&ERLANG_LANGUAGE, source, "erlang")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(root);
    let k = kinds();

    let mut module_name: Option<SourceSlice> = None;
    let mut doc_kids = Vec::new();
    let mut mod_bases = Vec::new();
    let mut mod_anns = Vec::new();
    let mut mod_members = Vec::new();

    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.comment) || !c.is_named() {
                if !cursor.goto_next_sibling() {
                    break;
                }
                continue;
            }

            if is_kind(c, k.module_attribute) {
                if let Some(a) = first_child_of_kind_id(c, k.atom) {
                    module_name = Some(ts_node_slice(a));
                }
            } else if is_kind(c, k.behaviour_attribute) {
                if let Some(a) = first_child_of_kind_id(c, k.atom) {
                    let tr = arena.alloc(
                        ts_node_span(a),
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: ts_node_slice(a),
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    mod_bases.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface: true,
                        },
                    ));
                }
            } else if is_kind(c, k.pp_include)
                || is_kind(c, k.pp_include_lib)
                || is_kind(c, k.import_attribute)
            {
                let target = first_child_of_kind_id(c, k.string)
                    .map(|s| strip_quotes(s, source))
                    .or_else(|| first_child_of_kind_id(c, k.atom).map(ts_node_slice))
                    .unwrap_or(SourceSlice::EMPTY);
                doc_kids.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ImportDeclaration {
                        source: target,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            } else if is_kind(c, k.export_attribute) || is_kind(c, k.spec) {
                let label = if is_kind(c, k.export_attribute) {
                    arena.intern_str("export")
                } else {
                    arena.intern_str("spec")
                };
                mod_anns.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::Annotation {
                        name: label,
                        arguments: NodeRange::EMPTY,
                    },
                ));
            } else if is_kind(c, k.record_decl) {
                mod_members.push(lower_record(arena, c, source, k));
            } else if is_kind(c, k.fun_decl) {
                mod_members.push(lower_fun_decl(arena, c, source, k));
            } else if is_kind(c, k.pp_define) {
                let name = first_child_of_kind_id(c, k.atom)
                    .or_else(|| first_child_of_kind_id(c, k.var))
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                mod_members.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Constant,
                        name,
                        modifiers: SyntaxModifiers::CONST.union(SyntaxModifiers::PUBLIC),
                        type_ref: None,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            } else {
                mod_members.push(convert_node(arena, c, source));
            }

            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    if let Some(mname) = module_name {
        let anns = arena.push_children(&mod_anns);
        let bases = arena.push_children(&mod_bases);
        let members = arena.push_children(&mod_members);
        let mod_tid = arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name: mname,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: anns,
                base_types: bases,
                members,
            },
        );
        arena.set_parents(anns, mod_tid);
        arena.set_parents(bases, mod_tid);
        arena.set_parents(members, mod_tid);
        doc_kids.push(mod_tid);
    } else {
        doc_kids.extend(mod_members);
    }

    let children = arena.push_children(&doc_kids);
    let doc = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    doc
}

fn lower_record(arena: &mut UastArena, node: Node<'_>, _source: &str, k: &ErlangKinds) -> NodeId {
    let span = ts_node_span(node);
    let name = first_child_of_kind_id(node, k.atom)
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let mut fields = Vec::new();
    collect_record_fields(arena, node, k, &mut fields);
    let members = arena.push_children(&fields);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Record,
            name,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members,
        },
    );
    arena.set_parents(members, tid);
    tid
}

fn collect_record_fields(
    arena: &mut UastArena,
    node: Node<'_>,
    k: &ErlangKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if is_kind(c, k.record_field) {
            let fname = first_child_of_kind_id(c, k.atom)
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            out.push(arena.alloc(
                ts_node_span(c),
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Field,
                    name: fname,
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    initializer: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
        } else if c.is_named() {
            collect_record_fields(arena, c, k, out);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_fun_decl(arena: &mut UastArena, node: Node<'_>, source: &str, k: &ErlangKinds) -> NodeId {
    let span = ts_node_span(node);
    let first_clause = first_child_of_kind_id(node, k.function_clause);
    let name = first_clause
        .and_then(|cl| first_child_of_kind_id(cl, k.atom))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut params = Vec::new();
    if let Some(cl) = first_clause
        && let Some(eargs) = first_child_of_kind_id(cl, k.expr_args)
    {
        let mut pc = eargs.walk();
        if pc.goto_first_child() {
            loop {
                let p = pc.node();
                if p.is_named() && !is_kind(p, k.comment) {
                    let pname = if is_kind(p, k.var) || is_kind(p, k.atom) {
                        ts_node_slice(p)
                    } else {
                        SourceSlice::EMPTY
                    };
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

    let mut body_stmts = Vec::new();
    let mut has_comment = false;
    let mut cc = node.walk();
    if cc.goto_first_child() {
        loop {
            let c = cc.node();
            if is_kind(c, k.comment) {
                has_comment = true;
            } else if is_kind(c, k.function_clause)
                && let Some(cb) = first_child_of_kind_id(c, k.clause_body)
            {
                let mut bc = cb.walk();
                if bc.goto_first_child() {
                    loop {
                        let s = bc.node();
                        if is_kind(s, k.comment) {
                            has_comment = true;
                        } else if s.is_named() {
                            body_stmts.push(convert_node(arena, s, source));
                        }
                        if !bc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            if !cc.goto_next_sibling() {
                break;
            }
        }
    }
    let statements = arena.push_children(&body_stmts);
    let body = Some(arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements,
            has_comment,
        },
    ));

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

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);

    if is_kind(node, k.call) {
        return lower_call(arena, node, source, k);
    }

    if is_kind(node, k.case_expr) || is_kind(node, k.if_expr) {
        let kids = convert_named_children(arena, node, source, k);
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: if is_kind(node, k.if_expr) {
                    ControlFlowKind::If
                } else {
                    ControlFlowKind::Switch
                },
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

    if is_kind(node, k.try_expr) || is_kind(node, k.catch_expr) || is_kind(node, k.receive_expr) {
        let kids = convert_named_children(arena, node, source, k);
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Try,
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

    if is_kind(node, k.anonymous_fun) {
        let kids = convert_named_children(arena, node, source, k);
        let statements = arena.push_children(&kids);
        let body = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements,
                has_comment: false,
            },
        );
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters: NodeRange::EMPTY,
                body: Some(body),
            },
        );
    }

    if is_kind(node, k.match_expr) {
        let left = node
            .child_by_field_name("lhs")
            .or_else(|| node.named_child(0))
            .map(|l| convert_node(arena, l, source));
        let right = node
            .child_by_field_name("rhs")
            .or_else(|| node.named_child(1))
            .map(|r| convert_node(arena, r, source));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator: SourceSlice::EMPTY,
                left,
                right,
            },
        );
    }

    if is_kind(node, k.binary_op_expr) {
        let left = node
            .child_by_field_name("lhs")
            .or_else(|| node.named_child(0))
            .map(|l| convert_node(arena, l, source));
        let right = node
            .child_by_field_name("rhs")
            .or_else(|| node.named_child(1))
            .map(|r| convert_node(arena, r, source));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: SourceSlice::EMPTY,
                left,
                right,
            },
        );
    }

    if is_kind(node, k.unary_op_expr) {
        let operand = node
            .child_by_field_name("operand")
            .or_else(|| node.named_child(0))
            .map(|o| convert_node(arena, o, source));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: SourceSlice::EMPTY,
                operand,
            },
        );
    }

    if is_kind(node, k.list) || is_kind(node, k.tuple) || is_kind(node, k.map_expr) {
        let kind = if is_kind(node, k.map_expr) {
            CollectionSyntaxKind::Map
        } else if is_kind(node, k.tuple) {
            CollectionSyntaxKind::Tuple
        } else {
            CollectionSyntaxKind::Array
        };
        let elems = convert_named_children(arena, node, source, k);
        let elements = arena.push_children(&elems);
        return arena.alloc(span, NodePayload::CollectionExpression { kind, elements });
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

    if is_kind(node, k.integer) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.float) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.var) || is_kind(node, k.atom) {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    let kids = convert_named_children(arena, node, source, k);
    let items = arena.push_children(&kids);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn lower_call(arena: &mut UastArena, node: Node<'_>, source: &str, k: &ErlangKinds) -> NodeId {
    let span = ts_node_span(node);
    let expr_node = node.child_by_field_name("expr");
    let (kind, receiver, method, callee) = match expr_node {
        Some(e) if is_kind(e, k.remote) => {
            let recv = e
                .child_by_field_name("module")
                .or_else(|| first_child_of_kind_id(e, k.remote_module))
                .or_else(|| e.named_child(0))
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let meth = e
                .child_by_field_name("fun")
                .or_else(|| e.named_child(1))
                .map(ts_node_slice)
                .unwrap_or_else(|| ts_node_slice(e));
            let c = convert_node(arena, e, source);
            (CallSyntaxKind::Method, recv, meth, Some(c))
        }
        Some(e) => {
            let meth = ts_node_slice(e);
            let c = convert_node(arena, e, source);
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
    if let Some(eargs) = node
        .child_by_field_name("args")
        .or_else(|| first_child_of_kind_id(node, k.expr_args))
    {
        let mut cursor = eargs.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c, k.comment) {
                    let expr = convert_node(arena, c, source);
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

fn strip_quotes(node: Node<'_>, source: &str) -> SourceSlice {
    let s = node.start_byte();
    let e = node.end_byte();
    let raw = source.get(s..e).unwrap_or("");
    let start_trim = if raw.starts_with('"') { 1 } else { 0 };
    let end_trim = if raw.ends_with('"') { 1 } else { 0 };
    if s + start_trim < e.saturating_sub(end_trim) {
        SourceSlice::new(s + start_trim, e - end_trim)
    } else {
        ts_node_slice(node)
    }
}

fn convert_named_children(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &ErlangKinds,
) -> Vec<NodeId> {
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_kind(c, k.comment) {
                kids.push(convert_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    kids
}
