//! Pure UAST Spring Boot SPI / AutoConfiguration descriptor parser (`.imports`, `.factories`).
//!
//! Parses:
//! - `META-INF/spring/org.springframework.boot.autoconfigure.AutoConfiguration.imports`
//!   (and other `*.imports` SPI lists: one FQN class name per line)
//! - `META-INF/spring.factories` (Java properties format with `\` line continuations and
//!   comma-separated implementation FQN lists)
//!
//! Emits canonical `ImportDeclaration` + `Annotation` (`spring:autoconfig` / `spring:factory`)
//! UAST nodes so Layer 4 links auto-configuration and SPI classes as active registrations.

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    is_test_file_path, line_span, subslice_offset,
};
use ce_uast::{
    LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan,
    UastArena,
};

pub const ID: ParserId = ParserId("spring_spi");

#[derive(Debug, Default, Clone, Copy)]
pub struct SpringSpiParser;

impl FileParser for SpringSpiParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["imports", "factories"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    #[inline]
    fn extraction_policy(&self, ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        if ctx.is_test() {
            ExtractionPolicy::NONE
        } else {
            ExtractionPolicy::SYMBOLS
        }
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        2
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        false
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let is_factories = ctx.file_path.to_ascii_lowercase().ends_with(".factories");
        let mut arena = UastArena::with_capacity((source.len() / 24).max(16));
        let mut top_kids = Vec::new();
        let total_lines = source.lines().count().max(1) as u32;

        if is_factories {
            parse_factories(source, &mut arena, &mut top_kids);
        } else {
            parse_imports(source, &mut arena, &mut top_kids);
        }

        let children = arena.push_children(&top_kids);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: total_lines.saturating_sub(1),
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn parse_imports(source: &str, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let mut line_start = 0usize;
    let mut line_idx = 0u32;
    for raw_line in source.split_inclusive('\n') {
        lower_import_line(source, raw_line, line_start, line_idx, arena, out);
        line_start += raw_line.len();
        line_idx += 1;
    }
    if line_start < source.len() {
        lower_import_line(source, &source[line_start..], line_start, line_idx, arena, out);
    }
}

fn lower_import_line(
    source: &str,
    raw_line: &str,
    _line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
    let no_comment = no_bom.split('#').next().unwrap_or(no_bom);
    let fqn = no_comment.trim();
    if !is_valid_fqn(fqn) {
        return;
    }
    let off = subslice_offset(source, fqn);
    let sp = line_span(off, off + fqn.len(), line_0based);
    let fqn_slice = SourceSlice::new(off, off + fqn.len());
    out.push(arena.alloc(
        sp,
        NodePayload::ImportDeclaration {
            source: fqn_slice,
            alias: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    ));
    let lit = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: fqn_slice,
        },
    );
    let args = arena.push_children(&[lit]);
    let ann_name = arena.intern_str("spring:autoconfig");
    out.push(arena.alloc(
        sp,
        NodePayload::Annotation {
            name: ann_name,
            arguments: args,
        },
    ));
}

fn parse_factories(source: &str, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let mut current_key: Option<String> = None;
    let mut line_idx = 0u32;

    for raw_line in source.lines() {
        let no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
        let trimmed = no_bom.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            line_idx += 1;
            continue;
        }

        let continues = trimmed.ends_with('\\');
        let clean = trimmed.trim_end_matches('\\').trim();

        let rhs = if let Some((lhs, right)) = clean.split_once('=') {
            let k = lhs.trim();
            if is_valid_fqn(k) {
                current_key = Some(k.to_owned());
            } else {
                current_key = None;
            }
            right
        } else {
            clean
        };

        if let Some(ref key_fqn) = current_key {
            for item in rhs.split(',') {
                let impl_fqn = item.trim();
                if !is_valid_fqn(impl_fqn) {
                    continue;
                }
                let off = subslice_offset(source, impl_fqn);
                let sp = line_span(off, off + impl_fqn.len(), line_idx);
                let impl_slice = SourceSlice::new(off, off + impl_fqn.len());
                out.push(arena.alloc(
                    sp,
                    NodePayload::ImportDeclaration {
                        source: impl_slice,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
                let key_slice = arena.intern_str(key_fqn);
                let key_lit = arena.alloc(
                    sp,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: key_slice,
                    },
                );
                let impl_lit = arena.alloc(
                    sp,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: impl_slice,
                    },
                );
                let args = arena.push_children(&[key_lit, impl_lit]);
                let ann_name = arena.intern_str("spring:factory");
                out.push(arena.alloc(
                    sp,
                    NodePayload::Annotation {
                        name: ann_name,
                        arguments: args,
                    },
                ));
            }
        }

        if !continues {
            current_key = None;
        }
        line_idx += 1;
    }
}

fn is_valid_fqn(s: &str) -> bool {
    if s.len() < 3 || !s.contains('.') {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_spring_autoconfiguration_imports() {
        let src = r#"
# Spring Boot 3 auto-configuration imports
com.acme.data.AuditorAutoConfiguration
com.acme.security.JwtAutoConfiguration # inline comment
"#;
        let ctx = ParseContext::new(
            "META-INF/spring/org.springframework.boot.autoconfigure.AutoConfiguration.imports",
            src,
        );
        let (arena, root) = SpringSpiParser.parse_to_uast(&ctx).expect("parse imports");
        let mut imports = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id)
                && let NodePayload::ImportDeclaration { source, .. } = &node.payload
            {
                imports.push(arena.slice_trimmed(*source, src).to_owned());
            }
            true
        });
        assert_eq!(
            imports,
            vec![
                "com.acme.data.AuditorAutoConfiguration",
                "com.acme.security.JwtAutoConfiguration"
            ]
        );
    }

    #[test]
    fn parses_spring_factories_with_multiline_continuations() {
        let src = r#"
org.springframework.boot.autoconfigure.EnableAutoConfiguration=\
  com.acme.FirstAutoConfig,\
  com.acme.SecondAutoConfig
com.acme.spi.RepoFactory=com.acme.impl.MongoRepoFactory
"#;
        let ctx = ParseContext::new("META-INF/spring.factories", src);
        let (arena, root) = SpringSpiParser.parse_to_uast(&ctx).expect("parse factories");
        let mut imports = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id)
                && let NodePayload::ImportDeclaration { source, .. } = &node.payload
            {
                imports.push(arena.slice_trimmed(*source, src).to_owned());
            }
            true
        });
        assert_eq!(
            imports,
            vec![
                "com.acme.FirstAutoConfig",
                "com.acme.SecondAutoConfig",
                "com.acme.impl.MongoRepoFactory"
            ]
        );
    }
}
