//! Workspace and `.ce/graph.db` path resolution.

use std::path::{Path, PathBuf};

pub use ce_storage::{CE_DIR, GRAPH_DB_FILE};

const WORKSPACE_ENV_VARS: &[&str] = &[
    "WORKSPACE_ROOT",
    "CE_WORKSPACE",
    "VSCODE_WORKSPACE",
    "PROJECT_ROOT",
];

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

    if let Some(ov) = ce_storage::custom_ce_data_dir_override() {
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
        "No .ce/graph.db found at or above '{}'",
        start.display()
    ))
}

/// Resolves an indexed workspace ONLY from an explicit path argument or explicit workspace
/// environment variables (`WORKSPACE_ROOT`, `CE_WORKSPACE`, `VSCODE_WORKSPACE`, `PROJECT_ROOT`).
///
/// Unlike [`resolve_workspace`], this never falls back to the current working directory and
/// ignores unexpanded IDE placeholders such as `${workspaceFolder}`.
pub fn resolve_explicit_only(explicit_workspace: Option<&Path>) -> Option<WorkspacePaths> {
    if let Some(ws) = explicit_workspace {
        let s = ws.to_string_lossy();
        let trimmed = s.trim();
        if !trimmed.is_empty() && !trimmed.contains("${") {
            return resolve_workspace(None, Some(Path::new(trimmed))).ok();
        }
        return None;
    }

    for var in WORKSPACE_ENV_VARS {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && !trimmed.contains("${")
                && let Ok(found) = resolve_workspace(None, Some(Path::new(trimmed)))
            {
                return Some(found);
            }
        }
    }

    None
}

/// Resolves an indexed workspace strictly inside `dir` (checking `.ce/graph.db` or `CE_DATA_DIR`),
/// without walking up into unrelated parent directories.
pub fn find_workspace_in_dir(dir: &Path) -> Option<WorkspacePaths> {
    let abs = absolutize(dir);
    if !abs.is_dir() {
        return None;
    }
    if let Some(ov) = ce_storage::custom_ce_data_dir_override() {
        let db_path = if ov.is_absolute() {
            ov.join(GRAPH_DB_FILE)
        } else {
            abs.join(ov).join(GRAPH_DB_FILE)
        };
        if db_path.is_file() {
            return Some(WorkspacePaths { root: abs, db_path });
        }
    }
    let candidate = abs.join(CE_DIR).join(GRAPH_DB_FILE);
    if candidate.is_file() {
        return Some(WorkspacePaths {
            root: abs,
            db_path: candidate,
        });
    }
    None
}

/// Converts a `file://` URI (including URL-encoded Windows drive colons like `file:///c%3A/...`)
/// or plain filesystem path into a local [`PathBuf`].
pub fn convert_file_uri_to_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.to_ascii_lowercase().starts_with("file://") {
        return Some(PathBuf::from(trimmed));
    }

    let after_scheme = &trimmed["file://".len()..];
    // Strip optional host (e.g. `file://localhost/...`), keeping leading `/` for `file:///...`
    let raw_path = if let Some(rest) = after_scheme.strip_prefix("localhost/") {
        format!("/{rest}")
    } else if after_scheme.starts_with('/') {
        after_scheme.to_owned()
    } else {
        format!("/{after_scheme}")
    };

    let decoded = percent_decode_str(&raw_path);
    #[cfg(windows)]
    {
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3
            && (bytes[0] == b'/' || bytes[0] == b'\\')
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            return Some(PathBuf::from(&decoded[1..]));
        }
    }
    Some(PathBuf::from(decoded))
}

fn percent_decode_str(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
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
        .is_some_and(|n| n.eq_ignore_ascii_case(CE_DIR))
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
        let candidate = cur.join(CE_DIR).join(GRAPH_DB_FILE);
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
