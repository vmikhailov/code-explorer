//! Pure UAST CUE configuration & schema parser (`.cue`) — zero `std::fs`.
//!
//! Lowers:
//! - `package <name>` -> `NamespaceDeclaration`
//! - `import "..."` / `import (...)` -> `ImportDeclaration`
//! - `#Definition: { ... }` / `#Alias: ...` / `name: { ... }` -> `TypeDeclaration` + `BaseTypeClause` + `MemberDeclaration`
//! - Top-level scalar/comprehension bindings (`name: expr`, `let x = ...`) -> `VariableDeclaration`
//! - Builtin/package function calls (`strings.Join(...)`, `json.Marshal(...)`) -> `CallExpression`

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    is_test_file_path, line_span, strip_utf8_bom, subslice_offset,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

use crate::uast_util::{LineIndex, make_tag_ann};

pub const ID: ParserId = ParserId("cue");

#[derive(Debug, Default, Clone, Copy)]
pub struct CueParser;

impl FileParser for CueParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cue"]
    }

    #[inline]
    fn extraction_policy(&self, _ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_cue_to_uast(ctx.source))
    }
}

#[derive(Debug, Clone)]
enum CueBlockKind {
    Struct {
        name: String,
        is_def: bool,
        is_private: bool,
        span: TextSpan,
        base_types: Vec<NodeId>,
        members: Vec<NodeId>,
    },
    ImportBlock,
    AnonBrace,
}

