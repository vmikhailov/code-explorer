//! Stage 5.3: Global symbol resolution (`SymbolTable`) with runtime-family isolation and
//! `var_bindings` receiver disambiguation.

use ce_ontology::{CallEdgeProps, EdgeData, NodeData, NodeKind, RelationshipKind};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{NodeIdx, WorkGraph};
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct SymbolResolutionPass;

impl GraphPass for SymbolResolutionPass {
    fn name(&self) -> &'static str {
        "5.3_symbol_resolution"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        if ctx.scratch.unresolved_refs.is_empty() {
            return stats;
        }

        let table = SymbolIndex::build(ctx.graph, &ctx.scratch.var_bindings);

        let refs = ctx.scratch.unresolved_refs.clone();
        for uref in &refs {
            if !ctx.graph.is_alive(uref.source) {
                continue;
            }
            let target = table.resolve(
                ctx.graph,
                uref.source,
                &uref.target_name,
                uref.receiver.as_deref(),
                uref.kind,
                uref.runtime_family,
            );
            if let Some(target_idx) = target {
                if target_idx == uref.source {
                    continue;
                }
                let data = if matches!(uref.kind, RelationshipKind::Calls | RelationshipKind::Instantiates)
                    && (uref.line.is_some() || uref.col.is_some())
                {
                    EdgeData::Call(CallEdgeProps {
                        line: uref.line,
                        col: uref.col,
                        is_dynamic: false,
                    })
                } else {
                    EdgeData::None
                };
                stats.refs_resolved += 1;
                if ctx.graph.add_edge(uref.source, target_idx, uref.kind, data).is_some() {
                    stats.edges_added += 1;
                }
            }
        }
        stats
    }
}

struct SymbolIndex {
    types_by_name: FxHashMap<String, Vec<NodeIdx>>,
    fns_by_name: FxHashMap<String, Vec<NodeIdx>>,
    methods_by_type: FxHashMap<(String, String), Vec<NodeIdx>>,
    files_by_stem: FxHashMap<String, Vec<NodeIdx>>,
    /// `(scope_node_idx, var_name) -> type_name`.
    var_types: FxHashMap<(NodeIdx, String), String>,
    /// `fn_idx -> owner_type_idx`.
    fn_owner_type: FxHashMap<NodeIdx, NodeIdx>,
    /// Transitive closure of declared Layer 2 `Project -[:DEPENDS_ON]-> Project` edges.
    reachable_projects: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// Ecosystems that declare explicit local `Project -[:DEPENDS_ON]-> Project` edges in this workspace.
    strict_ecosystems: FxHashSet<String>,
}

impl SymbolIndex {
    fn build(graph: &WorkGraph, bindings: &[crate::graph::scratch::VarBinding]) -> Self {
        let mut types_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut fns_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut methods_by_type: FxHashMap<(String, String), Vec<NodeIdx>> = FxHashMap::default();
        let mut files_by_stem: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut fn_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();

        for tidx in graph.nodes_of_kind(NodeKind::Type) {
            let n = graph.node(tidx);
            types_by_name.entry(n.name.clone()).or_default().push(tidx);
            for e in graph.out_edges(tidx) {
                if e.kind == RelationshipKind::HasMethod && graph.node(e.to).kind() == NodeKind::Function {
                    fn_owner_type.insert(e.to, tidx);
                    methods_by_type
                        .entry((n.name.clone(), graph.node(e.to).name.clone()))
                        .or_default()
                        .push(e.to);
                }
            }
        }

        for fidx in graph.nodes_of_kind(NodeKind::Function) {
            let name = graph.node(fidx).name.clone();
            fns_by_name.entry(name).or_default().push(fidx);
        }

        for file_idx in graph.nodes_of_kind(NodeKind::File) {
            if let Some(p) = graph.node(file_idx).path.as_deref() {
                let no_ext = p.rsplit_once('.').map(|(s, _)| s).unwrap_or(p);
                files_by_stem.entry(no_ext.to_owned()).or_default().push(file_idx);
                let stem = no_ext.rsplit('/').next().unwrap_or(no_ext);
                files_by_stem.entry(stem.to_owned()).or_default().push(file_idx);
            }
        }

        let mut var_types: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        for vb in bindings {
            var_types.insert((vb.scope, vb.var_name.clone()), vb.type_name.clone());
        }

        let mut direct_proj_deps: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut strict_ecosystems: FxHashSet<String> = FxHashSet::default();
        for pidx in graph.nodes_of_kind(NodeKind::Project) {
            let src_eco = project_ecosystem(graph, pidx);
            for e in graph.out_edges(pidx) {
                if e.kind == RelationshipKind::DependsOn
                    && graph.node(e.to).kind() == NodeKind::Project
                    && e.to != pidx
                {
                    direct_proj_deps.entry(pidx).or_default().push(e.to);
                    if let Some(eco) = src_eco {
                        strict_ecosystems.insert(eco.to_ascii_lowercase());
                    }
                }
            }
        }
        let mut reachable_projects: FxHashMap<NodeIdx, FxHashSet<NodeIdx>> = FxHashMap::default();
        for &root in direct_proj_deps.keys() {
            let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut stack = vec![root];
            while let Some(cur) = stack.pop() {
                if let Some(neighbors) = direct_proj_deps.get(&cur) {
                    for &next in neighbors {
                        if next != root && visited.insert(next) {
                            stack.push(next);
                        }
                    }
                }
            }
            reachable_projects.insert(root, visited);
        }

        Self {
            types_by_name,
            fns_by_name,
            methods_by_type,
            files_by_stem,
            var_types,
            fn_owner_type,
            reachable_projects,
            strict_ecosystems,
        }
    }

