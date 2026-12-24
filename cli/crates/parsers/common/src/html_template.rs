//! Shared pure-Rust HTML & server-side template UAST builder reused across
//! Jinja2/Django (`ce-parser-python`), Blade & Twig (`ce-parser-php`), ERB (`ce-parser-ruby`),
//! Go Templates (`ce-parser-go`), and Handlebars/EJS/Nunjucks (`ce-parser-js`).
//!
//! Emits canonical UAST:
//! - `ImportDeclaration` for template inheritance, includes, and partials (`extends`/`include`/`partial`/`render`)
//! - `FunctionDeclaration` for template macros, sections, and named definitions (`macro`/`define`/`section`)
//! - `CallExpression` (HTTP route/endpoint invocations) for `<form action="..." method="...">`,
//!   HTMX `hx-get`/`hx-post`/`hx-put`/`hx-delete`/`hx-patch`, and template URL helpers (`url_for`, `route`, `path`)
//! - Spliced `<script>` blocks (delegated to `typescript` via `ctx.registry`) and optional inline
//!   host-language blocks (e.g. ERB `<% ... %>` -> `ruby`, Blade `@php ... @endphp` -> `php`, EJS `<% ... %>` -> `typescript`).

use ce_parser_sdk::{ParseContext, ParserId};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateDialect {
    Jinja,
    Blade,
    Twig,
    Erb,
    GoTemplate,
    HandlebarsEjs,
}

/// Parses a server-side HTML template into canonical [`UastArena`].
pub fn parse_html_template(ctx: &ParseContext<'_>, dialect: TemplateDialect) -> (UastArena, NodeId) {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 64).max(32));
    let mut doc_children = Vec::new();
    let line_starts = compute_line_starts(source);

    // 1. Dialect-specific includes, inheritance, macros, route helpers, and inline code blocks
    match dialect {
        TemplateDialect::Jinja | TemplateDialect::Twig => {
            scan_jinja_twig(source, &line_starts, &mut arena, &mut doc_children);
        }
        TemplateDialect::Blade => {
            scan_blade(ctx, source, &line_starts, &mut arena, &mut doc_children);
        }
        TemplateDialect::Erb => {
            scan_erb(ctx, source, &line_starts, &mut arena, &mut doc_children);
        }
        TemplateDialect::GoTemplate => {
            scan_go_template(source, &line_starts, &mut arena, &mut doc_children);
        }
        TemplateDialect::HandlebarsEjs => {
            scan_hbs_ejs(ctx, source, &line_starts, &mut arena, &mut doc_children);
        }
    }

    // 2. Universal HTML endpoint-calling attributes (`<form action>`, `hx-get/post/put/delete/patch`)
    scan_html_endpoint_attrs(source, &line_starts, &mut arena, &mut doc_children);

    // 3. Embedded `<script>` blocks -> splice into `typescript` parser via `ctx.registry`
    splice_html_scripts(ctx, source, &line_starts, &mut arena, &mut doc_children);

    let children = arena.push_children(&doc_children);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: line_starts.len().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

fn compute_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (i, &b) in source.as_bytes().iter().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

fn line_0_for(starts: &[usize], offset: usize) -> u32 {
    match starts.binary_search(&offset) {
        Ok(i) => i as u32,
        Err(i) => i.saturating_sub(1) as u32,
    }
}

fn span_at(starts: &[usize], start: usize, end: usize) -> TextSpan {
    let l0 = line_0_for(starts, start);
    let l1 = line_0_for(starts, end);
    TextSpan {
        start_byte: start as u32,
        end_byte: end as u32,
        start_line: l0,
        start_col: 0,
        end_line: l1,
        end_col: 0,
    }
}

fn push_import(arena: &mut UastArena, span: TextSpan, target: &str, out: &mut Vec<NodeId>) {
    let clean = target.trim();
    if clean.is_empty() {
        return;
    }
    let s = arena.intern_str(clean);
    out.push(arena.alloc(
        span,
        NodePayload::ImportDeclaration {
            source: s,
            alias: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    ));
}

fn push_macro_fn(arena: &mut UastArena, span: TextSpan, name: &str, out: &mut Vec<NodeId>) {
    let clean = name.trim();
    if clean.is_empty() {
        return;
    }
    let s = arena.intern_str(clean);
    out.push(arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: s,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: None,
        },
    ));
}

