use ce_ontology::NodeKind;
use tree_sitter::{Language, Node, Parser, Tree};

use crate::error::{ParseError, ParseResult};
use crate::ir::ExtractedNode;
use crate::parser::ParseContext;

/// Declares a typed `u16` Tree-sitter `kind_id` table resolved once per grammar via
/// `Language::id_for_node_kind`.
///
/// Using numeric `u16` IDs eliminates per-node FFI `CStr` lookups and string comparisons in hot
/// CST walkers while catching grammar typos in unit tests via `unresolved_fields()`.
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

/// Parses `source` using a fresh `tree_sitter::Parser` configured for `language`.
///
/// Enforces a 3-second parse timeout so pathological or minified files can never
/// trigger unbounded GLR error-recovery blowups.
pub fn parse_tree(
    language: &Language,
    source: &str,
    lang_name: &'static str,
) -> ParseResult<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(language)
        .map_err(|e| ParseError::TreeSitter {
            language: lang_name,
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
            language: lang_name,
            message: "parser returned None (timed out or aborted)".to_owned(),
        })
}

/// Returns the zero-copy UTF-8 slice of `source` covered by `node`.
/// Returns `""` if the byte range is out of bounds or not on a UTF-8 boundary.
#[inline]
pub fn node_text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.start_byte()..node.end_byte()).unwrap_or("")
}

/// Returns the trimmed zero-copy UTF-8 slice of `source` covered by `node`.
#[inline]
pub fn node_text_trimmed<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    node_text(node, source).trim()
}

/// Converts a Tree-sitter `Node` byte/row/column range into a zero-copy UAST [`ce_uast::TextSpan`].
#[inline]
pub fn ts_node_span(node: Node<'_>) -> ce_uast::TextSpan {
    let sp = node.start_position();
    let ep = node.end_position();
    ce_uast::TextSpan {
        start_byte: node.start_byte() as u32,
        end_byte: node.end_byte() as u32,
        start_line: sp.row as u32,
        start_col: sp.column as u32,
        end_line: ep.row as u32,
        end_col: ep.column as u32,
    }
}

/// Converts a Tree-sitter `Node` byte range into a zero-copy [`ce_uast::SourceSlice`].
#[inline]
pub fn ts_node_slice(node: Node<'_>) -> ce_uast::SourceSlice {
    ce_uast::SourceSlice::new(node.start_byte(), node.end_byte())
}

/// Returns the 1-based `(start_line, end_line)` for `node`.
#[inline]
pub fn line_range(node: Node<'_>) -> (u32, u32) {
    let start = (node.start_position().row as u32).saturating_add(1);
    let end = (node.end_position().row as u32).saturating_add(1);
    (start, end.max(start))
}

/// Returns the 1-based line count spanned by `node`.
#[inline]
pub fn line_count(node: Node<'_>) -> u32 {
    let (start, end) = line_range(node);
    end.saturating_sub(start).saturating_add(1)
}

/// Returns the 1-based `(line, column)` start position of `node`.
#[inline]
pub fn start_position_1based(node: Node<'_>) -> (u32, u32) {
    let pos = node.start_position();
    (
        (pos.row as u32).saturating_add(1),
        (pos.column as u32).saturating_add(1),
    )
}

/// Returns the zero-copy text of `node.child_by_field_name(field)` if present.
#[inline]
pub fn child_by_field_text<'a>(node: Node<'_>, field: &str, source: &'a str) -> Option<&'a str> {
    node.child_by_field_name(field)
        .map(|n| node_text_trimmed(n, source))
        .filter(|s| !s.is_empty())
}

/// Returns the first direct child of `node` whose `kind_id()` equals `kind_id`.
#[inline]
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
#[inline]
pub fn first_child_of_kind_ids<'a>(node: Node<'a>, kind_ids: &[u16]) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            let id = child.kind_id();
            if id != 0 && kind_ids.contains(&id) {
                return Some(child);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

/// Iterative preorder walk over `root` and all descendants using a `TreeCursor`.
/// Avoids recursion stack overflows on deeply nested ASTs.
pub fn walk_preorder<'a, F>(root: Node<'a>, mut f: F)
where
    F: FnMut(Node<'a>),
{
    let mut cursor = root.walk();
    loop {
        f(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// Iterative preorder walk with subtree pruning.
///
/// If `f(node)` returns `false`, the children of `node` are skipped.
pub fn walk_preorder_pruning<'a, F>(root: Node<'a>, mut f: F)
where
    F: FnMut(Node<'a>) -> bool,
{
    let mut cursor = root.walk();
    loop {
        let descend = f(cursor.node());
        if descend && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// Finds the first descendant (excluding `root` itself) with `kind_id()`.
pub fn find_descendant_of_kind_id<'a>(root: Node<'a>, kind_id: u16) -> Option<Node<'a>> {
    if kind_id == 0 {
        return None;
    }
    let mut cursor = root.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        let n = cursor.node();
        if n.kind_id() == kind_id {
            return Some(n);
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() || cursor.node().id() == root.id() {
                return None;
            }
        }
    }
}

/// Counts the number of lines in `source` (0 for empty string).
#[inline]
pub fn count_lines(source: &str) -> u32 {
    if source.is_empty() {
        return 0;
    }
    let newlines = source.as_bytes().iter().filter(|&&b| b == b'\n').count();
    let extra = usize::from(!source.ends_with('\n'));
    (newlines + extra) as u32
}

/// Builds a standard `File` `ExtractedNode` for `ctx` with `path`, `language`, `line_count`, and `size_bytes`.
pub fn extract_file_node(ctx: &ParseContext<'_>, language: &str) -> ExtractedNode {
    ExtractedNode::new(ctx.file_id(), NodeKind::File, ctx.file_name())
        .with_path(ctx.file_path)
        .with_language(language)
        .with_prop("line_count", count_lines(ctx.source))
        .with_prop("size_bytes", ctx.source.len() as u64)
}
