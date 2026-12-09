//! Tree-sitter Ruby (`tree-sitter-ruby`) CST -> [`UastArena`] single-pass lowering.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, node_text_trimmed, parse_tree, subslice_offset,
    ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{RubyKinds, kinds};

static RUBY_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_ruby::LANGUAGE.into());

pub(crate) fn parse_ruby_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&RUBY_LANGUAGE, source, "ruby")?;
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
            if c.is_named() && c.kind_id() != k.comment {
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

fn convert_node(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.class || nid == k.module {
        return convert_type_decl(arena, node, source, k);
    }

    if nid == k.method || nid == k.singleton_method {
        return convert_method(arena, node, source, k, in_type);
    }

    if nid == k.call {
        return convert_call(arena, node, source, k, in_type);
    }

    if nid == k.body_statement {
        return convert_body_statement(arena, node, source, k, in_type);
    }

    if nid == k.begin {
        return convert_begin(arena, node, source, k, in_type);
    }

    if nid == k.rescue_clause {
        return convert_rescue(arena, node, source, k, in_type);
    }

    if nid == k.if_stmt || nid == k.unless_stmt || nid == k.elsif_clause {
        return convert_if(arena, node, source, in_type);
    }

    if nid == k.if_modifier || nid == k.unless_modifier {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, in_type));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, in_type));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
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

    if nid == k.else_clause || nid == k.then_clause {
        return convert_block_children(arena, node, source, k, in_type);
    }

    if nid == k.while_stmt || nid == k.until_stmt || nid == k.for_stmt {
        let cond = node
            .child_by_field_name("condition")
            .or_else(|| node.child_by_field_name("value"))
            .map(|c| convert_node(arena, c, source, in_type));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, in_type));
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

    if nid == k.case || nid == k.case_match {
        let cond = node
            .child_by_field_name("value")
            .map(|c| convert_node(arena, c, source, in_type));
        let mut arms = Vec::new();
        let mut else_branch = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    if c.kind_id() == k.else_clause {
                        else_branch = Some(convert_node(arena, c, source, in_type));
                    } else if node.child_by_field_name("value").map(|v| v.id()) != Some(c.id()) {
                        arms.push(convert_node(arena, c, source, in_type));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let arm_range = arena.push_children(&arms);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
                is_async: false,
                condition: cond,
                body: None,
                else_branch,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: arm_range,
            },
        );
    }

    if nid == k.return_stmt {
        let expr = node
            .named_child(0)
            .map(|c| convert_node(arena, c, source, in_type));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if nid == k.block || nid == k.do_block || nid == k.lambda {
        let params = convert_parameters(arena, node, source, k);
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, in_type));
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

    if nid == k.assignment || nid == k.operator_assignment {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or_else(|| arena.intern_str("="));
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source, in_type));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, in_type));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.binary {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source, in_type));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, in_type));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.unary {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let operand = node
            .child_by_field_name("operand")
            .map(|c| convert_node(arena, c, source, in_type));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op,
                operand,
            },
        );
    }

    if nid == k.conditional {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, in_type));
        let cons = node
            .child_by_field_name("consequence")
            .map(|c| convert_node(arena, c, source, in_type));
        let alt = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, source, in_type));
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition: cond,
                consequence: cons,
                alternative: alt,
            },
        );
    }

    if nid == k.element_reference {
        let obj = node
            .child_by_field_name("object")
            .map(|o| convert_node(arena, o, source, in_type));
        let idx = node
            .named_child(1)
            .map(|i| convert_node(arena, i, source, in_type));
        return arena.alloc(
            span,
            NodePayload::IndexExpression {
                object: obj,
                index: idx,
            },
        );
    }

    if nid == k.array || nid == k.hash {
        let kind = if nid == k.hash {
            CollectionSyntaxKind::Map
        } else {
            CollectionSyntaxKind::Array
        };
        let mut elems = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    elems.push(convert_node(arena, c, source, in_type));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let elements = arena.push_children(&elems);
        return arena.alloc(span, NodePayload::CollectionExpression { kind, elements });
    }

    if nid == k.pair {
        let key = node
            .child_by_field_name("key")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let value = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source, in_type));
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value });
    }

    if nid == k.parenthesized_statements {
        let expr = node
            .named_child(0)
            .map(|e| convert_node(arena, e, source, in_type));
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

    if nid == k.simple_symbol || nid == k.hash_key_symbol {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.integer {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.float {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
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

    if nid == k.regex {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Regex,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.self_expr {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::SelfRef,
            },
        );
    }

    if nid == k.super_expr {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::SuperRef,
            },
        );
    }

    if nid == k.constant || nid == k.scope_resolution {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Type,
            },
        );
    }

    if nid == k.identifier
        || nid == k.instance_variable
        || nid == k.class_variable
        || nid == k.global_variable
    {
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
                items.push(convert_node(arena, c, source, in_type));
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

fn convert_type_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RubyKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let kind = if node.kind_id() == k.class {
        TypeSyntaxKind::Class
    } else {
        TypeSyntaxKind::Trait
    };
    let name = node
        .child_by_field_name("name")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut bases = Vec::new();
    if let Some(sup_node) = node
        .child_by_field_name("superclass")
        .or_else(|| first_child_of_kind_id(node, k.superclass))
    {
        let raw = node_text_trimmed(sup_node, source)
            .trim_start_matches('<')
            .trim();
        if !raw.is_empty() {
            let off = subslice_offset(source, raw);
            let tr = arena.alloc(
                ts_node_span(sup_node),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: SourceSlice::new(off, off + raw.len()),
                    type_args: NodeRange::EMPTY,
                },
            );
            bases.push(arena.alloc(
                ts_node_span(sup_node),
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface: false,
                },
            ));
        }
    }

    let mut members = Vec::new();
    if let Some(body) = node.child_by_field_name("body") {
        let mut cursor = body.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    if c.kind_id() == k.call
                        && try_collect_mixin_base(arena, c, source, k, &mut bases)
                    {
                        // Consumed as BaseTypeClause on the enclosing class/module.
                    } else {
                        members.push(convert_node(arena, c, source, true));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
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
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types,
            members: member_range,
        },
    )
}