fn push_http_call(
    arena: &mut UastArena,
    span: TextSpan,
    method: &str,
    url: &str,
    out: &mut Vec<NodeId>,
) {
    let clean_url = url.trim();
    if clean_url.is_empty()
        || clean_url.starts_with('#')
        || clean_url.starts_with("javascript:")
        || clean_url.starts_with("mailto:")
    {
        return;
    }
    // Strip template interpolations like `/orders/{{ id }}` -> `/orders/{id}` for route matching
    let normalized = normalize_template_url(clean_url);
    let recv = arena.intern_str("http");
    let meth = arena.intern_str(method);
    let lit_val = arena.intern_str(&normalized);
    let lit = arena.alloc(
        span,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: lit_val,
        },
    );
    let arg = arena.alloc(
        span,
        NodePayload::Argument {
            name: SourceSlice::EMPTY,
            expression: Some(lit),
        },
    );
    arena.set_parent(lit, arg);
    let args = arena.push_children(&[arg]);
    let call = arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Method,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: recv,
            method: meth,
            arguments: args,
        },
    );
    arena.set_parents(args, call);
    out.push(call);
}

fn normalize_template_url(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(close) = raw[i + 2..].find("}}") {
                out.push_str("{param}");
                i = i + 2 + close + 2;
                continue;
            }
        } else if i + 1 < bytes.len()
            && bytes[i] == b'<'
            && bytes[i + 1] == b'%'
            && let Some(close) = raw[i + 2..].find("%>")
        {
            out.push_str("{param}");
            i = i + 2 + close + 2;
            continue;
        }
        if let Some(ch) = raw[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn first_quoted(s: &str) -> Option<&str> {
    for (idx, ch) in s.char_indices() {
        if ch == '\'' || ch == '"' {
            let rest = &s[idx + 1..];
            let end = rest.find(ch)?;
            let val = rest[..end].trim();
            return (!val.is_empty()).then_some(val);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 1. Jinja2 / Django / Twig (`{% extends %}`, `{% include %}`, `{% macro %}`, `{% url %}`)
// ---------------------------------------------------------------------------

fn scan_jinja_twig(
    source: &str,
    starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = 0usize;
    while let Some(rel) = source[cursor..].find("{%") {
        let open = cursor + rel;
        let Some(close_rel) = source[open + 2..].find("%}") else {
            break;
        };
        let end = open + 2 + close_rel + 2;
        let inner = source[open + 2..open + 2 + close_rel]
            .trim()
            .trim_matches('-');
        let inner = inner.trim();
        let span = span_at(starts, open, end);
        let mut words = inner.split_whitespace();
        let kw = words.next().unwrap_or("");
        match kw {
            "extends" | "include" | "import" | "from" | "use" => {
                if let Some(tpl) = first_quoted(inner) {
                    push_import(arena, span, tpl, out);
                }
            }
            "macro" => {
                if let Some(m) = words.next() {
                    let name = m.split('(').next().unwrap_or(m);
                    push_macro_fn(arena, span, name, out);
                }
            }
            "url" => {
                if let Some(route_name) = first_quoted(inner) {
                    push_route_ref_call(arena, span, "url", route_name, out);
                }
            }
            _ => {}
        }
        cursor = end;
    }

    // Scan `url_for('...')` / `path('...')` inside `{{ ... }}`
    cursor = 0;
    while let Some(rel) = source[cursor..].find("{{") {
        let open = cursor + rel;
        let Some(close_rel) = source[open + 2..].find("}}") else {
            break;
        };
        let end = open + 2 + close_rel + 2;
        let inner = &source[open + 2..open + 2 + close_rel];
        let span = span_at(starts, open, end);
        for helper in ["url_for(", "path(", "route("] {
            if let Some(pos) = inner.find(helper)
                && let Some(target) = first_quoted(&inner[pos + helper.len()..])
            {
                let hname = helper.trim_end_matches('(');
                push_route_ref_call(arena, span, hname, target, out);
            }
        }
        cursor = end;
    }
}

fn push_route_ref_call(
    arena: &mut UastArena,
    span: TextSpan,
    callee: &str,
    target: &str,
    out: &mut Vec<NodeId>,
) {
    let meth = arena.intern_str(callee);
    let val = arena.intern_str(target);
    let lit = arena.alloc(
        span,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: val,
        },
    );
    let arg = arena.alloc(
        span,
        NodePayload::Argument {
            name: SourceSlice::EMPTY,
            expression: Some(lit),
        },
    );
    arena.set_parent(lit, arg);
    let args = arena.push_children(&[arg]);
    let call = arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Function,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::EMPTY,
            method: meth,
            arguments: args,
        },
    );
    arena.set_parents(args, call);
    out.push(call);
}

// ---------------------------------------------------------------------------
// 2. Laravel Blade (`@extends`, `@include`, `@component`, `@section`, `@php ... @endphp`, `route(...)`)
// ---------------------------------------------------------------------------

fn scan_blade(
    ctx: &ParseContext<'_>,
    source: &str,
    starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        let line_start = *starts.get(idx).unwrap_or(&0);
        let span = span_at(starts, line_start, line_start + line.len());

        for dir in ["@extends(", "@include(", "@includeIf(", "@includeWhen(", "@component(", "@each("] {
            if let Some(pos) = trimmed.find(dir)
                && let Some(view) = first_quoted(&trimmed[pos + dir.len()..])
            {
                push_import(arena, span, view, out);
            }
        }
        if let Some(pos) = trimmed.find("@section(")
            && let Some(sec) = first_quoted(&trimmed[pos + 9..])
        {
            push_macro_fn(arena, span, sec, out);
        }
        if let Some(pos) = trimmed.find("route(")
            && let Some(rname) = first_quoted(&trimmed[pos + 6..])
        {
            push_route_ref_call(arena, span, "route", rname, out);
        }
    }

    // Splice `@php ... @endphp` blocks into PHP parser
    let mut cursor = 0usize;
    while let Some(rel) = source[cursor..].find("@php") {
        let open = cursor + rel;
        let after = open + 4;
        if source[after..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            cursor = after;
            continue;
        }
        let Some(end_rel) = source[after..].find("@endphp") else {
            break;
        };
        let code = &source[after..after + end_rel];
        let wrapped = format!("<?php\n{code}\n?>");
        let line0 = line_0_for(starts, after);
        splice_embedded_code(ctx, ParserId("php"), &wrapped, after, line0, arena, out);
        cursor = after + end_rel + 7;
    }
}

