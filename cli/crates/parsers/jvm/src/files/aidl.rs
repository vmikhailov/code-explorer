//! Pure UAST Android Interface Definition Language (`.aidl`) parser (`ce-parser-jvm`).
//!
//! Parses Android IPC contract definitions:
//! - `package com.example.ipc;` -> `NamespaceDeclaration`
//! - `import com.example.ipc.Data;` -> `ImportDeclaration`
//! - `[oneway] interface IFoo { ... }`, `parcelable Bar;`, `parcelable Bar { ... }`,
//!   `enum Kind { ... }`, `union Payload { ... }` -> `TypeDeclaration`
//! - Interface IPC methods (`[oneway] ReturnType methodName(in Arg a);`) -> `FunctionDeclaration`
//!
//! Zero `std::fs` and zero tree-sitter grammar hacks (standard Java grammars choke on AIDL's
//! `parcelable`, `oneway`, and directional `in`/`out`/`inout` parameter keywords).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, line_span, strip_utf8_bom};
use ce_uast::{
    FunctionSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("aidl");

#[derive(Debug, Default, Clone, Copy)]
pub struct AidlParser;

impl FileParser for AidlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["aidl"]
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        2
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        false
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let (body, bom_len) = strip_utf8_bom(source);
        let mut arena = UastArena::with_capacity((source.len() / 32).max(16));
        let mut top_nodes = Vec::new();
        let mut package_decl: Option<(SourceSlice, TextSpan)> = None;

        parse_aidl_top_level(source, body, bom_len, &mut arena, &mut package_decl, &mut top_nodes);

        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let root_children = if let Some((pkg_slice, pkg_span)) = package_decl {
            let inner = arena.push_children(&top_nodes);
            let ns = arena.alloc(
                pkg_span,
                NodePayload::NamespaceDeclaration {
                    name: pkg_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    is_file_scoped: true,
                    children: inner,
                },
            );
            arena.set_parents(inner, ns);
            arena.push_children(&[ns])
        } else {
            arena.push_children(&top_nodes)
        };

        let doc = arena.alloc(
            doc_span,
            NodePayload::Document {
                children: root_children,
            },
        );
        arena.set_parents(root_children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

struct ActiveType {
    kind: TypeSyntaxKind,
    name: SourceSlice,
    span: TextSpan,
    members: Vec<NodeId>,
    pending_stmt: String,
    pending_start_byte: Option<usize>,
    pending_start_line: u32,
}

fn parse_aidl_top_level(
    source: &str,
    body: &str,
    bom_len: usize,
    arena: &mut UastArena,
    package_decl: &mut Option<(SourceSlice, TextSpan)>,
    top_nodes: &mut Vec<NodeId>,
) {
    let mut in_block_comment = false;
    let mut brace_depth: usize = 0;
    let mut active_type: Option<ActiveType> = None;
    let mut offset = bom_len;

    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let line_0 = line_idx as u32;
        let cleaned = strip_comments(raw_line, &mut in_block_comment);
        let trimmed = cleaned.trim();
        let line_off = offset;
        offset += raw_line.len();

        if trimmed.is_empty() {
            continue;
        }

        if brace_depth == 0 {
            if let Some(pkg) = parse_directive_target(trimmed, "package") {
                if let Some(slice) = slice_token_in_line(source, line_off, raw_line, pkg) {
                    *package_decl = Some((slice, line_span(line_off, line_off + raw_line.len(), line_0)));
                }
                continue;
            }
            if let Some(imp) = parse_directive_target(trimmed, "import") {
                if let Some(slice) = slice_token_in_line(source, line_off, raw_line, imp) {
                    let span = line_span(line_off, line_off + raw_line.len(), line_0);
                    let id = arena.alloc(
                        span,
                        NodePayload::ImportDeclaration {
                            source: slice,
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: imp.ends_with(".*"),
                            specifiers: NodeRange::EMPTY,
                        },
                    );
                    top_nodes.push(id);
                }
                continue;
            }
            if let Some((kind, name_str)) = parse_type_header(trimmed) {
                let name_slice = slice_token_in_line(source, line_off, raw_line, name_str)
                    .unwrap_or_else(|| arena.intern_str(name_str));
                let span = line_span(line_off, line_off + raw_line.len(), line_0);
                let opens = count_braces(trimmed);
                if opens.0 > opens.1 {
                    brace_depth = opens.0 - opens.1;
                    active_type = Some(ActiveType {
                        kind,
                        name: name_slice,
                        span,
                        members: Vec::new(),
                        pending_stmt: String::new(),
                        pending_start_byte: None,
                        pending_start_line: line_0,
                    });
                } else {
                    let tid = arena.alloc(
                        span,
                        NodePayload::TypeDeclaration {
                            kind,
                            name: name_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations: NodeRange::EMPTY,
                            base_types: NodeRange::EMPTY,
                            members: NodeRange::EMPTY,
                        },
                    );
                    top_nodes.push(tid);
                }
                continue;
            }
        } else if let Some(ref mut ty) = active_type {
            let (opens, closes) = count_braces(trimmed);
            let at_member_level = brace_depth == 1 && opens == 0;
            if at_member_level && ty.kind == TypeSyntaxKind::Interface {
                collect_interface_member(source, line_off, line_0, trimmed, ty, arena);
            }
            brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
            if brace_depth == 0 {
                ty.span.end_byte = (line_off + raw_line.len()) as u32;
                ty.span.end_line = line_0;
                if let Some(finished) = active_type.take() {
                    let mrange = arena.push_children(&finished.members);
                    let tid = arena.alloc(
                        finished.span,
                        NodePayload::TypeDeclaration {
                            kind: finished.kind,
                            name: finished.name,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations: NodeRange::EMPTY,
                            base_types: NodeRange::EMPTY,
                            members: mrange,
                        },
                    );
                    arena.set_parents(mrange, tid);
                    top_nodes.push(tid);
                }
            }
        }
    }

    if let Some(finished) = active_type.take() {
        let mrange = arena.push_children(&finished.members);
        let tid = arena.alloc(
            finished.span,
            NodePayload::TypeDeclaration {
                kind: finished.kind,
                name: finished.name,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members: mrange,
            },
        );
        arena.set_parents(mrange, tid);
        top_nodes.push(tid);
    }
}

fn collect_interface_member(
    source: &str,
    line_off: usize,
    line_0: u32,
    trimmed: &str,
    ty: &mut ActiveType,
    arena: &mut UastArena,
) {
    let stmt_part = trimmed.trim_end_matches('}').trim();
    if stmt_part.is_empty() {
        return;
    }
    if ty.pending_start_byte.is_none() {
        ty.pending_start_byte = Some(line_off);
        ty.pending_start_line = line_0;
    }
    if !ty.pending_stmt.is_empty() {
        ty.pending_stmt.push(' ');
    }
    ty.pending_stmt.push_str(stmt_part);

    if stmt_part.ends_with(';') {
        let full_stmt = std::mem::take(&mut ty.pending_stmt);
        let start_b = ty.pending_start_byte.take().unwrap_or(line_off);
        let start_l = ty.pending_start_line;
        if let Some(method_name) = extract_method_name(&full_stmt) {
            let name_slice = arena.intern_str(method_name);
            let span = TextSpan {
                start_byte: start_b as u32,
                end_byte: (line_off + trimmed.len()).min(source.len()) as u32,
                start_line: start_l,
                start_col: 0,
                end_line: line_0,
                end_col: 0,
            };
            let fid = arena.alloc(
                span,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Method,
                    name: name_slice,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: None,
                },
            );
            ty.members.push(fid);
        }
    }
}

