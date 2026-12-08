//! Legacy Wave 2–4 parser shim crate (`docs/architecture/parser-architecture.md`).
//!
//! All pure semantics types (`ParsedFile`, `ExtractedNode`, `ExtensionRegistry`, `ids`, `sql`,
//! `uri`, `param_catalog`, `ast_common`) now live in `ce-semantics` (zero `tree-sitter`), and
//! all pure syntax traits (`FileParser`, `ProjectParser`, `PlatformPlugin`, `ParserId`) live in
//! `ce-parser-sdk` (zero `ce-ontology`). This crate re-exports them while Wave 2–4 platforms
//! migrate to `parsers/<platform>` + `ce-semantics`.

pub mod error;
pub mod parser;
pub mod project_detector;
pub mod ts_helpers;
pub mod uast_bridge;
pub mod uast_extractor;

pub use ce_ontology::{CallLiteralRole, NodeKind, RelationshipKind};
pub use ce_parser_sdk::extract_uast_modifiers;
pub use ce_semantics::{
    BaseTypeRule, BaseTypeSite, BaseTypeTarget, CallArg, CallSite, CallSliceSignal, DataStoreRule,
    DeclarativeExtension, DecoratorAction, DecoratorRule, DecoratorSite, EntitySetRule,
    ExtensionRegistry, ExtractedEdge, ExtractedNode, FileSemantics, FnParamSignal, HttpRouteRule,
    LanguageSemanticProfile, MemberTypeSite, MessagingRule, MethodConventionRule, MethodSite,
    OutboundHttpRule, ParameterNature, ParsedFile, SemanticContext, SqlSinkRule, SqlTableOp,
    UnresolvedRef, apply_uast_scope_metrics, ast_common, bounded_initializer_text,
    classify_call_literal_role, classify_call_literal_role_generic, classify_raw_variable,
    classify_sql_query_name, emit_call_argument_node, emit_call_literal_node,
    emit_external_service_call, emit_parameter_node, emit_scope_node, emit_uast_scopes,
    extract_sql_called_procedures, extract_sql_table_ops, extract_sql_table_ops_nested,
    format_sql_query_name, ids, infer_sql_dialect, ir, is_generic_test_dir, is_test_file_path,
    looks_like_sql, normalize_http_route, param_catalog, promote_file_calls_to_module_init,
    semantics, semantics_structural, sql, uri,
};
pub use ce_uast;
pub use error::{ParseError, ParseResult};
pub use parser::{
    LanguageParser, ParseContext, ParserRegistry, UastFileParserAdapter, parse_file_via_uast,
};
pub use project_detector::{
    DetectedDependency, DetectedProject, ProjectDetectContext, ProjectDetector,
    ProjectDetectorRegistry,
};
pub use ts_helpers::{
    child_by_field_text, count_lines, extract_file_node, find_descendant_of_kind_id,
    first_child_of_kind_id, first_child_of_kind_ids, is_kind, line_count, line_range, node_text,
    node_text_trimmed, parse_tree, start_position_1based, ts_node_slice, ts_node_span,
    walk_preorder, walk_preorder_pruning,
};
pub use uast_extractor::{UastExtractOutput, enrich_parsed_file_with_uast, extract_from_uast};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod uri_tests;
