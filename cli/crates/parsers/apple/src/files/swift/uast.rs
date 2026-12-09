//! Tree-sitter Swift (`tree-sitter-swift`) CST -> [`UastArena`] lowering pass.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, is_kind, node_text_trimmed, parse_tree, ts_node_slice,
    ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{SwiftKinds, kinds};

static SWIFT_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_swift::LANGUAGE.into());

pub(crate) fn parse_swift_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&SWIFT_LANGUAGE, source, "swift")?;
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
            if c.is_named() && !is_comment(c, k) {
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
    let span = ts_node_span(node);

    if is_kind(node, k.import_declaration) {
        let target = first_child_of_kind_id(node, k.identifier)
            .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
            .map(ts_node_slice)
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

    if is_kind(node, k.class_declaration) || is_kind(node, k.protocol_declaration) {
        return lower_type_decl(arena, node, source, k);
    }

    if is_kind(node, k.function_declaration)
        || is_kind(node, k.protocol_function_declaration)
        || is_kind(node, k.init_declaration)
        || is_kind(node, k.deinit_declaration)
    {
        return lower_function(arena, node, source, in_type, k);
    }

    if is_kind(node, k.property_declaration) || is_kind(node, k.protocol_property_declaration) {
        return lower_property(arena, node, source, in_type, k);
    }

    if is_kind(node, k.enum_entry) {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Variant,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: None,
                initializer: None,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(node, k.function_body) || is_kind(node, k.statements) {
        return lower_block(arena, node, source, k);
    }

    if is_kind(node, k.if_statement) || is_kind(node, k.guard_statement) {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = first_child_of_kind_id(node, k.statements)
            .map(|b| lower_block(arena, b, source, k));
        let else_branch = node
            .child_by_field_name("else_body")
            .map(|e| convert_node(arena, e, source, false));
        let mut extra = Vec::new();
        if cond.is_none() || body.is_none() {
            extra = convert_named_children(arena, node, source, false, k);
        }
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition: if extra.is_empty() { cond } else { None },
                body: if extra.is_empty() { body } else { None },
                else_branch: if extra.is_empty() { else_branch } else { None },
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if is_kind(node, k.for_statement)
        || is_kind(node, k.while_statement)
        || is_kind(node, k.repeat_while_statement)
    {
        let body = first_child_of_kind_id(node, k.statements)
            .map(|b| lower_block(arena, b, source, k));
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_comment(c, k) && !is_kind(c, k.statements) {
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
                kind: ControlFlowKind::Loop,
                is_async: false,
                condition: None,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if is_kind(node, k.switch_statement) {
        let kids = convert_named_children(arena, node, source, false, k);
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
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

    if is_kind(node, k.switch_entry) {
        let kids = convert_named_children(arena, node, source, false, k);
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Branch,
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

    if is_kind(node, k.do_statement) {
        let mut body = None;
        let mut catches = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_kind(c, k.statements) && body.is_none() {
                    body = Some(lower_block(arena, c, source, k));
                } else if is_kind(c, k.catch_block) {
                    let cbody = first_child_of_kind_id(c, k.statements)
                        .map(|b| lower_block(arena, b, source, k));
                    let binding = first_child_of_kind_id(c, k.pattern)
                        .or_else(|| first_child_of_kind_id(c, k.simple_identifier))
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    catches.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::CatchClause {
                            exception_type: SourceSlice::EMPTY,
                            binding,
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

    if is_kind(node, k.defer_statement) {
        let body = first_child_of_kind_id(node, k.statements)
            .map(|b| lower_block(arena, b, source, k));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Defer,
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

    if is_kind(node, k.throw_statement) {
        let kids = convert_named_children(arena, node, source, false, k);
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Throw,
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

    if is_kind(node, k.control_transfer_statement) {
        let txt = node_text_trimmed(node, source);
        if txt.starts_with("return") {
            let expr = first_named_non_comment(node, k)
                .map(|e| convert_node(arena, e, source, false));
            return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
        }
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Branch,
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

    if is_kind(node, k.call_expression) {
        return lower_call(arena, node, source, k);
    }

    if is_kind(node, k.lambda_literal) {
        let body = first_child_of_kind_id(node, k.statements)
            .map(|b| lower_block(arena, b, source, k));
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters: NodeRange::EMPTY,
                body,
            },
        );
    }

    if is_kind(node, k.navigation_expression) {
        let target = node
            .child_by_field_name("target")
            .or_else(|| node.named_child(0))
            .map(|t| convert_node(arena, t, source, false));
        let member = node
            .child_by_field_name("suffix")
            .or_else(|| first_child_of_kind_id(node, k.navigation_suffix))
            .and_then(|s| first_child_of_kind_id(s, k.simple_identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::MemberAccessExpression {
                object: target,
                member,
            },
        );
    }

    if is_kind(node, k.assignment) {
        let left = node
            .child_by_field_name("target")
            .or_else(|| node.named_child(0))
            .map(|l| convert_node(arena, l, source, false));
        let right = node
            .child_by_field_name("result")
            .or_else(|| node.named_child(1))
            .map(|r| convert_node(arena, r, source, false));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator: SourceSlice::EMPTY,
                left,
                right,
            },
        );
    }

    if is_kind(node, k.ternary_expression) {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let cons = node
            .child_by_field_name("if_true")
            .map(|c| convert_node(arena, c, source, false));
        let alt = node
            .child_by_field_name("if_false")
            .map(|a| convert_node(arena, a, source, false));
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition: cond,
                consequence: cons,
                alternative: alt,
            },
        );
    }

    if is_kind(node, k.array_literal)
        || is_kind(node, k.dictionary_literal)
        || is_kind(node, k.tuple_expression)
    {
        let kind = if is_kind(node, k.dictionary_literal) {
            CollectionSyntaxKind::Map
        } else if is_kind(node, k.tuple_expression) {
            CollectionSyntaxKind::Tuple
        } else {
            CollectionSyntaxKind::Array
        };
        let elems = convert_named_children(arena, node, source, false, k);
        let elements = arena.push_children(&elems);
        return arena.alloc(span, NodePayload::CollectionExpression { kind, elements });
    }

    if is_kind(node, k.line_string_literal) || is_kind(node, k.multi_line_string_literal) {
        let has_interp = first_child_of_kind_id(node, k.interpolated_expression).is_some();
        if has_interp {
            let parts_vec = convert_named_children(arena, node, source, false, k);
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

    if is_kind(node, k.integer_literal) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Integer,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.real_literal) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Float,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.boolean_literal) {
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

    if is_kind(node, k.simple_identifier) {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    if is_kind(node, k.type_identifier) || is_kind(node, k.user_type) {
        return arena.alloc(
            span,
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(node),
                type_args: NodeRange::EMPTY,
            },
        );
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

fn lower_type_decl(arena: &mut UastArena, node: Node<'_>, source: &str, k: &SwiftKinds) -> NodeId {
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.type_identifier))
        .or_else(|| first_child_of_kind_id(node, k.user_type))
        .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let (mods, anns) = extract_swift_mods_and_attrs(arena, node, source, k);
    let annotations = arena.push_children(&anns);

    let kind = if is_kind(node, k.protocol_declaration) {
        TypeSyntaxKind::Protocol
    } else {
        let mut decl_kind = TypeSyntaxKind::Class;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if !c.is_named() {
                    match node_text_trimmed(c, source) {
                        "struct" => {
                            decl_kind = TypeSyntaxKind::Struct;
                            break;
                        }
                        "enum" => {
                            decl_kind = TypeSyntaxKind::Enum;
                            break;
                        }
                        "actor" => {
                            decl_kind = TypeSyntaxKind::Class;
                            break;
                        }
                        "extension" => {
                            decl_kind = TypeSyntaxKind::Class;
                            break;
                        }
                        "class" => {
                            decl_kind = TypeSyntaxKind::Class;
                            break;
                        }
                        _ => {}
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        decl_kind
    };

    let mut base_clauses = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.inheritance_specifier) {
                let tr = arena.alloc(
                    ts_node_span(c),
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Named,
                        name: ts_node_slice(c),
                        type_args: NodeRange::EMPTY,
                    },
                );
                base_clauses.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::BaseTypeClause {
                        type_ref: tr,
                        is_interface: false,
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let base_types = arena.push_children(&base_clauses);

    let mut members = Vec::new();
    let body_node = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.class_body))
        .or_else(|| first_child_of_kind_id(node, k.protocol_body))
        .or_else(|| first_child_of_kind_id(node, k.enum_class_body));
    if let Some(body) = body_node {
        let mut bc = body.walk();
        if bc.goto_first_child() {
            loop {
                let c = bc.node();
                if c.is_named() && !is_comment(c, k) {
                    members.push(convert_node(arena, c, source, true));
                }
                if !bc.goto_next_sibling() {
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
            modifiers: mods,
            annotations,
            base_types,
            members: member_range,
        },
    );
    arena.set_parents(annotations, tid);
    arena.set_parents(base_types, tid);
    arena.set_parents(member_range, tid);
    tid
}

fn lower_function(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
    k: &SwiftKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let (mut mods, anns) = extract_swift_mods_and_attrs(arena, node, source, k);
    let annotations = arena.push_children(&anns);

    // Check for `async` token on function signature
    let mut sig_cursor = node.walk();
    if sig_cursor.goto_first_child() {
        loop {
            let c = sig_cursor.node();
            if !c.is_named() && node_text_trimmed(c, source) == "async" {
                mods.insert(SyntaxModifiers::ASYNC);
            }
            if !sig_cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let (fn_kind, name) = if is_kind(node, k.init_declaration) {
        (
            FunctionSyntaxKind::Constructor,
            find_keyword_slice(node, source, "init").unwrap_or(SourceSlice::EMPTY),
        )
    } else if is_kind(node, k.deinit_declaration) {
        (
            FunctionSyntaxKind::Destructor,
            find_keyword_slice(node, source, "deinit").unwrap_or(SourceSlice::EMPTY),
        )
    } else {
        let n = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let kind = if in_type {
            FunctionSyntaxKind::Method
        } else {
            FunctionSyntaxKind::Function
        };
        (kind, n)
    };

    let mut params = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.parameter) {
                let pname = c
                    .child_by_field_name("name")
                    .or_else(|| first_child_of_kind_id(c, k.simple_identifier))
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let ptype = c
                    .child_by_field_name("type")
                    .or_else(|| first_child_of_kind_id(c, k.user_type))
                    .map(|t| {
                        arena.alloc(
                            ts_node_span(t),
                            NodePayload::TypeReference {
                                kind: TypeRefKind::Named,
                                name: ts_node_slice(t),
                                type_args: NodeRange::EMPTY,
                            },
                        )
                    });
                params.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name: pname,
                        modifiers: SyntaxModifiers::NONE,
                        passing_mode: ParameterPassingMode::Value,
                        type_ref: ptype,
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
    let parameters = arena.push_children(&params);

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
        .or_else(|| first_child_of_kind_id(node, k.function_body))
        .map(|b| lower_block(arena, b, source, k));

    let fn_id = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: fn_kind,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations,
            parameters,
            return_type,
            body,
        },
    );
    arena.set_parents(annotations, fn_id);
    arena.set_parents(parameters, fn_id);
    if let Some(r) = return_type {
        arena.set_parent(r, fn_id);
    }
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn lower_property(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
    k: &SwiftKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let (mut mods, anns) = extract_swift_mods_and_attrs(arena, node, source, k);
    if node_text_trimmed(node, source).contains("let ") {
        mods.insert(SyntaxModifiers::READONLY);
    }
    let name = node
        .child_by_field_name("name")
        .and_then(|p| {
            first_child_of_kind_id(p, k.simple_identifier)
                .or(Some(p))
        })
        .or_else(|| first_child_of_kind_id(node, k.pattern).and_then(|p| first_child_of_kind_id(p, k.simple_identifier)))
        .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let type_ref = first_child_of_kind_id(node, k.type_annotation)
        .and_then(|ta| first_named_non_comment(ta, k))
        .map(|t| {
            arena.alloc(
                ts_node_span(t),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: ts_node_slice(t),
                    type_args: NodeRange::EMPTY,
                },
            )
        });

    let init = node
        .child_by_field_name("value")
        .map(|v| convert_node(arena, v, source, false));

    if in_type {
        let annotations = arena.push_children(&anns);
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Property,
                name,
                modifiers: mods,
                type_ref,
                initializer: init,
                annotations,
            },
        );
    }

    arena.alloc(
        span,
        NodePayload::VariableDeclaration {
            name,
            modifiers: mods,
            is_global: false,
            type_ref,
            initializer: init,
        },
    )
}

fn lower_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &SwiftKinds) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_comment(c, k) {
                has_comment = true;
            } else if is_kind(c, k.statements) {
                let mut sc = c.walk();
                if sc.goto_first_child() {
                    loop {
                        let s = sc.node();
                        if is_comment(s, k) {
                            has_comment = true;
                        } else if s.is_named() {
                            stmts.push(convert_node(arena, s, source, false));
                        }
                        if !sc.goto_next_sibling() {
                            break;
                        }
                    }
                }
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

fn lower_call(arena: &mut UastArena, node: Node<'_>, source: &str, k: &SwiftKinds) -> NodeId {
    let span = ts_node_span(node);
    let callee_node = node.named_child(0);
    let (kind, receiver, method, callee) = match callee_node {
        Some(f) if is_kind(f, k.navigation_expression) => {
            let recv = f
                .child_by_field_name("target")
                .or_else(|| f.named_child(0))
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let meth = f
                .child_by_field_name("suffix")
                .or_else(|| first_child_of_kind_id(f, k.navigation_suffix))
                .and_then(|s| first_child_of_kind_id(s, k.simple_identifier))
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
    if let Some(suffix) = first_child_of_kind_id(node, k.call_suffix) {
        if let Some(vargs) = first_child_of_kind_id(suffix, k.value_arguments) {
            let mut cursor = vargs.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if is_kind(c, k.value_argument) {
                        let arg_name = c
                            .child_by_field_name("name")
                            .map(ts_node_slice)
                            .unwrap_or(SourceSlice::EMPTY);
                        let expr = c
                            .child_by_field_name("value")
                            .or_else(|| last_named_non_comment(c, k))
                            .map(|e| convert_node(arena, e, source, false));
                        args.push(arena.alloc(
                            ts_node_span(c),
                            NodePayload::Argument {
                                name: arg_name,
                                expression: expr,
                            },
                        ));
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        // Trailing closure
        if let Some(lam) = first_child_of_kind_id(suffix, k.lambda_literal) {
            let expr = convert_node(arena, lam, source, false);
            args.push(arena.alloc(
                ts_node_span(lam),
                NodePayload::Argument {
                    name: SourceSlice::EMPTY,
                    expression: Some(expr),
                },
            ));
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

fn extract_swift_mods_and_attrs(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &SwiftKinds,
) -> (SyntaxModifiers, Vec<NodeId>) {
    let mut mods = SyntaxModifiers::NONE;
    let mut anns = Vec::new();
    if let Some(mnode) = first_child_of_kind_id(node, k.modifiers) {
        let mut cursor = mnode.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if is_kind(c, k.attribute) {
                    let aname = first_child_of_kind_id(c, k.user_type)
                        .or_else(|| first_child_of_kind_id(c, k.type_identifier))
                        .or_else(|| first_child_of_kind_id(c, k.simple_identifier))
                        .map(ts_node_slice)
                        .unwrap_or_else(|| ts_node_slice(c));
                    anns.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::Annotation {
                            name: aname,
                            arguments: NodeRange::EMPTY,
                        },
                    ));
                } else {
                    match node_text_trimmed(c, source) {
                        "public" | "open" => mods.insert(SyntaxModifiers::PUBLIC),
                        "internal" => mods.insert(SyntaxModifiers::INTERNAL),
                        "private" | "fileprivate" => mods.insert(SyntaxModifiers::PRIVATE),
                        "static" | "class" => mods.insert(SyntaxModifiers::STATIC),
                        "final" => mods.insert(SyntaxModifiers::SEALED),
                        "override" => mods.insert(SyntaxModifiers::OVERRIDE),
                        _ => {}
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    if mods == SyntaxModifiers::NONE {
        mods.insert(SyntaxModifiers::INTERNAL);
    }
    (mods, anns)
}

fn find_keyword_slice(node: Node<'_>, source: &str, kw: &str) -> Option<SourceSlice> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if node_text_trimmed(c, source) == kw {
                return Some(ts_node_slice(c));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn is_comment(node: Node<'_>, k: &SwiftKinds) -> bool {
    is_kind(node, k.comment) || is_kind(node, k.multiline_comment)
}

fn first_named_non_comment<'a>(node: Node<'a>, k: &SwiftKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_comment(c, k) {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn last_named_non_comment<'a>(node: Node<'a>, k: &SwiftKinds) -> Option<Node<'a>> {
    let mut last = None;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_comment(c, k) {
                last = Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    last
}

fn convert_named_children(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_type: bool,
    k: &SwiftKinds,
) -> Vec<NodeId> {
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
    kids
}
