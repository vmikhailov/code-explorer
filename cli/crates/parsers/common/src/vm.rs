//! Pure UAST Apache Velocity template parser (`.vm`) — zero `std::fs`.
//!
//! Lowers:
//! - `#parse("...")`, `#include("...")` -> `ImportDeclaration`
//! - `#macro(name $arg1 $arg2) ... #end` -> `FunctionDeclaration` (`Macro`) + `ParameterDeclaration`
//! - `#set($var = expr)` -> `VariableDeclaration`
//! - `$obj.method(...)` / `$!{obj.method(...)}` -> `CallExpression`

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("velocity");

#[derive(Debug, Default, Clone, Copy)]
pub struct VelocityParser;

impl FileParser for VelocityParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["vm"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_velocity_to_uast(ctx.source))
    }
}

pub(crate) fn parse_velocity_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(24));
    let line_starts = compute_line_starts(source);
    let (body, base_off) = strip_utf8_bom(source);
    let cleaned = mask_velocity_comments(body);

    let mut top_kids = Vec::new();
    let mut macro_stack: Vec<(String, Vec<NodeId>, TextSpan, Vec<NodeId>)> = Vec::new();
    let mut block_depth = 0usize;

    let bytes = cleaned.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        if bytes[i] == b'#' {
            let dir_start = i;
            let rest = &cleaned[i + 1..];
            // Support optional `{directive}` syntax
            let (kw_raw, after_kw_off) = if let Some(brace_rest) = rest.strip_prefix('{') {
                if let Some(end_b) = brace_rest.find('}') {
                    (&brace_rest[..end_b], 1 + 1 + end_b + 1)
                } else {
                    ("", 1 + 1 + brace_rest.len())
                }
            } else {
                let kw_len = rest
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    .count();
                (&rest[..kw_len], 1 + kw_len)
            };

            let kw = kw_raw.trim();
            let after_kw = i + after_kw_off;
            match kw {
                "macro" => {
                    if let Some((args_str, close_off)) = extract_paren_group(&cleaned, after_kw) {
                        let sp = span_at(&line_starts, base_off + dir_start, base_off + close_off);
                        let mut parts = args_str
                            .split(|c: char| c.is_ascii_whitespace() || c == ',')
                            .filter(|s| !s.is_empty());
                        let mname = parts.next().unwrap_or("").trim();
                        if !mname.is_empty() {
                            let mut param_ids = Vec::new();
                            for p in parts {
                                let clean_p = p.trim_start_matches(['$', '!', '{']).trim_end_matches('}');
                                if !clean_p.is_empty() {
                                    let ps = arena.intern_str(clean_p);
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
                            macro_stack.push((mname.to_owned(), param_ids, sp, Vec::new()));
                        }
                        i = close_off;
                        continue;
                    }
                }
                "if" | "foreach" | "define" => {
                    if !macro_stack.is_empty() {
                        block_depth += 1;
                    }
                    if let Some((args_str, close_off)) = extract_paren_group(&cleaned, after_kw) {
                        let sp = span_at(&line_starts, base_off + dir_start, base_off + close_off);
                        let target_vec = current_out(&mut macro_stack, &mut top_kids);
                        extract_velocity_calls(args_str, sp, &mut arena, target_vec);
                        i = close_off;
                        continue;
                    }
                }
                "end" => {
                    if block_depth > 0 {
                        block_depth -= 1;
                    } else if let Some((mname, param_ids, start_sp, body_nodes)) = macro_stack.pop() {
                        let end_sp =
                            span_at(&line_starts, base_off + dir_start, base_off + after_kw);
                        let full_sp = TextSpan {
                            start_byte: start_sp.start_byte,
                            end_byte: end_sp.end_byte,
                            start_line: start_sp.start_line,
                            start_col: start_sp.start_col,
                            end_line: end_sp.end_line,
                            end_col: end_sp.end_col,
                        };
                        let fn_id = build_velocity_macro(
                            &mut arena,
                            &mname,
                            &param_ids,
                            &body_nodes,
                            full_sp,
                        );
                        current_out(&mut macro_stack, &mut top_kids).push(fn_id);
                    }
                    i = after_kw;
                    continue;
                }
                "parse" | "include" => {
                    if let Some((args_str, close_off)) = extract_paren_group(&cleaned, after_kw) {
                        let sp = span_at(&line_starts, base_off + dir_start, base_off + close_off);
                        for raw_item in args_str.split(',') {
                            let target = raw_item.trim().trim_matches(['"', '\'']);
                            if !target.is_empty() && !target.starts_with('$') {
                                let s = arena.intern_str(target);
                                current_out(&mut macro_stack, &mut top_kids).push(arena.alloc(
                                    sp,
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
                        }
                        i = close_off;
                        continue;
                    }
                }
                "set" => {
                    if let Some((args_str, close_off)) = extract_paren_group(&cleaned, after_kw) {
                        let sp = span_at(&line_starts, base_off + dir_start, base_off + close_off);
                        if let Some((lhs, rhs)) = args_str.split_once('=') {
                            let vname = lhs
                                .trim()
                                .trim_start_matches(['$', '!', '{'])
                                .trim_end_matches('}')
                                .trim();
                            if !vname.is_empty() {
                                let mut rhs_calls = Vec::new();
                                extract_velocity_calls(rhs, sp, &mut arena, &mut rhs_calls);
                                let vs = arena.intern_str(vname);
                                let is_global = macro_stack.is_empty();
                                let var_id = arena.alloc(
                                    sp,
                                    NodePayload::VariableDeclaration {
                                        name: vs,
                                        modifiers: SyntaxModifiers::PUBLIC,
                                        is_global,
                                        type_ref: None,
                                        initializer: rhs_calls.first().copied(),
                                    },
                                );
                                if let Some(&c0) = rhs_calls.first() {
                                    arena.set_parent(c0, var_id);
                                }
                                let target_vec = current_out(&mut macro_stack, &mut top_kids);
                                target_vec.push(var_id);
                                for c in rhs_calls.into_iter().skip(1) {
                                    target_vec.push(c);
                                }
                            }
                        }
                        i = close_off;
                        continue;
                    }
                }
                _ => {}
            }
        } else if bytes[i] == b'$' {
            let start = i;
            if let Some((call_end, recv, meth)) = scan_velocity_ref_call(&cleaned, i) {
                let sp = span_at(&line_starts, base_off + start, base_off + call_end);
                let rs = arena.intern_str(recv);
                let ms = arena.intern_str(meth);
                current_out(&mut macro_stack, &mut top_kids).push(arena.alloc(
                    sp,
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Method,
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: rs,
                        method: ms,
                        arguments: NodeRange::EMPTY,
                    },
                ));
                i = call_end;
                continue;
            }
        }
        i += 1;
    }

    // Flush any unclosed `#macro` gracefully
    while let Some((mname, param_ids, start_sp, body_nodes)) = macro_stack.pop() {
        let fn_id = build_velocity_macro(&mut arena, &mname, &param_ids, &body_nodes, start_sp);
        current_out(&mut macro_stack, &mut top_kids).push(fn_id);
    }

    let children = arena.push_children(&top_kids);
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

fn current_out<'a>(
    macro_stack: &'a mut [(String, Vec<NodeId>, TextSpan, Vec<NodeId>)],
    top_kids: &'a mut Vec<NodeId>,
) -> &'a mut Vec<NodeId> {
    if let Some((_, _, _, body)) = macro_stack.last_mut() {
        body
    } else {
        top_kids
    }
}

fn build_velocity_macro(
    arena: &mut UastArena,
    name: &str,
    param_ids: &[NodeId],
    body_nodes: &[NodeId],
    sp: TextSpan,
) -> NodeId {
    let ns = arena.intern_str(name);
    let params = arena.push_children(param_ids);
    let body = if body_nodes.is_empty() {
        None
    } else {
        let stmts = arena.push_children(body_nodes);
        let blk = arena.alloc(
            sp,
            NodePayload::BlockStatement {
                statements: stmts,
                has_comment: false,
            },
        );
        arena.set_parents(stmts, blk);
        Some(blk)
    };
    let fn_id = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Macro,
            name: ns,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: params,
            return_type: None,
            body,
        },
    );
    arena.set_parents(params, fn_id);
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn mask_velocity_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = vec![b' '; bytes.len()];
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'#' && bytes.get(i + 1) == Some(&b'#') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'#' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'#') {
                    i += 2;
                    break;
                }
                if bytes[i] == b'\n' {
                    out[i] = b'\n';
                }
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"#[[") {
            i += 3;
            while i < bytes.len() {
                if bytes[i..].starts_with(b"]]#") {
                    i += 3;
                    break;
                }
                if bytes[i] == b'\n' {
                    out[i] = b'\n';
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] >= 0x80 {
            let ch_len = src[i..]
                .chars()
                .next()
                .map_or(1, char::len_utf8)
                .min(bytes.len() - i);
            out[i..i + ch_len].copy_from_slice(&bytes[i..i + ch_len]);
            i += ch_len;
            continue;
        }
        out[i] = bytes[i];
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_owned())
}