fn parse_directive_target<'a>(trimmed: &'a str, kw: &str) -> Option<&'a str> {
    let rest = trimmed.strip_prefix(kw)?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let target = rest.trim().trim_end_matches(';').trim();
    (!target.is_empty()).then_some(target)
}

fn parse_type_header(trimmed: &str) -> Option<(TypeSyntaxKind, &str)> {
    let mut rest = trimmed;
    loop {
        rest = rest.trim_start();
        if let Some(after_at) = rest.strip_prefix('@') {
            rest = skip_annotation(after_at);
            continue;
        }
        if let Some(after) = strip_keyword(rest, "oneway")
            .or_else(|| strip_keyword(rest, "public"))
            .or_else(|| strip_keyword(rest, "private"))
        {
            rest = after;
            continue;
        }
        break;
    }

    let (kind, after_kw) = if let Some(r) = strip_keyword(rest, "interface") {
        (TypeSyntaxKind::Interface, r)
    } else if let Some(r) = strip_keyword(rest, "parcelable") {
        (TypeSyntaxKind::Struct, r)
    } else if let Some(r) = strip_keyword(rest, "enum") {
        (TypeSyntaxKind::Enum, r)
    } else {
        let r = strip_keyword(rest, "union")?;
        (TypeSyntaxKind::Struct, r)
    };

    let name = after_kw
        .trim_start()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .next()
        .unwrap_or("");
    let simple = name.rsplit('.').next().unwrap_or(name);
    (!simple.is_empty()).then_some((kind, simple))
}

