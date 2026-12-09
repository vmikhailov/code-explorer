//! Tree-sitter Lua (`arborium-lua`) CST -> [`UastArena`] single-pass lowering.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, node_text_trimmed, parse_tree, subslice_offset,
    ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxListKind, SyntaxModifiers, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{LuaKinds, kinds};

static LUA_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_lua::language().into());

pub(crate) fn parse_lua_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&LUA_LANGUAGE, source, "lua")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let cid = c.kind_id();
                if cid != k.comment && cid != k.hash_bang_line {
                    kids.push(convert_node(arena, c, source));
                }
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

    if nid == k.function_declaration {
        return convert_function_decl(arena, node, source, k);
    }

    if nid == k.function_definition {
        let params = convert_parameters(arena, node, k);
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_block(arena, b, source, k));
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters: params,
                body,
            },
        );
    }

    if nid == k.variable_declaration {
        return convert_variable_decl(arena, node, source, k);
    }

    if nid == k.assignment_statement {
        return convert_assignment(arena, node, source, k, false);
    }

    if nid == k.function_call {
        return convert_call(arena, node, source, k);
    }

    if nid == k.block {
        return convert_block(arena, node, source, k);
    }

    if nid == k.do_statement
        && let Some(b) = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
    {
        return convert_block(arena, b, source, k);
    }

    if nid == k.if_statement {
        return convert_if(arena, node, source, k);
    }

    if nid == k.elseif_statement {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let cons = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition: cond,
                body: cons,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.else_statement
        && let Some(b) = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
    {
        return convert_block(arena, b, source, k);
    }

    if nid == k.for_statement || nid == k.while_statement || nid == k.repeat_statement {
        let cond = node
            .child_by_field_name("condition")
            .or_else(|| node.child_by_field_name("clause"))
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_block(arena, b, source, k));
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

    if nid == k.return_statement {
        let expr = node.named_child(0).map(|e| convert_node(arena, e, source));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if nid == k.binary_expression {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.unary_expression {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let operand = node
            .child_by_field_name("operand")
            .map(|c| convert_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op,
                operand,
            },
        );
    }

    if nid == k.dot_index_expression || nid == k.method_index_expression {
        let obj = node
            .child_by_field_name("table")
            .map(|t| convert_node(arena, t, source));
        let member = node
            .child_by_field_name("field")
            .or_else(|| node.child_by_field_name("method"))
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

    if nid == k.bracket_index_expression {
        let obj = node
            .child_by_field_name("table")
            .map(|t| convert_node(arena, t, source));
        let idx = node
            .child_by_field_name("field")
            .map(|f| convert_node(arena, f, source));
        return arena.alloc(
            span,
            NodePayload::IndexExpression {
                object: obj,
                index: idx,
            },
        );
    }

    if nid == k.table_constructor {
        let mut elems = Vec::new();
        let mut cursor = node.walk();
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
        let elements = arena.push_children(&elems);
        return arena.alloc(
            span,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Map,
                elements,
            },
        );
    }

    if nid == k.field {
        let key = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let value = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source));
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value });
    }

    if nid == k.parenthesized_expression {
        let expr = node.named_child(0).map(|e| convert_node(arena, e, source));
        return arena.alloc(
            span,
            NodePayload::ParenthesizedExpression { expression: expr },
        );
    }

    if nid == k.string {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.number {
        let raw = node_text_trimmed(node, source);
        let kind = if raw.contains('.') || raw.contains('e') || raw.contains('E') {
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

    if nid == k.true_lit || nid == k.false_lit {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Boolean,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.nil_lit {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Null,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.identifier {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    let mut items = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                items.push(convert_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let range = arena.push_children(&items);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items: range,
        },
    )
}

fn convert_function_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &LuaKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let is_local = node_text_trimmed(node, source).starts_with("local ");
    let mods = if is_local {
        SyntaxModifiers::PRIVATE
    } else {
        SyntaxModifiers::PUBLIC
    };

    let (receiver_type, name, kind) = if let Some(name_node) = node.child_by_field_name("name") {
        let full = node_text_trimmed(name_node, source);
        if let Some((recv, short)) = full.rsplit_once(['.', ':']) {
            let r_off = subslice_offset(source, recv.trim());
            let s_off = subslice_offset(source, short.trim());
            (
                SourceSlice::new(r_off, r_off + recv.trim().len()),
                SourceSlice::new(s_off, s_off + short.trim().len()),
                FunctionSyntaxKind::Method,
            )
        } else {
            (
                SourceSlice::EMPTY,
                ts_node_slice(name_node),
                FunctionSyntaxKind::Function,
            )
        }
    } else {
        (
            SourceSlice::EMPTY,
            SourceSlice::EMPTY,
            FunctionSyntaxKind::Function,
        )
    };

    let parameters = convert_parameters(arena, node, k);
    let fn_has_comment = first_child_of_kind_id(node, k.comment).is_some();
    let body = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.block))
        .map(|b| convert_block_with_comment_hint(arena, b, source, k, fn_has_comment));

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name,
            receiver_type,
            modifiers: mods,
            annotations: NodeRange::EMPTY,
            parameters,
            return_type: None,
            body,
        },
    )
}

