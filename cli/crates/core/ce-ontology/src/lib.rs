//! CodeExplorer ontology: `NodeKind`, `RelationshipKind`, `GraphKindCodec` helpers,
//! and `graph.db` v7 `cypher_sql::SchemaConfig`.

pub mod call_literal_role;
pub mod codec;
pub mod data_sensitivity;
pub mod domain_enums;
pub mod edge_data;
pub mod endpoint_verb;
pub mod error;
pub mod layer;
pub mod node_data;
pub mod node_kind;
pub mod parameter_nature;
pub mod project_taxonomy;
pub mod rel_kind;
pub mod schema;
pub mod urn;

pub use call_literal_role::CallLiteralRole;
pub use data_sensitivity::DataSensitivity;
pub use domain_enums::{
    BrokerKind, CacheEngineKind, CacheOperationKind, CqrsMessageRole, DatabaseCategoryKind,
    DatabaseEngineKind, ProjectRole,
};
pub use edge_data::{
    CallEdgeProps, ConfidenceEdgeProps, DataAccessEdgeProps, DependencyEdgeProps, EdgeData,
    EvidenceKind, FlatEdgeProperties, LiteralArgEdgeProps, RolledUpEvidenceProps,
    ServiceCallEdgeProps, SymbolEvidenceProps, UsesDbEdgeProps, DEFAULT_EVIDENCE_CAP,
};
pub use endpoint_verb::EndpointVerb;
pub use layer::OntologyLayer;
pub use node_data::{
    ArtifactRole, CacheProps, CallArgumentProps, CallLiteralProps, CloudProps, ClusterProps,
    ContainerProps, ContractDeclarationProps, CounterProps, DatabaseProps, DbSchemaProps,
    DocumentProps, DomainProps, EndpointProps, EndpointProtocol, EntryPointProps,
    ExternalServiceProps, FileProps, FlatNodeProperties, FolderProps, FunctionKind, FunctionProps,
    GitSettingsProps, GraphNode, IssueSeverity, JobProps, LiteralKind, MemberKind, MemberProps,
    MessageProps, NodeData, PackageProps, ParameterProps, PipelineProps, PolicyProps, ProjectProps,
    ProjectSyntaxProps, QueryProps, ScanIssueProps, ScopeKind, ScopeProps, TableProps,
    TargetRefKind, TelemetryProps, TopicProps, TransactionProps, TypeKind, TypeProps, Visibility,
    WorkspaceProps,
};
pub use parameter_nature::ParameterNature;
pub use project_taxonomy::{
    ArchitectureViewKind, DiagramFormat, DiagramType, ProjectLayer, TestRunnerKind,
};

pub use codec::{
    build_kind_predicate_sql, build_labels_filter_sql, build_single_label_filter_sql,
    decode_node_kind, decode_node_kind_prop, decode_ontology_enum, decode_rel_kind,
    edge_kind_enum_props, encode_node_kind, encode_node_kind_label, encode_ontology_enum,
    encode_rel_kind, encode_rel_kind_label, expand_concrete_node_kinds, is_abstract_node_kind,
    node_kind_enum_props, node_kinds_in_sql, rel_kinds_in_sql, ARCHITECTURAL_NODE_KINDS,
    CHANGED_SYMBOL_KINDS, DATABASE_USAGE_RELS, FILE_AND_SYMBOL_KINDS, GLOBAL_ENUM_PROPS,
    MODULE_ONLY_ROLE_KINDS, PROJECT_AND_WORKLOAD_KINDS, PROJECT_ROLE_KINDS, SINK_KINDS,
    SYMBOL_KINDS,
};
pub use error::OntologyError;
pub use node_kind::{NodeKind, MODULE_CONCRETE_KINDS, WORKLOAD_CONCRETE_KINDS};
pub use rel_kind::RelationshipKind;
pub use schema::{
    graph_db_label_resolver, graph_db_node_prop_resolver, graph_db_rel_type_resolver,
    graph_db_schema_config, node_file_path_sql, node_path_sql, GRAPH_DB_SCHEMA_VERSION,
};
pub use urn::Urn;

#[cfg(test)]
mod tests;
