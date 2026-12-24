//! Pure UAST Cython parser (`.pyx`, `.pxd`, `.pxi`) — zero `std::fs`.
//!
//! Lowers:
//! - `import ...` / `from ... import ...` / `cimport ...` / `from ... cimport ...` / `include "..."` / `cdef extern from "..."` -> `ImportDeclaration`
//! - `ctypedef ...` -> `TypeDeclaration` (`TypeAlias` / `Struct` / `Enum` / `Union`)
//! - `class` / `cdef class` / `cdef struct` / `cdef enum` / `cpdef enum` / `cdef union` -> `TypeDeclaration`
//! - `def` / `async def` / `cdef` / `cpdef` functions & methods -> `FunctionDeclaration` + `ParameterDeclaration` + `CallExpression`s

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir, line_span,
    strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("cython");

#[derive(Debug, Default, Clone, Copy)]
pub struct CythonParser;

impl FileParser for CythonParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["pyx", "pxd", "pxi"]
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        2
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.starts_with("test_")
            || fname.ends_with("_test.pyx")
            || fname.ends_with("_test.pxd")
            || fname.ends_with("_test.pxi")
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_cython_to_uast(ctx.source))
    }
}

#[derive(Debug)]
enum CythonFrame {
    Type {
        indent: usize,
        kind: TypeSyntaxKind,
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
        return_type: Option<NodeId>,
        calls: Vec<NodeId>,
    },
    ExternBlock {
        indent: usize,
    },
}

