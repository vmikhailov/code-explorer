//! Pure UAST JSON / JSONC parser (`ce-parser-common`).

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
};
use ce_uast::{
    CollectionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("json");

#[derive(Debug, Default, Clone, Copy)]
pub struct JsonParser;

impl FileParser for JsonParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["json", "jsonc", "json5", "webmanifest"]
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
        let cleaned = strip_jsonc_comments(ctx.source);
        let mut kids = Vec::new();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&cleaned) {
            kids.push(lower_json_value(&mut arena, &val));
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

fn lower_json_value(arena: &mut UastArena, val: &serde_json::Value) -> NodeId {
    match val {
        serde_json::Value::Null => {
            let s = arena.intern_str("null");
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Null,
                    value: s,
                },
            )
        }
        serde_json::Value::Bool(b) => {
            let s = arena.intern_str(if *b { "true" } else { "false" });
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::Boolean,
                    value: s,
                },
            )
        }
        serde_json::Value::Number(n) => {
            let raw = n.to_string();
            let kind = if raw.contains('.') || raw.contains('e') || raw.contains('E') {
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
        serde_json::Value::String(s) => {
            let slice = arena.intern_str(s);
            arena.alloc(
                TextSpan::EMPTY,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: slice,
                },
            )
        }
        serde_json::Value::Array(arr) => {
            let mut elems = Vec::with_capacity(arr.len());
            for item in arr {
                elems.push(lower_json_value(arena, item));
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
        serde_json::Value::Object(map) => {
            let mut entries = Vec::with_capacity(map.len());
            for (k, v) in map {
                let k_slice = arena.intern_str(k);
                let v_id = lower_json_value(arena, v);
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

/// Strips `//` and `/* ... */` comments outside string literals for JSONC support.
fn strip_jsonc_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut in_str = false;
    let mut escape = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            out.push(b as char);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let ch = src[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
