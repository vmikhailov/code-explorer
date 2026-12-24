//! Pure UAST Single-File Component (SFC) composite parser for Vue (`.vue`), Svelte (`.svelte`),
//! and Astro (`.astro`).
//!
//! Lowers template PascalCase component tags into [`NodePayload::UiElement`] nodes and delegates
//! `<script>` blocks (Vue/Svelte) or `--- ... ---` frontmatter (Astro) to the TypeScript/JS
//! `FileParser` via `ctx.registry` (falling back to `super::typescript::TypeScriptParser`) and
//! splices child subtrees into the parent `UastArena` via [`UastArena::splice_from_window`].

use ce_parser_sdk::{
    FileParser, MAX_EMBED_DEPTH, ParseContext, ParseResult, ParserId, is_generic_test_dir,
};
use ce_uast::{NodeId, NodePayload, NodeRange, SourceSlice, TextSpan, UastArena};

use super::typescript;

/// Strongly-typed parser ID for Vue / Svelte / Astro Single-File Components.
pub const ID: ParserId = ParserId("sfc");

/// Pure, stateless SFC composite `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SfcParser;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SfcKind {
    Vue,
    Svelte,
    Astro,
}

impl SfcKind {
    fn from_path(path: &str) -> Self {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".svelte") {
            Self::Svelte
        } else if lower.ends_with(".astro") {
            Self::Astro
        } else {
            Self::Vue
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ScriptSpan {
    start: usize,
    end: usize,
    is_ts: bool,
    is_tsx: bool,
}

#[derive(Debug, Clone, Copy)]
struct TemplateComponentRef {
    start: usize,
    end: usize,
    line_0based: u32,
}

impl FileParser for SfcParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["vue", "svelte", "astro"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_generic_test_dir(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        1
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let sfc_kind = SfcKind::from_path(ctx.file_path);
        let spans = extract_script_spans(source, sfc_kind);
        let template_refs = extract_template_components(source, &spans);

        let mut arena = UastArena::with_capacity((source.len() / 24).max(32) + template_refs.len());
        let mut doc_children = Vec::new();

        // Splice each embedded `<script>` / Astro frontmatter block via ctx.registry + splice_from_window.
        if ctx.embed_depth < MAX_EMBED_DEPTH {
            for sp in &spans {
                let Some(block_src) = source.get(sp.start..sp.end) else {
                    continue;
                };
                if block_src.trim().is_empty() {
                    continue;
                }
                let parsed = parse_script_block(ctx, &ctx.file_path, block_src, sp.is_ts, sp.is_tsx);
                let parsed = match parsed {
                    Ok((arena, root))
                        if sp.is_ts && !sp.is_tsx && !arena.syntax_errors.is_empty() =>
                    {
                        match parse_script_block(ctx, &ctx.file_path, block_src, true, true) {
                            Ok((tsx_arena, tsx_root))
                                if tsx_arena.syntax_errors.len() < arena.syntax_errors.len() =>
                            {
                                Ok((tsx_arena, tsx_root))
                            }
                            _ => Ok((arena, root)),
                        }
                    }
                    other => other,
                };

                if let Ok((child_arena, child_root)) = parsed {
                    let line_base = source.as_bytes()[..sp.start]
                        .iter()
                        .filter(|&&b| b == b'\n')
                        .count() as u32;
                    if let Some(doc) = child_arena.get(child_root)
                        && let NodePayload::Document { children } = &doc.payload
                    {
                        for &cid in child_arena.children_of(*children) {
                            let spliced = arena.splice_from_window(
                                &child_arena,
                                cid,
                                0,
                                block_src.len(),
                                sp.start,
                                0,
                                line_base,
                            );
                            doc_children.push(spliced);
                        }
                    }
                }
            }
        }

        // Emit UiElement UAST nodes for template component usages with exact byte spans into ctx.source.
        for tref in &template_refs {
            let span = TextSpan {
                start_byte: tref.start as u32,
                end_byte: tref.end as u32,
                start_line: tref.line_0based,
                start_col: 0,
                end_line: tref.line_0based,
                end_col: (tref.end - tref.start) as u32,
            };
            let ui_id = arena.alloc(
                span,
                NodePayload::UiElement {
                    tag_name: SourceSlice::new(tref.start, tref.end),
                    attributes: NodeRange::EMPTY,
                    children: NodeRange::EMPTY,
                },
            );
            doc_children.push(ui_id);
        }

        let range = arena.push_children(&doc_children);
        let total_lines = source.bytes().filter(|&b| b == b'\n').count() as u32;
        let root = arena.alloc(
            TextSpan {
                start_byte: 0,
                end_byte: source.len() as u32,
                start_line: 0,
                start_col: 0,
                end_line: total_lines,
                end_col: 0,
            },
            NodePayload::Document { children: range },
        );
        arena.set_parents(range, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn extract_script_spans(source: &str, kind: SfcKind) -> Vec<ScriptSpan> {
    let mut spans = Vec::new();
    match kind {
        SfcKind::Astro => {
            let (no_bom, bom_len) = ce_parser_sdk::strip_utf8_bom(source);
            let trimmed_start = bom_len + (no_bom.len() - no_bom.trim_start().len());
            let rest = &source[trimmed_start..];
            if let Some(after_open) = rest.strip_prefix("---") {
                let first_nl = after_open.find('\n').map(|i| i + 1).unwrap_or(0);
                let body_start = trimmed_start + 3 + first_nl;
                let mut pos = body_start;
                for line in source[body_start..].split_inclusive('\n') {
                    if line.trim() == "---" {
                        spans.push(ScriptSpan {
                            start: body_start,
                            end: pos,
                            is_ts: true,
                            is_tsx: false,
                        });
                        break;
                    }
                    pos += line.len();
                }
            }
        }
        SfcKind::Vue | SfcKind::Svelte => {
            let bytes = source.as_bytes();
            let len = bytes.len();
            let mut i = 0;
            while i < len {
                if bytes[i..].starts_with(b"<!--") {
                    if let Some(end_c) = find_bytes(&bytes[i + 4..], b"-->") {
                        i = i + 4 + end_c + 3;
                        continue;
                    }
                    break;
                }
                if bytes[i] == b'<'
                    && i + 7 <= len
                    && bytes[i + 1..i + 7].eq_ignore_ascii_case(b"script")
                    && (i + 7 == len
                        || matches!(
                            bytes[i + 7],
                            b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/'
                        ))
                    && let Some(open_end_rel) = find_tag_close_gt(&bytes[i..])
                {
                    let open_tag = &source[i..i + open_end_rel + 1];
                    let body_start = i + open_end_rel + 1;
                    if open_tag.ends_with("/>") {
                        i = body_start;
                        continue;
                    }
                    let lower_tag = open_tag.to_ascii_lowercase();
                    let is_tsx = lower_tag.contains("tsx") || lower_tag.contains("jsx");
                    let is_ts = is_tsx
                        || lower_tag.contains("lang=\"ts\"")
                        || lower_tag.contains("lang='ts'")
                        || lower_tag.contains("typescript");
                    if let Some(close_rel) = find_bytes_ascii_ci(&bytes[body_start..], b"</script>")
                    {
                        let body_end = body_start + close_rel;
                        spans.push(ScriptSpan {
                            start: body_start,
                            end: body_end,
                            is_ts,
                            is_tsx,
                        });
                        i = body_end + "</script>".len();
                        continue;
                    }
                }
                i += 1;
            }
        }
    }
    spans
}

fn extract_template_components(
    source: &str,
    script_spans: &[ScriptSpan],
) -> Vec<TemplateComponentRef> {
    let mut refs = Vec::new();
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line_0based: u32 = 0;

    while i < len {
        if bytes[i] == b'\n' {
            line_0based += 1;
            i += 1;
            continue;
        }
        if let Some(sp) = script_spans.iter().find(|s| i >= s.start && i < s.end) {
            for &b in &bytes[i..sp.end] {
                if b == b'\n' {
                    line_0based += 1;
                }
            }
            i = sp.end;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            if let Some(end_c) = find_bytes(&bytes[i + 4..], b"-->") {
                let target = i + 4 + end_c + 3;
                for &b in &bytes[i..target] {
                    if b == b'\n' {
                        line_0based += 1;
                    }
                }
                i = target;
                continue;
            }
            break;
        }
        if bytes[i] == b'<'
            && i + 6 <= len
            && bytes[i + 1..i + 6].eq_ignore_ascii_case(b"style")
            && let Some(close_rel) = find_bytes_ascii_ci(&bytes[i..], b"</style>")
        {
            let target = i + close_rel + "</style>".len();
            for &b in &bytes[i..target] {
                if b == b'\n' {
                    line_0based += 1;
                }
            }
            i = target;
            continue;
        }
        if bytes[i] == b'<' && i + 1 < len && bytes[i + 1].is_ascii_uppercase() {
            let name_start = i + 1;
            let mut name_end = name_start + 1;
            while name_end < len
                && (bytes[name_end].is_ascii_alphanumeric()
                    || bytes[name_end] == b'_'
                    || bytes[name_end] == b'.')
            {
                name_end += 1;
            }
            let valid_delim = name_end < len
                && matches!(
                    bytes[name_end],
                    b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'
                );
            if valid_delim && name_end - name_start >= 2 {
                refs.push(TemplateComponentRef {
                    start: name_start,
                    end: name_end,
                    line_0based,
                });
            }
            i = name_end;
            continue;
        }
        i += 1;
    }
    refs
}

fn parse_script_block(
    ctx: &ParseContext<'_>,
    file_path: &str,
    block_src: &str,
    is_ts: bool,
    is_tsx: bool,
) -> ParseResult<(UastArena, NodeId)> {
    let virt_ext = if is_tsx {
        ".tsx"
    } else if is_ts {
        ".ts"
    } else {
        ".js"
    };
    let virt_path = format!("{file_path}{virt_ext}");
    let child_ctx = ParseContext {
        file_path: &virt_path,
        source: block_src,
        project_name: ctx.project_name,
        is_test_project: ctx.is_test_project,
        embed_depth: ctx.embed_depth + 1,
        registry: ctx.registry,
    };
    if let Some(reg) = ctx.registry
        && let Some(ts_parser) = reg.get_file_parser(typescript::ID)
    {
        ts_parser.parse_to_uast(&child_ctx)
    } else {
        typescript::TypeScriptParser.parse_to_uast(&child_ctx)
    }
}

fn find_tag_close_gt(bytes: &[u8]) -> Option<usize> {
    let mut i = 0usize;
    let mut quote: u8 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == quote {
                quote = 0;
            }
            i += 1;
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            quote = b;
            i += 1;
            continue;
        }
        if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_bytes_ascii_ci(hb: &[u8], nb: &[u8]) -> Option<usize> {
    if nb.is_empty() || nb.len() > hb.len() {
        return None;
    }
    for i in 0..=hb.len() - nb.len() {
        if hb[i..i + nb.len()]
            .iter()
            .zip(nb.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
        {
            return Some(i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svelte_and_vue_generics_attrs_with_angle_brackets_parse_without_syntax_errors() {
        let svelte = r#"<script lang="ts" generics="T extends (val: string) => boolean">
  interface Props {
    predicate: T;
    value: string;
  }
  let { predicate, value }: Props = $props();
</script>
<p>{predicate(value)}</p>
"#;
        let ctx = ParseContext::new("src/ArrowGeneric.svelte", svelte);
        let (arena, _root) = SfcParser.parse_to_uast(&ctx).expect("parse svelte");
        assert!(
            arena.syntax_errors.is_empty(),
            "unexpected syntax errors: {:?}",
            arena.syntax_errors
        );

        let vue = r#"<script lang="ts" setup generic="T extends number, Formatter extends FormatNumber<T>">
const props = defineProps<{
  value: T,
  formatter: Formatter
}>()
</script>
"#;
        let ctx_vue = ParseContext::new("src/GenericsAndBlocks.vue", vue);
        let (arena_vue, _root) = SfcParser.parse_to_uast(&ctx_vue).expect("parse vue");
        assert!(
            arena_vue.syntax_errors.is_empty(),
            "unexpected syntax errors: {:?}",
            arena_vue.syntax_errors
        );
    }

    #[test]
    fn vue_script_setup_lang_ts_with_jsx_falls_back_to_tsx_cleanly() {
        let vue = r#"<script setup lang="ts">
const Badge = (props: { status: string }) => {
  return <span class="badge">{props.status}</span>;
};
</script>
"#;
        let ctx = ParseContext::new("src/Badge.vue", vue);
        let (arena, _root) = SfcParser.parse_to_uast(&ctx).expect("parse vue jsx");
        assert!(
            arena.syntax_errors.is_empty(),
            "unexpected syntax errors: {:?}",
            arena.syntax_errors
        );
    }
}
