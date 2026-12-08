//! Pure UAST YAML parser (`ce-parser-common`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    CollectionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("yaml");

#[derive(Debug, Default, Clone, Copy)]
pub struct YamlParser;

impl FileParser for YamlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["yml", "yaml"]
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let mut arena = UastArena::with_capacity((ctx.source.len() / 32).max(16));
        let mut kids = Vec::new();
        if let Ok(val) = serde_yaml::from_str::<serde_yaml::Value>(ctx.source) {
            kids.push(lower_yaml_value(&mut arena, &val));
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

fn lower_yaml_value(arena: &mut UastArena, val: &serde_yaml::Value) -> NodeId {
    match val {
        serde_yaml::Value::Null => {
            let s = arena.intern_str("null");
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Null,
                    value: s,
                },
            )
        }
        serde_yaml::Value::Bool(b) => {
            let s = arena.intern_str(if *b { "true" } else { "false" });
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Boolean,
                    value: s,
                },
            )
        }
        serde_yaml::Value::Number(n) => {
            let raw = n.to_string();
            let kind = if raw.contains('.') {
                LiteralSyntaxKind::Float
            } else {
                LiteralSyntaxKind::Integer
            };
            let s = arena.intern_str(&raw);
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression { kind, value: s },
            )
        }
        serde_yaml::Value::String(s) => {
            let slice = arena.intern_str(s);
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: slice,
                },
            )
        }
        serde_yaml::Value::Sequence(seq) => {
            let mut elems = Vec::with_capacity(seq.len());
            for item in seq {
                elems.push(lower_yaml_value(arena, item));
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
        serde_yaml::Value::Mapping(map) => {
            let mut entries = Vec::with_capacity(map.len());
            for (k, v) in map {
                let k_str = k.as_str().unwrap_or("");
                let k_slice = arena.intern_str(k_str);
                let v_id = lower_yaml_value(arena, v);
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
        serde_yaml::Value::Tagged(t) => lower_yaml_value(arena, &t.value),
    }
}
