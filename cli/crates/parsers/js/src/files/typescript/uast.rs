//! Single-pass typed `u16 kind_id` Tree-sitter TypeScript/TSX/JavaScript CST -> [`UastArena`]
//! converter.
//!
//! Tree-sitter lives exclusively inside this module (and sibling `kinds.rs`); the CST is dropped
//! immediately before returning `(UastArena, NodeId)`.

use ce_parser_sdk::{
    ParseResult, extract_uast_modifiers, first_child_of_kind_id, node_text_trimmed, parse_tree,
    ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, PatternKind, SourceSlice, SyntaxListKind, SyntaxModifiers, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{JS_KINDS, JS_LANGUAGE, TS_KINDS, TS_LANGUAGE, TSX_KINDS, TSX_LANGUAGE, TsKinds};

#[inline]
fn is_kind(nid: u16, target: u16) -> bool {
    target != 0 && nid == target
}

fn select_grammar(
    file_path: &str,
    source: &str,
) -> (&'static Language, &'static TsKinds, &'static str) {
    let lower = file_path.to_ascii_lowercase();
    if lower.ends_with(".tsx") {
        (&TSX_LANGUAGE, &TSX_KINDS, "tsx")
    } else if lower.ends_with(".ts") || lower.ends_with(".mts") || lower.ends_with(".cts") {
        (&TS_LANGUAGE, &TS_KINDS, "typescript")
    } else if has_flow_pragma(source) {
        (&TSX_LANGUAGE, &TSX_KINDS, "tsx")
    } else {
        (&JS_LANGUAGE, &JS_KINDS, "javascript")
    }
}

/// Detects Facebook Flow typed JavaScript headers (`// @flow` or `* @flow`) in the leading 1 KiB.
fn has_flow_pragma(source: &str) -> bool {
    let end = source.floor_char_boundary(source.len().min(1024));
    source[..end].contains("@flow")
}

/// Parses a TypeScript, TSX, JavaScript, or JSX source buffer into a canonical [`UastArena`].
pub(crate) fn parse_ts_to_uast(file_path: &str, source: &str) -> ParseResult<(UastArena, NodeId)> {
    let (language, k, label) = select_grammar(file_path, source);
    let tree = parse_tree(language, source, label)?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(64));
    let raw_errors = ce_parser_sdk::collect_tree_syntax_errors(&tree, source);
    arena.syntax_errors = filter_false_positive_ts_syntax_errors(language, label, source, raw_errors);
    let root = convert_program(&mut arena, tree.root_node(), source, k);
    Ok((arena, root))
}

fn looks_like_untyped_destructured_arrow_type(msg: &str) -> bool {
    let trimmed = msg.trim();
    let t = trimmed
        .strip_prefix("Syntax error near '")
        .and_then(|rest| rest.strip_suffix('\''))
        .unwrap_or(trimmed)
        .trim();
    let Some(arrow_pos) = t.rfind("=>") else {
        return false;
    };
    let before = t[..arrow_pos].trim();
    (before.starts_with('(') || before.starts_with('{') || before.starts_with('['))
        && (before.contains("})") || before.contains("])") || before.contains("} )") || before.contains("] )"))
}

fn patch_untyped_destructured_arrow_types(
    source: &str,
    errors: &[(u32, u32, String)],
) -> Option<(String, Vec<u32>)> {
    let err_lines: Vec<u32> = errors
        .iter()
        .filter(|(_, _, msg)| looks_like_untyped_destructured_arrow_type(msg))
        .map(|(line, _, _)| *line)
        .collect();
    if err_lines.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(source.len() + 32);
    let mut patched_lines = Vec::new();
    for (idx, line_str) in source.split_inclusive('\n').enumerate() {
        let line_no = idx as u32 + 1;
        if err_lines.contains(&line_no) {
            let patched_line = patch_line_destructured_arrow(line_str);
            if patched_line != line_str {
                patched_lines.push(line_no);
            }
            out.push_str(&patched_line);
        } else {
            out.push_str(line_str);
        }
    }
    (!patched_lines.is_empty()).then_some((out, patched_lines))
}

fn patch_line_destructured_arrow(line: &str) -> String {
    let mut cur = line.to_owned();
    for (needle, repl) in [
        ("}) =>", "}: any) =>"),
        ("})=>", "}: any)=>"),
        ("]) =>", "]: any) =>"),
        ("])=>", "]: any)=>"),
        ("} ) =>", "}: any) =>"),
        ("] ) =>", "]: any) =>"),
    ] {
        if cur.contains(needle) {
            cur = cur.replace(needle, repl);
        }
    }
    cur
}

fn filter_false_positive_ts_syntax_errors(
    language: &'static Language,
    label: &'static str,
    source: &str,
    errors: Vec<(u32, u32, String)>,
) -> Vec<(u32, u32, String)> {
    if errors.is_empty() {
        return errors;
    }
    let mut cur_source = std::borrow::Cow::Borrowed(source);
    let mut patched_lines: Vec<u32> = Vec::new();
    let mut whole_file_patched = false;

    if let Some((patched, lines)) = patch_untyped_destructured_arrow_types(&cur_source, &errors) {
        cur_source = std::borrow::Cow::Owned(patched);
        patched_lines.extend(lines);
    }
    if let Some(patched) = patch_ts_upstream_grammar_quirks(&cur_source, &errors, &mut patched_lines) {
        cur_source = std::borrow::Cow::Owned(patched);
        whole_file_patched = true;
    }
    if patched_lines.is_empty() && !whole_file_patched {
        return errors;
    }
    let Ok(reparse) = parse_tree(language, &cur_source, label) else {
        return errors;
    };
    if !reparse.root_node().has_error() {
        return Vec::new();
    }
    let reparsed_errors = ce_parser_sdk::collect_tree_syntax_errors(&reparse, &cur_source);
    if whole_file_patched && reparsed_errors.len() < errors.len() {
        return reparsed_errors;
    }
    errors
        .into_iter()
        .filter(|(line, _, _)| {
            !patched_lines.contains(line) || reparsed_errors.iter().any(|(rl, _, _)| rl == line)
        })
        .collect()
}

/// Patches known upstream `tree-sitter-typescript` grammar quirks strictly for error verification:
/// 1. Annex-B `<!--` mis-lexed as a line comment inside backtick template literals (e.g. HTML email templates).
/// 2. ES2018+ `String.raw` tagged templates containing non-hex `\u`/`\x` escapes (e.g. Windows paths, regex classes).
/// 3. Literal NUL (`\x00`) bytes inside string literals.
/// 4. ES2025 import attributes (`with { type: ... }` -> `assert { type: ... }`) and contextual `accessor(` methods.
fn patch_ts_upstream_grammar_quirks(
    source: &str,
    errors: &[(u32, u32, String)],
    patched_lines: &mut Vec<u32>,
) -> Option<String> {
    let has_html_comment_in_tpl = source.contains("<!--");
    let has_raw_tpl = source.contains("String.raw`");
    let has_nul = source.as_bytes().contains(&0);
    let err_lines: Vec<u32> = errors.iter().map(|(l, _, _)| *l).collect();
    let has_import_with = source.contains(" with {") || source.contains(" with{");
    let has_accessor_call = source.contains("accessor(");

    if !has_html_comment_in_tpl && !has_raw_tpl && !has_nul && !has_import_with && !has_accessor_call {
        return None;
    }

    let mut modified = false;
    let mut buf = source.to_owned();

    if has_nul {
        buf = buf.replace('\0', " ");
        modified = true;
    }
    if has_html_comment_in_tpl
        && let Some(patched) = neutralize_html_comments_in_templates(&buf)
    {
        buf = patched;
        modified = true;
    }
    if has_raw_tpl
        && let Some(patched) = escape_string_raw_backslashes(&buf)
    {
        buf = patched;
        modified = true;
    }
    if has_import_with || has_accessor_call {
        let mut out = String::with_capacity(buf.len() + 32);
        let mut line_changed = false;
        for (idx, line_str) in buf.split_inclusive('\n').enumerate() {
            let line_no = idx as u32 + 1;
            let trimmed = line_str.trim_start();
            let is_import_with_line = has_import_with
                && (trimmed.starts_with("import ") || trimmed.starts_with("export "))
                && (line_str.contains(" with {") || line_str.contains(" with{"));
            let is_accessor_line = has_accessor_call && line_str.contains("accessor(");
            if is_import_with_line || is_accessor_line || err_lines.contains(&line_no) {
                let mut cur = line_str.to_owned();
                if is_import_with_line
                    && let Some(stripped) = strip_import_with_clause(&cur)
                {
                    cur = stripped;
                }
                if is_accessor_line {
                    cur = cur.replace("accessor(", "accessor_(");
                }
                if cur != line_str {
                    patched_lines.push(line_no);
                    line_changed = true;
                }
                out.push_str(&cur);
            } else {
                out.push_str(line_str);
            }
        }
        if line_changed {
            buf = out;
            modified = true;
        }
    }

    modified.then_some(buf)
}

