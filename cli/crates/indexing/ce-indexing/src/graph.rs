//! Dense, integer-handle-based in-memory graph (`WorkGraph`).
//!
//! Uses opaque [`NodeIdx`] and [`EdgeIdx`] handles backed by contiguous `Vec`s plus shared
//! adjacency and lookup indices built once during ingestion, eliminating redundant per-pass
//! full-graph scans and `O(E)` string-ID edge rewrites.

pub mod compact;
pub mod profile;
pub mod scratch;

use ce_ontology::{
    EdgeData, GraphNode, NodeData, NodeKind, RelationshipKind, RolledUpEvidenceProps,
    DEFAULT_EVIDENCE_CAP,
};
use rustc_hash::FxHashMap;

/// 4-byte dense node handle into [`WorkGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct NodeIdx(pub u32);

impl NodeIdx {
    #[inline]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// 4-byte dense edge handle into [`WorkGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct EdgeIdx(pub u32);

impl EdgeIdx {
    #[inline]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Compact directed edge stored in [`WorkGraph`].
#[derive(Debug, Clone)]
pub struct GraphEdge {
    pub from: NodeIdx,
    pub to: NodeIdx,
    pub kind: RelationshipKind,
    pub data: EdgeData,
    pub alive: bool,
}

/// Indexed in-memory graph arena shared across Layers 1–5.
pub struct WorkGraph {
    nodes: Vec<GraphNode>,
    alive: Vec<bool>,
    alive_node_count: usize,
    edges: Vec<GraphEdge>,
    alive_edge_count: usize,

    id_to_idx: FxHashMap<String, NodeIdx>,
    edge_index: FxHashMap<(NodeIdx, RelationshipKind, NodeIdx), EdgeIdx>,
    by_kind: [Vec<NodeIdx>; NodeKind::SLOT_COUNT],
    out_edges: Vec<Vec<EdgeIdx>>,
    in_edges: Vec<Vec<EdgeIdx>>,
    file_by_path: FxHashMap<String, NodeIdx>,
    project_by_dir: FxHashMap<String, NodeIdx>,
    node_owner_file: Vec<Option<NodeIdx>>,
    node_owner_project: Vec<Option<NodeIdx>>,
    node_runtime_family: Vec<u8>,
}

impl Default for WorkGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkGraph {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            alive: Vec::new(),
            alive_node_count: 0,
            edges: Vec::new(),
            alive_edge_count: 0,
            id_to_idx: FxHashMap::default(),
            edge_index: FxHashMap::default(),
            by_kind: std::array::from_fn(|_| Vec::new()),
            out_edges: Vec::new(),
            in_edges: Vec::new(),
            file_by_path: FxHashMap::default(),
            project_by_dir: FxHashMap::default(),
            node_owner_file: Vec::new(),
            node_owner_project: Vec::new(),
            node_runtime_family: Vec::new(),
        }
    }

    /// Inserts `node` if its canonical `id` is not already present; otherwise enriches missing
    /// typed metadata (`Table.database_name`/`schema`, `Database.engine`/`category`/`connection_name`)
    /// and returns the existing [`NodeIdx`] without creating a duplicate.
    pub fn add_node_or_get(&mut self, node: GraphNode) -> (NodeIdx, bool) {
        if let Some(&existing) = self.id_to_idx.get(&node.id) {
            match (&mut self.nodes[existing.index()].data, node.data) {
                (NodeData::Table(dst), NodeData::Table(src)) => {
                    if dst.database_name.is_none() && src.database_name.is_some() {
                        dst.database_name = src.database_name;
                    }
                    if dst.schema.is_none() && src.schema.is_some() {
                        dst.schema = src.schema;
                    }
                }
                (NodeData::Database(dst), NodeData::Database(src)) => {
                    if dst.engine.is_none() && src.engine.is_some() {
                        dst.engine = src.engine;
                    }
                    if dst.category.is_none() && src.category.is_some() {
                        dst.category = src.category;
                    }
                    if dst.connection_name.is_none() && src.connection_name.is_some() {
                        dst.connection_name = src.connection_name;
                    }
                }
                _ => {}
            }
            return (existing, false);
        }
        let idx = NodeIdx(self.nodes.len() as u32);
        let kind = node.kind();
        if kind == NodeKind::File
            && let Some(path) = node.path.as_deref().or(node.file_path.as_deref())
        {
            self.file_by_path.insert(path.to_owned(), idx);
        } else if kind == NodeKind::Project
            && let Some(path) = node.path.as_deref()
        {
            self.project_by_dir.insert(path.to_owned(), idx);
        }
        self.id_to_idx.insert(node.id.clone(), idx);
        self.by_kind[kind.slot_index()].push(idx);
        self.nodes.push(node);
        self.alive.push(true);
        self.out_edges.push(Vec::new());
        self.in_edges.push(Vec::new());
        self.node_owner_file.push(None);
        self.node_owner_project.push(None);
        self.node_runtime_family.push(0);
        self.alive_node_count += 1;
        (idx, true)
    }