fn convert_parameters(arena: &mut UastArena, fn_node: Node<'_>, k: &LuaKinds) -> NodeRange {
    let Some(params_node) = fn_node
        .child_by_field_name("parameters")
        .or_else(|| first_child_of_kind_id(fn_node, k.parameters))
    else {
        return NodeRange::EMPTY;
    };
    let mut out = Vec::new();
    let mut cursor = params_node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.identifier || cid == k.vararg_expression {
                let mode = if cid == k.vararg_expression {
                    ParameterPassingMode::VariadicArgs
                } else {
                    ParameterPassingMode::Value
                };
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name: ts_node_slice(c),
                        modifiers: SyntaxModifiers::NONE,
                        passing_mode: mode,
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
    arena.push_children(&out)
}

fn convert_variable_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &LuaKinds,
) -> NodeId {
    if let Some(assign) = first_child_of_kind_id(node, k.assignment_statement) {
        return convert_assignment(arena, assign, source, k, true);
    }
    let name = first_child_of_kind_id(node, k.variable_list)
        .and_then(|vl| first_child_of_kind_id(vl, k.identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    arena.alloc(
        ts_node_span(node),
        NodePayload::VariableDeclaration {
            name,
            modifiers: SyntaxModifiers::PRIVATE,
            is_global: false,
            type_ref: None,
            initializer: None,
        },
    )
}

fn convert_assignment(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &LuaKinds,
    is_local: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let var_list = first_child_of_kind_id(node, k.variable_list);
    let expr_list = first_child_of_kind_id(node, k.expression_list);

    let first_var = var_list.and_then(|vl| vl.named_child(0));
    let first_expr = expr_list.and_then(|el| el.named_child(0));

    // `local http = require("resty.http")` -> canonical `ImportDeclaration` with alias!
    if let Some(call_node) = first_expr
        && call_node.kind_id() == k.function_call
        && let Some(req_target) = extract_require_target_slice(call_node, source, k)
    {
        let alias = first_var.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: req_target,
                alias,
                modifiers: if is_local {
                    SyntaxModifiers::PRIVATE
                } else {
                    SyntaxModifiers::NONE
                },
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    // `foo = function(...)`, `M.bar = function(...)`, `local f = function(...)`
    // -> canonical `FunctionDeclaration` so L3 extracts functions, params, scopes, and calls.
    if let (Some(var_node), Some(expr_node)) = (first_var, first_expr)
        && expr_node.kind_id() == k.function_definition
        && let Some(fn_id) =
            try_convert_assigned_function(arena, span, var_node, expr_node, source, k, is_local)
    {
        return fn_id;
    }

    if is_local {
        let name = first_var.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let init = first_expr.map(|e| convert_node(arena, e, source));
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers: SyntaxModifiers::PRIVATE,
                is_global: false,
                type_ref: None,
                initializer: init,
            },
        );
    }

    let left = first_var.map(|v| convert_node(arena, v, source));
    let right = first_expr.map(|e| convert_node(arena, e, source));
    arena.alloc(
        span,
        NodePayload::AssignmentExpression {
            operator: SourceSlice::EMPTY,
            left,
            right,
        },
    )
}

fn convert_call(arena: &mut UastArena, node: Node<'_>, source: &str, k: &LuaKinds) -> NodeId {
    let span = ts_node_span(node);
    if let Some(req_target) = extract_require_target_slice(node, source, k) {
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: req_target,
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    let name_node = node.child_by_field_name("name");
    let (kind, receiver, method, callee) = if let Some(n) = name_node {
        let nid = n.kind_id();
        if nid == k.dot_index_expression || nid == k.method_index_expression {
            let tbl = n.child_by_field_name("table");
            let meth = n
                .child_by_field_name("field")
                .or_else(|| n.child_by_field_name("method"));
            (
                CallSyntaxKind::Method,
                tbl.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                meth.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                tbl.map(|t| convert_node(arena, t, source)),
            )
        } else {
            (
                CallSyntaxKind::Function,
                SourceSlice::EMPTY,
                ts_node_slice(n),
                Some(convert_node(arena, n, source)),
            )
        }
    } else {
        (
            CallSyntaxKind::Function,
            SourceSlice::EMPTY,
            SourceSlice::EMPTY,
            None,
        )
    };

    let mut args = Vec::new();
    if let Some(arg_node) = node
        .child_by_field_name("arguments")
        .or_else(|| first_child_of_kind_id(node, k.arguments))
    {
        if arg_node.kind_id() == k.arguments {
            let mut cursor = arg_node.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named() && c.kind_id() != k.comment {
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
        } else {
            // Lua shorthand call: `require "foo"` or `fn { ... }`
            let expr = convert_node(arena, arg_node, source);
            args.push(arena.alloc(
                ts_node_span(arg_node),
                NodePayload::Argument {
                    name: SourceSlice::EMPTY,
                    expression: Some(expr),
                },
            ));
        }
    }

    let arg_range = arena.push_children(&args);
    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind,
            semantics: CallValueSemantics::None,
            callee,
            receiver,
            method,
            arguments: arg_range,
        },
    )
}

fn extract_require_target_slice(
    call_node: Node<'_>,
    source: &str,
    k: &LuaKinds,
) -> Option<SourceSlice> {
    let name_node = call_node.child_by_field_name("name")?;
    if node_text_trimmed(name_node, source) != "require" {
        return None;
    }
    let args = call_node.child_by_field_name("arguments")?;
    if let Some(str_node) = if args.kind_id() == k.string {
        Some(args)
    } else {
        first_child_of_kind_id(args, k.string)
    } {
        if let Some(sc) = first_child_of_kind_id(str_node, k.string_content) {
            let s = node_text_trimmed(sc, source);
            if !s.is_empty() {
                return Some(ts_node_slice(sc));
            }
        }
        let raw = node_text_trimmed(str_node, source).trim_matches(|c| c == '"' || c == '\'');
        if !raw.is_empty() {
            let off = subslice_offset(source, raw);
            return Some(SourceSlice::new(off, off + raw.len()));
        }
    }
    None
}

fn convert_if(arena: &mut UastArena, node: Node<'_>, source: &str, k: &LuaKinds) -> NodeId {
    let span = ts_node_span(node);
    let cond = node
        .child_by_field_name("condition")
        .map(|c| convert_node(arena, c, source));
    let cons = node
        .child_by_field_name("consequence")
        .map(|b| convert_node(arena, b, source));
    let mut alts = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.elseif_statement || cid == k.else_statement {
                alts.push(convert_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let (else_branch, extra) = if alts.len() == 1 {
        (Some(alts[0]), NodeRange::EMPTY)
    } else if !alts.is_empty() {
        (Some(alts[0]), arena.push_children(&alts[1..]))
    } else {
        (None, NodeRange::EMPTY)
    };
    arena.alloc(
        span,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::If,
            is_async: false,
            condition: cond,
            body: cons,
            else_branch,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: extra,
        },
    )
}

fn convert_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &LuaKinds) -> NodeId {
    convert_block_with_comment_hint(arena, node, source, k, false)
}

fn convert_block_with_comment_hint(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &LuaKinds,
    initial_has_comment: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = initial_has_comment;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.comment {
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
    arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements,
            has_comment,
        },
    )
}

