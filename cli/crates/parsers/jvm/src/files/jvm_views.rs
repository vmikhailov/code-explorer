//! Pure UAST JVM View Template parser for JSP (`.jsp`, `.jspx`), JSF/Facelets (`.xhtml`),
//! Thymeleaf (`th:*`), and FreeMarker (`.ftl`, `.ftlh`, `.ftlx`).
//!
//! Zero `tree-sitter`, zero `std::fs`: lowers template directives, includes, bean bindings,
//! macros, and EL expressions directly into canonical [`UastArena`] nodes.

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span, subslice_offset,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};

/// Strongly-typed parser ID for JVM view templates (`jsp`, `jspx`, `xhtml`, `ftl`, `ftlh`, `ftlx`).
pub const ID: ParserId = ParserId("jvm_views");

/// Pure, stateless JVM view template `FileParser`.
#[derive(Debug, Default, Clone, Copy)]
pub struct JvmViewsParser;

impl FileParser for JvmViewsParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["jsp", "jspx", "xhtml", "ftl", "ftlh", "ftlx"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        5
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
        let mut top_kids = Vec::new();
        let total_lines = source.lines().count().max(1) as u32;

        let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
        let mut line_idx = 0u32;
        for raw_line in body.split_inclusive('\n') {
            lower_view_line(source, raw_line, line_start, line_idx, &mut arena, &mut top_kids);
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            lower_view_line(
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
            end_line: total_lines.saturating_sub(1),
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn lower_view_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let trimmed_start_rel = raw_line.len() - raw_line.trim_start().len();
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with("<!--") || trimmed.starts_with("<%--") {
        return;
    }
    let abs_trim = line_start + trimmed_start_rel;
    let sp = line_span(abs_trim, abs_trim + trimmed.len(), line_0based);

    // 1. Facelets: `<ui:composition template="...">`, `<ui:decorate template="...">`, `<ui:include src="...">`
    if (trimmed.contains("ui:composition") || trimmed.contains("ui:decorate"))
        && let Some(tpl) = extract_attr(trimmed, "template")
    {
        emit_import(arena, source, sp, tpl, out);
    }
    if trimmed.contains("ui:include")
        && let Some(src_attr) = extract_attr(trimmed, "src")
    {
        emit_import(arena, source, sp, src_attr, out);
    }

    // 2. JSP directives: `<%@ page import="a.B, c.D" %>`, `<%@ include file="..." %>`
    if trimmed.contains("<%@") {
        if let Some(imports) = extract_attr(trimmed, "import") {
            for imp in imports.split(',') {
                let clean = imp.trim();
                if !clean.is_empty() {
                    emit_import(arena, source, sp, clean, out);
                }
            }
        }
        if let Some(inc) = extract_attr(trimmed, "file") {
            emit_import(arena, source, sp, inc, out);
        }
    }

    // 3. JSP tags: `<jsp:include page="..." />`, `<jsp:useBean class="..." />`
    if trimmed.contains("jsp:include")
        && let Some(page) = extract_attr(trimmed, "page")
    {
        emit_import(arena, source, sp, page, out);
    }
    if trimmed.contains("jsp:useBean")
        && let Some(cls) = extract_attr(trimmed, "class")
    {
        let off = subslice_offset(source, cls);
        let lit = arena.alloc(
            line_span(off, off + cls.len(), line_0based),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: SourceSlice::new(off, off + cls.len()),
            },
        );
        let arg_range = arena.push_children(&[lit]);
        let name = arena.intern_str("jsp:useBean");
        out.push(arena.alloc(
            sp,
            NodePayload::Annotation {
                name,
                arguments: arg_range,
            },
        ));
    }

    // 4. FreeMarker directives: `<#include "...">`, `<#import "..." as alias>`, `<#macro name ...>`
    if let Some(pos) = trimmed.find("<#include")
        && let Some(target) = extract_first_quoted(&trimmed[pos + "<#include".len()..])
    {
        emit_import(arena, source, sp, target, out);
    }
    if let Some(pos) = trimmed.find("<#import") {
        let rest = &trimmed[pos + "<#import".len()..];
        if let Some(target) = extract_first_quoted(rest) {
            emit_import(arena, source, sp, target, out);
        }
    }
    if let Some(pos) = trimmed.find("<#macro") {
        let rest = trimmed[pos + "<#macro".len()..].trim_start();
        let mname = rest
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            .next()
            .unwrap_or("");
        if !mname.is_empty() {
            let off = subslice_offset(source, mname);
            out.push(arena.alloc(
                sp,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Macro,
                    name: SourceSlice::new(off, off + mname.len()),
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: None,
                },
            ));
        }
    }

    // 5. Thymeleaf fragments / routes (`th:replace`, `th:insert`, `th:include`, `th:action`, `th:href`)
    let mut kv_ids = Vec::new();
    for attr in ["th:replace", "th:insert", "th:include", "th:action", "th:href", "th:object"] {
        if let Some((k_slice, v_slice, val_str)) = extract_attr_slices(source, trimmed, attr) {
            if matches!(attr, "th:replace" | "th:insert" | "th:include") {
                let tpl = val_str
                    .trim_start_matches("~{")
                    .trim_end_matches('}')
                    .split("::")
                    .next()
                    .unwrap_or("")
                    .trim();
                if !tpl.is_empty() {
                    emit_import(arena, source, sp, tpl, out);
                }
            }
            let val_end = v_slice.start as usize + v_slice.len as usize;
            let lit = arena.alloc(
                line_span(v_slice.start as usize, val_end, line_0based),
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: v_slice,
                },
            );
            kv_ids.push(arena.alloc(
                line_span(k_slice.start as usize, val_end, line_0based),
                NodePayload::KeyValueExpression {
                    key: k_slice,
                    value: Some(lit),
                },
            ));
        }
    }

    if !kv_ids.is_empty() {
        let tag_slice = extract_first_tag_slice(source, trimmed, abs_trim)
            .unwrap_or_else(|| arena.intern_str("div"));
        let attrs = arena.push_children(&kv_ids);
        out.push(arena.alloc(
            sp,
            NodePayload::UiElement {
                tag_name: tag_slice,
                attributes: attrs,
                children: NodeRange::EMPTY,
            },
        ));
    }

    // 6. JSF / JSP / Thymeleaf / FreeMarker EL expressions: `#{bean.method}` / `${bean.prop}`
    scan_el_expressions(source, trimmed, line_0based, arena, out);
}