fn strip_keyword<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(kw)?;
    rest.starts_with(char::is_whitespace).then_some(rest)
}

fn skip_annotation(after_at: &str) -> &str {
    let bytes = after_at.as_bytes();
    let mut i = 0;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
    {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'(' {
        let mut depth = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'(' {
                depth += 1;
            } else if bytes[i] == b')' {
                depth -= 1;
                if depth == 0 {
                    i += 1;
                    break;
                }
            }
            i += 1;
        }
    }
    &after_at[i..]
}

fn extract_method_name(stmt: &str) -> Option<&str> {
    let trimmed = stmt.trim();
    if trimmed.starts_with("const ") || trimmed.starts_with("parcelable ") {
        return None;
    }
    let paren = trimmed.find('(')?;
    let before = trimmed[..paren].trim_end();
    let name = before
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()
        .unwrap_or("");
    if name.is_empty() || matches!(name, "if" | "for" | "while" | "switch" | "catch") {
        return None;
    }
    Some(name)
}

fn strip_comments(line: &str, in_block: &mut bool) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < bytes.len() {
        if *in_block {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *in_block = true;
            i += 2;
            continue;
        }
        let ch = line[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn count_braces(s: &str) -> (usize, usize) {
    let mut opens = 0;
    let mut closes = 0;
    for b in s.bytes() {
        match b {
            b'{' => opens += 1,
            b'}' => closes += 1,
            _ => {}
        }
    }
    (opens, closes)
}

fn slice_token_in_line(
    source: &str,
    line_off: usize,
    raw_line: &str,
    token: &str,
) -> Option<SourceSlice> {
    let pos = raw_line.find(token)?;
    let abs = line_off + pos;
    (abs + token.len() <= source.len()).then_some(SourceSlice::new(abs, abs + token.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_android_aidl_interface_and_parcelable() {
        let src = r#"
/* License header */
package com.bitwarden.authenticatorbridge;

import com.bitwarden.authenticatorbridge.IAuthenticatorBridgeServiceCallback;
import com.bitwarden.authenticatorbridge.model.SymmetricEncryptionKeyFingerprintData;

parcelable SymmetricEncryptionKeyFingerprintData;

@VintfStability
interface IAuthenticatorBridgeService {
    String getVersionNumber();
    boolean checkSymmetricEncryptionKeyFingerprint(
        in SymmetricEncryptionKeyFingerprintData symmetricKeyFingerprint
    );
    oneway void registerBridgeServiceCallback(
        in IAuthenticatorBridgeServiceCallback callback
    );
    const int BRIDGE_VERSION = 1;
}
"#;
        let ctx = ParseContext::new(
            "authenticatorbridge/src/main/aidl/com/bitwarden/IAuthenticatorBridgeService.aidl",
            src,
        );
        let (arena, root) = AidlParser.parse_to_uast(&ctx).expect("parses AIDL");

        assert_eq!(arena.all_imports.len(), 2);
        assert_eq!(arena.all_types.len(), 2);
        assert_eq!(arena.all_functions.len(), 3);

        let fn_names: Vec<&str> = arena
            .all_functions
            .iter()
            .filter_map(|&id| match arena.get(id)?.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_trimmed(name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(
            fn_names,
            vec![
                "getVersionNumber",
                "checkSymmetricEncryptionKeyFingerprint",
                "registerBridgeServiceCallback"
            ]
        );
        let _ = root;
    }
}
