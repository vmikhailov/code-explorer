//! Pure UAST TOML parser (`ce-parser-common`).

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
};
use ce_uast::{
    CollectionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("toml");

#[derive(Debug, Default, Clone, Copy)]
pub struct TomlParser;

impl FileParser for TomlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["toml"]
    }

    #[inline]
    fn extraction_policy(&self, ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        if !ctx.is_test() && crate::is_app_config_file(ctx) {
            ExtractionPolicy::CONFIG_KV_ONLY
        } else {
            ExtractionPolicy::NONE
        }
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let mut arena = UastArena::with_capacity((ctx.source.len() / 32).max(16));
        let mut kids = Vec::new();
        if let Ok(val) = ctx.source.parse::<toml::Value>() {
            kids.push(lower_toml_value(&mut arena, &val));
        }
        let children = arena.push_children(&kids);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: ctx.source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: ctx.source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn lower_toml_value(arena: &mut UastArena, val: &toml::Value) -> NodeId {
    match val {
        toml::Value::String(s) => {
            let slice = arena.intern_str(s);
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: slice,
                },
            )
        }
        toml::Value::Integer(n) => {
            let s = arena.intern_str(&n.to_string());
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Integer,
                    value: s,
                },
            )
        }
        toml::Value::Float(f) => {
            let s = arena.intern_str(&f.to_string());
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Float,
                    value: s,
                },
            )
        }
        toml::Value::Boolean(b) => {
            let s = arena.intern_str(if *b { "true" } else { "false" });
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Boolean,
                    value: s,
                },
            )
        }
        toml::Value::Datetime(dt) => {
            let s = arena.intern_str(&dt.to_string());
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: s,
                },
            )
        }
        toml::Value::Array(arr) => {
            let mut elems = Vec::with_capacity(arr.len());
            for item in arr {
                elems.push(lower_toml_value(arena, item));
            }
            let elements = arena.push_children(&elems);
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::CollectionExpression {
                    kind: CollectionSyntaxKind::Array,
                    elements,
                },
            )
        }
        toml::Value::Table(tbl) => {
            let mut entries = Vec::with_capacity(tbl.len());
            for (k, v) in tbl {
                let k_slice = arena.intern_str(k);
                let v_id = lower_toml_value(arena, v);
                entries.push(arena.alloc(
                    TextSpan::EMPTY,
                    NodePayload::KeyValueExpression {
                        key: k_slice,
                        value: Some(v_id),
                    },
                ));
            }
            let elements = arena.push_children(&entries);
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::CollectionExpression {
                    kind: CollectionSyntaxKind::Object,
                    elements,
                },
            )
        }
    }
}