pub(crate) fn parse_cue_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let lines = LineIndex::new(source);
    let (body, base_off) = strip_utf8_bom(source);
    let mut top_kids: Vec<NodeId> = Vec::new();
    let mut stack: Vec<CueBlockKind> = Vec::new();
    let mut in_multiline_str: Option<&'static str> = None;

    let mut cur_off = base_off;
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let line_0based = idx as u32;
        process_cue_line(
            source,
            raw_line,
            cur_off,
            line_0based,
            &lines,
            &mut in_multiline_str,
            &mut stack,
            &mut arena,
            &mut top_kids,
        );
        cur_off += raw_line.len();
    }
    if cur_off < source.len() {
        let line_0based = lines.line_count().saturating_sub(1);
        process_cue_line(
            source,
            &source[cur_off..],
            cur_off,
            line_0based,
            &lines,
            &mut in_multiline_str,
            &mut stack,
            &mut arena,
            &mut top_kids,
        );
    }

    // Flush any unclosed struct blocks safely.
    while let Some(block) = stack.pop() {
        if let Some(node) = flush_cue_block(&mut arena, block) {
            push_to_parent_or_top(&mut stack, &mut top_kids, node);
        }
    }

    let children = arena.push_children(&top_kids);
    let root = arena.alloc(lines.full_span(), NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

#[allow(clippy::too_many_arguments)]
fn process_cue_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    _lines: &LineIndex,
    in_multiline_str: &mut Option<&'static str>,
    stack: &mut Vec<CueBlockKind>,
    arena: &mut UastArena,
    top_kids: &mut Vec<NodeId>,
) {
    if let Some(delim) = *in_multiline_str {
        if raw_line.contains(delim) {
            *in_multiline_str = None;
        }
        return;
    }

    let code = strip_cue_line_comment(raw_line);
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed.contains("\"\"\"") && trimmed.matches("\"\"\"").count() % 2 == 1 {
        *in_multiline_str = Some("\"\"\"");
    } else if trimmed.contains("'''") && trimmed.matches("'''").count() % 2 == 1 {
        *in_multiline_str = Some("'''");
    }

    let abs_trim = line_start + subslice_offset(raw_line, trimmed);
    let sp = line_span(abs_trim, abs_trim + trimmed.len(), line_0based);

    // Handle import block entries
    if matches!(stack.last(), Some(CueBlockKind::ImportBlock)) {
        if trimmed.starts_with(')') {
            stack.pop();
            return;
        }
        emit_cue_import_item(source, trimmed, sp, arena, top_kids);
        return;
    }

    // Close brace(s) at start of line
    let mut rest = trimmed;
    while rest.starts_with('}') {
        if let Some(block) = stack.pop()
            && let Some(node) = flush_cue_block(arena, block)
        {
            push_to_parent_or_top(stack, top_kids, node);
        }
        rest = rest[1..].trim_start();
        if rest.starts_with(',') {
            rest = rest[1..].trim_start();
        }
    }
    if rest.is_empty() {
        return;
    }

    // `package foo`
    if stack.is_empty()
        && let Some(after) = rest.strip_prefix("package ")
    {
        let pkg = after
            .split(|c: char| c.is_ascii_whitespace() || c == ';')
            .next()
            .unwrap_or("")
            .trim();
        if !pkg.is_empty() {
            let off = subslice_offset(source, pkg);
            top_kids.push(arena.alloc(
                sp,
                NodePayload::NamespaceDeclaration {
                    name: SourceSlice::new(off, off + pkg.len()),
                    modifiers: SyntaxModifiers::PUBLIC,
                    is_file_scoped: true,
                    children: NodeRange::EMPTY,
                },
            ));
        }
        return;
    }

    // `import (...)` or `import "pkg"` or `import alias "pkg"`
    if stack.is_empty()
        && let Some(after) = rest.strip_prefix("import")
        && after.starts_with(|c: char| c.is_ascii_whitespace() || c == '(')
    {
        let imp_rest = after.trim();
        if imp_rest.starts_with('(') {
            let inside = imp_rest.trim_start_matches('(').trim();
            if let Some(before_close) = inside.strip_suffix(')') {
                emit_cue_import_item(source, before_close.trim(), sp, arena, top_kids);
            } else {
                if !inside.is_empty() {
                    emit_cue_import_item(source, inside, sp, arena, top_kids);
                }
                stack.push(CueBlockKind::ImportBlock);
            }
        } else {
            emit_cue_import_item(source, imp_rest, sp, arena, top_kids);
        }
        return;
    }

    // Inside a struct block: check embedded `#Base` reference (e.g. `#Base`, `...`, `pkg.#Base`)
    if let Some(CueBlockKind::Struct { base_types, .. }) = stack.last_mut()
        && !rest.contains(':')
        && !rest.contains('=')
        && !rest.starts_with('@')
        && !rest.starts_with("if ")
        && !rest.starts_with("for ")
        && !rest.starts_with("let ")
        && let Some(base_ident) = parse_cue_embed_ref(rest)
    {
        let tref_slice = arena.intern_str(base_ident);
        let tref = arena.alloc(
            sp,
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: tref_slice,
                type_args: NodeRange::EMPTY,
            },
        );
        let bt = arena.alloc(
            sp,
            NodePayload::BaseTypeClause {
                type_ref: tref,
                is_interface: false,
            },
        );
        arena.set_parent(tref, bt);
        base_types.push(bt);
        return;
    }

    // `let name = expr`
    if let Some(after) = rest.strip_prefix("let ")
        && let Some((lhs, rhs)) = after.split_once('=')
    {
        let name = lhs.trim();
        if is_valid_cue_ident(name) {
            let n_slice = arena.intern_str(name);
            let mut init_calls = Vec::new();
            extract_cue_calls(rhs, sp, arena, &mut init_calls);
            let var_id = arena.alloc(
                sp,
                NodePayload::VariableDeclaration {
                    name: n_slice,
                    modifiers: SyntaxModifiers::PRIVATE,
                    is_global: stack.is_empty(),
                    type_ref: None,
                    initializer: init_calls.first().copied(),
                },
            );
            if let Some(&cid) = init_calls.first() {
                arena.set_parent(cid, var_id);
            }
            push_to_parent_or_top(stack, top_kids, var_id);
            for c in init_calls.into_iter().skip(1) {
                push_to_parent_or_top(stack, top_kids, c);
            }
        }
        return;
    }

    // `key: value` or `key?: value` or `key!: value` or `key :: value` (CUE field/definition)
    if let Some((raw_key, rhs)) = split_cue_field(rest) {
        let clean_key = raw_key
            .trim()
            .trim_end_matches(['?', '!'])
            .trim()
            .trim_matches(['"', '\'']);
        let is_def = clean_key.starts_with('#') || clean_key.starts_with("_#");
        let is_private = clean_key.starts_with('_');
        let mods = if is_private {
            SyntaxModifiers::PRIVATE
        } else {
            SyntaxModifiers::PUBLIC
        };

        // Determine if RHS opens a multi-line `{ ... }` struct block
        let rhs_trim = rhs.trim();
        let opens_block = count_unquoted_braces(rhs_trim) > 0;
        let closes_same_line = count_unquoted_braces(rhs_trim) == 0 && rhs_trim.contains('{');

        if is_def && opens_block {
            stack.push(CueBlockKind::Struct {
                name: clean_key.to_owned(),
                is_def: true,
                is_private,
                span: sp,
                base_types: Vec::new(),
                members: Vec::new(),
            });
            return;
        }
        if is_def && !opens_block {
            let mut base_types = Vec::new();
            let mut members = Vec::new();
            if closes_same_line {
                extract_inline_cue_members(rhs_trim, sp, arena, &mut members, &mut base_types);
            } else {
                extract_cue_rhs_bases(rhs_trim, sp, arena, &mut base_types);
            }
            let mut anns = vec![make_tag_ann(arena, sp, "cue:definition", &[clean_key])];
            let ann_range = arena.push_children(&anns);
            anns.clear();
            let bt_range = arena.push_children(&base_types);
            let mem_range = arena.push_children(&members);
            let name_slice = arena.intern_str(clean_key);
            let kind = if closes_same_line {
                TypeSyntaxKind::Struct
            } else {
                TypeSyntaxKind::TypeAlias
            };
            let ty = arena.alloc(
                sp,
                NodePayload::TypeDeclaration {
                    kind,
                    name: name_slice,
                    modifiers: mods,
                    annotations: ann_range,
                    base_types: bt_range,
                    members: mem_range,
                },
            );
            arena.set_parents(ann_range, ty);
            arena.set_parents(bt_range, ty);
            arena.set_parents(mem_range, ty);
            push_to_parent_or_top(stack, top_kids, ty);
            return;
        }

        if opens_block && is_valid_cue_ident(clean_key) {
            stack.push(CueBlockKind::Struct {
                name: clean_key.to_owned(),
                is_def: false,
                is_private,
                span: sp,
                base_types: Vec::new(),
                members: Vec::new(),
            });
            return;
        }

        if is_valid_cue_ident(clean_key) {
            let k_slice = arena.intern_str(clean_key);
            let type_ref = parse_cue_scalar_type_ref(rhs_trim, sp, arena);
            if let Some(CueBlockKind::Struct { members, .. }) = stack.last_mut() {
                let mem = arena.alloc(
                    sp,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name: k_slice,
                        modifiers: mods,
                        type_ref,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                );
                if let Some(tr) = type_ref {
                    arena.set_parent(tr, mem);
                }
                members.push(mem);
            } else if closes_same_line {
                let mut base_types = Vec::new();
                let mut members = Vec::new();
                extract_inline_cue_members(rhs_trim, sp, arena, &mut members, &mut base_types);
                let bt_range = arena.push_children(&base_types);
                let mem_range = arena.push_children(&members);
                let ty = arena.alloc(
                    sp,
                    NodePayload::TypeDeclaration {
                        kind: TypeSyntaxKind::Struct,
                        name: k_slice,
                        modifiers: mods,
                        annotations: NodeRange::EMPTY,
                        base_types: bt_range,
                        members: mem_range,
                    },
                );
                arena.set_parents(bt_range, ty);
                arena.set_parents(mem_range, ty);
                top_kids.push(ty);
            } else {
                let var_id = arena.alloc(
                    sp,
                    NodePayload::VariableDeclaration {
                        name: k_slice,
                        modifiers: mods,
                        is_global: true,
                        type_ref,
                        initializer: None,
                    },
                );
                if let Some(tr) = type_ref {
                    arena.set_parent(tr, var_id);
                }
                top_kids.push(var_id);
            }
            extract_cue_calls(rhs_trim, sp, arena, top_kids);
            return;
        }
    }

    // Track unkeyed `{ ... }` blocks (e.g., comprehensions `for k, v in x { ... }`)
    let delta = count_unquoted_braces(rest);
    if delta > 0 {
        for _ in 0..delta {
            stack.push(CueBlockKind::AnonBrace);
        }
    }
    extract_cue_calls(rest, sp, arena, top_kids);
}

