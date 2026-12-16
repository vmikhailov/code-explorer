//! Pure UAST Jsonnet configuration parser (`.jsonnet`, `.libsonnet`).
//!
//! Lowers:
//! - `import '...'`, `importstr '...'`, `importbin '...'` -> `ImportDeclaration`
//! - `local fn(args) = ...` / `name(args)::` / `name(args):` -> `FunctionDeclaration`
//! - `local name = ...` -> `VariableDeclaration`
//! - Top-level object fields (`field::` / `field:`) -> `MemberDeclaration`

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    line_span, subslice_offset,
};
use ce_uast::{
    FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("jsonnet");

#[derive(Debug, Default, Clone, Copy)]
pub struct JsonnetParser;

impl FileParser for JsonnetParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["jsonnet", "libsonnet"]
    }

    #[inline]
    fn extraction_policy(&self, _ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 24).max(16));
        let mut top_kids = Vec::new();
        let mut in_block_comment = false;

        let mut line_start = 0usize;
        let mut line_idx = 0u32;

        for raw_line in source.split_inclusive('\n') {
            process_jsonnet_line(
                source,
                raw_line,
                line_start,
                line_idx,
                &mut in_block_comment,
                &mut arena,
                &mut top_kids,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            process_jsonnet_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut in_block_comment,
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

fn process_jsonnet_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    in_block_comment: &mut bool,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
    let trimmed = no_bom.trim();
    if *in_block_comment {
        if trimmed.contains("*/") {
            *in_block_comment = false;
        }
        return;
    }
    if trimmed.starts_with("/*") {
        if !trimmed.contains("*/") {
            *in_block_comment = true;
        }
        return;
    }
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
        return;
    }
    let bom_len = raw_line.len() - no_bom.len();
    let abs_trim = line_start + bom_len + (no_bom.len() - no_bom.trim_start().len());
    let sp = line_span(abs_trim, abs_trim + trimmed.len(), line_0based);

    // 1. Extract `import '...'`, `importstr '...'`, `importbin '...'` anywhere on the line.
    for kw in ["importstr ", "importbin ", "import "] {
        let mut search = 0usize;
        while let Some(rel) = trimmed[search..].find(kw) {
            let idx = search + rel;
            let before_ok = idx == 0
                || !trimmed.as_bytes()[idx - 1].is_ascii_alphanumeric()
                    && trimmed.as_bytes()[idx - 1] != b'_';
            if before_ok
                && let Some(path) = extract_quoted_str(&trimmed[idx + kw.len()..])
            {
                let off = subslice_offset(source, path);
                out.push(arena.alloc(
                    sp,
                    NodePayload::ImportDeclaration {
                        source: SourceSlice::new(off, off + path.len()),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
            search = idx + kw.len();
        }
    }

    // 2. `local name(args) = ...` or `local name = ...`
    if let Some(rest) = trimmed.strip_prefix("local ") {
        let rest = rest.trim_start();
        let ident_end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        let name = &rest[..ident_end];
        if !name.is_empty() && name.as_bytes()[0].is_ascii_alphabetic() {
            let off = subslice_offset(source, name);
            let after = rest[ident_end..].trim_start();
            if after.starts_with('(') {
                out.push(arena.alloc(
                    sp,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: SourceSlice::new(off, off + name.len()),
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PRIVATE,
                        annotations: NodeRange::EMPTY,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                ));
            } else if after.starts_with('=') {
                out.push(arena.alloc(
                    sp,
                    NodePayload::VariableDeclaration {
                        name: SourceSlice::new(off, off + name.len()),
                        modifiers: SyntaxModifiers::PRIVATE,
                        is_global: false,
                        type_ref: None,
                        initializer: None,
                    },
                ));
            }
        }
        return;
    }

    // 3. Object method `name(args):` / `name(args)::` or field `name::` / `name:`
    let ident_end = trimmed
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(0);
    if ident_end >= 2 && trimmed.as_bytes()[0].is_ascii_alphabetic() {
        let name = &trimmed[..ident_end];
        let after = trimmed[ident_end..].trim_start();
        if after.starts_with('(')
            && let Some(close_p) = after.find(')')
            && after[close_p + 1..].trim_start().starts_with(':')
        {
            let off = subslice_offset(source, name);
            out.push(arena.alloc(
                sp,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Method,
                    name: SourceSlice::new(off, off + name.len()),
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: None,
                },
            ));
        } else if after.starts_with("::") || (after.starts_with(':') && !after.starts_with(":=")) {
            let off = subslice_offset(source, name);
            out.push(arena.alloc(
                sp,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Field,
                    name: SourceSlice::new(off, off + name.len()),
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    annotations: NodeRange::EMPTY,
                    initializer: None,
                },
            ));
        }
    }
}

fn extract_quoted_str(s: &str) -> Option<&str> {
    let trimmed = s.trim_start();
    let quote = trimmed.chars().next().filter(|&c| c == '\'' || c == '"')?;
    let inner = &trimmed[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    (!val.is_empty()).then_some(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jsonnet_imports_locals_and_methods() {
        let src = r#"
local k = import 'k.libsonnet';
local helper(name) = name + '-svc';
{
  deployment(app):: k.apps.v1.deployment.new(helper(app)),
  replicas: 3,
}
"#;
        let ctx = ParseContext::new("deploy/service.libsonnet", src);
        let (arena, root) = JsonnetParser.parse_to_uast(&ctx).expect("parse jsonnet");
        let mut imports = Vec::new();
        let mut funcs = Vec::new();
        let mut members = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id) {
                match &node.payload {
                    NodePayload::ImportDeclaration { source, .. } => {
                        imports.push(arena.slice_trimmed(*source, src).to_owned());
                    }
                    NodePayload::FunctionDeclaration { name, .. } => {
                        funcs.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::MemberDeclaration { name, .. } => {
                        members.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(imports, vec!["k.libsonnet"]);
        assert_eq!(funcs, vec!["helper", "deployment"]);
        assert_eq!(members, vec!["replicas"]);
    }
}