    fn allows_cross_project(
        &self,
        graph: &WorkGraph,
        src_proj: Option<NodeIdx>,
        dst_proj: Option<NodeIdx>,
    ) -> bool {
        let (Some(sp), Some(dp)) = (src_proj, dst_proj) else {
            return true;
        };
        if sp == dp {
            return true;
        }
        let Some(eco) = project_ecosystem(graph, sp) else {
            return true;
        };
        if !self.strict_ecosystems.contains(&eco.to_ascii_lowercase()) {
            return true;
        }
        self.reachable_projects
            .get(&sp)
            .is_some_and(|set| set.contains(&dp))
    }

    fn resolve(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        target_name: &str,
        receiver: Option<&str>,
        kind: RelationshipKind,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let src_file = graph.owner_file(source);
        let src_proj = graph.owner_project(source);

        match kind {
            RelationshipKind::UsesType
            | RelationshipKind::InheritsFrom
            | RelationshipKind::Implements
            | RelationshipKind::Instantiates
            | RelationshipKind::Renders => {
                let cands = self.types_by_name.get(target_name)?;
                self.pick_best(graph, cands, src_file, src_proj, src_family)
            }
            RelationshipKind::DependsOn => {
                let norm = target_name.trim_start_matches("./").trim_start_matches("../");
                let tail = norm.rsplit(['.', '/', ':']).next().unwrap_or(norm);
                if let Some(cands) = self.files_by_stem.get(norm)
                    && let Some(hit) = self.pick_best(graph, cands, src_file, src_proj, src_family)
                {
                    return Some(hit);
                }
                self.files_by_stem
                    .get(tail)
                    .and_then(|c| self.pick_best(graph, c, src_file, src_proj, src_family))
            }
            RelationshipKind::Calls => {
                if let Some(recv) = receiver {
                    let clean_recv = recv
                        .strip_prefix("this.")
                        .or_else(|| recv.strip_prefix("self."))
                        .unwrap_or(recv)
                        .trim();

                    // Direct `this` / `self` call inside an enclosing type.
                    if matches!(recv, "this" | "self" | "Self" | "base" | "super")
                        && let Some(&owner_ty) = self.fn_owner_type.get(&source)
                    {
                        let tname = &graph.node(owner_ty).name;
                        if let Some(cands) =
                            self.methods_by_type.get(&(tname.clone(), target_name.to_owned()))
                            && let Some(hit) = self.pick_best(graph, cands, src_file, src_proj, src_family)
                        {
                            return Some(hit);
                        }
                    }

                    // Resolve receiver via function-local, enclosing-type, or file-level `var_bindings`.
                    let bound_type = self
                        .var_types
                        .get(&(source, clean_recv.to_owned()))
                        .or_else(|| {
                            self.fn_owner_type
                                .get(&source)
                                .and_then(|&t| self.var_types.get(&(t, clean_recv.to_owned())))
                        })
                        .or_else(|| {
                            src_file.and_then(|f| self.var_types.get(&(f, clean_recv.to_owned())))
                        })
                        .map(String::as_str)
                        .unwrap_or(clean_recv);

                    let short_ty = bound_type.rsplit(['.', ':']).next().unwrap_or(bound_type);
                    if let Some(cands) =
                        self.methods_by_type.get(&(short_ty.to_owned(), target_name.to_owned()))
                        && let Some(hit) = self.pick_best(graph, cands, src_file, src_proj, src_family)
                    {
                        return Some(hit);
                    }
                } else if let Some(&owner_ty) = self.fn_owner_type.get(&source) {
                    // Unqualified call inside a class — check sibling method first.
                    let tname = &graph.node(owner_ty).name;
                    if let Some(cands) =
                        self.methods_by_type.get(&(tname.clone(), target_name.to_owned()))
                        && let Some(hit) = self.pick_best(graph, cands, src_file, src_proj, src_family)
                    {
                        return Some(hit);
                    }
                }

                // Fallback to unambiguous or local function name match.
                let cands = self.fns_by_name.get(target_name)?;
                self.pick_best(graph, cands, src_file, src_proj, src_family)
            }
            _ => None,
        }
    }

    /// Ranks candidates deterministically while strictly enforcing `runtime_family` isolation
    /// and declared Layer 2 project dependency reachability.
    fn pick_best(
        &self,
        graph: &WorkGraph,
        candidates: &[NodeIdx],
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let mut best: Option<(u8, NodeIdx)> = None;
        let mut compatible_count = 0usize;
        let mut unique_global: Option<NodeIdx> = None;

        for &cand in candidates {
            if !graph.is_alive(cand) {
                continue;
            }
            let cfam = graph.runtime_family(cand);
            if src_family != 0 && cfam != 0 && src_family != cfam {
                continue;
            }
            let cand_proj = graph.owner_project(cand);
            if !self.allows_cross_project(graph, src_proj, cand_proj) {
                continue;
            }
            compatible_count += 1;
            unique_global = Some(cand);

            let score = if src_file.is_some() && graph.owner_file(cand) == src_file {
                3
            } else if src_proj.is_some() && cand_proj == src_proj {
                2
            } else {
                1
            };
            if best.is_none_or(|(bs, _)| score > bs) {
                best = Some((score, cand));
            }
        }

        match best {
            Some((score, idx)) if score >= 2 => Some(idx),
            Some((1, _)) if compatible_count == 1 => unique_global,
            _ => None,
        }
    }
}

#[inline]
fn project_ecosystem(graph: &WorkGraph, pidx: NodeIdx) -> Option<&str> {
    match graph.data(pidx) {
        NodeData::Project(p) if !p.ecosystem.is_empty() && !p.is_aggregator => {
            Some(p.ecosystem.as_str())
        }
        _ => None,
    }
}