    /// Attaches owner file, owner project, and runtime language family metadata to `idx`.
    #[inline]
    pub fn set_owner(
        &mut self,
        idx: NodeIdx,
        owner_file: Option<NodeIdx>,
        owner_project: Option<NodeIdx>,
        runtime_family: u8,
    ) {
        let i = idx.index();
        if owner_file.is_some() {
            self.node_owner_file[i] = owner_file;
        }
        if owner_project.is_some() {
            self.node_owner_project[i] = owner_project;
        }
        if runtime_family != 0 {
            self.node_runtime_family[i] = runtime_family;
        }
    }

    #[inline]
    pub fn owner_file(&self, idx: NodeIdx) -> Option<NodeIdx> {
        self.node_owner_file.get(idx.index()).copied().flatten()
    }

    #[inline]
    pub fn owner_project(&self, idx: NodeIdx) -> Option<NodeIdx> {
        self.node_owner_project.get(idx.index()).copied().flatten()
    }

    #[inline]
    pub fn runtime_family(&self, idx: NodeIdx) -> u8 {
        self.node_runtime_family.get(idx.index()).copied().unwrap_or(0)
    }

    /// Adds a directed edge if `(from, kind, to)` does not already exist and both endpoints are alive.
    pub fn add_edge(
        &mut self,
        from: NodeIdx,
        to: NodeIdx,
        kind: RelationshipKind,
        data: EdgeData,
    ) -> Option<EdgeIdx> {
        if !self.is_alive(from) || !self.is_alive(to) {
            return None;
        }
        if self.edge_index.contains_key(&(from, kind, to)) {
            return None;
        }
        let eidx = EdgeIdx(self.edges.len() as u32);
        self.edge_index.insert((from, kind, to), eidx);
        self.edges.push(GraphEdge {
            from,
            to,
            kind,
            data,
            alive: true,
        });
        self.out_edges[from.index()].push(eidx);
        self.in_edges[to.index()].push(eidx);
        self.alive_edge_count += 1;
        Some(eidx)
    }

    /// Adds a directed edge or merges `RolledUpEvidenceProps` into the existing edge for `(from, kind, to)`.
    ///
    /// Returns `(eidx, true)` when a new edge was created, or `(eidx, false)` when an existing edge
    /// was enriched with `contributing_identity`.
    pub fn add_or_merge_rolled_up_edge(
        &mut self,
        from: NodeIdx,
        to: NodeIdx,
        kind: RelationshipKind,
        default_data: EdgeData,
        contributing_identity: String,
    ) -> Option<(EdgeIdx, bool)> {
        if !self.is_alive(from) || !self.is_alive(to) {
            return None;
        }
        if let Some(&eidx) = self.edge_index.get(&(from, kind, to)) {
            self.edges[eidx.index()]
                .data
                .record_rolled_up_identity(contributing_identity, DEFAULT_EVIDENCE_CAP);
            return Some((eidx, false));
        }
        let mut data = default_data;
        data.record_rolled_up_identity(contributing_identity, DEFAULT_EVIDENCE_CAP);
        let eidx = self.add_edge(from, to, kind, data)?;
        Some((eidx, true))
    }

