//! Pure UAST `.env` / dotenv configuration parser (`ce-parser-common`, zero `std::fs`).
//!
//! Lowers `KEY=VALUE` pairs (handling optional `export ` prefix, `#` comments, and
//! single/double-quoted values) into `Document -> KeyValueExpression(key, LiteralExpression)`
//! so `ce-indexing` populates `config_kv` for cross-file constant/topic/database folding.

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    line_span, subslice_offset,
};
use ce_uast::{LiteralSyntaxKind, NodeId, NodePayload, SourceSlice, TextSpan, UastArena};

pub const ID: ParserId = ParserId("dotenv");

#[derive(Debug, Default, Clone, Copy)]
pub struct DotEnvParser;

impl FileParser for DotEnvParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["env"]
    }

    #[inline]
    fn extraction_policy(&self, ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        if ctx.is_test() {
            ExtractionPolicy::NONE
        } else {
            ExtractionPolicy::CONFIG_KV_ONLY
        }
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        let fb = fname.as_bytes();
        fname.eq_ignore_ascii_case(".env")
            || (fb.len() > 5 && fb[..5].eq_ignore_ascii_case(b".env."))
            || (fb.len() >= 4 && fb[fb.len() - 4..].eq_ignore_ascii_case(b".env"))
            || (fb.len() >= 12 && fb[fb.len() - 12..].eq_ignore_ascii_case(b".env.example"))
            || (fb.len() >= 11 && fb[fb.len() - 11..].eq_ignore_ascii_case(b".env.sample"))
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(16));
        let mut kids = Vec::new();
        let (body, _) = ce_parser_sdk::strip_utf8_bom(source);

        for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let entry = trimmed.strip_prefix("export ").map(str::trim_start).unwrap_or(trimmed);
            let Some((raw_k, raw_v)) = entry.split_once('=') else {
                continue;
            };
            let key_str = raw_k.trim();
            if key_str.is_empty()
                || !key_str
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-')
            {
                continue;
            }
            let mut val_str = raw_v.trim();
            // Strip inline `# comment` for unquoted values.
            if !val_str.starts_with('"')
                && !val_str.starts_with('\'')
                && let Some(comment_idx) = val_str.find(" #")
            {
                val_str = val_str[..comment_idx].trim_end();
            }
            if val_str.is_empty() {
                continue;
            }

            let line_u32 = line_idx as u32;
            let k_off = subslice_offset(source, key_str);
            let v_off = subslice_offset(source, val_str);
            let kv_span = line_span(k_off, v_off + val_str.len(), line_u32);
            let v_span = line_span(v_off, v_off + val_str.len(), line_u32);

            let val_node = arena.alloc(
                v_span,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: SourceSlice::new(v_off, v_off + val_str.len()),
                },
            );
            kids.push(arena.alloc(
                kv_span,
                NodePayload::KeyValueExpression {
                    key: SourceSlice::new(k_off, k_off + key_str.len()),
                    value: Some(val_node),
                },
            ));
        }

        let children = arena.push_children(&kids);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}
