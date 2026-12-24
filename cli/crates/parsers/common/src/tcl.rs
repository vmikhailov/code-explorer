//! Pure UAST Tcl parser (`.tcl`) — zero `std::fs`.
//!
//! Lowers:
//! - `package require` / `source` -> `ImportDeclaration`
//! - `package provide` / `namespace eval` -> `NamespaceDeclaration`
//! - `oo::class create` / `itcl::class` -> `TypeDeclaration`
//! - `proc` / `method` / `constructor` / `destructor` -> `FunctionDeclaration` + `ParameterDeclaration`
//! - Top-level `set` / `variable` -> `VariableDeclaration`
//! - Command & `[subcommand ...]` invocations -> `CallExpression`

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, strip_utf8_bom,
    subslice_offset,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("tcl");

#[derive(Debug, Default, Clone, Copy)]
pub struct TclParser;

impl FileParser for TclParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["tcl"]
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with(".test.tcl") || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_tcl_to_uast(ctx.source))
    }
}

pub(crate) fn parse_tcl_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let line_starts = compute_line_starts(source);
    let (body, base_off) = strip_utf8_bom(source);
    let mut top_kids = Vec::new();

    parse_tcl_block(
        source,
        body,
        base_off,
        &line_starts,
        false,
        &mut arena,
        &mut top_kids,
    );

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

#[derive(Debug, Clone, Copy)]
struct TclWord<'a> {
    raw: &'a str,
    inner: &'a str,
    start: usize,
    end: usize,
}

