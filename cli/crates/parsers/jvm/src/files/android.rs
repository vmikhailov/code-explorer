//! Pure UAST Android manifest file parser (`AndroidManifest.xml`).
//!
//! Zero `tree-sitter`, zero `std::fs`: lowers `<manifest package="...">`, component tags
//! (`<activity>`, `<activity-alias>`, `<service>`, `<receiver>`, `<provider>`), nested
//! `<intent-filter>` (`<action>`, `<category>`, `<data>`), and `<uses-permission>` /
//! `<permission>` tags into canonical [`UastArena`] nodes.

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, line_span, subslice_offset};
use ce_uast::{
    LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan,
    UastArena,
};

/// Strongly-typed parser ID for Android manifests (`AndroidManifest.xml`).
pub const ID: ParserId = ParserId("android");

/// Pure, stateless Android manifest `FileParser`.
#[derive(Debug, Default, Clone, Copy)]
pub struct AndroidParser;

impl FileParser for AndroidParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &["AndroidManifest.xml"]
    }

    #[inline]
    fn is_test_file(&self, _rel_path: &str) -> bool {
        false
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        5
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
        let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
        let mut top_kids = Vec::new();
        let total_lines = source.lines().count().max(1) as u32;

        // Parse XML tags sequentially with a small nesting stack for components & intent-filters.
        let mut open_stack: Vec<OpenElement> = Vec::new();
        let bytes = source.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'<' {
                i += 1;
                continue;
            }
            if source[i..].starts_with("<!--") {
                i = source[i + 4..]
                    .find("-->")
                    .map(|p| i + 4 + p + 3)
                    .unwrap_or(bytes.len());
                continue;
            }
            if source[i..].starts_with("<?") {
                i = source[i + 2..]
                    .find("?>")
                    .map(|p| i + 2 + p + 2)
                    .unwrap_or(bytes.len());
                continue;
            }
            let Some(gt_rel) = source[i..].find('>') else {
                break;
            };
            let tag_start = i;
            let tag_end = i + gt_rel + 1;
            let inside = source[tag_start + 1..tag_end - 1].trim();
            i = tag_end;

            if inside.is_empty() || inside.starts_with('!') {
                continue;
            }

            if let Some(close_name) = inside.strip_prefix('/') {
                let close_tag = close_name.trim();
                close_matching_element(&mut open_stack, close_tag, &mut arena, &mut top_kids);
                continue;
            }

            let is_self_closing = inside.ends_with('/');
            let header = inside.trim_end_matches('/').trim();
            let mut parts = header.splitn(2, |c: char| c.is_ascii_whitespace());
            let tag_name = parts.next().unwrap_or("");
            let attrs_str = parts.next().unwrap_or("");
            if tag_name.is_empty() {
                continue;
            }

            let line_0 = byte_to_line_0based(source, tag_start);
            let sp = line_span(tag_start, tag_end, line_0);

            if tag_name.eq_ignore_ascii_case("manifest") {
                if let Some(pkg) = extract_xml_attr(attrs_str, "package") {
                    let off = subslice_offset(source, pkg);
                    top_kids.push(arena.alloc(
                        sp,
                        NodePayload::NamespaceDeclaration {
                            name: SourceSlice::new(off, off + pkg.len()),
                            modifiers: SyntaxModifiers::NONE,
                            is_file_scoped: true,
                            children: NodeRange::EMPTY,
                        },
                    ));
                }
                continue;
            }

            if tag_name.eq_ignore_ascii_case("uses-permission")
                || tag_name.eq_ignore_ascii_case("uses-permission-sdk-23")
                || tag_name.eq_ignore_ascii_case("permission")
            {
                if let Some(perm) = extract_xml_attr(attrs_str, "android:name") {
                    let t_off = subslice_offset(source, tag_name);
                    let p_off = subslice_offset(source, perm);
                    let lit = arena.alloc(
                        line_span(p_off, p_off + perm.len(), line_0),
                        NodePayload::LiteralExpression {
                            kind: LiteralSyntaxKind::String,
                            value: SourceSlice::new(p_off, p_off + perm.len()),
                        },
                    );
                    let args = arena.push_children(&[lit]);
                    top_kids.push(arena.alloc(
                        sp,
                        NodePayload::Annotation {
                            name: SourceSlice::new(t_off, t_off + tag_name.len()),
                            arguments: args,
                        },
                    ));
                }
                continue;
            }

            let is_interesting = matches!(
                tag_name.to_ascii_lowercase().as_str(),
                "activity"
                    | "activity-alias"
                    | "service"
                    | "receiver"
                    | "provider"
                    | "intent-filter"
                    | "action"
                    | "category"
                    | "data"
            );
            if !is_interesting {
                continue;
            }

            let attr_ids = collect_android_attrs(source, attrs_str, line_0, &mut arena);
            let t_off = subslice_offset(source, tag_name);
            let tag_slice = SourceSlice::new(t_off, t_off + tag_name.len());

            if is_self_closing {
                let attrs = arena.push_children(&attr_ids);
                let elem = arena.alloc(
                    sp,
                    NodePayload::UiElement {
                        tag_name: tag_slice,
                        attributes: attrs,
                        children: NodeRange::EMPTY,
                    },
                );
                push_child(&mut open_stack, &mut top_kids, elem);
            } else {
                open_stack.push(OpenElement {
                    tag_lower: tag_name.to_ascii_lowercase(),
                    tag_slice,
                    span: sp,
                    attr_ids,
                    children: Vec::new(),
                });
            }
        }

        // Flush any unclosed elements cleanly
        while let Some(open) = open_stack.pop() {
            let elem = finalize_open_element(open, &mut arena);
            push_child(&mut open_stack, &mut top_kids, elem);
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

struct OpenElement {
    tag_lower: String,
    tag_slice: SourceSlice,
    span: TextSpan,
    attr_ids: Vec<NodeId>,
    children: Vec<NodeId>,
}

fn close_matching_element(
    stack: &mut Vec<OpenElement>,
    close_tag: &str,
    arena: &mut UastArena,
    top_kids: &mut Vec<NodeId>,
) {
    let low = close_tag.to_ascii_lowercase();
    let Some(pos) = stack.iter().rposition(|e| e.tag_lower == low) else {
        return;
    };
    while stack.len() > pos {
        if let Some(open) = stack.pop() {
            let elem = finalize_open_element(open, arena);
            push_child(stack, top_kids, elem);
        }
    }
}

fn finalize_open_element(open: OpenElement, arena: &mut UastArena) -> NodeId {
    let attributes = arena.push_children(&open.attr_ids);
    let children = arena.push_children(&open.children);
    arena.alloc(
        open.span,
        NodePayload::UiElement {
            tag_name: open.tag_slice,
            attributes,
            children,
        },
    )
}

fn push_child(stack: &mut [OpenElement], top_kids: &mut Vec<NodeId>, node: NodeId) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else {
        top_kids.push(node);
    }
}

