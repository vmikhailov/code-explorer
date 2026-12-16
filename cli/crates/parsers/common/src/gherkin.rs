//! Pure UAST Gherkin / BDD feature specification parser (`.feature`).
//!
//! Lowers `Feature:` (`TypeDeclaration`), `Background:` / `Scenario:` / `Scenario Outline:`
//! (`FunctionDeclaration`), `@tags` (`Annotation`), and `Given`/`When`/`Then`/`And`/`But`
//! steps (`LiteralExpression`). Always marks `.feature` files as test files (`is_test_file = true`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, line_span, subslice_offset};
use ce_uast::{
    FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("gherkin");

#[derive(Debug, Default, Clone, Copy)]
pub struct GherkinParser;

impl FileParser for GherkinParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["feature"]
    }

    #[inline]
    fn is_test_file(&self, _rel_path: &str) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 32).max(16));
        let mut top_kids = Vec::new();

        let mut feature_name: Option<(SourceSlice, TextSpan, Vec<NodeId>)> = None;
        let mut scenarios: Vec<NodeId> = Vec::new();
        let mut pending_tags: Vec<NodeId> = Vec::new();

        let mut line_start = 0usize;
        let mut line_idx = 0u32;

        for raw_line in source.split_inclusive('\n') {
            process_gherkin_line(
                source,
                raw_line,
                line_start,
                line_idx,
                &mut arena,
                &mut feature_name,
                &mut scenarios,
                &mut pending_tags,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            process_gherkin_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut feature_name,
                &mut scenarios,
                &mut pending_tags,
            );
        }

        if let Some((fname, fspan, ftags)) = feature_name {
            let anns = arena.push_children(&ftags);
            let members = arena.push_children(&scenarios);
            top_kids.push(arena.alloc(
                fspan,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Class,
                    name: fname,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: anns,
                    base_types: NodeRange::EMPTY,
                    members,
                },
            ));
        } else {
            top_kids.extend(scenarios);
        }

        let children = arena.push_children(&top_kids);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: line_idx.saturating_sub(1),
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

#[allow(clippy::too_many_arguments)]
fn process_gherkin_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    feature: &mut Option<(SourceSlice, TextSpan, Vec<NodeId>)>,
    scenarios: &mut Vec<NodeId>,
    pending_tags: &mut Vec<NodeId>,
) {
    let no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
    let trimmed = no_bom.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return;
    }
    let bom_len = raw_line.len() - no_bom.len();
    let abs_trim = line_start + bom_len + (no_bom.len() - no_bom.trim_start().len());
    let sp = line_span(abs_trim, abs_trim + trimmed.len(), line_0based);

    if trimmed.starts_with('@') {
        for tok in trimmed.split_whitespace() {
            if let Some(tag) = tok.strip_prefix('@')
                && !tag.is_empty()
            {
                let off = subslice_offset(source, tag);
                pending_tags.push(arena.alloc(
                    line_span(off, off + tag.len(), line_0based),
                    NodePayload::Annotation {
                        name: SourceSlice::new(off, off + tag.len()),
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
        }
        return;
    }

    if let Some(rest) = strip_prefix_ci(trimmed, "Feature:") {
        let name = rest.trim();
        let name_slice = if name.is_empty() {
            arena.intern_str("Feature")
        } else {
            let off = subslice_offset(source, name);
            SourceSlice::new(off, off + name.len())
        };
        let mut tags = std::mem::take(pending_tags);
        let marker = arena.intern_str("gherkin:feature");
        tags.push(arena.alloc(
            sp,
            NodePayload::Annotation {
                name: marker,
                arguments: NodeRange::EMPTY,
            },
        ));
        *feature = Some((name_slice, sp, tags));
        return;
    }

    let scenario_rest = strip_prefix_ci(trimmed, "Scenario Outline:")
        .or_else(|| strip_prefix_ci(trimmed, "Scenario Template:"))
        .or_else(|| strip_prefix_ci(trimmed, "Scenario:"))
        .or_else(|| strip_prefix_ci(trimmed, "Background:"))
        .or_else(|| strip_prefix_ci(trimmed, "Example:"));
    if let Some(rest) = scenario_rest {
        let name = rest.trim();
        let name_slice = if name.is_empty() {
            arena.intern_str("Scenario")
        } else {
            let off = subslice_offset(source, name);
            SourceSlice::new(off, off + name.len())
        };
        let mut tags = std::mem::take(pending_tags);
        let marker = arena.intern_str("gherkin:scenario");
        tags.push(arena.alloc(
            sp,
            NodePayload::Annotation {
                name: marker,
                arguments: NodeRange::EMPTY,
            },
        ));
        let anns = arena.push_children(&tags);
        scenarios.push(arena.alloc(
            sp,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Method,
                name: name_slice,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: anns,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        ));
        return;
    }

    // Any non-tag non-header line clears stray pending tags only if it is a Rule/Examples block.
    if strip_prefix_ci(trimmed, "Rule:").is_some() || strip_prefix_ci(trimmed, "Examples:").is_some() {
        pending_tags.clear();
    } else if matches!(
        trimmed.split_whitespace().next().unwrap_or(""),
        "Given" | "When" | "Then" | "And" | "But" | "*"
    ) {
        let lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: SourceSlice::new(abs_trim, abs_trim + trimmed.len()),
            },
        );
        let _ = lit;
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gherkin_feature_scenarios_and_tags() {
        let src = r#"
@smoke @billing
Feature: Invoice Creation
  @critical
  Scenario: Create invoice for active customer
    Given an active customer
    When an invoice is requested
    Then the invoice is persisted

  Scenario Outline: Validate currency codes
    Given currency <code_iso>
    Then validation succeeds
"#;
        let ctx = ParseContext::new("specs/Invoice.feature", src);
        assert!(GherkinParser.is_test_file("specs/Invoice.feature"));
        let (arena, root) = GherkinParser.parse_to_uast(&ctx).expect("parse feature");
        let mut features = Vec::new();
        let mut scenarios = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id) {
                match &node.payload {
                    NodePayload::TypeDeclaration { name, .. } => {
                        features.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::FunctionDeclaration { name, .. } => {
                        scenarios.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(features, vec!["Invoice Creation"]);
        assert_eq!(
            scenarios,
            vec![
                "Create invoice for active customer",
                "Validate currency codes"
            ]
        );
    }
}