fn flush_cue_block(arena: &mut UastArena, block: CueBlockKind) -> Option<NodeId> {
    match block {
        CueBlockKind::Struct {
            name,
            is_def,
            is_private,
            span,
            base_types,
            members,
        } => {
            let mods = if is_private {
                SyntaxModifiers::PRIVATE
            } else {
                SyntaxModifiers::PUBLIC
            };
            let anns = if is_def {
                let a = make_tag_ann(arena, span, "cue:definition", &[&name]);
                arena.push_children(&[a])
            } else {
                NodeRange::EMPTY
            };
            let bt_range = arena.push_children(&base_types);
            let mem_range = arena.push_children(&members);
            let name_slice = arena.intern_str(&name);
            let ty = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: name_slice,
                    modifiers: mods,
                    annotations: anns,
                    base_types: bt_range,
                    members: mem_range,
                },
            );
            arena.set_parents(anns, ty);
            arena.set_parents(bt_range, ty);
            arena.set_parents(mem_range, ty);
            Some(ty)
        }
        CueBlockKind::ImportBlock | CueBlockKind::AnonBrace => None,
    }
}

fn push_to_parent_or_top(stack: &mut [CueBlockKind], top_kids: &mut Vec<NodeId>, node: NodeId) {
    for frame in stack.iter_mut().rev() {
        if let CueBlockKind::Struct { members, .. } = frame {
            members.push(node);
            return;
        }
    }
    top_kids.push(node);
}

