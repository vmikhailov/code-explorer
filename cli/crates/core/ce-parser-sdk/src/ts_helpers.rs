use std::sync::LazyLock;

use ce_uast::{SourceSlice, SyntaxModifiers, TextSpan};
use rustc_hash::FxHashMap;
use tree_sitter::{Language, Node, Parser, Tree};

use crate::error::{ParseError, ParseResult};

/// Declares a typed `u16` Tree-sitter `kind_id` table resolved once per grammar via
/// `Language::id_for_node_kind`.
#[macro_export]
macro_rules! define_node_kinds {
    (
        $(#[$meta:meta])*
        $vis:vis struct $Name:ident {
            $( $field:ident => $kind_str:literal ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy)]
        $vis struct $Name {
            $( $vis $field: u16, )*
        }

        impl $Name {
            pub fn from_language(lang: &::tree_sitter::Language) -> Self {
                Self {
                    $( $field: lang.id_for_node_kind($kind_str, true), )*
                }
            }

            /// Returns field names that resolved to `0` (absent in `lang`).
            pub fn unresolved_fields(&self) -> ::std::vec::Vec<&'static str> {
                let mut missing = ::std::vec::Vec::new();
                $(
                    if self.$field == 0 {
                        missing.push(stringify!($field));
                    }
                )*
                missing
            }
        }
    };
    (
        $(#[$meta:meta])*
        $vis:vis struct $Name:ident {
            named { $( $nfield:ident => $nstr:literal ),* $(,)? }
            anon { $( $afield:ident => $astr:literal ),* $(,)? }
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy)]
        $vis struct $Name {
            $( $vis $nfield: u16, )*
            $( $vis $afield: u16, )*
        }

        impl $Name {
            pub fn from_language(lang: &::tree_sitter::Language) -> Self {
                Self {
                    $( $nfield: lang.id_for_node_kind($nstr, true), )*
                    $( $afield: lang.id_for_node_kind($astr, false), )*
                }
            }

            /// Returns field names that resolved to `0` (absent in `lang`).
            pub fn unresolved_fields(&self) -> ::std::vec::Vec<&'static str> {
                let mut missing = ::std::vec::Vec::new();
                $(
                    if self.$nfield == 0 {
                        missing.push(stringify!($nfield));
                    }
                )*
                $(
                    if self.$afield == 0 {
                        missing.push(stringify!($afield));
                    }
                )*
                missing
            }
        }
    };
}

/// Returns `true` if `kind_id != 0` and `node.kind_id() == kind_id`.
#[inline]
pub fn is_kind(node: Node<'_>, kind_id: u16) -> bool {
    kind_id != 0 && node.kind_id() == kind_id
}

/// Parses `source` using a fresh `tree_sitter::Parser` with a 10-second parse timeout.
pub fn parse_tree(
    language: &Language,
    source: &str,
    parser_name: &'static str,
) -> ParseResult<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(language)
        .map_err(|e| ParseError::TreeSitter {
            parser: parser_name,
            message: e.to_string(),
        })?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let bytes = source.as_bytes();
    let has_utf8_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
    // Check the deadline on every progress tick rather than masking every 1024 ticks:
    // pathological small files with exponential GLR ambiguity (e.g. 40 chained `*`
    // pointer declarators in C++) can spend minutes per byte advance without ever
    // reaching 1024 ticks.
    let mut cb = |_: &tree_sitter::ParseState| std::time::Instant::now() >= deadline;
    let opts = tree_sitter::ParseOptions::new().progress_callback(&mut cb);
    parser
        .parse_with_options(
            &mut |byte_idx, _| {
                if has_utf8_bom && byte_idx < 3 {
                    &b"   "[byte_idx..]
                } else {
                    bytes.get(byte_idx..).unwrap_or(&[])
                }
            },
            None,
            Some(opts),
        )
        .ok_or_else(|| ParseError::TreeSitter {
            parser: parser_name,
            message: "parser returned None (timed out or aborted)".to_owned(),
        })
}

/// Returns the zero-copy UTF-8 slice of `source` covered by `node`.
#[inline]
pub fn node_text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.start_byte()..node.end_byte()).unwrap_or("")
}

