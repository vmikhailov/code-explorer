//! Unified workspace state directory resolver (`.ce/` and `.codeexplorer/`).

use std::path::{Path, PathBuf};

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

    /// Primary graph database path for writing (`.ce/graph.db`).
    #[inline]
    pub fn default_graph_db(&self) -> PathBuf {
        self.root.join(".ce").join("graph.db")
    }

    /// Resolves an existing graph database, honoring `CE_DATA_DIR` first, then `.ce/graph.db`
    /// and `.codeexplorer/graph.db`.
    pub fn resolve_existing_graph_db(&self) -> Option<PathBuf> {
        if let Ok(ov) = std::env::var("CE_DATA_DIR") {
            let trimmed = ov.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                let custom = if p.is_absolute() {
                    p.join("graph.db")
                } else {
                    self.root.join(p).join("graph.db")
                };
                if custom.exists() {
                    return Some(custom);
                }
            }
        }
        let primary = self.default_graph_db();
        if primary.exists() {
            return Some(primary);
        }
        let legacy = self.root.join(".codeexplorer").join("graph.db");
        if legacy.exists() {
            return Some(legacy);
        }
        None
    }

    /// Resolves the SIG gates directory, preferring `.codeexplorer/gates` and falling back
    /// to `.ce/gates`.
    pub fn resolve_gates_dir(&self) -> PathBuf {
        let codeexplorer = self.root.join(".codeexplorer").join("gates");
        if codeexplorer.is_dir() {
            return codeexplorer;
        }
        let ce = self.root.join(".ce").join("gates");
        if ce.is_dir() {
            return ce;
        }
        codeexplorer
    }

    /// Resolves the saved queries directory, preferring `.codeexplorer/queries`.
    pub fn resolve_queries_dir(&self) -> PathBuf {
        let codeexplorer = self.root.join(".codeexplorer").join("queries");
        if codeexplorer.is_dir() {
            return codeexplorer;
        }
        let ce = self.root.join(".ce").join("queries");
        if ce.is_dir() {
            return ce;
        }
        codeexplorer
    }
}