    /// Adds a directed edge or merges an entire [`RolledUpEvidenceProps`] payload into the existing
    /// edge for `(from, kind, to)`.
    pub fn add_or_merge_rolled_up_from(
        &mut self,
        from: NodeIdx,
        to: NodeIdx,
        kind: RelationshipKind,
        default_data: EdgeData,
        other: &RolledUpEvidenceProps,
    ) -> Option<(EdgeIdx, bool)> {
        if !self.is_alive(from) || !self.is_alive(to) {
            return None;
        }
        if let Some(&eidx) = self.edge_index.get(&(from, kind, to)) {
            self.edges[eidx.index()]
                .data
                .merge_rolled_up_from(other, DEFAULT_EVIDENCE_CAP);
            return Some((eidx, false));
        }
        let mut data = default_data;
        data.merge_rolled_up_from(other, DEFAULT_EVIDENCE_CAP);
        let eidx = self.add_edge(from, to, kind, data)?;
        Some((eidx, true))
    }

    /// Returns the alive [`EdgeIdx`] for `(from, kind, to)` if present.
    #[inline]
    pub fn get_edge(&self, from: NodeIdx, kind: RelationshipKind, to: NodeIdx) -> Option<EdgeIdx> {
        self.edge_index.get(&(from, kind, to)).copied()
    }

    #[inline]
    pub fn edge_mut(&mut self, idx: EdgeIdx) -> &mut GraphEdge {
        &mut self.edges[idx.index()]
    }

    /// Updates a node's canonical string ID in **`O(1)`** with **zero** edge rewriting.
    ///
    /// Returns `false` if `new_id` already belongs to a different alive node.
    pub fn rename_node_id(&mut self, idx: NodeIdx, new_id: String) -> bool {
        if !self.is_alive(idx) {
            return false;
        }
        if self.nodes[idx.index()].id == new_id {
            return true;
        }
        if let Some(&other) = self.id_to_idx.get(&new_id)
            && other != idx
            && self.is_alive(other)
        {
            return false;
        }
        let old_id = std::mem::replace(&mut self.nodes[idx.index()].id, new_id.clone());
        self.id_to_idx.remove(&old_id);
        self.id_to_idx.insert(new_id, idx);
        true
    }

    /// Redirects all alive incoming/outgoing edges from `duplicate` to `canonical`, then tombstones `duplicate`.
    pub fn merge_and_tombstone(&mut self, duplicate: NodeIdx, canonical: NodeIdx) -> bool {
        if duplicate == canonical || !self.is_alive(duplicate) || !self.is_alive(canonical) {
            return false;
        }
        let out_copy: Vec<EdgeIdx> = self.out_edges[duplicate.index()].clone();
        for eidx in out_copy {
            let e = &self.edges[eidx.index()];
            if e.alive {
                let (to, kind, data) = (e.to, e.kind, e.data.clone());
                self.tombstone_edge(eidx);
                if to != duplicate && to != canonical {
                    if let Some(rolled) = data.rolled_up().cloned() {
                        self.add_or_merge_rolled_up_from(canonical, to, kind, data, &rolled);
                    } else {
                        self.add_edge(canonical, to, kind, data);
                    }
                }
            }
        }
        let in_copy: Vec<EdgeIdx> = self.in_edges[duplicate.index()].clone();
        for eidx in in_copy {
            let e = &self.edges[eidx.index()];
            if e.alive {
                let (from, kind, data) = (e.from, e.kind, e.data.clone());
                self.tombstone_edge(eidx);
                if from != duplicate && from != canonical {
                    if let Some(rolled) = data.rolled_up().cloned() {
                        self.add_or_merge_rolled_up_from(from, canonical, kind, data, &rolled);
                    } else {
                        self.add_edge(from, canonical, kind, data);
                    }
                }
            }
        }
        self.tombstone_node(duplicate)
    }

    /// Marks `idx` and all its incident edges as dead without shifting any handles.
    pub fn tombstone_node(&mut self, idx: NodeIdx) -> bool {
        let i = idx.index();
        if i >= self.alive.len() || !self.alive[i] {
            return false;
        }
        self.alive[i] = false;
        self.alive_node_count -= 1;
        let id = self.nodes[i].id.clone();
        if self.id_to_idx.get(&id) == Some(&idx) {
            self.id_to_idx.remove(&id);
        }
        let out_copy: Vec<EdgeIdx> = self.out_edges[i].clone();
        for eidx in out_copy {
            self.tombstone_edge(eidx);
        }
        let in_copy: Vec<EdgeIdx> = self.in_edges[i].clone();
        for eidx in in_copy {
            self.tombstone_edge(eidx);
        }
        true
    }

