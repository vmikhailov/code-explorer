//! Pure UAST GraphQL parser (`.graphql`, `.gql`, `.graphqls`).
//!
//! Lowers schema types (`type`, `interface`, `input`, `union`, `enum`, `scalar`),
//! `Query`/`Mutation`/`Subscription` root operations, `implements` clauses, fields,
//! executable operations (`query`/`mutation`/`subscription`), and `fragment` definitions
//! into canonical `UastArena` nodes.

use std::borrow::Cow;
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
        inline_fragment => "inline_fragment",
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

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::CONTRACT_SPEC
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let masked = mask_template_interpolations(ctx.source);
        let tree = parse_tree(&GRAPHQL_LANGUAGE, &masked, "graphql")?;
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
        if node.has_error()
            && first_child_of_kind_id(node, k.name).is_none()
            && first_child_of_kind_id(node, k.selection_set).is_none()
        {
            return;
        }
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
        collect_selection_set_fields(arena, sel_set, src, root_type, &mut calls);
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

const MAX_SELECTION_DEPTH: usize = 64;

fn collect_selection_set_fields(
    arena: &mut UastArena,
    sel_set: Node<'_>,
    src: &str,
    root_type: &str,
    calls: &mut Vec<NodeId>,
) {
    collect_selection_set_fields_inner(arena, sel_set, src, root_type, calls, 0);
}

fn collect_selection_set_fields_inner(
    arena: &mut UastArena,
    sel_set: Node<'_>,
    src: &str,
    root_type: &str,
    calls: &mut Vec<NodeId>,
    depth: usize,
) {
    if depth >= MAX_SELECTION_DEPTH {
        return;
    }
    let k = &*GRAPHQL_KINDS;
    let mut cursor = sel_set.walk();
    for sel in sel_set.named_children(&mut cursor) {
        if !is_kind(sel, k.selection) {
            continue;
        }
        if let Some(field) = first_child_of_kind_id(sel, k.field)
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
        } else if let Some(inl) = first_child_of_kind_id(sel, k.inline_fragment)
            && let Some(sub_sel) = first_child_of_kind_id(inl, k.selection_set)
        {
            let sub_root = first_child_of_kind_id(inl, k.type_condition)
                .and_then(|tc| first_child_of_kind_id(tc, k.named_type))
                .and_then(|nt| first_child_of_kind_id(nt, k.name))
                .map(|n| node_text_trimmed(n, src))
                .filter(|s| !s.is_empty())
                .unwrap_or(root_type);
            collect_selection_set_fields_inner(arena, sub_sel, src, sub_root, calls, depth + 1);
        }
    }
}

/// Masks JS/TS `${...}` template interpolations outside comments and string literals
/// with byte-for-byte spaces (preserving `\n` and `\r`) so tree-sitter-graphql sees
/// valid offsets into the original source without inventing phantom operations.
fn mask_template_interpolations(src: &str) -> Cow<'_, str> {
    if !src.contains("${") {
        return Cow::Borrowed(src);
    }
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = bytes.to_vec();
    let mut i = 0usize;
    while i < len {
        match bytes[i] {
            b'#' => {
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' => {
                if i + 2 < len && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
                    i += 3;
                    while i < len {
                        if bytes[i] == b'\\' && i + 1 < len {
                            i += 2;
                        } else if i + 2 < len
                            && bytes[i] == b'"'
                            && bytes[i + 1] == b'"'
                            && bytes[i + 2] == b'"'
                        {
                            i += 3;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                } else {
                    i += 1;
                    while i < len {
                        if bytes[i] == b'\\' && i + 1 < len {
                            i += 2;
                        } else if bytes[i] == b'"' || bytes[i] == b'\n' {
                            i += 1;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                }
            }
            b'$' if i + 1 < len && bytes[i + 1] == b'{' => {
                let start = i;
                i += 2;
                let mut depth = 1usize;
                while i < len && depth > 0 {
                    match bytes[i] {
                        b'{' => {
                            depth += 1;
                            i += 1;
                        }
                        b'}' => {
                            depth -= 1;
                            i += 1;
                        }
                        b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                            i += 2;
                            while i < len && bytes[i] != b'\n' {
                                i += 1;
                            }
                        }
                        b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                            i += 2;
                            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                                i += 1;
                            }
                            i = (i + 2).min(len);
                        }
                        b'"' | b'\'' | b'`' => {
                            let q = bytes[i];
                            i += 1;
                            while i < len {
                                if bytes[i] == b'\\' && i + 1 < len {
                                    i += 2;
                                } else if bytes[i] == q {
                                    i += 1;
                                    break;
                                } else {
                                    i += 1;
                                }
                            }
                        }
                        _ => i += 1,
                    }
                }
                if depth == 0 {
                    for b in &mut out[start..i] {
                        if *b != b'\n' && *b != b'\r' {
                            *b = b' ';
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    Cow::Owned(String::from_utf8(out).unwrap_or_else(|_| src.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_interpolation_is_masked_without_bogus_operation() {
        let doc = concat!(
            "query GetWorkspaceDashboard($id: ID!) {\n",
            "    primaryWorkspace: workspace(id: $id) { id }\n",
            "    ... on Query { currentUser { id } }\n",
            "}\n",
            "${WORKSPACE_FIELDS_FRAGMENT}\n",
            "extend type Subscription { workspaceUpdated(id: ID!): Workspace! }\n",
        );
        let ctx = ParseContext::new("dashboard.graphql", doc);
        let (arena, _) = GraphqlParser.parse_to_uast(&ctx).expect("parse graphql");
        let ops: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name,
                    ..
                } => Some(name.as_trimmed(doc)),
                _ => None,
            })
            .collect();
        assert_eq!(ops, vec!["GetWorkspaceDashboard"]);
        let fields: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(method.as_trimmed(doc)),
                _ => None,
            })
            .collect();
        assert!(fields.contains(&"workspace"), "got {fields:?}");
        assert!(fields.contains(&"currentUser"), "got {fields:?}");
    }
}
