//! Single-pass typed `u16 kind_id` Tree-sitter C# CST -> [`UastArena`] converter.
//!
//! Tree-sitter lives exclusively inside this module; the CST is dropped immediately before
//! returning `(UastArena, NodeId)`.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, extract_uast_modifiers, first_child_of_kind_id, node_text, node_text_trimmed,
    parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, IdentifierRole,
    LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::kinds;

static CSHARP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_c_sharp::LANGUAGE.into());

ce_parser_sdk::define_node_kinds! {
    struct ExtraCSharpKinds {
        array_type => "array_type",
        accessor_list => "accessor_list",
        accessor_declaration => "accessor_declaration",
        cast_expression => "cast_expression",
    }
}

fn uast_is_literal_expr(arena: &UastArena, id: NodeId) -> bool {
    let Some(node) = arena.get(id) else {
        return false;
    };
    match &node.payload {
        NodePayload::LiteralExpression { kind, .. } => *kind != LiteralSyntaxKind::Null,
        NodePayload::UnaryExpression { operand: Some(op), .. } => uast_is_literal_expr(arena, *op),
        NodePayload::SyntaxList { items, .. } => {
            let children = arena.children_of(*items);
            children.len() == 1 && uast_is_literal_expr(arena, children[0])
        }
        NodePayload::VariableDeclaration {
            initializer: Some(init),
            ..
        } => uast_is_literal_expr(arena, *init),
        _ => false,
    }
}

fn uast_is_string_literal_expr(arena: &UastArena, id: NodeId) -> bool {
    let Some(node) = arena.get(id) else {
        return false;
    };
    match &node.payload {
        NodePayload::LiteralExpression { kind, .. } => {
            matches!(kind, LiteralSyntaxKind::String | LiteralSyntaxKind::RawString)
        }
        NodePayload::SyntaxList { items, .. } => {
            let children = arena.children_of(*items);
            children.len() == 1 && uast_is_string_literal_expr(arena, children[0])
        }
        _ => false,
    }
}

