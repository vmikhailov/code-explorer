//! Pure UAST Protobuf (proto2 / proto3) parser (`.proto`).
//!
//! Lowers `package` declarations (`NamespaceDeclaration`), `import` statements
//! (`ImportDeclaration`), gRPC `service` + `rpc` definitions (`TypeDeclaration` +
//! `FunctionDeclaration`), `message` types (including nested messages/enums and fields),
//! and `enum` definitions into canonical `UastArena` nodes.

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, first_child_of_kind_id,
    is_kind, node_text_trimmed, parse_tree, subslice_offset, ts_node_slice, ts_node_span,
};
use ce_uast::{
    FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxModifiers, TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

pub const ID: ParserId = ParserId("proto");

static PROTO_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_proto::LANGUAGE.into());

define_node_kinds! {
    struct ProtoKinds {
        package => "package",
        full_ident => "full_ident",
        import => "import",
        service => "service",
        message => "message",
        enum_def => "enum",
        string => "string",
        service_name => "service_name",
        rpc => "rpc",
        rpc_name => "rpc_name",
        message_or_enum_type => "message_or_enum_type",
        message_name => "message_name",
        message_body => "message_body",
        field => "field",
        map_field => "map_field",
        oneof => "oneof",
        oneof_field => "oneof_field",
        identifier => "identifier",
        ty => "type",
        enum_name => "enum_name",
        enum_body => "enum_body",
        enum_field => "enum_field",
    }
}

static PROTO_KINDS: LazyLock<ProtoKinds> =
    LazyLock::new(|| ProtoKinds::from_language(&PROTO_LANGUAGE));

/// Pure UAST Protobuf parser (`.proto`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ProtoParser;

impl FileParser for ProtoParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["proto"]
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
        let tree = parse_tree(&PROTO_LANGUAGE, ctx.source, "proto")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));

        let root = tree.root_node();
        let mut children = Vec::new();
        let k = &*PROTO_KINDS;

        let mut cursor = root.walk();
        for child in root.named_children(&mut cursor) {
            let kid = child.kind_id();
            if kid == k.package {
                if let Some(ident) = first_child_of_kind_id(child, k.full_ident) {
                    let pkg_text = node_text_trimmed(ident, ctx.source);
                    if !pkg_text.is_empty() {
                        children.push(arena.alloc(
                            ts_node_span(child),
                            NodePayload::NamespaceDeclaration {
                                name: ts_node_slice(ident),
                                modifiers: SyntaxModifiers::NONE,
                                is_file_scoped: true,
                                children: NodeRange::EMPTY,
                            },
                        ));
                    }
                }
            } else if kid == k.import {
                if let Some(id) = lower_import(&mut arena, child, ctx.source) {
                    children.push(id);
                }
            } else if kid == k.service {
                if let Some(id) = lower_service(&mut arena, child, ctx.source) {
                    children.push(id);
                }
            } else if kid == k.message {
                if let Some(id) = lower_message(&mut arena, child, ctx.source) {
                    children.push(id);
                }
            } else if kid == k.enum_def
                && let Some(id) = lower_enum(&mut arena, child, ctx.source)
            {
                children.push(id);
            }
        }

        let range = arena.push_children(&children);
        let doc = arena.alloc(ts_node_span(root), NodePayload::Document { children: range });
        arena.set_parents(range, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn lower_import(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let str_node = first_child_of_kind_id(node, PROTO_KINDS.string)?;
    let unquoted = node_text_trimmed(str_node, src).trim_matches(['"', '\'']);
    if unquoted.is_empty() {
        return None;
    }
    let off = subslice_offset(src, unquoted);
    Some(arena.alloc(
        ts_node_span(node),
        NodePayload::ImportDeclaration {
            source: SourceSlice::new(off, off + unquoted.len()),
            alias: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    ))
}

fn lower_service(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*PROTO_KINDS;
    let name_node = first_child_of_kind_id(node, k.service_name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let span = ts_node_span(node);
    let tag = arena.intern_str("proto:service");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);

    let mut rpc_ids = Vec::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if is_kind(child, k.rpc)
            && let Some(rpc_id) = lower_rpc(arena, child, src)
        {
            rpc_ids.push(rpc_id);
        }
    }
    let members = arena.push_children(&rpc_ids);
    let svc_id = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Interface,
            name: ts_node_slice(name_node),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types: NodeRange::EMPTY,
            members,
        },
    );
    arena.set_parents(annotations, svc_id);
    arena.set_parents(members, svc_id);
    Some(svc_id)
}

