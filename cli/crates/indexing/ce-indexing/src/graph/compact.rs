//! Tombstone compaction and dense `NodeIdx -> SQLite nid` remapping for Phase 6 persistence.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::{IndexedEdgeRecord, IndexedNodeRecord};

use crate::error::IndexResult;
use crate::graph::profile::should_persist_node;
use crate::graph::WorkGraph;
use crate::options::ScanProfile;

/// Ready-to-persist compacted node and edge vectors referencing contiguous `1..=N` SQLite `nid`s.
pub struct CompactedGraph<'a> {
    pub nodes: Vec<IndexedNodeRecord<'a>>,
    pub edges: Vec<IndexedEdgeRecord>,
}

/// Compacts alive nodes passing `profile` into contiguous `nid = 1..=N` and remaps all alive
/// edges whose endpoints both survived compaction.
///
/// Deduplicates `file_path` (and redundant `path == file_path`) on nodes that have a surviving
/// `DEFINED_IN -> File` edge, as well as `File.file_path` (equal to `File.path`), since SQLite
/// readers resolve them via `ce_ontology::node_file_path_sql` / `node_path_sql`.
pub fn compact_for_persistence<'a>(
    graph: &'a WorkGraph,
    profile: ScanProfile,
) -> IndexResult<CompactedGraph<'a>> {
    let total_nodes = graph.raw_node_count();
    let raw_nodes = graph.raw_nodes();

    // Map each node index to its `DEFINED_IN -> File.path` target when both endpoints survive.
    let mut defined_in_file_path: Vec<Option<&'a str>> = vec![None; total_nodes];
    for edge in graph.raw_edges() {
        if !edge.alive || edge.kind != RelationshipKind::DeclaredIn {
            continue;
        }
        let from_idx = edge.from.index();
        let to_idx = edge.to.index();
        if defined_in_file_path[from_idx].is_some() {
            continue;
        }
        if !graph.is_raw_node_alive(to_idx) {
            continue;
        }
        let target = &raw_nodes[to_idx];
        if target.kind() == NodeKind::File && should_persist_node(target, profile) {
            defined_in_file_path[from_idx] = target.path.as_deref();
        }
    }

    let mut remap: Vec<Option<i64>> = vec![None; total_nodes];
    let mut nodes: Vec<IndexedNodeRecord<'a>> = Vec::with_capacity(graph.alive_node_count());
    let mut next_nid: i64 = 1;

    for (raw_idx, node) in raw_nodes.iter().enumerate() {
        if !graph.is_raw_node_alive(raw_idx) || !should_persist_node(node, profile) {
            continue;
        }
        let nid = next_nid;
        next_nid += 1;
        remap[raw_idx] = Some(nid);

        let kind = node.kind();
        let (path, file_path) = if kind == NodeKind::File {
            let p = node.path.as_deref();
            let fp = if node.file_path.as_deref() == p {
                None
            } else {
                node.file_path.as_deref()
            };
            (p, fp)
        } else if let Some(target_fp) = defined_in_file_path[raw_idx] {
            let fp = if node.file_path.as_deref() == Some(target_fp) {
                None
            } else {
                node.file_path.as_deref()
            };
            let p = if node.path.as_deref() == Some(target_fp) {
                None
            } else {
                node.path.as_deref()
            };
            (p, fp)
        } else {
            (node.path.as_deref(), node.file_path.as_deref())
        };

        let properties_json = serde_json::to_string(&node.data.as_flat_properties())?;
        nodes.push(IndexedNodeRecord {
            nid,
            id: node.id.as_str(),
            kind,
            name: node.name.as_str(),
            path,
            file_path,
            properties_json,
        });
    }

    let mut edges: Vec<IndexedEdgeRecord> = Vec::with_capacity(graph.alive_edge_count());
    for edge in graph.raw_edges() {
        if !edge.alive {
            continue;
        }
        let Some(from_nid) = remap.get(edge.from.index()).copied().flatten() else {
            continue;
        };
        let Some(to_nid) = remap.get(edge.to.index()).copied().flatten() else {
            continue;
        };
        let properties_json = if edge.data.is_none() {
            None
        } else {
            Some(serde_json::to_string(&edge.data.as_flat_properties())?)
        };
        edges.push(IndexedEdgeRecord {
            from_nid,
            to_nid,
            kind: edge.kind,
            properties_json,
        });
    }

    Ok(CompactedGraph { nodes, edges })
}