fn try_collect_mixin_base(
    arena: &mut UastArena,
    call_node: Node<'_>,
    source: &str,
    k: &RubyKinds,
    bases: &mut Vec<NodeId>,
) -> bool {
    if call_node.child_by_field_name("receiver").is_some() {
        return false;
    }
    let Some(mnode) = call_node.child_by_field_name("method") else {
        return false;
    };
    let mname = node_text_trimmed(mnode, source);
    if !matches!(mname, "include" | "extend" | "prepend") {
        return false;
    }
    let Some(args) = call_node
        .child_by_field_name("arguments")
        .or_else(|| first_child_of_kind_id(call_node, k.argument_list))
    else {
        return false;
    };
    let mut added = false;
    let mut cursor = args.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let raw = node_text_trimmed(c, source);
                if !raw.is_empty() {
                    let tr = arena.alloc(
                        ts_node_span(c),
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: ts_node_slice(c),
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    bases.push(arena.alloc(
                        ts_node_span(call_node),
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface: true,
                        },
                    ));
                    added = true;
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    added
}

fn convert_method(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RubyKinds,
    in_type: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let name_node = node.child_by_field_name("name");
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_str = name_node.map(|n| node_text_trimmed(n, source)).unwrap_or("");
    let is_singleton = node.kind_id() == k.singleton_method;
    let mut mods = SyntaxModifiers::PUBLIC;
    if is_singleton {
        mods.insert(SyntaxModifiers::STATIC);
    }
    let kind = if name_str == "initialize" {
        FunctionSyntaxKind::Constructor
    } else if in_type || is_singleton {
        FunctionSyntaxKind::Method
    } else {
        FunctionSyntaxKind::Function
    };
    let parameters = convert_parameters(arena, node, source, k);
    let body = node
        .child_by_field_name("body")
        .map(|b| convert_node(arena, b, source, in_type));

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations: NodeRange::EMPTY,
            parameters,
            return_type: None,
            body,
        },
    )
}