fn strip_import_with_clause(line: &str) -> Option<String> {
    let idx = line.find(" with {").or_else(|| line.find(" with{"))?;
    let brace_rel = line[idx..].find('{')?;
    let close_rel = line[idx + brace_rel..].find('}')?;
    let end = idx + brace_rel + close_rel + 1;
    Some(format!("{}{}", &line[..idx], &line[end..]))
}

fn neutralize_html_comments_in_templates(source: &str) -> Option<String> {
    let bytes = source.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            None => {
                if matches!(b, b'`' | b'"' | b'\'') {
                    quote = Some(b);
                }
                i += 1;
            }
            Some(q) => {
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                } else if b == q {
                    quote = None;
                    i += 1;
                } else if b == b'<' && bytes[i..].starts_with(b"<!--") {
                    let buf = out.get_or_insert_with(|| bytes.to_vec());
                    buf[i..i + 4].copy_from_slice(b"    ");
                    i += 4;
                } else {
                    i += 1;
                }
            }
        }
    }
    out.and_then(|b| String::from_utf8(b).ok())
}

fn escape_string_raw_backslashes(source: &str) -> Option<String> {
    const MARKER: &str = "String.raw`";
    let mut out = String::with_capacity(source.len() + 32);
    let mut cursor = 0usize;
    let mut changed = false;
    while let Some(rel) = source[cursor..].find(MARKER) {
        let tpl_start = cursor + rel + MARKER.len();
        out.push_str(&source[cursor..tpl_start]);
        let rest = &source[tpl_start..];
        let bytes = rest.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                out.push('`');
                i += 1;
                break;
            }
            if bytes[i] == b'\\' {
                out.push_str("\\\\");
                changed = true;
                i += 1;
            } else {
                let ch = rest[i..].chars().next().unwrap_or(' ');
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        cursor = tpl_start + i;
    }
    if !changed {
        return None;
    }
    out.push_str(&source[cursor..]);
    Some(out)
}

fn convert_program(
    arena: &mut UastArena,
    root: Node<'_>,
    source: &str,
    k: &TsKinds,
) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut pending_decorators = Vec::new();
    let mut in_directive_prologue = true;
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if c.is_named() && !is_kind(cid, k.comment) {
                if is_kind(cid, k.decorator) {
                    in_directive_prologue = false;
                    pending_decorators.push(lower_decorator(arena, c, source, k));
                } else {
                    if in_directive_prologue
                        && is_kind(cid, k.expression_statement)
                        && let Some(str_node) = first_child_of_kind_id(c, k.string)
                        && c.named_child_count() == 1
                    {
                        let raw = node_text_trimmed(str_node, source);
                        let unquoted = raw.trim_matches(|ch| ch == '\'' || ch == '"').trim();
                        if matches!(unquoted, "use server" | "use client") {
                            let dk = arena.intern_str("directive");
                            let dv = arena.intern_str(unquoted);
                            kids.push(arena.alloc(
                                ts_node_span(c),
                                NodePayload::BuildProperty { key: dk, value: dv },
                            ));
                            if !cursor.goto_next_sibling() {
                                break;
                            }
                            continue;
                        }
                        // Other leading string directives (e.g. `"use strict"`) keep the prologue open.
                        lower_top_or_stmt(arena, c, source, k, &mut pending_decorators, true, &mut kids);
                    } else {
                        in_directive_prologue = false;
                        lower_top_or_stmt(arena, c, source, k, &mut pending_decorators, true, &mut kids);
                    }
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    kids.extend(pending_decorators);
    let children = arena.push_children(&kids);
    let doc_id = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc_id);
    arena.root = Some(doc_id);
    doc_id
}

fn lower_top_or_stmt(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    pending_decorators: &mut Vec<NodeId>,
    is_top_level: bool,
    out: &mut Vec<NodeId>,
) {
    let nid = node.kind_id();
    if is_kind(nid, k.lexical_declaration) || is_kind(nid, k.variable_declaration) {
        let decs = std::mem::take(pending_decorators);
        out.extend(decs);
        lower_var_decl_list(arena, node, source, k, is_top_level, SyntaxModifiers::NONE, out);
        return;
    }
    if is_kind(nid, k.export_statement) {
        let decs = std::mem::take(pending_decorators);
        out.push(lower_export_statement(arena, node, source, k, decs));
        return;
    }
    if is_kind(nid, k.class_declaration)
        || is_kind(nid, k.abstract_class_declaration)
        || is_kind(nid, k.interface_declaration)
        || is_kind(nid, k.enum_declaration)
        || is_kind(nid, k.type_alias_declaration)
    {
        let decs = std::mem::take(pending_decorators);
        out.push(lower_type_decl(arena, node, source, k, decs, SyntaxModifiers::NONE));
        return;
    }
    if is_kind(nid, k.function_declaration)
        || is_kind(nid, k.generator_function_declaration)
        || is_kind(nid, k.method_definition)
        || is_kind(nid, k.method_signature)
        || is_kind(nid, k.abstract_method_signature)
    {
        let decs = std::mem::take(pending_decorators);
        out.push(lower_function_decl(arena, node, source, k, decs, SyntaxModifiers::NONE));
        return;
    }
    let decs = std::mem::take(pending_decorators);
    out.extend(decs);
    out.push(convert_node(arena, node, source, k));
}

