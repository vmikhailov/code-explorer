//! Pure UAST Haml template parser (`.haml`) — zero `std::fs`.
//!
//! Lowers:
//! - `render '...'` / `render partial: '...'` -> `ImportDeclaration` + `CallExpression`
//! - `- def ...` -> `FunctionDeclaration`
//! - `- <ruby>` / `= <ruby>` / `%tag= <ruby>` expressions -> `CallExpression`
//! - `%form{action: "...", method: "..."}` / `%form(action="..." method="...")` -> `CallExpression`
//! - Embedded filters (`:ruby`, `:javascript`) -> delegated via `ctx.registry` (or structural calls)

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span,
    strip_utf8_bom, subslice_offset,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("haml");

#[derive(Debug, Default, Clone, Copy)]
pub struct HamlParser;

impl FileParser for HamlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["haml"]
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        8
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_haml_to_uast(ctx))
    }
}

fn parse_haml_to_uast(ctx: &ParseContext<'_>) -> (UastArena, NodeId) {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 32).max(24));
    let mut top_kids = Vec::new();
    let (body, base_off) = strip_utf8_bom(source);

    let lines: Vec<(usize, &str)> = collect_lines(body, base_off);
    let mut i = 0usize;

    while i < lines.len() {
        let (line_start, raw_line) = lines[i];
        let indent = leading_indent(raw_line);
        let trimmed = raw_line.trim();
        let line0 = i as u32;
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Skip Haml silent comments (`-#`) or HTML comments (`/`) and their indented blocks
        if trimmed.starts_with("-#") || trimmed == "/" || trimmed.starts_with("/ ") {
            i += 1;
            while i < lines.len() {
                let next_t = lines[i].1.trim();
                if next_t.is_empty() || leading_indent(lines[i].1) > indent {
                    i += 1;
                } else {
                    break;
                }
            }
            continue;
        }

        // Embedded filter `:javascript`, `:ruby`, `:coffeescript`, `:css`, `:scss`, `:markdown`
        if let Some(filter_name) = trimmed.strip_prefix(':')
            && filter_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            let filter_low = filter_name.to_ascii_lowercase();
            let block_start_line = i + 1;
            i += 1;
            let mut block_lines = Vec::new();
            while i < lines.len() {
                let (_, l) = lines[i];
                if l.trim().is_empty() {
                    block_lines.push("");
                    i += 1;
                } else if leading_indent(l) > indent {
                    let after_indent = l.get(indent..).unwrap_or("");
                    let dedented = after_indent
                        .strip_prefix("  ")
                        .or_else(|| after_indent.strip_prefix('\t'))
                        .unwrap_or_else(|| after_indent.trim_start());
                    block_lines.push(dedented);
                    i += 1;
                } else {
                    break;
                }
            }
            if !block_lines.is_empty() {
                let block_src = block_lines.join("\n");
                let sp = line_span(line_start, line_start + raw_line.len(), line0);
                if filter_low == "ruby" {
                    if !delegate_filter_block(
                        ctx,
                        ParserId("ruby"),
                        &block_src,
                        sp,
                        &mut arena,
                        &mut top_kids,
                    ) {
                        for (off_idx, bl) in block_lines.iter().enumerate() {
                            extract_haml_ruby_expr(
                                bl,
                                line_span(line_start, line_start + raw_line.len(), (block_start_line + off_idx) as u32),
                                &mut arena,
                                &mut top_kids,
                            );
                        }
                    }
                } else if filter_low == "javascript" {
                    if !delegate_filter_block(
                        ctx,
                        ParserId("typescript"),
                        &block_src,
                        sp,
                        &mut arena,
                        &mut top_kids,
                    ) {
                        extract_simple_calls(&block_src, sp, &mut arena, &mut top_kids);
                    }
                }
            }
            continue;
        }

        let sp = line_span(line_start, line_start + raw_line.len(), line0);

        // Silent Ruby line (`- ...`) or buffered Ruby line (`= ...`, `!= ...`, `&= ...`, `~ ...`, `== ...`)
        if let Some(ruby_code) = strip_haml_ruby_prefix(trimmed) {
            extract_haml_ruby_expr(ruby_code, sp, &mut arena, &mut top_kids);
            i += 1;
            continue;
        }

        // Haml tag `%tag#id.cls{...}(...)` optionally followed by `= ruby_expr`
        if trimmed.starts_with('%') || trimmed.starts_with('.') || trimmed.starts_with('#') {
            if trimmed.starts_with("%form") {
                extract_haml_form_action(trimmed, sp, &mut arena, &mut top_kids);
            }
            if let Some(ruby_expr) = extract_inline_tag_ruby(trimmed) {
                extract_haml_ruby_expr(ruby_expr, sp, &mut arena, &mut top_kids);
            }
        }

        i += 1;
    }

    let children = arena.push_children(&top_kids);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: lines.len().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

