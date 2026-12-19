//! Tree-sitter C (`tree-sitter-c`) CST -> [`UastArena`] lowering pass.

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

use super::kinds::{CKinds, kinds};

static C_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_c::LANGUAGE.into());

pub(crate) fn parse_c_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&C_LANGUAGE, source, "c")?;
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
            if c.is_named() && !is_kind(c, kinds().comment) {
                kids.push(convert_node(arena, c, source, true));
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

const MAX_AST_DEPTH: u32 = 128;

thread_local! {
    static C_AST_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

struct CDepthGuard;

impl CDepthGuard {
    #[inline]
    fn enter() -> Option<Self> {
        C_AST_DEPTH.with(|d| {
            let cur = d.get();
            if cur >= MAX_AST_DEPTH {
                None
            } else {
                d.set(cur + 1);
                Some(Self)
            }
        })
    }
}

impl Drop for CDepthGuard {
    #[inline]
    fn drop(&mut self) {
        C_AST_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, is_global: bool) -> NodeId {
    let k = kinds();
    let span = ts_node_span(node);
    let Some(_depth_guard) = CDepthGuard::enter() else {
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items: NodeRange::EMPTY,
            },
        );
    };

    if is_kind(node, k.preproc_include) {
        let path_node = node
            .child_by_field_name("path")
            .or_else(|| first_child_of_kind_id(node, k.string_literal))
            .or_else(|| first_child_of_kind_id(node, k.system_lib_string));
        let target = path_node
            .map(|n| strip_include_delimiters(n, source))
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

    if is_kind(node, k.struct_specifier)
        || is_kind(node, k.union_specifier)
        || is_kind(node, k.enum_specifier)
    {
        if let Some(body) = node.child_by_field_name("body") {
            return lower_tag_type(arena, node, body, source, k);
        }
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.type_identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name,
                type_args: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(node, k.type_definition) {
        return lower_typedef(arena, node, source, k);
    }

    if is_kind(node, k.function_definition) {
        return lower_function_def(arena, node, source, k);
    }

    if is_kind(node, k.preproc_function_def) {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut params = Vec::new();
        if let Some(plist) = node.child_by_field_name("parameters") {
            let mut pc = plist.walk();
            if pc.goto_first_child() {
                loop {
                    let p = pc.node();
                    if is_kind(p, k.identifier) {
                        params.push(arena.alloc(
                            ts_node_span(p),
                            NodePayload::ParameterDeclaration {
                                name: ts_node_slice(p),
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
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source, false));
        let fn_id = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Macro,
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
        return fn_id;
    }

    if is_kind(node, k.preproc_def) {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let init = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source, false));
        let id = arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Constant,
                name,
                modifiers: SyntaxModifiers::CONST.union(SyntaxModifiers::PUBLIC),
                type_ref: None,
                initializer: init,
                annotations: NodeRange::EMPTY,
            },
        );
        if let Some(i) = init {
            arena.set_parent(i, id);
        }
        return id;
    }

    if is_kind(node, k.declaration) {
        return lower_declaration(arena, node, source, is_global, k);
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
        let mut extra = Vec::new();
        if let Some(init) = node.child_by_field_name("initializer") {
            extra.push(convert_node(arena, init, source, false));
        }
        if let Some(upd) = node.child_by_field_name("update") {
            extra.push(convert_node(arena, upd, source, false));
        }
        let children = arena.push_children(&extra);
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

    if is_kind(node, k.case_statement) {
        let cond = node
            .child_by_field_name("value")
            .map(|c| convert_node(arena, c, source, false));
        let kids = convert_named_children(arena, node, source, false, k);
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Branch,
                is_async: false,
                condition: cond,
                body: None,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if is_kind(node, k.return_statement) {
        let expr = first_named_non_comment_child(node, k)
            .map(|e| convert_node(arena, e, source, false));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if is_kind(node, k.break_statement) || is_kind(node, k.continue_statement) {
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

    if is_kind(node, k.unary_expression) || is_kind(node, k.update_expression) {
        let operand = node
            .child_by_field_name("argument")
            .or_else(|| first_named_non_comment_child(node, k))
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

    if is_kind(node, k.conditional_expression) {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let cons = node
            .child_by_field_name("consequence")
            .map(|c| convert_node(arena, c, source, false));
        let alt = node
            .child_by_field_name("alternative")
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

    if is_kind(node, k.subscript_expression) {
        let obj = node
            .child_by_field_name("argument")
            .map(|o| convert_node(arena, o, source, false));
        let idx = node
            .child_by_field_name("index")
            .map(|i| convert_node(arena, i, source, false));
        return arena.alloc(
            span,
            NodePayload::IndexExpression {
                object: obj,
                index: idx,
            },
        );
    }

    if is_kind(node, k.cast_expression) {
        let expr = node
            .child_by_field_name("value")
            .map(|v| convert_node(arena, v, source, false));
        let target_type = node
            .child_by_field_name("type")
            .map(|t| lower_type_ref(arena, t, source, k));
        return arena.alloc(
            span,
            NodePayload::TypeCastExpression {
                expression: expr,
                target_type,
            },
        );
    }

    if is_kind(node, k.parenthesized_expression) {
        let inner = first_named_non_comment_child(node, k)
            .map(|e| convert_node(arena, e, source, false));
        return arena.alloc(span, NodePayload::ParenthesizedExpression { expression: inner });
    }

    if is_kind(node, k.initializer_list) {
        let elems = convert_named_children(arena, node, source, false, k);
        let elements = arena.push_children(&elems);
        return arena.alloc(
            span,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Array,
                elements,
            },
        );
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

    if is_kind(node, k.char_literal) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Char,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.number_literal) {
        let txt = node_text_trimmed(node, source);
        let kind = if txt.contains('.') || txt.contains('e') || txt.contains('E') {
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

    if is_kind(node, k.true_lit) || is_kind(node, k.false_lit) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Boolean,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.null_lit) {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Null,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(node, k.identifier) || is_kind(node, k.field_identifier) {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: if is_kind(node, k.field_identifier) {
                    IdentifierRole::Member
                } else {
                    IdentifierRole::Symbol
                },
            },
        );
    }

    if is_kind(node, k.type_identifier) || is_kind(node, k.primitive_type) {
        return arena.alloc(
            span,
            NodePayload::TypeReference {
                kind: if is_kind(node, k.primitive_type) {
                    TypeRefKind::Predefined
                } else {
                    TypeRefKind::Named
                },
                name: ts_node_slice(node),
                type_args: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(node, k.expression_statement)
        && let Some(inner) = first_named_non_comment_child(node, k)
    {
        return convert_node(arena, inner, source, is_global);
    }

    let kids = convert_named_children(arena, node, source, is_global, k);
    let items = arena.push_children(&kids);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn lower_tag_type(
    arena: &mut UastArena,
    node: Node<'_>,
    body: Node<'_>,
    source: &str,
    k: &CKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let kind = if is_kind(node, k.union_specifier) {
        TypeSyntaxKind::Union
    } else if is_kind(node, k.enum_specifier) {
        TypeSyntaxKind::Enum
    } else {
        TypeSyntaxKind::Struct
    };
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.type_identifier))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut members = Vec::new();
    let mut cursor = body.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.field_declaration) {
                let ty = c
                    .child_by_field_name("type")
                    .map(|t| lower_type_ref(arena, t, source, k));
                let fname = c
                    .child_by_field_name("declarator")
                    .and_then(|d| extract_declarator_slice(k, d))
                    .or_else(|| first_child_of_kind_id(c, k.field_identifier).map(ts_node_slice))
                    .unwrap_or(SourceSlice::EMPTY);
                members.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name: fname,
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: ty,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            } else if is_kind(c, k.enumerator) {
                let ename = c
                    .child_by_field_name("name")
                    .or_else(|| first_child_of_kind_id(c, k.identifier))
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let init = c
                    .child_by_field_name("value")
                    .map(|v| convert_node(arena, v, source, false));
                members.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::EnumMember,
                        name: ename,
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: None,
                        initializer: init,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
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
            base_types: NodeRange::EMPTY,
            members: member_range,
        },
    );
    arena.set_parents(member_range, tid);
    tid
}

fn lower_typedef(arena: &mut UastArena, node: Node<'_>, source: &str, k: &CKinds) -> NodeId {
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("declarator")
        .and_then(|d| extract_declarator_slice(k, d))
        .unwrap_or(SourceSlice::EMPTY);
    let mut members = Vec::new();
    if let Some(ty) = node.child_by_field_name("type")
        && (is_kind(ty, k.struct_specifier)
            || is_kind(ty, k.union_specifier)
            || is_kind(ty, k.enum_specifier))
        && ty.child_by_field_name("body").is_some()
    {
        members.push(convert_node(arena, ty, source, true));
    }
    let member_range = arena.push_children(&members);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::TypeAlias,
            name,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members: member_range,
        },
    );
    arena.set_parents(member_range, tid);
    tid
}

fn lower_function_def(arena: &mut UastArena, node: Node<'_>, source: &str, k: &CKinds) -> NodeId {
    let span = ts_node_span(node);
    let mods = extract_c_modifiers(node, source, k);
    let ret_type = node
        .child_by_field_name("type")
        .map(|t| lower_type_ref(arena, t, source, k));
    let decl = node.child_by_field_name("declarator");
    let name = decl
        .and_then(|d| extract_declarator_slice(k, d))
        .unwrap_or(SourceSlice::EMPTY);

    let mut params = Vec::new();
    if let Some(d) = decl
        && let Some(plist) = find_parameter_list(k, d)
    {
        collect_c_parameters(arena, plist, source, k, &mut params);
    }
    let parameters = arena.push_children(&params);
    let body = node
        .child_by_field_name("body")
        .map(|b| lower_block(arena, b, source, k));

    let fn_id = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations: NodeRange::EMPTY,
            parameters,
            return_type: ret_type,
            body,
        },
    );
    arena.set_parents(parameters, fn_id);
    if let Some(r) = ret_type {
        arena.set_parent(r, fn_id);
    }
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn lower_declaration(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    is_global: bool,
    k: &CKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let mods = extract_c_modifiers(node, source, k);
    let ty_node = node.child_by_field_name("type");
    let decl = node.child_by_field_name("declarator");

    // Forward function declaration (`int foo(int x);`)
    if let Some(d) = decl
        && find_parameter_list(k, d).is_some()
    {
        let name = extract_declarator_slice(k, d).unwrap_or(SourceSlice::EMPTY);
        let ret_type = ty_node.map(|t| lower_type_ref(arena, t, source, k));
        let mut params = Vec::new();
        if let Some(plist) = find_parameter_list(k, d) {
            collect_c_parameters(arena, plist, source, k, &mut params);
        }
        let parameters = arena.push_children(&params);
        return arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers: mods,
                annotations: NodeRange::EMPTY,
                parameters,
                return_type: ret_type,
                body: None,
            },
        );
    }

    // Inline struct/union/enum declaration without declarator
    if decl.is_none()
        && let Some(t) = ty_node
        && (is_kind(t, k.struct_specifier)
            || is_kind(t, k.union_specifier)
            || is_kind(t, k.enum_specifier))
        && t.child_by_field_name("body").is_some()
    {
        return convert_node(arena, t, source, is_global);
    }

    let type_ref = ty_node.map(|t| lower_type_ref(arena, t, source, k));
    let (name, init) = if let Some(d) = decl {
        if is_kind(d, k.init_declarator) {
            let n = d
                .child_by_field_name("declarator")
                .and_then(|inner| extract_declarator_slice(k, inner))
                .unwrap_or(SourceSlice::EMPTY);
            let v = d
                .child_by_field_name("value")
                .map(|val| convert_node(arena, val, source, false));
            (n, v)
        } else {
            (extract_declarator_slice(k, d).unwrap_or(SourceSlice::EMPTY), None)
        }
    } else {
        (SourceSlice::EMPTY, None)
    };

    arena.alloc(
        span,
        NodePayload::VariableDeclaration {
            name,
            modifiers: mods,
            is_global,
            type_ref,
            initializer: init,
        },
    )
}

fn lower_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &CKinds) -> NodeId {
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

fn lower_call(arena: &mut UastArena, node: Node<'_>, source: &str, k: &CKinds) -> NodeId {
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

fn lower_type_ref(arena: &mut UastArena, node: Node<'_>, _source: &str, k: &CKinds) -> NodeId {
    let kind = if is_kind(node, k.primitive_type) || is_kind(node, k.sized_type_specifier) {
        TypeRefKind::Predefined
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

fn collect_c_parameters(
    arena: &mut UastArena,
    plist: Node<'_>,
    source: &str,
    k: &CKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = plist.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if is_kind(c, k.parameter_declaration) {
            let name = c
                .child_by_field_name("declarator")
                .and_then(|d| extract_declarator_slice(k, d))
                .unwrap_or(SourceSlice::EMPTY);
            let type_ref = c
                .child_by_field_name("type")
                .map(|t| lower_type_ref(arena, t, source, k));
            let is_ptr = c
                .child_by_field_name("declarator")
                .is_some_and(|d| is_kind(d, k.pointer_declarator));
            out.push(arena.alloc(
                ts_node_span(c),
                NodePayload::ParameterDeclaration {
                    name,
                    modifiers: extract_c_modifiers(c, source, k),
                    passing_mode: if is_ptr {
                        ParameterPassingMode::Ref
                    } else {
                        ParameterPassingMode::Value
                    },
                    type_ref,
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

fn extract_c_modifiers(node: Node<'_>, source: &str, k: &CKinds) -> SyntaxModifiers {
    let mut mods = SyntaxModifiers::NONE;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.storage_class_specifier) || is_kind(c, k.type_qualifier) {
                match node_text_trimmed(c, source) {
                    "static" => mods.insert(SyntaxModifiers::STATIC.union(SyntaxModifiers::PRIVATE)),
                    "extern" => mods.insert(SyntaxModifiers::EXTERN.union(SyntaxModifiers::PUBLIC)),
                    "const" => mods.insert(SyntaxModifiers::CONST),
                    _ => {}
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    if !mods.contains(SyntaxModifiers::PRIVATE) {
        mods.insert(SyntaxModifiers::PUBLIC);
    }
    mods
}

fn strip_include_delimiters(node: Node<'_>, source: &str) -> SourceSlice {
    let s = node.start_byte();
    let e = node.end_byte();
    let raw = source.get(s..e).unwrap_or("");
    // Preserve `<...>` on angle-bracket system/library includes so symbol resolution
    // can distinguish bare toolchain headers (`<inttypes.h>`, `<windows.h>`)
    // from quoted local headers (`"foo.h"`) and namespaced headers (`<gst/gst.h>`).
    if raw.starts_with('<') && raw.ends_with('>') {
        return ts_node_slice(node);
    }
    let start_trim = usize::from(raw.starts_with('"'));
    let end_trim = usize::from(raw.ends_with('"'));
    if s + start_trim < e.saturating_sub(end_trim) {
        SourceSlice::new(s + start_trim, e - end_trim)
    } else {
        ts_node_slice(node)
    }
}

fn extract_declarator_slice(k: &CKinds, node: Node<'_>) -> Option<SourceSlice> {
    if is_kind(node, k.identifier)
        || is_kind(node, k.type_identifier)
        || is_kind(node, k.field_identifier)
    {
        return Some(ts_node_slice(node));
    }
    let declarator_child = node.child_by_field_name("declarator");
    if let Some(inner) = declarator_child
        && let Some(sl) = extract_declarator_slice(k, inner)
    {
        return Some(sl);
    }
    let declarator_id = declarator_child.map(|n| n.id());
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named()
                && Some(c.id()) != declarator_id
                && let Some(sl) = extract_declarator_slice(k, c)
            {
                return Some(sl);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn find_parameter_list<'a>(k: &CKinds, node: Node<'a>) -> Option<Node<'a>> {
    if is_kind(node, k.function_declarator) {
        return node
            .child_by_field_name("parameters")
            .or_else(|| first_child_of_kind_id(node, k.parameter_list));
    }
    if let Some(inner) = node.child_by_field_name("declarator") {
        return find_parameter_list(k, inner);
    }
    None
}

fn first_named_non_comment_child<'a>(node: Node<'a>, k: &CKinds) -> Option<Node<'a>> {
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
    is_global: bool,
    k: &CKinds,
) -> Vec<NodeId> {
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_kind(c, k.comment) {
                kids.push(convert_node(arena, c, source, is_global));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    kids
}
