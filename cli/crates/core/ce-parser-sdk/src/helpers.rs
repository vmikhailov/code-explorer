//! Pure lexical and UAST construction helpers shared across language parser crates.
//!
//! Strictly syntax-level utilities with zero semantic or ontology dependencies.

use ce_uast::{
    CallSyntaxKind, CallValueSemantics, LiteralSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, TextSpan, UastArena,
};

/// Options controlling [`mask_c_comments_and_strings_with_options`].
#[derive(Debug, Clone, Copy, Default)]
pub struct CommentMaskOptions {
    /// Mask D-style nested `/+ ... +/` block comments.
    pub nested_plus_comments: bool,
    /// Mask backtick-delimited raw strings (no backslash escapes inside `` `...` ``).
    pub backtick_strings: bool,
}

/// Replaces C-style comments (`// ...`, `/* ... */`) and quoted strings (`"..."`, `'...'`) with
/// ASCII spaces while preserving newlines and exact byte offsets.
pub fn mask_c_comments_and_strings(src: &str) -> String {
    mask_c_comments_and_strings_with_options(src, CommentMaskOptions::default())
}

/// Replaces C-style comments and strings with ASCII spaces according to `opts`, preserving
/// newlines and exact byte offsets.
pub fn mask_c_comments_and_strings_with_options(src: &str, opts: CommentMaskOptions) -> String {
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
        if opts.nested_plus_comments && bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'+') {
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
        let is_quote = bytes[i] == b'"'
            || bytes[i] == b'\''
            || (opts.backtick_strings && bytes[i] == b'`');
        if is_quote {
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

/// Returns the inner byte range `(open + 1, end)` of a balanced delimiter pair, stripping the
/// trailing `close_byte` when present.
#[inline]
pub fn inner_balanced_range(
    bytes: &[u8],
    open: usize,
    close: usize,
    close_byte: u8,
) -> (usize, usize) {
    let start = open + 1;
    if close > start && bytes.get(close - 1) == Some(&close_byte) {
        (start, close - 1)
    } else {
        (start, close.max(start))
    }
}

/// Advances from `start` (positioned on `open`) past the matching `close` byte within `..end`.
pub fn skip_balanced(bytes: &[u8], start: usize, end: usize, open: u8, close: u8) -> usize {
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

/// Allocates a positional `Argument` node wrapping a string `LiteralExpression`.
pub fn alloc_string_literal_arg(arena: &mut UastArena, span: TextSpan, value: &str) -> NodeId {
    let vs = arena.intern_str(value);
    let lit = arena.alloc(
        span,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: vs,
        },
    );
    let arg = arena.alloc(
        span,
        NodePayload::Argument {
            name: SourceSlice::EMPTY,
            expression: Some(lit),
        },
    );
    arena.set_parent(lit, arg);
    arg
}

/// Allocates a `CallExpression` (`Function` when `receiver` is empty, otherwise `Method`) and
/// parents all `arg_ids` to it.
pub fn alloc_call_expression(
    arena: &mut UastArena,
    span: TextSpan,
    receiver: &str,
    method: &str,
    arg_ids: &[NodeId],
) -> NodeId {
    let arg_range = if arg_ids.is_empty() {
        NodeRange::EMPTY
    } else {
        arena.push_children(arg_ids)
    };
    let rs = if receiver.is_empty() {
        SourceSlice::EMPTY
    } else {
        arena.intern_str(receiver)
    };
    let ms = arena.intern_str(method);
    let call = arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: if receiver.is_empty() {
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
    if !arg_ids.is_empty() {
        arena.set_parents(arg_range, call);
    }
    call
}

/// Convenience wrapper allocating a `CallExpression` whose arguments are string literals.
pub fn alloc_call_with_string_args(
    arena: &mut UastArena,
    span: TextSpan,
    receiver: &str,
    method: &str,
    args: &[&str],
) -> NodeId {
    let mut arg_ids = Vec::with_capacity(args.len());
    for &a in args {
        arg_ids.push(alloc_string_literal_arg(arena, span, a));
    }
    alloc_call_expression(arena, span, receiver, method, &arg_ids)
}

/// Scans `code` outside quoted strings for `ident(...)` or `recv.meth(...)` calls and invokes
/// `on_call` with each allocated `CallExpression` (zero arguments).
pub fn scan_ident_calls(
    code: &str,
    span: TextSpan,
    arena: &mut UastArena,
    allow_space_before_paren: bool,
    extra_sep: Option<u8>,
    skip_ident: impl Fn(&str) -> bool,
    mut on_call: impl FnMut(NodeId),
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
                && (bytes[i].is_ascii_alphanumeric()
                    || bytes[i] == b'_'
                    || bytes[i] == b'.'
                    || extra_sep == Some(bytes[i]))
            {
                i += 1;
            }
            let ident = &code[start..i];
            let mut j = i;
            if allow_space_before_paren {
                while j < bytes.len() && bytes[j] == b' ' {
                    j += 1;
                }
            }
            if j < bytes.len() && bytes[j] == b'(' && !ident.is_empty() && !skip_ident(ident) {
                let split = match extra_sep {
                    Some(sep) => ident.rsplit_once(['.', sep as char]),
                    None => ident.rsplit_once('.'),
                };
                let (recv, meth) = match split {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                if !meth.is_empty() {
                    let call = alloc_call_expression(arena, span, recv, meth, &[]);
                    on_call(call);
                }
            }
            continue;
        }
        i += 1;
    }
}
