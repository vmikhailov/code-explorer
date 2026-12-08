//! Parallel workspace scanner, project/manifest discovery, cross-file symbol resolution,
//! and atomic SQLite `graph.db` v7 bulk writer.

pub mod config_enrichment;
pub mod conventions;
pub mod detectors;
pub mod error;
pub mod options;
pub mod post_index;
pub mod projects;
pub mod resolver;
pub mod scanner;
pub mod sensitivity;
pub mod writer;

pub use config_enrichment::enrich_config_files;
pub use detectors::{
    DetectorValidationIssue, YamlDetectorSpec, apply_workspace_detectors, detector_json_schema,
    load_workspace_detectors,
};
pub use error::{IndexError, IndexResult};
pub use options::{
    CE_DATA_DIR_ENV, CE_DIR, DEFAULT_IGNORE_DIRS, GRAPH_DB_FILE, LEGACY_CE_DIR, NON_PROJECT_DIRS,
    ScanOptions, ScanProfile, ScanStats, custom_ce_data_dir_override, is_default_ignored_dir,
    resolve_ce_data_dir,
};
pub use projects::{
    discover_projects, is_excluded_manifest_path, DiscoveredProject, ProjectDiscoveryResult,
    ProjectIndex,
};
pub use resolver::{materialize_derived_edges, SymbolTable};
pub use scanner::WorkspaceScanner;
pub use writer::{sha256_hex, FileRegistryEntry, SqliteGraphWriter, WriteStats};

#[cfg(test)]
mod tests;