pub(crate) fn parse_cython_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let (body, base_off) = strip_utf8_bom(source);
    let mut top_kids = Vec::new();
    let mut stack: Vec<CythonFrame> = Vec::new();
    let mut in_triple_quote: Option<&'static str> = None;

    let mut logical_lines = Vec::new();
    let mut cur_off = base_off;
    let mut line_num = 0u32;

    // Collect physical lines and join explicit `\` continuations or open `(...)` signatures
    let mut accum = String::new();
    let mut accum_start = cur_off;
    let mut accum_line0 = 0u32;
    let mut paren_balance = 0i32;

    for raw in body.split_inclusive('\n') {
        let stripped = strip_py_comment(raw, &mut in_triple_quote);
        let t = stripped.trim_end();
        if accum.is_empty() {
            if t.trim().is_empty() {
                cur_off += raw.len();
                line_num += 1;
                continue;
            }
            accum_start = cur_off;
            accum_line0 = line_num;
        } else {
            accum.push(' ');
        }
        let line_cont = t.ends_with('\\');
        let piece = t.strip_suffix('\\').unwrap_or(t);
        accum.push_str(piece);
        paren_balance += count_paren_delta(piece);
        if !line_cont && paren_balance <= 0 {
            let end_off = cur_off + raw.len();
            logical_lines.push((accum_start, end_off, accum_line0, std::mem::take(&mut accum)));
            paren_balance = 0;
        }
        cur_off += raw.len();
        line_num += 1;
    }
    if !accum.is_empty() {
        logical_lines.push((accum_start, source.len(), accum_line0, accum));
    }

    for (start_off, end_off, line0, line) in &logical_lines {
        let indent = line.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Pop frames whose indentation is >= current line's indentation
        while let Some(top) = stack.last() {
            let top_indent = match top {
                CythonFrame::Type { indent, .. } => *indent,
                CythonFrame::Function { indent, .. } => *indent,
                CythonFrame::ExternBlock { indent } => *indent,
            };
            if indent <= top_indent {
                let popped = stack.pop();
                if let Some(frame) = popped {
                    flush_cython_frame(&mut arena, frame, &mut stack, &mut top_kids);
                }
            } else {
                break;
            }
        }

        let sp = line_span(*start_off, *end_off, *line0);
        let in_extern = stack
            .iter()
            .any(|f| matches!(f, CythonFrame::ExternBlock { .. }));
        let in_type = matches!(stack.last(), Some(CythonFrame::Type { .. }));
        let in_fn = matches!(stack.last(), Some(CythonFrame::Function { .. }));

        // `include "file.pxi"`
        if let Some(after) = trimmed.strip_prefix("include ") {
            let target = after.trim().trim_matches(['"', '\'']);
            if !target.is_empty() {
                let s = arena.intern_str(target);
                push_cython_node(
                    &mut stack,
                    &mut top_kids,
                    arena.alloc(
                        sp,
                        NodePayload::ImportDeclaration {
                            source: s,
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ),
                );
            }
            continue;
        }

        // `from X (c)import Y` or `(c)import X`
        if !in_fn && (trimmed.starts_with("import ") || trimmed.starts_with("cimport ") || trimmed.starts_with("from ")) {
            emit_cython_imports(trimmed, sp, &mut arena, &mut stack, &mut top_kids);
            continue;
        }

        // `cdef extern from "hdr.h":`
        if !in_fn && trimmed.starts_with("cdef extern") {
            if let Some(from_pos) = trimmed.find("from ") {
                let rest = trimmed[from_pos + 5..].trim();
                let hdr = rest
                    .split([':', ' ', '\t'])
                    .next()
                    .unwrap_or("")
                    .trim_matches(['"', '\'']);
                if !hdr.is_empty() && hdr != "*" {
                    let s = arena.intern_str(hdr);
                    push_cython_node(
                        &mut stack,
                        &mut top_kids,
                        arena.alloc(
                            sp,
                            NodePayload::ImportDeclaration {
                                source: s,
                                alias: SourceSlice::EMPTY,
                                modifiers: SyntaxModifiers::EXTERN,
                                is_reexport: false,
                                is_wildcard: false,
                                specifiers: NodeRange::EMPTY,
                            },
                        ),
                    );
                }
            }
            if trimmed.ends_with(':') {
                stack.push(CythonFrame::ExternBlock { indent });
            }
            continue;
        }

        // `ctypedef ...`
        if !in_fn && let Some(after) = trimmed.strip_prefix("ctypedef ") {
            let mut rest = after.trim();
            let is_block = rest.ends_with(':');
            if is_block {
                rest = rest.trim_end_matches(':').trim();
            }
            if let Some((tkind, tname, bases)) = parse_cython_type_decl(rest) {
                let mut base_ids = Vec::new();
                for b in bases {
                    let bs = arena.intern_str(b);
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
                    base_ids.push(bt);
                }
                if is_block {
                    stack.push(CythonFrame::Type {
                        indent,
                        kind: tkind,
                        name: tname.to_owned(),
                        mods: if in_extern {
                            SyntaxModifiers::PUBLIC.union(SyntaxModifiers::EXTERN)
                        } else {
                            SyntaxModifiers::PUBLIC
                        },
                        span: sp,
                        bases: base_ids,
                        members: Vec::new(),
                    });
                } else {
                    let ns = arena.intern_str(tname);
                    let bts = arena.push_children(&base_ids);
                    let ty = arena.alloc(
                        sp,
                        NodePayload::TypeDeclaration {
                            kind: tkind,
                            name: ns,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations: NodeRange::EMPTY,
                            base_types: bts,
                            members: NodeRange::EMPTY,
                        },
                    );
                    arena.set_parents(bts, ty);
                    push_cython_node(&mut stack, &mut top_kids, ty);
                }
            } else {
                // `ctypedef double real_t` or `ctypedef fused numeric:`
                let clean = rest.trim_start_matches("fused ").trim();
                let alias_name = clean
                    .split(|c: char| c.is_ascii_whitespace() || c == '(' || c == ':')
                    .last()
                    .unwrap_or("")
                    .trim();
                if is_valid_py_ident(alias_name) {
                    let ns = arena.intern_str(alias_name);
                    let ty = arena.alloc(
                        sp,
                        NodePayload::TypeDeclaration {
                            kind: TypeSyntaxKind::TypeAlias,
                            name: ns,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations: NodeRange::EMPTY,
                            base_types: NodeRange::EMPTY,
                            members: NodeRange::EMPTY,
                        },
                    );
                    push_cython_node(&mut stack, &mut top_kids, ty);
                }
            }
            continue;
        }

        // `class Name(Base):` / `cdef class Name(Base):` / `cdef struct Name:` / `cdef enum Name:` / `cpdef enum Name:`
        if !in_fn && let Some((tkind, tname, bases)) = parse_cython_type_decl(trimmed) {
            let mut base_ids = Vec::new();
            for b in bases {
                let bs = arena.intern_str(b);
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
                base_ids.push(bt);
            }
            let mods = if in_extern {
                SyntaxModifiers::PUBLIC.union(SyntaxModifiers::EXTERN)
            } else {
                SyntaxModifiers::PUBLIC
            };
            if trimmed.ends_with(':') {
                stack.push(CythonFrame::Type {
                    indent,
                    kind: tkind,
                    name: tname.to_owned(),
                    mods,
                    span: sp,
                    bases: base_ids,
                    members: Vec::new(),
                });
            } else {
                let ns = arena.intern_str(tname);
                let bts = arena.push_children(&base_ids);
                let ty = arena.alloc(
                    sp,
                    NodePayload::TypeDeclaration {
                        kind: tkind,
                        name: ns,
                        modifiers: mods,
                        annotations: NodeRange::EMPTY,
                        base_types: bts,
                        members: NodeRange::EMPTY,
                    },
                );
                arena.set_parents(bts, ty);
                push_cython_node(&mut stack, &mut top_kids, ty);
            }
            continue;
        }

        // Function / method: `def`, `async def`, `cdef ... f(...)`, `cpdef ... f(...)`, or Cython extern signature `ret f(...)`
        if !in_fn
            && let Some((fname, params_str, ret_str, mut mods, has_body)) =
                parse_cython_fn_decl(trimmed, in_extern)
        {
            if in_extern {
                mods.insert(SyntaxModifiers::EXTERN);
            }
            let mut param_ids = Vec::new();
            parse_cython_params(params_str, sp, &mut arena, &mut param_ids);
            let return_type = ret_str.and_then(|rt| {
                let clean = rt.trim();
                if clean.is_empty() {
                    None
                } else {
                    let rs = arena.intern_str(clean);
                    Some(arena.alloc(
                        sp,
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: rs,
                            type_args: NodeRange::EMPTY,
                        },
                    ))
                }
            });
            let fkind = if fname == "__init__" || fname == "__cinit__" {
                FunctionSyntaxKind::Constructor
            } else if in_type {
                FunctionSyntaxKind::Method
            } else {
                FunctionSyntaxKind::Function
            };

            if has_body {
                stack.push(CythonFrame::Function {
                    indent,
                    kind: fkind,
                    name: fname.to_owned(),
                    mods,
                    span: sp,
                    params: param_ids,
                    return_type,
                    calls: Vec::new(),
                });
            } else {
                let ns = arena.intern_str(fname);
                let params = arena.push_children(&param_ids);
                let fn_id = arena.alloc(
                    sp,
                    NodePayload::FunctionDeclaration {
                        kind: fkind,
                        name: ns,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: mods,
                        annotations: NodeRange::EMPTY,
                        parameters: params,
                        return_type,
                        body: None,
                    },
                );
                arena.set_parents(params, fn_id);
                if let Some(rt) = return_type {
                    arena.set_parent(rt, fn_id);
                }
                push_cython_node(&mut stack, &mut top_kids, fn_id);
            }
            continue;
        }

        // Typed field inside a class/struct (`cdef int count`, `cdef public str name`)
        if in_type && !in_fn {
            if let Some(after_cdef) = trimmed.strip_prefix("cdef ") {
                let mut tokens: Vec<&str> = after_cdef
                    .split('=')
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .collect();
                if let Some(fname) = tokens.pop() {
                    let clean = fname.trim_start_matches('*').trim_end_matches(';');
                    if is_valid_py_ident(clean) {
                        let mods = if tokens.contains(&"public") {
                            SyntaxModifiers::PUBLIC
                        } else if tokens.contains(&"readonly") {
                            SyntaxModifiers::PUBLIC.union(SyntaxModifiers::READONLY)
                        } else {
                            SyntaxModifiers::PRIVATE
                        };
                        let ns = arena.intern_str(clean);
                        let mem = arena.alloc(
                            sp,
                            NodePayload::MemberDeclaration {
                                kind: MemberSyntaxKind::Field,
                                name: ns,
                                modifiers: mods,
                                type_ref: None,
                                initializer: None,
                                annotations: NodeRange::EMPTY,
                            },
                        );
                        push_cython_node(&mut stack, &mut top_kids, mem);
                        continue;
                    }
                }
            }
        }

        // Calls inside function bodies or top-level
        extract_cython_calls(trimmed, sp, &mut arena, &mut stack, &mut top_kids);
    }

    while let Some(frame) = stack.pop() {
        flush_cython_frame(&mut arena, frame, &mut stack, &mut top_kids);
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

fn flush_cython_frame(
    arena: &mut UastArena,
    frame: CythonFrame,
    stack: &mut [CythonFrame],
    top_kids: &mut Vec<NodeId>,
) {
    match frame {
        CythonFrame::Type {
            kind,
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
                    kind,
                    name: ns,
                    modifiers: mods,
                    annotations: NodeRange::EMPTY,
                    base_types: bts,
                    members: mems,
                },
            );
            arena.set_parents(bts, ty);
            arena.set_parents(mems, ty);
            push_cython_node(stack, top_kids, ty);
        }
        CythonFrame::Function {
            kind,
            name,
            mods,
            span,
            params,
            return_type,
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
                    return_type,
                    body,
                },
            );
            arena.set_parents(prms, fn_id);
            if let Some(rt) = return_type {
                arena.set_parent(rt, fn_id);
            }
            if let Some(b) = body {
                arena.set_parent(b, fn_id);
            }
            push_cython_node(stack, top_kids, fn_id);
        }
        CythonFrame::ExternBlock { .. } => {}
    }
}