// ---------------------------------------------------------------------------
// 3. Ruby ERB (`<% ... %>`, `<%= render ... %>`)
// ---------------------------------------------------------------------------

fn scan_erb(
    ctx: &ParseContext<'_>,
    source: &str,
    starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let mut ruby_buf = String::new();
    let mut first_block_pos: Option<usize> = None;
    let mut cursor = 0usize;

    while let Some(rel) = source[cursor..].find("<%") {
        let open = cursor + rel;
        let Some(close_rel) = source[open + 2..].find("%>") else {
            break;
        };
        let end = open + 2 + close_rel + 2;
        let raw_inner = &source[open + 2..open + 2 + close_rel];
        let span = span_at(starts, open, end);

        if raw_inner.starts_with('#') {
            cursor = end;
            continue;
        }
        let code = raw_inner
            .trim_start_matches(['=', '-'])
            .trim_end_matches('-')
            .trim();

        if (code.starts_with("render ") || code.starts_with("render("))
            && let Some(partial) = first_quoted(code)
        {
            push_import(arena, span, partial, out);
        }
        if !code.is_empty() {
            if first_block_pos.is_none() {
                first_block_pos = Some(open);
            }
            ruby_buf.push_str(code);
            ruby_buf.push('\n');
        }
        cursor = end;
    }

    if let Some(pos) = first_block_pos
        && !ruby_buf.trim().is_empty()
    {
        let line0 = line_0_for(starts, pos);
        splice_embedded_code(ctx, ParserId("ruby"), &ruby_buf, pos, line0, arena, out);
    }
}

// ---------------------------------------------------------------------------
// 4. Go html/text templates (`{{ template "name" . }}`, `{{ define "name" }}`, `{{ block "name" . }}`)
// ---------------------------------------------------------------------------