fn emit_import(
    arena: &mut UastArena,
    source: &str,
    span: TextSpan,
    target: &str,
    out: &mut Vec<NodeId>,
) {
    let off = subslice_offset(source, target);
    out.push(arena.alloc(
        span,
        NodePayload::ImportDeclaration {
            source: SourceSlice::new(off, off + target.len()),
            alias: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    ));
}

fn scan_el_expressions(
    source: &str,
    line: &str,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if (bytes[i] == b'#' || bytes[i] == b'$')
            && bytes[i + 1] == b'{'
            && let Some(close_rel) = bytes[i + 2..].iter().position(|&b| b == b'}')
        {
            let expr = line[i + 2..i + 2 + close_rel].trim();
            if let Some((bean, member_rest)) = expr.split_once('.') {
                let bean_name = bean.trim();
                let member = member_rest
                    .split(['(', ' ', '.', '['])
                    .next()
                    .unwrap_or("")
                    .trim();
                let bean_ok = !bean_name.is_empty()
                    && bean_name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_');
                let member_ok = !member.is_empty()
                    && member
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_');
                if bean_ok && member_ok {
                    let b_off = subslice_offset(source, bean_name);
                    let m_off = subslice_offset(source, member);
                    out.push(arena.alloc(
                        line_span(b_off, m_off + member.len(), line_0based),
                        NodePayload::CallExpression {
                            kind: CallSyntaxKind::Method,
                            semantics: CallValueSemantics::None,
                            callee: None,
                            receiver: SourceSlice::new(b_off, b_off + bean_name.len()),
                            method: SourceSlice::new(m_off, m_off + member.len()),
                            arguments: NodeRange::EMPTY,
                        },
                    ));
                }
            }
            i = i + 2 + close_rel + 1;
            continue;
        }
        i += 1;
    }
}

fn extract_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let idx = line.find(attr)?;
    let rest = &line[idx + attr.len()..];
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn extract_attr_slices<'a>(
    source: &'a str,
    line: &'a str,
    attr: &str,
) -> Option<(SourceSlice, SourceSlice, &'a str)> {
    let idx = line.find(attr)?;
    let key_str = &line[idx..idx + attr.len()];
    let rest = &line[idx + attr.len()..];
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    let val_str = inner[..end].trim();
    if val_str.is_empty() {
        return None;
    }
    let k_off = subslice_offset(source, key_str);
    let v_off = subslice_offset(source, val_str);
    Some((
        SourceSlice::new(k_off, k_off + key_str.len()),
        SourceSlice::new(v_off, v_off + val_str.len()),
        val_str,
    ))
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    for q in ['"', '\''] {
        if let Some(start) = s.find(q) {
            let rest = &s[start + 1..];
            if let Some(end) = rest.find(q) {
                let inner = rest[..end].trim();
                if !inner.is_empty() {
                    return Some(inner);
                }
            }
        }
    }
    None
}

fn extract_first_tag_slice(source: &str, trimmed: &str, abs_trim: usize) -> Option<SourceSlice> {
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1].is_ascii_alphabetic() {
            let start = i + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric()
                    || bytes[end] == b':'
                    || bytes[end] == b'-'
                    || bytes[end] == b'_')
            {
                end += 1;
            }
            let _ = source;
            return Some(SourceSlice::new(abs_trim + start, abs_trim + end));
        }
        i += 1;
    }
    None
}
