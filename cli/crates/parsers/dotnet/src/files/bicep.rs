//! Pure UAST Azure Bicep parser (`*.bicep`, `*.bicepparam`).

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, first_child_of_kind_id,
    is_test_file_path, parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

pub const ID: ParserId = ParserId("bicep");

static BICEP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_bicep::LANGUAGE.into());

define_node_kinds! {
    struct BicepKinds {
        resource_declaration => "resource_declaration",
        module_declaration => "module_declaration",
        parameter_declaration => "parameter_declaration",
        variable_declaration => "variable_declaration",
        output_declaration => "output_declaration",
        type_declaration => "type_declaration",
        user_defined_function => "user_defined_function",
        using_statement => "using_statement",
        identifier => "identifier",
        string => "string",
        object_property => "object_property",
    }
}

static BICEP_KINDS: LazyLock<BicepKinds> =
    LazyLock::new(|| BicepKinds::from_language(&BICEP_LANGUAGE));

#[derive(Debug, Default, Clone, Copy)]
pub struct BicepParser;

impl FileParser for BicepParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["bicep", "bicepparam"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn should_skip_content(&self, source: &str) -> bool {
        is_bicep_syntax_dump(source)
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let tree = parse_tree(&BICEP_LANGUAGE, ctx.source, "bicep")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 32).max(32));
        let root = convert_root(&mut arena, tree.root_node());
        Ok((arena, root))
    }
}

fn convert_root(arena: &mut UastArena, root: Node<'_>) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_node(arena, c));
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

fn convert_node(arena: &mut UastArena, node: Node<'_>) -> NodeId {
    let k = &*BICEP_KINDS;
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.using_statement {
        let target = first_child_of_kind_id(node, k.string)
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

    if nid == k.resource_declaration || nid == k.module_declaration {
        let name = first_child_of_kind_id(node, k.identifier)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let type_lit = first_child_of_kind_id(node, k.string).map(|s| {
            arena.alloc(
                ts_node_span(s),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: ts_node_slice(s),
                    type_args: NodeRange::EMPTY,
                },
            )
        });
        let ann_label = arena.intern_str(if nid == k.resource_declaration {
            "bicep:resource"
        } else {
            "bicep:module"
        });
        let ann_args = if let Some(t) = type_lit {
            arena.push_children(&[t])
        } else {
            NodeRange::EMPTY
        };
        let ann = arena.alloc(
            span,
            NodePayload::Annotation {
                name: ann_label,
                arguments: ann_args,
            },
        );
        let annotations = arena.push_children(&[ann]);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_node(arena, c));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let members = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                base_types: NodeRange::EMPTY,
                members,
            },
        );
    }

    if nid == k.parameter_declaration || nid == k.variable_declaration || nid == k.output_declaration
    {
        let name = first_child_of_kind_id(node, k.identifier)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let kind = if nid == k.output_declaration {
            MemberSyntaxKind::Property
        } else {
            MemberSyntaxKind::Field
        };
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: None,
                initializer: None,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.type_declaration {
        let name = first_child_of_kind_id(node, k.identifier)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::TypeAlias,
                name,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.user_defined_function {
        let name = first_child_of_kind_id(node, k.identifier)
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

    if nid == k.object_property {
        let key = first_child_of_kind_id(node, k.identifier)
            .or_else(|| first_child_of_kind_id(node, k.string))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut val = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    val = Some(convert_node(arena, c));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value: val });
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

    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_node(arena, c));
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

/// Detects compiler syntax-tree dump baseline files (e.g. `//@[000:52708) ProgramSyntax`)
/// which interleave intentional invalid-syntax fragments with AST tree annotations.
fn is_bicep_syntax_dump(source: &str) -> bool {
    let bytes = source.as_bytes();
    if bytes.iter().take(4096).filter(|&&b| b == 0).count() >= 2 {
        return true;
    }
    source
        .lines()
        .take(40)
        .filter(|line| line.trim_start().starts_with("//@["))
        .count()
        >= 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_bicep_syntax_tree_dump_baselines() {
        let dump = concat!(
            "//@[000:52708) ProgramSyntax\n",
            "//@[000:00002) ├─Token(NewLine) |\\r\\n|\n",
            "bad\n",
            "//@[000:00003) ├─SkippedTriviaSyntax\n",
        );
        assert!(BicepParser.should_skip_content(dump));
        assert!(!BicepParser.should_skip_content(
            "param location string = 'eastus'\nresource stg 'Microsoft.Storage/storageAccounts@2023-01-01' = {\n  name: 'mystg'\n  location: location\n}\n"
        ));
    }
}