fn scan_go_template(
    source: &str,
    starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = 0usize;
    while let Some(rel) = source[cursor..].find("{{") {
        let open = cursor + rel;
        let Some(close_rel) = source[open + 2..].find("}}") else {
            break;
        };
        let end = open + 2 + close_rel + 2;
        let inner = source[open + 2..open + 2 + close_rel]
            .trim()
            .trim_matches('-')
            .trim();
        let span = span_at(starts, open, end);

        let mut words = inner.split_whitespace();
        let kw = words.next().unwrap_or("");
        match kw {
            "template" => {
                if let Some(tpl) = first_quoted(inner) {
                    push_import(arena, span, tpl, out);
                }
            }
            "define" | "block" => {
                if let Some(name) = first_quoted(inner) {
                    push_macro_fn(arena, span, name, out);
                }
            }
            _ => {}
        }
        cursor = end;
    }
}

// ---------------------------------------------------------------------------
// 5. Handlebars / Mustache / EJS / Nunjucks
// ---------------------------------------------------------------------------

fn scan_hbs_ejs(
    ctx: &ParseContext<'_>,
    source: &str,
    starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    // Handlebars partials: `{{> header }}` / `{{#> layout }}`
    let mut cursor = 0usize;
    while let Some(rel) = source[cursor..].find("{{") {
        let open = cursor + rel;
        let Some(close_rel) = source[open + 2..].find("}}") else {
            break;
        };
        let end = open + 2 + close_rel + 2;
        let inner = source[open + 2..open + 2 + close_rel].trim();
        let span = span_at(starts, open, end);
        if let Some(rest) = inner.strip_prefix('>').or_else(|| inner.strip_prefix("#>")) {
            let partial = rest.split_whitespace().next().unwrap_or("");
            let clean = partial.trim_matches(['\'', '"']);
            if !clean.is_empty() {
                push_import(arena, span, clean, out);
            }
        }
        cursor = end;
    }

    // EJS tags: `<%- include('partials/header') %>` + inline JS splicing
    let mut js_buf = String::new();
    let mut first_ejs_pos: Option<usize> = None;
    cursor = 0;
    while let Some(rel) = source[cursor..].find("<%") {
        let open = cursor + rel;
        let Some(close_rel) = source[open + 2..].find("%>") else {
            break;
        };
        let end = open + 2 + close_rel + 2;
        let raw_inner = &source[open + 2..open + 2 + close_rel];
        let span = span_at(starts, open, end);
        if raw_inner.starts_with('#') {
            cursor = end;
            continue;
        }
        let code = raw_inner
            .trim_start_matches(['=', '-', '_'])
            .trim_end_matches(['-', '_'])
            .trim();
        if let Some(inc_pos) = code.find("include(")
            && let Some(partial) = first_quoted(&code[inc_pos + 8..])
        {
            push_import(arena, span, partial, out);
        } else if !code.is_empty() {
            if first_ejs_pos.is_none() {
                first_ejs_pos = Some(open);
            }
            js_buf.push_str(code);
            js_buf.push('\n');
        }
        cursor = end;
    }
    if let Some(pos) = first_ejs_pos
        && !js_buf.trim().is_empty()
    {
        let line0 = line_0_for(starts, pos);
        splice_embedded_code(ctx, ParserId("typescript"), &js_buf, pos, line0, arena, out);
    }

    // Nunjucks `{% extends %}` / `{% include %}` / `{% macro %}`
    if source.contains("{%") {
        scan_jinja_twig(source, starts, arena, out);
    }
}

// ---------------------------------------------------------------------------
// Universal HTML `<form action>` & HTMX `hx-*` attribute extractor
// ---------------------------------------------------------------------------

