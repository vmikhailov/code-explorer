use ce_uast::{SourceSlice, SyntaxModifiers, TextSpan};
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

/// Parses `source` using a fresh `tree_sitter::Parser` with a 3-second parse timeout.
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
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let bytes = source.as_bytes();
    let mut cb = |_: &tree_sitter::ParseState| std::time::Instant::now() >= deadline;
    let opts = tree_sitter::ParseOptions::new().progress_callback(&mut cb);
    parser
        .parse_with_options(
            &mut |byte_idx, _| bytes.get(byte_idx..).unwrap_or(&[]),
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

fn apply_unnamed_modifier_token(mods: &mut SyntaxModifiers, tok: &str) {
    let flag = match tok {
        "const" => SyntaxModifiers::CONST,
        "readonly" => SyntaxModifiers::READONLY,
        "mut" => SyntaxModifiers::MUTABLE,
        "static" => SyntaxModifiers::STATIC,
        "public" | "pub" => SyntaxModifiers::PUBLIC,
        "private" => SyntaxModifiers::PRIVATE,
        "protected" => SyntaxModifiers::PROTECTED,
        "internal" => SyntaxModifiers::INTERNAL,
        "async" => SyntaxModifiers::ASYNC,
        "export" => SyntaxModifiers::EXPORT,
        "default" => SyntaxModifiers::DEFAULT,
        _ => SyntaxModifiers::NONE,
    };
    mods.0 |= flag.0;
}

fn apply_named_modifier_token(mods: &mut SyntaxModifiers, tok: &str) {
    let flag = match tok {
        "const" => SyntaxModifiers::CONST,
        "readonly" => SyntaxModifiers::READONLY,
        "mut" => SyntaxModifiers::MUTABLE,
        "static" => SyntaxModifiers::STATIC,
        "public" | "pub" => SyntaxModifiers::PUBLIC,
        "private" => SyntaxModifiers::PRIVATE,
        "protected" => SyntaxModifiers::PROTECTED,
        "internal" => SyntaxModifiers::INTERNAL,
        "async" => SyntaxModifiers::ASYNC,
        "abstract" => SyntaxModifiers::ABSTRACT,
        "virtual" => SyntaxModifiers::VIRTUAL,
        "override" => SyntaxModifiers::OVERRIDE,
        "sealed" | "final" => SyntaxModifiers::SEALED,
        "partial" => SyntaxModifiers::PARTIAL,
        "extern" => SyntaxModifiers::EXTERN,
        "unsafe" => SyntaxModifiers::UNSAFE,
        "export" => SyntaxModifiers::EXPORT,
        "default" => SyntaxModifiers::DEFAULT,
        s if s.starts_with("pub(") => SyntaxModifiers::INTERNAL,
        _ => SyntaxModifiers::NONE,
    };
    mods.0 |= flag.0;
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
                "<missing>".to_owned()
            } else {
                let raw = source.get(node.start_byte()..node.end_byte()).unwrap_or("");
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    "<error>".to_owned()
                } else {
                    trimmed.chars().take(120).collect()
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