fn parse_tcl_block(
    full_source: &str,
    block: &str,
    block_offset: usize,
    line_starts: &[usize],
    in_proc: bool,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let commands = split_tcl_commands(block, block_offset);
    for (cmd_start, cmd_end, words) in commands {
        if words.is_empty() {
            continue;
        }
        let sp = span_at(line_starts, cmd_start, cmd_end);
        let cmd = words[0].inner;

        if cmd == "proc" && words.len() >= 4 && !in_proc {
            let fn_node = lower_tcl_proc(
                full_source,
                &words[1],
                &words[2],
                &words[3],
                sp,
                line_starts,
                FunctionSyntaxKind::Function,
                arena,
            );
            out.push(fn_node);
            continue;
        }

        if matches!(cmd, "method" | "constructor" | "destructor") && words.len() >= 3 && !in_proc {
            let (name_word, params_word, body_word) = if cmd == "method" && words.len() >= 4 {
                (&words[1], &words[2], &words[3])
            } else if cmd == "constructor" && words.len() >= 3 {
                (&words[0], &words[1], &words[2])
            } else if cmd == "destructor" && words.len() >= 2 {
                let empty_params = TclWord {
                    raw: "",
                    inner: "",
                    start: words[0].start,
                    end: words[0].end,
                };
                out.push(lower_tcl_proc(
                    full_source,
                    &words[0],
                    &empty_params,
                    &words[1],
                    sp,
                    line_starts,
                    FunctionSyntaxKind::Destructor,
                    arena,
                ));
                continue;
            } else {
                continue;
            };
            let kind = if cmd == "constructor" {
                FunctionSyntaxKind::Constructor
            } else {
                FunctionSyntaxKind::Method
            };
            out.push(lower_tcl_proc(
                full_source,
                name_word,
                params_word,
                body_word,
                sp,
                line_starts,
                kind,
                arena,
            ));
            continue;
        }

        if cmd == "namespace" && words.len() >= 4 && words[1].inner == "eval" && !in_proc {
            let ns_name = words[2].inner.trim_start_matches("::");
            if !ns_name.is_empty() {
                let mut ns_kids = Vec::new();
                let body_w = words[3];
                let inner_off = subslice_offset(full_source, body_w.inner);
                parse_tcl_block(
                    full_source,
                    body_w.inner,
                    inner_off,
                    line_starts,
                    false,
                    arena,
                    &mut ns_kids,
                );
                let kids_range = arena.push_children(&ns_kids);
                let name_slice = arena.intern_str(ns_name);
                let ns_id = arena.alloc(
                    sp,
                    NodePayload::NamespaceDeclaration {
                        name: name_slice,
                        modifiers: SyntaxModifiers::PUBLIC,
                        is_file_scoped: false,
                        children: kids_range,
                    },
                );
                arena.set_parents(kids_range, ns_id);
                out.push(ns_id);
            }
            continue;
        }

        if (cmd == "oo::class" || cmd == "itcl::class") && words.len() >= 3 && !in_proc {
            let (name_idx, body_idx) = if words[1].inner == "create" && words.len() >= 4 {
                (2, 3)
            } else {
                (1, 2)
            };
            let cname = words[name_idx].inner.trim_start_matches("::");
            if !cname.is_empty() {
                let mut members = Vec::new();
                let body_w = words[body_idx];
                let inner_off = subslice_offset(full_source, body_w.inner);
                parse_tcl_block(
                    full_source,
                    body_w.inner,
                    inner_off,
                    line_starts,
                    false,
                    arena,
                    &mut members,
                );
                let mem_range = arena.push_children(&members);
                let name_slice = arena.intern_str(cname);
                let ty = arena.alloc(
                    sp,
                    NodePayload::TypeDeclaration {
                        kind: ce_uast::TypeSyntaxKind::Class,
                        name: name_slice,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        base_types: NodeRange::EMPTY,
                        members: mem_range,
                    },
                );
                arena.set_parents(mem_range, ty);
                out.push(ty);
            }
            continue;
        }

        if cmd == "package" && words.len() >= 3 {
            let sub = words[1].inner;
            if sub == "require" {
                let pkg_idx = if words[2].inner == "-exact" && words.len() >= 4 {
                    3
                } else {
                    2
                };
                let pkg = words[pkg_idx].inner;
                if !pkg.is_empty() && !pkg.starts_with('$') {
                    let s = arena.intern_str(pkg);
                    out.push(arena.alloc(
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
                continue;
            }
            if sub == "provide" {
                let pkg = words[2].inner;
                if !pkg.is_empty() {
                    let s = arena.intern_str(pkg);
                    out.push(arena.alloc(
                        sp,
                        NodePayload::NamespaceDeclaration {
                            name: s,
                            modifiers: SyntaxModifiers::PUBLIC,
                            is_file_scoped: true,
                            children: NodeRange::EMPTY,
                        },
                    ));
                }
                continue;
            }
        }

        if cmd == "source" && words.len() >= 2 {
            let target = words[1].inner;
            if !target.is_empty() && !target.starts_with('[') {
                let s = arena.intern_str(target);
                out.push(arena.alloc(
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
            continue;
        }

        if (cmd == "set" || cmd == "variable") && words.len() >= 2 && !in_proc {
            let var = words[1].inner.trim_start_matches("::");
            if !var.is_empty() && !var.contains(['$', '[']) {
                let s = arena.intern_str(var);
                out.push(arena.alloc(
                    sp,
                    NodePayload::VariableDeclaration {
                        name: s,
                        modifiers: SyntaxModifiers::PUBLIC,
                        is_global: true,
                        type_ref: None,
                        initializer: None,
                    },
                ));
            }
        }

        // Control-flow recursion on braced sub-blocks (`if`, `foreach`, `while`, `for`, `catch`, `try`)
        if is_tcl_control_flow(cmd) {
            for w in words.iter().skip(1) {
                if w.raw.starts_with('{') && w.inner.contains('\n') {
                    let inner_off = subslice_offset(full_source, w.inner);
                    parse_tcl_block(
                        full_source,
                        w.inner,
                        inner_off,
                        line_starts,
                        in_proc,
                        arena,
                        out,
                    );
                } else {
                    extract_bracket_calls(full_source, w.raw, line_starts, arena, out);
                }
            }
            continue;
        }

        // Emit command call + any `[nested ...]` calls inside arguments
        if in_proc || !is_tcl_builtin_noise(cmd) {
            emit_tcl_call(cmd, &words[1..], sp, arena, out);
        }
        for w in words.iter().skip(1) {
            extract_bracket_calls(full_source, w.raw, line_starts, arena, out);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_tcl_proc(
    full_source: &str,
    name_w: &TclWord<'_>,
    params_w: &TclWord<'_>,
    body_w: &TclWord<'_>,
    sp: TextSpan,
    line_starts: &[usize],
    kind: FunctionSyntaxKind,
    arena: &mut UastArena,
) -> NodeId {
    let clean_name = name_w.inner.trim_start_matches("::");
    let name_slice = arena.intern_str(clean_name);

    let mut param_ids = Vec::new();
    let param_off = subslice_offset(full_source, params_w.inner);
    let param_words = split_tcl_words_flat(params_w.inner, param_off);
    for pw in param_words {
        // Parameter may be `name` or `{name default}`
        let pname = if pw.raw.starts_with('{') {
            pw.inner.split_whitespace().next().unwrap_or("")
        } else {
            pw.inner
        };
        if pname.is_empty() {
            continue;
        }
        let p_slice = arena.intern_str(pname);
        let p_sp = span_at(line_starts, pw.start, pw.end);
        let mode = if pname == "args" {
            ParameterPassingMode::VariadicArgs
        } else {
            ParameterPassingMode::Value
        };
        param_ids.push(arena.alloc(
            p_sp,
            NodePayload::ParameterDeclaration {
                name: p_slice,
                modifiers: SyntaxModifiers::NONE,
                passing_mode: mode,
                type_ref: None,
                default_value: None,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        ));
    }
    let param_range = arena.push_children(&param_ids);

    let mut body_stmts = Vec::new();
    let body_off = subslice_offset(full_source, body_w.inner);
    parse_tcl_block(
        full_source,
        body_w.inner,
        body_off,
        line_starts,
        true,
        arena,
        &mut body_stmts,
    );
    let body_id = if body_stmts.is_empty() {
        None
    } else {
        let stmts = arena.push_children(&body_stmts);
        let body_sp = span_at(line_starts, body_w.start, body_w.end);
        let blk = arena.alloc(
            body_sp,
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
            kind,
            name: name_slice,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: param_range,
            return_type: None,
            body: body_id,
        },
    );
    arena.set_parents(param_range, fn_id);
    if let Some(b) = body_id {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn emit_tcl_call(
    cmd: &str,
    args: &[TclWord<'_>],
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let clean = cmd.trim_start_matches("::");
    if clean.is_empty() || clean.starts_with('$') || clean.starts_with('#') {
        return;
    }
    let (recv, meth) = match clean.rsplit_once("::") {
        Some((r, m)) => (r, m),
        None => ("", clean),
    };
    let mut arg_ids = Vec::new();
    for w in args.iter().take(6) {
        if !w.inner.is_empty() && !w.inner.starts_with('[') && !w.inner.starts_with('$') {
            let v = arena.intern_str(w.inner);
            let lit = arena.alloc(
                sp,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: v,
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
            arg_ids.push(arg);
        }
    }
    let arg_range = arena.push_children(&arg_ids);
    let rs = if recv.is_empty() {
        SourceSlice::EMPTY
    } else {
        arena.intern_str(recv)
    };
    let ms = arena.intern_str(meth);
    let call = arena.alloc(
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
            arguments: arg_range,
        },
    );
    arena.set_parents(arg_range, call);
    out.push(call);
}

fn extract_bracket_calls(
    full_source: &str,
    raw: &str,
    line_starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 1 + raw[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if bytes[i] == b'[' {
            let start = i + 1;
            let mut depth = 1usize;
            i += 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'\\' {
                    i += 1 + raw[i + 1..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                if bytes[i] == b'[' {
                    depth += 1;
                } else if bytes[i] == b']' {
                    depth -= 1;
                    if depth == 0 {
                        let inner = &raw[start..i];
                        let off = subslice_offset(full_source, inner);
                        parse_tcl_block(full_source, inner, off, line_starts, true, arena, out);
                        break;
                    }
                }
                i += 1;
            }
        }
        i += 1;
    }
}

fn is_tcl_control_flow(cmd: &str) -> bool {
    matches!(
        cmd,
        "if" | "elseif" | "else" | "for" | "foreach" | "while" | "switch" | "catch" | "try"
    )
}

fn is_tcl_builtin_noise(cmd: &str) -> bool {
    matches!(
        cmd,
        "set"
            | "unset"
            | "variable"
            | "global"
            | "upvar"
            | "uplevel"
            | "return"
            | "break"
            | "continue"
            | "expr"
            | "incr"
            | "append"
            | "lappend"
            | "list"
            | "llength"
            | "lindex"
            | "lrange"
            | "lsort"
            | "lsearch"
            | "string"
            | "dict"
            | "array"
            | "format"
            | "scan"
            | "split"
            | "join"
            | "regexp"
            | "regsub"
            | "puts"
            | "error"
            | "info"
            | "rename"
            | "namespace"
            | "eval"
    )
}

fn split_tcl_commands<'a>(
    src: &'a str,
    base_offset: usize,
) -> Vec<(usize, usize, Vec<TclWord<'a>>)> {
    let mut cmds = Vec::new();
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        // Skip whitespace and empty newlines/semicolons between commands
        while i < len
            && (bytes[i] == b' '
                || bytes[i] == b'\t'
                || bytes[i] == b'\r'
                || bytes[i] == b'\n'
                || bytes[i] == b';')
        {
            i += 1;
        }
        if i >= len {
            break;
        }
        // Comment at command start
        if bytes[i] == b'#' {
            while i < len && bytes[i] != b'\n' {
                if bytes[i] == b'\\' && i + 1 < len && bytes[i + 1] == b'\n' {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            continue;
        }

        let cmd_start = base_offset + i;
        let mut words = Vec::new();
        while i < len {
            while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
                i += 1;
            }
            if i < len && bytes[i] == b'\\' && (bytes.get(i + 1) == Some(&b'\n') || (bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n'))) {
                i += if bytes.get(i + 1) == Some(&b'\r') { 3 } else { 2 };
                continue;
            }
            if i >= len || bytes[i] == b'\n' || bytes[i] == b'\r' || bytes[i] == b';' {
                break;
            }
            let w_start = i;
            if bytes[i] == b'{' {
                let mut depth = 1usize;
                i += 1;
                let inner_start = i;
                while i < len && depth > 0 {
                    if bytes[i] == b'\\' {
                        i += 1 + src[i + 1..].chars().next().map_or(0, char::len_utf8);
                        continue;
                    }
                    if bytes[i] == b'{' {
                        depth += 1;
                    } else if bytes[i] == b'}' {
                        depth -= 1;
                        if depth == 0 {
                            let inner = &src[inner_start..i];
                            i += 1;
                            words.push(TclWord {
                                raw: &src[w_start..i],
                                inner,
                                start: base_offset + w_start,
                                end: base_offset + i,
                            });
                            break;
                        }
                    }
                    i += 1;
                }
                if depth > 0 {
                    words.push(TclWord {
                        raw: &src[w_start..len],
                        inner: &src[inner_start..len],
                        start: base_offset + w_start,
                        end: base_offset + len,
                    });
                    i = len;
                }
            } else if bytes[i] == b'"' {
                i += 1;
                let inner_start = i;
                while i < len {
                    if bytes[i] == b'\\' {
                        i += 1 + src[i + 1..].chars().next().map_or(0, char::len_utf8);
                        continue;
                    }
                    if bytes[i] == b'"' {
                        let inner = &src[inner_start..i];
                        i += 1;
                        words.push(TclWord {
                            raw: &src[w_start..i],
                            inner,
                            start: base_offset + w_start,
                            end: base_offset + i,
                        });
                        break;
                    }
                    i += 1;
                }
            } else {
                let mut bracket_depth = 0usize;
                while i < len {
                    if bytes[i] == b'\\' {
                        if bytes.get(i + 1) == Some(&b'\n') {
                            break;
                        }
                        i += 1 + src[i + 1..].chars().next().map_or(0, char::len_utf8);
                        continue;
                    }
                    if bytes[i] == b'[' {
                        bracket_depth += 1;
                    } else if bytes[i] == b']' {
                        bracket_depth = bracket_depth.saturating_sub(1);
                    } else if bracket_depth == 0
                        && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n' | b';')
                    {
                        break;
                    }
                    i += 1;
                }
                let tok = &src[w_start..i];
                words.push(TclWord {
                    raw: tok,
                    inner: tok,
                    start: base_offset + w_start,
                    end: base_offset + i,
                });
            }
        }
        let cmd_end = base_offset + i;
        if !words.is_empty() {
            cmds.push((cmd_start, cmd_end, words));
        }
        if i < len && matches!(bytes[i], b'\n' | b'\r' | b';') {
            i += 1;
        }
    }
    cmds
}

fn split_tcl_words_flat<'a>(src: &'a str, base_offset: usize) -> Vec<TclWord<'a>> {
    split_tcl_commands(src, base_offset)
        .into_iter()
        .flat_map(|(_, _, words)| words)
        .collect()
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
    fn parses_tcl_packages_namespaces_procs_classes_and_calls() {
        let src = r#"
package require http 2.9
package provide myapp::router 1.0
source lib/helpers.tcl

namespace eval ::myapp::router {
    proc handle_request {req {timeout 30} args} {
        set url [helpers::build_url $req]
        http::geturl $url
    }
}

oo::class create Server {
    method start {port} {
        listen_socket $port
    }
}
"#;
        let (arena, _) = TclParser
            .parse_to_uast(&ParseContext::new("src/router.tcl", src))
            .expect("parse tcl");

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["http", "lib/helpers.tcl"]);

        let namespaces: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(namespaces.contains(&"myapp::router"));

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"handle_request"));
        assert!(fns.contains(&"start"));

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(types, vec!["Server"]);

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
        assert!(calls.contains(&("helpers", "build_url")));
        assert!(calls.contains(&("http", "geturl")));
        assert!(calls.contains(&("", "listen_socket")));
    }
}
