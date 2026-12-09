//! Pure UAST GraphQL parser (`.graphql`, `.gql`, `.graphqls`).
//!
//! Lowers schema types (`type`, `interface`, `input`, `union`, `enum`, `scalar`),
//! `Query`/`Mutation`/`Subscription` root operations, `implements` clauses, fields,
//! executable operations (`query`/`mutation`/`subscription`), and `fragment` definitions
//! into canonical `UastArena` nodes.

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, first_child_of_kind_id,
    is_kind, node_text_trimmed, parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind,
    NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers,
    TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

pub const ID: ParserId = ParserId("graphql");

static GRAPHQL_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_graphql::LANGUAGE.into());

define_node_kinds! {
    struct GraphqlKinds {
        object_type_definition => "object_type_definition",
        object_type_extension => "object_type_extension",
        interface_type_definition => "interface_type_definition",
        interface_type_extension => "interface_type_extension",
        input_object_type_definition => "input_object_type_definition",
        input_object_type_extension => "input_object_type_extension",
        union_type_definition => "union_type_definition",
        union_type_extension => "union_type_extension",
        enum_type_definition => "enum_type_definition",
        enum_type_extension => "enum_type_extension",
        scalar_type_definition => "scalar_type_definition",
        scalar_type_extension => "scalar_type_extension",
        operation_definition => "operation_definition",
        fragment_definition => "fragment_definition",
        name => "name",
        implements_interfaces => "implements_interfaces",
        fields_definition => "fields_definition",
        field_definition => "field_definition",
        ty => "type",
        arguments_definition => "arguments_definition",
        input_fields_definition => "input_fields_definition",
        input_value_definition => "input_value_definition",
        union_member_types => "union_member_types",
        enum_values_definition => "enum_values_definition",
        enum_value_definition => "enum_value_definition",
        enum_value => "enum_value",
        operation_type => "operation_type",
        selection_set => "selection_set",
        selection => "selection",
        field => "field",
        fragment_name => "fragment_name",
        type_condition => "type_condition",
        named_type => "named_type",
    }
}

static GRAPHQL_KINDS: LazyLock<GraphqlKinds> =
    LazyLock::new(|| GraphqlKinds::from_language(&GRAPHQL_LANGUAGE));

/// Pure UAST GraphQL parser (`.graphql`, `.gql`, `.graphqls`).
#[derive(Debug, Default, Clone, Copy)]
pub struct GraphqlParser;