fn lower_rpc(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*PROTO_KINDS;
    let name_node = first_child_of_kind_id(node, k.rpc_name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let span = ts_node_span(node);

    let mut type_nodes = Vec::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if is_kind(child, k.message_or_enum_type) && !node_text_trimmed(child, src).is_empty() {
            type_nodes.push(child);
        }
    }

    let mut params = Vec::new();
    if let Some(&req_node) = type_nodes.first() {
        let req_ref = arena.alloc(
            ts_node_span(req_node),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(req_node),
                type_args: NodeRange::EMPTY,
            },
        );
        let req_name = arena.intern_str("request");
        let p = arena.alloc(
            ts_node_span(req_node),
            NodePayload::ParameterDeclaration {
                name: req_name,
                modifiers: SyntaxModifiers::NONE,
                passing_mode: ParameterPassingMode::Value,
                type_ref: Some(req_ref),
                default_value: None,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        );
        arena.set_parent(req_ref, p);
        params.push(p);
    }

    let return_type = type_nodes.get(1).map(|&resp_node| {
        arena.alloc(
            ts_node_span(resp_node),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ts_node_slice(resp_node),
                type_args: NodeRange::EMPTY,
            },
        )
    });

    let tag = arena.intern_str("proto:rpc");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let parameters = arena.push_children(&params);

    let fn_id = arena.alloc(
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
    arena.set_parents(annotations, fn_id);
    arena.set_parents(parameters, fn_id);
    if let Some(rt) = return_type {
        arena.set_parent(rt, fn_id);
    }
    Some(fn_id)
}

fn lower_message(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*PROTO_KINDS;
    let name_node = first_child_of_kind_id(node, k.message_name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let span = ts_node_span(node);
    let tag = arena.intern_str("proto:message");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);

    let mut member_ids = Vec::new();
    if let Some(body) = first_child_of_kind_id(node, k.message_body) {
        let mut cursor = body.walk();
        for child in body.named_children(&mut cursor) {
            let cid = child.kind_id();
            if cid == k.field || cid == k.map_field {
                if let Some(fid) = lower_field(arena, child, src) {
                    member_ids.push(fid);
                }
            } else if cid == k.oneof {
                let mut oc = child.walk();
                for sub in child.named_children(&mut oc) {
                    if is_kind(sub, k.oneof_field)
                        && let Some(fid) = lower_field(arena, sub, src)
                    {
                        member_ids.push(fid);
                    }
                }
            } else if cid == k.message {
                if let Some(mid) = lower_message(arena, child, src) {
                    member_ids.push(mid);
                }
            } else if cid == k.enum_def
                && let Some(eid) = lower_enum(arena, child, src)
            {
                member_ids.push(eid);
            }
        }
    }

    let members = arena.push_children(&member_ids);
    let msg_id = arena.alloc(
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
    arena.set_parents(annotations, msg_id);
    arena.set_parents(members, msg_id);
    Some(msg_id)
}

fn lower_field(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*PROTO_KINDS;
    let ident = first_child_of_kind_id(node, k.identifier)?;
    if node_text_trimmed(ident, src).is_empty() {
        return None;
    }
    let type_ref = first_child_of_kind_id(node, k.ty)
        .filter(|&t| !node_text_trimmed(t, src).is_empty())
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
    let mem_id = arena.alloc(
        ts_node_span(node),
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::Field,
            name: ts_node_slice(ident),
            modifiers: SyntaxModifiers::PUBLIC,
            type_ref,
            initializer: None,
            annotations: NodeRange::EMPTY,
        },
    );
    if let Some(tr) = type_ref {
        arena.set_parent(tr, mem_id);
    }
    Some(mem_id)
}

fn lower_enum(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*PROTO_KINDS;
    let name_node = first_child_of_kind_id(node, k.enum_name)?;
    if node_text_trimmed(name_node, src).is_empty() {
        return None;
    }
    let mut member_ids = Vec::new();
    if let Some(body) = first_child_of_kind_id(node, k.enum_body) {
        let mut cursor = body.walk();
        for child in body.named_children(&mut cursor) {
            if is_kind(child, k.enum_field)
                && let Some(ident) = first_child_of_kind_id(child, k.identifier)
                && !node_text_trimmed(ident, src).is_empty()
            {
                member_ids.push(arena.alloc(
                    ts_node_span(child),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::EnumMember,
                        name: ts_node_slice(ident),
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
    let enum_id = arena.alloc(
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
    arena.set_parents(members, enum_id);
    Some(enum_id)
}
