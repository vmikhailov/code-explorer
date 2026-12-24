//! Pure UAST D language parser (`.d`) with Make/GCC depfile detection — zero `std::fs`.
//!
//! **CRITICAL**: Make/GCC `.d` dependency files (`target.o: src.c include/foo.h ...`)
//! are detected via [`is_make_depfile`] and skipped cleanly with zero symbols and zero
//! `ScanIssue`s!
//!
//! For genuine D source files, lowers:
//! - `module foo.bar;` -> `NamespaceDeclaration`
//! - `import std.stdio, ...;` -> `ImportDeclaration`
//! - `class` / `struct` / `interface` / `enum` / `union` / `template` / `alias` -> `TypeDeclaration` + `BaseTypeClause`
//! - Functions / methods / constructors / `unittest` -> `FunctionDeclaration` + `ParameterDeclaration` + `CallExpression`s

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("dlang");

#[derive(Debug, Default, Clone, Copy)]
pub struct DlangParser;

impl FileParser for DlangParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["d"]
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.d") || is_test_file_path(rel_path)
    }

    fn should_skip_content(&self, source: &str) -> bool {
        is_make_depfile(source)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        if is_make_depfile(ctx.source) {
            return Ok(empty_document(ctx.source));
        }
        Ok(parse_dlang_to_uast(ctx.source))
    }
}

/// Detects Make / GCC / Clang / Ninja `.d` dependency files (`target.o: src.c header.h ...`)
/// so C/C++ build artifacts are never misparsed as D source files.
pub(crate) fn is_make_depfile(source: &str) -> bool {
    let (body, _) = strip_utf8_bom(source);
    let mut first_rule: Option<&str> = None;
    for raw in body.lines().take(40) {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        // D source files start with D comments (`//`, `/*`, `/+`) or D declarations (`module `, `import `, etc.)
        if t.starts_with("//")
            || t.starts_with("/*")
            || t.starts_with("/+")
            || t.starts_with("module ")
            || t.starts_with("import ")
            || t.starts_with("public import ")
            || t.starts_with("private import ")
            || t.starts_with("class ")
            || t.starts_with("struct ")
            || t.starts_with("interface ")
            || t.starts_with("enum ")
            || t.starts_with("template ")
            || t.starts_with("unittest")
        {
            return false;
        }
        first_rule = Some(t);
        break;
    }
    let Some(line) = first_rule else {
        return false;
    };
    // Make rules cannot contain `;`, `{`, `}`, `"` before `:` and never use `::`.
    if line.contains(';') || line.contains('{') || line.contains('}') {
        return false;
    }
    // Find `:` that is not a Windows drive letter (`C:\...`) and not `::`
    let Some(colon_pos) = find_dep_colon(line) else {
        return false;
    };
    let lhs = line[..colon_pos].trim();
    let rhs = line[colon_pos + 1..].trim();
    if lhs.is_empty() || lhs.contains(['=', '(', ')', '"']) {
        return false;
    }
    // Target looks like object/dep/path target or line uses Makefile backslash continuation / empty `-MP` target
    let lhs_looks_like_target = lhs.split_whitespace().any(|tok| {
        tok.contains('/')
            || tok.contains('\\')
            || [
                ".o", ".obj", ".lo", ".d", ".a", ".so", ".dll", ".exe", ".lib", ".res", ".pch",
                ".gch", ".pcm", ".h", ".hpp", ".c", ".cpp",
            ]
            .iter()
            .any(|ext| tok.to_ascii_lowercase().ends_with(ext))
    });
    let rhs_looks_like_deps = rhs.is_empty()
        || rhs.ends_with('\\')
        || rhs.split_whitespace().any(|tok| {
            tok.contains('/')
                || tok.contains('\\')
                || tok.ends_with(".c")
                || tok.ends_with(".cpp")
                || tok.ends_with(".cc")
                || tok.ends_with(".h")
                || tok.ends_with(".hpp")
                || tok.ends_with(".hh")
        });
    lhs_looks_like_target && rhs_looks_like_deps
}

