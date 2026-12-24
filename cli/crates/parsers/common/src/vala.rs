//! Pure UAST Vala parser (`.vala`, `.vapi`) — zero `std::fs`.
//!
//! Lowers:
//! - `namespace Foo.Bar { ... }` -> `NamespaceDeclaration`
//! - `using GLib;` -> `ImportDeclaration`
//! - `class` / `interface` / `struct` / `enum` / `errordomain` -> `TypeDeclaration` + `BaseTypeClause`
//! - `signal ...` -> `MemberDeclaration` (`Event`)
//! - Properties (`Type prop { get; set; }`) -> `MemberDeclaration` (`Property`)
//! - Methods / constructors (`construct`, `ClassName(...)`) -> `FunctionDeclaration` + `CallExpression`s

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("vala");

#[derive(Debug, Default, Clone, Copy)]
pub struct ValaParser;

impl FileParser for ValaParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["vala", "vapi"]
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.vala")
            || lower.ends_with("test.vala")
            || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_vala_to_uast(ctx.source))
    }
}

pub(crate) fn parse_vala_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let line_starts = compute_line_starts(source);
    let (body, base_off) = strip_utf8_bom(source);
    let masked = mask_vala_comments_and_strings(body);
    let mut top_kids = Vec::new();

    parse_vala_scope(
        body,
        &masked,
        0,
        body.len(),
        base_off,
        &line_starts,
        None,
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

#[allow(clippy::too_many_arguments)]
fn parse_vala_scope(
    raw: &str,
    masked: &str,
    start: usize,
    end: usize,
    base_off: usize,
    line_starts: &[usize],
    enclosing_type: Option<&str>,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let mut i = start;
    let bytes = masked.as_bytes();
    let mut pending_mods = SyntaxModifiers::NONE;
    let mut pending_anns: Vec<NodeId> = Vec::new();
    let mut is_signal = false;

    while i < end {
        while i < end && (bytes[i].is_ascii_whitespace() || bytes[i] == b';') {
            i += 1;
        }
        if i >= end {
            break;
        }

        // Skip preprocessor `#if ...`
        if bytes[i] == b'#' {
            while i < end && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Vala attribute `[CCode (...)]`, `[DBus (...)]`, etc.
        if bytes[i] == b'[' {
            let a_start = i;
            let a_end = skip_balanced(bytes, i, end, b'[', b']');
            let (as_, ae) = inner_balanced_range(bytes, a_start, a_end, b']');
            let inner = raw[as_..ae].trim();
            let aname = inner
                .split(['(', ',', ' '])
                .next()
                .unwrap_or("")
                .trim();
            if !aname.is_empty() {
                let sp = span_at(line_starts, base_off + a_start, base_off + a_end);
                let ns = arena.intern_str(aname);
                pending_anns.push(arena.alloc(
                    sp,
                    NodePayload::Annotation {
                        name: ns,
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
            i = a_end;
            continue;
        }

        // `using GLib;`
        if enclosing_type.is_none() && masked[i..end].starts_with("using ") {
            let kw_start = i;
            i += "using ".len();
            let semi = find_stmt_end(bytes, i, end);
            let pkg = raw[i..semi].trim().trim_end_matches(';').trim();
            if !pkg.is_empty() {
                let sp = span_at(line_starts, base_off + kw_start, base_off + semi);
                let ss = arena.intern_str(pkg);
                out.push(arena.alloc(
                    sp,
                    NodePayload::ImportDeclaration {
                        source: ss,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
            i = semi.min(end);
            pending_mods = SyntaxModifiers::NONE;
            pending_anns.clear();
            is_signal = false;
            continue;
        }

        // `namespace Foo.Bar { ... }`
        if enclosing_type.is_none() && masked[i..end].starts_with("namespace ") {
            let kw_start = i;
            i += "namespace ".len();
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let nstart = i;
            while i < end && bytes[i] != b'{' && bytes[i] != b';' && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let nname = raw[nstart..i].trim();
            while i < end && bytes[i] != b'{' && bytes[i] != b';' {
                i += 1;
            }
            if i < end && bytes[i] == b'{' {
                let b_open = i;
                let b_close = skip_balanced(bytes, i, end, b'{', b'}');
                let (ns_s, ns_e) = inner_balanced_range(bytes, b_open, b_close, b'}');
                let mut ns_kids = Vec::new();
                if ns_e > ns_s {
                    parse_vala_scope(
                        raw,
                        masked,
                        ns_s,
                        ns_e,
                        base_off,
                        line_starts,
                        None,
                        arena,
                        &mut ns_kids,
                    );
                }
                if !nname.is_empty() {
                    let sp = span_at(line_starts, base_off + kw_start, base_off + b_close);
                    let ns_slice = arena.intern_str(nname);
                    let kids_range = arena.push_children(&ns_kids);
                    let ns_id = arena.alloc(
                        sp,
                        NodePayload::NamespaceDeclaration {
                            name: ns_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            is_file_scoped: false,
                            children: kids_range,
                        },
                    );
                    arena.set_parents(kids_range, ns_id);
                    out.push(ns_id);
                }
                i = b_close;
            } else {
                i = find_stmt_end(bytes, i, end);
            }
            pending_mods = SyntaxModifiers::NONE;
            pending_anns.clear();
            is_signal = false;
            continue;
        }

        // Scan declaration header up to `{` or `;` (while collecting modifiers if encountered)
        let stmt_start = i;
        while i < end && bytes[i] != b'{' && bytes[i] != b';' {
            if bytes[i] == b'(' {
                i = skip_balanced(bytes, i, end, b'(', b')');
                continue;
            }
            i += 1;
        }
        let header_raw = raw[stmt_start..i].trim();
        let header_masked = masked[stmt_start..i].trim();

        // Extract leading modifiers from header
        let (mods, sig_flag, rest_hdr) = split_vala_modifiers(header_raw, header_masked);
        pending_mods.insert(mods);
        if sig_flag {
            is_signal = true;
        }

        // Check for type declaration: class / interface / struct / enum / errordomain
        if let Some((tkind, tname, bases_str)) = parse_vala_type_header(rest_hdr) {
            let mut members = Vec::new();
            let mut end_pos = i;
            if i < end && bytes[i] == b'{' {
                let b_open = i;
                let b_close = skip_balanced(bytes, i, end, b'{', b'}');
                let (ts, te) = inner_balanced_range(bytes, b_open, b_close, b'}');
                if tkind != TypeSyntaxKind::Enum && te > ts {
                    parse_vala_scope(
                        raw,
                        masked,
                        ts,
                        te,
                        base_off,
                        line_starts,
                        Some(tname),
                        arena,
                        &mut members,
                    );
                }
                end_pos = b_close;
            } else if i < end && bytes[i] == b';' {
                end_pos = i + 1;
            }
            let sp = span_at(line_starts, base_off + stmt_start, base_off + end_pos);
            let mut base_ids = Vec::new();
            if let Some(bs) = bases_str {
                for b in bs.split(',') {
                    let clean = b.split('<').next().unwrap_or("").trim();
                    if !clean.is_empty() {
                        let s = arena.intern_str(clean);
                        let tr = arena.alloc(
                            sp,
                            NodePayload::TypeReference {
                                kind: TypeRefKind::Named,
                                name: s,
                                type_args: NodeRange::EMPTY,
                            },
                        );
                        let bt = arena.alloc(
                            sp,
                            NodePayload::BaseTypeClause {
                                type_ref: tr,
                                is_interface: tkind == TypeSyntaxKind::Interface,
                            },
                        );
                        arena.set_parent(tr, bt);
                        base_ids.push(bt);
                    }
                }
            }
            let ns = arena.intern_str(tname);
            let anns = arena.push_children(&pending_anns);
            let bts = arena.push_children(&base_ids);
            let mems = arena.push_children(&members);
            let eff_mods = if pending_mods == SyntaxModifiers::NONE {
                SyntaxModifiers::PUBLIC
            } else {
                pending_mods
            };
            let ty = arena.alloc(
                sp,
                NodePayload::TypeDeclaration {
                    kind: tkind,
                    name: ns,
                    modifiers: eff_mods,
                    annotations: anns,
                    base_types: bts,
                    members: mems,
                },
            );
            arena.set_parents(anns, ty);
            arena.set_parents(bts, ty);
            arena.set_parents(mems, ty);
            out.push(ty);

            i = end_pos;
            pending_mods = SyntaxModifiers::NONE;
            pending_anns.clear();
            is_signal = false;
            continue;
        }

        // Check for `construct { ... }` block
        if rest_hdr == "construct" && i < end && bytes[i] == b'{' {
            let b_open = i;
            let b_close = skip_balanced(bytes, i, end, b'{', b'}');
            let (cs, ce) = inner_balanced_range(bytes, b_open, b_close, b'}');
            let sp = span_at(line_starts, base_off + stmt_start, base_off + b_close);
            let body_node = extract_vala_body_block(
                &raw[cs..ce],
                &masked[cs..ce],
                base_off + cs,
                line_starts,
                arena,
            );
            let ns = arena.intern_str("construct");
            let fn_id = arena.alloc(
                sp,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Constructor,
                    name: ns,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: body_node,
                },
            );
            if let Some(b) = body_node {
                arena.set_parent(b, fn_id);
            }
            out.push(fn_id);
            i = b_close;
            pending_mods = SyntaxModifiers::NONE;
            pending_anns.clear();
            is_signal = false;
            continue;
        }

        // Check for method / signal / function signature containing `(...)`
        if let Some((ret_ty, fn_name, params_raw)) = parse_vala_callable_header(rest_hdr) {
            let mut end_pos = i;
            let mut body_node = None;
            if i < end && bytes[i] == b'{' {
                let b_open = i;
                let b_close = skip_balanced(bytes, i, end, b'{', b'}');
                let (fs, fe) = inner_balanced_range(bytes, b_open, b_close, b'}');
                if fe > fs {
                    body_node = extract_vala_body_block(
                        &raw[fs..fe],
                        &masked[fs..fe],
                        base_off + fs,
                        line_starts,
                        arena,
                    );
                }
                end_pos = b_close;
            } else if i < end && bytes[i] == b';' {
                end_pos = i + 1;
            }
            let sp = span_at(line_starts, base_off + stmt_start, base_off + end_pos);
            let eff_mods = if pending_mods == SyntaxModifiers::NONE {
                SyntaxModifiers::PUBLIC
            } else {
                pending_mods
            };

            if is_signal {
                let mut anns_vec = std::mem::take(&mut pending_anns);
                let tag = arena.intern_str("vala:signal");
                anns_vec.push(arena.alloc(
                    sp,
                    NodePayload::Annotation {
                        name: tag,
                        arguments: NodeRange::EMPTY,
                    },
                ));
                let anns = arena.push_children(&anns_vec);
                let ns = arena.intern_str(fn_name);
                let mem = arena.alloc(
                    sp,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Event,
                        name: ns,
                        modifiers: eff_mods,
                        type_ref: None,
                        initializer: None,
                        annotations: anns,
                    },
                );
                arena.set_parents(anns, mem);
                out.push(mem);
            } else {
                let mut param_ids = Vec::new();
                parse_vala_params(params_raw, sp, arena, &mut param_ids);
                let params = arena.push_children(&param_ids);
                let return_type = ret_ty.and_then(|rt| {
                    if rt.is_empty() {
                        None
                    } else {
                        let ts = arena.intern_str(rt);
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
                let is_ctor = enclosing_type.is_some_and(|t| fn_name == t || fn_name.starts_with(&format!("{t}.")));
                let fkind = if is_ctor {
                    FunctionSyntaxKind::Constructor
                } else if enclosing_type.is_some() {
                    FunctionSyntaxKind::Method
                } else {
                    FunctionSyntaxKind::Function
                };
                let ns = arena.intern_str(fn_name);
                let anns = arena.push_children(&pending_anns);
                let fn_id = arena.alloc(
                    sp,
                    NodePayload::FunctionDeclaration {
                        kind: fkind,
                        name: ns,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: eff_mods,
                        annotations: anns,
                        parameters: params,
                        return_type,
                        body: body_node,
                    },
                );
                arena.set_parents(anns, fn_id);
                arena.set_parents(params, fn_id);
                if let Some(rt) = return_type {
                    arena.set_parent(rt, fn_id);
                }
                if let Some(b) = body_node {
                    arena.set_parent(b, fn_id);
                }
                out.push(fn_id);
            }

            i = end_pos;
            pending_mods = SyntaxModifiers::NONE;
            pending_anns.clear();
            is_signal = false;
            continue;
        }

        // Property or field inside a type
        if enclosing_type.is_some() && !rest_hdr.is_empty() {
            let is_prop = i < end && bytes[i] == b'{';
            let end_pos = if is_prop {
                skip_balanced(bytes, i, end, b'{', b'}')
            } else if i < end && bytes[i] == b';' {
                i + 1
            } else {
                i
            };
            let lhs = rest_hdr.split('=').next().unwrap_or("").trim();
            if let Some(fname) = lhs.split_whitespace().last() {
                let clean = fname.trim_matches('*').trim();
                if is_valid_vala_ident(clean) {
                    let sp = span_at(line_starts, base_off + stmt_start, base_off + end_pos);
                    let ns = arena.intern_str(clean);
                    let mkind = if is_prop {
                        MemberSyntaxKind::Property
                    } else if pending_mods.contains(SyntaxModifiers::CONST) {
                        MemberSyntaxKind::Constant
                    } else {
                        MemberSyntaxKind::Field
                    };
                    let eff_mods = if pending_mods == SyntaxModifiers::NONE {
                        SyntaxModifiers::PUBLIC
                    } else {
                        pending_mods
                    };
                    let anns = arena.push_children(&pending_anns);
                    let mem = arena.alloc(
                        sp,
                        NodePayload::MemberDeclaration {
                            kind: mkind,
                            name: ns,
                            modifiers: eff_mods,
                            type_ref: None,
                            initializer: None,
                            annotations: anns,
                        },
                    );
                    arena.set_parents(anns, mem);
                    out.push(mem);
                }
            }
            i = end_pos;
            pending_mods = SyntaxModifiers::NONE;
            pending_anns.clear();
            is_signal = false;
            continue;
        }

        if i < end && bytes[i] == b'{' {
            i = skip_balanced(bytes, i, end, b'{', b'}');
        } else if i < end {
            i += 1;
        }
        pending_mods = SyntaxModifiers::NONE;
        pending_anns.clear();
        is_signal = false;
    }
}

fn split_vala_modifiers<'a>(raw: &'a str, _masked: &str) -> (SyntaxModifiers, bool, &'a str) {
    let mut mods = SyntaxModifiers::NONE;
    let mut is_signal = false;
    let mut rest = raw.trim_start();
    loop {
        let Some(tok_end) = rest.find(|c: char| c.is_ascii_whitespace()) else {
            break;
        };
        let tok = &rest[..tok_end];
        match tok {
            "public" => mods.insert(SyntaxModifiers::PUBLIC),
            "private" => mods.insert(SyntaxModifiers::PRIVATE),
            "protected" => mods.insert(SyntaxModifiers::PROTECTED),
            "internal" => mods.insert(SyntaxModifiers::INTERNAL),
            "static" => mods.insert(SyntaxModifiers::STATIC),
            "abstract" => mods.insert(SyntaxModifiers::ABSTRACT),
            "virtual" => mods.insert(SyntaxModifiers::VIRTUAL),
            "override" => mods.insert(SyntaxModifiers::OVERRIDE),
            "sealed" => mods.insert(SyntaxModifiers::SEALED),
            "const" => mods.insert(SyntaxModifiers::CONST),
            "async" => mods.insert(SyntaxModifiers::ASYNC),
            "extern" => mods.insert(SyntaxModifiers::EXTERN),
            "signal" => is_signal = true,
            "inline" | "new" | "owned" | "unowned" | "weak" | "dynamic" => {}
            _ => break,
        }
        rest = rest[tok_end..].trim_start();
    }
    (mods, is_signal, rest)
}

fn parse_vala_type_header(hdr: &str) -> Option<(TypeSyntaxKind, &str, Option<&str>)> {
    for (kw, kind) in [
        ("class ", TypeSyntaxKind::Class),
        ("interface ", TypeSyntaxKind::Interface),
        ("struct ", TypeSyntaxKind::Struct),
        ("enum ", TypeSyntaxKind::Enum),
        ("errordomain ", TypeSyntaxKind::Enum),
    ] {
        if let Some(after) = hdr.strip_prefix(kw) {
            let (left, bases) = match after.split_once(':') {
                Some((l, r)) => (l.trim(), Some(r.trim())),
                None => (after.trim(), None),
            };
            let name = left.split(['<', ' ']).next().unwrap_or("").trim();
            if is_valid_vala_ident(name) {
                return Some((kind, name, bases));
            }
        }
    }
    None
}

fn parse_vala_callable_header(hdr: &str) -> Option<(Option<&str>, &str, &str)> {
    let open = hdr.find('(')?;
    let close = hdr.rfind(')')?;
    if close < open {
        return None;
    }
    let before = hdr[..open].trim();
    if before.contains('=') || before.starts_with("delegate ") {
        return None;
    }
    let fn_name = before.split_whitespace().last()?.trim();
    if !is_valid_vala_ident(fn_name.trim_start_matches('~')) {
        return None;
    }
    let ret = before[..before.len() - fn_name.len()].trim();
    let ret_opt = if ret.is_empty() { None } else { Some(ret) };
    Some((ret_opt, fn_name, &hdr[open + 1..close]))
}

fn parse_vala_params(
    params_raw: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    for p in split_top_level_commas(params_raw) {
        let t = p.trim();
        if t.is_empty() {
            continue;
        }
        if t == "..." {
            let s = arena.intern_str("args");
            out.push(arena.alloc(
                sp,
                NodePayload::ParameterDeclaration {
                    name: s,
                    modifiers: SyntaxModifiers::NONE,
                    passing_mode: ParameterPassingMode::VariadicArgs,
                    type_ref: None,
                    default_value: None,
                    pattern: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
            continue;
        }
        let lhs = t.split('=').next().unwrap_or("").trim();
        let mut tokens: Vec<&str> = lhs.split_whitespace().collect();
        let Some(pname) = tokens.pop() else {
            continue;
        };
        if !is_valid_vala_ident(pname) {
            continue;
        }
        let mut mode = ParameterPassingMode::Value;
        for &tok in &tokens {
            if tok == "out" {
                mode = ParameterPassingMode::Out;
            } else if tok == "ref" {
                mode = ParameterPassingMode::Ref;
            }
        }
        let type_str = tokens
            .iter()
            .copied()
            .filter(|t| !matches!(*t, "out" | "ref" | "owned" | "unowned"))
            .collect::<Vec<_>>()
            .join(" ");
        let tr = if type_str.is_empty() {
            None
        } else {
            let ts = arena.intern_str(&type_str);
            Some(arena.alloc(
                sp,
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: ts,
                    type_args: NodeRange::EMPTY,
                },
            ))
        };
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

fn extract_vala_body_block(
    raw: &str,
    masked: &str,
    base_off: usize,
    line_starts: &[usize],
    arena: &mut UastArena,
) -> Option<NodeId> {
    let mut calls = Vec::new();
    let bytes = masked.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
            {
                i += 1;
            }
            let ident = &raw[start..i];
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len()
                && bytes[j] == b'('
                && !matches!(
                    ident,
                    "if" | "for" | "foreach" | "while" | "switch" | "catch" | "return" | "throw"
                        | "yield" | "typeof" | "sizeof"
                )
            {
                let (recv, meth) = match ident.rsplit_once('.') {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                if !meth.is_empty() {
                    let sp = span_at(line_starts, base_off + start, base_off + j + 1);
                    let rs = if recv.is_empty() {
                        SourceSlice::EMPTY
                    } else {
                        arena.intern_str(recv)
                    };
                    let ms = arena.intern_str(meth);
                    calls.push(arena.alloc(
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
    if calls.is_empty() {
        return None;
    }
    let stmts = arena.push_children(&calls);
    let sp = span_at(line_starts, base_off, base_off + raw.len());
    let blk = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: stmts,
            has_comment: false,
        },
    );
    arena.set_parents(stmts, blk);
    Some(blk)
}

fn is_valid_vala_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
}

fn mask_vala_comments_and_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                out[i] = b' ';
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    i += 2;
                    break;
                }
                if bytes[i] != b'\n' {
                    out[i] = b' ';
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            out[i] = b' ';
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    let ch_len = src[i + 1..].chars().next().map_or(0, char::len_utf8);
                    let esc_end = (i + 1 + ch_len).min(bytes.len());
                    for b in &mut out[i..esc_end] {
                        if *b != b'\n' {
                            *b = b' ';
                        }
                    }
                    i = esc_end;
                    continue;
                }
                let ch = bytes[i];
                if ch >= 0x80 {
                    let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
                    let end_c = (i + ch_len).min(bytes.len());
                    for b in &mut out[i..end_c] {
                        *b = b' ';
                    }
                    i = end_c;
                    continue;
                }
                if ch != b'\n' {
                    out[i] = b' ';
                }
                i += 1;
                if ch == q {
                    break;
                }
            }
            continue;
        }
        if bytes[i] >= 0x80 {
            i += src[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_owned())
}

#[inline]
fn inner_balanced_range(bytes: &[u8], open: usize, close: usize, close_byte: u8) -> (usize, usize) {
    let start = open + 1;
    if close > start && bytes.get(close - 1) == Some(&close_byte) {
        (start, close - 1)
    } else {
        (start, close.max(start))
    }
}

fn skip_balanced(bytes: &[u8], start: usize, end: usize, open: u8, close: u8) -> usize {
    let mut i = start;
    let mut depth = 0usize;
    while i < end {
        if bytes[i] == open {
            depth += 1;
        } else if bytes[i] == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    end
}

fn find_stmt_end(bytes: &[u8], start: usize, end: usize) -> usize {
    let mut i = start;
    while i < end {
        if bytes[i] == b';' {
            return i + 1;
        }
        i += 1;
    }
    end
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    for (idx, b) in s.bytes().enumerate() {
        match b {
            b'<' | b'(' | b'[' | b'{' => depth += 1,
            b'>' | b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(&s[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start <= s.len() {
        parts.push(&s[start..]);
    }
    parts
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
    fn parses_vala_namespace_using_classes_signals_properties_and_async_methods() {
        let src = r#"
using GLib;
using Gtk;

namespace MyApp.Services {
    public interface IGreeter : Object {
        public abstract string greet(string target);
    }

    public class GreeterService : Object, IGreeter {
        public string prefix { get; set; }
        public signal void greeted(string name);

        public async string fetch_greeting(string user) {
            var res = yield client.request(user);
            return res;
        }

        public string greet(string target) {
            greeted(target);
            return prefix + target;
        }
    }
}
"#;
        let (arena, _) = ValaParser
            .parse_to_uast(&ParseContext::new("src/greeter.vala", src))
            .expect("parse vala");

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["GLib", "Gtk"]);

        let namespaces: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(namespaces, vec!["MyApp.Services"]);

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(types.contains(&"IGreeter"));
        assert!(types.contains(&"GreeterService"));

        let members: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::MemberDeclaration { kind, name, .. } => {
                    Some((*kind, arena.slice_str(*name, src)))
                }
                _ => None,
            })
            .collect();
        assert!(members.contains(&(MemberSyntaxKind::Property, "prefix")));
        assert!(members.contains(&(MemberSyntaxKind::Event, "greeted")));

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"fetch_greeting"));
        assert!(fns.contains(&"greet"));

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
        assert!(calls.contains(&("client", "request")));
        assert!(calls.contains(&("", "greeted")));
    }

    #[test]
    fn handles_unclosed_delimiters_at_eof_with_multibyte_utf8_without_panicking() {
        for src in [
            "[CCode (cname = \"ö\"",
            "namespace Foo { public class Bar { void baz() { print(\"\\ä\"); // café",
            "public class C { construct { log(); // ü",
        ] {
            let _ = ValaParser
                .parse_to_uast(&ParseContext::new("src/broken.vala", src))
                .expect("unclosed vala with trailing utf8");
        }
    }
}