fn collect_android_attrs(
    source: &str,
    attrs_str: &str,
    line_0: u32,
    arena: &mut UastArena,
) -> Vec<NodeId> {
    let mut out = Vec::new();
    for attr_name in [
        "android:name",
        "android:exported",
        "android:authorities",
        "android:scheme",
        "android:host",
        "android:path",
        "android:pathPrefix",
        "android:pathPattern",
    ] {
        if let Some((key_str, val_str)) = extract_xml_attr_pair(attrs_str, attr_name) {
            let k_off = subslice_offset(source, key_str);
            let v_off = subslice_offset(source, val_str);
            let lit = arena.alloc(
                line_span(v_off, v_off + val_str.len(), line_0),
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: SourceSlice::new(v_off, v_off + val_str.len()),
                },
            );
            out.push(arena.alloc(
                line_span(k_off, v_off + val_str.len(), line_0),
                NodePayload::KeyValueExpression {
                    key: SourceSlice::new(k_off, k_off + key_str.len()),
                    value: Some(lit),
                },
            ));
        }
    }
    out
}

fn extract_xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    extract_xml_attr_pair(attrs, name).map(|(_, v)| v)
}

fn extract_xml_attr_pair<'a>(attrs: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let lower = attrs.to_ascii_lowercase();
    let target = name.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find(&target) {
        let idx = from + rel;
        from = idx + target.len();
        let boundary_ok = idx == 0 || attrs.as_bytes()[idx - 1].is_ascii_whitespace();
        if !boundary_ok {
            continue;
        }
        let rest = &attrs[idx + target.len()..];
        let Some(after_eq) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let after_eq = after_eq.trim_start();
        let Some(quote) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'') else {
            continue;
        };
        let inner = &after_eq[1..];
        let Some(end) = inner.find(quote) else {
            continue;
        };
        let val = inner[..end].trim();
        if !val.is_empty() {
            return Some((&attrs[idx..idx + target.len()], val));
        }
    }
    None
}

fn byte_to_line_0based(src: &str, offset: usize) -> u32 {
    src.as_bytes()[..offset.min(src.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32
}
