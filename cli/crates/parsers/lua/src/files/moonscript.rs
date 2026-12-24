//! Pure UAST MoonScript parser (`.moon`) — zero `std::fs`.
//!
//! Lowers:
//! - `import ... from require "..."` / `require "..."` -> `ImportDeclaration`
//! - `class Name [extends Base]` -> `TypeDeclaration` + `BaseTypeClause`
//! - `method: (args) =>` / `new: (args) =>` / `fn = (args) ->` -> `FunctionDeclaration` +
//!   `ParameterDeclaration` + `CallExpression`s
//! - Class fields (`prop: val`) -> `MemberDeclaration`

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span,
    strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("moonscript");

#[derive(Debug, Default, Clone, Copy)]
pub struct MoonScriptParser;

impl FileParser for MoonScriptParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["moon"]
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        lower.ends_with("_spec.moon")
            || lower.ends_with("_test.moon")
            || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_moonscript_to_uast(ctx.source))
    }
}

#[derive(Debug)]
enum MoonFrame {
    Class {
        indent: usize,
        name: String,
        mods: SyntaxModifiers,
        span: TextSpan,
        bases: Vec<NodeId>,
        members: Vec<NodeId>,
    },
    Function {
        indent: usize,
        kind: FunctionSyntaxKind,
        name: String,
        mods: SyntaxModifiers,
        span: TextSpan,
        params: Vec<NodeId>,
        calls: Vec<NodeId>,
    },
}

pub(crate) fn parse_moonscript_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let (body, base_off) = strip_utf8_bom(source);
    let mut top_kids = Vec::new();
    let mut stack: Vec<MoonFrame> = Vec::new();
    let mut in_long_comment = false;
    let mut cur_off = base_off;
    let mut line_num = 0u32;

    for raw_line in body.split_inclusive('\n') {
        let line_len = raw_line.len();
        let code = strip_moon_comment(raw_line, &mut in_long_comment);
        process_moon_line(
            code,
            cur_off,
            line_len,
            line_num,
            &mut stack,
            &mut arena,
            &mut top_kids,
        );
        cur_off += line_len;
        line_num += 1;
    }
    if cur_off < source.len() {
        let tail = &source[cur_off..];
        let code = strip_moon_comment(tail, &mut in_long_comment);
        process_moon_line(
            code,
            cur_off,
            tail.len(),
            line_num,
            &mut stack,
            &mut arena,
            &mut top_kids,
        );
    }

    while let Some(frame) = stack.pop() {
        flush_moon_frame(&mut arena, frame, &mut stack, &mut top_kids);
    }

    let children = arena.push_children(&top_kids);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: line_num.saturating_sub(1),
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