fn push_cython_node(stack: &mut [CythonFrame], top_kids: &mut Vec<NodeId>, node: NodeId) {
    for f in stack.iter_mut().rev() {
        match f {
            CythonFrame::Function { calls, .. } => {
                calls.push(node);
                return;
            }
            CythonFrame::Type { members, .. } => {
                members.push(node);
                return;
            }
            CythonFrame::ExternBlock { .. } => continue,
        }
    }
    top_kids.push(node);
}

fn emit_cython_imports(
    trimmed: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    stack: &mut [CythonFrame],
    top_kids: &mut Vec<NodeId>,
) {
    if let Some(rest) = trimmed.strip_prefix("from ") {
        let (mod_part, items_part) = if let Some((m, i)) = rest.split_once(" cimport ") {
            (m.trim(), i.trim())
        } else if let Some((m, i)) = rest.split_once(" import ") {
            (m.trim(), i.trim())
        } else {
            return;
        };
        let clean_items = items_part.trim_matches(['(', ')']).trim();
        let is_wild = clean_items == "*";
        if !mod_part.is_empty() {
            let ms = arena.intern_str(mod_part);
            push_cython_node(
                stack,
                top_kids,
                arena.alloc(
                    sp,
                    NodePayload::ImportDeclaration {
                        source: ms,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: is_wild,
                        specifiers: NodeRange::EMPTY,
                    },
                ),
            );
        }
        return;
    }

    let rest = trimmed
        .strip_prefix("cimport ")
        .or_else(|| trimmed.strip_prefix("import "))
        .unwrap_or("");
    for part in rest.split(',') {
        let (pkg, alias) = match part.trim().split_once(" as ") {
            Some((p, a)) => (p.trim(), a.trim()),
            None => (part.trim(), ""),
        };
        if !pkg.is_empty() {
            let ps = arena.intern_str(pkg);
            let as_slice = if alias.is_empty() {
                SourceSlice::EMPTY
            } else {
                arena.intern_str(alias)
            };
            push_cython_node(
                stack,
                top_kids,
                arena.alloc(
                    sp,
                    NodePayload::ImportDeclaration {
                        source: ps,
                        alias: as_slice,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ),
            );
        }
    }
}

fn parse_cython_type_decl(trimmed: &str) -> Option<(TypeSyntaxKind, &str, Vec<&str>)> {
    let body = trimmed.trim_end_matches(':').trim();
    let (kind, after) = if let Some(r) = body.strip_prefix("cdef class ") {
        (TypeSyntaxKind::Class, r.trim())
    } else if let Some(r) = body.strip_prefix("class ") {
        (TypeSyntaxKind::Class, r.trim())
    } else if let Some(r) = body.strip_prefix("cdef struct ") {
        (TypeSyntaxKind::Struct, r.trim())
    } else if let Some(r) = body.strip_prefix("struct ") {
        (TypeSyntaxKind::Struct, r.trim())
    } else if let Some(r) = body.strip_prefix("cdef enum ") {
        (TypeSyntaxKind::Enum, r.trim())
    } else if let Some(r) = body.strip_prefix("cpdef enum ") {
        (TypeSyntaxKind::Enum, r.trim())
    } else if let Some(r) = body.strip_prefix("enum ") {
        (TypeSyntaxKind::Enum, r.trim())
    } else if let Some(r) = body.strip_prefix("cdef union ") {
        (TypeSyntaxKind::Union, r.trim())
    } else if let Some(r) = body.strip_prefix("union ") {
        (TypeSyntaxKind::Union, r.trim())
    } else {
        return None;
    };

    let (name_part, bases_part) = match after.split_once('(') {
        Some((n, b)) => (n.trim(), b.strip_suffix(')').unwrap_or(b)),
        None => (after.trim(), ""),
    };
    if !is_valid_py_ident(name_part) {
        return None;
    }
    let bases = bases_part
        .split(',')
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .collect();
    Some((kind, name_part, bases))
}

fn parse_cython_fn_decl(
    trimmed: &str,
    in_extern: bool,
) -> Option<(&str, &str, Option<&str>, SyntaxModifiers, bool)> {
    let mut mods = SyntaxModifiers::PUBLIC;
    let has_body = trimmed.ends_with(':');
    let line = trimmed.trim_end_matches(':').trim();

    let rest = if let Some(r) = line.strip_prefix("async def ") {
        mods.insert(SyntaxModifiers::ASYNC);
        r.trim()
    } else if let Some(r) = line.strip_prefix("def ") {
        r.trim()
    } else if let Some(r) = line.strip_prefix("cpdef ") {
        r.trim()
    } else if let Some(r) = line.strip_prefix("cdef ") {
        mods = SyntaxModifiers::PRIVATE;
        r.trim()
    } else if in_extern && line.contains('(') && !line.starts_with("from ") {
        line
    } else {
        return None;
    };

    // Split on first `(` to separate `[ret_type] name` and `params) [nogil] [except ...] [-> ret]`
    let open = rest.find('(')?;
    let close = rest.rfind(')')?;
    if close < open {
        return None;
    }
    let before = rest[..open].trim();
    let params = &rest[open + 1..close];
    let after_paren = rest[close + 1..].trim();

    let before_clean = before
        .trim_start_matches("inline ")
        .trim_start_matches("api ")
        .trim();
    let fname = before_clean
        .split(|c: char| c.is_ascii_whitespace() || c == '*')
        .last()?
        .trim();
    if !is_valid_py_ident(fname) {
        return None;
    }
    let ret_before = before_clean[..before_clean.len() - fname.len()].trim();
    let ret_after = after_paren
        .split("->")
        .nth(1)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let ret_type = if !ret_before.is_empty() {
        Some(ret_before)
    } else {
        ret_after
    };

    Some((fname, params, ret_type, mods, has_body))
}

fn parse_cython_params(
    params_raw: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    for p in params_raw.split(',') {
        let t = p.trim();
        if t.is_empty() || t == "*" || t == "/" || t == "..." {
            continue;
        }
        let lhs = t.split('=').next().unwrap_or("").trim();
        let (pname, mode, ptype) = if let Some(rest) = lhs.strip_prefix("**") {
            (rest.trim(), ParameterPassingMode::VariadicKwargs, None)
        } else if let Some(rest) = lhs.strip_prefix('*') {
            (rest.trim(), ParameterPassingMode::VariadicArgs, None)
        } else if let Some((n, ty)) = lhs.split_once(':') {
            (n.trim(), ParameterPassingMode::Value, Some(ty.trim()))
        } else {
            // C-style `int x` or `const double *arr`
            let mut toks: Vec<&str> = lhs.split_whitespace().collect();
            let raw_name = toks.pop().unwrap_or("").trim_start_matches('*');
            let ty = if toks.is_empty() {
                None
            } else {
                Some(lhs[..lhs.len() - raw_name.len()].trim())
            };
            (raw_name, ParameterPassingMode::Value, ty)
        };
        if !is_valid_py_ident(pname) {
            continue;
        }
        let tr = ptype.and_then(|ty| {
            if ty.is_empty() {
                None
            } else {
                let ts = arena.intern_str(ty);
                Some(arena.alloc(
                    sp,
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Named,
                        name: ts,
                        type_args: NodeRange::EMPTY,
                    },
                ))
            }
        });
        let ns = arena.intern_str(pname);
        let pid = arena.alloc(
            sp,
            NodePayload::ParameterDeclaration {
                name: ns,
                modifiers: SyntaxModifiers::NONE,
                passing_mode: mode,
                type_ref: tr,
                default_value: None,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        );
        if let Some(tref) = tr {
            arena.set_parent(tref, pid);
        }
        out.push(pid);
    }
}

fn extract_cython_calls(
    code: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    stack: &mut [CythonFrame],
    top_kids: &mut Vec<NodeId>,
) {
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
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
            {
                i += 1;
            }
            let ident = &code[start..i];
            let mut j = i;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            if j < bytes.len()
                && bytes[j] == b'('
                && !matches!(ident, "if" | "elif" | "while" | "for" | "return" | "with" | "assert" | "sizeof")
            {
                let (recv, meth) = match ident.rsplit_once('.') {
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
                            arguments: NodeRange::EMPTY,
                        },
                    );
                    push_cython_node(stack, top_kids, call);
                }
            }
            continue;
        }
        i += 1;
    }
}

