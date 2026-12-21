//! Pure UAST T4 Text Template parser (`.tt`, `.t4`, `.ttinclude`).
//!
//! Lowers T4 directives (`<#@ assembly ... #>`, `<#@ import ... #>`, `<#@ include ... #>`,
//! `<#@ output ... #>`, `<#@ parameter ... #>`) and splices embedded C# class-feature blocks
//! (`<#+ ... #>`) via `super::csharp::CSharpParser` and [`UastArena::splice_from_window`].

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span, subslice_offset,
};
use ce_uast::{
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan,
    TypeRefKind, UastArena,
};

use super::csharp;

pub const ID: ParserId = ParserId("t4");

#[derive(Debug, Default, Clone, Copy)]
pub struct T4Parser;

impl FileParser for T4Parser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["tt", "t4", "ttinclude"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        4
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        false
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 32).max(16));
        let mut top_kids = Vec::new();
        let total_lines = source.lines().count().max(1) as u32;

        // 1. Parse `<#@ ... #>` directives (including multi-line directives).
        let mut search = 0usize;
        while let Some(rel_start) = source[search..].find("<#@") {
            let abs_start = search + rel_start;
            let after_open = abs_start + 3;
            let Some(rel_end) = source[after_open..].find("#>") else {
                break;
            };
            let abs_end = after_open + rel_end + 2;
            let directive_body = source[after_open..after_open + rel_end].trim();
            let line_0based = source.as_bytes()[..abs_start]
                .iter()
                .filter(|&&b| b == b'\n')
                .count() as u32;
            let sp = line_span(abs_start, abs_end, line_0based);

            lower_t4_directive(source, directive_body, sp, line_0based, &mut arena, &mut top_kids);
            search = abs_end;
        }

        // 2. Splice all `<#+ ... #>` C# class-feature blocks into a single byte-preserving
        //    buffer so multi-block methods (`<#+ void F() { #> text <#+ if (x) { #> ... <#+ } #>`)
        //    parse as cohesive C# with exact 1:1 byte/line offsets.
        if let Some(combined_body) = build_combined_t4_class_feature_buffer(source) {
            const PREFIX: &str = "class __T4Host__ {\n";
            let mut wrapped = String::with_capacity(PREFIX.len() + combined_body.len() + 3);
            wrapped.push_str(PREFIX);
            wrapped.push_str(&combined_body);
            wrapped.push_str("\n}\n");

            if let Some(child_ctx) = ctx.child_embedded(&wrapped) {
                let parsed = if let Some(reg) = ctx.registry
                    && let Some(cs_parser) = reg.get_file_parser(csharp::ID)
                {
                    cs_parser.parse_to_uast(&child_ctx)
                } else {
                    csharp::CSharpParser.parse_to_uast(&child_ctx)
                };

                if let Ok((child_arena, child_root)) = parsed {
                    let max_wrapped = PREFIX.len() + combined_body.len();
                    if let Some(doc) = child_arena.get(child_root)
                        && let NodePayload::Document { children } = &doc.payload
                    {
                        for &cid in child_arena.children_of(*children) {
                            if let Some(tn) = child_arena.get(cid)
                                && let NodePayload::TypeDeclaration { members, .. } = &tn.payload
                            {
                                for &m in child_arena.children_of(*members) {
                                    let spliced = arena.splice_from_window(
                                        &child_arena,
                                        m,
                                        PREFIX.len(),
                                        max_wrapped,
                                        0,
                                        1,
                                        0,
                                    );
                                    top_kids.push(spliced);
                                }
                            }
                        }
                    }
                }
            }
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

fn build_combined_t4_class_feature_buffer(source: &str) -> Option<String> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut search = 0usize;
    while let Some(rel_start) = source[search..].find("<#+") {
        let block_start = search + rel_start + 3;
        let Some(rel_end) = source[block_start..].find("#>") else {
            break;
        };
        let block_end = block_start + rel_end;
        if source
            .get(block_start..block_end)
            .is_some_and(|s| !s.trim().is_empty())
        {
            ranges.push((block_start, block_end));
        }
        search = block_end + 2;
    }
    if ranges.is_empty() {
        return None;
    }
    let last_end = ranges.last().map(|&(_, e)| e)?;
    let mut buf: Vec<u8> = source.as_bytes()[..last_end]
        .iter()
        .map(|&b| if b == b'\n' || b == b'\r' { b } else { b' ' })
        .collect();
    for (s, e) in ranges {
        buf[s..e].copy_from_slice(&source.as_bytes()[s..e]);
    }
    String::from_utf8(buf).ok()
}

