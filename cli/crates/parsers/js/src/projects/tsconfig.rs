//! Pure UAST `tsconfig.json` / `tsconfig.*.json` / `jsconfig.json` property-sheet parser (zero `std::fs`).

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    NodeId, NodePayload, NodeRange, ProjectRefKind, PropertySheetKind, SourceSlice, TextSpan,
    UastArena,
};
use serde_json::Value;

use super::package_json::JS_PREFERRED_PARSERS;
use super::strip_jsonc;

pub const ID: ParserId = ParserId("js.tsconfig");

#[derive(Debug, Default, Clone, Copy)]
pub struct TsconfigParser;

impl ProjectParser for TsconfigParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "js"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["tsconfig.json", "tsconfig.*.json", "jsconfig.json"]
    }

    fn is_aggregator_manifest(&self, _file_name: &str) -> bool {
        true
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "tsconfig.json"
            || low == "jsconfig.json"
            || (low.starts_with("tsconfig.") && low.ends_with(".json"))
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
        let val: Value = serde_json::from_str(&cleaned).unwrap_or(Value::Null);
        let Some(obj) = val.as_object() else {
            let doc = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(doc);
            return Ok((arena, doc));
        };

        let extends = obj
            .get("extends")
            .and_then(|v| {
                v.as_str()
                    .or_else(|| v.as_array().and_then(|a| a.first()).and_then(|x| x.as_str()))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| arena.intern_str(s))
            .unwrap_or(SourceSlice::EMPTY);

        let mut props = Vec::new();
        if let Some(opts) = obj.get("compilerOptions").and_then(|v| v.as_object()) {
            for key in [
                "target",
                "module",
                "moduleResolution",
                "baseUrl",
                "outDir",
                "rootDir",
                "jsx",
            ] {
                if let Some(s) = opts.get(key).and_then(|v| v.as_str()) {
                    let k = arena.intern_str(key);
                    let v = arena.intern_str(s.trim());
                    props.push(arena.alloc(
                        doc_span,
                        NodePayload::BuildProperty { key: k, value: v },
                    ));
                }
            }
            for key in ["strict", "composite", "declaration", "noEmit"] {
                if let Some(b) = opts.get(key).and_then(|v| v.as_bool()) {
                    let k = arena.intern_str(key);
                    let v = arena.intern_str(if b { "true" } else { "false" });
                    props.push(arena.alloc(
                        doc_span,
                        NodePayload::BuildProperty { key: k, value: v },
                    ));
                }
            }
            if let Some(paths) = opts.get("paths").and_then(|v| v.as_object()) {
                for (alias, targets) in paths {
                    if let Some(first_target) = targets
                        .as_array()
                        .and_then(|a| a.first())
                        .and_then(|v| v.as_str())
                    {
                        let k = arena.intern_str(&format!("path:{alias}"));
                        let v = arena.intern_str(first_target.trim());
                        props.push(arena.alloc(
                            doc_span,
                            NodePayload::BuildProperty { key: k, value: v },
                        ));
                    }
                }
            }
        }

        let eco = arena.intern_str("js");
        let prop_range = arena.push_children(&props);
        let sheet = arena.alloc(
            doc_span,
            NodePayload::PropertySheetDeclaration {
                ecosystem: eco,
                kind: PropertySheetKind::CompilerConfig,
                extends,
                dependencies: NodeRange::EMPTY,
                properties: prop_range,
            },
        );

        let mut top_kids = vec![sheet];

        if let Some(refs) = obj.get("references").and_then(|v| v.as_array()) {
            for item in refs {
                if let Some(p) = item
                    .get("path")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let tp = arena.intern_str(p);
                    top_kids.push(arena.alloc(
                        doc_span,
                        NodePayload::ProjectReference {
                            target_path: tp,
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::ProjectRef,
                        },
                    ));
                }
            }
        }

        let children = arena.push_children(&top_kids);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}