impl FileParser for GraphqlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["graphql", "gql", "graphqls"]
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let tree = parse_tree(&GRAPHQL_LANGUAGE, ctx.source, "graphql")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));

        let mut children = Vec::new();
        visit_defs(&mut arena, tree.root_node(), ctx.source, &mut children);

        let range = arena.push_children(&children);
        let doc = arena.alloc(
            ts_node_span(tree.root_node()),
            NodePayload::Document { children: range },
        );
        arena.set_parents(range, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn visit_defs(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let k = &*GRAPHQL_KINDS;
    let kid = node.kind_id();

    if kid == k.object_type_definition || kid == k.object_type_extension {
        if let Some(id) = lower_object_or_interface(arena, node, src, false) {
            out.push(id);
        }
        return;
    }
    if kid == k.interface_type_definition || kid == k.interface_type_extension {
        if let Some(id) = lower_object_or_interface(arena, node, src, true) {
            out.push(id);
        }
        return;
    }
    if kid == k.input_object_type_definition || kid == k.input_object_type_extension {
        if let Some(id) = lower_input_type(arena, node, src) {
            out.push(id);
        }
        return;
    }
    if kid == k.union_type_definition || kid == k.union_type_extension {
        if let Some(id) = lower_union(arena, node, src) {
            out.push(id);
        }
        return;
    }
    if kid == k.enum_type_definition || kid == k.enum_type_extension {
        if let Some(id) = lower_enum(arena, node, src) {
            out.push(id);
        }
        return;
    }
    if kid == k.scalar_type_definition || kid == k.scalar_type_extension {
        if let Some(id) = lower_scalar(arena, node, src) {
            out.push(id);
        }
        return;
    }
    if kid == k.operation_definition {
        out.push(lower_operation(arena, node, src));
        return;
    }
    if kid == k.fragment_definition {
        if let Some(id) = lower_fragment(arena, node, src) {
            out.push(id);
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        visit_defs(arena, child, src, out);
    }
}

fn lower_object_or_interface(
    arena: &mut UastArena,
    node: Node<'_>,
    src: &str,
    is_interface: bool,
) -> Option<NodeId> {
    let k = &*GRAPHQL_KINDS;
    let name_node = first_child_of_kind_id(node, k.name)?;
    let type_name = node_text_trimmed(name_node, src);
    if type_name.is_empty() {
        return None;
    }
    let span = ts_node_span(node);

    let mut base_ids = Vec::new();
    if let Some(impls) = first_child_of_kind_id(node, k.implements_interfaces) {
        let mut iface_nodes = Vec::new();
        collect_named_type_nodes(impls, &mut iface_nodes);
        for iname in iface_nodes {
            if !node_text_trimmed(iname, src).is_empty() {
                let tr = arena.alloc(
                    ts_node_span(iname),
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Named,
                        name: ts_node_slice(iname),
                        type_args: NodeRange::EMPTY,
                    },
                );
                let bt = arena.alloc(
                    ts_node_span(iname),
                    NodePayload::BaseTypeClause {
                        type_ref: tr,
                        is_interface: true,
                    },
                );
                arena.set_parent(tr, bt);
                base_ids.push(bt);
            }
        }
    }

    let root_op = match type_name {
        "Query" => Some("QUERY"),
        "Mutation" => Some("MUTATION"),
        "Subscription" => Some("SUBSCRIPTION"),
        _ => None,
    };

    let mut member_ids = Vec::new();
    if let Some(fields_def) = first_child_of_kind_id(node, k.fields_definition) {
        let mut cursor = fields_def.walk();
        for field in fields_def.named_children(&mut cursor) {
            if is_kind(field, k.field_definition)
                && let Some(mid) = lower_field_def(arena, field, src, root_op)
            {
                member_ids.push(mid);
            }
        }
    }

    let tag = arena.intern_str(if is_interface {
        "graphql:interface"
    } else {
        "graphql:object"
    });
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let base_types = arena.push_children(&base_ids);
    let members = arena.push_children(&member_ids);

    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: if is_interface {
                TypeSyntaxKind::Interface
            } else {
                TypeSyntaxKind::GraphQlType
            },
            name: ts_node_slice(name_node),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types,
            members,
        },
    );
    arena.set_parents(annotations, tid);
    arena.set_parents(base_types, tid);
    arena.set_parents(members, tid);
    Some(tid)
}

fn lower_field_def(
    arena: &mut UastArena,
    node: Node<'_>,
    src: &str,
    root_op: Option<&str>,
) -> Option<NodeId> {
    let k = &*GRAPHQL_KINDS;
    let name_node = first_child_of_kind_id(node, k.name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let span = ts_node_span(node);

    let return_type = first_child_of_kind_id(node, k.ty).and_then(|ty| {
        let mut named = Vec::new();
        collect_named_type_nodes(ty, &mut named);
        named.first().map(|&n| {
            arena.alloc(
                ts_node_span(n),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: ts_node_slice(n),
                    type_args: NodeRange::EMPTY,
                },
            )
        })
    });

    if let Some(op_verb) = root_op {
        let mut param_ids = Vec::new();
        if let Some(args) = first_child_of_kind_id(node, k.arguments_definition) {
            let mut cursor = args.walk();
            for arg in args.named_children(&mut cursor) {
                if is_kind(arg, k.input_value_definition)
                    && let Some(aname) = first_child_of_kind_id(arg, k.name)
                {
                    let ptype = first_child_of_kind_id(arg, k.ty).and_then(|ty| {
                        let mut named = Vec::new();
                        collect_named_type_nodes(ty, &mut named);
                        named.first().map(|&n| {
                            arena.alloc(
                                ts_node_span(n),
                                NodePayload::TypeReference {
                                    kind: TypeRefKind::Named,
                                    name: ts_node_slice(n),
                                    type_args: NodeRange::EMPTY,
                                },
                            )
                        })
                    });
                    let pid = arena.alloc(
                        ts_node_span(arg),
                        NodePayload::ParameterDeclaration {
                            name: ts_node_slice(aname),
                            modifiers: SyntaxModifiers::NONE,
                            passing_mode: ParameterPassingMode::Value,
                            type_ref: ptype,
                            default_value: None,
                            pattern: None,
                            annotations: NodeRange::EMPTY,
                        },
                    );
                    if let Some(pt) = ptype {
                        arena.set_parent(pt, pid);
                    }
                    param_ids.push(pid);
                }
            }
        }

        let op_lit_slice = arena.intern_str(op_verb);
        let op_lit = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: op_lit_slice,
            },
        );
        let ann_args = arena.push_children(&[op_lit]);
        let tag = arena.intern_str("graphql:resolver");
        let ann = arena.alloc(
            span,
            NodePayload::Annotation {
                name: tag,
                arguments: ann_args,
            },
        );
        arena.set_parents(ann_args, ann);
        let annotations = arena.push_children(&[ann]);
        let parameters = arena.push_children(&param_ids);

        let fid = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Method,
                name: ts_node_slice(name_node),
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                parameters,
                return_type,
                body: None,
            },
        );
        arena.set_parents(annotations, fid);
        arena.set_parents(parameters, fid);
        if let Some(rt) = return_type {
            arena.set_parent(rt, fid);
        }
        Some(fid)
    } else {
        let mid = arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Field,
                name: ts_node_slice(name_node),
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: return_type,
                initializer: None,
                annotations: NodeRange::EMPTY,
            },
        );
        if let Some(rt) = return_type {
            arena.set_parent(rt, mid);
        }
        Some(mid)
    }
}