    /// Marks edge `eidx` as dead without shifting handles.
    pub fn tombstone_edge(&mut self, eidx: EdgeIdx) -> bool {
        let i = eidx.index();
        if i >= self.edges.len() || !self.edges[i].alive {
            return false;
        }
        let e = &mut self.edges[i];
        e.alive = false;
        self.edge_index.remove(&(e.from, e.kind, e.to));
        self.alive_edge_count -= 1;
        true
    }

    #[inline]
    pub fn is_alive(&self, idx: NodeIdx) -> bool {
        self.alive.get(idx.index()).copied().unwrap_or(false)
    }

    #[inline]
    pub(crate) fn is_raw_node_alive(&self, raw_idx: usize) -> bool {
        self.alive.get(raw_idx).copied().unwrap_or(false)
    }

    #[inline]
    pub fn node(&self, idx: NodeIdx) -> &GraphNode {
        &self.nodes[idx.index()]
    }

    #[inline]
    pub fn node_mut(&mut self, idx: NodeIdx) -> &mut GraphNode {
        &mut self.nodes[idx.index()]
    }

    #[inline]
    pub fn data(&self, idx: NodeIdx) -> &NodeData {
        &self.nodes[idx.index()].data
    }

    #[inline]
    pub fn data_mut(&mut self, idx: NodeIdx) -> &mut NodeData {
        &mut self.nodes[idx.index()].data
    }

    #[inline]
    pub fn edge(&self, idx: EdgeIdx) -> &GraphEdge {
        &self.edges[idx.index()]
    }

    #[inline]
    pub fn get_by_id(&self, id: &str) -> Option<NodeIdx> {
        self.id_to_idx.get(id).copied().filter(|&i| self.is_alive(i))
    }

    #[inline]
    pub fn get_file(&self, rel_path: &str) -> Option<NodeIdx> {
        self.file_by_path
            .get(rel_path)
            .copied()
            .filter(|&i| self.is_alive(i))
    }

    #[inline]
    pub fn get_project_by_dir(&self, rel_dir: &str) -> Option<NodeIdx> {
        self.project_by_dir
            .get(rel_dir)
            .copied()
            .filter(|&i| self.is_alive(i))
    }

    /// Iterates all alive node handles of a specific [`NodeKind`].
    pub fn nodes_of_kind(&self, kind: NodeKind) -> impl Iterator<Item = NodeIdx> + '_ {
        self.by_kind[kind.slot_index()]
            .iter()
            .copied()
            .filter(|&i| self.is_alive(i))
    }

    /// Collects alive node handles of `kind` into a `Vec` (convenient before mutating `self`).
    pub fn collect_kind(&self, kind: NodeKind) -> Vec<NodeIdx> {
        self.nodes_of_kind(kind).collect()
    }

    /// Iterates all alive node indices in insertion order.
    pub fn alive_nodes(&self) -> impl Iterator<Item = NodeIdx> + '_ {
        (0..self.nodes.len())
            .filter(|&i| self.alive[i])
            .map(|i| NodeIdx(i as u32))
    }

    /// Iterates alive outgoing edges from `idx`.
    pub fn out_edges(&self, idx: NodeIdx) -> impl Iterator<Item = &GraphEdge> + '_ {
        self.out_edges[idx.index()]
            .iter()
            .map(|&e| &self.edges[e.index()])
            .filter(|e| e.alive)
    }

    /// Iterates alive incoming edges into `idx`.
    pub fn in_edges(&self, idx: NodeIdx) -> impl Iterator<Item = &GraphEdge> + '_ {
        self.in_edges[idx.index()]
            .iter()
            .map(|&e| &self.edges[e.index()])
            .filter(|e| e.alive)
    }

    #[inline]
    pub fn has_edge(&self, from: NodeIdx, kind: RelationshipKind, to: NodeIdx) -> bool {
        self.edge_index.contains_key(&(from, kind, to))
    }

    #[inline]
    pub fn alive_node_count(&self) -> usize {
        self.alive_node_count
    }

    #[inline]
    pub fn alive_edge_count(&self) -> usize {
        self.alive_edge_count
    }

    #[inline]
    pub fn raw_node_count(&self) -> usize {
        self.nodes.len()
    }

    #[inline]
    pub(crate) fn raw_nodes(&self) -> &[GraphNode] {
        &self.nodes
    }

    #[inline]
    pub(crate) fn raw_edges(&self) -> &[GraphEdge] {
        &self.edges
    }
}
