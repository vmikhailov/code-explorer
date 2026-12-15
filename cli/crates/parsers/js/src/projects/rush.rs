//! Pure UAST Rush monorepo workspace manifest parser (`rush.json`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    NodeId, NodePayload, NodeRange, ProjectRefKind, SourceSlice, TextSpan, UastArena,
};
use serde_json::Value;

use super::package_json::JS_PREFERRED_PARSERS;
use super::strip_jsonc;

pub const ID: ParserId = ParserId("js.rush");

#[derive(Debug, Default, Clone, Copy)]
pub struct RushProjectParser;

impl ProjectParser for RushProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "js"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["rush.json"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("rush.json")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["common/temp", "node_modules", "dist", "lib"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        JS_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let cleaned = strip_jsonc(source);
        let Ok(val) = serde_json::from_str::<Value>(&cleaned) else {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        };

        let mut members = Vec::new();
        if let Some(projects) = val.get("projects").and_then(Value::as_array) {
            for item in projects {
                if let Some(folder) = item.get("projectFolder").and_then(Value::as_str)
                    && !folder.is_empty()
                {
                    let ps = arena.intern_str(folder.trim_start_matches("./"));
                    let alias = item
                        .get("packageName")
                        .and_then(Value::as_str)
                        .map(|n| arena.intern_str(n))
                        .unwrap_or(SourceSlice::EMPTY);
                    members.push(arena.alloc(
                        doc_span,
                        NodePayload::ProjectReference {
                            target_path: ps,
                            alias,
                            kind: ProjectRefKind::WorkspaceGlob,
                        },
                    ));
                }
            }
        }

        let mut props = Vec::new();
        if let Some(rv) = val.get("rushVersion").and_then(Value::as_str) {
            let k = arena.intern_str("rush_version");
            let v = arena.intern_str(rv);
            props.push(arena.alloc(
                line_span(0, 0, 0),
                NodePayload::BuildProperty { key: k, value: v },
            ));
        }

        let name_s = arena.intern_str("rush-workspace");
        let eco_s = arena.intern_str("js");
        let mem_range = arena.push_children(&members);
        let prop_range = arena.push_children(&props);
        let ws = arena.alloc(
            doc_span,
            NodePayload::WorkspaceDeclaration {
                name: name_s,
                ecosystem: eco_s,
                members: mem_range,
                dependencies: NodeRange::EMPTY,
                properties: prop_range,
            },
        );
        arena.set_parents(mem_range, ws);
        arena.set_parents(prop_range, ws);

        let children = arena.push_children(&[ws]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}
