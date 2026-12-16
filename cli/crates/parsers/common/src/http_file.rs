//! Pure UAST HTTP request file parser (`.http`, `.rest`).
//!
//! Lowers VS Code REST Client / JetBrains HTTP Client / Visual Studio `.http` files:
//! - `@var = value` -> `VariableDeclaration` (with `{{var}}` interpolation into request URLs)
//! - `GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS <url>` -> `FunctionDeclaration` with
//!   `Annotation("http_file:request", [method, resolved_url])`.

use std::collections::HashMap;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, line_span, subslice_offset};
use ce_uast::{
    FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("http_file");

const HTTP_VERBS: &[&str] = &[
    "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct HttpFileParser;

impl FileParser for HttpFileParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["http", "rest"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 32).max(16));
        let mut top_kids = Vec::new();
        let mut vars: HashMap<String, String> = HashMap::new();
        let mut current_section: Option<String> = None;

        let mut line_start = 0usize;
        let mut line_idx = 0u32;

        for raw_line in source.split_inclusive('\n') {
            process_http_line(
                source,
                raw_line,
                line_start,
                line_idx,
                &mut arena,
                &mut vars,
                &mut current_section,
                &mut top_kids,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            process_http_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut vars,
                &mut current_section,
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

#[allow(clippy::too_many_arguments)]
fn process_http_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    vars: &mut HashMap<String, String>,
    current_section: &mut Option<String>,
    out: &mut Vec<NodeId>,
) {
    let no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
    let trimmed = no_bom.trim();
    if trimmed.is_empty() {
        return;
    }
    let bom_len = raw_line.len() - no_bom.len();
    let abs_trim = line_start + bom_len + (no_bom.len() - no_bom.trim_start().len());
    let sp = line_span(abs_trim, abs_trim + trimmed.len(), line_0based);

    if let Some(rest) = trimmed.strip_prefix("###") {
        let title = rest.trim();
        *current_section = (!title.is_empty()).then(|| title.to_owned());
        return;
    }
    if trimmed.starts_with('#') || trimmed.starts_with("//") {
        return;
    }

    if let Some(rest) = trimmed.strip_prefix('@')
        && let Some((k, v)) = rest.split_once('=')
    {
        let key = k.trim();
        let val = v.trim();
        if !key.is_empty() {
            vars.insert(key.to_owned(), val.to_owned());
            let off = subslice_offset(source, key);
            let init_node = (!val.is_empty()).then(|| {
                let voff = subslice_offset(source, val);
                arena.alloc(
                    line_span(voff, voff + val.len(), line_0based),
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: SourceSlice::new(voff, voff + val.len()),
                    },
                )
            });
            out.push(arena.alloc(
                sp,
                NodePayload::VariableDeclaration {
                    name: SourceSlice::new(off, off + key.len()),
                    modifiers: SyntaxModifiers::CONST,
                    is_global: false,
                    type_ref: None,
                    initializer: init_node,
                },
            ));
        }
        return;
    }

    let mut parts = trimmed.split_whitespace();
    let Some(verb) = parts.next() else {
        return;
    };
    let Some(raw_url) = parts.next() else {
        return;
    };
    if !HTTP_VERBS.contains(&verb) {
        return;
    }

    let resolved_url = interpolate_vars(raw_url, vars);
    let req_name = current_section
        .take()
        .unwrap_or_else(|| format!("{verb} {resolved_url}"));
    let name_slice = arena.intern_str(&req_name);
    let method_slice = arena.intern_str(verb);
    let url_slice = arena.intern_str(&resolved_url);

    let m_lit = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: method_slice,
        },
    );
    let u_lit = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: url_slice,
        },
    );
    let args = arena.push_children(&[m_lit, u_lit]);
    let ann_name = arena.intern_str("http_file:request");
    let ann = arena.alloc(
        sp,
        NodePayload::Annotation {
            name: ann_name,
            arguments: args,
        },
    );
    let anns = arena.push_children(&[ann]);
    out.push(arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: name_slice,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: anns,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: None,
        },
    ));
}

fn interpolate_vars(raw: &str, vars: &HashMap<String, String>) -> String {
    let mut result = raw.to_owned();
    for (k, v) in vars {
        let pat = format!("{{{{{k}}}}}");
        if result.contains(&pat) {
            result = result.replace(&pat, v);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_http_file_variables_and_interpolated_requests() {
        let src = r#"
@Web_HostAddress = https://localhost:5001

### Get weather forecast
GET {{Web_HostAddress}}/api/weather
Accept: application/json

###
POST {{Web_HostAddress}}/api/orders HTTP/1.1
"#;
        let ctx = ParseContext::new("Web.http", src);
        let (arena, root) = HttpFileParser.parse_to_uast(&ctx).expect("parse http");
        let mut reqs = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id)
                && let NodePayload::Annotation { name, arguments } = &node.payload
                && arena.slice_trimmed(*name, src) == "http_file:request"
            {
                let args: Vec<String> = arena
                    .children_of(*arguments)
                    .iter()
                    .filter_map(|&aid| {
                        let an = arena.get(aid)?;
                        let NodePayload::LiteralExpression { value, .. } = &an.payload else {
                            return None;
                        };
                        Some(arena.slice_trimmed(*value, src).to_owned())
                    })
                    .collect();
                reqs.push(args);
            }
            true
        });
        assert_eq!(
            reqs,
            vec![
                vec!["GET".to_owned(), "https://localhost:5001/api/weather".to_owned()],
                vec!["POST".to_owned(), "https://localhost:5001/api/orders".to_owned()],
            ]
        );
    }
}
