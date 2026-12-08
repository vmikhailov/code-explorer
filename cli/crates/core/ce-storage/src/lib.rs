//! SQLite `graph.db` v7 storage engine, Cypher query runner, taxonomy, and symbol search.

pub mod analysis_queries;
pub mod call_lineage_queries;
pub mod error;
pub mod functions;
pub mod hybrid_search;
pub mod queries;
pub mod schema;
pub mod security;
pub mod sql_rewrite;
pub mod store;
pub mod types;
pub mod value;
pub mod workspace_paths;
pub mod writer;
pub mod writer_v2;

pub use error::{Result, StorageError};
pub use schema::CURRENT_SCHEMA_VERSION;
pub use store::{normalize_symbol_path, GraphStore};
pub use types::{
    NodeKindStats, QueryResult, RelationshipKindStats, SymbolMatch, Taxonomy, TaxonomyTriple,
};
pub use workspace_paths::WorkspacePaths;
pub use writer::{
    FileRegistryEntry, GraphEdgeRecord, GraphNodeRecord, SqliteGraphWriter, StoredGraphSummary,
    StoredSymbolStub, WriteStats,
};
pub use writer_v2::{
    IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord, SnapshotRegistryEntry,
    StoredSnapshotCache,
};