fn scan_html_endpoint_attrs(
    source: &str,
    starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let lower = source.to_ascii_lowercase();
    let mut cursor = 0usize;

    // 1. `<form ... action="..." method="...">`
    while let Some(rel) = lower[cursor..].find("<form") {
        let open = cursor + rel;
        let Some(gt_rel) = lower[open..].find('>') else {
            break;
        };
        let tag_end = open + gt_rel + 1;
        let tag_raw = &source[open..tag_end];
        let tag_low = &lower[open..tag_end];
        if let Some(action) = extract_html_attr(tag_raw, tag_low, "action") {
            let method = extract_html_attr(tag_raw, tag_low, "method")
                .map(|m| m.to_ascii_lowercase())
                .filter(|m| matches!(m.as_str(), "get" | "post" | "put" | "delete" | "patch"))
                .unwrap_or_else(|| "post".to_owned());
            let span = span_at(starts, open, tag_end);
            push_http_call(arena, span, &method, action, out);
        }
        cursor = tag_end;
    }

    // 2. HTMX attributes (`hx-get`, `hx-post`, `hx-put`, `hx-delete`, `hx-patch`)
    for (attr, method) in [
        ("hx-get", "get"),
        ("hx-post", "post"),
        ("hx-put", "put"),
        ("hx-delete", "delete"),
        ("hx-patch", "patch"),
    ] {
        cursor = 0;
        while let Some(rel) = lower[cursor..].find(attr) {
            let pos = cursor + rel;
            let rest_raw = &source[pos..];
            let rest_low = &lower[pos..];
            if let Some(url) = extract_html_attr(rest_raw, rest_low, attr) {
                let span = span_at(starts, pos, (pos + attr.len() + url.len() + 3).min(source.len()));
                push_http_call(arena, span, method, url, out);
            }
            cursor = pos + attr.len();
        }
    }
}

fn extract_html_attr<'a>(raw: &'a str, low: &str, attr: &str) -> Option<&'a str> {
    let pos = low.find(attr)?;
    let after = &raw[pos + attr.len()..];
    let eq_rest = after.trim_start().strip_prefix('=')?.trim_start();
    let quote = eq_rest.bytes().next()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let val_rest = &eq_rest[1..];
    let end = val_rest.find(quote as char)?;
    let val = val_rest[..end].trim();
    (!val.is_empty()).then_some(val)
}

// ---------------------------------------------------------------------------
// Universal `<script>` splicing via `ctx.registry`
// ---------------------------------------------------------------------------

