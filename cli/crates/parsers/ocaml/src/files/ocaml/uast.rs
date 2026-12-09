//! Tree-sitter OCaml (`arborium-ocaml`) CST -> [`UastArena`] lowering pass.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, is_kind, node_text_trimmed, parse_tree, subslice_offset,
    ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, IdentifierRole,
    LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::kinds;

static OCAML_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_ocaml::language().into());

pub(crate) fn parse_ocaml_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&OCAML_LANGUAGE, source, "ocaml")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                convert_item_into(arena, c, source, &mut kids);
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

fn convert_item_into(arena: &mut UastArena, node: Node<'_>, source: &str, out: &mut Vec<NodeId>) {
    let k = kinds();

    if is_kind(node, k.type_definition) {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_kind(c, k.type_binding) {
                    out.push(convert_type_binding(arena, c));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return;
    }

    if is_kind(node, k.value_definition) {
        let is_rec = node_text_trimmed(node, source).starts_with("let rec");
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_kind(c, k.let_binding) {
                    out.push(convert_let_binding(arena, c, source, is_rec));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return;
    }

    out.push(convert_node(arena, node, source));
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);

    if is_kind(node, k.open_module) {
        let target = first_child_of_kind_id(node, k.module_path)
            .or_else(|| first_child_of_kind_id(node, k.module_name))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: target,
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: true,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(node, k.module_definition)
        && let Some(binding) = first_child_of_kind_id(node, k.module_binding)
    {
        let name_node = binding
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(binding, k.module_name));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let name_id = name_node.map(|n| n.id());

        let mut members = Vec::new();
        let mut cursor = binding.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && Some(c.id()) != name_id {
                    collect_structure_members(arena, c, source, &mut members);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let member_range = arena.push_children(&members);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::ObjectSingleton,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members: member_range,
            },
        );
    }

    if is_kind(node, k.module_type_definition) {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.module_name))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut members = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c, k.module_name) {
                    collect_structure_members(arena, c, source, &mut members);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let member_range = arena.push_children(&members);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Interface,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members: member_range,
            },
        );
    }

    if is_kind(node, k.value_specification) {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.value_name))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
    }

    if is_kind(node, k.type_definition) {
        let mut items = Vec::new();
        convert_item_into(arena, node, source, &mut items);
        if items.len() == 1 {
            return items[0];
        }
        let range = arena.push_children(&items);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::Declarations,
                items: range,
            },
        );
    }

    if is_kind(node, k.value_definition) {
        let mut items = Vec::new();
        convert_item_into(arena, node, source, &mut items);
        if items.len() == 1 {
            return items[0];
        }
        let range = arena.push_children(&items);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::Declarations,
                items: range,
            },
        );
    }

    if is_kind(node, k.application_expression) {
        return convert_application(arena, node, source);
    }

    if is_kind(node, k.infix_expression) {
        let op_node = node.child_by_field_name("operator");
        let op_txt = op_node.map(|o| node_text_trimmed(o, source)).unwrap_or("");
        let left_node = node.child_by_field_name("left");
        let right_node = node.child_by_field_name("right");

        if op_txt == "|>" {
            let mut args = Vec::new();
            if let Some(l) = left_node {
                let l_span = ts_node_span(l);
                let l_id = convert_node(arena, l, source);
                args.push(arena.alloc(
                    l_span,
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(l_id),
                    },
                ));
            }
            let (callee, method) = match right_node {
                Some(r) => (Some(convert_node(arena, r, source)), ts_node_slice(r)),
                None => (None, SourceSlice::EMPTY),
            };
            let arguments = arena.push_children(&args);
            return arena.alloc(
                span,
                NodePayload::CallExpression {
                    kind: CallSyntaxKind::Pipe,
                    semantics: CallValueSemantics::None,
                    callee,
                    receiver: SourceSlice::EMPTY,
                    method,
                    arguments,
                },
            );
        }

        let op_slice = op_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let left = left_node.map(|l| convert_node(arena, l, source));
        let right = right_node.map(|r| convert_node(arena, r, source));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op_slice,
                left,
                right,
            },
        );
    }

    if is_kind(node, k.let_expression) {
        let txt = node_text_trimmed(node, source);
        let is_monadic = txt.starts_with("let*") || txt.starts_with("let+");
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let body = wrap_kids(arena, span, kids);
        if is_monadic {
            return arena.alloc(
                span,
                NodePayload::EffectBlock {
                    builder: SourceSlice::EMPTY,
                    is_async: false,
                    body,
                },
            );
        }
        if let Some(b) = body {
            return b;
        }
    }

    if is_kind(node, k.if_expression) {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source));
        let body = node
            .child_by_field_name("then")
            .map(|c| convert_node(arena, c, source));
        let else_branch = node
            .child_by_field_name("else")
            .map(|c| convert_node(arena, c, source));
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

    if is_kind(node, k.match_expression) {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c, source));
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

    if is_kind(node, k.try_expression) {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let body = kids.first().copied();
        let rest = if kids.len() > 1 {
            arena.push_children(&kids[1..])
        } else {
            NodeRange::EMPTY
        };
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Try,
                is_async: false,
                condition: None,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: rest,
            },
        );
    }

    if is_kind(node, k.fun_expression) {
        let mut params = Vec::new();
        let mut body_kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    if is_kind(c, k.parameter) {
                        params.push(convert_parameter(arena, c));
                    } else {
                        body_kids.push(convert_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let param_range = arena.push_children(&params);
        let body = wrap_kids(arena, span, body_kids);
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

    if is_kind(node, k.number) {
        let txt = node_text_trimmed(node, source);
        let lkind = if txt.contains('.') {
            LiteralSyntaxKind::Float
        } else {
            LiteralSyntaxKind::Integer
        };
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: lkind,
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

    if is_kind(node, k.value_path) || is_kind(node, k.value_name) {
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

fn collect_structure_members(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    if ce_parser_sdk::is_kind(node, k.structure) || ce_parser_sdk::is_kind(node, k.signature) {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    convert_item_into(arena, c, source, out);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return;
    }
    convert_item_into(arena, node, source, out);
}

fn convert_type_binding(arena: &mut UastArena, node: Node<'_>) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("name")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut kind = TypeSyntaxKind::TypeAlias;
    let mut members = Vec::new();

    if let Some(rec) = first_child_of_kind_id(node, k.record_declaration) {
        kind = TypeSyntaxKind::Record;
        let mut cursor = rec.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_kind(c, k.field_declaration) {
                    let fname = c
                        .child_by_field_name("name")
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    if !fname.is_empty() {
                        members.push(arena.alloc(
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
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    } else if let Some(var) = first_child_of_kind_id(node, k.variant_declaration) {
        kind = TypeSyntaxKind::SumType;
        let mut cursor = var.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_kind(c, k.constructor_declaration) {
                    let cname = c
                        .child_by_field_name("name")
                        .map(ts_node_slice)
                        .unwrap_or_else(|| ts_node_slice(c));
                    if !cname.is_empty() {
                        members.push(arena.alloc(
                            ts_node_span(c),
                            NodePayload::MemberDeclaration {
                                kind: MemberSyntaxKind::Variant,
                                name: cname,
                                modifiers: SyntaxModifiers::PUBLIC,
                                type_ref: None,
                                initializer: None,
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

fn convert_let_binding(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    is_rec: bool,
) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let pat_node = node.child_by_field_name("pattern");
    let pat_text = pat_node.map(|p| node_text_trimmed(p, source)).unwrap_or("");
    let body_node = node.child_by_field_name("body");
    let body = body_node.map(|b| convert_node(arena, b, source));

    if pat_text.is_empty()
        || pat_text == "_"
        || pat_text.contains(' ')
        || pat_text.starts_with('(')
    {
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name: pat_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
                modifiers: SyntaxModifiers::NONE,
                is_global: false,
                type_ref: None,
                initializer: body,
            },
        );
    }

    let mut params = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.parameter) {
                params.push(convert_parameter(arena, c));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let param_range = arena.push_children(&params);
    let mut mods = SyntaxModifiers::PUBLIC;
    if is_rec {
        mods.insert(SyntaxModifiers::RECURSIVE);
    }

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: pat_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY),
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations: NodeRange::EMPTY,
            parameters: param_range,
            return_type: None,
            body,
        },
    )
}

fn convert_parameter(arena: &mut UastArena, node: Node<'_>) -> NodeId {
    arena.alloc(
        ts_node_span(node),
        NodePayload::ParameterDeclaration {
            name: ts_node_slice(node),
            modifiers: SyntaxModifiers::NONE,
            passing_mode: ParameterPassingMode::Value,
            type_ref: None,
            default_value: None,
            pattern: None,
            annotations: NodeRange::EMPTY,
        },
    )
}

fn convert_application(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(node);
    let fn_node_opt = node.child_by_field_name("function");
    let fn_id_raw = fn_node_opt.map(|f| f.id());

    let (callee, receiver, method) = match fn_node_opt {
        Some(f) => {
            let cid = convert_node(arena, f, source);
            let txt = node_text_trimmed(f, source);
            if let Some(dot) = txt.rfind('.') {
                let base = subslice_offset(source, txt);
                let recv_slice = SourceSlice::new(base, base + dot);
                let meth_slice = SourceSlice::new(base + dot + 1, base + txt.len());
                (Some(cid), recv_slice, meth_slice)
            } else {
                (Some(cid), SourceSlice::EMPTY, ts_node_slice(f))
            }
        }
        None => (None, SourceSlice::EMPTY, SourceSlice::EMPTY),
    };

    let mut args = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && Some(c.id()) != fn_id_raw {
                let c_span = ts_node_span(c);
                let expr = convert_node(arena, c, source);
                args.push(arena.alloc(
                    c_span,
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

fn wrap_kids(arena: &mut UastArena, span: ce_uast::TextSpan, kids: Vec<NodeId>) -> Option<NodeId> {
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