fn lower_input_type(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*GRAPHQL_KINDS;
    let name_node = first_child_of_kind_id(node, k.name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let span = ts_node_span(node);
    let mut member_ids = Vec::new();
    if let Some(fields_def) = first_child_of_kind_id(node, k.input_fields_definition) {
        let mut cursor = fields_def.walk();
        for field in fields_def.named_children(&mut cursor) {
            if is_kind(field, k.input_value_definition)
                && let Some(mid) = lower_field_def(arena, field, src, None)
            {
                member_ids.push(mid);
            }
        }
    }
    let tag = arena.intern_str("graphql:input");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let members = arena.push_children(&member_ids);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Struct,
            name: ts_node_slice(name_node),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types: NodeRange::EMPTY,
            members,
        },
    );
    arena.set_parents(annotations, tid);
    arena.set_parents(members, tid);
    Some(tid)
}

fn lower_union(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*GRAPHQL_KINDS;
    let name_node = first_child_of_kind_id(node, k.name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let span = ts_node_span(node);
    let mut base_ids = Vec::new();
    if let Some(um) = first_child_of_kind_id(node, k.union_member_types) {
        let mut named = Vec::new();
        collect_named_type_nodes(um, &mut named);
        for n in named {
            let tr = arena.alloc(
                ts_node_span(n),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: ts_node_slice(n),
                    type_args: NodeRange::EMPTY,
                },
            );
            let bt = arena.alloc(
                ts_node_span(n),
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface: false,
                },
            );
            arena.set_parent(tr, bt);
            base_ids.push(bt);
        }
    }
    let tag = arena.intern_str("graphql:union");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let base_types = arena.push_children(&base_ids);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Union,
            name: ts_node_slice(name_node),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types,
            members: NodeRange::EMPTY,
        },
    );
    arena.set_parents(annotations, tid);
    arena.set_parents(base_types, tid);
    Some(tid)
}

