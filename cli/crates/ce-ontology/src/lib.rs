//! CodeExplorer ontology: `NodeKind`, `RelationshipKind`, `GraphKindCodec` helpers,
//! and `graph.db` v7 `cypher_sql::SchemaConfig`.

pub mod call_literal_role;
pub mod codec;
pub mod data_sensitivity;
pub mod domain_enums;
pub mod endpoint_verb;
pub mod error;
pub mod node_kind;
pub mod parameter_nature;
pub mod project_taxonomy;
pub mod rel_kind;
pub mod schema;

pub use call_literal_role::CallLiteralRole;
pub use data_sensitivity::DataSensitivity;
pub use domain_enums::{CacheEngineKind, CacheOperationKind, CqrsMessageRole};
pub use endpoint_verb::EndpointVerb;
pub use parameter_nature::ParameterNature;
pub use project_taxonomy::{
    ArchitectureViewKind, DiagramFormat, DiagramType, ProjectLayer, TestRunnerKind,
};

pub use codec::{
    build_kind_predicate_sql, build_labels_filter_sql, build_single_label_filter_sql,
    decode_node_kind, decode_rel_kind, encode_node_kind, encode_node_kind_label, encode_rel_kind,
    encode_rel_kind_label, expand_concrete_node_kinds, is_abstract_node_kind, node_kinds_in_sql,
    rel_kinds_in_sql, ARCHITECTURAL_NODE_KINDS, CHANGED_SYMBOL_KINDS, DATABASE_USAGE_RELS,
    FILE_AND_SYMBOL_KINDS, MODULE_ONLY_ROLE_KINDS, PROJECT_AND_WORKLOAD_KINDS, PROJECT_ROLE_KINDS,
    SINK_KINDS, SYMBOL_KINDS,
};
pub use error::OntologyError;
pub use node_kind::{NodeKind, MODULE_CONCRETE_KINDS, WORKLOAD_CONCRETE_KINDS};
pub use rel_kind::RelationshipKind;
pub use schema::{
    graph_db_label_resolver, graph_db_rel_type_resolver, graph_db_schema_config,
    GRAPH_DB_SCHEMA_VERSION,
};

#[cfg(test)]
mod tests;
