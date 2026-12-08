//! Layer 5 inter-procedural loop complexity propagator (mirrors C# `Layer5ComplexityPropagator.cs`).
//!
//! Computes `caller_loop_depth` and `transitive_loop_depth` across non-recursive `CALLS` chains
//! using iterative Tarjan SCC condensation + topological DAG longest-path propagation, and
//! stamps `in_loop` / `loop_depth` on resolved `Calls` edges.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, UnresolvedRef};
use rustc_hash::FxHashMap;
use serde_json::json;

use super::prop;

/// Runs inter-procedural loop-depth propagation in-place on `nodes` and `edges`:
/// 1. Backfills `max_loop_depth` / `effective_loop_depth` on `Function` nodes from enclosing `Loop`
///    `Scope`s when a language parser did not explicitly populate them.
/// 2. Computes the maximum call-site `loop_depth` for every resolved `Function -[:CALLS]-> Function`
///    edge (accounting for multiple call sites between the same caller and callee via `unresolved`).
/// 3. Computes Tarjan strongly-connected components (SCCs) iteratively and propagates
///    `caller_loop_depth` + `transitive_loop_depth` along the condensation DAG.
pub(super) fn propagate_loop_complexity(
    nodes: &mut [ExtractedNode],
    edges: &mut [ExtractedEdge],
    unresolved: &[UnresolvedRef],
) {
    let (fn_node_idx_by_id, loop_scopes_by_file) = index_functions_and_loop_scopes(nodes);
    let n_fns = fn_node_idx_by_id.len();
    if n_fns == 0 {
        return;
    }

    let (fn_array_node_idx, dense_by_id) =
        backfill_self_loop_depths(nodes, &fn_node_idx_by_id, &loop_scopes_by_file);

    let max_loop_by_caller_target = build_unresolved_call_loop_depths(
        nodes,
        unresolved,
        &dense_by_id,
        &fn_array_node_idx,
        &loop_scopes_by_file,
    );

    let edge_weights = stamp_resolved_call_edges(
        nodes,
        edges,
        &dense_by_id,
        &fn_array_node_idx,
        &loop_scopes_by_file,
        &max_loop_by_caller_target,
    );
    if edge_weights.is_empty() {
        return;
    }

    let mut adj: Vec<Vec<(usize, u32)>> = vec![Vec::new(); n_fns];
    for ((u, v), w) in edge_weights {
        adj[u].push((v, w));
    }

    let (scc_id, scc_members) = compute_tarjan_sccs(n_fns, &adj);
    let mut caller_loop_prefix = vec![0u32; n_fns];
    for comp in scc_members.iter().rev() {
        if comp.len() > 1 {
            let comp_max = comp
                .iter()
                .map(|&idx| caller_loop_prefix[idx])
                .max()
                .unwrap_or(0);
            for &idx in comp {
                caller_loop_prefix[idx] = comp_max;
            }
        }
        for &u in comp {
            let u_prefix = caller_loop_prefix[u];
            for &(v, weight) in &adj[u] {
                if scc_id[u] != scc_id[v] {
                    let candidate = u_prefix.saturating_add(weight);
                    if candidate > caller_loop_prefix[v] {
                        caller_loop_prefix[v] = candidate;
                    }
                }
            }
        }
    }

    write_propagated_loop_depths(nodes, &fn_array_node_idx, &caller_loop_prefix);
}

type LoopScopesMap = FxHashMap<String, Vec<(u32, u32, u32)>>;

fn index_functions_and_loop_scopes(
    nodes: &[ExtractedNode],
) -> (FxHashMap<String, usize>, LoopScopesMap) {
    let mut fn_node_idx_by_id: FxHashMap<String, usize> = FxHashMap::default();
    let mut loop_scopes_by_file: LoopScopesMap = FxHashMap::default();

    for (idx, n) in nodes.iter().enumerate() {
        match n.kind {
            NodeKind::Function => {
                fn_node_idx_by_id.insert(n.id.clone(), idx);
            }
            NodeKind::Scope => {
                if let Some((fp, range)) = extract_loop_scope_range(n) {
                    loop_scopes_by_file.entry(fp).or_default().push(range);
                }
            }
            _ => {}
        }
    }
    (fn_node_idx_by_id, loop_scopes_by_file)
}