fn find_dep_colon(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b':' {
            // Skip `::`
            if bytes.get(i + 1) == Some(&b':') {
                i += 2;
                continue;
            }
            // Skip Windows drive letter `C:\` or `C:/`
            let is_drive = i == 1
                && bytes[0].is_ascii_alphabetic()
                && matches!(bytes.get(i + 1), Some(&b'\\') | Some(&b'/'));
            if !is_drive {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn empty_document(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity(4);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(
        doc_span,
        NodePayload::Document {
            children: NodeRange::EMPTY,
        },
    );
    arena.root = Some(root);
    (arena, root)
}

pub(crate) fn parse_dlang_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let line_starts = compute_line_starts(source);
    let (body, base_off) = strip_utf8_bom(source);
    let masked = mask_d_comments_and_strings(body);
    let mut top_kids = Vec::new();

    parse_d_scope(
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
fn parse_d_scope(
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

    while i < end {
        while i < end && (bytes[i].is_ascii_whitespace() || bytes[i] == b';') {
            i += 1;
        }
        if i >= end {
            break;
        }

        // Skip `#line` / `#!` directives
        if bytes[i] == b'#' {
            while i < end && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Skip `@safe`, `@nogc`, `@trusted`, `@property`, `@disable`, etc.
        if bytes[i] == b'@' {
            i += 1;
            while i < end && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < end && bytes[i] == b'(' {
                i = skip_balanced(bytes, i, end, b'(', b')');
            }
            continue;
        }

        // `module foo.bar;`
        if !in_type && masked[i..end].starts_with("module ") {
            let kw_start = i;
            i += "module ".len();
            let semi = find_stmt_end(bytes, i, end);
            let mname = raw[i..semi].trim().trim_end_matches(';').trim();
            if !mname.is_empty() {
                let sp = span_at(line_starts, base_off + kw_start, base_off + semi);
                let ns = arena.intern_str(mname);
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
            continue;
        }

        // `import a.b, c.d : sym;`
        if masked[i..end].starts_with("import ") {
            let kw_start = i;
            i += "import ".len();
            let semi = find_stmt_end(bytes, i, end);
            let imp_str = raw[i..semi].trim().trim_end_matches(';').trim();
            let sp = span_at(line_starts, base_off + kw_start, base_off + semi);
            for part in imp_str.split(',') {
                let mod_name = part
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .split('=')
                    .next_back()
                    .unwrap_or("")
                    .trim();
                if is_d_dotted_ident(mod_name) {
                    let ss = arena.intern_str(mod_name);
                    out.push(arena.alloc(
                        sp,
                        NodePayload::ImportDeclaration {
                            source: ss,
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: pending_mods.contains(SyntaxModifiers::PUBLIC),
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
                }
            }
            i = semi.min(end);
            pending_mods = SyntaxModifiers::NONE;
            continue;
        }

        // `alias NewName = OldType;`
        if masked[i..end].starts_with("alias ") {
            let kw_start = i;
            i += "alias ".len();
            let semi = find_stmt_end(bytes, i, end);
            let body_str = raw[i..semi].trim().trim_end_matches(';').trim();
            if let Some((lhs, _)) = body_str.split_once('=') {
                let aname = lhs.split(['(', ' ']).next().unwrap_or("").trim();
                if is_d_ident(aname) {
                    let sp = span_at(line_starts, base_off + kw_start, base_off + semi);
                    let ns = arena.intern_str(aname);
                    out.push(arena.alloc(
                        sp,
                        NodePayload::TypeDeclaration {
                            kind: TypeSyntaxKind::TypeAlias,
                            name: ns,
                            modifiers: if pending_mods == SyntaxModifiers::NONE {
                                SyntaxModifiers::PUBLIC
                            } else {
                                pending_mods
                            },
                            annotations: NodeRange::EMPTY,
                            base_types: NodeRange::EMPTY,
                            members: NodeRange::EMPTY,
                        },
                    ));
                }
            }
            i = semi.min(end);
            pending_mods = SyntaxModifiers::NONE;
            continue;
        }

        // `unittest { ... }`
        if !in_type && masked[i..end].starts_with("unittest") && bytes.get(i + 8).is_none_or(|b| b.is_ascii_whitespace() || *b == b'{') {
            i += 8;
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < end && bytes[i] == b'{' {
                i = skip_balanced(bytes, i, end, b'{', b'}');
            }
            pending_mods = SyntaxModifiers::NONE;
            continue;
        }

        // Scan header up to `{` or `;`
        let stmt_start = i;
        while i < end && bytes[i] != b'{' && bytes[i] != b';' {
            if bytes[i] == b'(' {
                i = skip_balanced(bytes, i, end, b'(', b')');
                continue;
            }
            i += 1;
        }
        let header_raw = raw[stmt_start..i].trim();
        let (mods, rest_hdr) = split_d_modifiers(header_raw);
        pending_mods.insert(mods);

        // Standalone visibility block `public:` or `private:`
        if rest_hdr.ends_with(':') && !rest_hdr.contains('(') {
            i += 1;
            continue;
        }

        // Type declarations: `class`, `struct`, `interface`, `enum`, `union`, `template`
        if let Some((tkind, tname, bases_str)) = parse_d_type_header(rest_hdr) {
            let mut members = Vec::new();
            let mut end_pos = i;
            if i < end && bytes[i] == b'{' {
                let b_open = i;
                let b_close = skip_balanced(bytes, i, end, b'{', b'}');
                let (ts, te) = inner_balanced_range(bytes, b_open, b_close, b'}');
                if tkind != TypeSyntaxKind::Enum && te > ts {
                    parse_d_scope(
                        raw,
                        masked,
                        ts,
                        te,
                        base_off,
                        line_starts,
                        true,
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
                    let clean = b.split(['!', '(']).next().unwrap_or("").trim();
                    if is_d_dotted_ident(clean) {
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
                    annotations: NodeRange::EMPTY,
                    base_types: bts,
                    members: mems,
                },
            );
            arena.set_parents(bts, ty);
            arena.set_parents(mems, ty);
            out.push(ty);

            i = end_pos;
            pending_mods = SyntaxModifiers::NONE;
            continue;
        }

        // Function / method / constructor / destructor
        if let Some((ret_ty, fn_name, params_raw)) = parse_d_callable_header(rest_hdr) {
            let mut end_pos = i;
            let mut body_node = None;
            if i < end && bytes[i] == b'{' {
                let b_open = i;
                let b_close = skip_balanced(bytes, i, end, b'{', b'}');
                let (fs, fe) = inner_balanced_range(bytes, b_open, b_close, b'}');
                if fe > fs {
                    body_node = extract_d_body_calls(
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
            let mut param_ids = Vec::new();
            parse_d_params(params_raw, sp, arena, &mut param_ids);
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
            let fkind = if fn_name == "this" {
                FunctionSyntaxKind::Constructor
            } else if fn_name == "~this" {
                FunctionSyntaxKind::Destructor
            } else if in_type {
                FunctionSyntaxKind::Method
            } else {
                FunctionSyntaxKind::Function
            };
            let eff_mods = if pending_mods == SyntaxModifiers::NONE {
                SyntaxModifiers::PUBLIC
            } else {
                pending_mods
            };
            let ns = arena.intern_str(fn_name);
            let fn_id = arena.alloc(
                sp,
                NodePayload::FunctionDeclaration {
                    kind: fkind,
                    name: ns,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: eff_mods,
                    annotations: NodeRange::EMPTY,
                    parameters: params,
                    return_type,
                    body: body_node,
                },
            );
            arena.set_parents(params, fn_id);
            if let Some(rt) = return_type {
                arena.set_parent(rt, fn_id);
            }
            if let Some(b) = body_node {
                arena.set_parent(b, fn_id);
            }
            out.push(fn_id);
            i = end_pos;
            pending_mods = SyntaxModifiers::NONE;
            continue;
        }

        // Field / member inside type
        if in_type && !rest_hdr.is_empty() {
            let lhs = rest_hdr.split('=').next().unwrap_or("").trim();
            if let Some(fname) = lhs.split_whitespace().last()
                && is_d_ident(fname)
            {
                let end_pos = if i < end && bytes[i] == b';' { i + 1 } else { i };
                let sp = span_at(line_starts, base_off + stmt_start, base_off + end_pos);
                let ns = arena.intern_str(fname);
                let mkind = if pending_mods.contains(SyntaxModifiers::CONST) {
                    MemberSyntaxKind::Constant
                } else {
                    MemberSyntaxKind::Field
                };
                out.push(arena.alloc(
                    sp,
                    NodePayload::MemberDeclaration {
                        kind: mkind,
                        name: ns,
                        modifiers: if pending_mods == SyntaxModifiers::NONE {
                            SyntaxModifiers::PUBLIC
                        } else {
                            pending_mods
                        },
                        type_ref: None,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
                i = end_pos;
                pending_mods = SyntaxModifiers::NONE;
                continue;
            }
        }

        if i < end && bytes[i] == b'{' {
            i = skip_balanced(bytes, i, end, b'{', b'}');
        } else if i < end {
            i += 1;
        }
        pending_mods = SyntaxModifiers::NONE;
    }
}

fn split_d_modifiers(raw: &str) -> (SyntaxModifiers, &str) {
    let mut mods = SyntaxModifiers::NONE;
    let mut rest = raw.trim_start();
    loop {
        if rest.starts_with('@') {
            if let Some(end_idx) = rest.find(|c: char| c.is_ascii_whitespace()) {
                rest = rest[end_idx..].trim_start();
                continue;
            }
            break;
        }
        let Some(tok_end) = rest.find(|c: char| c.is_ascii_whitespace()) else {
            break;
        };
        let tok = &rest[..tok_end];
        match tok {
            "public" | "export" => mods.insert(SyntaxModifiers::PUBLIC),
            "private" => mods.insert(SyntaxModifiers::PRIVATE),
            "protected" => mods.insert(SyntaxModifiers::PROTECTED),
            "package" => mods.insert(SyntaxModifiers::INTERNAL),
            "static" => mods.insert(SyntaxModifiers::STATIC),
            "abstract" => mods.insert(SyntaxModifiers::ABSTRACT),
            "override" => mods.insert(SyntaxModifiers::OVERRIDE),
            "final" => mods.insert(SyntaxModifiers::SEALED),
            "const" | "immutable" => mods.insert(SyntaxModifiers::CONST),
            "pure" | "nothrow" | "ref" | "scope" | "shared" | "synchronized" => {}
            _ => break,
        }
        rest = rest[tok_end..].trim_start();
    }
    (mods, rest)
}

fn parse_d_type_header(hdr: &str) -> Option<(TypeSyntaxKind, &str, Option<&str>)> {
    for (kw, kind) in [
        ("class ", TypeSyntaxKind::Class),
        ("struct ", TypeSyntaxKind::Struct),
        ("interface ", TypeSyntaxKind::Interface),
        ("enum ", TypeSyntaxKind::Enum),
        ("union ", TypeSyntaxKind::Union),
        ("template ", TypeSyntaxKind::Struct),
    ] {
        if let Some(after) = hdr.strip_prefix(kw) {
            let (left, bases) = match after.split_once(':') {
                Some((l, r)) => (l.trim(), Some(r.trim())),
                None => (after.trim(), None),
            };
            let name = left.split(['(', ' ']).next().unwrap_or("").trim();
            if is_d_ident(name) {
                return Some((kind, name, bases));
            }
        }
    }
    None
}

fn parse_d_callable_header(hdr: &str) -> Option<(Option<&str>, &str, &str)> {
    let open = hdr.find('(')?;
    let close = hdr.rfind(')')?;
    if close < open {
        return None;
    }
    let before = hdr[..open].trim();
    if before.contains('=') || before.starts_with("extern") || before.starts_with("version") {
        return None;
    }
    // Handle D template functions `T foo(T)(T x)` by stripping second `(params)` or using first
    let fn_name_raw = before.split_whitespace().last()?.trim();
    let fn_name = fn_name_raw.split('(').next().unwrap_or("").trim();
    if !is_d_ident(fn_name.trim_start_matches('~')) {
        return None;
    }
    let ret = before[..before.len() - fn_name_raw.len()].trim();
    Some((
        (!ret.is_empty()).then_some(ret),
        fn_name,
        &hdr[open + 1..close],
    ))
}

fn parse_d_params(
    params_raw: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    for p in params_raw.split(',') {
        let t = p.trim();
        if t.is_empty() || t == "..." {
            continue;
        }
        let lhs = t.split('=').next().unwrap_or("").trim();
        let mut toks: Vec<&str> = lhs.split_whitespace().collect();
        let Some(pname) = toks.pop() else {
            continue;
        };
        let clean = pname.trim_end_matches("...");
        if !is_d_ident(clean) {
            continue;
        }
        let mode = if pname.ends_with("...") {
            ParameterPassingMode::VariadicArgs
        } else if toks.contains(&"ref") {
            ParameterPassingMode::Ref
        } else if toks.contains(&"out") {
            ParameterPassingMode::Out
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

fn extract_d_body_calls(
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
                        | "assert" | "cast" | "typeof" | "sizeof"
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

fn mask_d_comments_and_strings(src: &str) -> String {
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
        // D nested `/+ ... +/` comments
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'+') {
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'+') {
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    depth += 1;
                    i += 2;
                    continue;
                }
                if bytes[i] == b'+' && bytes.get(i + 1) == Some(&b'/') {
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    depth -= 1;
                    i += 2;
                    continue;
                }
                if bytes[i] != b'\n' {
                    out[i] = b' ';
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' || bytes[i] == b'`' {
            let q = bytes[i];
            out[i] = b' ';
            i += 1;
            while i < bytes.len() {
                if q != b'`' && bytes[i] == b'\\' && i + 1 < bytes.len() {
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

fn is_d_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
}

fn is_d_dotted_ident(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(is_d_ident)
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
    fn skips_make_and_gcc_dependency_files_with_zero_symbols() {
        let depfile = r#"
CMakeFiles/glib.dir/garray.c.o: ../glib/garray.c \
  ../glib/garray.h \
  /usr/include/stdint.h
../glib/garray.h:
"#;
        assert!(is_make_depfile(depfile));
        assert!(DlangParser.should_skip_content(depfile));
        let (arena, _) = DlangParser
            .parse_to_uast(&ParseContext::new("build/garray.c.d", depfile))
            .expect("skip depfile");
        assert_eq!(arena.nodes.len(), 1, "depfile must emit Document only with zero symbols");
    }

    #[test]
    fn parses_dlang_module_imports_types_functions_and_calls() {
        let src = r#"
module thrift.transport.socket;

import std.socket;
import std.conv : to;

interface TTransport {
    void open();
}

class TSocket : TTransport {
    private string host;

    this(string h) {
        host = h;
    }

    override void open() {
        connect_socket(host);
    }
}

void helper_fn(int count) {
    writeln(count);
}
"#;
        assert!(!is_make_depfile(src));
        assert!(!DlangParser.should_skip_content(src));

        let (arena, _) = DlangParser
            .parse_to_uast(&ParseContext::new("src/thrift/transport/socket.d", src))
            .expect("parse dlang");

        let namespaces: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(namespaces, vec!["thrift.transport.socket"]);

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["std.socket", "std.conv"]);

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(types.contains(&"TTransport"));
        assert!(types.contains(&"TSocket"));

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"this"));
        assert!(fns.contains(&"open"));
        assert!(fns.contains(&"helper_fn"));

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"connect_socket"));
        assert!(calls.contains(&"writeln"));
    }

    #[test]
    fn handles_unclosed_delimiters_at_eof_with_multibyte_utf8_without_panicking() {
        let src = "module demo; class Foo { void bar() { writeln(\"\\é\"); // café";
        let (arena, _) = DlangParser
            .parse_to_uast(&ParseContext::new("src/demo.d", src))
            .expect("unclosed dlang with trailing utf8");
        assert!(arena.nodes.iter().any(|n| matches!(
            &n.payload,
            NodePayload::TypeDeclaration { name, .. } if arena.slice_str(*name, src) == "Foo"
        )));
    }
}