fn find_html_tag_close_gt(tag_slice: &str) -> Option<usize> {
    let bytes = tag_slice.as_bytes();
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
        if b == b'<' && i + 1 < bytes.len() && bytes[i + 1] == b'%'
            && let Some(rel) = tag_slice[i + 2..].find("%>")
        {
            i = i + 2 + rel + 2;
            continue;
        }
        if b == b'{' && i + 1 < bytes.len() && bytes[i + 1] == b'{'
            && let Some(rel) = tag_slice[i + 2..].find("}}")
        {
            i = i + 2 + rel + 2;
            continue;
        }
        if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn splice_html_scripts(
    ctx: &ParseContext<'_>,
    source: &str,
    starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let lower = source.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("<script") {
        let open = cursor + rel;
        let Some(gt_rel) = find_html_tag_close_gt(&source[open..]) else {
            break;
        };
        let header_low = &lower[open..open + gt_rel + 1];
        let body_start = open + gt_rel + 1;
        let Some(close_rel) = lower[body_start..].find("</script>") else {
            break;
        };
        let body_end = body_start + close_rel;
        cursor = body_end + 9;

        // Skip external `<script src="...">` or non-JS `<script type="...">` data/template blocks.
        if header_low.contains("src=") || is_non_js_script_header(header_low) {
            continue;
        }
        let body = &source[body_start..body_end];
        if body.trim().is_empty() {
            continue;
        }
        let sanitized = sanitize_template_script(body);
        if sanitized.trim().is_empty() {
            continue;
        }
        let suppress_fragment_errors = has_template_control_flow(body);
        let line0 = line_0_for(starts, body_start);
        splice_embedded_code_with_opts(
            ctx,
            ParserId("typescript"),
            &sanitized,
            body_start,
            line0,
            suppress_fragment_errors,
            arena,
            out,
        );
    }
}

fn has_template_control_flow(body: &str) -> bool {
    body.contains("{%")
        || body.contains("<%")
        || body.contains("{{#")
        || body.contains("{{else")
        || body.contains("{{/")
}

fn is_non_js_script_header(header_low: &str) -> bool {
    let Some(t_val) = extract_html_attr(header_low, header_low, "type") else {
        return false;
    };
    let t = t_val.trim();
    !(t.is_empty()
        || t.contains("javascript")
        || t.contains("ecmascript")
        || t.contains("typescript")
        || t == "module")
}

/// Replaces server-side template directives embedded inside `<script>` blocks
/// (`{% ... %}`, `{# ... #}`, `{{ ... }}`, `<% ... %>`, Blade `@js(...)`/`@json(...)`,
/// and bare `${ident}` placeholders outside JS template literals) with valid JS tokens/whitespace
/// while preserving `\n` line counts.
fn sanitize_template_script(body: &str) -> std::borrow::Cow<'_, str> {
    if !body.contains("{{")
        && !body.contains("{!!")
        && !body.contains("{%")
        && !body.contains("{#")
        && !body.contains("<%")
        && !body.contains("@js(")
        && !body.contains("@json(")
        && !body.contains("@this")
        && !body.contains("${")
    {
        return std::borrow::Cow::Borrowed(body);
    }
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len());
    let mut i = 0usize;
    let mut quote: u8 = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            // Template expressions embedded inside JS string literals (e.g. `'{{ x|e('js') }}'`
            // or `'trace-<%= error_index %>'`) can contain unescaped quotes matching the outer
            // JS delimiter; replace them with a safe placeholder while preserving newlines so the
            // outer JS string stays balanced.
            if b == b'{' && i + 2 < bytes.len() && bytes[i + 1] == b'{' && bytes[i + 2] == b'{'
                && let Some(close_rel) = body[i + 3..].find("}}}")
            {
                let end = i + 3 + close_rel + 3;
                out.push_str("__tpl__");
                push_newlines_only(&body[i..end], &mut out);
                i = end;
                continue;
            }
            if b == b'{' && i + 2 < bytes.len() && bytes[i + 1] == b'!' && bytes[i + 2] == b'!'
                && let Some(close_rel) = body[i + 3..].find("!!}")
            {
                let end = i + 3 + close_rel + 3;
                out.push_str("__tpl__");
                push_newlines_only(&body[i..end], &mut out);
                i = end;
                continue;
            }
            if b == b'{'
                && i + 1 < bytes.len()
                && matches!(bytes[i + 1], b'{' | b'%' | b'#')
            {
                let close_tok = match bytes[i + 1] {
                    b'{' => "}}",
                    b'%' => "%}",
                    _ => "#}",
                };
                if let Some(close_rel) = body[i + 2..].find(close_tok) {
                    let end = i + 2 + close_rel + 2;
                    out.push_str("__tpl__");
                    push_newlines_only(&body[i..end], &mut out);
                    i = end;
                    continue;
                }
            }
            if b == b'<'
                && i + 1 < bytes.len()
                && bytes[i + 1] == b'%'
                && let Some(close_rel) = body[i + 2..].find("%>")
            {
                let end = i + 2 + close_rel + 2;
                out.push_str("__tpl__");
                push_newlines_only(&body[i..end], &mut out);
                i = end;
                continue;
            }
            if b == b'\\' && i + 1 < bytes.len() {
                if let Some(ch) = body[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                }
                if let Some(ch2) = body[i..].chars().next() {
                    out.push(ch2);
                    i += ch2.len_utf8();
                }
                continue;
            }
            if b == quote {
                quote = 0;
            }
            if let Some(ch) = body[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }

        // Skip JS line comments (`// ...`)
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            out.push_str(&body[start..i]);
            continue;
        }
        // Skip JS block comments (`/* ... */`)
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push_str(&body[start..i]);
            continue;
        }
        if matches!(b, b'\'' | b'"' | b'`') {
            quote = b;
            out.push(b as char);
            i += 1;
            continue;
        }

        // `{# ... #}` or `{% ... %}` -> whitespace preserving newlines
        if b == b'{'
            && i + 1 < bytes.len()
            && matches!(bytes[i + 1], b'#' | b'%')
            && let Some(close_rel) = body[i + 2..].find(if bytes[i + 1] == b'#' { "#}" } else { "%}" })
        {
            let end = i + 2 + close_rel + 2;
            push_newlines_only(&body[i..end], &mut out);
            out.push(' ');
            i = end;
            continue;
        }

        // Blade unescaped `{!! ... !!}` -> `__tpl__` if glued to an identifier, else `null`
        if b == b'{'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'!'
            && bytes[i + 2] == b'!'
            && let Some(close_rel) = body[i + 3..].find("!!}")
        {
            let end = i + 3 + close_rel + 3;
            let glued = out
                .as_bytes()
                .last()
                .is_some_and(|&pb| pb.is_ascii_alphanumeric() || pb == b'_' || pb == b'$');
            out.push_str(if glued { "__tpl__" } else { "null" });
            push_newlines_only(&body[i..end], &mut out);
            i = end;
            continue;
        }

        // Handlebars triple-brace `{{{ ... }}}` -> `__tpl__` if glued, else `null`
        if b == b'{'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'{'
            && bytes[i + 2] == b'{'
            && let Some(close_rel) = body[i + 3..].find("}}}")
        {
            let end = i + 3 + close_rel + 3;
            let glued = out
                .as_bytes()
                .last()
                .is_some_and(|&pb| pb.is_ascii_alphanumeric() || pb == b'_' || pb == b'$');
            out.push_str(if glued { "__tpl__" } else { "null" });
            push_newlines_only(&body[i..end], &mut out);
            i = end;
            continue;
        }

        // `{{ ... }}` -> whitespace for Handlebars block/comment tags (`{{#`, `{{/`, `{{else`, `{{!`),
        // `__tpl__` if glued to an identifier, else `null`
        if b == b'{'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'{'
            && let Some(close_rel) = body[i + 2..].find("}}")
        {
            let end = i + 2 + close_rel + 2;
            let inner = body[i + 2..i + 2 + close_rel].trim_start();
            if inner.starts_with('#')
                || inner.starts_with('/')
                || inner.starts_with('!')
                || inner.starts_with("else")
            {
                push_newlines_only(&body[i..end], &mut out);
                out.push(' ');
            } else {
                let glued = out
                    .as_bytes()
                    .last()
                    .is_some_and(|&pb| pb.is_ascii_alphanumeric() || pb == b'_' || pb == b'$');
                out.push_str(if glued { "__tpl__" } else { "null" });
                push_newlines_only(&body[i..end], &mut out);
            }
            i = end;
            continue;
        }

        // `<% ... %>` -> whitespace for control-flow blocks (including Elixir `<%= if ... do %>`),
        // `null` for value output tags (`<%=`/`<%-`), else whitespace
        if b == b'<'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'%'
            && let Some(close_rel) = body[i + 2..].find("%>")
        {
            let end = i + 2 + close_rel + 2;
            let raw_inner = &body[i + 2..i + 2 + close_rel];
            let trimmed_inner = raw_inner
                .trim_start_matches(['=', '-'])
                .trim_end_matches('-')
                .trim();
            let is_control_flow = trimmed_inner == "else"
                || trimmed_inner == "end"
                || trimmed_inner.starts_with("if ")
                || trimmed_inner.starts_with("unless ")
                || trimmed_inner.starts_with("elsif ")
                || trimmed_inner.starts_with("for ")
                || trimmed_inner.ends_with(" do")
                || trimmed_inner.ends_with("->");
            let is_expr = !is_control_flow
                && i + 2 < bytes.len()
                && matches!(bytes[i + 2], b'=' | b'-');
            if is_expr {
                out.push_str("null");
            } else if trimmed_inner == "else" && out.trim_end().ends_with(')') {
                out.push_str("; ");
            } else {
                out.push(' ');
            }
            push_newlines_only(&body[i..end], &mut out);
            i = end;
            continue;
        }

        // Blade `@js(...)` / `@json(...)` / `@this` -> `null`
        if b == b'@'
            && (bytes[i..].starts_with(b"@js(") || bytes[i..].starts_with(b"@json("))
        {
            let paren_start = if bytes[i..].starts_with(b"@js(") {
                i + 3
            } else {
                i + 5
            };
            if let Some(end) = find_balanced_paren_end(bytes, paren_start) {
                out.push_str("null");
                push_newlines_only(&body[i..end], &mut out);
                i = end;
                continue;
            }
        }
        if b == b'@'
            && bytes[i..].starts_with(b"@this")
            && !out
                .as_bytes()
                .last()
                .is_some_and(|pb| pb.is_ascii_alphanumeric() || *pb == b'_')
            && !bytes
                .get(i + 5)
                .is_some_and(|nb| nb.is_ascii_alphanumeric() || *nb == b'_')
        {
            out.push_str("null");
            i += 5;
            continue;
        }

        // Unquoted Spring/JSP/Thymeleaf `${ident}` placeholder outside JS template backticks
        if b == b'$'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'{'
            && let Some(close_rel) = body[i + 2..].find('}')
        {
            let inner = body[i + 2..i + 2 + close_rel].trim();
            if !inner.is_empty()
                && inner
                    .bytes()
                    .all(|cb| cb.is_ascii_alphanumeric() || matches!(cb, b'_' | b'.' | b'-'))
            {
                let end = i + 2 + close_rel + 1;
                out.push_str("null");
                i = end;
                continue;
            }
        }

        if let Some(ch) = body[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    std::borrow::Cow::Owned(out)
}

