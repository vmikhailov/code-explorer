//! Pure UAST Helm / Go named template library parser (`.tpl`, e.g. `_helpers.tpl`).
//!
//! Lowers `{{- define "chart.fullname" -}}` blocks into `FunctionDeclaration` (`helm:define`)
//! and `include "..."` / `template "..."` invocations into `CallExpression` nodes.

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    line_span, subslice_offset,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, IdentifierRole, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};

use crate::uast_util::make_tag_ann;

pub const ID: ParserId = ParserId("helm_tpl");

#[derive(Debug, Default, Clone, Copy)]
pub struct HelmTemplateParser;

impl FileParser for HelmTemplateParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["tpl"]
    }

    #[inline]
    fn extraction_policy(&self, _ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 24).max(16));
        let mut top_kids = Vec::new();

        let mut line_start = 0usize;
        let mut line_idx = 0u32;

        for raw_line in source.split_inclusive('\n') {
            process_tpl_line(source, raw_line, line_start, line_idx, &mut arena, &mut top_kids);
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            process_tpl_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut top_kids,
            );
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

fn process_tpl_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let mut search = 0usize;
    while let Some(open_rel) = raw_line[search..].find("{{") {
        let open = search + open_rel;
        let after_open = open + 2;
        let Some(close_rel) = raw_line[after_open..].find("}}") else {
            break;
        };
        let inner = raw_line[after_open..after_open + close_rel]
            .trim_start_matches('-')
            .trim_end_matches('-')
            .trim();
        let abs_start = line_start + open;
        let abs_end = line_start + after_open + close_rel + 2;
        let sp = line_span(abs_start, abs_end, line_0based);

        if let Some(rest) = inner.strip_prefix("define ")
            && let Some(tpl_name) = extract_quoted_str(rest)
        {
            let off = subslice_offset(source, tpl_name);
            let ann = make_tag_ann(arena, sp, "helm:define", &[tpl_name]);
            let anns = arena.push_children(&[ann]);
            out.push(arena.alloc(
                sp,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name: SourceSlice::new(off, off + tpl_name.len()),
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: anns,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: None,
                },
            ));
        } else {
            for kw in ["include ", "template "] {
                let mut kpos = 0usize;
                while let Some(krel) = inner[kpos..].find(kw) {
                    let after_kw = &inner[kpos + krel + kw.len()..];
                    if let Some(target) = extract_quoted_str(after_kw) {
                        let off = subslice_offset(source, target);
                        let target_slice = SourceSlice::new(off, off + target.len());
                        let callee = arena.alloc(
                            line_span(off, off + target.len(), line_0based),
                            NodePayload::IdentifierExpression {
                                name: target_slice,
                                role: IdentifierRole::Symbol,
                            },
                        );
                        out.push(arena.alloc(
                            sp,
                            NodePayload::CallExpression {
                                kind: CallSyntaxKind::Function,
                                semantics: CallValueSemantics::None,
                                callee: Some(callee),
                                receiver: SourceSlice::EMPTY,
                                method: target_slice,
                                arguments: NodeRange::EMPTY,
                            },
                        ));
                    }
                    kpos += krel + kw.len();
                }
            }
        }

        search = after_open + close_rel + 2;
    }
}

fn extract_quoted_str(s: &str) -> Option<&str> {
    let trimmed = s.trim_start();
    let quote = trimmed.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &trimmed[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    (!val.is_empty()).then_some(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_helm_define_and_include_templates() {
        let src = r#"
{{- define "mychart.fullname" -}}
{{- $name := include "mychart.name" . -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "mychart.labels" -}}
{{ template "mychart.selectorLabels" . }}
{{- end -}}
"#;
        let ctx = ParseContext::new("charts/app/templates/_helpers.tpl", src);
        let (arena, root) = HelmTemplateParser.parse_to_uast(&ctx).expect("parse tpl");
        let mut defines = Vec::new();
        let mut calls = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id) {
                match &node.payload {
                    NodePayload::FunctionDeclaration { name, .. } => {
                        defines.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::CallExpression { method, .. } => {
                        calls.push(arena.slice_trimmed(*method, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(defines, vec!["mychart.fullname", "mychart.labels"]);
        assert_eq!(calls, vec!["mychart.name", "mychart.selectorLabels"]);
    }
}