fn extract_loop_scope_range(n: &ExtractedNode) -> Option<(String, (u32, u32, u32))> {
    let is_loop = prop(n, "scope_kind")
        .or_else(|| prop(n, "kind"))
        .and_then(|v| v.as_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("loop"));
    if !is_loop {
        return None;
    }
    let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
    if fp.is_empty() {
        return None;
    }
    let sl = prop(n, "start_line").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if sl == 0 {
        return None;
    }
    let el = prop(n, "end_line")
        .and_then(|v| v.as_u64())
        .unwrap_or(sl as u64) as u32;
    let ld = prop(n, "loop_depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(1)
        .max(1) as u32;
    Some((fp.to_owned(), (sl, el, ld)))
}

fn backfill_self_loop_depths(
    nodes: &mut [ExtractedNode],
    fn_node_idx_by_id: &FxHashMap<String, usize>,
    loop_scopes_by_file: &LoopScopesMap,
) -> (Vec<usize>, FxHashMap<String, usize>) {
    let n_fns = fn_node_idx_by_id.len();
    let mut fn_array_node_idx: Vec<usize> = Vec::with_capacity(n_fns);
    let mut dense_by_id: FxHashMap<String, usize> =
        FxHashMap::with_capacity_and_hasher(n_fns, Default::default());

    for (id, &node_idx) in fn_node_idx_by_id {
        let dense = fn_array_node_idx.len();
        dense_by_id.insert(id.clone(), dense);
        fn_array_node_idx.push(node_idx);

        let fn_node = &mut nodes[node_idx];
        if prop(fn_node, "max_loop_depth").is_none()
            && let Some(max_ld) = infer_fn_max_loop_depth(fn_node, loop_scopes_by_file)
        {
            fn_node.set_prop("max_loop_depth", json!(max_ld));
            if prop(fn_node, "effective_loop_depth").is_none() {
                fn_node.set_prop("effective_loop_depth", json!(max_ld));
            }
        }
    }
    (fn_array_node_idx, dense_by_id)
}

fn infer_fn_max_loop_depth(
    fn_node: &ExtractedNode,
    loop_scopes_by_file: &LoopScopesMap,
) -> Option<u32> {
    let fp = fn_node
        .file_path
        .as_deref()
        .or(fn_node.path.as_deref())
        .unwrap_or("");
    let fn_sl = prop(fn_node, "start_line").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let fn_el = prop(fn_node, "end_line").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if fn_sl == 0 || fn_el < fn_sl {
        return None;
    }
    let scopes = loop_scopes_by_file.get(fp)?;
    let max_ld = scopes
        .iter()
        .filter(|&&(sl, el, _)| sl >= fn_sl && el <= fn_el)
        .map(|&(_, _, ld)| ld)
        .max()
        .unwrap_or(0);
    (max_ld > 0).then_some(max_ld)
}

fn build_unresolved_call_loop_depths<'a>(
    nodes: &[ExtractedNode],
    unresolved: &'a [UnresolvedRef],
    dense_by_id: &FxHashMap<String, usize>,
    fn_array_node_idx: &[usize],
    loop_scopes_by_file: &LoopScopesMap,
) -> FxHashMap<(usize, &'a str), u32> {
    let mut max_loop_by_caller_target: FxHashMap<(usize, &'a str), u32> = FxHashMap::default();
    for uref in unresolved {
        if uref.kind != RelationshipKind::Calls {
            continue;
        }
        let (Some(line), Some(&caller_dense)) =
            (uref.line, dense_by_id.get(uref.from_id.as_str()))
        else {
            continue;
        };
        let caller_node = &nodes[fn_array_node_idx[caller_dense]];
        let fp = caller_node
            .file_path
            .as_deref()
            .or(caller_node.path.as_deref())
            .unwrap_or("");
        let ld = loop_depth_at_line(loop_scopes_by_file, fp, line);
        if ld > 0 {
            let short = uref
                .target_name
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(uref.target_name.as_str());
            let entry = max_loop_by_caller_target
                .entry((caller_dense, short))
                .or_insert(0);
            if ld > *entry {
                *entry = ld;
            }
        }
    }
    max_loop_by_caller_target
}

fn stamp_resolved_call_edges(
    nodes: &[ExtractedNode],
    edges: &mut [ExtractedEdge],
    dense_by_id: &FxHashMap<String, usize>,
    fn_array_node_idx: &[usize],
    loop_scopes_by_file: &LoopScopesMap,
    max_loop_by_caller_target: &FxHashMap<(usize, &str), u32>,
) -> FxHashMap<(usize, usize), u32> {
    let mut edge_weights: FxHashMap<(usize, usize), u32> = FxHashMap::default();
    for edge in edges.iter_mut() {
        if edge.kind != RelationshipKind::Calls {
            continue;
        }
        let (Some(&u), Some(&v)) = (
            dense_by_id.get(edge.from_id.as_str()),
            dense_by_id.get(edge.to_id.as_str()),
        ) else {
            continue;
        };
        if u == v {
            continue;
        }
        let caller_node = &nodes[fn_array_node_idx[u]];
        let callee_name = nodes[fn_array_node_idx[v]].name.as_str();
        let fp = caller_node
            .file_path
            .as_deref()
            .or(caller_node.path.as_deref())
            .unwrap_or("");
        let edge_line = edge
            .properties
            .iter()
            .find(|(k, _)| k == "line")
            .and_then(|(_, val)| val.as_u64())
            .unwrap_or(0) as u32;

        let mut weight = if edge_line > 0 {
            loop_depth_at_line(loop_scopes_by_file, fp, edge_line)
        } else {
            0
        };
        if let Some(&multi_w) = max_loop_by_caller_target.get(&(u, callee_name))
            && multi_w > weight
        {
            weight = multi_w;
        }
        if weight > 0 {
            edge.properties.push(("in_loop".to_owned(), json!(true)));
            edge.properties
                .push(("loop_depth".to_owned(), json!(weight)));
        }
        let entry = edge_weights.entry((u, v)).or_insert(0);
        if weight > *entry {
            *entry = weight;
        }
    }
    edge_weights
}

fn write_propagated_loop_depths(
    nodes: &mut [ExtractedNode],
    fn_array_node_idx: &[usize],
    caller_loop_prefix: &[u32],
) {
    for (dense_idx, &prefix) in caller_loop_prefix.iter().enumerate() {
        if prefix == 0 {
            continue;
        }
        let fn_node = &mut nodes[fn_array_node_idx[dense_idx]];
        let self_depth = prop(fn_node, "effective_loop_depth")
            .or_else(|| prop(fn_node, "max_loop_depth"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        fn_node.set_prop("caller_loop_depth", json!(prefix));
        fn_node.set_prop("transitive_loop_depth", json!(prefix.saturating_add(self_depth)));
    }
}

#[inline]
fn loop_depth_at_line(
    loop_scopes_by_file: &FxHashMap<String, Vec<(u32, u32, u32)>>,
    file_path: &str,
    line: u32,
) -> u32 {
    let Some(scopes) = loop_scopes_by_file.get(file_path) else {
        return 0;
    };
    let mut max_ld = 0u32;
    for &(sl, el, ld) in scopes {
        if line >= sl && line <= el && ld > max_ld {
            max_ld = ld;
        }
    }
    max_ld
}

/// Iterative Tarjan SCC algorithm matching C# `Layer5ComplexityPropagator.ComputeTarjanSccs`.
fn compute_tarjan_sccs(n: usize, adj: &[Vec<(usize, u32)>]) -> (Vec<usize>, Vec<Vec<usize>>) {
    let mut index = 0usize;
    let mut indices = vec![usize::MAX; n];
    let mut lowlink = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut scc_id = vec![usize::MAX; n];

    let mut tarjan_stack: Vec<usize> = Vec::new();
    let mut call_stack: Vec<(usize, usize)> = Vec::new();
    let mut scc_members: Vec<Vec<usize>> = Vec::new();

    for start in 0..n {
        if indices[start] != usize::MAX {
            continue;
        }

        indices[start] = index;
        lowlink[start] = index;
        index += 1;
        tarjan_stack.push(start);
        on_stack[start] = true;
        call_stack.push((start, 0));

        while let Some((u, edge_idx)) = call_stack.pop() {
            let neighbors = &adj[u];
            if edge_idx < neighbors.len() {
                call_stack.push((u, edge_idx + 1));
                let v = neighbors[edge_idx].0;
                if indices[v] == usize::MAX {
                    indices[v] = index;
                    lowlink[v] = index;
                    index += 1;
                    tarjan_stack.push(v);
                    on_stack[v] = true;
                    call_stack.push((v, 0));
                } else if on_stack[v] && indices[v] < lowlink[u] {
                    lowlink[u] = indices[v];
                }
            } else {
                if lowlink[u] == indices[u] {
                    let comp_idx = scc_members.len();
                    let mut comp = Vec::new();
                    while let Some(w) = tarjan_stack.pop() {
                        on_stack[w] = false;
                        scc_id[w] = comp_idx;
                        comp.push(w);
                        if w == u {
                            break;
                        }
                    }
                    scc_members.push(comp);
                }

                if let Some(&(parent, _)) = call_stack.last()
                    && lowlink[u] < lowlink[parent]
                {
                    lowlink[parent] = lowlink[u];
                }
            }
        }
    }

    (scc_id, scc_members)
}