fn delegate_filter_block(
    ctx: &ParseContext<'_>,
    parser_id: ParserId,
    block_src: &str,
    _sp: TextSpan,
    target_arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) -> bool {
    let Some(reg) = ctx.registry else {
        return false;
    };
    let Some(parser) = reg.get_file_parser(parser_id) else {
        return false;
    };
    let Some(child_ctx) = ctx.child_embedded(block_src) else {
        return false;
    };
    let Ok((sub_arena, _sub_root)) = parser.parse_to_uast(&child_ctx) else {
        return false;
    };
    // Harvest top-level declarations/calls as interned UAST nodes into `target_arena`.
    for node in &sub_arena.nodes {
        match &node.payload {
            NodePayload::ImportDeclaration { source, .. } => {
                let s = sub_arena.slice_str(*source, block_src);
                if !s.is_empty() {
                    let is = target_arena.intern_str(s);
                    out.push(target_arena.alloc(
                        node.span,
                        NodePayload::ImportDeclaration {
                            source: is,
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
                }
            }
            NodePayload::FunctionDeclaration { name, kind, .. } => {
                let n = sub_arena.slice_str(*name, block_src);
                if !n.is_empty() {
                    let ns = target_arena.intern_str(n);
                    out.push(target_arena.alloc(
                        node.span,
                        NodePayload::FunctionDeclaration {
                            kind: *kind,
                            name: ns,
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
            NodePayload::CallExpression {
                kind,
                receiver,
                method,
                ..
            } => {
                let r = sub_arena.slice_str(*receiver, block_src);
                let m = sub_arena.slice_str(*method, block_src);
                if !m.is_empty() {
                    let rs = if r.is_empty() {
                        SourceSlice::EMPTY
                    } else {
                        target_arena.intern_str(r)
                    };
                    let ms = target_arena.intern_str(m);
                    out.push(target_arena.alloc(
                        node.span,
                        NodePayload::CallExpression {
                            kind: *kind,
                            semantics: CallValueSemantics::None,
                            callee: None,
                            receiver: rs,
                            method: ms,
                            arguments: NodeRange::EMPTY,
                        },
                    ));
                }
            }
            _ => {}
        }
    }
    true
}

fn strip_haml_ruby_prefix(trimmed: &str) -> Option<&str> {
    if let Some(rest) = trimmed.strip_prefix("- ") {
        return Some(rest.trim());
    }
    for pref in ["!= ", "&= ", "== ", "= ", "~ "] {
        if let Some(rest) = trimmed.strip_prefix(pref) {
            return Some(rest.trim());
        }
    }
    if trimmed.starts_with('-') && !trimmed.starts_with("-#") {
        return Some(trimmed[1..].trim());
    }
    if trimmed.starts_with('=') {
        return Some(trimmed.trim_start_matches(['=', ' ']));
    }
    None
}

fn extract_inline_tag_ruby(trimmed: &str) -> Option<&str> {
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    let mut brace = 0usize;
    let mut paren = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + trimmed[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && !in_dq {
            match b {
                b'{' => brace += 1,
                b'}' => brace = brace.saturating_sub(1),
                b'(' => paren += 1,
                b')' => paren = paren.saturating_sub(1),
                b'=' if brace == 0 && paren == 0 => {
                    let rest = trimmed[i + 1..].trim_start_matches(['=', ' ']);
                    if !rest.is_empty() {
                        return Some(rest);
                    }
                    return None;
                }
                b' ' | b'\t' if brace == 0 && paren == 0 => return None,
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn extract_haml_ruby_expr(
    ruby: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let trimmed = ruby.trim();
    if trimmed.is_empty() || trimmed == "end" || trimmed == "else" {
        return;
    }

    // `def method_name(a, b)`
    if let Some(after) = trimmed.strip_prefix("def ") {
        let fname = after
            .split(['(', ' ', '\t'])
            .next()
            .unwrap_or("")
            .trim();
        if !fname.is_empty() {
            let mut param_ids = Vec::new();
            if let Some(open) = after.find('(')
                && let Some(close) = after[open + 1..].find(')')
            {
                for p in after[open + 1..open + 1 + close].split(',') {
                    let pname = p.split('=').next().unwrap_or("").trim().trim_start_matches(['*', '&']);
                    if !pname.is_empty() {
                        let ps = arena.intern_str(pname);
                        param_ids.push(arena.alloc(
                            sp,
                            NodePayload::ParameterDeclaration {
                                name: ps,
                                modifiers: SyntaxModifiers::NONE,
                                passing_mode: ParameterPassingMode::Value,
                                type_ref: None,
                                default_value: None,
                                pattern: None,
                                annotations: NodeRange::EMPTY,
                            },
                        ));
                    }
                }
            }
            let params = arena.push_children(&param_ids);
            let ns = arena.intern_str(fname);
            let fn_id = arena.alloc(
                sp,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name: ns,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: params,
                    return_type: None,
                    body: None,
                },
            );
            arena.set_parents(params, fn_id);
            out.push(fn_id);
        }
        return;
    }

    // Partial rendering: `render 'shared/header'`, `render partial: "cards/item"`
    if trimmed.starts_with("render ") || trimmed.starts_with("render(") {
        if let Some(partial_name) = extract_first_quoted(trimmed) {
            let ps = arena.intern_str(partial_name);
            out.push(arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: ps,
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    }

    extract_simple_calls(trimmed, sp, arena, out);
}

fn extract_haml_form_action(
    line: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let action = extract_ruby_or_html_attr(line, "action");
    let method = extract_ruby_or_html_attr(line, "method").unwrap_or("POST");
    if let Some(url) = action
        && !url.is_empty()
    {
        let vs = arena.intern_str(url);
        let lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: vs,
            },
        );
        let arg = arena.alloc(
            sp,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(lit),
            },
        );
        arena.set_parent(lit, arg);
        let args = arena.push_children(&[arg]);
        let ms = arena.intern_str(&method.to_ascii_uppercase());
        let call = arena.alloc(
            sp,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: ms,
                arguments: args,
            },
        );
        arena.set_parents(args, call);
        out.push(call);
    }
}

fn extract_ruby_or_html_attr<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    for pat in [format!("{key}:"), format!("{key}=")] {
        if let Some(pos) = line.find(&pat) {
            let after = line[pos + pat.len()..].trim_start();
            if let Some(q) = extract_first_quoted(after) {
                return Some(q);
            }
        }
    }
    None
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    for (idx, b) in s.bytes().enumerate() {
        if b == b'\'' || b == b'"' {
            let rest = &s[idx + 1..];
            if let Some(end) = rest.find(b as char) {
                return Some(&rest[..end]);
            }
            return None;
        }
    }
    None
}

fn extract_simple_calls(
    code: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let bytes = code.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut emitted_any = false;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + code[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
            i += 1;
            continue;
        }
        if !in_dq && b == b'\'' {
            in_sq = !in_sq;
            i += 1;
            continue;
        }
        if !in_sq && !in_dq && (b.is_ascii_alphabetic() || b == b'_') {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.' | b'?' | b'!'))
            {
                i += 1;
            }
            let ident = &code[start..i];
            let mut j = i;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let has_paren = j < bytes.len() && bytes[j] == b'(';
            let is_cmd_call = start == 0
                && j < bytes.len()
                && !matches!(ident, "if" | "unless" | "elsif" | "else" | "case" | "when" | "while" | "for" | "return" | "def");
            if (has_paren || is_cmd_call) && !ident.is_empty() {
                let (recv, meth) = match ident.rsplit_once('.') {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                if !meth.is_empty() && !matches!(meth, "if" | "unless" | "each" | "do") {
                    let rs = if recv.is_empty() {
                        SourceSlice::EMPTY
                    } else {
                        arena.intern_str(recv)
                    };
                    let ms = arena.intern_str(meth);
                    out.push(arena.alloc(
                        sp,
                        NodePayload::CallExpression {
                            kind: if recv.is_empty() {
                                CallSyntaxKind::Function
                            } else {
                                CallSyntaxKind::Method
                            },
                            semantics: CallValueSemantics::None,
                            callee: None,
                            receiver: rs,
                            method: ms,
                            arguments: NodeRange::EMPTY,
                        },
                    ));
                    emitted_any = true;
                }
            }
            continue;
        }
        i += 1;
    }
    let _ = emitted_any;
}

fn collect_lines<'a>(body: &'a str, base_off: usize) -> Vec<(usize, &'a str)> {
    let mut out = Vec::new();
    let mut cur = 0usize;
    for raw in body.split_inclusive('\n') {
        let off = base_off + subslice_offset(body, raw);
        out.push((off, raw));
        cur += raw.len();
    }
    if cur < body.len() {
        out.push((base_off + cur, &body[cur..]));
    }
    out
}

fn leading_indent(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ' || *b == b'\t').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_haml_partials_ruby_expressions_forms_and_filters() {
        let src = r#"
-# Page header comment
%h1= page_title(@account)
= render 'shared/navbar'
%div.card= render partial: "accounts/summary"
%form{action: "/accounts/update", method: "post"}
  - @items.each do |item|
    %p= format_item(item)

:javascript
  analytics.track("viewed");

:ruby
  helper_fn("ok")
"#;
        let (arena, _) = HamlParser
            .parse_to_uast(&ParseContext::new("app/views/accounts/show.html.haml", src))
            .expect("parse haml");

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["shared/navbar", "accounts/summary"]);

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression {
                    receiver, method, ..
                } => Some((arena.slice_str(*receiver, src), arena.slice_str(*method, src))),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&("", "page_title")));
        assert!(calls.contains(&("", "render")));
        assert!(calls.contains(&("", "POST")));
        assert!(calls.contains(&("", "format_item")));
        assert!(calls.contains(&("analytics", "track")));
        assert!(calls.contains(&("", "helper_fn")));
    }

    #[test]
    fn indented_filter_with_empty_blank_line_does_not_panic() {
        let src = "%div\n  :ruby\n\n    puts 1\n  :javascript\n \n    track(\"ok\")\n";
        let (arena, _) = HamlParser
            .parse_to_uast(&ParseContext::new("app/views/blank.html.haml", src))
            .expect("parse indented filter with blank line");
        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"puts"));
        assert!(calls.contains(&"track"));
    }
}