fn has_accessor_list(node: Node<'_>) -> bool {
    let acc_list_id = EXTRA_CSHARP_KINDS.accessor_list;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            if cursor.node().kind_id() == acc_list_id {
                return true;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    false
}

fn has_setter_or_init_accessor(node: Node<'_>, source: &str) -> bool {
    let acc_list_id = EXTRA_CSHARP_KINDS.accessor_list;
    let acc_decl_id = EXTRA_CSHARP_KINDS.accessor_declaration;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let ch = cursor.node();
            if ch.kind_id() == acc_list_id {
                let mut ac = ch.walk();
                if ac.goto_first_child() {
                    loop {
                        let a = ac.node();
                        if a.kind_id() == acc_decl_id {
                            let mut tc = a.walk();
                            if tc.goto_first_child() {
                                loop {
                                    let t = tc.node();
                                    if !t.is_named()
                                        && matches!(node_text_trimmed(t, source), "set" | "init")
                                    {
                                        return true;
                                    }
                                    if !tc.goto_next_sibling() {
                                        break;
                                    }
                                }
                            }
                        }
                        if !ac.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    false
}

static EXTRA_CSHARP_KINDS: LazyLock<ExtraCSharpKinds> =
    LazyLock::new(|| ExtraCSharpKinds::from_language(&CSHARP_LANGUAGE));

/// Parses a C# source file into a canonical [`UastArena`].
pub(crate) fn parse_csharp_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let sanitized = sanitize_csharp_directives(source);
    let mut tree = parse_tree(&CSHARP_LANGUAGE, &sanitized, "csharp")?;
    let mut errors = ce_parser_sdk::collect_tree_syntax_errors(&tree, source);
    if !errors.is_empty()
        && has_csharp_preprocessor_directives(&sanitized)
        && let Some((better_tree, better_errors)) =
            reparse_csharp_resolving_preprocessor(&sanitized, source, errors.len())
    {
        tree = better_tree;
        errors = better_errors;
    }
    if !errors.is_empty() {
        errors = filter_csharp_pointer_deref_inc_errors(&sanitized, errors);
    }
    let mut arena = UastArena::with_capacity((source.len() / 24).max(64));
    arena.syntax_errors = errors;
    let root = convert_csharp_file_to_uast(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

/// Suppresses upstream `tree-sitter-c-sharp` false syntax errors on valid `unsafe` pointer
/// dereference-increment assignments (`*p++ = expr;` / `*p-- = expr;`) strictly when re-parsing
/// the semantically identical parenthesized form `*(p++) = expr;` clears the error on those lines.
fn filter_csharp_pointer_deref_inc_errors(
    sanitized: &str,
    errors: Vec<(u32, u32, String)>,
) -> Vec<(u32, u32, String)> {
    if !sanitized.contains("++ =") && !sanitized.contains("-- =") {
        return errors;
    }
    let err_lines: Vec<u32> = errors.iter().map(|(l, _, _)| *l).collect();
    let mut out = String::with_capacity(sanitized.len() + 32);
    let mut patched_lines: Vec<u32> = Vec::new();
    for (idx, line_str) in sanitized.split_inclusive('\n').enumerate() {
        let line_no = idx as u32 + 1;
        if err_lines.contains(&line_no)
            && let Some(patched) = parenthesize_ptr_deref_inc_line(line_str)
        {
            patched_lines.push(line_no);
            out.push_str(&patched);
        } else {
            out.push_str(line_str);
        }
    }
    if patched_lines.is_empty() {
        return errors;
    }
    let Ok(reparse) = parse_tree(&CSHARP_LANGUAGE, &out, "csharp") else {
        return errors;
    };
    if !reparse.root_node().has_error() {
        return Vec::new();
    }
    let reparsed = ce_parser_sdk::collect_tree_syntax_errors(&reparse, &out);
    errors
        .into_iter()
        .filter(|(line, _, _)| {
            !patched_lines.contains(line) || reparsed.iter().any(|(rl, _, _)| rl == line)
        })
        .collect()
}

fn parenthesize_ptr_deref_inc_line(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix('*')?;
    let ident_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if ident_len == 0 {
        return None;
    }
    let after_ident = &rest[ident_len..];
    let op = if after_ident.starts_with("++ =") {
        "++"
    } else if after_ident.starts_with("-- =") {
        "--"
    } else {
        return None;
    };
    let indent_len = line.len() - trimmed.len();
    let ident = &rest[..ident_len];
    let tail = &after_ident[2..];
    Some(format!("{}*({ident}{op}){tail}", &line[..indent_len]))
}

/// Blank-fills Roslyn-legal trailing free-text comments on `#pragma warning disable|restore` lines
/// and .NET 10 file-based app directives (`#:property`, `#:package`, `#:project`, `#:sdk`) with
/// ASCII spaces of identical byte length so `tree-sitter-c-sharp` parses cleanly while every byte
/// offset, line, and column stays 100% identical to `source`.
fn sanitize_csharp_directives(source: &str) -> std::borrow::Cow<'_, str> {
    if !source.contains("#pragma") && !source.contains("#:") {
        return std::borrow::Cow::Borrowed(source);
    }
    let bytes = source.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let mut line_start = 0usize;
    while line_start < bytes.len() {
        let mut line_end = line_start;
        while line_end < bytes.len() && bytes[line_end] != b'\n' {
            line_end += 1;
        }
        let content_end = if line_end > line_start && bytes[line_end - 1] == b'\r' {
            line_end - 1
        } else {
            line_end
        };
        let line = &bytes[line_start..content_end];
        let blank_from = if is_dotnet_file_based_directive(line) {
            Some(0)
        } else {
            find_pragma_warning_trailing_comment(line)
        };
        if let Some(rel_from) = blank_from {
            let abs_from = line_start + rel_from;
            if abs_from < content_end {
                let buf = out.get_or_insert_with(|| bytes.to_vec());
                for b in &mut buf[abs_from..content_end] {
                    *b = b' ';
                }
            }
        }
        line_start = if line_end < bytes.len() {
            line_end + 1
        } else {
            bytes.len()
        };
    }
    match out {
        Some(buf) => std::borrow::Cow::Owned(
            String::from_utf8(buf).unwrap_or_else(|_| source.to_owned()),
        ),
        None => std::borrow::Cow::Borrowed(source),
    }
}

#[inline]
fn is_dotnet_file_based_directive(line: &[u8]) -> bool {
    let mut i = 0usize;
    while i < line.len() && matches!(line[i], b' ' | b'\t') {
        i += 1;
    }
    line[i..].starts_with(b"#:")
}

#[inline]
fn has_csharp_preprocessor_directives(source: &str) -> bool {
    source.contains("#if")
        || source.contains("#else")
        || source.contains("#elif")
        || source.contains("#endif")
        || source.contains("#region")
        || source.contains("#endregion")
        || source.contains("#line")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CSharpPreprocDir {
    If { cond_is_false: bool },
    Elif,
    Else,
    Endif,
    Other,
}

fn classify_csharp_preproc_line(line: &[u8]) -> Option<CSharpPreprocDir> {
    let mut i = 0usize;
    while i < line.len() && matches!(line[i], b' ' | b'\t') {
        i += 1;
    }
    if i >= line.len() || line[i] != b'#' {
        return None;
    }
    i += 1;
    while i < line.len() && matches!(line[i], b' ' | b'\t') {
        i += 1;
    }
    let rest = &line[i..];
    let kw_end = rest
        .iter()
        .position(|b| !b.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let kw = &rest[..kw_end];
    let after = &rest[kw_end..];
    match kw {
        b"if" => {
            let cond = std::str::from_utf8(after).unwrap_or("").trim();
            let cond_tok = cond.split("//").next().unwrap_or("").trim();
            Some(CSharpPreprocDir::If {
                cond_is_false: cond_tok == "false",
            })
        }
        b"elif" => Some(CSharpPreprocDir::Elif),
        b"else" => Some(CSharpPreprocDir::Else),
        b"endif" => Some(CSharpPreprocDir::Endif),
        b"region" | b"endregion" | b"define" | b"undef" | b"line" | b"error" | b"warning"
        | b"nullable" | b"pragma" => Some(CSharpPreprocDir::Other),
        _ => None,
    }
}

/// Byte-preserving C# preprocessor branch selector: replaces inactive `#elif`/`#else` branches
/// and directive lines with ASCII spaces of identical byte length so `tree-sitter-c-sharp` can
/// parse mid-expression / mid-header `#if ... #else ... #endif` blocks without altering any byte
/// offset or line number.
fn select_csharp_preprocessor_branch(source: &str, prefer_else: bool) -> (String, bool) {
    let bytes = source.as_bytes();
    let mut line_ranges: Vec<(usize, usize, Option<CSharpPreprocDir>)> = Vec::new();
    let mut line_start = 0usize;
    let mut has_alt_branch = false;

    while line_start < bytes.len() {
        let mut line_end = line_start;
        while line_end < bytes.len() && bytes[line_end] != b'\n' {
            line_end += 1;
        }
        let content_end = if line_end > line_start && bytes[line_end - 1] == b'\r' {
            line_end - 1
        } else {
            line_end
        };
        let dir = classify_csharp_preproc_line(&bytes[line_start..content_end]);
        if matches!(dir, Some(CSharpPreprocDir::Elif | CSharpPreprocDir::Else)) {
            has_alt_branch = true;
        }
        line_ranges.push((line_start, content_end, dir));
        line_start = if line_end < bytes.len() {
            line_end + 1
        } else {
            bytes.len()
        };
    }

    // Track which `#if` lines actually have a matching `#elif`/`#else` so `prefer_else` only
    // flips conditional blocks that have an alternate branch.
    let mut if_has_alt: Vec<bool> = vec![false; line_ranges.len()];
    let mut if_stack: Vec<usize> = Vec::new();
    for (idx, &(_, _, dir)) in line_ranges.iter().enumerate() {
        match dir {
            Some(CSharpPreprocDir::If { .. }) => if_stack.push(idx),
            Some(CSharpPreprocDir::Elif | CSharpPreprocDir::Else) => {
                if let Some(&top) = if_stack.last() {
                    if_has_alt[top] = true;
                }
            }
            Some(CSharpPreprocDir::Endif) => {
                if_stack.pop();
            }
            _ => {}
        }
    }

    struct Frame {
        parent_active: bool,
        active: bool,
        any_taken: bool,
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut buf = bytes.to_vec();

    for (idx, &(ls, ce, dir)) in line_ranges.iter().enumerate() {
        let cur_active = stack.last().is_none_or(|f| f.active);
        match dir {
            Some(CSharpPreprocDir::If { cond_is_false }) => {
                let take_first = !cond_is_false && !(prefer_else && if_has_alt[idx]);
                let active = cur_active && take_first;
                stack.push(Frame {
                    parent_active: cur_active,
                    active,
                    any_taken: take_first,
                });
                buf[ls..ce].fill(b' ');
            }
            Some(CSharpPreprocDir::Elif) => {
                if let Some(top) = stack.last_mut() {
                    let take = !top.any_taken;
                    top.active = top.parent_active && take;
                    top.any_taken |= take;
                }
                buf[ls..ce].fill(b' ');
            }
            Some(CSharpPreprocDir::Else) => {
                if let Some(top) = stack.last_mut() {
                    let take = !top.any_taken;
                    top.active = top.parent_active && take;
                    top.any_taken = true;
                }
                buf[ls..ce].fill(b' ');
            }
            Some(CSharpPreprocDir::Endif) => {
                stack.pop();
                buf[ls..ce].fill(b' ');
            }
            Some(CSharpPreprocDir::Other) => {
                buf[ls..ce].fill(b' ');
            }
            None => {
                if !cur_active {
                    buf[ls..ce].fill(b' ');
                }
            }
        }
    }

    let text = String::from_utf8(buf).unwrap_or_else(|_| source.to_owned());
    (text, has_alt_branch)
}

type SyntaxErrorList = Vec<(u32, u32, String)>;

fn reparse_csharp_resolving_preprocessor(
    sanitized: &str,
    original_source: &str,
    orig_error_count: usize,
) -> Option<(tree_sitter::Tree, SyntaxErrorList)> {
    let (primary_src, has_alt) = select_csharp_preprocessor_branch(sanitized, false);
    let primary_tree = parse_tree(&CSHARP_LANGUAGE, &primary_src, "csharp").ok()?;
    let primary_errs = ce_parser_sdk::collect_tree_syntax_errors(&primary_tree, original_source);

    let mut best: Option<(tree_sitter::Tree, SyntaxErrorList)> =
        if primary_errs.len() < orig_error_count {
            Some((primary_tree, primary_errs))
        } else {
            None
        };

    if best.as_ref().is_none_or(|(_, e)| !e.is_empty()) && has_alt {
        let (alt_src, _) = select_csharp_preprocessor_branch(sanitized, true);
        if let Ok(alt_tree) = parse_tree(&CSHARP_LANGUAGE, &alt_src, "csharp") {
            let alt_errs = ce_parser_sdk::collect_tree_syntax_errors(&alt_tree, original_source);
            let best_len = best
                .as_ref()
                .map_or(orig_error_count, |(_, e)| e.len());
            if alt_errs.len() < best_len {
                best = Some((alt_tree, alt_errs));
            }
        }
    }

    best
}

fn find_pragma_warning_trailing_comment(line: &[u8]) -> Option<usize> {
    let mut i = 0usize;
    let skip_ws = |idx: &mut usize| {
        while *idx < line.len() && matches!(line[*idx], b' ' | b'\t') {
            *idx += 1;
        }
    };
    skip_ws(&mut i);
    if !line[i..].starts_with(b"#") {
        return None;
    }
    i += 1;
    skip_ws(&mut i);
    if !line[i..].starts_with(b"pragma") {
        return None;
    }
    i += 6;
    if i >= line.len() || !matches!(line[i], b' ' | b'\t') {
        return None;
    }
    skip_ws(&mut i);
    if !line[i..].starts_with(b"warning") {
        return None;
    }
    i += 7;
    if i >= line.len() || !matches!(line[i], b' ' | b'\t') {
        return None;
    }
    skip_ws(&mut i);
    if line[i..].starts_with(b"disable") || line[i..].starts_with(b"restore") {
        i += 7;
    } else {
        return None;
    }
    if i >= line.len() || !matches!(line[i], b' ' | b'\t') {
        return None;
    }

    // Consume valid comma-separated warning IDs (e.g. `618`, `CS0618, CA1000`).
    let mut expect_id = true;
    loop {
        skip_ws(&mut i);
        if i >= line.len() || line[i..].starts_with(b"//") || line[i..].starts_with(b"/*") {
            return None;
        }
        if !expect_id {
            if line[i] == b',' {
                i += 1;
                expect_id = true;
                continue;
            }
            // Any non-comma, non-comment token after a warning ID is trailing prose comment.
            return Some(i);
        }
        let id_start = i;
        while i < line.len() && (line[i].is_ascii_alphanumeric() || line[i] == b'_') {
            i += 1;
        }
        if i == id_start {
            return Some(id_start);
        }
        expect_id = false;
    }
}

fn convert_csharp_file_to_uast(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                kids.push(convert_file_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let children = arena.push_children(&kids);
    let doc_id = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc_id);
    arena.root = Some(doc_id);
    doc_id
}

fn extract_csharp_modifiers(node: Node<'_>, source: &str) -> SyntaxModifiers {
    let k = kinds();
    let mut mods = SyntaxModifiers::NONE;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.modifier {
                match node_text_trimmed(c, source) {
                    "public" => mods.insert(SyntaxModifiers::PUBLIC),
                    "private" => mods.insert(SyntaxModifiers::PRIVATE),
                    "protected" => mods.insert(SyntaxModifiers::PROTECTED),
                    "internal" => mods.insert(SyntaxModifiers::INTERNAL),
                    "static" => mods.insert(SyntaxModifiers::STATIC),
                    "abstract" => mods.insert(SyntaxModifiers::ABSTRACT),
                    "virtual" => mods.insert(SyntaxModifiers::VIRTUAL),
                    "override" => mods.insert(SyntaxModifiers::OVERRIDE),
                    "sealed" => mods.insert(SyntaxModifiers::SEALED),
                    "readonly" => mods.insert(SyntaxModifiers::READONLY),
                    "const" => mods.insert(SyntaxModifiers::CONST),
                    "async" => mods.insert(SyntaxModifiers::ASYNC),
                    "unsafe" => mods.insert(SyntaxModifiers::UNSAFE),
                    "extern" => mods.insert(SyntaxModifiers::EXTERN),
                    "partial" => mods.insert(SyntaxModifiers::PARTIAL),
                    _ => {}
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    mods
}

fn alloc_type_ref(arena: &mut UastArena, node: Node<'_>) -> NodeId {
    arena.alloc(
        ts_node_span(node),
        NodePayload::TypeReference {
            kind: TypeRefKind::Named,
            name: ts_node_slice(node),
            type_args: NodeRange::EMPTY,
        },
    )
}

fn lower_attribute_list(
    arena: &mut UastArena,
    attr_list: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = attr_list.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                out.push(convert_file_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn is_csharp_interface_name(raw: &str) -> bool {
    let before = raw.split('<').next().unwrap_or(raw).trim();
    let simple = before.rsplit(['.', ':']).next().unwrap_or(before).trim();
    let b = simple.as_bytes();
    b.len() >= 2 && b[0] == b'I' && b[1].is_ascii_uppercase()
}

fn lower_base_list(
    arena: &mut UastArena,
    base_list: Node<'_>,
    source: &str,
    owner_is_interface: bool,
    out_bases: &mut Vec<NodeId>,
    out_extra_members: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = base_list.walk();
    if !cursor.goto_first_child() {
        return;
    }
    let mut base_idx = 0usize;
    loop {
        let c = cursor.node();
        if c.is_named() && c.kind_id() != k.comment {
            let mut type_node = c;
            if let Some(t) = c.child_by_field_name("type") {
                type_node = t;
                let mut pc = c.walk();
                if pc.goto_first_child() {
                    loop {
                        let sub = pc.node();
                        if sub.is_named() && sub.id() != t.id() && sub.kind_id() != k.comment {
                            out_extra_members.push(convert_file_node(arena, sub, source));
                        }
                        if !pc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            let is_interface = !owner_is_interface
                && (base_idx > 0 || is_csharp_interface_name(node_text_trimmed(type_node, source)));
            base_idx += 1;
            let tr = alloc_type_ref(arena, type_node);
            out_bases.push(arena.alloc(
                ts_node_span(c),
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface,
                },
            ));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_argument_node(arena: &mut UastArena, arg: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(arg);
    let name_node = arg.child_by_field_name("name");
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_id = name_node.map(|n| n.id());

    let mut expr_kids = Vec::new();
    let mut cursor = arg.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment && Some(c.id()) != name_id {
                expr_kids.push(convert_file_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let expression = if expr_kids.len() == 1 {
        Some(expr_kids[0])
    } else if !expr_kids.is_empty() {
        let items = arena.push_children(&expr_kids);
        Some(arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        ))
    } else {
        None
    };

    arena.alloc(span, NodePayload::Argument { name, expression })
}

fn lower_argument_list(
    arena: &mut UastArena,
    arg_list: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = arg_list.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() && c.kind_id() != k.comment {
            if c.kind_id() == k.argument || c.kind_id() == k.attribute_argument {
                out.push(lower_argument_node(arena, c, source));
            } else {
                out.push(convert_file_node(arena, c, source));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_primary_ctor_params_as_members(
    arena: &mut UastArena,
    param_list: Node<'_>,
    source: &str,
    is_record: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = param_list.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() && c.kind_id() == k.parameter {
            let pspan = ts_node_span(c);
            let name_node = c
                .child_by_field_name("name")
                .or_else(|| first_child_of_kind_id(c, k.identifier));
            let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
            if !name.is_empty() {
                let type_ref = c
                    .child_by_field_name("type")
                    .map(|t| alloc_type_ref(arena, t));
                let mut ann_ids = Vec::new();
                let mut pc = c.walk();
                if pc.goto_first_child() {
                    loop {
                        let ch = pc.node();
                        if ch.kind_id() == k.attribute_list {
                            lower_attribute_list(arena, ch, source, &mut ann_ids);
                        }
                        if !pc.goto_next_sibling() {
                            break;
                        }
                    }
                }
                let annotations = arena.push_children(&ann_ids);
                let (mkind, mods) = if is_record {
                    (MemberSyntaxKind::Property, SyntaxModifiers::PUBLIC)
                } else {
                    (MemberSyntaxKind::Field, SyntaxModifiers::PRIVATE)
                };
                out.push(arena.alloc(
                    pspan,
                    NodePayload::MemberDeclaration {
                        kind: mkind,
                        name,
                        modifiers: mods,
                        type_ref,
                        initializer: None,
                        annotations,
                    },
                ));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_parameter_list(
    arena: &mut UastArena,
    param_list: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let mut cursor = param_list.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() && c.kind_id() != k.comment {
            out.push(convert_file_node(arena, c, source));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn convert_file_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.global_statement {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    kids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::TopLevelStatement,
                items,
            },
        );
    }

    if nid == k.namespace_declaration || nid == k.file_scoped_namespace_declaration {
        let name_node = node.child_by_field_name("name");
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let name_id = name_node.map(|n| n.id());
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment && Some(c.id()) != name_id {
                    kids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: extract_uast_modifiers(node, source),
                is_file_scoped: nid == k.file_scoped_namespace_declaration,
                children,
            },
        );
    }

    if nid == k.using_directive {
        let alias_node = node.child_by_field_name("name");
        let alias = alias_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let alias_id = alias_node.map(|n| n.id());
        let mut target = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if Some(c.id()) != alias_id
                    && (cid == k.qualified_name
                        || cid == k.generic_name
                        || cid == k.identifier
                        || cid == k.alias_qualified_name)
                {
                    target = ts_node_slice(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        if target.is_empty() {
            target = alias;
        }
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: target,
                alias: if alias_node.is_some() && target != alias {
                    alias
                } else {
                    SourceSlice::EMPTY
                },
                modifiers: extract_uast_modifiers(node, source),
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.class_declaration
        || nid == k.interface_declaration
        || nid == k.struct_declaration
        || nid == k.record_declaration
        || nid == k.enum_declaration
        || nid == k.delegate_declaration
    {
        let kind = if nid == k.interface_declaration {
            TypeSyntaxKind::Interface
        } else if nid == k.struct_declaration {
            TypeSyntaxKind::Struct
        } else if nid == k.record_declaration {
            TypeSyntaxKind::Record
        } else if nid == k.enum_declaration {
            TypeSyntaxKind::Enum
        } else if nid == k.delegate_declaration {
            TypeSyntaxKind::TypeAlias
        } else {
            TypeSyntaxKind::Class
        };
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let name_id = name_node.map(|n| n.id());
        let modifiers = extract_csharp_modifiers(node, source);

        let mut ann_ids = Vec::new();
        let mut base_ids = Vec::new();
        let mut member_ids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named() && cid != k.modifier && cid != k.comment && Some(c.id()) != name_id
                {
                    if cid == k.attribute_list {
                        lower_attribute_list(arena, c, source, &mut ann_ids);
                    } else if cid == k.base_list {
                        lower_base_list(
                            arena,
                            c,
                            source,
                            nid == k.interface_declaration,
                            &mut base_ids,
                            &mut member_ids,
                        );
                    } else if cid == k.parameter_list
                        && (nid == k.record_declaration
                            || nid == k.class_declaration
                            || nid == k.struct_declaration)
                    {
                        lower_primary_ctor_params_as_members(
                            arena,
                            c,
                            source,
                            nid == k.record_declaration,
                            &mut member_ids,
                        );
                    } else {
                        member_ids.push(convert_file_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let annotations = arena.push_children(&ann_ids);
        let base_types = arena.push_children(&base_ids);
        let members = arena.push_children(&member_ids);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind,
                name,
                modifiers,
                annotations,
                base_types,
                members,
            },
        );
    }

    if nid == k.method_declaration
        || nid == k.local_function_statement
        || nid == k.constructor_declaration
        || nid == k.destructor_declaration
        || nid == k.accessor_declaration
        || nid == k.operator_declaration
        || nid == k.conversion_operator_declaration
    {
        let kind = if nid == k.local_function_statement {
            FunctionSyntaxKind::Function
        } else if nid == k.constructor_declaration {
            FunctionSyntaxKind::Constructor
        } else if nid == k.destructor_declaration {
            FunctionSyntaxKind::Destructor
        } else if nid == k.accessor_declaration {
            FunctionSyntaxKind::Accessor
        } else if nid == k.operator_declaration || nid == k.conversion_operator_declaration {
            FunctionSyntaxKind::Operator
        } else {
            FunctionSyntaxKind::Method
        };
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let name_id = name_node.map(|n| n.id());
        let ret_node = node
            .child_by_field_name("returns")
            .or_else(|| node.child_by_field_name("type"));
        let ret_id = ret_node.map(|n| n.id());
        let return_type = ret_node.map(|n| alloc_type_ref(arena, n));
        let modifiers = extract_csharp_modifiers(node, source);

        let mut ann_ids = Vec::new();
        let mut param_ids = Vec::new();
        let mut body_kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named()
                    && cid != k.modifier
                    && cid != k.comment
                    && Some(c.id()) != name_id
                    && Some(c.id()) != ret_id
                {
                    if cid == k.attribute_list {
                        lower_attribute_list(arena, c, source, &mut ann_ids);
                    } else if cid == k.parameter_list {
                        lower_parameter_list(arena, c, source, &mut param_ids);
                    } else {
                        body_kids.push(convert_file_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let annotations = arena.push_children(&ann_ids);
        let parameters = arena.push_children(&param_ids);
        let body = if body_kids.len() == 1 {
            Some(body_kids[0])
        } else if !body_kids.is_empty() {
            let items = arena.push_children(&body_kids);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        } else {
            None
        };
        return arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind,
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers,
                annotations,
                parameters,
                return_type,
                body,
            },
        );
    }

    if nid == k.field_declaration
        || nid == k.property_declaration
        || nid == k.indexer_declaration
        || nid == k.event_declaration
        || nid == k.event_field_declaration
        || nid == k.enum_member_declaration
    {
        let kind = if nid == k.property_declaration || nid == k.indexer_declaration {
            MemberSyntaxKind::Property
        } else if nid == k.event_declaration || nid == k.event_field_declaration {
            MemberSyntaxKind::Event
        } else if nid == k.enum_member_declaration {
            MemberSyntaxKind::EnumMember
        } else {
            MemberSyntaxKind::Field
        };
        let name = if nid == k.indexer_declaration {
            let mut this_slice = SourceSlice::EMPTY;
            let mut c = node.walk();
            if c.goto_first_child() {
                loop {
                    let ch = c.node();
                    if !ch.is_named() && node_text_trimmed(ch, source) == "this" {
                        this_slice = ts_node_slice(ch);
                        break;
                    }
                    if !c.goto_next_sibling() {
                        break;
                    }
                }
            }
            this_slice
        } else {
            node.child_by_field_name("name")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY)
        };
        let mut modifiers = extract_csharp_modifiers(node, source);
        let direct_type = node.child_by_field_name("type");
        let direct_type_id = direct_type.map(|n| n.id());
        let var_decl_type = if direct_type.is_none() {
            first_child_of_kind_id(node, k.variable_declaration)
                .and_then(|vd| vd.child_by_field_name("type"))
        } else {
            None
        };
        let type_node = direct_type.or(var_decl_type);
        let type_ref = type_node.map(|t| alloc_type_ref(arena, t));

        let mut ann_ids = Vec::new();
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named()
                    && cid != k.modifier
                    && cid != k.comment
                    && Some(c.id()) != direct_type_id
                {
                    if cid == k.attribute_list {
                        lower_attribute_list(arena, c, source, &mut ann_ids);
                    } else {
                        kids.push(convert_file_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let annotations = arena.push_children(&ann_ids);
        let init = if kids.len() == 1 {
            Some(kids[0])
        } else if !kids.is_empty() {
            let items = arena.push_children(&kids);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        } else {
            None
        };
        if nid == k.field_declaration
            && modifiers.contains(SyntaxModifiers::STATIC)
            && modifiers.contains(SyntaxModifiers::READONLY)
            && init.is_some_and(|id| uast_is_literal_expr(arena, id))
        {
            modifiers.insert(SyntaxModifiers::CONST);
        } else if nid == k.property_declaration {
            let is_string_ty = direct_type.is_some_and(|t| {
                matches!(
                    node_text_trimmed(t, source),
                    "string" | "String" | "System.String"
                )
            });
            let is_overridable = modifiers.contains(SyntaxModifiers::VIRTUAL)
                || modifiers.contains(SyntaxModifiers::ABSTRACT);
            let is_expr_bodied_or_static_get =
                !has_accessor_list(node) || modifiers.contains(SyntaxModifiers::STATIC);
            if is_string_ty
                && !is_overridable
                && is_expr_bodied_or_static_get
                && !has_setter_or_init_accessor(node, source)
                && kids.iter().any(|&kid| uast_is_string_literal_expr(arena, kid))
            {
                modifiers.insert(SyntaxModifiers::CONST);
            }
        }
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers,
                type_ref,
                initializer: init,
                annotations,
            },
        );
    }

    if nid == k.parameter {
        let name_node = node.child_by_field_name("name");
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let name_id = name_node.map(|n| n.id());
        let type_node = node.child_by_field_name("type");
        let type_id = type_node.map(|n| n.id());
        let type_ref = type_node.map(|t| alloc_type_ref(arena, t));

        let mut ann_ids = Vec::new();
        let mut default_val = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.attribute_list {
                    lower_attribute_list(arena, c, source, &mut ann_ids);
                } else if cid != k.modifier
                    && cid != k.comment
                    && Some(c.id()) != name_id
                    && Some(c.id()) != type_id
                    && c.is_named()
                {
                    default_val = Some(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let annotations = arena.push_children(&ann_ids);
        return arena.alloc(
            span,
            NodePayload::ParameterDeclaration {
                name,
                modifiers: SyntaxModifiers::NONE,
                passing_mode: ParameterPassingMode::Value,
                type_ref,
                default_value: default_val,
                pattern: None,
                annotations,
            },
        );
    }

    if nid == k.attribute {
        let name = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut args = Vec::new();
        if let Some(arg_list) = first_child_of_kind_id(node, k.attribute_argument_list) {
            lower_argument_list(arena, arg_list, source, &mut args);
        }
        let arguments = arena.push_children(&args);
        return arena.alloc(span, NodePayload::Annotation { name, arguments });
    }

    if nid == k.block || nid == k.switch_body {
        let mut stmts = Vec::new();
        let mut has_comment = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.comment {
                    has_comment = true;
                } else if c.is_named() {
                    stmts.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let statements = arena.push_children(&stmts);
        return arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements,
                has_comment,
            },
        );
    }

    if nid == k.switch_section || nid == k.switch_expression_arm {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    kids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::SwitchArms,
                items,
            },
        );
    }

    if nid == k.lambda_expression {
        let mut is_async = false;
        let mut param_ids = Vec::new();
        let mut body = None;
        let body_id = node.child_by_field_name("body").map(|b| b.id());
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if Some(c.id()) == body_id {
                    body = Some(convert_file_node(arena, c, source));
                } else if c.kind_id() == k.modifier || !c.is_named() {
                    if node_text_trimmed(c, source) == "async" {
                        is_async = true;
                    }
                } else if c.is_named() && c.kind_id() != k.comment {
                    if c.kind_id() == k.parameter_list {
                        lower_parameter_list(arena, c, source, &mut param_ids);
                    } else {
                        param_ids.push(convert_file_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let parameters = arena.push_children(&param_ids);
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async,
                parameters,
                body,
            },
        );
    }

    if nid == k.return_statement || nid == k.yield_statement {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    kids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let val = if kids.len() == 1 {
            Some(kids[0])
        } else if !kids.is_empty() {
            let items = arena.push_children(&kids);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        } else {
            None
        };
        return arena.alloc(span, NodePayload::ReturnStatement { expression: val });
    }

    if nid == k.if_statement {
        let cond_node = node.child_by_field_name("condition");
        let body_node = node
            .child_by_field_name("consequence")
            .or_else(|| first_child_of_kind_id(node, k.block));
        let alt_node = node.child_by_field_name("alternative");
        let cond_id = cond_node.map(|n| n.id());
        let body_id = body_node.map(|n| n.id());
        let alt_id = alt_node.map(|n| n.id());

        let condition = cond_node.map(|c| convert_file_node(arena, c, source));
        let body = body_node.map(|b| convert_file_node(arena, b, source));
        let else_branch = alt_node.map(|e| convert_file_node(arena, e, source));
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named()
                    && c.kind_id() != k.comment
                    && Some(c.id()) != cond_id
                    && Some(c.id()) != body_id
                    && Some(c.id()) != alt_id
                {
                    extra.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition,
                body,
                else_branch,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == EXTRA_CSHARP_KINDS.cast_expression {
        let target_type = node
            .child_by_field_name("type")
            .map(|t| alloc_type_ref(arena, t));
        let expression = node
            .child_by_field_name("value")
            .map(|v| convert_file_node(arena, v, source));
        return arena.alloc(
            span,
            NodePayload::TypeCastExpression {
                target_type,
                expression,
            },
        );
    }

    if nid == k.foreach_statement {
        let type_node = node.child_by_field_name("type");
        let left_node = node.child_by_field_name("left");
        let right_node = node.child_by_field_name("right");
        let body_node = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block));
        let body = body_node.map(|b| convert_file_node(arena, b, source));
        let mut extra = Vec::new();
        if let Some(ln) = left_node
            && ln.kind_id() == k.identifier
        {
            let type_ref = type_node.and_then(|tn| {
                let txt = node_text_trimmed(tn, source);
                (!txt.is_empty() && txt != "var").then(|| alloc_type_ref(arena, tn))
            });
            let initializer = right_node.map(|rn| {
                let obj_id = convert_file_node(arena, rn, source);
                arena.alloc(
                    ts_node_span(rn),
                    NodePayload::IndexExpression {
                        object: Some(obj_id),
                        index: None,
                    },
                )
            });
            extra.push(arena.alloc(
                ts_node_span(ln),
                NodePayload::VariableDeclaration {
                    name: ts_node_slice(ln),
                    modifiers: SyntaxModifiers::NONE,
                    is_global: false,
                    type_ref,
                    initializer,
                },
            ));
        } else if let Some(rn) = right_node {
            extra.push(convert_file_node(arena, rn, source));
        }
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
                is_async: false,
                condition: None,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.for_statement
        || nid == k.while_statement
        || nid == k.do_statement
    {
        let cond_node = node.child_by_field_name("condition");
        let body_node = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block));
        let cond_id = cond_node.map(|n| n.id());
        let body_id = body_node.map(|n| n.id());

        let condition = cond_node.map(|c| convert_file_node(arena, c, source));
        let body = body_node.map(|b| convert_file_node(arena, b, source));
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named()
                    && c.kind_id() != k.comment
                    && Some(c.id()) != cond_id
                    && Some(c.id()) != body_id
                {
                    extra.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
                is_async: false,
                condition,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.try_statement {
        let body_node = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block));
        let body_id = body_node.map(|n| n.id());
        let body = body_node.map(|b| convert_file_node(arena, b, source));
        let mut catches_vec = Vec::new();
        let mut finally_block = None;
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named() && cid != k.comment && Some(c.id()) != body_id {
                    if cid == k.catch_clause {
                        catches_vec.push(convert_file_node(arena, c, source));
                    } else if cid == k.finally_clause {
                        let clause_span = ts_node_span(c);
                        if let Some(b) = first_child_of_kind_id(c, k.block) {
                            let inner = convert_file_node(arena, b, source);
                            arena.nodes[inner.index()].span = clause_span;
                            finally_block = Some(inner);
                        } else {
                            finally_block = Some(convert_file_node(arena, c, source));
                        }
                    } else {
                        extra.push(convert_file_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let catches = arena.push_children(&catches_vec);
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Try,
                is_async: false,
                condition: None,
                body,
                else_branch: None,
                catches,
                finally_block,
                children,
            },
        );
    }

    if nid == k.switch_statement || nid == k.switch_expression {
        let body_node = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.switch_body));
        let body_id = body_node.map(|n| n.id());
        let cond_node = node.child_by_field_name("value");
        let cond_id = cond_node.map(|n| n.id());
        let condition = cond_node.map(|c| convert_file_node(arena, c, source));
        let body = body_node.map(|b| convert_file_node(arena, b, source));
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named()
                    && c.kind_id() != k.comment
                    && Some(c.id()) != body_id
                    && Some(c.id()) != cond_id
                {
                    extra.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&extra);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Switch,
                is_async: false,
                condition,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.using_statement
        || nid == k.lock_statement
        || nid == k.throw_statement
        || nid == k.throw_expression
        || nid == k.break_statement
        || nid == k.continue_statement
        || nid == k.goto_statement
        || nid == k.empty_statement
        || nid == k.expression_statement
    {
        let cf_kind = if nid == k.using_statement {
            ControlFlowKind::Using
        } else if nid == k.lock_statement {
            ControlFlowKind::Lock
        } else if nid == k.throw_statement || nid == k.throw_expression {
            ControlFlowKind::Throw
        } else if nid == k.break_statement
            || nid == k.continue_statement
            || nid == k.goto_statement
        {
            ControlFlowKind::Branch
        } else if nid == k.empty_statement {
            ControlFlowKind::NoOp
        } else {
            ControlFlowKind::Expression
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    kids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: cf_kind,
                is_async: false,
                condition: None,
                body: None,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if nid == k.catch_clause {
        let mut exception_type = SourceSlice::EMPTY;
        let mut binding = SourceSlice::EMPTY;
        let decl_node = first_child_of_kind_id(node, k.catch_declaration);
        let decl_id = decl_node.map(|n| n.id());
        if let Some(decl) = decl_node {
            if let Some(t) = decl.child_by_field_name("type") {
                exception_type = ts_node_slice(t);
            }
            if let Some(b) = decl.child_by_field_name("name") {
                binding = ts_node_slice(b);
            }
        }
        let body_node = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block));
        let body_id = body_node.map(|n| n.id());
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named()
                    && c.kind_id() != k.comment
                    && Some(c.id()) != decl_id
                    && Some(c.id()) != body_id
                {
                    extra.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let lowered_body = body_node.map(|b| convert_file_node(arena, b, source));
        let body = if extra.is_empty() {
            lowered_body
        } else {
            if let Some(b) = lowered_body {
                extra.push(b);
            }
            let items = arena.push_children(&extra);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding,
                body,
            },
        );
    }

    if nid == k.invocation_expression
        || nid == k.object_creation_expression
        || nid == k.implicit_object_creation_expression
    {
        let call_kind = if nid == k.object_creation_expression
            || nid == k.implicit_object_creation_expression
        {
            CallSyntaxKind::Constructor
        } else {
            CallSyntaxKind::Method
        };
        let (receiver, method, callee_node) = if nid == k.invocation_expression {
            let fn_opt = node.child_by_field_name("function");
            if let Some(func) = fn_opt {
                if func.kind_id() == k.member_access_expression || func.kind_id() == k.qualified_name
                {
                    let recv = func
                        .child_by_field_name("expression")
                        .or_else(|| func.child_by_field_name("qualifier"))
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    let meth = func
                        .child_by_field_name("name")
                        .map(|n| {
                            let raw = node_text(n, source);
                            if let Some(lt) = raw.find('<')
                                && lt > 0
                            {
                                SourceSlice::new(n.start_byte(), n.start_byte() + lt)
                            } else {
                                ts_node_slice(n)
                            }
                        })
                        .unwrap_or(SourceSlice::EMPTY);
                    (recv, meth, Some(func))
                } else {
                    let meth = {
                        let raw = node_text(func, source);
                        if func.kind_id() == k.generic_name
                            && let Some(lt) = raw.find('<')
                            && lt > 0
                        {
                            SourceSlice::new(func.start_byte(), func.start_byte() + lt)
                        } else {
                            ts_node_slice(func)
                        }
                    };
                    (SourceSlice::EMPTY, meth, Some(func))
                }
            } else {
                (SourceSlice::EMPTY, SourceSlice::EMPTY, None)
            }
        } else {
            let ty_opt = node.child_by_field_name("type");
            let (recv, meth) = ty_opt
                .map(|t| {
                    if t.kind_id() == k.qualified_name {
                        let recv = t
                            .child_by_field_name("qualifier")
                            .map(ts_node_slice)
                            .unwrap_or(SourceSlice::EMPTY);
                        let meth = t
                            .child_by_field_name("name")
                            .map(|n| {
                                let raw = node_text(n, source);
                                if let Some(lt) = raw.find('<')
                                    && lt > 0
                                {
                                    SourceSlice::new(n.start_byte(), n.start_byte() + lt)
                                } else {
                                    ts_node_slice(n)
                                }
                            })
                            .unwrap_or_else(|| ts_node_slice(t));
                        (recv, meth)
                    } else {
                        let raw = node_text(t, source);
                        let meth = if let Some(lt) = raw.find('<')
                            && lt > 0
                        {
                            SourceSlice::new(t.start_byte(), t.start_byte() + lt)
                        } else {
                            ts_node_slice(t)
                        };
                        (SourceSlice::EMPTY, meth)
                    }
                })
                .unwrap_or((SourceSlice::EMPTY, SourceSlice::EMPTY));
            (recv, meth, ty_opt)
        };

        let callee_ts_id = callee_node.map(|n| n.id());
        let callee = callee_node.map(|c| convert_file_node(arena, c, source));
        let mut arg_ids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment && Some(c.id()) != callee_ts_id {
                    if c.kind_id() == k.argument_list {
                        lower_argument_list(arena, c, source, &mut arg_ids);
                    } else {
                        arg_ids.push(convert_file_node(arena, c, source));
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let arguments = arena.push_children(&arg_ids);
        return arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: call_kind,
                semantics: CallValueSemantics::None,
                callee,
                receiver,
                method,
                arguments,
            },
        );
    }

    if nid == k.assignment_expression {
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_file_node(arena, c, source));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_file_node(arena, c, source));
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.binary_expression {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_file_node(arena, c, source));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_file_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            },
        );
    }

    if nid == k.conditional_expression {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_file_node(arena, c, source));
        let consequence = node
            .child_by_field_name("consequence")
            .map(|c| convert_file_node(arena, c, source));
        let alternative = node
            .child_by_field_name("alternative")
            .map(|c| convert_file_node(arena, c, source));
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition,
                consequence,
                alternative,
            },
        );
    }

    if nid == k.await_expression {
        let mut operand = None;
        let mut op_slice = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment && operand.is_none() {
                    operand = Some(convert_file_node(arena, c, source));
                } else if !c.is_named() && c.kind_id() == k.await_kw {
                    op_slice = ts_node_slice(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op_slice,
                operand,
            },
        );
    }

    if nid == k.member_access_expression {
        let obj_node = node.child_by_field_name("expression");
        let member = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let object = obj_node.map(|o| convert_file_node(arena, o, source));
        return arena.alloc(
            span,
            NodePayload::MemberAccessExpression { object, member },
        );
    }

    if nid == k.identifier {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    if nid == k.interpolated_string_expression {
        let mut parts_vec = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named() {
                    if cid != k.comment
                        && cid != k.interpolation_start
                        && cid != k.interpolation_quote
                    {
                        parts_vec.push(convert_file_node(arena, c, source));
                    }
                } else if matches!(node_text(c, source), "{{" | "}}") {
                    parts_vec.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::LiteralExpression {
                            kind: LiteralSyntaxKind::String,
                            value: SourceSlice::new(c.start_byte(), c.start_byte() + 1),
                        },
                    ));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let parts = arena.push_children(&parts_vec);
        return arena.alloc(span, NodePayload::InterpolatedStringExpression { parts });
    }

    if nid == k.interpolation {
        let mut expr_kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named()
                    && cid != k.comment
                    && cid != k.interpolation_brace
                    && cid != k.interpolation_alignment_clause
                    && cid != k.interpolation_format_clause
                {
                    expr_kids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&expr_kids);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        );
    }

    if nid == k.string_literal
        || nid == k.string_content
        || nid == k.escape_sequence
        || nid == k.verbatim_string_literal
        || nid == k.raw_string_literal
        || nid == k.character_literal
        || nid == k.integer_literal
        || nid == k.real_literal
        || nid == k.boolean_literal
        || nid == k.null_literal
    {
        let lit_kind = if nid == k.verbatim_string_literal || nid == k.raw_string_literal {
            LiteralSyntaxKind::RawString
        } else if nid == k.character_literal {
            LiteralSyntaxKind::Char
        } else if nid == k.integer_literal {
            LiteralSyntaxKind::Integer
        } else if nid == k.real_literal {
            LiteralSyntaxKind::Float
        } else if nid == k.boolean_literal {
            LiteralSyntaxKind::Boolean
        } else if nid == k.null_literal {
            LiteralSyntaxKind::Null
        } else {
            LiteralSyntaxKind::String
        };
        let value = if nid == k.escape_sequence && matches!(node_text(node, source), "{{" | "}}") {
            SourceSlice::new(node.start_byte(), node.start_byte() + 1)
        } else {
            ts_node_slice(node)
        };
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: lit_kind,
                value,
            },
        );
    }

    if nid == EXTRA_CSHARP_KINDS.array_type {
        return arena.alloc(
            span,
            NodePayload::TypeReference {
                kind: TypeRefKind::Array,
                name: ts_node_slice(node),
                type_args: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.variable_declarator {
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let name_id = name_node.map(|n| n.id());

        let mut var_mods = SyntaxModifiers::NONE;
        let mut type_ref = None;
        if let Some(var_decl) = node.parent() {
            if let Some(ty_node) = var_decl.child_by_field_name("type") {
                type_ref = Some(alloc_type_ref(arena, ty_node));
            }
            if let Some(enclosing) = var_decl.parent() {
                let parent_mods = extract_csharp_modifiers(enclosing, source);
                if parent_mods.contains(SyntaxModifiers::CONST)
                    || parent_mods.contains(SyntaxModifiers::READONLY)
                {
                    if parent_mods.contains(SyntaxModifiers::CONST) {
                        var_mods.insert(SyntaxModifiers::CONST);
                    }
                    if parent_mods.contains(SyntaxModifiers::READONLY) {
                        var_mods.insert(SyntaxModifiers::READONLY);
                    }
                    if parent_mods.contains(SyntaxModifiers::STATIC) {
                        var_mods.insert(SyntaxModifiers::STATIC);
                    }
                }
            }
        }

        // Promote `Func<T> f = (...) => ...;` to FunctionDeclaration matching ce1.
        let name_str = name.as_trimmed(source);
        if !name_str.is_empty()
            && !name_str.starts_with('{')
            && !name_str.starts_with('[')
            && let Some(lam) = node
                .child_by_field_name("value")
                .filter(|n| n.kind_id() == k.lambda_expression)
                .or_else(|| first_child_of_kind_id(node, k.lambda_expression))
        {
            let mut is_async = false;
            let mut param_ids = Vec::new();
            let mut body = None;
            let body_id = lam.child_by_field_name("body").map(|b| b.id());
            let mut cursor = lam.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if Some(c.id()) == body_id {
                        body = Some(convert_file_node(arena, c, source));
                    } else if c.kind_id() == k.modifier || !c.is_named() {
                        if node_text_trimmed(c, source) == "async" {
                            is_async = true;
                        }
                    } else if c.is_named() && c.kind_id() != k.comment {
                        if c.kind_id() == k.parameter_list {
                            lower_parameter_list(arena, c, source, &mut param_ids);
                        } else {
                            param_ids.push(convert_file_node(arena, c, source));
                        }
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            if is_async {
                var_mods.insert(SyntaxModifiers::ASYNC);
            }
            let parameters = arena.push_children(&param_ids);
            return arena.alloc(
                span,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: var_mods,
                    annotations: NodeRange::EMPTY,
                    parameters,
                    return_type: type_ref,
                    body,
                },
            );
        }

        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment && Some(c.id()) != name_id {
                    kids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let init = if kids.len() == 1 {
            Some(kids[0])
        } else if !kids.is_empty() {
            let items = arena.push_children(&kids);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::Initializer,
                    items,
                },
            ))
        } else {
            None
        };
        if var_mods.contains(SyntaxModifiers::STATIC)
            && var_mods.contains(SyntaxModifiers::READONLY)
            && init.is_some_and(|id| uast_is_literal_expr(arena, id))
        {
            var_mods.insert(SyntaxModifiers::CONST);
        }
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers: var_mods,
                is_global: false,
                type_ref,
                initializer: init,
            },
        );
    }

    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                kids.push(convert_file_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let items = arena.push_children(&kids);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_csharp_node_kinds_resolve() {
        let missing = EXTRA_CSHARP_KINDS.unresolved_fields();
        assert!(
            missing.is_empty(),
            "unresolved extra C# node kinds: {missing:?}"
        );
    }

    #[test]
    fn lambda_variable_promotes_to_function_and_array_type_hides_size_literals() {
        let src = r#"
class C {
    void M() {
        Func<int> cached = () => GetVal();
        var buf = new byte[1024 * 1024];
    }
}
"#;
        let (arena, root) = parse_csharp_to_uast(src).expect("parse C#");
        let mut has_promoted_fn = false;
        let mut has_lambda = false;
        let mut int_literals = 0usize;
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::FunctionDeclaration { kind, name, .. }
                        if *kind == FunctionSyntaxKind::Function
                            && arena.slice_trimmed(*name, src) == "cached" =>
                    {
                        has_promoted_fn = true;
                    }
                    NodePayload::LambdaExpression { .. } => has_lambda = true,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::Integer,
                        ..
                    } => int_literals += 1,
                    _ => {}
                }
            }
            true
        });
        assert!(has_promoted_fn, "expected `cached` lambda var to promote to FunctionDeclaration");
        assert!(!has_lambda, "promoted lambda var must not also emit a LambdaExpression");
        assert_eq!(int_literals, 0, "array_type rank literals must not leak into UAST");
    }

    #[test]
    fn static_readonly_scalar_and_getonly_string_property_promote_to_const() {
        let src = r#"
using System.Collections.Concurrent;
class OrderProcessor {
    public static readonly string ImmutableVersion = "1.0.0";
    private static readonly ConcurrentDictionary<string, int> _fetchCounts = new();
    public string HandlerName => "GetContributor";
    public string MutableProp { get; set; } = "nope";
}
"#;
        let (arena, root) = parse_csharp_to_uast(src).expect("parse C#");
        let mut const_names = Vec::new();
        let mut non_const_names = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::VariableDeclaration { name, modifiers, .. }
                    | NodePayload::MemberDeclaration { name, modifiers, .. } => {
                        let s = arena.slice_trimmed(*name, src);
                        if !s.is_empty() {
                            if modifiers.contains(SyntaxModifiers::CONST) {
                                const_names.push(s);
                            } else {
                                non_const_names.push(s);
                            }
                        }
                    }
                    _ => {}
                }
            }
            true
        });
        assert!(const_names.contains(&"ImmutableVersion"), "const_names={const_names:?}");
        assert!(const_names.contains(&"HandlerName"), "const_names={const_names:?}");
        assert!(!const_names.contains(&"_fetchCounts"), "const_names={const_names:?}");
        assert!(!const_names.contains(&"MutableProp"), "const_names={const_names:?}");
    }

    #[test]
    fn syntax_errors_populated_only_on_malformed_csharp() {
        let valid = "class Ok { int M() => 42; }\n";
        let (valid_arena, _) = parse_csharp_to_uast(valid).expect("parse valid C#");
        assert!(
            valid_arena.syntax_errors.is_empty(),
            "expected no syntax errors on valid C#, got {:?}",
            valid_arena.syntax_errors
        );

        let broken = "class Broken { void M( { int x = ; } }\n";
        let (broken_arena, _) = parse_csharp_to_uast(broken).expect("parse broken C#");
        assert!(
            !broken_arena.syntax_errors.is_empty(),
            "expected syntax errors on malformed C#"
        );

        let pragma_prose = concat!(
            "class Legacy {\n",
            "#pragma warning disable 618 We're testing the obsolete API here\n",
            "    int Run() => 1;\n",
            "#pragma warning restore 618\n",
            "}\n",
        );
        let (pragma_arena, _) = parse_csharp_to_uast(pragma_prose).expect("parse pragma C#");
        assert!(
            pragma_arena.syntax_errors.is_empty(),
            "Roslyn #pragma warning trailing prose must not emit syntax errors, got {:?}",
            pragma_arena.syntax_errors
        );

        let with_bom = "\u{FEFF}using System;\nclass BomClass { public int Id => 1; }\n";
        let (bom_arena, _) = parse_csharp_to_uast(with_bom).expect("parse BOM C#");
        assert!(
            bom_arena.syntax_errors.is_empty(),
            "UTF-8 BOM C# file must not emit syntax errors, got {:?}",
            bom_arena.syntax_errors
        );

        let dotnet10 = concat!(
            "#:property Nullable=enable\n",
            "#:package Bullseye@6.1.0\n",
            "#:project ../Core/Core.csproj\n",
            "Console.WriteLine(\"ok\");\n",
        );
        let (d10_arena, _) = parse_csharp_to_uast(dotnet10).expect("parse .NET 10 script C#");
        assert!(
            d10_arena.syntax_errors.is_empty(),
            ".NET 10 #: directives must not emit syntax errors, got {:?}",
            d10_arena.syntax_errors
        );

        let mid_expr_if = concat!(
            "class ClientProxy {\n",
            "    void Run(bool flag) {\n",
            "#if NETSTANDARD2_0\n",
            "        using (var s = OpenLegacy())\n",
            "#else\n",
            "        using (var s = OpenModern())\n",
            "#endif\n",
            "        {\n",
            "            Use(s);\n",
            "        }\n",
            "    }\n",
            "}\n",
        );
        let (if_arena, _) = parse_csharp_to_uast(mid_expr_if).expect("parse #if/#else header C#");
        assert!(
            if_arena.syntax_errors.is_empty(),
            "mid-header #if/#else/#endif must recover with zero syntax errors, got {:?}",
            if_arena.syntax_errors
        );

        let unsafe_ptr = concat!(
            "class Deser {\n",
            "    float Read(byte[] data) {\n",
            "        unsafe {\n",
            "            float result = default;\n",
            "            byte* p = (byte*)(&result);\n",
            "            *p++ = data[3];\n",
            "            *p++ = data[2];\n",
            "            return result;\n",
            "        }\n",
            "    }\n",
            "}\n",
        );
        let (ptr_arena, _) = parse_csharp_to_uast(unsafe_ptr).expect("parse unsafe ptr C#");
        assert!(
            ptr_arena.syntax_errors.is_empty(),
            "valid unsafe *p++ = data[i] must not emit syntax errors, got {:?}",
            ptr_arena.syntax_errors
        );
    }

    #[test]
    fn cast_expression_and_foreach_var_lowering() {
        let src = concat!(
            "class Runner {\n",
            "    void Execute(object obj, List<RuleComponent> items) {\n",
            "        var rb = (RuleBuilder)obj;\n",
            "        foreach (var comp in items) {\n",
            "            comp.Invoke();\n",
            "        }\n",
            "    }\n",
            "}\n",
        );
        let (arena, _) = parse_csharp_to_uast(src).expect("parse C# cast and foreach");
        assert!(arena.syntax_errors.is_empty());
        assert!(
            arena
                .nodes
                .iter()
                .any(|n| matches!(n.payload, NodePayload::TypeCastExpression { target_type: Some(_), .. })),
            "C# cast_expression must lower to TypeCastExpression"
        );
        assert!(
            arena.nodes.iter().any(|n| matches!(
                n.payload,
                NodePayload::VariableDeclaration {
                    name,
                    initializer: Some(_),
                    ..
                } if name.as_trimmed(src) == "comp"
            )),
            "C# foreach loop variable must lower to VariableDeclaration"
        );
    }
}