fn extract_paren_group(src: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = src.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'(') {
        return None;
    }
    i += 1;
    let inner_start = i;
    let mut depth = 1usize;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < bytes.len() && depth > 0 {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + src[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && !in_dq {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    return Some((&src[inner_start..i], i + 1));
                }
            }
        }
        i += 1;
    }
    None
}

fn scan_velocity_ref_call(src: &str, dollar_pos: usize) -> Option<(usize, &str, &str)> {
    let bytes = src.as_bytes();
    let mut i = dollar_pos + 1;
    if bytes.get(i) == Some(&b'!') {
        i += 1;
    }
    let braced = bytes.get(i) == Some(&b'{');
    if braced {
        i += 1;
    }
    let ident_start = i;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
    {
        i += 1;
    }
    let ident = &src[ident_start..i];
    let (recv, meth) = ident.rsplit_once('.')?;
    if recv.is_empty() || meth.is_empty() {
        return None;
    }
    if bytes.get(i) != Some(&b'(') {
        return None;
    }
    let (_, close_off) = extract_paren_group(src, i)?;
    let end = if braced && bytes.get(close_off) == Some(&b'}') {
        close_off + 1
    } else {
        close_off
    };
    Some((end, recv, meth))
}

fn extract_velocity_calls(
    expr: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let bytes = expr.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$'
            && let Some((end, recv, meth)) = scan_velocity_ref_call(expr, i)
        {
            let rs = arena.intern_str(recv);
            let ms = arena.intern_str(meth);
            out.push(arena.alloc(
                sp,
                NodePayload::CallExpression {
                    kind: CallSyntaxKind::Method,
                    semantics: CallValueSemantics::None,
                    callee: None,
                    receiver: rs,
                    method: ms,
                    arguments: NodeRange::EMPTY,
                },
            ));
            i = end;
            continue;
        }
        i += 1;
    }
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

