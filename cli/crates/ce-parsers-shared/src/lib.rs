//! Shared parser IR, `LanguageParser` trait, deterministic `graph.db` v7 ID builders,
//! and zero-copy Tree-sitter utilities.

pub mod ast_common;
pub mod error;
pub mod ids;
pub mod ir;
pub mod param_catalog;
pub mod parser;
pub mod project_detector;
pub mod semantics;
pub(crate) mod semantics_decorators;
pub mod semantics_structural;
pub mod sql;
pub mod ts_helpers;
pub mod uast_bridge;
pub mod uast_extractor;
pub mod uri;

pub use ast_common::{
    classify_call_literal_role, classify_call_literal_role_generic, emit_call_argument_node,
    emit_call_literal_node, emit_external_service_call, emit_parameter_node, emit_scope_node,
    emit_uast_scopes, is_generic_test_dir, is_test_file_path, normalize_http_route,
    promote_file_calls_to_module_init,
};
pub use ce_ontology::{CallLiteralRole, NodeKind, RelationshipKind};
pub use sql::{
    SqlTableOp, classify_sql_query_name, extract_sql_called_procedures, extract_sql_table_ops,
    format_sql_query_name, looks_like_sql,
};
pub use ce_uast;
pub use error::{ParseError, ParseResult};
pub use ir::{
    CallSliceSignal, ExtractedEdge, ExtractedNode, FnParamSignal, ParameterNature, ParsedFile,
    UnresolvedRef,
};
pub use param_catalog::LanguageSemanticProfile;
pub use parser::{LanguageParser, ParseContext, ParserRegistry};
pub use project_detector::{
    DetectedDependency, DetectedProject, ProjectDetectContext, ProjectDetector,
    ProjectDetectorRegistry,
};
pub use semantics::{
    BaseTypeRule, BaseTypeSite, BaseTypeTarget, CallArg, CallSite, DataStoreRule,
    DeclarativeExtension, DecoratorAction, DecoratorRule, DecoratorSite, EntitySetRule,
    ExtensionRegistry, FileSemantics, HttpRouteRule, MemberTypeSite, MessagingRule,
    MethodConventionRule, MethodSite, OutboundHttpRule, SemanticContext, SqlSinkRule,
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