fn try_convert_assigned_function(
    arena: &mut UastArena,
    span: ce_uast::TextSpan,
    var_node: Node<'_>,
    fn_node: Node<'_>,
    source: &str,
    k: &LuaKinds,
    is_local: bool,
) -> Option<NodeId> {
    let vid = var_node.kind_id();
    let (receiver_type, name, kind) = if vid == k.identifier {
        (
            SourceSlice::EMPTY,
            ts_node_slice(var_node),
            FunctionSyntaxKind::Function,
        )
    } else if vid == k.dot_index_expression || vid == k.method_index_expression {
        let tbl = var_node.child_by_field_name("table");
        let fld = var_node
            .child_by_field_name("field")
            .or_else(|| var_node.child_by_field_name("method"))?;
        (
            tbl.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
            ts_node_slice(fld),
            FunctionSyntaxKind::Method,
        )
    } else if vid == k.bracket_index_expression {
        let tbl = var_node.child_by_field_name("table");
        let fld = var_node.child_by_field_name("field")?;
        if fld.kind_id() != k.string {
            return None;
        }
        let name_slice = if let Some(sc) = first_child_of_kind_id(fld, k.string_content) {
            if node_text_trimmed(sc, source).is_empty() {
                return None;
            }
            ts_node_slice(sc)
        } else {
            let raw = node_text_trimmed(fld, source).trim_matches(['"', '\'']);
            if raw.is_empty() {
                return None;
            }
            let off = subslice_offset(source, raw);
            SourceSlice::new(off, off + raw.len())
        };
        (
            tbl.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
            name_slice,
            FunctionSyntaxKind::Method,
        )
    } else {
        return None;
    };

    let mods = if is_local {
        SyntaxModifiers::PRIVATE
    } else {
        SyntaxModifiers::PUBLIC
    };
    let parameters = convert_parameters(arena, fn_node, k);
    let fn_has_comment = first_child_of_kind_id(fn_node, k.comment).is_some();
    let body = fn_node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(fn_node, k.block))
        .map(|b| convert_block_with_comment_hint(arena, b, source, k, fn_has_comment));

    Some(arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name,
            receiver_type,
            modifiers: mods,
            annotations: NodeRange::EMPTY,
            parameters,
            return_type: None,
            body,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowers_assignment_style_lua_functions_to_function_declarations() {
        let src = r#"
local run_filter
run_filter = function(filter, req)
  return filter(req)
end

local helper = function(x)
  return x + 1
end

M.handle = function(self, req)
  return run_filter(helper, req)
end

M["dispatch"] = function(req)
  return req
end
"#;
        let (arena, root) = parse_lua_to_uast(src).expect("lua parse should succeed");
        let mut found: Vec<(String, String, FunctionSyntaxKind, SyntaxModifiers, usize)> =
            Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id)
                && let NodePayload::FunctionDeclaration {
                    kind,
                    name,
                    receiver_type,
                    modifiers,
                    parameters,
                    ..
                } = &node.payload
            {
                found.push((
                    arena.slice_trimmed(*receiver_type, src).to_owned(),
                    arena.slice_trimmed(*name, src).to_owned(),
                    *kind,
                    *modifiers,
                    arena.children_of(*parameters).len(),
                ));
            }
            true
        });

        assert_eq!(
            found,
            vec![
                (
                    "".to_owned(),
                    "run_filter".to_owned(),
                    FunctionSyntaxKind::Function,
                    SyntaxModifiers::PUBLIC,
                    2,
                ),
                (
                    "".to_owned(),
                    "helper".to_owned(),
                    FunctionSyntaxKind::Function,
                    SyntaxModifiers::PRIVATE,
                    1,
                ),
                (
                    "M".to_owned(),
                    "handle".to_owned(),
                    FunctionSyntaxKind::Method,
                    SyntaxModifiers::PUBLIC,
                    2,
                ),
                (
                    "M".to_owned(),
                    "dispatch".to_owned(),
                    FunctionSyntaxKind::Method,
                    SyntaxModifiers::PUBLIC,
                    1,
                ),
            ]
        );
    }
}
