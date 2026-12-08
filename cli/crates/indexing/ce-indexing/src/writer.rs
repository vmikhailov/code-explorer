//! Thin `rusqlite`-free adapter delegating bulk `graph.db` writes to `ce_storage::SqliteGraphWriter`.

use std::path::Path;
use std::time::UNIX_EPOCH;

use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use ce_storage::{GraphEdgeRecord, GraphNodeRecord};
use rustc_hash::FxHashSet;
use sha2::{Digest, Sha256};

pub use ce_storage::{FileRegistryEntry, StoredGraphSummary, StoredSymbolStub, WriteStats};

use crate::error::IndexResult;

/// Returns the file's last-modified timestamp in seconds since Unix epoch (or `"0"` on error).
pub fn file_mtime_secs(path: &Path) -> String {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|| "0".to_owned())
}

/// Computes lowercase SHA-256 hex digest for `file_registry.content_hash` (matching C# `ce.exe`).
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in digest.as_slice() {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Facade over `ce_storage::SqliteGraphWriter` accepting parser IR types.
pub struct SqliteGraphWriter;

impl SqliteGraphWriter {
    /// Atomically writes `nodes`, `edges`, and `file_registry` entries to `output_db` via `ce-storage`.
    pub fn write_atomic(
        output_db: &Path,
        workspace_root: &Path,
        nodes: &[ExtractedNode],
        edges: &[ExtractedEdge],
        file_registry: &[FileRegistryEntry],
    ) -> IndexResult<WriteStats> {
        let node_records: Vec<GraphNodeRecord<'_>> = nodes
            .iter()
            .map(|n| GraphNodeRecord {
                id: n.id.as_str(),
                kind: n.kind,
                name: n.name.as_str(),
                path: n.path.as_deref(),
                file_path: n.file_path.as_deref(),
                properties_json: n.properties_json(),
            })
            .collect();
        let edge_records: Vec<GraphEdgeRecord<'_>> = edges
            .iter()
            .map(|e| GraphEdgeRecord {
                from_id: e.from_id.as_str(),
                to_id: e.to_id.as_str(),
                kind: e.kind,
                properties_json: e.properties_json(),
            })
            .collect();

        let stats = ce_storage::SqliteGraphWriter::write_atomic(
            output_db,
            workspace_root,
            &node_records,
            &edge_records,
            file_registry,
        )?;
        Ok(stats)
    }

    /// Reads the `file_registry` table and node/edge counts from an existing `graph.db` v7.
    pub fn read_file_registry(output_db: &Path) -> IndexResult<Option<StoredGraphSummary>> {
        Ok(ce_storage::SqliteGraphWriter::read_file_registry(output_db)?)
    }

    /// Loads lightweight symbol stubs for unchanged files so incremental scans can resolve
    /// cross-file `UnresolvedRef`s from added/modified files.
    pub fn load_symbol_stubs(
        output_db: &Path,
        excluded_files: &FxHashSet<String>,
    ) -> IndexResult<Vec<StoredSymbolStub>> {
        Ok(ce_storage::SqliteGraphWriter::load_symbol_stubs(
            output_db,
            excluded_files,
        )?)
    }

    /// Applies an incremental delta patch to an existing `graph.db` v7 in a single transaction.
    pub fn apply_incremental_patch(
        output_db: &Path,
        removed_files: &[String],
        upserted_nodes: &[ExtractedNode],
        upserted_edges: &[ExtractedEdge],
        upserted_registry: &[FileRegistryEntry],
    ) -> IndexResult<WriteStats> {
        let node_records: Vec<GraphNodeRecord<'_>> = upserted_nodes
            .iter()
            .map(|n| GraphNodeRecord {
                id: n.id.as_str(),
                kind: n.kind,
                name: n.name.as_str(),
                path: n.path.as_deref(),
                file_path: n.file_path.as_deref(),
                properties_json: n.properties_json(),
            })
            .collect();
        let edge_records: Vec<GraphEdgeRecord<'_>> = upserted_edges
            .iter()
            .map(|e| GraphEdgeRecord {
                from_id: e.from_id.as_str(),
                to_id: e.to_id.as_str(),
                kind: e.kind,
                properties_json: e.properties_json(),
            })
            .collect();
        let stats = ce_storage::SqliteGraphWriter::apply_incremental_patch(
            output_db,
            removed_files,
            &node_records,
            &edge_records,
            upserted_registry,
        )?;
        Ok(stats)
    }
}
