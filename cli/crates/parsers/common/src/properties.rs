//! Pure UAST `.properties` / `.ini` / `.cfg` / `.conf` configuration parser
//! (`ce-parser-common`, zero `std::fs`).
//!
//! Lowers Java `.properties` (`key=value`, `key: value`, backslash continuations, `#`/`!` comments)
//! and INI/CFG sections (`[section]\nkey = value`, `;`/`#` comments) into canonical
//! `Document -> KeyValueExpression(key, LiteralExpression)` UAST nodes so `ce-indexing`
//! populates `config_kv` through the standard `FileParser` + `ExtractionPolicy` pipeline.

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    line_span, subslice_offset,
};
use ce_uast::{LiteralSyntaxKind, NodeId, NodePayload, SourceSlice, TextSpan, UastArena};

pub const ID: ParserId = ParserId("properties");

/// Pure-Rust UAST parser for Java `.properties`, `.ini`, `.cfg`, and generic `.conf` config files.
#[derive(Debug, Default, Clone, Copy)]
pub struct PropertiesParser;

impl FileParser for PropertiesParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["properties", "ini", "cfg", "conf"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn extraction_policy(&self, ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        if ctx.is_test() {
            return ExtractionPolicy::NONE;
        }
        let low = ctx.file_name.to_ascii_lowercase();
        // Skip pure linter/formatter/test-runner configs that never hold runtime endpoints/DBs.
        if matches!(
            low.as_str(),
            "pytest.ini" | "tox.ini" | "mypy.ini" | ".flake8" | "flake8.cfg" | "pylint.cfg"
        ) {
            return ExtractionPolicy::NONE;
        }
        ExtractionPolicy::CONFIG_KV_ONLY
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(16));
        let mut kids = Vec::new();
        let (body, _) = ce_parser_sdk::strip_utf8_bom(source);

        let is_properties = ctx
            .file_name()
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("properties"));

        let mut current_section = String::new();
        let mut lines = body.split_inclusive('\n').enumerate().peekable();

        while let Some((line_idx, raw_line)) = lines.next() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('#')
                || trimmed.starts_with('!')
                || (!is_properties && trimmed.starts_with(';'))
            {
                continue;
            }

            // INI section header: `[database]` or `[section "sub"]`
            if !is_properties
                && trimmed.starts_with('[')
                && let Some(close) = trimmed.find(']')
            {
                let sec = trimmed[1..close].trim().trim_matches('"').trim();
                current_section.clear();
                if !sec.is_empty() {
                    current_section.push_str(sec);
                }
                continue;
            }

            // Handle Java `.properties` trailing backslash line continuations.
            let mut owned_line: Option<String> = None;
            if is_properties && has_unescaped_trailing_backslash(trimmed) {
                let mut acc = trimmed[..trimmed.len() - 1].to_owned();
                for (_, next_raw) in lines.by_ref() {
                    let next_t = next_raw.trim_start();
                    let next_trimmed = next_t.trim_end_matches(['\r', '\n']);
                    if has_unescaped_trailing_backslash(next_trimmed) {
                        acc.push_str(&next_trimmed[..next_trimmed.len() - 1]);
                    } else {
                        acc.push_str(next_trimmed);
                        break;
                    }
                }
                owned_line = Some(acc);
            }

            let logical = owned_line.as_deref().unwrap_or(trimmed);
            let Some((raw_k, raw_v)) = split_kv(logical, is_properties) else {
                continue;
            };
            let key_str = raw_k.trim();
            if key_str.is_empty()
                || !key_str.bytes().all(|b| {
                    b.is_ascii_alphanumeric()
                        || matches!(b, b'_' | b'.' | b'-' | b'/' | b'[' | b']')
                })
            {
                continue;
            }
            let mut val_str = raw_v.trim();
            if !is_properties
                && !val_str.starts_with('"')
                && !val_str.starts_with('\'')
                && let Some(cidx) = val_str.find(" #").or_else(|| val_str.find(" ;"))
            {
                val_str = val_str[..cidx].trim_end();
            }
            if val_str.is_empty() {
                continue;
            }

            let line_u32 = line_idx as u32;
            let raw_off = subslice_offset(source, trimmed);
            let kv_span = line_span(raw_off, raw_off + trimmed.len(), line_u32);

            let key_slice = if !current_section.is_empty() {
                arena.intern_str(&format!("{current_section}.{key_str}"))
            } else if owned_line.is_none() {
                let k_off = subslice_offset(source, key_str);
                SourceSlice::new(k_off, k_off + key_str.len())
            } else {
                arena.intern_str(key_str)
            };

            let (val_slice, v_span) = if owned_line.is_none() {
                let v_off = subslice_offset(source, val_str);
                (
                    SourceSlice::new(v_off, v_off + val_str.len()),
                    line_span(v_off, v_off + val_str.len(), line_u32),
                )
            } else {
                (arena.intern_str(val_str), kv_span)
            };

            let val_node = arena.alloc(
                v_span,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: val_slice,
                },
            );
            kids.push(arena.alloc(
                kv_span,
                NodePayload::KeyValueExpression {
                    key: key_slice,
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

fn has_unescaped_trailing_backslash(s: &str) -> bool {
    let trailing = s.bytes().rev().take_while(|&b| b == b'\\').count();
    trailing % 2 == 1
}

/// Splits a `key=value` or `key: value` line while avoiding splitting inside `http://` / `jdbc:`.
fn split_kv(line: &str, allow_colon: bool) -> Option<(&str, &str)> {
    let eq_pos = line.find('=');
    let colon_pos = if allow_colon { line.find(':') } else { None };
    let sep = match (eq_pos, colon_pos) {
        (Some(e), Some(c)) => e.min(c),
        (Some(e), None) => e,
        (None, Some(c)) => c,
        (None, None) => return None,
    };
    Some((&line[..sep], &line[sep + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_java_properties_with_continuations_and_colon_urls() {
        let src = "\
# Spring config
! ignored bang comment
spring.datasource.url=jdbc:postgresql://localhost:5432/orders_db
spring.kafka.bootstrap-servers: kafka-1:9092,\\
  kafka-2:9092
";
        let ctx = ParseContext::new("src/main/resources/application.properties", src);
        let (arena, root) = PropertiesParser.parse_to_uast(&ctx).expect("parse");
        let mut pairs = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::KeyValueExpression { key, value: Some(vid) } = &n.payload
                && let Some(vn) = arena.get(*vid)
                && let NodePayload::LiteralExpression { value, .. } = &vn.payload
            {
                pairs.push((
                    arena.slice_trimmed(*key, src).to_owned(),
                    arena.slice_trimmed(*value, src).to_owned(),
                ));
            }
            true
        });
        assert_eq!(
            pairs,
            vec![
                (
                    "spring.datasource.url".to_owned(),
                    "jdbc:postgresql://localhost:5432/orders_db".to_owned()
                ),
                (
                    "spring.kafka.bootstrap-servers".to_owned(),
                    "kafka-1:9092,kafka-2:9092".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn parses_ini_sections_and_strips_inline_comments() {
        let src = "\
; Alembic config
[alembic]
sqlalchemy.url = postgresql://user:pass@db.internal:5432/app # primary db
[redis]
host = redis.internal ; cache host
";
        let ctx = ParseContext::new("alembic.ini", src);
        let (arena, root) = PropertiesParser.parse_to_uast(&ctx).expect("parse");
        let mut pairs = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::KeyValueExpression { key, value: Some(vid) } = &n.payload
                && let Some(vn) = arena.get(*vid)
                && let NodePayload::LiteralExpression { value, .. } = &vn.payload
            {
                pairs.push((
                    arena.slice_trimmed(*key, src).to_owned(),
                    arena.slice_trimmed(*value, src).to_owned(),
                ));
            }
            true
        });
        assert_eq!(
            pairs,
            vec![
                (
                    "alembic.sqlalchemy.url".to_owned(),
                    "postgresql://user:pass@db.internal:5432/app".to_owned()
                ),
                ("redis.host".to_owned(), "redis.internal".to_owned()),
            ]
        );
    }
}