fn convert_parameters(
    arena: &mut UastArena,
    fn_node: Node<'_>,
    source: &str,
    k: &RubyKinds,
) -> NodeRange {
    let Some(params_node) = fn_node
        .child_by_field_name("parameters")
        .or_else(|| first_child_of_kind_id(fn_node, k.method_parameters))
    else {
        return NodeRange::EMPTY;
    };
    let mut out = Vec::new();
    let mut cursor = params_node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let cid = c.kind_id();
                let (name, mode, default_val) = if cid == k.identifier {
                    (ts_node_slice(c), ParameterPassingMode::Value, None)
                } else if cid == k.optional_parameter || cid == k.keyword_parameter {
                    let n = c
                        .child_by_field_name("name")
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    let d = c
                        .child_by_field_name("value")
                        .map(|v| convert_node(arena, v, source, false));
                    (n, ParameterPassingMode::Value, d)
                } else if cid == k.splat_parameter {
                    let n = c
                        .child_by_field_name("name")
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    (n, ParameterPassingMode::VariadicArgs, None)
                } else if cid == k.hash_splat_parameter {
                    let n = c
                        .child_by_field_name("name")
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    (n, ParameterPassingMode::VariadicKwargs, None)
                } else if cid == k.block_parameter {
                    let n = c
                        .child_by_field_name("name")
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    (n, ParameterPassingMode::Value, None)
                } else {
                    (ts_node_slice(c), ParameterPassingMode::Value, None)
                };
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name,
                        modifiers: SyntaxModifiers::NONE,
                        passing_mode: mode,
                        type_ref: None,
                        default_value: default_val,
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

fn convert_call(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RubyKinds,
    in_type: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let receiver_node = node.child_by_field_name("receiver");
    let method_node = node.child_by_field_name("method");
    let method_str = method_node
        .map(|n| node_text_trimmed(n, source))
        .unwrap_or("");
    let args_node = node
        .child_by_field_name("arguments")
        .or_else(|| first_child_of_kind_id(node, k.argument_list));

    // `require 'foo'` / `require_relative './bar'` -> ImportDeclaration
    if receiver_node.is_none() && (method_str == "require" || method_str == "require_relative") {
        let mut target = SourceSlice::EMPTY;
        if let Some(a) = args_node
            && let Some(raw) = extract_first_ruby_string_slice(k, a, source)
        {
            target = raw;
        }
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

    let receiver = receiver_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let method = method_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let callee = receiver_node.map(|r| convert_node(arena, r, source, in_type));

    let mut args = Vec::new();
    if let Some(arg_list) = args_node {
        let mut cursor = arg_list.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    let expr = convert_node(arena, c, source, in_type);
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
    if let Some(blk) = node.child_by_field_name("block") {
        let expr = convert_node(arena, blk, source, in_type);
        args.push(arena.alloc(
            ts_node_span(blk),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(expr),
            },
        ));
    }

    let arg_range = arena.push_children(&args);
    let kind = if receiver_node.is_some() && method_str == "new" {
        CallSyntaxKind::Constructor
    } else if receiver_node.is_some() {
        CallSyntaxKind::Method
    } else {
        CallSyntaxKind::Function
    };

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

fn convert_body_statement(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RubyKinds,
    in_type: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut catches = Vec::new();
    let mut finally_block = None;
    let mut has_comment = false;

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.comment {
                has_comment = true;
            } else if cid == k.rescue_clause {
                catches.push(convert_rescue(arena, c, source, k, in_type));
            } else if cid == k.ensure_clause {
                finally_block = Some(convert_block_children(arena, c, source, k, in_type));
            } else if c.is_named() {
                stmts.push(convert_node(arena, c, source, in_type));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let stmt_range = arena.push_children(&stmts);
    let block = arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements: stmt_range,
            has_comment,
        },
    );
    if catches.is_empty() && finally_block.is_none() {
        block
    } else {
        let catch_range = arena.push_children(&catches);
        let try_node = arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Try,
                is_async: false,
                condition: None,
                body: Some(block),
                else_branch: None,
                catches: catch_range,
                finally_block,
                children: NodeRange::EMPTY,
            },
        );
        let outer = arena.push_children(&[try_node]);
        arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: outer,
                has_comment,
            },
        )
    }
}

fn convert_begin(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RubyKinds,
    in_type: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut catches = Vec::new();
    let mut finally_block = None;
    let mut has_comment = false;

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.comment {
                has_comment = true;
            } else if cid == k.rescue_clause {
                catches.push(convert_rescue(arena, c, source, k, in_type));
            } else if cid == k.ensure_clause {
                finally_block = Some(convert_block_children(arena, c, source, k, in_type));
            } else if c.is_named() {
                stmts.push(convert_node(arena, c, source, in_type));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let stmt_range = arena.push_children(&stmts);
    let body = arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements: stmt_range,
            has_comment,
        },
    );
    if catches.is_empty() && finally_block.is_none() {
        body
    } else {
        let catch_range = arena.push_children(&catches);
        arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Try,
                is_async: false,
                condition: None,
                body: Some(body),
                else_branch: None,
                catches: catch_range,
                finally_block,
                children: NodeRange::EMPTY,
            },
        )
    }
}

fn convert_rescue(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RubyKinds,
    in_type: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let exception_type = node
        .child_by_field_name("exceptions")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let binding = node
        .child_by_field_name("variable")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let body = node
        .child_by_field_name("body")
        .map(|b| convert_block_children(arena, b, source, k, in_type));
    arena.alloc(
        span,
        NodePayload::CatchClause {
            exception_type,
            binding,
            body,
        },
    )
}

fn convert_if(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let cond = node
        .child_by_field_name("condition")
        .map(|c| convert_node(arena, c, source, in_type));
    let body = node
        .child_by_field_name("consequence")
        .map(|b| convert_node(arena, b, source, in_type));
    let else_branch = node
        .child_by_field_name("alternative")
        .map(|a| convert_node(arena, a, source, in_type));
    arena.alloc(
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
    )
}

fn convert_block_children(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &RubyKinds,
    in_type: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.comment {
                has_comment = true;
            } else if c.is_named() {
                stmts.push(convert_node(arena, c, source, in_type));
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

fn extract_first_ruby_string_slice(
    k: &RubyKinds,
    node: Node<'_>,
    source: &str,
) -> Option<SourceSlice> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.string {
                if let Some(sc) = first_child_of_kind_id(c, k.string_content) {
                    let s = node_text_trimmed(sc, source);
                    if !s.is_empty() {
                        return Some(ts_node_slice(sc));
                    }
                }
                let raw = node_text_trimmed(c, source).trim_matches(|ch| ch == '"' || ch == '\'');
                if !raw.is_empty() {
                    let off = subslice_offset(source, raw);
                    return Some(SourceSlice::new(off, off + raw.len()));
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}
