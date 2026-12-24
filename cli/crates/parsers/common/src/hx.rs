//! Pure UAST Haxe parser (`.hx`) — zero `std::fs`.
//!
//! Lowers:
//! - `package foo.bar;` -> `NamespaceDeclaration`
//! - `import ...;` / `using ...;` -> `ImportDeclaration`
//! - `class` / `interface` / `enum` / `abstract` / `typedef` -> `TypeDeclaration` + `BaseTypeClause`
//! - `function` / `new` -> `FunctionDeclaration` + `ParameterDeclaration` + body `CallExpression`s
//! - `var` / `final` fields -> `MemberDeclaration`

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("haxe");

#[derive(Debug, Default, Clone, Copy)]
pub struct HaxeParser;

impl FileParser for HaxeParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["hx"]
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("test.hx") || lower.ends_with("tests.hx") || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_haxe_to_uast(ctx.source))
    }
}

pub(crate) fn parse_haxe_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let line_starts = compute_line_starts(source);
    let (body, base_off) = strip_utf8_bom(source);
    let masked = mask_c_comments_and_strings(body);
    let mut top_kids = Vec::new();

    parse_haxe_scope(
        body,
        &masked,
        0,
        body.len(),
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

#[allow(clippy::too_many_arguments)]
fn parse_haxe_scope(
    raw: &str,
    masked: &str,
    start: usize,
    end: usize,
    base_off: usize,
    line_starts: &[usize],
    in_type: bool,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let mut i = start;
    let bytes = masked.as_bytes();
    let mut pending_mods = SyntaxModifiers::NONE;
    let mut pending_anns: Vec<NodeId> = Vec::new();

    while i < end {
        while i < end && (bytes[i].is_ascii_whitespace() || bytes[i] == b';') {
            i += 1;
        }
        if i >= end {
            break;
        }

        // Skip preprocessor `#if ...`, `#else`, `#elseif`, `#end`, `#error`
        if bytes[i] == b'#' {
            while i < end && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Metadata `@:meta(...)` or `@meta`
        if bytes[i] == b'@' {
            let mstart = i;
            i += 1;
            if bytes.get(i) == Some(&b':') {
                i += 1;
            }
            let nstart = i;
            while i < end && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.')) {
                i += 1;
            }
            let mname = &raw[nstart..i];
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < end && bytes[i] == b'(' {
                i = skip_balanced(bytes, i, end, b'(', b')');
            }
            if !mname.is_empty() {
                let sp = span_at(line_starts, base_off + mstart, base_off + i);
                let ms = arena.intern_str(mname);
                pending_anns.push(arena.alloc(
                    sp,
                    NodePayload::Annotation {
                        name: ms,
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
            continue;
        }

        // Read leading keyword / token
        let tok_start = i;
        while i < end && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        if i == tok_start {
            // Skip stray punctuation/blocks
            if bytes[i] == b'{' {
                i = skip_balanced(bytes, i, end, b'{', b'}');
            } else {
                i += 1;
            }
            continue;
        }
        let kw = &masked[tok_start..i];

        if let Some(m) = haxe_modifier(kw) {
            pending_mods.insert(m);
            continue;
        }

        match kw {
            "package" if !in_type => {
                let semi = find_stmt_end(bytes, i, end);
                let pkg = raw[i..semi].trim().trim_end_matches(';').trim();
                let sp = span_at(line_starts, base_off + tok_start, base_off + semi);
                if !pkg.is_empty() {
                    let ns = arena.intern_str(pkg);
                    out.push(arena.alloc(
                        sp,
                        NodePayload::NamespaceDeclaration {
                            name: ns,
                            modifiers: SyntaxModifiers::PUBLIC,
                            is_file_scoped: true,
                            children: NodeRange::EMPTY,
                        },
                    ));
                }
                i = semi.min(end);
                pending_mods = SyntaxModifiers::NONE;
                pending_anns.clear();
            }
            "import" | "using" if !in_type => {
                let semi = find_stmt_end(bytes, i, end);
                let imp_raw = raw[i..semi].trim().trim_end_matches(';').trim();
                let sp = span_at(line_starts, base_off + tok_start, base_off + semi);
                if !imp_raw.is_empty() {
                    let (target, alias) = if let Some((l, r)) = imp_raw.split_once(" as ") {
                        (l.trim(), r.trim())
                    } else if let Some((l, r)) = imp_raw.split_once(" in ") {
                        (l.trim(), r.trim())
                    } else {
                        (imp_raw, "")
                    };
                    let is_wild = target.ends_with(".*");
                    let clean_target = target.trim_end_matches(".*");
                    if !clean_target.is_empty() {
                        let ss = arena.intern_str(clean_target);
                        let as_slice = if alias.is_empty() {
                            SourceSlice::EMPTY
                        } else {
                            arena.intern_str(alias)
                        };
                        out.push(arena.alloc(
                            sp,
                            NodePayload::ImportDeclaration {
                                source: ss,
                                alias: as_slice,
                                modifiers: SyntaxModifiers::NONE,
                                is_reexport: false,
                                is_wildcard: is_wild,
                                specifiers: NodeRange::EMPTY,
                            },
                        ));
                    }
                }
                i = semi.min(end);
                pending_mods = SyntaxModifiers::NONE;
                pending_anns.clear();
            }
            "class" | "interface" | "enum" | "abstract" | "typedef" => {
                // `enum abstract Foo(Int)` -> skip extra `abstract` token
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let mut kind = match kw {
                    "interface" => TypeSyntaxKind::Interface,
                    "enum" => TypeSyntaxKind::Enum,
                    "typedef" => TypeSyntaxKind::TypeAlias,
                    "abstract" => TypeSyntaxKind::Struct,
                    _ => TypeSyntaxKind::Class,
                };
                if kw == "enum" && masked[i..end].starts_with("abstract ") {
                    i += "abstract ".len();
                    while i < end && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    kind = TypeSyntaxKind::Enum;
                }

                let name_start = i;
                while i < end && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let tname = raw[name_start..i].trim();

                // Skip optional `<T>` type parameters and `(Underlying)` for abstract
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < end && bytes[i] == b'<' {
                    i = skip_balanced(bytes, i, end, b'<', b'>');
                }
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if kw == "abstract" && i < end && bytes[i] == b'(' {
                    i = skip_balanced(bytes, i, end, b'(', b')');
                }

                // Scan header up to `{` or `;`
                let hdr_start = i;
                while i < end && bytes[i] != b'{' && bytes[i] != b';' {
                    i += 1;
                }
                let hdr = &raw[hdr_start..i];

                let mut base_ids = Vec::new();
                extract_haxe_bases(
                    hdr,
                    span_at(line_starts, base_off + tok_start, base_off + i),
                    arena,
                    &mut base_ids,
                );

                let mut members = Vec::new();
                if i < end && bytes[i] == b'{' {
                    let body_open = i;
                    let body_close = skip_balanced(bytes, i, end, b'{', b'}');
                    let (inner_s, inner_e) = inner_balanced_range(bytes, body_open, body_close, b'}');
                    if kind != TypeSyntaxKind::TypeAlias && inner_e > inner_s {
                        parse_haxe_scope(
                            raw,
                            masked,
                            inner_s,
                            inner_e,
                            base_off,
                            line_starts,
                            true,
                            arena,
                            &mut members,
                        );
                    }
                    i = body_close;
                } else if i < end && bytes[i] == b';' {
                    i += 1;
                }

                if !tname.is_empty() {
                    let sp = span_at(line_starts, base_off + tok_start, base_off + i);
                    let ns = arena.intern_str(tname);
                    let anns = arena.push_children(&pending_anns);
                    let bts = arena.push_children(&base_ids);
                    let mems = arena.push_children(&members);
                    let mods = if pending_mods == SyntaxModifiers::NONE {
                        SyntaxModifiers::PUBLIC
                    } else {
                        pending_mods
                    };
                    let ty = arena.alloc(
                        sp,
                        NodePayload::TypeDeclaration {
                            kind,
                            name: ns,
                            modifiers: mods,
                            annotations: anns,
                            base_types: bts,
                            members: mems,
                        },
                    );
                    arena.set_parents(anns, ty);
                    arena.set_parents(bts, ty);
                    arena.set_parents(mems, ty);
                    out.push(ty);
                }
                pending_mods = SyntaxModifiers::NONE;
                pending_anns.clear();
            }
            "function" => {
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let nstart = i;
                while i < end && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let fname = raw[nstart..i].trim();
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < end && bytes[i] == b'<' {
                    i = skip_balanced(bytes, i, end, b'<', b'>');
                }
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }

                let mut param_ids = Vec::new();
                if i < end && bytes[i] == b'(' {
                    let p_open = i;
                    let p_close = skip_balanced(bytes, i, end, b'(', b')');
                    let (ps, pe) = inner_balanced_range(bytes, p_open, p_close, b')');
                    if pe > ps {
                        parse_haxe_params(
                            &raw[ps..pe],
                            span_at(line_starts, base_off + p_open, base_off + p_close),
                            arena,
                            &mut param_ids,
                        );
                    }
                    i = p_close;
                }

                // Optional `: ReturnType` before `{` or `;`
                let ret_start = i;
                while i < end && bytes[i] != b'{' && bytes[i] != b';' {
                    i += 1;
                }
                let ret_raw = raw[ret_start..i].trim();
                let return_type = ret_raw.strip_prefix(':').and_then(|r| {
                    let rt = r.trim();
                    if rt.is_empty() {
                        None
                    } else {
                        let s = arena.intern_str(rt);
                        Some(arena.alloc(
                            span_at(line_starts, base_off + ret_start, base_off + i),
                            NodePayload::TypeReference {
                                kind: TypeRefKind::Named,
                                name: s,
                                type_args: NodeRange::EMPTY,
                            },
                        ))
                    }
                });

                let mut body_node = None;
                if i < end && bytes[i] == b'{' {
                    let b_open = i;
                    let b_close = skip_balanced(bytes, i, end, b'{', b'}');
                    let (bs, be) = inner_balanced_range(bytes, b_open, b_close, b'}');
                    let mut calls = Vec::new();
                    if be > bs {
                        extract_haxe_calls(
                            &raw[bs..be],
                            &masked[bs..be],
                            base_off + bs,
                            line_starts,
                            arena,
                            &mut calls,
                        );
                    }
                    if !calls.is_empty() {
                        let stmts = arena.push_children(&calls);
                        let blk = arena.alloc(
                            span_at(line_starts, base_off + b_open, base_off + b_close),
                            NodePayload::BlockStatement {
                                statements: stmts,
                                has_comment: false,
                            },
                        );
                        arena.set_parents(stmts, blk);
                        body_node = Some(blk);
                    }
                    i = b_close;
                } else if i < end && bytes[i] == b';' {
                    i += 1;
                }

                if !fname.is_empty() {
                    let sp = span_at(line_starts, base_off + tok_start, base_off + i);
                    let ns = arena.intern_str(fname);
                    let anns = arena.push_children(&pending_anns);
                    let params = arena.push_children(&param_ids);
                    let fkind = if fname == "new" {
                        FunctionSyntaxKind::Constructor
                    } else if in_type {
                        FunctionSyntaxKind::Method
                    } else {
                        FunctionSyntaxKind::Function
                    };
                    let mods = if pending_mods == SyntaxModifiers::NONE {
                        SyntaxModifiers::PUBLIC
                    } else {
                        pending_mods
                    };
                    let fn_id = arena.alloc(
                        sp,
                        NodePayload::FunctionDeclaration {
                            kind: fkind,
                            name: ns,
                            receiver_type: SourceSlice::EMPTY,
                            modifiers: mods,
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
                pending_mods = SyntaxModifiers::NONE;
                pending_anns.clear();
            }
            "var" | "final" if in_type => {
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let nstart = i;
                while i < end && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let vname = raw[nstart..i].trim();
                let semi = find_stmt_end(bytes, i, end);
                if !vname.is_empty() {
                    let sp = span_at(line_starts, base_off + tok_start, base_off + semi);
                    let rest = &raw[i..semi];
                    let is_prop = rest.trim_start().starts_with('(');
                    let mkind = if kw == "final" {
                        MemberSyntaxKind::Constant
                    } else if is_prop {
                        MemberSyntaxKind::Property
                    } else {
                        MemberSyntaxKind::Field
                    };
                    let ns = arena.intern_str(vname);
                    let anns = arena.push_children(&pending_anns);
                    let mods = if pending_mods == SyntaxModifiers::NONE {
                        SyntaxModifiers::PUBLIC
                    } else {
                        pending_mods
                    };
                    let mem = arena.alloc(
                        sp,
                        NodePayload::MemberDeclaration {
                            kind: mkind,
                            name: ns,
                            modifiers: mods,
                            type_ref: None,
                            initializer: None,
                            annotations: anns,
                        },
                    );
                    arena.set_parents(anns, mem);
                    out.push(mem);
                }
                i = semi.min(end);
                pending_mods = SyntaxModifiers::NONE;
                pending_anns.clear();
            }
            _ => {
                pending_mods = SyntaxModifiers::NONE;
                pending_anns.clear();
                let semi = find_stmt_end(bytes, i, end);
                i = semi.min(end);
            }
        }
    }
}

fn haxe_modifier(kw: &str) -> Option<SyntaxModifiers> {
    match kw {
        "public" => Some(SyntaxModifiers::PUBLIC),
        "private" => Some(SyntaxModifiers::PRIVATE),
        "static" => Some(SyntaxModifiers::STATIC),
        "override" => Some(SyntaxModifiers::OVERRIDE),
        "final" => Some(SyntaxModifiers::SEALED),
        "extern" => Some(SyntaxModifiers::EXTERN),
        "inline" | "dynamic" | "macro" | "overload" => Some(SyntaxModifiers::NONE),
        _ => None,
    }
}

fn extract_haxe_bases(
    hdr: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let mut rest = hdr.trim();
    for kw in ["extends ", "implements "] {
        let mut search = rest;
        while let Some(pos) = search.find(kw) {
            let after = &search[pos + kw.len()..];
            let end_pos = after
                .find("extends ")
                .into_iter()
                .chain(after.find("implements "))
                .min()
                .unwrap_or(after.len());
            let list = after[..end_pos].trim();
            for item in split_top_level_commas(list) {
                let clean = item.split('<').next().unwrap_or("").trim();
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
                            is_interface: kw == "implements ",
                        },
                    );
                    arena.set_parent(tr, bt);
                    out.push(bt);
                }
            }
            search = &after[end_pos..];
        }
        rest = hdr.trim();
        let _ = rest;
    }
}

fn parse_haxe_params(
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
        let is_rest = t.starts_with("...");
        let lhs = t
            .split('=')
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches("...")
            .trim_start_matches('?');
        let (pname, ptype) = match lhs.split_once(':') {
            Some((n, ty)) => (n.trim(), Some(ty.trim())),
            None => (lhs.trim(), None),
        };
        if pname.is_empty() {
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
                passing_mode: if is_rest {
                    ParameterPassingMode::VariadicArgs
                } else {
                    ParameterPassingMode::Value
                },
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

fn extract_haxe_calls(
    raw: &str,
    masked: &str,
    base_off: usize,
    line_starts: &[usize],
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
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
                && !matches!(ident, "if" | "for" | "while" | "switch" | "catch" | "return" | "throw" | "new" | "function")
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

fn mask_c_comments_and_strings(src: &str) -> String {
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
    let mut brace = 0usize;
    let mut paren = 0usize;
    while i < end {
        match bytes[i] {
            b'{' => brace += 1,
            b'}' => {
                if brace == 0 {
                    return i;
                }
                brace -= 1;
                if brace == 0 && paren == 0 {
                    return i + 1;
                }
            }
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b';' if brace == 0 && paren == 0 => return i + 1,
            _ => {}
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
    fn parses_haxe_package_imports_types_methods_and_calls() {
        let src = r#"
package org.apache.thrift.protocol;

import org.apache.thrift.TException;
using Lambda;

interface TProtocol {
    public function writeMessageBegin(name:String, type:Int):Void;
}

class TBinaryProtocol extends TProtocolBase implements TProtocol {
    public var strictRead:Bool;

    public function new(trans:TTransport) {
        super(trans);
    }

    override public function writeMessageBegin(name:String, type:Int):Void {
        trans.writeAll(name);
    }
}

enum FieldType {
    Stop;
    Bool;
}

typedef MessageInfo = { name:String };
"#;
        let (arena, _) = HaxeParser
            .parse_to_uast(&ParseContext::new("src/TBinaryProtocol.hx", src))
            .expect("parse haxe");

        let namespaces: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(namespaces, vec!["org.apache.thrift.protocol"]);

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["org.apache.thrift.TException", "Lambda"]);

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(types.contains(&"TProtocol"));
        assert!(types.contains(&"TBinaryProtocol"));
        assert!(types.contains(&"FieldType"));
        assert!(types.contains(&"MessageInfo"));

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"new"));
        assert!(fns.contains(&"writeMessageBegin"));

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
        assert!(calls.contains(&("trans", "writeAll")));
    }

    #[test]
    fn handles_unclosed_delimiters_at_eof_with_multibyte_utf8_without_panicking() {
        let src_unclosed_fn = "class A { public function f(x:Int) { trace(\"\\é\"); // café";
        let (arena1, _) = HaxeParser
            .parse_to_uast(&ParseContext::new("src/A.hx", src_unclosed_fn))
            .expect("unclosed fn with trailing utf8");
        assert!(arena1.nodes.iter().any(|n| matches!(
            &n.payload,
            NodePayload::TypeDeclaration { name, .. } if arena1.slice_str(*name, src_unclosed_fn) == "A"
        )));

        let src_unclosed_params = "class B { public function g(a:Int, // ö";
        let (arena2, _) = HaxeParser
            .parse_to_uast(&ParseContext::new("src/B.hx", src_unclosed_params))
            .expect("unclosed params with trailing utf8");
        assert!(arena2.nodes.iter().any(|n| matches!(
            &n.payload,
            NodePayload::FunctionDeclaration { name, .. } if arena2.slice_str(*name, src_unclosed_params) == "g"
        )));
    }
}