fn emit_cue_import_item(
    source: &str,
    item: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let trimmed = item.trim().trim_end_matches(',');
    if trimmed.is_empty() {
        return;
    }
    // `alias "pkg/path"` or `"pkg/path"`
    let Some(qstart) = trimmed.find('"') else {
        return;
    };
    let Some(qend_rel) = trimmed[qstart + 1..].find('"') else {
        return;
    };
    let pkg = &trimmed[qstart + 1..qstart + 1 + qend_rel];
    if pkg.is_empty() {
        return;
    }
    let alias_part = trimmed[..qstart].trim();
    let alias = if alias_part.is_empty() {
        SourceSlice::EMPTY
    } else {
        let aoff = subslice_offset(source, alias_part);
        SourceSlice::new(aoff, aoff + alias_part.len())
    };
    let soff = subslice_offset(source, pkg);
    out.push(arena.alloc(
        sp,
        NodePayload::ImportDeclaration {
            source: SourceSlice::new(soff, soff + pkg.len()),
            alias,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    ));
}

fn strip_cue_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + line[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && !in_dq && b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn count_unquoted_braces(s: &str) -> i32 {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut depth = 0i32;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + s[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && !in_dq {
            if b == b'{' {
                depth += 1;
            } else if b == b'}' {
                depth -= 1;
            }
        }
        i += 1;
    }
    depth
}

fn split_cue_field(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + line[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && !in_dq {
            match b {
                b'(' => paren += 1,
                b')' => paren -= 1,
                b'[' => bracket += 1,
                b']' => bracket -= 1,
                b'{' => return None,
                b':' if paren == 0 && bracket == 0 => {
                    // CUE supports `::` (legacy def) and `:` (field/def)
                    let rhs_start = if bytes.get(i + 1) == Some(&b':') {
                        i + 2
                    } else {
                        i + 1
                    };
                    return Some((&line[..i], &line[rhs_start..]));
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn is_valid_cue_ident(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(char::is_whitespace)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'#' | b'$' | b'-' | b'.'))
        && s.bytes()
            .any(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'#'))
}

fn parse_cue_embed_ref(rest: &str) -> Option<&str> {
    let tok = rest.trim().trim_end_matches([',', '&', '|']).trim();
    if tok.starts_with('#') || tok.contains(".#") {
        let ident = tok.split(|c: char| c.is_ascii_whitespace() || c == '{').next()?;
        if is_valid_cue_ident(ident) {
            return Some(ident);
        }
    }
    None
}

fn parse_cue_scalar_type_ref(rhs: &str, sp: TextSpan, arena: &mut UastArena) -> Option<NodeId> {
    let tok = rhs
        .trim()
        .split(['&', '|', '='])
        .next()
        .unwrap_or("")
        .trim();
    if tok.is_empty() || tok.starts_with('"') || tok.starts_with('\'') || tok.starts_with('[') || tok.starts_with('{') {
        return None;
    }
    if tok.starts_with('#')
        || matches!(
            tok,
            "string" | "int" | "float" | "number" | "bool" | "bytes" | "uint"
        )
    {
        let s = arena.intern_str(tok);
        return Some(arena.alloc(
            sp,
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: s,
                type_args: NodeRange::EMPTY,
            },
        ));
    }
    None
}

fn extract_cue_rhs_bases(rhs: &str, sp: TextSpan, arena: &mut UastArena, bases: &mut Vec<NodeId>) {
    for part in rhs.split(['&', '|']) {
        let tok = part.trim();
        if (tok.starts_with('#') || tok.contains(".#")) && is_valid_cue_ident(tok) {
            let s = arena.intern_str(tok);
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
                    is_interface: false,
                },
            );
            arena.set_parent(tr, bt);
            bases.push(bt);
        }
    }
}

fn extract_inline_cue_members(
    rhs: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    members: &mut Vec<NodeId>,
    bases: &mut Vec<NodeId>,
) {
    let Some(open) = rhs.find('{') else {
        return;
    };
    let Some(close) = rhs.rfind('}') else {
        return;
    };
    if close <= open {
        return;
    }
    let inner = &rhs[open + 1..close];
    for seg in inner.split(',') {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        if let Some((k, v)) = split_cue_field(s) {
            let key = k.trim().trim_end_matches(['?', '!']).trim();
            if is_valid_cue_ident(key) {
                let ks = arena.intern_str(key);
                let tr = parse_cue_scalar_type_ref(v, sp, arena);
                let mem = arena.alloc(
                    sp,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name: ks,
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: tr,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                );
                if let Some(t) = tr {
                    arena.set_parent(t, mem);
                }
                members.push(mem);
            }
        } else if let Some(b) = parse_cue_embed_ref(s) {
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
            bases.push(bt);
        }
    }
}

fn extract_cue_calls(expr: &str, sp: TextSpan, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let bytes = expr.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + expr[i + 1..].chars().next().map_or(0, char::len_utf8);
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
            let ident = &expr[start..i];
            let mut j = i;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'(' && !ident.is_empty() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::SyntaxKind;

    #[test]
    fn parses_cue_package_imports_definitions_structs_and_calls() {
        let src = r#"
package vector

import (
    "strings"
    k8s "k8s.io/api/core/v1"
)

#BaseComponent: {
    type: string
    inputs?: [...string]
}

#HttpSink: {
    #BaseComponent
    uri: string
    endpoint: strings.Join(["https://", uri], "")
}

service: {
    port: int | *8080
    _internal: string
}
"#;
        let (arena, root) = CueParser
            .parse_to_uast(&ParseContext::new("config/sinks.cue", src))
            .expect("parse cue");
        let _ = root;
        let namespaces: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(namespaces, vec!["vector"]);

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["strings", "k8s.io/api/core/v1"]);

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(types.contains(&"#BaseComponent"));
        assert!(types.contains(&"#HttpSink"));
        assert!(types.contains(&"service"));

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
        assert!(calls.contains(&("strings", "Join")));
        assert!(
            arena
                .nodes
                .iter()
                .any(|n| n.syntax_kind() == SyntaxKind::MemberDeclaration)
        );
    }
}