fn lower_enum(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*GRAPHQL_KINDS;
    let name_node = first_child_of_kind_id(node, k.name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let mut member_ids = Vec::new();
    if let Some(vals) = first_child_of_kind_id(node, k.enum_values_definition) {
        let mut cursor = vals.walk();
        for vdef in vals.named_children(&mut cursor) {
            if is_kind(vdef, k.enum_value_definition)
                && let Some(ev) = first_child_of_kind_id(vdef, k.enum_value)
                && !node_text_trimmed(ev, src).is_empty()
            {
                member_ids.push(arena.alloc(
                    ts_node_span(vdef),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::EnumMember,
                        name: ts_node_slice(ev),
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: None,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            }
        }
    }
    let members = arena.push_children(&member_ids);
    let tid = arena.alloc(
        ts_node_span(node),
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Enum,
            name: ts_node_slice(name_node),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members,
        },
    );
    arena.set_parents(members, tid);
    Some(tid)
}

fn lower_scalar(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let name_node = first_child_of_kind_id(node, GRAPHQL_KINDS.name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let span = ts_node_span(node);
    let tag = arena.intern_str("graphql:scalar");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::TypeAlias,
            name: ts_node_slice(name_node),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types: NodeRange::EMPTY,
            members: NodeRange::EMPTY,
        },
    );
    arena.set_parents(annotations, tid);
    Some(tid)
}

fn lower_operation(arena: &mut UastArena, node: Node<'_>, src: &str) -> NodeId {
    let k = &*GRAPHQL_KINDS;
    let span = ts_node_span(node);
    let op_type = first_child_of_kind_id(node, k.operation_type)
        .map(|n| node_text_trimmed(n, src))
        .unwrap_or("query");
    let name_slice = first_child_of_kind_id(node, k.name)
        .filter(|&n| !node_text_trimmed(n, src).is_empty())
        .map(ts_node_slice)
        .unwrap_or_else(|| {
            let anon = format!("anonymous_{op_type}_L{}", span.start_line + 1);
            arena.intern_str(&anon)
        });

    let root_type = match op_type {
        "mutation" => "Mutation",
        "subscription" => "Subscription",
        _ => "Query",
    };

    let mut calls = Vec::new();
    if let Some(sel_set) = first_child_of_kind_id(node, k.selection_set) {
        let mut cursor = sel_set.walk();
        for sel in sel_set.named_children(&mut cursor) {
            if is_kind(sel, k.selection)
                && let Some(field) = first_child_of_kind_id(sel, k.field)
                && let Some(fname) = first_child_of_kind_id(field, k.name)
            {
                let recv = arena.intern_str(root_type);
                calls.push(arena.alloc(
                    ts_node_span(field),
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Method,
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: recv,
                        method: ts_node_slice(fname),
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
        }
    }

    let body = if calls.is_empty() {
        None
    } else {
        let stmts = arena.push_children(&calls);
        let blk = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: stmts,
                has_comment: false,
            },
        );
        arena.set_parents(stmts, blk);
        Some(blk)
    };

    let op_lit_slice = arena.intern_str(&op_type.to_ascii_uppercase());
    let op_lit = arena.alloc(
        span,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: op_lit_slice,
        },
    );
    let ann_args = arena.push_children(&[op_lit]);
    let tag = arena.intern_str("graphql:operation");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: ann_args,
        },
    );
    arena.set_parents(ann_args, ann);
    let annotations = arena.push_children(&[ann]);

    let fid = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: name_slice,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body,
        },
    );
    arena.set_parents(annotations, fid);
    if let Some(b) = body {
        arena.set_parent(b, fid);
    }
    fid
}

fn lower_fragment(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*GRAPHQL_KINDS;
    let fname_node = first_child_of_kind_id(node, k.fragment_name)?;
    if node_text_trimmed(fname_node, src).is_empty() {
        return None;
    }
    let span = ts_node_span(node);
    let mut base_ids = Vec::new();
    if let Some(cond) = first_child_of_kind_id(node, k.type_condition) {
        let mut named = Vec::new();
        collect_named_type_nodes(cond, &mut named);
        for n in named {
            let tr = arena.alloc(
                ts_node_span(n),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: ts_node_slice(n),
                    type_args: NodeRange::EMPTY,
                },
            );
            let bt = arena.alloc(
                ts_node_span(n),
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface: false,
                },
            );
            arena.set_parent(tr, bt);
            base_ids.push(bt);
        }
    }
    let tag = arena.intern_str("graphql:fragment");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let base_types = arena.push_children(&base_ids);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::TypeAlias,
            name: ts_node_slice(fname_node),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types,
            members: NodeRange::EMPTY,
        },
    );
    arena.set_parents(annotations, tid);
    arena.set_parents(base_types, tid);
    Some(tid)
}

fn collect_named_type_nodes<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
    if is_kind(node, GRAPHQL_KINDS.named_type) {
        out.push(node);
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_named_type_nodes(child, out);
    }
}