#[inline]
fn extract_ts_decl_modifiers(
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    extra: SyntaxModifiers,
) -> SyntaxModifiers {
    let mut mods = extract_uast_modifiers(node, source).union(extra);
    if is_kind(node.kind_id(), k.abstract_class_declaration)
        || is_kind(node.kind_id(), k.abstract_method_signature)
    {
        mods.insert(SyntaxModifiers::ABSTRACT);
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if is_kind(cid, k.accessibility_modifier) {
                match node_text_trimmed(c, source) {
                    "public" => mods.insert(SyntaxModifiers::PUBLIC),
                    "private" => mods.insert(SyntaxModifiers::PRIVATE),
                    "protected" => mods.insert(SyntaxModifiers::PROTECTED),
                    _ => {}
                }
            } else if !c.is_named() {
                match node_text_trimmed(c, source) {
                    "async" => mods.insert(SyntaxModifiers::ASYNC),
                    "static" => mods.insert(SyntaxModifiers::STATIC),
                    "readonly" => mods.insert(SyntaxModifiers::READONLY),
                    "abstract" => mods.insert(SyntaxModifiers::ABSTRACT),
                    "override" => mods.insert(SyntaxModifiers::OVERRIDE),
                    "declare" => mods.insert(SyntaxModifiers::EXTERN),
                    "export" => mods.insert(SyntaxModifiers::EXPORT),
                    "default" => mods.insert(SyntaxModifiers::DEFAULT),
                    _ => {}
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    if let Some(parent) = node.parent()
        && is_kind(parent.kind_id(), k.export_statement)
    {
        mods.insert(SyntaxModifiers::EXPORT);
    }
    mods
}

fn alloc_type_ref(arena: &mut UastArena, node: Node<'_>, k: &TsKinds) -> NodeId {
    let span = ts_node_span(node);
    let inner = if is_kind(node.kind_id(), k.type_annotation) {
        node.named_child(0).unwrap_or(node)
    } else {
        node
    };
    let nid = inner.kind_id();
    if is_kind(nid, k.generic_type) {
        let name = inner
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or_else(|| ts_node_slice(inner));
        let mut targs = Vec::new();
        if let Some(ta) = inner.child_by_field_name("type_arguments") {
            let mut tc = ta.walk();
            if tc.goto_first_child() {
                loop {
                    let c = tc.node();
                    if c.is_named() && !is_kind(c.kind_id(), k.comment) {
                        targs.push(alloc_type_ref(arena, c, k));
                    }
                    if !tc.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        let type_args = arena.push_children(&targs);
        return arena.alloc(
            ts_node_span(inner),
            NodePayload::TypeReference {
                kind: TypeRefKind::Generic,
                name,
                type_args,
            },
        );
    }
    let kind = if is_kind(nid, k.array_type) {
        TypeRefKind::Array
    } else if is_kind(nid, k.union_type) {
        TypeRefKind::Union
    } else if is_kind(nid, k.intersection_type) {
        TypeRefKind::Intersection
    } else {
        TypeRefKind::Named
    };
    arena.alloc(
        span,
        NodePayload::TypeReference {
            kind,
            name: ts_node_slice(inner),
            type_args: NodeRange::EMPTY,
        },
    )
}

fn lower_export_statement(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    mut leading_decorators: Vec<NodeId>,
) -> NodeId {
    let span = ts_node_span(node);
    let mut mods = SyntaxModifiers::EXPORT;
    let mut is_wildcard = false;
    let alias = node
        .child_by_field_name("alias")
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let imp_source = node
        .child_by_field_name("source")
        .or_else(|| first_child_of_kind_id(node, k.string))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut spec_kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if !c.is_named() {
                if is_kind(cid, k.default_kw) || node_text_trimmed(c, source) == "default" {
                    mods.insert(SyntaxModifiers::DEFAULT);
                } else if is_kind(cid, k.star_tok) || node_text_trimmed(c, source) == "*" {
                    is_wildcard = true;
                }
            } else if !is_kind(cid, k.comment) {
                if is_kind(cid, k.decorator) {
                    leading_decorators.push(lower_decorator(arena, c, source, k));
                } else if is_kind(cid, k.class_declaration)
                    || is_kind(cid, k.abstract_class_declaration)
                    || is_kind(cid, k.interface_declaration)
                    || is_kind(cid, k.enum_declaration)
                    || is_kind(cid, k.type_alias_declaration)
                {
                    let decs = std::mem::take(&mut leading_decorators);
                    spec_kids.push(lower_type_decl(arena, c, source, k, decs, mods));
                } else if is_kind(cid, k.function_declaration)
                    || is_kind(cid, k.generator_function_declaration)
                {
                    let decs = std::mem::take(&mut leading_decorators);
                    spec_kids.push(lower_function_decl(arena, c, source, k, decs, mods));
                } else if is_kind(cid, k.lexical_declaration)
                    || is_kind(cid, k.variable_declaration)
                {
                    lower_var_decl_list(arena, c, source, k, true, mods, &mut spec_kids);
                } else if !is_kind(cid, k.string) {
                    spec_kids.push(convert_node(arena, c, source, k));
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    spec_kids.extend(leading_decorators);
    let specifiers = arena.push_children(&spec_kids);
    arena.alloc(
        span,
        NodePayload::ImportDeclaration {
            source: imp_source,
            alias,
            modifiers: mods,
            is_reexport: true,
            is_wildcard,
            specifiers,
        },
    )
}

fn lower_type_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    mut annotations_vec: Vec<NodeId>,
    extra_mods: SyntaxModifiers,
) -> NodeId {
    let nid = node.kind_id();
    let span = ts_node_span(node);
    let kind = if is_kind(nid, k.interface_declaration) {
        TypeSyntaxKind::Interface
    } else if is_kind(nid, k.enum_declaration) {
        TypeSyntaxKind::Enum
    } else if is_kind(nid, k.type_alias_declaration) {
        TypeSyntaxKind::TypeAlias
    } else {
        TypeSyntaxKind::Class
    };
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_ident_child(node, k));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_id = name_node.map(|n| n.id());
    let mods = extract_ts_decl_modifiers(node, source, k, extra_mods);

    let mut base_ids = Vec::new();
    let mut member_ids = Vec::new();

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if c.is_named() && !is_kind(cid, k.comment) && Some(c.id()) != name_id {
                if is_kind(cid, k.decorator) {
                    annotations_vec.push(lower_decorator(arena, c, source, k));
                } else if is_kind(cid, k.class_heritage) {
                    lower_class_heritage(arena, c, k, &mut base_ids);
                } else if is_kind(cid, k.extends_clause)
                    || is_kind(cid, k.extends_type_clause)
                {
                    lower_heritage_clause(arena, c, k, false, &mut base_ids);
                } else if is_kind(cid, k.implements_clause) {
                    lower_heritage_clause(arena, c, k, true, &mut base_ids);
                } else if is_kind(cid, k.class_body)
                    || is_kind(cid, k.interface_body)
                    || is_kind(cid, k.enum_body)
                    || is_kind(cid, k.object_type)
                {
                    lower_type_body_members(arena, c, source, k, &mut member_ids);
                } else if is_kind(nid, k.type_alias_declaration) {
                    member_ids.push(convert_node(arena, c, source, k));
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let annotations = arena.push_children(&annotations_vec);
    let base_types = arena.push_children(&base_ids);
    let members = arena.push_children(&member_ids);
    arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind,
            name,
            modifiers: mods,
            annotations,
            base_types,
            members,
        },
    )
}

fn lower_class_heritage(
    arena: &mut UastArena,
    heritage: Node<'_>,
    k: &TsKinds,
    out_bases: &mut Vec<NodeId>,
) {
    let mut cursor = heritage.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if is_kind(cid, k.extends_clause) || is_kind(cid, k.extends_type_clause) {
            lower_heritage_clause(arena, c, k, false, out_bases);
        } else if is_kind(cid, k.implements_clause) {
            lower_heritage_clause(arena, c, k, true, out_bases);
        } else if c.is_named() && !is_kind(cid, k.comment) {
            let tr = alloc_type_ref(arena, c, k);
            out_bases.push(arena.alloc(
                ts_node_span(c),
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface: false,
                },
            ));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_heritage_clause(
    arena: &mut UastArena,
    clause: Node<'_>,
    k: &TsKinds,
    is_interface: bool,
    out_bases: &mut Vec<NodeId>,
) {
    let mut cursor = clause.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if c.is_named() && !is_kind(cid, k.comment) && !is_kind(cid, k.type_arguments) {
            let base_node = if is_kind(cid, k.call_expression) {
                c.child_by_field_name("function").unwrap_or(c)
            } else {
                c
            };
            let tr = alloc_type_ref(arena, base_node, k);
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

fn lower_type_body_members(
    arena: &mut UastArena,
    body: Node<'_>,
    source: &str,
    k: &TsKinds,
    out: &mut Vec<NodeId>,
) {
    let mut pending_decorators = Vec::new();
    let mut cursor = body.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if c.is_named() && !is_kind(cid, k.comment) {
            if is_kind(cid, k.decorator) {
                pending_decorators.push(lower_decorator(arena, c, source, k));
            } else if is_kind(cid, k.method_definition)
                || is_kind(cid, k.method_signature)
                || is_kind(cid, k.abstract_method_signature)
            {
                let decs = std::mem::take(&mut pending_decorators);
                out.push(lower_function_decl(
                    arena,
                    c,
                    source,
                    k,
                    decs,
                    SyntaxModifiers::NONE,
                ));
            } else if is_kind(cid, k.public_field_definition)
                || is_kind(cid, k.field_definition)
                || is_kind(cid, k.property_definition)
                || is_kind(cid, k.property_signature)
                || is_kind(cid, k.enum_assignment)
            {
                let decs = std::mem::take(&mut pending_decorators);
                out.push(lower_member_decl(arena, c, source, k, decs));
            } else if is_kind(body.kind_id(), k.enum_body)
                && (is_kind(cid, k.property_identifier) || is_kind(cid, k.identifier))
            {
                let decs = std::mem::take(&mut pending_decorators);
                let annotations = arena.push_children(&decs);
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::EnumMember,
                        name: ts_node_slice(c),
                        modifiers: SyntaxModifiers::NONE,
                        type_ref: None,
                        initializer: None,
                        annotations,
                    },
                ));
            } else {
                out.extend(std::mem::take(&mut pending_decorators));
                out.push(convert_node(arena, c, source, k));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    out.extend(pending_decorators);
}

fn lower_function_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    mut annotations_vec: Vec<NodeId>,
    extra_mods: SyntaxModifiers,
) -> NodeId {
    let nid = node.kind_id();
    let span = ts_node_span(node);
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_ident_child(node, k));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let name_str = name.as_trimmed(source);

    let mut is_accessor = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if !c.is_named() && matches!(node_text_trimmed(c, source), "get" | "set") {
                is_accessor = true;
            } else if is_kind(c.kind_id(), k.decorator) {
                annotations_vec.push(lower_decorator(arena, c, source, k));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let kind = if name_str == "constructor" {
        FunctionSyntaxKind::Constructor
    } else if is_accessor {
        FunctionSyntaxKind::Accessor
    } else if is_kind(nid, k.method_definition)
        || is_kind(nid, k.method_signature)
        || is_kind(nid, k.abstract_method_signature)
    {
        FunctionSyntaxKind::Method
    } else {
        FunctionSyntaxKind::Function
    };

    let mut param_ids = Vec::new();
    if let Some(params_node) = node.child_by_field_name("parameters") {
        lower_parameter_list(arena, params_node, source, k, &mut param_ids);
    }
    let return_type = node
        .child_by_field_name("return_type")
        .map(|rt| alloc_type_ref(arena, rt, k));
    let body = node
        .child_by_field_name("body")
        .map(|b| convert_node(arena, b, source, k));

    let annotations = arena.push_children(&annotations_vec);
    let parameters = arena.push_children(&param_ids);
    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: extract_ts_decl_modifiers(node, source, k, extra_mods),
            annotations,
            parameters,
            return_type,
            body,
        },
    )
}

fn lower_member_decl(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    mut annotations_vec: Vec<NodeId>,
) -> NodeId {
    let nid = node.kind_id();
    let span = ts_node_span(node);
    let kind = if is_kind(nid, k.property_signature) {
        MemberSyntaxKind::Property
    } else if is_kind(nid, k.enum_assignment) {
        MemberSyntaxKind::EnumMember
    } else {
        MemberSyntaxKind::Field
    };
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| first_ident_child(node, k));
    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c.kind_id(), k.decorator) {
                annotations_vec.push(lower_decorator(arena, c, source, k));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let type_ref = node
        .child_by_field_name("type")
        .or_else(|| first_child_of_kind_id(node, k.type_annotation))
        .map(|t| alloc_type_ref(arena, t, k));
    let initializer = node.child_by_field_name("value").map(|v| {
        if k.is_function_expr(v.kind_id()) {
            lower_function_expr(arena, v, source, k, name)
        } else {
            convert_node(arena, v, source, k)
        }
    });
    let extra_mods = if is_kind(nid, k.enum_assignment) {
        SyntaxModifiers::CONST
            .union(SyntaxModifiers::PUBLIC)
            .union(SyntaxModifiers::READONLY)
    } else {
        SyntaxModifiers::NONE
    };
    let annotations = arena.push_children(&annotations_vec);
    arena.alloc(
        span,
        NodePayload::MemberDeclaration {
            kind,
            name,
            modifiers: extract_ts_decl_modifiers(node, source, k, extra_mods),
            type_ref,
            initializer,
            annotations,
        },
    )
}

fn lower_var_decl_list(
    arena: &mut UastArena,
    decl_node: Node<'_>,
    source: &str,
    k: &TsKinds,
    is_global: bool,
    extra_mods: SyntaxModifiers,
    out: &mut Vec<NodeId>,
) {
    let mut base_mods = extra_mods;
    if is_kind(decl_node.kind_id(), k.lexical_declaration)
        && node_text_trimmed(decl_node, source).starts_with("const")
    {
        base_mods.insert(SyntaxModifiers::CONST);
    }
    let mut cursor = decl_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if is_kind(c.kind_id(), k.variable_declarator) {
            out.push(lower_variable_declarator(
                arena, c, source, k, is_global, base_mods,
            ));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_variable_declarator(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    is_global: bool,
    base_mods: SyntaxModifiers,
) -> NodeId {
    let span = ts_node_span(node);
    let name_node = node.child_by_field_name("name");
    let value_node = node.child_by_field_name("value");

    // Promote top-level `const foo = (...) => { ... }` / `const foo = function(...) { ... }`
    // to FunctionDeclaration so module exports expose full function metadata, while local
    // `const mapper = async (x) => x` inside functions/methods lowers as VariableDeclaration +
    // named LambdaExpression.
    if is_global
        && let (Some(nn), Some(vn)) = (name_node, value_node)
        && is_kind(nn.kind_id(), k.identifier)
        && k.is_function_expr(vn.kind_id())
    {
        let mut mods = base_mods;
        if has_async_keyword(vn, source) {
            mods.insert(SyntaxModifiers::ASYNC);
        }
        let mut param_ids = Vec::new();
        if let Some(params_node) = vn.child_by_field_name("parameters") {
            lower_parameter_list(arena, params_node, source, k, &mut param_ids);
        } else if let Some(single_param) = vn.child_by_field_name("parameter") {
            param_ids.push(lower_parameter(arena, single_param, source, k, Vec::new()));
        }
        let return_type = vn
            .child_by_field_name("return_type")
            .map(|rt| alloc_type_ref(arena, rt, k));
        let body = vn
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, k));
        let parameters = arena.push_children(&param_ids);
        return arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: ts_node_slice(nn),
                receiver_type: SourceSlice::EMPTY,
                modifiers: mods,
                annotations: NodeRange::EMPTY,
                parameters,
                return_type,
                body,
            },
        );
    }

    let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let type_ref = node
        .child_by_field_name("type")
        .or_else(|| first_child_of_kind_id(node, k.type_annotation))
        .map(|t| alloc_type_ref(arena, t, k));
    let mut pattern_defaults = Vec::new();
    if let Some(nn) = name_node
        && (is_kind(nn.kind_id(), k.object_pattern) || is_kind(nn.kind_id(), k.array_pattern))
    {
        collect_pattern_default_exprs(arena, nn, source, k, &mut pattern_defaults);
    }
    let raw_init = value_node.map(|v| {
        if let Some(nn) = name_node
            && is_kind(nn.kind_id(), k.identifier)
            && k.is_function_expr(v.kind_id())
        {
            lower_function_expr(arena, v, source, k, ts_node_slice(nn))
        } else {
            convert_node(arena, v, source, k)
        }
    });
    let initializer = if pattern_defaults.is_empty() {
        raw_init
    } else {
        if let Some(init_id) = raw_init {
            pattern_defaults.push(init_id);
        }
        let items = arena.push_children(&pattern_defaults);
        Some(arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        ))
    };
    arena.alloc(
        span,
        NodePayload::VariableDeclaration {
            name,
            modifiers: base_mods,
            is_global,
            type_ref,
            initializer,
        },
    )
}

fn collect_pattern_default_exprs(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    out: &mut Vec<NodeId>,
) {
    let nid = node.kind_id();
    if is_kind(nid, k.assignment_pattern) || is_kind(nid, k.object_assignment_pattern) {
        if let Some(left) = node.child_by_field_name("left") {
            collect_pattern_default_exprs(arena, left, source, k, out);
        }
        if let Some(right) = node.child_by_field_name("right") {
            out.push(convert_node(arena, right, source, k));
        }
        return;
    }
    if is_kind(nid, k.pair_pattern) {
        if let Some(val) = node.child_by_field_name("value") {
            collect_pattern_default_exprs(arena, val, source, k, out);
        }
        return;
    }
    if is_kind(nid, k.object_pattern) || is_kind(nid, k.array_pattern) {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c.kind_id(), k.comment) {
                    collect_pattern_default_exprs(arena, c, source, k, out);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
}

fn lower_parameter_list(
    arena: &mut UastArena,
    param_list: Node<'_>,
    source: &str,
    k: &TsKinds,
    out: &mut Vec<NodeId>,
) {
    let mut pending_decorators = Vec::new();
    let mut cursor = param_list.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if c.is_named() && !is_kind(cid, k.comment) {
            if is_kind(cid, k.decorator) {
                pending_decorators.push(lower_decorator(arena, c, source, k));
            } else {
                let decs = std::mem::take(&mut pending_decorators);
                out.push(lower_parameter(arena, c, source, k, decs));
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_parameter(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    mut annotations_vec: Vec<NodeId>,
) -> NodeId {
    let nid = node.kind_id();
    let span = ts_node_span(node);
    let mut passing_mode = ParameterPassingMode::Value;
    let mut pattern = None;
    let mut name = SourceSlice::EMPTY;

    if is_kind(nid, k.rest_pattern) || is_kind(nid, k.rest_parameter) {
        passing_mode = ParameterPassingMode::VariadicArgs;
        if let Some(id_node) = first_ident_child(node, k) {
            name = ts_node_slice(id_node);
        }
    } else if is_kind(nid, k.identifier) {
        name = ts_node_slice(node);
    } else if is_kind(nid, k.assignment_pattern) {
        if let Some(left) = node.child_by_field_name("left") {
            if is_kind(left.kind_id(), k.identifier) {
                name = ts_node_slice(left);
            } else {
                pattern = Some(convert_node(arena, left, source, k));
            }
        }
    } else if let Some(pat) = node.child_by_field_name("pattern") {
        let pid = pat.kind_id();
        if is_kind(pid, k.rest_pattern) {
            passing_mode = ParameterPassingMode::VariadicArgs;
            name = first_ident_child(pat, k)
                .map(ts_node_slice)
                .unwrap_or_else(|| ts_node_slice(pat));
        } else if is_kind(pid, k.identifier) {
            name = ts_node_slice(pat);
        } else {
            name = ts_node_slice(pat);
            pattern = Some(convert_node(arena, pat, source, k));
        }
    } else if let Some(id_node) = node
        .child_by_field_name("name")
        .or_else(|| first_ident_child(node, k))
    {
        name = ts_node_slice(id_node);
    }

    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c.kind_id(), k.decorator) {
                annotations_vec.push(lower_decorator(arena, c, source, k));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let type_ref = node
        .child_by_field_name("type")
        .or_else(|| first_child_of_kind_id(node, k.type_annotation))
        .map(|t| alloc_type_ref(arena, t, k));
    let default_value = node
        .child_by_field_name("value")
        .or_else(|| node.child_by_field_name("right"))
        .map(|v| convert_node(arena, v, source, k));
    let annotations = arena.push_children(&annotations_vec);

    arena.alloc(
        span,
        NodePayload::ParameterDeclaration {
            name,
            modifiers: extract_ts_decl_modifiers(node, source, k, SyntaxModifiers::NONE),
            passing_mode,
            type_ref,
            default_value,
            pattern,
            annotations,
        },
    )
}

fn lower_decorator(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let mut name = SourceSlice::EMPTY;
    let mut arg_ids = Vec::new();

    if let Some(call) = first_child_of_kind_id(node, k.call_expression) {
        if let Some(func) = call.child_by_field_name("function") {
            name = if is_kind(func.kind_id(), k.member_expression) {
                func.child_by_field_name("property")
                    .map(ts_node_slice)
                    .unwrap_or_else(|| ts_node_slice(func))
            } else {
                ts_node_slice(func)
            };
        }
        if let Some(args_node) = call.child_by_field_name("arguments") {
            lower_call_arguments(arena, args_node, source, k, &mut arg_ids);
        }
    } else if let Some(mem) = first_child_of_kind_id(node, k.member_expression) {
        name = mem
            .child_by_field_name("property")
            .map(ts_node_slice)
            .unwrap_or_else(|| ts_node_slice(mem));
    } else if let Some(id_node) = first_ident_child(node, k) {
        name = ts_node_slice(id_node);
    }

    let arguments = arena.push_children(&arg_ids);
    arena.alloc(span, NodePayload::Annotation { name, arguments })
}

fn lower_call_arguments(
    arena: &mut UastArena,
    args_node: Node<'_>,
    source: &str,
    k: &TsKinds,
    out: &mut Vec<NodeId>,
) {
    let mut cursor = args_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if c.is_named() && !is_kind(c.kind_id(), k.comment) {
            let expr = convert_node(arena, c, source, k);
            out.push(arena.alloc(
                ts_node_span(c),
                NodePayload::Argument {
                    name: SourceSlice::EMPTY,
                    expression: Some(expr),
                },
            ));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &TsKinds) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut pending_decorators = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if is_kind(cid, k.comment) {
                has_comment = true;
            } else if c.is_named() {
                if is_kind(cid, k.decorator) {
                    pending_decorators.push(lower_decorator(arena, c, source, k));
                } else {
                    lower_top_or_stmt(arena, c, source, k, &mut pending_decorators, false, &mut stmts);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    stmts.extend(pending_decorators);
    let statements = arena.push_children(&stmts);
    arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements,
            has_comment,
        },
    )
}

fn has_async_keyword(node: Node<'_>, source: &str) -> bool {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if !c.is_named() && node_text_trimmed(c, source) == "async" {
                return true;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    false
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, k: &TsKinds) -> NodeId {
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if is_kind(nid, k.statement_block) || is_kind(nid, k.switch_body) {
        return lower_block(arena, node, source, k);
    }

    if is_kind(nid, k.module) || is_kind(nid, k.internal_module) {
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_ident_child(node, k));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let name_id = name_node.map(|n| n.id());
        let mut kids = Vec::new();
        let mut pending = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c.kind_id(), k.comment) && Some(c.id()) != name_id {
                    lower_top_or_stmt(arena, c, source, k, &mut pending, false, &mut kids);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        kids.extend(pending);
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: extract_ts_decl_modifiers(node, source, k, SyntaxModifiers::NONE),
                is_file_scoped: false,
                children,
            },
        );
    }

    if is_kind(nid, k.import_statement) {
        let imp_source = node
            .child_by_field_name("source")
            .or_else(|| first_child_of_kind_id(node, k.string))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut alias = SourceSlice::EMPTY;
        let mut is_wildcard = false;
        let mut spec_kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named() && !is_kind(cid, k.comment) && !is_kind(cid, k.string) {
                    if is_kind(cid, k.import_clause)
                        && let Some(ns_imp) = first_child_of_kind_id(c, k.namespace_import)
                    {
                        is_wildcard = true;
                        if let Some(id_n) = first_ident_child(ns_imp, k) {
                            alias = ts_node_slice(id_n);
                        }
                    }
                    spec_kids.push(convert_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let specifiers = arena.push_children(&spec_kids);
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias,
                modifiers: extract_uast_modifiers(node, source),
                is_reexport: false,
                is_wildcard,
                specifiers,
            },
        );
    }

    if is_kind(nid, k.export_statement) {
        return lower_export_statement(arena, node, source, k, Vec::new());
    }

    if is_kind(nid, k.class_declaration)
        || is_kind(nid, k.abstract_class_declaration)
        || is_kind(nid, k.class_expr)
        || is_kind(nid, k.interface_declaration)
        || is_kind(nid, k.enum_declaration)
        || is_kind(nid, k.type_alias_declaration)
    {
        return lower_type_decl(arena, node, source, k, Vec::new(), SyntaxModifiers::NONE);
    }

    if is_kind(nid, k.function_declaration)
        || is_kind(nid, k.generator_function_declaration)
        || is_kind(nid, k.method_definition)
        || is_kind(nid, k.method_signature)
        || is_kind(nid, k.abstract_method_signature)
    {
        return lower_function_decl(arena, node, source, k, Vec::new(), SyntaxModifiers::NONE);
    }

    if is_kind(nid, k.public_field_definition)
        || is_kind(nid, k.field_definition)
        || is_kind(nid, k.property_definition)
        || is_kind(nid, k.property_signature)
        || is_kind(nid, k.enum_assignment)
    {
        return lower_member_decl(arena, node, source, k, Vec::new());
    }

    if is_kind(nid, k.lexical_declaration) || is_kind(nid, k.variable_declaration) {
        let mut vars = Vec::new();
        lower_var_decl_list(arena, node, source, k, false, SyntaxModifiers::NONE, &mut vars);
        if vars.len() == 1 {
            return vars[0];
        }
        let items = arena.push_children(&vars);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::Declarations,
                items,
            },
        );
    }

    if is_kind(nid, k.variable_declarator) {
        return lower_variable_declarator(arena, node, source, k, false, SyntaxModifiers::NONE);
    }

    if is_kind(nid, k.formal_parameters) {
        let mut param_ids = Vec::new();
        lower_parameter_list(arena, node, source, k, &mut param_ids);
        let items = arena.push_children(&param_ids);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::Parameters,
                items,
            },
        );
    }

    if is_kind(nid, k.required_parameter)
        || is_kind(nid, k.optional_parameter)
        || is_kind(nid, k.rest_parameter)
    {
        return lower_parameter(arena, node, source, k, Vec::new());
    }

    if is_kind(nid, k.literal_type) {
        return alloc_type_ref(arena, node, k);
    }

    if is_kind(nid, k.decorator) {
        return lower_decorator(arena, node, source, k);
    }

    if is_kind(nid, k.if_statement) {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, k));
        let body = node
            .child_by_field_name("consequence")
            .map(|b| convert_node(arena, b, source, k));
        let else_branch = node.child_by_field_name("alternative").map(|alt| {
            let inner = if is_kind(alt.kind_id(), k.else_clause) {
                alt.named_child(0).unwrap_or(alt)
            } else {
                alt
            };
            convert_node(arena, inner, source, k)
        });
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
                children: NodeRange::EMPTY,
            },
        );
    }

    if k.is_loop_stmt(nid) {
        let is_async = is_kind(nid, k.for_in_statement) && has_async_keyword(node, source);
        let cond_node = node
            .child_by_field_name("condition")
            .or_else(|| node.child_by_field_name("right"));
        let body_node = node.child_by_field_name("body");
        let cond_id = cond_node.map(|n| n.id());
        let body_id = body_node.map(|n| n.id());
        let condition = cond_node.map(|c| convert_node(arena, c, source, k));
        let body = body_node.map(|b| convert_node(arena, b, source, k));
        let mut extra = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named()
                    && !is_kind(c.kind_id(), k.comment)
                    && Some(c.id()) != cond_id
                    && Some(c.id()) != body_id
                {
                    extra.push(convert_node(arena, c, source, k));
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
                is_async,
                condition,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if is_kind(nid, k.switch_statement) {
        let condition = node
            .child_by_field_name("value")
            .map(|c| convert_node(arena, c, source, k));
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, k));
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
                children: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(nid, k.try_statement) {
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, k));
        let mut catches_vec = Vec::new();
        let mut finally_block = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if is_kind(cid, k.catch_clause) {
                    catches_vec.push(convert_node(arena, c, source, k));
                } else if is_kind(cid, k.finally_clause) {
                    finally_block = c.child_by_field_name("body").map(|b| {
                        let bid = convert_node(arena, b, source, k);
                        if let Some(bnode) = arena.nodes.get_mut(bid.index()) {
                            bnode.span = ts_node_span(c);
                        }
                        bid
                    });
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let catches = arena.push_children(&catches_vec);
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
                children: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(nid, k.catch_clause) {
        let exception_type = node
            .child_by_field_name("type")
            .and_then(|t| {
                let raw = node_text_trimmed(t, source);
                let trimmed = raw.strip_prefix(':').unwrap_or(raw).trim();
                if trimmed.is_empty() || trimmed == "any" || trimmed == "unknown" {
                    None
                } else if raw.starts_with(':') {
                    Some(SourceSlice::new(t.start_byte() + 1, t.end_byte()))
                } else {
                    Some(ts_node_slice(t))
                }
            })
            .unwrap_or(SourceSlice::EMPTY);
        let binding = node
            .child_by_field_name("parameter")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let body = node
            .child_by_field_name("body")
            .map(|b| convert_node(arena, b, source, k));
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding,
                body,
            },
        );
    }

    if is_kind(nid, k.with_statement)
        || is_kind(nid, k.throw_statement)
        || is_kind(nid, k.break_statement)
        || is_kind(nid, k.continue_statement)
        || is_kind(nid, k.empty_statement)
        || is_kind(nid, k.expression_statement)
    {
        let cf_kind = if is_kind(nid, k.with_statement) {
            ControlFlowKind::Using
        } else if is_kind(nid, k.throw_statement) {
            ControlFlowKind::Throw
        } else if is_kind(nid, k.break_statement) || is_kind(nid, k.continue_statement) {
            ControlFlowKind::Branch
        } else if is_kind(nid, k.empty_statement) {
            ControlFlowKind::NoOp
        } else {
            ControlFlowKind::Expression
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c.kind_id(), k.comment) {
                    kids.push(convert_node(arena, c, source, k));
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

    if is_kind(nid, k.return_statement) || is_kind(nid, k.yield_expression) {
        let mut expr = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c.kind_id(), k.comment) {
                    expr = Some(convert_node(arena, c, source, k));
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if is_kind(nid, k.call_expression) || is_kind(nid, k.new_expression) {
        let is_new = is_kind(nid, k.new_expression);
        let raw_fn_node = node
            .child_by_field_name("function")
            .or_else(|| node.child_by_field_name("constructor"));
        // tree-sitter-typescript parses `await expr<T>(args)` with `await_expression` inside
        // `call_expression.function` instead of wrapping the call. Normalize to
        // `UnaryExpression("await", CallExpression(expr, args))` so receiver/method and `is_awaited`
        // match `await expr(args)`.
        let mut await_op: Option<SourceSlice> = None;
        let fn_node = if let Some(func) = raw_fn_node
            && !is_new
            && is_kind(func.kind_id(), k.await_expression)
        {
            let mut inner = None;
            let mut op_slice = SourceSlice::EMPTY;
            let mut cursor = func.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.is_named() && !is_kind(c.kind_id(), k.comment) && inner.is_none() {
                        inner = Some(c);
                    } else if !c.is_named() && node_text_trimmed(c, source) == "await" {
                        op_slice = ts_node_slice(c);
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            if inner.is_some() {
                await_op = Some(op_slice);
                inner
            } else {
                raw_fn_node
            }
        } else {
            raw_fn_node
        };
        let (receiver, method) = if let Some(func) = fn_node {
            if is_kind(func.kind_id(), k.member_expression) {
                let recv = func
                    .child_by_field_name("object")
                    .filter(|o| {
                        !is_kind(o.kind_id(), k.non_null_expression)
                            && !is_kind(o.kind_id(), k.meta_property)
                    })
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let meth = func
                    .child_by_field_name("property")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                (recv, meth)
            } else if func.end_byte().saturating_sub(func.start_byte()) <= 128 {
                (SourceSlice::EMPTY, ts_node_slice(func))
            } else {
                (SourceSlice::EMPTY, SourceSlice::EMPTY)
            }
        } else {
            (SourceSlice::EMPTY, SourceSlice::EMPTY)
        };
        let call_kind = if is_new {
            CallSyntaxKind::Constructor
        } else if receiver.is_empty() {
            CallSyntaxKind::Function
        } else {
            CallSyntaxKind::Method
        };
        let callee = fn_node.map(|f| convert_node(arena, f, source, k));
        let mut arg_ids = Vec::new();
        if let Some(args_node) = node.child_by_field_name("arguments") {
            lower_call_arguments(arena, args_node, source, k, &mut arg_ids);
        }
        let arguments = arena.push_children(&arg_ids);
        let call_id = arena.alloc(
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
        if let Some(op_slice) = await_op {
            return arena.alloc(
                span,
                NodePayload::UnaryExpression {
                    operator: op_slice,
                    operand: Some(call_id),
                },
            );
        }
        return call_id;
    }

    if k.is_function_expr(nid) {
        return lower_function_expr(arena, node, source, k, SourceSlice::EMPTY);
    }

    if is_kind(nid, k.assignment_expression) || is_kind(nid, k.augmented_assignment_expression) {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left_node = node.child_by_field_name("left");
        let fallback_name = left_node
            .filter(|l| l.end_byte().saturating_sub(l.start_byte()) <= 128)
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = left_node.map(|c| convert_node(arena, c, source, k));
        let right = node.child_by_field_name("right").map(|c| {
            if k.is_function_expr(c.kind_id()) {
                lower_function_expr(arena, c, source, k, fallback_name)
            } else {
                convert_node(arena, c, source, k)
            }
        });
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator,
                left,
                right,
            },
        );
    }

    if is_kind(nid, k.binary_expression) {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source, k));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, k));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            },
        );
    }

    if is_kind(nid, k.await_expression) {
        let mut operand = None;
        let mut op_slice = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c.kind_id(), k.comment) && operand.is_none() {
                    operand = Some(convert_node(arena, c, source, k));
                } else if !c.is_named() && node_text_trimmed(c, source) == "await" {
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

    if is_kind(nid, k.unary_expression) {
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let operand = node
            .child_by_field_name("argument")
            .map(|c| convert_node(arena, c, source, k));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression { operator, operand },
        );
    }

    if is_kind(nid, k.ternary_expression) {
        let condition = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, k));
        let consequence = node
            .child_by_field_name("consequence")
            .map(|c| convert_node(arena, c, source, k));
        let alternative = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, source, k));
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition,
                consequence,
                alternative,
            },
        );
    }

    if is_kind(nid, k.member_expression) {
        let object = node
            .child_by_field_name("object")
            .map(|o| convert_node(arena, o, source, k));
        let member = node
            .child_by_field_name("property")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::MemberAccessExpression { object, member },
        );
    }

    if is_kind(nid, k.subscript_expression) {
        let object = node
            .child_by_field_name("object")
            .map(|o| convert_node(arena, o, source, k));
        let index = node
            .child_by_field_name("index")
            .map(|idx| convert_node(arena, idx, source, k));
        return arena.alloc(span, NodePayload::IndexExpression { object, index });
    }

    if is_kind(nid, k.as_expression)
        || is_kind(nid, k.satisfies_expression)
        || is_kind(nid, k.type_assertion)
    {
        let expression = node
            .child_by_field_name("expression")
            .or_else(|| node.named_child(0))
            .map(|e| convert_node(arena, e, source, k));
        let target_type = node
            .child_by_field_name("type")
            .map(|t| alloc_type_ref(arena, t, k));
        return arena.alloc(
            span,
            NodePayload::TypeCastExpression {
                expression,
                target_type,
            },
        );
    }

    if is_kind(nid, k.parenthesized_expression) {
        let expression = node.named_child(0).map(|e| convert_node(arena, e, source, k));
        return arena.alloc(span, NodePayload::ParenthesizedExpression { expression });
    }

    if is_kind(nid, k.object) || is_kind(nid, k.array) {
        let col_kind = if is_kind(nid, k.object) {
            CollectionSyntaxKind::Object
        } else {
            CollectionSyntaxKind::Array
        };
        let mut elems = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c.kind_id(), k.comment) {
                    elems.push(convert_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let elements = arena.push_children(&elems);
        return arena.alloc(
            span,
            NodePayload::CollectionExpression {
                kind: col_kind,
                elements,
            },
        );
    }

    if is_kind(nid, k.pair) {
        let key_node = node.child_by_field_name("key");
        let key = key_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let fn_key_name = key_node
            .map(|kn| unquoted_slice(kn, source, k))
            .unwrap_or(SourceSlice::EMPTY);
        let value = node.child_by_field_name("value").map(|v| {
            if k.is_function_expr(v.kind_id()) {
                lower_function_expr(arena, v, source, k, fn_key_name)
            } else {
                convert_node(arena, v, source, k)
            }
        });
        return arena.alloc(span, NodePayload::KeyValueExpression { key, value });
    }

    if is_kind(nid, k.shorthand_property_identifier) {
        let slice = ts_node_slice(node);
        let val = arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: slice,
                role: IdentifierRole::Symbol,
            },
        );
        return arena.alloc(
            span,
            NodePayload::KeyValueExpression {
                key: slice,
                value: Some(val),
            },
        );
    }

    if is_kind(nid, k.jsx_element) || is_kind(nid, k.jsx_self_closing_element) {
        return lower_jsx_element(arena, node, source, k);
    }

    if is_kind(nid, k.template_string) {
        let mut has_sub = false;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && is_kind(c.kind_id(), k.template_substitution) {
                    has_sub = true;
                    break;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        if has_sub {
            let mut parts = Vec::new();
            let mut part_cursor = node.walk();
            if part_cursor.goto_first_child() {
                loop {
                    let c = part_cursor.node();
                    let cid = c.kind_id();
                    if c.is_named() && !is_kind(cid, k.comment) {
                        parts.push(convert_node(arena, c, source, k));
                    }
                    if !part_cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
            let range = arena.push_children(&parts);
            return arena.alloc(span, NodePayload::InterpolatedStringExpression { parts: range });
        }
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(nid, k.string)
        || is_kind(nid, k.string_fragment)
        || is_kind(nid, k.number)
        || is_kind(nid, k.true_lit)
        || is_kind(nid, k.false_lit)
        || is_kind(nid, k.null_lit)
        || is_kind(nid, k.undefined_lit)
        || is_kind(nid, k.regex)
    {
        let lit_kind = if is_kind(nid, k.number) {
            let txt = node_text_trimmed(node, source);
            if txt.contains('.') || txt.contains('e') || txt.contains('E') {
                LiteralSyntaxKind::Float
            } else {
                LiteralSyntaxKind::Integer
            }
        } else if is_kind(nid, k.true_lit) || is_kind(nid, k.false_lit) {
            LiteralSyntaxKind::Boolean
        } else if is_kind(nid, k.null_lit) || is_kind(nid, k.undefined_lit) {
            LiteralSyntaxKind::Null
        } else if is_kind(nid, k.regex) {
            LiteralSyntaxKind::Regex
        } else {
            LiteralSyntaxKind::String
        };
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: lit_kind,
                value: ts_node_slice(node),
            },
        );
    }

    if is_kind(nid, k.identifier)
        || is_kind(nid, k.type_identifier)
        || is_kind(nid, k.property_identifier)
        || is_kind(nid, k.private_property_identifier)
        || is_kind(nid, k.this_kw)
        || is_kind(nid, k.super_kw)
    {
        let role = if is_kind(nid, k.type_identifier) {
            IdentifierRole::Type
        } else if is_kind(nid, k.property_identifier)
            || is_kind(nid, k.private_property_identifier)
        {
            IdentifierRole::Member
        } else if is_kind(nid, k.this_kw) {
            IdentifierRole::SelfRef
        } else if is_kind(nid, k.super_kw) {
            IdentifierRole::SuperRef
        } else {
            IdentifierRole::Symbol
        };
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role,
            },
        );
    }

    if is_kind(nid, k.object_pattern) || is_kind(nid, k.array_pattern) {
        let pkind = if is_kind(nid, k.object_pattern) {
            PatternKind::Object
        } else {
            PatternKind::Array
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && !is_kind(c.kind_id(), k.comment) {
                    kids.push(convert_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::Pattern {
                kind: pkind,
                name: SourceSlice::EMPTY,
                children,
            },
        );
    }

    // Transparent container: recurse into all named children.
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && !is_kind(c.kind_id(), k.comment) {
                kids.push(convert_node(arena, c, source, k));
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

fn lower_jsx_element(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let open = if is_kind(node.kind_id(), k.jsx_element) {
        node.child_by_field_name("open_tag")
            .or_else(|| first_child_of_kind_id(node, k.jsx_opening_element))
    } else {
        Some(node)
    };
    let tag_name = open
        .and_then(|o| o.child_by_field_name("name"))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut attrs = Vec::new();
    if let Some(o) = open {
        let mut oc = o.walk();
        if oc.goto_first_child() {
            loop {
                let c = oc.node();
                if is_kind(c.kind_id(), k.jsx_attribute) {
                    let key = c
                        .named_child(0)
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    let value = c
                        .named_child(1)
                        .map(|v| convert_node(arena, v, source, k));
                    attrs.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::KeyValueExpression { key, value },
                    ));
                }
                if !oc.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    let mut kids = Vec::new();
    if is_kind(node.kind_id(), k.jsx_element) {
        let open_id = open.map(|o| o.id());
        let close_id = node.child_by_field_name("close_tag").map(|c| c.id());
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if c.is_named()
                    && !is_kind(cid, k.comment)
                    && !is_kind(cid, k.jsx_text)
                    && Some(c.id()) != open_id
                    && Some(c.id()) != close_id
                {
                    kids.push(convert_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    let attributes = arena.push_children(&attrs);
    let children = arena.push_children(&kids);
    arena.alloc(
        span,
        NodePayload::UiElement {
            tag_name,
            attributes,
            children,
        },
    )
}

fn lower_function_expr(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
    fallback_name: SourceSlice,
) -> NodeId {
    let span = ts_node_span(node);
    let is_async = has_async_keyword(node, source);
    let name = node
        .child_by_field_name("name")
        .map(ts_node_slice)
        .unwrap_or(fallback_name);
    let mut param_ids = Vec::new();
    if let Some(params_node) = node.child_by_field_name("parameters") {
        lower_parameter_list(arena, params_node, source, k, &mut param_ids);
    } else if let Some(single_param) = node.child_by_field_name("parameter") {
        param_ids.push(lower_parameter(arena, single_param, source, k, Vec::new()));
    }
    let body = node
        .child_by_field_name("body")
        .map(|b| convert_node(arena, b, source, k));
    let parameters = arena.push_children(&param_ids);
    arena.alloc(
        span,
        NodePayload::LambdaExpression {
            name,
            is_async,
            parameters,
            body,
        },
    )
}

fn unquoted_slice(node: Node<'_>, source: &str, k: &TsKinds) -> SourceSlice {
    let raw = ts_node_slice(node);
    if is_kind(node.kind_id(), k.string) {
        let s = raw.as_str(source);
        if s.len() >= 2
            && ((s.starts_with('\'') && s.ends_with('\''))
                || (s.starts_with('"') && s.ends_with('"'))
                || (s.starts_with('`') && s.ends_with('`')))
        {
            return SourceSlice::new(node.start_byte() + 1, node.end_byte() - 1);
        }
    }
    raw
}

fn first_ident_child<'a>(node: Node<'a>, k: &TsKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if is_kind(cid, k.identifier)
                || is_kind(cid, k.type_identifier)
                || is_kind(cid, k.property_identifier)
                || is_kind(cid, k.private_property_identifier)
                || is_kind(cid, k.shorthand_property_identifier)
                || is_kind(cid, k.shorthand_property_identifier_pattern)
                || is_kind(cid, k.this_kw)
                || is_kind(cid, k.super_kw)
            {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_initialized_from_identifier_emits_single_variable_decl() {
        let src = "const f = config => {\n  let result = config;\n  return result;\n};\n";
        let (arena, _root) = parse_ts_to_uast("eslint.config.mjs", src).expect("parse ok");
        let var_names: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::VariableDeclaration { name, .. } => Some(name.as_trimmed(src)),
                _ => None,
            })
            .collect();
        assert_eq!(var_names, vec!["result"]);
    }

    #[test]
    fn function_signature_overload_lowers_params_without_leaking_object_type_members() {
        let src = r#"
export function expectsql(
  query: string,
  assertions: {
    query: Record<string, string>;
    bind: Record<string, unknown>;
  },
): void;
export function expectsql(query: string, assertions: unknown): void {}
"#;
        let (arena, _root) = parse_ts_to_uast("support.ts", src).expect("parse ok");
        let members: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::MemberDeclaration { name, .. } => Some(name.as_trimmed(src)),
                _ => None,
            })
            .collect();
        assert!(
            members.is_empty(),
            "overload parameter object_type must not leak top-level MemberDeclaration, got {members:?}"
        );
        let params: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ParameterDeclaration { name, .. } => Some(name.as_trimmed(src)),
                _ => None,
            })
            .collect();
        assert_eq!(params, vec!["query", "assertions", "query", "assertions"]);
    }

    #[test]
    fn destructuring_default_values_preserve_calls_lambdas_and_literals_without_pair_key_leak() {
        let src = r#"
const {
  exit = code => process.exit(code),
  hours = '00',
  '@babel/eslint-parser': babelExtensions = [],
} = options;
"#;
        let (arena, _root) = parse_ts_to_uast("grace.ts", src).expect("parse ok");
        let calls: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(method.as_trimmed(src)),
                _ => None,
            })
            .collect();
        assert_eq!(calls, vec!["exit"]);

        let string_lits: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value,
                } => Some(value.as_trimmed(src)),
                _ => None,
            })
            .collect();
        assert_eq!(string_lits, vec!["'00'"]);
    }

    #[test]
    fn named_lambdas_propagate_for_pairs_assignments_prototypes_and_class_fields() {
        let src = r#"
exports.default = function (a) { return a; };
module.exports = (b) => b;
Comment.prototype.getItem = function () { return 1; };
MapView.prototype[sym] = function inspect(d) { return d; };
const mig = {
  up: async params => params,
  'on-down': () => {},
};
class Service {
  load = (id) => id;
}
"#;
        let (arena, _root) = parse_ts_to_uast("handlers.js", src).expect("parse ok");
        let lambda_names: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::LambdaExpression { name, .. } => Some(name.as_trimmed(src)),
                _ => None,
            })
            .collect();
        assert_eq!(
            lambda_names,
            vec![
                "exports.default",
                "module.exports",
                "Comment.prototype.getItem",
                "inspect",
                "up",
                "on-down",
                "load",
            ]
        );
    }

    #[test]
    fn construct_type_lowers_rest_parameter() {
        let src = "export type DialectClass = new (...args: any[]) => AbstractDialect;\n";
        let (arena, _root) = parse_ts_to_uast("config.ts", src).expect("parse ok");
        let params: Vec<(&str, ParameterPassingMode)> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ParameterDeclaration {
                    name, passing_mode, ..
                } => Some((name.as_trimmed(src), *passing_mode)),
                _ => None,
            })
            .collect();
        assert_eq!(params, vec![("args", ParameterPassingMode::VariadicArgs)]);
    }

    #[test]
    fn union_string_literal_type_alias_does_not_leak_string_literals() {
        let src = r#"
type MaybeArray<T> = T | T[];
type FieldType = MaybeArray<'string' | 'number' | 'boolean'>;
type Direct = 'alpha' | 'beta';
"#;
        let (arena, _root) = parse_ts_to_uast("useQuery.ts", src).expect("parse ok");
        let lits: Vec<&str> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::LiteralExpression { value, .. } => Some(value.as_trimmed(src)),
                _ => None,
            })
            .collect();
        assert!(
            lits.is_empty(),
            "type alias literal types must not leak LiteralExpression, got {lits:?}"
        );
    }

    #[test]
    fn should_skip_webpack_chunk_bundles() {
        use super::super::TypeScriptParser;
        use ce_parser_sdk::FileParser;

        let p = TypeScriptParser;
        assert!(p.should_skip_file("static/js/main.05accb10.chunk.js"));
        assert!(p.should_skip_file("dist/vendor.chunk.mjs"));
        assert!(p.should_skip_file("dist/vendor.chunk.cjs"));
        assert!(!p.should_skip_file("src/chunk.ts"));
    }

    #[test]
    fn array_type_and_module_directives_are_lowered() {
        let src = "'use server';\nexport async function compute(items: string[]): Promise<void> {}\n";
        let (arena, _root) = parse_ts_to_uast("actions.ts", src).expect("parse ok");
        let has_array = arena.nodes.iter().any(|n| {
            matches!(
                &n.payload,
                NodePayload::TypeReference {
                    kind: TypeRefKind::Array,
                    ..
                }
            )
        });
        assert!(has_array, "expected TypeRefKind::Array for string[]");
        let has_directive = arena.nodes.iter().any(|n| {
            matches!(
                &n.payload,
                NodePayload::BuildProperty { key, value }
                    if arena.slice_trimmed(*key, src) == "directive"
                        && arena.slice_trimmed(*value, src) == "use server"
            )
        });
        assert!(has_directive, "expected BuildProperty directive='use server'");
    }

    #[test]
    fn syntax_errors_populated_only_on_malformed_tsx() {
        let valid = "export function App() { return <div>ok</div>; }\n";
        let (valid_arena, _) = parse_ts_to_uast("App.tsx", valid).expect("parse valid TSX");
        assert!(
            valid_arena.syntax_errors.is_empty(),
            "expected no syntax errors on valid TSX, got {:?}",
            valid_arena.syntax_errors
        );

        let broken = "export function Broken( { return <div>; }\n";
        let (broken_arena, _) = parse_ts_to_uast("Broken.tsx", broken).expect("parse broken TSX");
        assert!(
            !broken_arena.syntax_errors.is_empty(),
            "expected syntax errors on malformed TSX"
        );

        let destructured_fn_type = r#"
import React from 'react';
interface DatatableProps {
  renderTopToolbar?: React.ReactNode | (({ table }) => React.ReactNode);
}
export const DataTable = (_props: DatatableProps) => <div />;
"#;
        let (fn_type_arena, _) =
            parse_ts_to_uast("src/DataTable.tsx", destructured_fn_type).expect("parse DataTable.tsx");
        assert!(
            fn_type_arena.syntax_errors.is_empty(),
            "expected zero syntax errors for untyped destructured arrow fn type in TSX interface, got {:?}",
            fn_type_arena.syntax_errors
        );
        let has_render_member = fn_type_arena.nodes.iter().any(|n| {
            matches!(
                &n.payload,
                NodePayload::MemberDeclaration { name, .. }
                    if fn_type_arena.slice_trimmed(*name, destructured_fn_type) == "renderTopToolbar"
            )
        });
        assert!(has_render_member, "expected renderTopToolbar MemberDeclaration");

        let flow_js = "/* @flow strict */\nexport async function fetchItem(url: string): Promise<string> { return url; }\n";
        let (flow_arena, _) = parse_ts_to_uast("src/local.js", flow_js).expect("parse Flow JS");
        assert!(
            flow_arena.syntax_errors.is_empty(),
            "Flow-annotated .js must parse cleanly, got {:?}",
            flow_arena.syntax_errors
        );

        let ts_quirks = concat!(
            "import data from './contract.json' with { type: 'json' };\n",
            "export const path = String.raw`C:\\path\\to\\unzipped\\users\\x{9}`;\n",
            "export const Email = () => (<><div data-a={`<!--[if mso]>ok<![endif]-->`} /><div data-b=\"<!--[if mso]>end<![endif]-->\" /></>);\n",
            "export class B { accessor(v: boolean) { return v; } }\n",
        );
        let (quirk_arena, _) = parse_ts_to_uast("src/Email.tsx", ts_quirks).expect("parse TS quirks");
        assert!(
            quirk_arena.syntax_errors.is_empty(),
            "upstream TS/TSX quirks must not emit false syntax errors, got {:?}",
            quirk_arena.syntax_errors
        );
    }
}