/// Returns the trimmed zero-copy UTF-8 slice of `source` covered by `node`.
#[inline]
pub fn node_text_trimmed<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    node_text(node, source).trim()
}

/// Converts a Tree-sitter `Node` byte/row/column range into a zero-copy UAST [`TextSpan`].
#[inline]
pub fn ts_node_span(node: Node<'_>) -> TextSpan {
    let sp = node.start_position();
    let ep = node.end_position();
    TextSpan {
        start_byte: node.start_byte() as u32,
        end_byte: node.end_byte() as u32,
        start_line: sp.row as u32,
        start_col: sp.column as u32,
        end_line: ep.row as u32,
        end_col: ep.column as u32,
    }
}

/// Converts a Tree-sitter `Node` byte range into a zero-copy [`SourceSlice`].
#[inline]
pub fn ts_node_slice(node: Node<'_>) -> SourceSlice {
    SourceSlice::new(node.start_byte(), node.end_byte())
}

/// Returns the first direct child of `node` whose `kind_id() == kind_id`.
pub fn first_child_of_kind_id<'a>(node: Node<'a>, kind_id: u16) -> Option<Node<'a>> {
    if kind_id == 0 {
        return None;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            if child.kind_id() == kind_id {
                return Some(child);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

/// Returns the first direct child of `node` whose `kind_id()` is in `kind_ids`.
pub fn first_child_of_kind_ids<'a>(node: Node<'a>, kind_ids: &[u16]) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid != 0 && kind_ids.contains(&cid) {
                return Some(child);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

/// Extracts [`SyntaxModifiers`] from a Tree-sitter declaration node's direct modifier tokens
/// and modifier subtrees (`modifier`, `visibility_modifier`, `accessibility_modifier`),
/// matching C# `TreeSitterSyntaxBuilder`.
pub fn extract_uast_modifiers(node: Node<'_>, source: &str) -> SyntaxModifiers {
    let mut mods = SyntaxModifiers::NONE;
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return mods;
    }
    loop {
        let c = cursor.node();
        let kind = c.kind();
        if !c.is_named() {
            apply_unnamed_modifier_token(&mut mods, kind);
        } else if matches!(kind, "modifier" | "visibility_modifier" | "accessibility_modifier") {
            let txt = node_text_trimmed(c, source);
            apply_named_modifier_token(&mut mods, txt);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    mods
}

struct ModifierTables {
    unnamed: FxHashMap<&'static str, SyntaxModifiers>,
    named: FxHashMap<&'static str, SyntaxModifiers>,
}

static MODIFIER_TABLES: LazyLock<ModifierTables> = LazyLock::new(|| {
    let mut unnamed = FxHashMap::default();
    let mut named = FxHashMap::default();
    for line in include_str!("modifier_tokens.txt").lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((kw, spec)) = line.split_once('=') {
            let (bit_str, scope) = spec.split_once(':').unwrap_or((spec, ""));
            if let Ok(bit) = bit_str.trim().parse::<u32>()
                && bit < 32
            {
                let flag = SyntaxModifiers(1u32 << bit);
                let key = kw.trim();
                named.insert(key, flag);
                if scope != "named" {
                    unnamed.insert(key, flag);
                }
            }
        }
    }
    ModifierTables { unnamed, named }
});

fn apply_unnamed_modifier_token(mods: &mut SyntaxModifiers, tok: &str) {
    if let Some(&flag) = MODIFIER_TABLES.unnamed.get(tok) {
        mods.0 |= flag.0;
    }
}

fn apply_named_modifier_token(mods: &mut SyntaxModifiers, tok: &str) {
    if tok.starts_with("pub(") {
        mods.0 |= SyntaxModifiers::INTERNAL.0;
        return;
    }
    if let Some(&flag) = MODIFIER_TABLES.named.get(tok) {
        mods.0 |= flag.0;
    }
}

/// Collects `(line, col, snippet)` tuples (1-based line and column) for every `ERROR` or
/// `MISSING` CST node in `tree`. Only descends along branches where `has_error()` is true.
pub fn collect_tree_syntax_errors(tree: &Tree, source: &str) -> Vec<(u32, u32, String)> {
    const MAX_ERRORS: usize = 64;
    let root = tree.root_node();
    if !root.has_error() {
        return Vec::new();
    }

    let mut errors = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if errors.len() >= MAX_ERRORS {
            break;
        }
        if node.is_error() || node.is_missing() {
            let pos = node.start_position();
            let line = pos.row as u32 + 1;
            let col = pos.column as u32 + 1;
            let snippet = if node.is_missing() {
                let expected = node.kind().trim();
                if expected.is_empty() {
                    "Missing syntax token".to_owned()
                } else {
                    format!("Missing expected '{expected}'")
                }
            } else {
                let raw = source.get(node.start_byte()..node.end_byte()).unwrap_or("");
                let clean = format_syntax_error_snippet(raw, 80);
                if clean.is_empty() {
                    "Syntax error".to_owned()
                } else {
                    format!("Syntax error near '{clean}'")
                }
            };
            errors.push((line, col, snippet));
            continue;
        }
        if node.has_error() {
            let mut cursor = node.walk();
            let children: Vec<Node<'_>> = node.children(&mut cursor).collect();
            for child in children.into_iter().rev() {
                if child.has_error() || child.is_error() || child.is_missing() {
                    stack.push(child);
                }
            }
        }
    }
    errors
}

fn format_syntax_error_snippet(raw: &str, max_chars: usize) -> String {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_else(|| raw.trim());
    let mut out = String::with_capacity(first_line.len().min(max_chars));
    let mut chars_written = 0usize;
    let mut prev_ws = false;
    for ch in first_line.chars() {
        if chars_written >= max_chars {
            out.push_str("...");
            break;
        }
        if ch.is_control() {
            if matches!(ch, '\t' | '\n' | '\r') {
                if !prev_ws && !out.is_empty() {
                    out.push(' ');
                    chars_written += 1;
                    prev_ws = true;
                }
            } else {
                let esc = format!("\\x{:02x}", ch as u32);
                out.push_str(&esc);
                chars_written += esc.len();
                prev_ws = false;
            }
        } else if ch.is_whitespace() {
            if !prev_ws && !out.is_empty() {
                out.push(' ');
                chars_written += 1;
                prev_ws = true;
            }
        } else {
            out.push(ch);
            chars_written += 1;
            prev_ws = false;
        }
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_token_tables_preserve_all_syntax_modifier_bits() {
        let named_cases = [
            ("public", SyntaxModifiers::PUBLIC),
            ("pub", SyntaxModifiers::PUBLIC),
            ("private", SyntaxModifiers::PRIVATE),
            ("protected", SyntaxModifiers::PROTECTED),
            ("internal", SyntaxModifiers::INTERNAL),
            ("pub(crate)", SyntaxModifiers::INTERNAL),
            ("static", SyntaxModifiers::STATIC),
            ("abstract", SyntaxModifiers::ABSTRACT),
            ("virtual", SyntaxModifiers::VIRTUAL),
            ("override", SyntaxModifiers::OVERRIDE),
            ("sealed", SyntaxModifiers::SEALED),
            ("final", SyntaxModifiers::SEALED),
            ("readonly", SyntaxModifiers::READONLY),
            ("const", SyntaxModifiers::CONST),
            ("async", SyntaxModifiers::ASYNC),
            ("unsafe", SyntaxModifiers::UNSAFE),
            ("extern", SyntaxModifiers::EXTERN),
            ("partial", SyntaxModifiers::PARTIAL),
            ("mut", SyntaxModifiers::MUTABLE),
            ("export", SyntaxModifiers::EXPORT),
            ("default", SyntaxModifiers::DEFAULT),
        ];
        for (tok, expected) in named_cases {
            let mut mods = SyntaxModifiers::NONE;
            apply_named_modifier_token(&mut mods, tok);
            assert_eq!(mods, expected, "named modifier mismatch for `{tok}`");
        }

        let mut unnamed = SyntaxModifiers::NONE;
        apply_unnamed_modifier_token(&mut unnamed, "public");
        apply_unnamed_modifier_token(&mut unnamed, "async");
        apply_unnamed_modifier_token(&mut unnamed, "abstract");
        assert_eq!(unnamed, SyntaxModifiers::PUBLIC.union(SyntaxModifiers::ASYNC));
    }
}
