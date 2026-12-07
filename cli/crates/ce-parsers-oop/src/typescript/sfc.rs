//! Single-File Component (SFC) parser for Vue (`.vue`), Svelte (`.svelte`), and Astro (`.astro`).
//!
//! Uses a byte-aligned blanking preprocessor so all script blocks are parsed by our full
//! `TypeScriptParser` and lowered directly into [`ce_uast::UastArena`] with exact byte offsets
//! and line numbers into the original SFC file, plus `UiElement` UAST nodes and component
//! reference edges extracted from the template markup.

use ce_parsers_shared::{
    ids, is_generic_test_dir, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use ce_uast::{NodeId, NodePayload, NodeRange, SourceSlice, TextSpan, UastArena};
use rustc_hash::FxHashSet;

use crate::typescript::core::TypeScriptParser;
use crate::typescript::kinds::{
    JS_KINDS, JS_LANGUAGE, TS_KINDS, TS_LANGUAGE, TSX_KINDS, TSX_LANGUAGE, TsKinds,
};
use crate::typescript::uast::convert_ts_file_to_uast;

/// Single-File Component parser for `.vue`, `.svelte`, and `.astro`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SfcParser;

impl SfcParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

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

    const fn as_str(self) -> &'static str {
        match self {
            Self::Vue => "vue",
            Self::Svelte => "svelte",
            Self::Astro => "astro",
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

/// Extracts script block byte ranges from Vue/Svelte (`<script ...>...</script>`) or Astro (`---...---`).
fn extract_script_spans(source: &str, kind: SfcKind) -> Vec<ScriptSpan> {
    let mut spans = Vec::new();
    match kind {
        SfcKind::Astro => {
            let trimmed_start = source.len() - source.trim_start().len();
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
                // Skip HTML comments <!-- ... -->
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
                    && let Some(open_end_rel) = bytes[i..].iter().position(|&b| b == b'>')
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
                    // Find matching </script>
                    if let Some(close_rel) = find_bytes_ascii_ci(&bytes[body_start..], b"</script>") {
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

/// Replaces all bytes outside `spans` with ASCII space while preserving `\n` and `\r`.
/// The returned string has the **exact same byte length and line/column layout** as `source`.
fn blank_non_script_bytes(source: &str, spans: &[ScriptSpan]) -> String {
    let mut out = vec![b' '; source.len()];
    for (idx, &b) in source.as_bytes().iter().enumerate() {
        if b == b'\n' || b == b'\r' {
            out[idx] = b;
        }
    }
    for sp in spans {
        out[sp.start..sp.end].copy_from_slice(&source.as_bytes()[sp.start..sp.end]);
    }
    // SAFETY: We only copied valid UTF-8 slices from `source` at char boundaries and ASCII bytes.
    String::from_utf8(out).unwrap_or_default()
}

#[derive(Debug, Clone, Copy)]
struct TemplateComponentRef {
    start: usize,
    end: usize,
    line: u32,
}

/// Extracts custom component tags (`<PascalCase ...>`) from template markup outside script spans.
fn extract_template_components(source: &str, script_spans: &[ScriptSpan]) -> Vec<TemplateComponentRef> {
    let mut refs = Vec::new();
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line: u32 = 1;

    while i < len {
        if bytes[i] == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        // Skip script spans
        if let Some(sp) = script_spans.iter().find(|s| i >= s.start && i < s.end) {
            for &b in &bytes[i..sp.end] {
                if b == b'\n' {
                    line += 1;
                }
            }
            i = sp.end;
            continue;
        }
        // Skip HTML comments
        if bytes[i..].starts_with(b"<!--") {
            if let Some(end_c) = find_bytes(&bytes[i + 4..], b"-->") {
                let target = i + 4 + end_c + 3;
                for &b in &bytes[i..target] {
                    if b == b'\n' {
                        line += 1;
                    }
                }
                i = target;
                continue;
            }
            break;
        }
        // Skip <style ...>...</style>
        if bytes[i] == b'<'
            && i + 6 <= len
            && bytes[i + 1..i + 6].eq_ignore_ascii_case(b"style")
            && let Some(close_rel) = find_bytes_ascii_ci(&bytes[i..], b"</style>")
        {
            let target = i + close_rel + "</style>".len();
            for &b in &bytes[i..target] {
                if b == b'\n' {
                    line += 1;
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
                    line,
                });
            }
            i = name_end;
            continue;
        }
        i += 1;
    }
    refs
}

fn component_name_from_path(file_path: &str) -> String {
    let fname = file_path.rsplit(['/', '\\']).next().unwrap_or(file_path);
    let stem = fname.split('.').next().unwrap_or(fname);
    let mut out = String::with_capacity(stem.len());
    for part in stem.split(['-', '_']) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        stem.to_owned()
    } else {
        out
    }
}

fn select_sfc_ts_grammar(spans: &[ScriptSpan]) -> (&'static tree_sitter::Language, &'static TsKinds, &'static str) {
    if spans.iter().any(|s| s.is_tsx) {
        (&TSX_LANGUAGE, &TSX_KINDS, "tsx")
    } else if spans.iter().any(|s| s.is_ts) {
        (&TS_LANGUAGE, &TS_KINDS, "typescript")
    } else {
        (&JS_LANGUAGE, &JS_KINDS, "javascript")
    }
}

impl LanguageParser for SfcParser {
    #[inline]
    fn name(&self) -> &'static str {
        "sfc"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["vue", "svelte", "astro"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_generic_test_dir(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::TYPESCRIPT_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        1
    }

    fn parse_to_uast(
        &self,
        ctx: &ParseContext<'_>,
    ) -> Option<(UastArena, NodeId)> {
        let sfc_kind = SfcKind::from_path(ctx.file_path);
        let spans = extract_script_spans(ctx.source, sfc_kind);
        let template_refs = extract_template_components(ctx.source, &spans);

        let mut arena = UastArena::with_capacity(128 + template_refs.len());
        let mut doc_children = Vec::new();

        if !spans.is_empty() {
            let blanked = blank_non_script_bytes(ctx.source, &spans);
            let (language, k, label) = select_sfc_ts_grammar(&spans);
            if let Ok(tree) = parse_tree(language, &blanked, label) {
                let script_doc = convert_ts_file_to_uast(&mut arena, tree.root_node(), &blanked, k);
                if let Some(node) = arena.get(script_doc)
                    && let NodePayload::Document { children } = node.payload
                {
                    let start = children.start as usize;
                    let end = start + children.len as usize;
                    doc_children.extend_from_slice(&arena.children[start..end]);
                }
            }
        }

        // Emit UiElement UAST nodes for template component usages with exact byte spans into ctx.source
        for tref in &template_refs {
            let line0 = tref.line.saturating_sub(1);
            let span = TextSpan {
                start_byte: tref.start as u32,
                end_byte: tref.end as u32,
                start_line: line0,
                start_col: 0,
                end_line: line0,
                end_col: (tref.end - tref.start) as u32,
            };
            let tag_slice = SourceSlice::new(tref.start, tref.end);
            let ui_id = arena.alloc(
                span,
                NodePayload::UiElement {
                    tag_name: tag_slice,
                    attributes: NodeRange::EMPTY,
                    children: NodeRange::EMPTY,
                },
            );
            doc_children.push(ui_id);
        }

        let range = arena.push_children(&doc_children);
        let total_lines = ctx.source.bytes().filter(|&b| b == b'\n').count() as u32;
        let root = arena.alloc(
            TextSpan {
                start_byte: 0,
                end_byte: ctx.source.len() as u32,
                start_line: 0,
                start_col: 0,
                end_line: total_lines,
                end_col: 0,
            },
            NodePayload::Document { children: range },
        );
        Some((arena, root))
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let sfc_kind = SfcKind::from_path(ctx.file_path);
        let lang_label = sfc_kind.as_str();
        let spans = extract_script_spans(ctx.source, sfc_kind);
        let template_refs = extract_template_components(ctx.source, &spans);
        let is_test = ctx.is_test_project || self.is_test_file(ctx.file_path);

        let mut pf = if !spans.is_empty() {
            let blanked = blank_non_script_bytes(ctx.source, &spans);
            // Synthesize virtual .ts/.tsx/.js path so TypeScriptParser picks the matching grammar
            let virt_ext = if spans.iter().any(|s| s.is_tsx) {
                ".tsx"
            } else if spans.iter().any(|s| s.is_ts) {
                ".ts"
            } else {
                ".js"
            };
            let virt_path = format!("{}{}", ctx.file_path, virt_ext);
            let mut sub_ctx = ParseContext::new(&virt_path, &blanked).with_test_project(ctx.is_test_project);
            if let (Some(pid), Some(pname)) = (ctx.project_id, ctx.project_name) {
                sub_ctx = sub_ctx.with_project(pid, pname);
            }
            let mut sub_pf = TypeScriptParser::new().parse(&sub_ctx)?;
            // Remap virtual file_id/path back to actual SFC file_path
            let virt_fid = ids::file_id(&virt_path);
            let real_fid = ctx.file_id();
            sub_pf.file_path = ctx.file_path.to_owned();
            sub_pf.language = lang_label.to_owned();
            for n in &mut sub_pf.nodes {
                if n.id == virt_fid {
                    n.id = real_fid.clone();
                    n.name = ctx.file_name().to_owned();
                    if let Some((_, v)) = n.properties.iter_mut().find(|(k, _)| k == "language") {
                        *v = serde_json::json!(lang_label);
                    }
                } else if n.id.starts_with(&virt_fid) {
                    n.id = n.id.replacen(&virt_fid, &real_fid, 1);
                }
                if n.file_path.as_deref() == Some(virt_path.as_str()) {
                    n.file_path = Some(ctx.file_path.to_owned());
                }
                if n.path.as_deref() == Some(virt_path.as_str()) {
                    n.path = Some(ctx.file_path.to_owned());
                }
            }
            for e in &mut sub_pf.edges {
                if e.from_id.starts_with(&virt_fid) {
                    e.from_id = e.from_id.replacen(&virt_fid, &real_fid, 1);
                }
                if e.to_id.starts_with(&virt_fid) {
                    e.to_id = e.to_id.replacen(&virt_fid, &real_fid, 1);
                }
            }
            for r in &mut sub_pf.unresolved_refs {
                if r.from_id.starts_with(&virt_fid) {
                    r.from_id = r.from_id.replacen(&virt_fid, &real_fid, 1);
                }
            }
            sub_pf
        } else {
            let mut empty_pf =
                ParsedFile::new(ctx.file_path, lang_label).with_semantic_profile(self.semantic_profile());
            empty_pf.add_node(
                ce_parsers_shared::extract_file_node(ctx, lang_label).with_prop("is_test", is_test),
            );
            empty_pf
        };

        // Emit SFC component Type node
        let file_id = ctx.file_id();
        let comp_name = component_name_from_path(ctx.file_path);
        let proj = ctx.project_name.unwrap_or("default");
        let comp_id = ids::type_id(proj, &comp_name);
        if !pf.nodes.iter().any(|n| n.id == comp_id) {
            let total_lines = ctx.source.bytes().filter(|&b| b == b'\n').count() as u32 + 1;
            pf.add_node(
                ExtractedNode::new(&comp_id, NodeKind::Type, &comp_name)
                    .with_file_path(ctx.file_path)
                    .with_language(lang_label)
                    .with_prop("type_kind", "component")
                    .with_prop("framework", lang_label)
                    .with_prop("start_line", 1u32)
                    .with_prop("end_line", total_lines)
                    .with_prop("is_test", is_test),
            );
            pf.add_edge(ExtractedEdge::new(
                &file_id,
                &comp_id,
                RelationshipKind::DeclaresType,
            ));
        }

        // Emit template component references
        let mut seen_refs = FxHashSet::default();
        for tref in &template_refs {
            let tag = &ctx.source[tref.start..tref.end];
            if tag != comp_name && seen_refs.insert(tag) {
                pf.add_unresolved(
                    UnresolvedRef::new(&comp_id, tag, RelationshipKind::Renders)
                        .with_line(tref.line),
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
    fn vue_sfc_emits_uast_and_graph_nodes() {
        let src = r#"<template>
  <div class="card">
    <UserAvatar :id="userId" />
    <ActionButton @click="save" />
  </div>
</template>

<script setup lang="ts">
import { ref } from 'vue';
import UserAvatar from './UserAvatar.vue';

const userId = ref<string>('42');
async function save() {
  await fetch('/api/users');
}
</script>
"#;
        let ctx = ParseContext::new("src/components/UserCard.vue", src)
            .with_project("ws:p:web:", "web");
        let parser = SfcParser::new();

        // 1. Direct UAST output with exact byte slices into original source
        let (arena, root) = parser.parse_to_uast(&ctx).expect("SFC must emit UAST");
        assert_eq!(arena.get(root).expect("root").syntax_kind(), SyntaxKind::Document);
        let ui_tags: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match n.payload {
                NodePayload::UiElement { tag_name, .. } => Some(tag_name.as_str(src)),
                _ => None,
            })
            .collect();
        assert!(ui_tags.contains(&"UserAvatar"), "expected UserAvatar UiElement: {ui_tags:?}");
        assert!(ui_tags.contains(&"ActionButton"), "expected ActionButton UiElement: {ui_tags:?}");

        let fn_names: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(name.as_str(src)),
                _ => None,
            })
            .collect();
        assert!(fn_names.contains(&"save"), "expected save FunctionDeclaration in UAST: {fn_names:?}");

        // 2. Graph output
        let pf = parser.parse(&ctx).expect("parse should succeed");
        assert_eq!(pf.language, "vue");
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "UserCard"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "save"));
        assert!(pf.unresolved_refs.iter().any(|r| r.target_name == "UserAvatar" && r.kind == RelationshipKind::Renders));
    }

    #[test]
    fn astro_frontmatter_emits_uast() {
        let src = r#"---
import Layout from '../layouts/Layout.astro';
function loadTitle(id: string) { return id; }
---
<Layout title={loadTitle('home')}>
  <HeroBanner />
</Layout>
"#;
        let ctx = ParseContext::new("src/pages/index.astro", src);
        let parser = SfcParser::new();
        let (arena, _root) = parser.parse_to_uast(&ctx).expect("Astro UAST");
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::UiElement { tag_name, .. } if tag_name.as_str(src) == "HeroBanner"
        )));
        let pf = parser.parse(&ctx).expect("Astro parse");
        assert_eq!(pf.language, "astro");
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "loadTitle"));
    }

    #[test]
    fn vue_multibyte_utf8_does_not_panic() {
        let src = r#"<template>
  <!-- Комментарий с кириллицей и 🎉 -->
  <div title="日本語テスト">Привет мир 🚀</div>
  <StatusBadge label="Статус" />
</template>
<script lang="ts">
export function greet() { return "Привет 👋"; }
</script>
<style scoped>.box { content: "★"; }</style>
"#;
        let ctx = ParseContext::new("src/components/GreetingCard.vue", src);
        let parser = SfcParser::new();
        let pf = parser.parse(&ctx).expect("Vue UTF-8 parse must not panic");
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "greet"));
        assert!(pf.unresolved_refs.iter().any(|r| r.target_name == "StatusBadge" && r.kind == RelationshipKind::Renders));
    }
}
