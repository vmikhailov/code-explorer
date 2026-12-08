//! Tombstone compaction and dense `NodeIdx -> SQLite nid` remapping for Phase 6 persistence.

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
pub fn compact_for_persistence<'a>(
    graph: &'a WorkGraph,
    profile: ScanProfile,
) -> IndexResult<CompactedGraph<'a>> {
    let total_nodes = graph.raw_node_count();
    let mut remap: Vec<Option<i64>> = vec![None; total_nodes];
    let mut nodes: Vec<IndexedNodeRecord<'a>> = Vec::with_capacity(graph.alive_node_count());
    let mut next_nid: i64 = 1;

    for (raw_idx, node) in graph.raw_nodes().iter().enumerate() {
        if !graph.is_raw_node_alive(raw_idx) || !should_persist_node(node, profile) {
            continue;
        }
        let nid = next_nid;
        next_nid += 1;
        remap[raw_idx] = Some(nid);

        let properties_json = serde_json::to_string(&node.data.as_flat_properties())?;
        nodes.push(IndexedNodeRecord {
            nid,
            id: node.id.as_str(),
            kind: node.kind(),
            name: node.name.as_str(),
            path: node.path.as_deref(),
            file_path: node.file_path.as_deref(),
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