fn push_newlines_only(slice: &str, out: &mut String) {
    for &b in slice.as_bytes() {
        if b == b'\n' {
            out.push('\n');
        }
    }
}

fn find_balanced_paren_end(bytes: &[u8], open_paren: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_paren;
    let mut q: u8 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if q != 0 {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                q = 0;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => q = b,
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_template_script_replaces_twig_blade_and_spring_placeholders_preserving_js_backticks() {
        let twig = concat!(
            "{% autoescape 'js' %}\n",
            "{% for name, data in collector.workflows %}\n",
            "window.showNodeDetails{{ collector.hash(name) }} = function (node) {\n",
            "  const map = {{ data.listeners|json_encode|raw }};\n",
            "  const msg = `hello ${node}`;\n",
            "  var headers = ${headers};\n",
            "  const ch = @js($broadcastChannel);\n",
            "};\n",
            "{% endfor %}\n",
            "{% endautoescape %}\n",
        );
        let clean = sanitize_template_script(twig);
        assert!(clean.contains("window.showNodeDetails__tpl__ = function (node)"));
        assert!(clean.contains("const map = null;"));
        assert!(clean.contains("const msg = `hello ${node}`;"));
        assert!(clean.contains("var headers = null;"));
        assert!(clean.contains("const ch = null;"));
        assert!(!clean.contains("{%"));
    }

    #[test]
    fn sanitize_template_script_handles_blade_raw_this_hbs_triple_and_erb_in_quotes() {
        let tpl = concat!(
            "let mode = {!! $user ? \"'a'\" : 'null' !!};\n",
            "const cfg = { resolve: () => @this, map: {{{fragment_map}}} };\n",
            "const el = document.getElementById('frame-<%= error_index %>');\n",
            "<%= if not @live do %>foo()<% else %>bar()<% end %>\n",
        );
        let clean = sanitize_template_script(tpl);
        assert!(clean.contains("let mode = null;"), "got: {clean}");
        assert!(clean.contains("resolve: () => null, map: null"), "got: {clean}");
        assert!(clean.contains("'frame-__tpl__'"), "got: {clean}");
        assert!(clean.contains("foo(); bar()"), "got: {clean}");
    }

    #[test]
    fn find_html_tag_close_gt_skips_erb_and_quoted_angles() {
        let tag = r#"<script nonce="<%= content_security_policy_nonce %>" data-x="a>b">console.log(1);</script>"#;
        let gt = find_html_tag_close_gt(tag).expect("close gt");
        assert_eq!(&tag[..=gt], r#"<script nonce="<%= content_security_policy_nonce %>" data-x="a>b">"#);
    }
}

fn splice_embedded_code(
    ctx: &ParseContext<'_>,
    target_parser: ParserId,
    code: &str,
    byte_offset: usize,
    line_offset: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    splice_embedded_code_with_opts(ctx, target_parser, code, byte_offset, line_offset, false, arena, out);
}

#[allow(clippy::too_many_arguments)]
fn splice_embedded_code_with_opts(
    ctx: &ParseContext<'_>,
    target_parser: ParserId,
    code: &str,
    byte_offset: usize,
    line_offset: u32,
    suppress_fragment_errors: bool,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    if let Some(registry) = ctx.registry
        && let Some(sub) = registry.get_file_parser(target_parser)
        && let Some(child_ctx) = ctx.child_embedded(code)
        && let Ok((mut child_arena, child_root)) = sub.parse_to_uast(&child_ctx)
        && let Some(doc_node) = child_arena.get(child_root)
        && let NodePayload::Document { children } = &doc_node.payload
    {
        let child_ids: Vec<NodeId> = child_arena.children_of(*children).to_vec();
        if suppress_fragment_errors {
            child_arena.syntax_errors.clear();
        }
        for cid in child_ids {
            let spliced = arena.splice_from_synthetic(
                &child_arena,
                cid,
                code,
                byte_offset,
                line_offset,
            );
            out.push(spliced);
        }
    }
}
