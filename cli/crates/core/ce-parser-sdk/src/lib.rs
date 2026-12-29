//! Pure syntax-layer SDK for CodeExplorer file and project parsers (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `rustc-hash`, `thiserror`, and an optional `tree-sitter` helper feature.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any language grammar.
//! - Every [`FileParser`] and [`ProjectParser`] produces strictly `(UastArena, NodeId)`.

pub mod error;
pub mod helpers;
pub mod registry;
pub mod traits;
#[cfg(feature = "tree-sitter")]
pub mod ts_helpers;

pub use ce_uast;
pub use error::{ParseError, ParseResult};
pub use helpers::{
    CommentMaskOptions, alloc_call_expression, alloc_call_with_string_args,
    alloc_string_literal_arg, inner_balanced_range, mask_c_comments_and_strings,
    mask_c_comments_and_strings_with_options, scan_ident_calls, skip_balanced,
};
pub use registry::ParserRegistry;
pub use traits::{
    ExtractionContext, ExtractionPolicy, FileParser, MAX_EMBED_DEPTH, ParseContext, ParserId,
    PlatformPlugin, ProjectParser, is_default_skipped_file, is_generic_test_dir,
    is_git_symlink_stub, is_scaffold_template_path, is_test_file_path,
    is_unexpanded_template_source, line_span, strip_utf8_bom, subslice_offset,
};
#[cfg(feature = "tree-sitter")]
pub use ts_helpers::{
    collect_tree_syntax_errors, extract_uast_modifiers, first_child_of_kind_id,
    first_child_of_kind_ids, is_kind, node_text, node_text_trimmed, parse_tree, ts_node_slice,
    ts_node_span,
};
