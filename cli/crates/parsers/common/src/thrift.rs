//! Pure UAST Apache Thrift IDL parser (`.thrift`) powered by `arborium-thrift`.
//!
//! Lowers `include` directives (`ImportDeclaration`), `service` contracts + RPC methods
//! (`TypeDeclaration` + `FunctionDeclaration`), and `struct`/`union`/`enum`/`exception`/`typedef`
//! definitions into canonical `UastArena` nodes.

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, first_child_of_kind_id,
    node_text_trimmed, parse_tree, subslice_offset, ts_node_slice, ts_node_span,
};
use ce_uast::{
    FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

pub const ID: ParserId = ParserId("thrift");

static THRIFT_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| arborium_thrift::language().into());

define_node_kinds! {
    struct ThriftKinds {
        enum_definition => "enum_definition",
        exception_definition => "exception_definition",
        field => "field",
        function_definition => "function_definition",
        identifier => "identifier",
        include_statement => "include_statement",
        service_definition => "service_definition",
        string => "string",
        struct_definition => "struct_definition",
        typedef_definition => "typedef_definition",
        union_definition => "union_definition",
    }
}

static THRIFT_KINDS: LazyLock<ThriftKinds> =
    LazyLock::new(|| ThriftKinds::from_language(&THRIFT_LANGUAGE));

/// Pure UAST Apache Thrift IDL parser (`.thrift`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ThriftParser;

impl FileParser for ThriftParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["thrift"]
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
        let tree = parse_tree(&THRIFT_LANGUAGE, ctx.source, "thrift")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));

        let mut children = Vec::new();
        visit_thrift(&mut arena, tree.root_node(), ctx.source, &mut children);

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

fn visit_thrift(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let k = &*THRIFT_KINDS;
    let kid = node.kind_id();

    if kid == k.include_statement {
        if let Some(s) = first_child_of_kind_id(node, k.string) {
            let unquoted = node_text_trimmed(s, src).trim_matches(['"', '\'']);
            if !unquoted.is_empty() {
                let off = subslice_offset(src, unquoted);
                out.push(arena.alloc(
                    ts_node_span(node),
                    NodePayload::ImportDeclaration {
                        source: SourceSlice::new(off, off + unquoted.len()),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
        }
        return;
    }

    if kid == k.service_definition {
        if let Some(name_node) = first_child_of_kind_id(node, k.identifier)
            && !node_text_trimmed(name_node, src).is_empty()
        {
            let span = ts_node_span(node);
            let mut methods = Vec::new();
            collect_service_functions(arena, node, src, &mut methods);

            let tag = arena.intern_str("thrift:service");
            let ann = arena.alloc(
                span,
                NodePayload::Annotation {
                    name: tag,
                    arguments: NodeRange::EMPTY,
                },
            );
            let annotations = arena.push_children(&[ann]);
            let members = arena.push_children(&methods);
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
            out.push(svc_id);
        }
        return;
    }

    if kid == k.struct_definition
        || kid == k.union_definition
        || kid == k.enum_definition
        || kid == k.exception_definition
        || kid == k.typedef_definition
    {
        if let Some(name_node) = first_child_of_kind_id(node, k.identifier)
            && !node_text_trimmed(name_node, src).is_empty()
        {
            let span = ts_node_span(node);
            let (kind, tag_str) = if kid == k.enum_definition {
                (TypeSyntaxKind::Enum, "thrift:enum")
            } else if kid == k.union_definition {
                (TypeSyntaxKind::Union, "thrift:union")
            } else if kid == k.exception_definition {
                (TypeSyntaxKind::Class, "thrift:exception")
            } else if kid == k.typedef_definition {
                (TypeSyntaxKind::TypeAlias, "thrift:typedef")
            } else {
                (TypeSyntaxKind::Struct, "thrift:struct")
            };

            let mut field_ids = Vec::new();
            collect_fields(arena, node, src, &mut field_ids);

            let tag = arena.intern_str(tag_str);
            let ann = arena.alloc(
                span,
                NodePayload::Annotation {
                    name: tag,
                    arguments: NodeRange::EMPTY,
                },
            );
            let annotations = arena.push_children(&[ann]);
            let members = arena.push_children(&field_ids);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind,
                    name: ts_node_slice(name_node),
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members,
                },
            );
            arena.set_parents(annotations, tid);
            arena.set_parents(members, tid);
            out.push(tid);
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        visit_thrift(arena, child, src, out);
    }
}

fn collect_service_functions(
    arena: &mut UastArena,
    node: Node<'_>,
    src: &str,
    out: &mut Vec<NodeId>,
) {
    let k = &*THRIFT_KINDS;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind_id() == k.function_definition {
            if let Some(name_node) = first_child_of_kind_id(child, k.identifier)
                && !node_text_trimmed(name_node, src).is_empty()
            {
                let span = ts_node_span(child);
                let tag = arena.intern_str("thrift:rpc");
                let ann = arena.alloc(
                    span,
                    NodePayload::Annotation {
                        name: tag,
                        arguments: NodeRange::EMPTY,
                    },
                );
                let annotations = arena.push_children(&[ann]);
                let fid = arena.alloc(
                    span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Method,
                        name: ts_node_slice(name_node),
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                );
                arena.set_parents(annotations, fid);
                out.push(fid);
            }
        } else {
            collect_service_functions(arena, child, src, out);
        }
    }
}

fn collect_fields(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let k = &*THRIFT_KINDS;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind_id() == k.field {
            if let Some(name_node) = first_child_of_kind_id(child, k.identifier)
                && !node_text_trimmed(name_node, src).is_empty()
            {
                out.push(arena.alloc(
                    ts_node_span(child),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name: ts_node_slice(name_node),
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: None,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            }
        } else if child.kind_id() != k.identifier {
            collect_fields(arena, child, src, out);
        }
    }
}
