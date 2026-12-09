//! Tree-sitter Elixir (`arborium-elixir`) CST -> [`UastArena`] lowering pass.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, is_kind, node_text_trimmed, parse_tree, ts_node_slice,
    ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{ElixirKinds, kinds};

static ELIXIR_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_elixir::language().into());

pub(crate) fn parse_elixir_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&ELIXIR_LANGUAGE, source, "elixir")?;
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
    let span = ts_node_span(node);

    if is_kind(node, k.call) {
        return lower_elixir_call(arena, node, source, k);
    }

    if is_kind(node, k.do_block) {
        return lower_do_block(arena, node, source, k);
    }

    if is_kind(node, k.unary_operator) {
        let op_node = node.child_by_field_name("operator");
        let op_txt = op_node.map(|o| node_text_trimmed(o, source)).unwrap_or("");
        if op_txt == "@"
            && let Some(operand) = node.child_by_field_name("operand")
        {
            if is_kind(operand, k.call) {
                let name = operand
                    .child_by_field_name("target")
                    .map(ts_node_slice)
                    .unwrap_or_else(|| ts_node_slice(operand));
                let mut args = Vec::new();
                if let Some(alist) = first_child_of_kind_id(operand, k.arguments) {
                    collect_elixir_args(arena, alist, source, k, &mut args);
                }
                let arguments = arena.push_children(&args);
                return arena.alloc(span, NodePayload::Annotation { name, arguments });
            }
            return arena.alloc(
                span,
                NodePayload::Annotation {
                    name: ts_node_slice(operand),
                    arguments: NodeRange::EMPTY,
                },
            );
        }
        let operand = node
            .child_by_field_name("operand")
            .map(|o| convert_node(arena, o, source));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                operand,
            },
        );
    }

    if is_kind(node, k.binary_operator) {
        let op_node = node.child_by_field_name("operator");
        let op_txt = op_node.map(|o| node_text_trimmed(o, source)).unwrap_or("");
        let left_node = node.child_by_field_name("left");
        let right_node = node.child_by_field_name("right");

        if op_txt == "|>" {
            let left_id = left_node.map(|l| convert_node(arena, l, source));
            let (recv, meth, mut args) = if let Some(r) = right_node {
                extract_pipe_rhs(arena, r, source, k)
            } else {
                (SourceSlice::EMPTY, SourceSlice::EMPTY, Vec::new())
            };
            if let Some(lid) = left_id {
                let lsp = left_node.map(ts_node_span).unwrap_or(span);
                args.insert(
                    0,
                    arena.alloc(
                        lsp,
                        NodePayload::Argument {
                            name: SourceSlice::EMPTY,
                            expression: Some(lid),
                        },
                    ),
                );
            }
            let arguments = arena.push_children(&args);
            return arena.alloc(
                span,
                NodePayload::CallExpression {
                    kind: CallSyntaxKind::Pipe,
                    semantics: CallValueSemantics::None,
                    callee: None,
                    receiver: recv,
                    method: meth,
                    arguments,
                },
            );
        }

        let left = left_node.map(|l| convert_node(arena, l, source));
        let right = right_node.map(|r| convert_node(arena, r, source));
        if op_txt == "=" {
            return arena.alloc(
                span,
                NodePayload::AssignmentExpression {
                    operator: op_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                    left,
                    right,
                },
            );
        }
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                left,
                right,
            },
        );
    }

    if is_kind(node, k.anonymous_function) {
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

    if is_kind(node, k.dot) {
        let obj = node
            .child_by_field_name("left")
            .map(|l| convert_node(arena, l, source));
        let member = node
            .child_by_field_name("right")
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

    if is_kind(node, k.pair) {
        let key = node
            .child_by_field_name("key")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let value = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value });
    }

    if is_kind(node, k.list) || is_kind(node, k.tuple) || is_kind(node, k.map) {
        let kind = if is_kind(node, k.map) {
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
        if first_child_of_kind_id(node, k.interpolation).is_some() {
            let parts_vec = convert_named_children(arena, node, source, k);
            let parts = arena.push_children(&parts_vec);
            return arena.alloc(span, NodePayload::InterpolatedStringExpression { parts });
        }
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

    if is_kind(node, k.boolean) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Boolean,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.nil) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Null,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.atom) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.identifier) || is_kind(node, k.alias) {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: if is_kind(node, k.alias) {
                    IdentifierRole::Type
                } else {
                    IdentifierRole::Symbol
                },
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

fn lower_elixir_call(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &ElixirKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let target = node.child_by_field_name("target");
    let target_text = target.map(|t| node_text_trimmed(t, source)).unwrap_or("");
    let args_node = first_child_of_kind_id(node, k.arguments);
    let do_node = first_child_of_kind_id(node, k.do_block);

    match target_text {
        "defmodule" | "defprotocol" | "defimpl" => {
            let name = args_node
                .and_then(|a| first_named_non_comment(a, k))
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let kind = match target_text {
                "defprotocol" => TypeSyntaxKind::Protocol,
                _ => TypeSyntaxKind::Class,
            };
            let mut members = Vec::new();
            if let Some(db) = do_node {
                let mut cursor = db.walk();
                if cursor.goto_first_child() {
                    loop {
                        let c = cursor.node();
                        if c.is_named() && !is_kind(c, k.comment) {
                            members.push(convert_node(arena, c, source));
                        }
                        if !cursor.goto_next_sibling() {
                            break;
                        }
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
                    base_types: NodeRange::EMPTY,
                    members: member_range,
                },
            );
            arena.set_parents(member_range, tid);
            return tid;
        }
        "def" | "defp" | "defmacro" | "defmacrop" | "defdelegate" => {
            let (name, params) = args_node
                .map(|a| extract_def_header(arena, a, source, k))
                .unwrap_or((SourceSlice::EMPTY, Vec::new()));
            let parameters = arena.push_children(&params);
            let body = do_node.map(|db| lower_do_block(arena, db, source, k));
            let mods = if target_text.ends_with('p') {
                SyntaxModifiers::PRIVATE
            } else {
                SyntaxModifiers::PUBLIC
            };
            let fn_kind = if target_text.starts_with("defmacro") {
                FunctionSyntaxKind::Macro
            } else {
                FunctionSyntaxKind::Function
            };
            let fn_id = arena.alloc(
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
            );
            arena.set_parents(parameters, fn_id);
            if let Some(b) = body {
                arena.set_parent(b, fn_id);
            }
            return fn_id;
        }
        "use" | "import" | "alias" | "require" => {
            let mod_slice = args_node
                .and_then(|a| first_named_non_comment(a, k))
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            return arena.alloc(
                span,
                NodePayload::ImportDeclaration {
                    source: mod_slice,
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            );
        }
        "with" => {
            let body = do_node.map(|db| lower_do_block(arena, db, source, k));
            return arena.alloc(
                span,
                NodePayload::EffectBlock {
                    builder: target.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                    is_async: false,
                    body,
                },
            );
        }
        "if" | "unless" => {
            let cond = args_node
                .and_then(|a| first_named_non_comment(a, k))
                .map(|c| convert_node(arena, c, source));
            let (body, else_branch) = extract_if_do_blocks(arena, do_node, source, k);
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
        "case" | "cond" => {
            let cond = args_node
                .and_then(|a| first_named_non_comment(a, k))
                .map(|c| convert_node(arena, c, source));
            let body = do_node.map(|db| lower_do_block(arena, db, source, k));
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
        "for" => {
            let body = do_node.map(|db| lower_do_block(arena, db, source, k));
            return arena.alloc(
                span,
                NodePayload::ControlFlowStatement {
                    kind: ControlFlowKind::Loop,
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
        "try" | "receive" => {
            let (body, catches, finally_block) = extract_try_do_blocks(arena, do_node, source, k);
            return arena.alloc(
                span,
                NodePayload::ControlFlowStatement {
                    kind: ControlFlowKind::Try,
                    is_async: false,
                    condition: None,
                    body,
                    else_branch: None,
                    catches,
                    finally_block,
                    children: NodeRange::EMPTY,
                },
            );
        }
        _ => {}
    }

    let (call_kind, receiver, method, callee) = match target {
        Some(t) if is_kind(t, k.dot) => {
            let recv = t
                .child_by_field_name("left")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let meth = t
                .child_by_field_name("right")
                .map(ts_node_slice)
                .unwrap_or_else(|| ts_node_slice(t));
            let c = convert_node(arena, t, source);
            (CallSyntaxKind::Method, recv, meth, Some(c))
        }
        Some(t) => {
            let meth = ts_node_slice(t);
            let c = convert_node(arena, t, source);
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
    if let Some(alist) = args_node {
        collect_elixir_args(arena, alist, source, k, &mut args);
    }
    if let Some(db) = do_node {
        let block = lower_do_block(arena, db, source, k);
        args.push(arena.alloc(
            ts_node_span(db),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(block),
            },
        ));
    }
    let arguments = arena.push_children(&args);
    let cid = arena.alloc(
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
    arena.set_parents(arguments, cid);
    cid
}

fn extract_def_header(
    arena: &mut UastArena,
    args_node: Node<'_>,
    source: &str,
    k: &ElixirKinds,
) -> (SourceSlice, Vec<NodeId>) {
    let Some(first) = first_named_non_comment(args_node, k) else {
        return (SourceSlice::EMPTY, Vec::new());
    };
    // Unwrap `when` guard (`binary_operator` with `left`)
    let head = if is_kind(first, k.binary_operator) {
        first.child_by_field_name("left").unwrap_or(first)
    } else {
        first
    };
    if is_kind(head, k.call) {
        let name = head
            .child_by_field_name("target")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut params = Vec::new();
        if let Some(plist) = first_child_of_kind_id(head, k.arguments) {
            let mut cursor = plist.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named() && !is_kind(c, k.comment) {
                        let pname = if is_kind(c, k.identifier) {
                            ts_node_slice(c)
                        } else {
                            first_child_of_kind_id(c, k.identifier)
                                .map(ts_node_slice)
                                .unwrap_or(SourceSlice::EMPTY)
                        };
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
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        return (name, params);
    }
    let name = if is_kind(head, k.identifier) {
        ts_node_slice(head)
    } else {
        let raw = node_text_trimmed(head, source);
        let base = raw.split('(').next().unwrap_or(raw).trim();
        let off = (base.as_ptr() as usize).saturating_sub(source.as_ptr() as usize);
        SourceSlice::new(off, off + base.len())
    };
    (name, Vec::new())
}

fn extract_pipe_rhs(
    arena: &mut UastArena,
    rhs: Node<'_>,
    source: &str,
    k: &ElixirKinds,
) -> (SourceSlice, SourceSlice, Vec<NodeId>) {
    if is_kind(rhs, k.call) {
        let target = rhs.child_by_field_name("target");
        let (recv, meth) = match target {
            Some(t) if is_kind(t, k.dot) => (
                t.child_by_field_name("left")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY),
                t.child_by_field_name("right")
                    .map(ts_node_slice)
                    .unwrap_or_else(|| ts_node_slice(t)),
            ),
            Some(t) => (SourceSlice::EMPTY, ts_node_slice(t)),
            None => (SourceSlice::EMPTY, SourceSlice::EMPTY),
        };
        let mut args = Vec::new();
        if let Some(alist) = first_child_of_kind_id(rhs, k.arguments) {
            collect_elixir_args(arena, alist, source, k, &mut args);
        }
        return (recv, meth, args);
    }
    if is_kind(rhs, k.dot) {
        return (
            rhs.child_by_field_name("left")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY),
            rhs.child_by_field_name("right")
                .map(ts_node_slice)
                .unwrap_or_else(|| ts_node_slice(rhs)),
            Vec::new(),
        );
    }
    (SourceSlice::EMPTY, ts_node_slice(rhs), Vec::new())
}

fn lower_do_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &ElixirKinds) -> NodeId {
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
                stmts.push(convert_node(arena, c, source));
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

fn extract_if_do_blocks(
    arena: &mut UastArena,
    do_node: Option<Node<'_>>,
    source: &str,
    k: &ElixirKinds,
) -> (Option<NodeId>, Option<NodeId>) {
    let Some(db) = do_node else {
        return (None, None);
    };
    let mut then_stmts = Vec::new();
    let mut else_branch = None;
    let mut has_comment = false;
    let mut cursor = db.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.comment) {
                has_comment = true;
            } else if is_kind(c, k.else_block) {
                else_branch = Some(lower_do_block(arena, c, source, k));
            } else if c.is_named() {
                then_stmts.push(convert_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let statements = arena.push_children(&then_stmts);
    let body = arena.alloc(
        ts_node_span(db),
        NodePayload::BlockStatement {
            statements,
            has_comment,
        },
    );
    (Some(body), else_branch)
}

fn extract_try_do_blocks(
    arena: &mut UastArena,
    do_node: Option<Node<'_>>,
    source: &str,
    k: &ElixirKinds,
) -> (Option<NodeId>, NodeRange, Option<NodeId>) {
    let Some(db) = do_node else {
        return (None, NodeRange::EMPTY, None);
    };
    let mut body_stmts = Vec::new();
    let mut catches = Vec::new();
    let mut finally_block = None;
    let mut has_comment = false;
    let mut cursor = db.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.comment) {
                has_comment = true;
            } else if is_kind(c, k.rescue_block) || is_kind(c, k.catch_block) {
                let cbody = lower_do_block(arena, c, source, k);
                catches.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::CatchClause {
                        exception_type: SourceSlice::EMPTY,
                        binding: SourceSlice::EMPTY,
                        body: Some(cbody),
                    },
                ));
            } else if is_kind(c, k.after_block) {
                finally_block = Some(lower_do_block(arena, c, source, k));
            } else if c.is_named() {
                body_stmts.push(convert_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let statements = arena.push_children(&body_stmts);
    let body = arena.alloc(
        ts_node_span(db),
        NodePayload::BlockStatement {
            statements,
            has_comment,
        },
    );
    let catch_range = arena.push_children(&catches);
    (Some(body), catch_range, finally_block)
}

fn collect_elixir_args(
    arena: &mut UastArena,
    alist: Node<'_>,
    source: &str,
    k: &ElixirKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = alist.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() && !is_kind(c, k.comment) {
            let expr = convert_node(arena, c, source);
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

fn first_named_non_comment<'a>(node: Node<'a>, k: &ElixirKinds) -> Option<Node<'a>> {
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
    k: &ElixirKinds,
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
