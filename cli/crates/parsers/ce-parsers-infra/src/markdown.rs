//! Pure-Rust UAST parser for Markdown & Architecture Decision Records (`*.md`, `*.mdx`).
//!
//! Emits native [`ce_uast::UastArena`] trees (`NamespaceDeclaration` for headings/sections,
//! `ImportDeclaration` for relative file links `[text](path)`, `IdentifierExpression` for
//! backticked code symbol references) and graph `References` edges linking docs/ADRs to code.

use std::sync::LazyLock;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ExtractedEdge, ExtractedNode, LanguageParser, ParseContext, ParseResult,
    ParsedFile, UnresolvedRef,
};
use ce_uast::{
    IdentifierRole, NodeId, NodePayload, NodeRange, SourceSlice, TextSpan, UastArena,
};
use regex::Regex;
use rustc_hash::FxHashSet;

use crate::uast_util::LineIndex;

/// Pure-Rust UAST parser for Markdown documentation and ADR files.
#[derive(Debug, Default, Clone, Copy)]
pub struct MarkdownParser;

static MD_LINK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[[^\]]+\]\(([^)\s#]+)").expect("valid markdown link regex")
});

static INLINE_CODE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"`([A-Za-z_][A-Za-z0-9_.:/\-]{2,80})`").expect("valid inline code regex")
});

/// Returns true when a backticked token looks like a real code symbol or file path
/// (CamelCase, snake_case, qualified `Foo::bar` / `Foo.bar`, or `path/file.ext`),
/// filtering out plain English words and shell flags to keep the graph noise-free.
fn is_code_reference_token(tok: &str) -> bool {
    if tok.starts_with('-') || tok.starts_with("http://") || tok.starts_with("https://") {
        return false;
    }
    let has_upper = tok.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = tok.bytes().any(|b| b.is_ascii_lowercase());
    let is_camel = has_upper && has_lower && tok.bytes().next().is_some_and(|b| b.is_ascii_uppercase());
    let is_qualified = tok.contains("::") || tok.contains('.');
    let is_snake = tok.contains('_') && has_lower;
    let is_path = tok.contains('/');
    is_camel || is_qualified || is_snake || is_path
}

fn is_relative_doc_link(target: &str) -> bool {
    !target.is_empty()
        && !target.starts_with("http://")
        && !target.starts_with("https://")
        && !target.starts_with("mailto:")
        && !target.starts_with('#')
}

struct MdHeading {
    level: u8,
    text: String,
    line: u32,
    start: usize,
    end: usize,
}

struct MdMention {
    target: String,
    line: u32,
    start: usize,
    end: usize,
    is_link: bool,
}

fn scan_markdown(source: &str) -> (Vec<MdHeading>, Vec<MdMention>) {
    let mut headings = Vec::new();
    let mut mentions = Vec::new();
    let mut in_fenced_code = false;
    let mut offset = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line_no = (idx + 1) as u32;
        let trimmed = raw_line.trim();

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fenced_code = !in_fenced_code;
            offset += raw_line.len();
            continue;
        }
        if in_fenced_code {
            offset += raw_line.len();
            continue;
        }

        // Headings `# Title`
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes)
            && trimmed.as_bytes().get(hashes) == Some(&b' ')
        {
            let title = trimmed[hashes..].trim().trim_end_matches('#').trim();
            if !title.is_empty() {
                let rel_pos = raw_line.find(title).unwrap_or(0);
                headings.push(MdHeading {
                    level: hashes as u8,
                    text: title.to_owned(),
                    line: line_no,
                    start: offset + rel_pos,
                    end: offset + rel_pos + title.len(),
                });
            }
        }

        // Relative links `[label](path/to/file.rs)`
        for cap in MD_LINK_RE.captures_iter(raw_line) {
            if let Some(m) = cap.get(1) {
                let target = m.as_str().trim_start_matches("./");
                if is_relative_doc_link(target) {
                    mentions.push(MdMention {
                        target: target.to_owned(),
                        line: line_no,
                        start: offset + m.start(),
                        end: offset + m.end(),
                        is_link: true,
                    });
                }
            }
        }

        // Inline code symbol references `` `SymbolName` ``
        for cap in INLINE_CODE_RE.captures_iter(raw_line) {
            if let Some(m) = cap.get(1) {
                let tok = m.as_str();
                if is_code_reference_token(tok) {
                    mentions.push(MdMention {
                        target: tok.to_owned(),
                        line: line_no,
                        start: offset + m.start(),
                        end: offset + m.end(),
                        is_link: false,
                    });
                }
            }
        }

        offset += raw_line.len();
    }

    (headings, mentions)
}