fn lower_t4_directive(
    source: &str,
    body: &str,
    sp: TextSpan,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let kw = body
        .split(|c: char| c.is_ascii_whitespace())
        .next()
        .unwrap_or("");
    if kw.eq_ignore_ascii_case("assembly") {
        if let Some(name) = extract_attr_ci(body, "name") {
            let off = subslice_offset(source, name);
            out.push(arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: SourceSlice::new(off, off + name.len()),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    } else if kw.eq_ignore_ascii_case("import") {
        if let Some(ns) = extract_attr_ci(body, "namespace") {
            let off = subslice_offset(source, ns);
            out.push(arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: SourceSlice::new(off, off + ns.len()),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    } else if kw.eq_ignore_ascii_case("include") {
        if let Some(file) = extract_attr_ci(body, "file") {
            let off = subslice_offset(source, file);
            out.push(arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: SourceSlice::new(off, off + file.len()),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    } else if kw.eq_ignore_ascii_case("output") {
        if let Some(ext) = extract_attr_ci(body, "extension") {
            let k = arena.intern_str("t4:output_extension");
            let off = subslice_offset(source, ext);
            out.push(arena.alloc(
                sp,
                NodePayload::BuildProperty {
                    key: k,
                    value: SourceSlice::new(off, off + ext.len()),
                },
            ));
        }
    } else if kw.eq_ignore_ascii_case("parameter")
        && let Some(name) = extract_attr_ci(body, "name")
    {
        let n_off = subslice_offset(source, name);
        let type_ref = extract_attr_ci(body, "type").map(|ty| {
            let t_off = subslice_offset(source, ty);
            arena.alloc(
                line_span(t_off, t_off + ty.len(), line_0based),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: SourceSlice::new(t_off, t_off + ty.len()),
                    type_args: NodeRange::EMPTY,
                },
            )
        });
        out.push(arena.alloc(
            sp,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Property,
                name: SourceSlice::new(n_off, n_off + name.len()),
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref,
                annotations: NodeRange::EMPTY,
                initializer: None,
            },
        ));
    }
}

fn extract_attr_ci<'a>(text: &'a str, attr: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let needle = attr.to_ascii_lowercase();
    let mut start = 0usize;
    while let Some(rel) = lower[start..].find(&needle) {
        let idx = start + rel;
        let before_ok = idx == 0
            || !text.as_bytes()[idx - 1].is_ascii_alphanumeric()
                && text.as_bytes()[idx - 1] != b'_';
        let after = idx + needle.len();
        if before_ok && let Some(rest) = text.get(after..) {
            let trimmed = rest.trim_start();
            if let Some(after_eq) = trimmed.strip_prefix('=') {
                let val_part = after_eq.trim_start();
                if let Some(quote) = val_part.chars().next().filter(|&c| c == '"' || c == '\'') {
                    let inner = &val_part[1..];
                    if let Some(end) = inner.find(quote) {
                        let val = inner[..end].trim();
                        if !val.is_empty() {
                            return Some(val);
                        }
                    }
                }
            }
        }
        start = after;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_t4_directives_and_class_feature_blocks() {
        let src = r#"
<#@ template language="C#" #>
<#@ assembly name="System.Core" #>
<#@ import namespace="System.Linq" #>
<#@ include file="SharedHelpers.ttinclude" #>
<#@ output extension=".cs" #>
<#@ parameter name="NamespaceName" type="System.String" #>
<#+
    public string FormatName(string input) {
        return input.Trim();
    }
#>
"#;
        let ctx = ParseContext::new("Models.tt", src);
        let (arena, root) = T4Parser.parse_to_uast(&ctx).expect("parse t4");
        let mut imports = Vec::new();
        let mut funcs = Vec::new();
        let mut members = Vec::new();
        let mut props = Vec::new();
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
                    NodePayload::BuildProperty { key, value } => {
                        props.push((
                            arena.slice_trimmed(*key, src).to_owned(),
                            arena.slice_trimmed(*value, src).to_owned(),
                        ));
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(imports, vec!["System.Core", "System.Linq", "SharedHelpers.ttinclude"]);
        assert_eq!(members, vec!["NamespaceName"]);
        assert_eq!(funcs, vec!["FormatName"]);
        assert_eq!(props, vec![("t4:output_extension".to_owned(), ".cs".to_owned())]);
    }

    #[test]
    fn splices_multi_block_t4_class_feature_method_without_syntax_errors() {
        let src = r#"
<#+
void GenerateHint(string hint, string useInstead = null)
{
#>
    /// <summary>
<#+ if (useInstead != null) { #>
    /// Deprecated: <#= useInstead #>
<#+ } else { #>
    /// Active: <#= hint #>
<#+ } #>
    /// </summary>
<#+
}
#>
"#;
        let ctx = ParseContext::new("Hints.tt", src);
        let (arena, _root) = T4Parser.parse_to_uast(&ctx).expect("parse multi-block t4");
        assert!(
            arena.syntax_errors.is_empty(),
            "multi-block T4 class-feature method must not emit syntax errors, got {:?}",
            arena.syntax_errors
        );
    }
}
