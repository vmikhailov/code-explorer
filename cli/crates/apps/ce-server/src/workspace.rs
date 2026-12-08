//! Workspace and `.ce/graph.db` (with `.codeexplorer/graph.db` fallback) path resolution.

use std::path::{Path, PathBuf};

pub use ce_indexing::{CE_DIR, GRAPH_DB_FILE, LEGACY_CE_DIR};

#[derive(Debug, Clone)]
pub struct WorkspacePaths {
    pub root: PathBuf,
    pub db_path: PathBuf,
}

/// Resolves workspace root and `graph.db` path from optional explicit `--db` or `--workspace` arguments.
pub fn resolve_workspace(
    explicit_db: Option<&Path>,
    explicit_workspace: Option<&Path>,
) -> Result<WorkspacePaths, String> {
    if let Some(db) = explicit_db {
        let db_path = absolutize(db);
        if !db_path.is_file() {
            return Err(format!("Graph database not found: {}", db_path.display()));
        }
        let root = explicit_workspace
            .map(absolutize)
            .or_else(|| infer_workspace_root_from_db(&db_path))
            .unwrap_or_else(|| {
                db_path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
            });
        return Ok(WorkspacePaths { root, db_path });
    }

    let start = match explicit_workspace {
        Some(ws) => absolutize(ws),
        None => std::env::current_dir().map_err(|e| format!("Failed to read cwd: {e}"))?,
    };

    if let Some(ov) = ce_indexing::custom_ce_data_dir_override() {
        if ov.is_absolute() {
            let db_path = ov.join(GRAPH_DB_FILE);
            if db_path.is_file() {
                return Ok(WorkspacePaths {
                    root: start,
                    db_path,
                });
            }
            return Err(format!(
                "No {} found in custom data directory '{}'",
                GRAPH_DB_FILE,
                ov.display()
            ));
        }
        if let Some(found) = find_upward_custom(&start, &ov) {
            return Ok(found);
        }
        return Err(format!(
            "No {}/{} found at or above '{}'",
            ov.display(),
            GRAPH_DB_FILE,
            start.display()
        ));
    }

    if let Some(found) = find_upward(&start) {
        return Ok(found);
    }

    Err(format!(
        "No .ce/graph.db or .codeexplorer/graph.db found at or above '{}'",
        start.display()
    ))
}

fn absolutize(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p.to_path_buf()
    }
}

fn infer_workspace_root_from_db(db_path: &Path) -> Option<PathBuf> {
    let parent = db_path.parent()?;
    if parent
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(CE_DIR) || n.eq_ignore_ascii_case(LEGACY_CE_DIR))
    {
        return parent.parent().map(Path::to_path_buf);
    }
    Some(parent.to_path_buf())
}

fn find_upward_custom(start: &Path, rel_dir: &Path) -> Option<WorkspacePaths> {
    let mut cur = if start.is_file() {
        start.parent()?.to_path_buf()
    } else {
        start.to_path_buf()
    };

    loop {
        let candidate = cur.join(rel_dir).join(GRAPH_DB_FILE);
        if candidate.is_file() {
            return Some(WorkspacePaths {
                root: cur,
                db_path: candidate,
            });
        }
        if !cur.pop() {
            return None;
        }
    }
}

fn find_upward(start: &Path) -> Option<WorkspacePaths> {
    let mut cur = if start.is_file() {
        start.parent()?.to_path_buf()
    } else {
        start.to_path_buf()
    };

    loop {
        for dir_name in [CE_DIR, LEGACY_CE_DIR] {
            let candidate = cur.join(dir_name).join(GRAPH_DB_FILE);
            if candidate.is_file() {
                return Some(WorkspacePaths {
                    root: cur,
                    db_path: candidate,
                });
            }
        }
        if !cur.pop() {
            return None;
        }
    }
}