fn build_markdown_uast(source: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let (headings, mentions) = scan_markdown(source);
    let mut arena = UastArena::with_capacity(headings.len() + mentions.len() + 8);
    let mut doc_children = Vec::with_capacity(headings.len() + mentions.len());

    for h in &headings {
        let span = TextSpan {
            start_byte: h.start as u32,
            end_byte: h.end as u32,
            start_line: h.line.saturating_sub(1),
            start_col: 0,
            end_line: h.line.saturating_sub(1),
            end_col: (h.end - h.start) as u32,
        };
        let name = SourceSlice::new(h.start, h.end);
        doc_children.push(arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                is_file_scoped: h.level == 1,
                children: NodeRange::EMPTY,
            },
        ));
    }

    for m in &mentions {
        let span = TextSpan {
            start_byte: m.start as u32,
            end_byte: m.end as u32,
            start_line: m.line.saturating_sub(1),
            start_col: 0,
            end_line: m.line.saturating_sub(1),
            end_col: (m.end - m.start) as u32,
        };
        let slice = SourceSlice::new(m.start, m.end);
        if m.is_link {
            doc_children.push(arena.alloc(
                span,
                NodePayload::ImportDeclaration {
                    source: slice,
                    alias: SourceSlice::EMPTY,
                    modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        } else {
            doc_children.push(arena.alloc(
                span,
                NodePayload::IdentifierExpression {
                    name: slice,
                    role: IdentifierRole::Symbol,
                },
            ));
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    (arena, root)
}

impl LanguageParser for MarkdownParser {
    #[inline]
    fn name(&self) -> &'static str {
        "markdown"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["md", "mdx"]
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> Option<(UastArena, NodeId)> {
        Some(build_markdown_uast(ctx.source))
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let file_id = ctx.file_id();
        let lower_path = ctx.file_path.replace('\\', "/").to_ascii_lowercase();
        let is_adr = lower_path.contains("/adr/")
            || lower_path.contains("/adrs/")
            || lower_path.contains("adr-")
            || lower_path.contains("/decisions/");

        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(
            extract_file_node(ctx, self.name())
                .with_prop("doc_kind", if is_adr { "adr" } else { "markdown" }),
        );

        let (headings, mentions) = scan_markdown(ctx.source);
        // Emit top-level headings (H1/H2) as Document nodes so docs are searchable by section
        for h in headings.iter().filter(|h| h.level <= 2) {
            let sec_id = format!("{file_id}:sec:{}:{}", h.level, h.line);
            pf.add_node(
                ExtractedNode::new(&sec_id, NodeKind::Document, &h.text)
                    .with_file_path(ctx.file_path)
                    .with_language("markdown")
                    .with_prop("heading_level", h.level)
                    .with_prop("start_line", h.line),
            );
            pf.add_edge(ExtractedEdge::new(&file_id, &sec_id, RelationshipKind::Contains));
        }

        let mut seen = FxHashSet::default();
        for m in mentions {
            if seen.insert(m.target.clone()) {
                pf.add_unresolved(
                    UnresolvedRef::new(&file_id, m.target, RelationshipKind::Documents)
                        .with_line(m.line),
                );
            }
        }

        Ok(pf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::SyntaxKind;

    #[test]
    fn markdown_adr_emits_uast_and_symbol_references() {
        let src = r#"# ADR-001: SQLite Graph Compaction

## Decision
We use `SqliteGraphWriter` and `extract_from_uast` in [writer.rs](crates/ce-indexing/src/writer.rs).
Avoid plain `words` or `--flag`.
"#;
        let ctx = ParseContext::new("docs/adr/001-compaction.md", src);
        let parser = MarkdownParser;

        let (arena, root) = parser.parse_to_uast(&ctx).expect("Markdown UAST");
        assert_eq!(arena.get(root).expect("root").syntax_kind(), SyntaxKind::Document);
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::NamespaceDeclaration { name, .. } if name.as_str(src).contains("ADR-001")
        )));
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::IdentifierExpression { name, .. } if name.as_str(src) == "SqliteGraphWriter"
        )));

        let pf = parser.parse(&ctx).expect("Markdown parse");
        assert!(pf.unresolved_refs.iter().any(|r| r.target_name == "SqliteGraphWriter"));
        assert!(pf.unresolved_refs.iter().any(|r| r.target_name == "extract_from_uast"));
        assert!(pf.unresolved_refs.iter().any(|r| r.target_name == "crates/ce-indexing/src/writer.rs"));
        assert!(!pf.unresolved_refs.iter().any(|r| r.target_name == "words"));
    }
}
