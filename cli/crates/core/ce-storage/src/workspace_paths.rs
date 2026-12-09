//! Unified workspace state directory resolver (`.ce/`, overridable via `CE_DATA_DIR`).

use std::path::{Path, PathBuf};

/// Primary CodeExplorer data directory name inside a workspace.
pub const CE_DIR: &str = ".ce";
/// Legacy v1 CodeExplorer data directory name (reserved for migration and scanner ignore rules).
pub const LEGACY_CE_DIR: &str = ".codeexplorer";
/// Default graph SQLite filename inside [`CE_DIR`].
pub const GRAPH_DB_FILE: &str = "graph.db";
/// Environment variable overriding the workspace data directory (relative or absolute).
pub const CE_DATA_DIR_ENV: &str = "CE_DATA_DIR";

/// Returns the trimmed `CE_DATA_DIR` override path when set and non-empty.
pub fn custom_ce_data_dir_override() -> Option<PathBuf> {
    let raw = std::env::var(CE_DATA_DIR_ENV).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

/// Resolves the CodeExplorer data directory for `workspace_root`, honoring `CE_DATA_DIR`.
pub fn resolve_ce_data_dir(workspace_root: &Path) -> PathBuf {
    if let Some(ov) = custom_ce_data_dir_override() {
        if ov.is_absolute() {
            return ov;
        }
        return workspace_root.join(ov);
    }
    workspace_root.join(CE_DIR)
}

/// Resolves CodeExplorer workspace artifacts (`graph.db`, `gates/`, `queries/`, `settings.json`)
/// consistently across `ce-cli`, `ce-server`, and `ce-gates`.
#[derive(Debug, Clone)]
pub struct WorkspacePaths {
    root: PathBuf,
}

impl WorkspacePaths {
    #[inline]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    #[inline]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Active data directory (`CE_DATA_DIR` if set, otherwise `<root>/.ce`).
    #[inline]
    pub fn data_dir(&self) -> PathBuf {
        resolve_ce_data_dir(&self.root)
    }

    /// Primary graph database path (`.ce/graph.db`, or `<CE_DATA_DIR>/graph.db`).
    #[inline]
    pub fn default_graph_db(&self) -> PathBuf {
        self.data_dir().join(GRAPH_DB_FILE)
    }

    /// Resolves an existing graph database in the active data directory (`.ce/graph.db` or `CE_DATA_DIR`).
    pub fn resolve_existing_graph_db(&self) -> Option<PathBuf> {
        let primary = self.default_graph_db();
        primary.exists().then_some(primary)
    }

    /// Resolves the SIG gates directory (`.ce/gates` or `<CE_DATA_DIR>/gates`).
    pub fn resolve_gates_dir(&self) -> PathBuf {
        self.data_dir().join("gates")
    }

    /// Resolves the saved queries directory (`.ce/queries` or `<CE_DATA_DIR>/queries`).
    pub fn resolve_queries_dir(&self) -> PathBuf {
        self.data_dir().join("queries")
    }
}