fn strip_py_comment<'a>(raw: &'a str, in_triple: &mut Option<&'static str>) -> &'a str {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < bytes.len() {
        if let Some(delim) = *in_triple {
            if bytes[i..].starts_with(delim.as_bytes()) {
                *in_triple = None;
                i += delim.len();
                continue;
            }
            i += raw[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if bytes[i..].starts_with(b"\"\"\"") {
            *in_triple = Some("\"\"\"");
            i += 3;
            continue;
        }
        if bytes[i..].starts_with(b"'''") {
            *in_triple = Some("'''");
            i += 3;
            continue;
        }
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + raw[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && !in_dq && b == b'#' {
            return &raw[..i];
        } else if b >= 0x80 {
            i += raw[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        i += 1;
    }
    raw
}

fn count_paren_delta(s: &str) -> i32 {
    let mut d = 0i32;
    for b in s.bytes() {
        if matches!(b, b'(' | b'[') {
            d += 1;
        } else if matches!(b, b')' | b']') {
            d -= 1;
        }
    }
    d
}

fn is_valid_py_ident(s: &str) -> bool {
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
    fn parses_cython_cimports_cdef_classes_ctypedefs_and_functions() {
        let src = r#"
# cython: language_level=3
import cython
from libc.stdint cimport int64_t
include "common.pxi"

cdef extern from "pq_bridge.h":
    int pq_exec(void* conn, const char* sql)

ctypedef int64_t row_id_t

cdef struct Point:
    double x
    double y

cdef class FastBuffer:
    cdef int capacity

    def __cinit__(self, int cap):
        self.capacity = cap

    cpdef int write_bytes(self, bytes data) nogil:
        return helper_write(data)
"#;
        let (arena, _) = CythonParser
            .parse_to_uast(&ParseContext::new("pg/fast_buf.pyx", src))
            .expect("parse cython");

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert!(imports.contains(&"cython"));
        assert!(imports.contains(&"libc.stdint"));
        assert!(imports.contains(&"common.pxi"));
        assert!(imports.contains(&"pq_bridge.h"));

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(types.contains(&"row_id_t"));
        assert!(types.contains(&"Point"));
        assert!(types.contains(&"FastBuffer"));

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"pq_exec"));
        assert!(fns.contains(&"__cinit__"));
        assert!(fns.contains(&"write_bytes"));

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"helper_write"));
    }

    #[test]
    fn handles_multibyte_utf8_docstrings_and_escapes_without_panicking() {
        let src = r#"
"""
Größe und Auflösung für PostgreSQL-Adapter: ö ä ü ß
"""
cdef extern from "pq.h":
    # Kommentar mit ö ä ü
    int pq_connect()

def run_query():
    s = "schön\ö"
    return pq_connect()
"#;
        let (arena, _) = CythonParser
            .parse_to_uast(&ParseContext::new("pg/adapter.pyx", src))
            .expect("parse multibyte cython");
        assert!(arena.nodes.iter().any(|n| matches!(
            &n.payload,
            NodePayload::FunctionDeclaration { name, .. } if arena.slice_str(*name, src) == "run_query"
        )));
    }
}