fn span_at(starts: &[usize], start: usize, end: usize) -> TextSpan {
    let l0 = match starts.binary_search(&start) {
        Ok(i) => i as u32,
        Err(i) => i.saturating_sub(1) as u32,
    };
    let l1 = match starts.binary_search(&end) {
        Ok(i) => i as u32,
        Err(i) => i.saturating_sub(1) as u32,
    };
    TextSpan {
        start_byte: start as u32,
        end_byte: end as u32,
        start_line: l0,
        start_col: 0,
        end_line: l1,
        end_col: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_velocity_macros_parses_includes_sets_and_calls() {
        let src = r#"
## Header comment
#* Multi-line
   comment *#
#parse("common/macros.vm")
#include("static/header.html")
#set($entityName = $table.getClassName())

#macro(renderColumn $col $prefix)
  #set($prop = $col.getJavaProperty())
  #if($col.isRequired())
    $!{validator.check($prop)}
  #end
#end
"#;
        let (arena, _) = VelocityParser
            .parse_to_uast(&ParseContext::new("templates/entity.java.vm", src))
            .expect("parse velocity");

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["common/macros.vm", "static/header.html"]);

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(fns, vec!["renderColumn"]);

        let vars: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::VariableDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(vars.contains(&"entityName"));
        assert!(vars.contains(&"prop"));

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
        assert!(calls.contains(&("table", "getClassName")));
        assert!(calls.contains(&("col", "getJavaProperty")));
        assert!(calls.contains(&("col", "isRequired")));
        assert!(calls.contains(&("validator", "check")));
    }

    #[test]
    fn handles_multibyte_utf8_comments_unparsed_blocks_and_unclosed_braces_without_panicking() {
        let src = r#"## 变量配置说明：用于生成代码
#* 多行中文注释：用户服务 *#
#[[
  包含中文的未解析块：开启 / 关闭
]]#
#parse("common/全局.vm")
#set($msg = "测试\变")
#macro(renderUser $user)
  $user.displayName()
#end
#{unclosed_utf8_变"#;
        let (arena, _) = VelocityParser
            .parse_to_uast(&ParseContext::new("templates/中文.vm", src))
            .expect("parse multibyte velocity");
        assert!(arena.nodes.iter().any(|n| matches!(
            &n.payload,
            NodePayload::FunctionDeclaration { name, .. } if arena.slice_str(*name, src) == "renderUser"
        )));
    }
}