#[allow(clippy::too_many_arguments)]
fn process_moon_line(
    code: &str,
    line_start: usize,
    line_len: usize,
    line0: u32,
    stack: &mut Vec<MoonFrame>,
    arena: &mut UastArena,
    top_kids: &mut Vec<NodeId>,
) {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return;
    }
    let indent = code.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();

    while let Some(top) = stack.last() {
        let top_indent = match top {
            MoonFrame::Class { indent, .. } | MoonFrame::Function { indent, .. } => *indent,
        };
        if indent <= top_indent {
            if let Some(frame) = stack.pop() {
                flush_moon_frame(arena, frame, stack, top_kids);
            }
        } else {
            break;
        }
    }

    let sp = line_span(line_start, line_start + line_len, line0);
    let in_class = matches!(stack.last(), Some(MoonFrame::Class { .. }));
    let in_fn = matches!(stack.last(), Some(MoonFrame::Function { .. }));

    // `import x, y from require "mod"` or `import x from obj`
    if let Some(after) = trimmed.strip_prefix("import ")
        && let Some((_, from_rhs)) = after.split_once(" from ")
    {
        let rhs = from_rhs.trim();
        let target = if let Some(req_arg) = extract_require_arg(rhs) {
            req_arg
        } else {
            rhs.split_whitespace().next().unwrap_or("")
        };
        if !target.is_empty() {
            let ss = arena.intern_str(target);
            push_moon_node(
                stack,
                top_kids,
                arena.alloc(
                    sp,
                    NodePayload::ImportDeclaration {
                        source: ss,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ),
            );
        }
        return;
    }

    // `require "mod"` / `foo = require "mod"`
    if let Some(req_mod) = extract_require_arg(trimmed) {
        let ss = arena.intern_str(req_mod);
        push_moon_node(
            stack,
            top_kids,
            arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: ss,
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ),
        );
    }

    // `[export ]class Name [extends Base]`
    if !in_fn {
        let (is_export, rest_cls) = if let Some(r) = trimmed.strip_prefix("export ") {
            (true, r.trim_start())
        } else {
            (false, trimmed)
        };
        if let Some(after_cls) = rest_cls.strip_prefix("class ") {
            let (cname, base_opt) = match after_cls.split_once(" extends ") {
                Some((n, b)) => (n.trim(), Some(b.trim())),
                None => (after_cls.trim(), None),
            };
            if is_moon_ident(cname) {
                let mut bases = Vec::new();
                if let Some(bname) = base_opt
                    && !bname.is_empty()
                {
                    let bs = arena.intern_str(bname);
                    let tr = arena.alloc(
                        sp,
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: bs,
                            type_args: NodeRange::EMPTY,
                        },
                    );
                    let bt = arena.alloc(
                        sp,
                        NodePayload::BaseTypeClause {
                            type_ref: tr,
                            is_interface: false,
                        },
                    );
                    arena.set_parent(tr, bt);
                    bases.push(bt);
                }
                let mods = if is_export {
                    SyntaxModifiers::PUBLIC.union(SyntaxModifiers::EXPORT)
                } else {
                    SyntaxModifiers::PUBLIC
                };
                stack.push(MoonFrame::Class {
                    indent,
                    name: cname.to_owned(),
                    mods,
                    span: sp,
                    bases,
                    members: Vec::new(),
                });
                return;
            }
        }
    }

    // Class method (`new: (a) =>`, `render: =>`, `@find: (id) =>`)
    if in_class
        && let Some((raw_name, rhs)) = trimmed.split_once(':')
        && let Some((params_str, inline_body)) = split_moon_arrow(rhs.trim())
    {
        let clean_raw = raw_name.trim();
        let is_class_method = clean_raw.starts_with('@');
        let mname = clean_raw.trim_start_matches('@').trim();
        if is_moon_ident(mname) {
            let mut param_ids = Vec::new();
            parse_moon_params(params_str, sp, arena, &mut param_ids);
            let fkind = if mname == "new" {
                FunctionSyntaxKind::Constructor
            } else {
                FunctionSyntaxKind::Method
            };
            let mut mods = SyntaxModifiers::PUBLIC;
            if is_class_method {
                mods.insert(SyntaxModifiers::STATIC);
            }
            let mut calls = Vec::new();
            if !inline_body.is_empty() {
                extract_moon_calls(inline_body, sp, arena, &mut calls);
            }
            stack.push(MoonFrame::Function {
                indent,
                kind: fkind,
                name: mname.to_owned(),
                mods,
                span: sp,
                params: param_ids,
                calls,
            });
            return;
        }
    }

    // Top-level / local function (`[export ]fn = (args) ->` or `=>`)
    if !in_class
        && !in_fn
        && let Some((lhs, rhs)) = trimmed.split_once('=')
        && let Some((params_str, inline_body)) = split_moon_arrow(rhs.trim())
    {
        let (is_export, lhs_clean) = if let Some(r) = lhs.trim().strip_prefix("export ") {
            (true, r.trim())
        } else {
            (false, lhs.trim())
        };
        let fname = lhs_clean.trim_start_matches("local ").trim();
        if is_moon_ident(fname) {
            let mut param_ids = Vec::new();
            parse_moon_params(params_str, sp, arena, &mut param_ids);
            let mut mods = SyntaxModifiers::PUBLIC;
            if is_export {
                mods.insert(SyntaxModifiers::EXPORT);
            }
            let mut calls = Vec::new();
            if !inline_body.is_empty() {
                extract_moon_calls(inline_body, sp, arena, &mut calls);
            }
            stack.push(MoonFrame::Function {
                indent,
                kind: FunctionSyntaxKind::Function,
                name: fname.to_owned(),
                mods,
                span: sp,
                params: param_ids,
                calls,
            });
            return;
        }
    }

    // Class field (`prop: value`)
    if in_class
        && let Some((lhs, _)) = trimmed.split_once(':')
    {
        let fname = lhs.trim().trim_start_matches('@');
        if is_moon_ident(fname) {
            let ns = arena.intern_str(fname);
            push_moon_node(
                stack,
                top_kids,
                arena.alloc(
                    sp,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name: ns,
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: None,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                ),
            );
            return;
        }
    }

    // Calls inside functions or top-level
    let mut calls = Vec::new();
    extract_moon_calls(trimmed, sp, arena, &mut calls);
    for c in calls {
        push_moon_node(stack, top_kids, c);
    }
}

fn flush_moon_frame(
    arena: &mut UastArena,
    frame: MoonFrame,
    stack: &mut [MoonFrame],
    top_kids: &mut Vec<NodeId>,
) {
    match frame {
        MoonFrame::Class {
            name,
            mods,
            span,
            bases,
            members,
            ..
        } => {
            let ns = arena.intern_str(&name);
            let bts = arena.push_children(&bases);
            let mems = arena.push_children(&members);
            let ty = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Class,
                    name: ns,
                    modifiers: mods,
                    annotations: NodeRange::EMPTY,
                    base_types: bts,
                    members: mems,
                },
            );
            arena.set_parents(bts, ty);
            arena.set_parents(mems, ty);
            push_moon_node(stack, top_kids, ty);
        }
        MoonFrame::Function {
            kind,
            name,
            mods,
            span,
            params,
            calls,
            ..
        } => {
            let ns = arena.intern_str(&name);
            let prms = arena.push_children(&params);
            let body = if calls.is_empty() {
                None
            } else {
                let stmts = arena.push_children(&calls);
                let blk = arena.alloc(
                    span,
                    NodePayload::BlockStatement {
                        statements: stmts,
                        has_comment: false,
                    },
                );
                arena.set_parents(stmts, blk);
                Some(blk)
            };
            let fn_id = arena.alloc(
                span,
                NodePayload::FunctionDeclaration {
                    kind,
                    name: ns,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: mods,
                    annotations: NodeRange::EMPTY,
                    parameters: prms,
                    return_type: None,
                    body,
                },
            );
            arena.set_parents(prms, fn_id);
            if let Some(b) = body {
                arena.set_parent(b, fn_id);
            }
            push_moon_node(stack, top_kids, fn_id);
        }
    }
}

