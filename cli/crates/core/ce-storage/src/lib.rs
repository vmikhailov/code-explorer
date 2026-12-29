//! SQLite `graph.db` v8 storage engine, Cypher query runner, taxonomy, and symbol search.

pub mod analysis_queries;
pub mod blueprint_queries;
pub mod call_lineage_queries;
pub mod error;
pub mod functions;
pub mod graph_grep;
pub mod hybrid_search;
pub mod incremental;
pub mod migration;
pub mod queries;
pub mod schema;
pub mod security;
pub mod sql_rewrite;
pub mod store;
pub mod types;
pub mod value;
pub mod workspace_paths;
pub mod writer_v2;
pub mod xray_queries;

pub use blueprint_queries::{
    BlueprintGraphSnapshot, RawDataNodeRow, RawEndpointRow, RawEntryPointRow, RawProjectRow,
    RawSymbolRow,
};
pub use xray_queries::{
    XrayCallEdge, XrayFileRow, XrayFnRow, XrayGraphSnapshot, XrayScopeRow, XraySinkRow,
    XrayTableAccess,
};
pub use call_lineage_queries::{TargetCandidate, TargetScope};
pub use error::{Result, StorageError};
pub use schema::CURRENT_SCHEMA_VERSION;
pub use store::{normalize_symbol_path, GraphStore};
pub use types::{
    NodeKindStats, QueryResult, RelationshipKindStats, SymbolMatch, Taxonomy, TaxonomyTriple,
};
pub use workspace_paths::{
    CE_DATA_DIR_ENV, CE_DIR, GRAPH_DB_FILE, LEGACY_CE_DIR, WorkspacePaths,
    custom_ce_data_dir_override, resolve_ce_data_dir,
};
pub use graph_grep::{
    FileExtendedKeys, GraphGrepFileHit, GraphGrepKind, GraphGrepRequest, GraphGrepResponse,
    GraphGrepScope, GraphGrepSymbolHit, GraphGrepView,
};
pub use incremental::{
    DeltaEdge, DeltaNode, IncrementalGraphDelta, IncrementalWriteStats,
};
pub use writer_v2::{
    FileRegistryEntry, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord,
    StoredFileRegistry, WriteStats,
};