fn push_moon_node(stack: &mut [MoonFrame], top_kids: &mut Vec<NodeId>, node: NodeId) {
    for f in stack.iter_mut().rev() {
        match f {
            MoonFrame::Function { calls, .. } => {
                calls.push(node);
                return;
            }
            MoonFrame::Class { members, .. } => {
                members.push(node);
                return;
            }
        }
    }
    top_kids.push(node);
}

fn extract_require_arg(s: &str) -> Option<&str> {
    let pos = s.find("require")?;
    let after = &s[pos + "require".len()..];
    if !after.starts_with([' ', '\t', '(']) {
        return None;
    }
    let rest = after.trim_start_matches([' ', '\t', '(']);
    let q = rest.bytes().next()?;
    if q != b'"' && q != b'\'' {
        return None;
    }
    let inner = &rest[1..];
    let end = inner.find(q as char)?;
    let target = &inner[..end];
    (!target.is_empty()).then_some(target)
}

fn split_moon_arrow(rhs: &str) -> Option<(&str, &str)> {
    // `(a, b) => body` or `(a, b) -> body` or `=> body` or `-> body`
    if let Some(rest) = rhs.strip_prefix("=>") {
        return Some(("", rest.trim()));
    }
    if let Some(rest) = rhs.strip_prefix("->") {
        return Some(("", rest.trim()));
    }
    if rhs.starts_with('(')
        && let Some(close) = rhs.find(')')
    {
        let after = rhs[close + 1..].trim_start();
        if let Some(rest) = after.strip_prefix("=>").or_else(|| after.strip_prefix("->")) {
            return Some((&rhs[1..close], rest.trim()));
        }
    }
    None
}

fn parse_moon_params(
    params_raw: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    for p in params_raw.split(',') {
        let lhs = p.split('=').next().unwrap_or("").trim();
        let clean = lhs.trim_start_matches('@');
        if clean.is_empty() {
            continue;
        }
        let mode = if clean == "..." {
            ParameterPassingMode::VariadicArgs
        } else {
            ParameterPassingMode::Value
        };
        let ns = arena.intern_str(clean);
        out.push(arena.alloc(
            sp,
            NodePayload::ParameterDeclaration {
                name: ns,
                modifiers: SyntaxModifiers::NONE,
                passing_mode: mode,
                type_ref: None,
                default_value: None,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        ));
    }
}

fn extract_moon_calls(code: &str, sp: TextSpan, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let bytes = code.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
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
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.' | b'\\'))
            {
                i += 1;
            }
            let ident = &code[start..i];
            if i < bytes.len()
                && bytes[i] == b'('
                && !matches!(ident, "if" | "unless" | "for" | "while" | "switch" | "when" | "return" | "require")
            {
                let (recv, meth) = match ident.rsplit_once(['.', '\\']) {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                if !meth.is_empty() {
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
                }
            }
            continue;
        }
        i += 1;
    }
}

fn strip_moon_comment<'a>(raw: &'a str, in_long: &mut bool) -> &'a str {
    if *in_long {
        if let Some(end) = raw.find("]]") {
            *in_long = false;
            return &raw[end + 2..];
        }
        return "";
    }
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + raw[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && !in_dq && bytes[i..].starts_with(b"--[[") {
            if let Some(_end) = raw[i + 4..].find("]]") {
                // Single-line `--[[ ... ]]`
                return &raw[..i];
            }
            *in_long = true;
            return &raw[..i];
        } else if !in_sq && !in_dq && b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            return &raw[..i];
        } else if b >= 0x80 {
            i += raw[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        i += 1;
    }
    raw
}

fn is_moon_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_moonscript_imports_classes_methods_and_functions() {
        let src = r#"
lapis = require "lapis"
import Widget from require "lapis.html"

class Application extends Widget
  new: (@app) =>
    @init_routes()

  @find_route: (name) =>
    lookup_route(name)

  render: =>
    render_layout(@app)

export build_app = (cfg) ->
  Application(cfg)
"#;
        let (arena, _) = MoonScriptParser
            .parse_to_uast(&ParseContext::new("lapis/application.moon", src))
            .expect("parse moonscript");

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["lapis", "lapis.html"]);

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(types, vec!["Application"]);

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"new"));
        assert!(fns.contains(&"find_route"));
        assert!(fns.contains(&"render"));
        assert!(fns.contains(&"build_app"));

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"init_routes"));
        assert!(calls.contains(&"lookup_route"));
        assert!(calls.contains(&"render_layout"));
        assert!(calls.contains(&"Application"));
    }
}
