//! Layer 5 interprocedural `SemanticArgumentPropagator` (ported from C# `SemanticArgumentPropagator.cs`).
//!
//! Performs bottom-up fixed-point parameter & call-argument coloring across the resolved
//! call graph (up to `MAX_INTERPROCEDURAL_HOPS = 6`), mirroring colors across interface and
//! base-class counterpart methods without consuming hop budget, then materializes colored
//! `Parameter` nodes, `CallArgument` nodes, `HAS_PARAMETER`, `PASSES_ARGUMENT`, and `FLOWS_TO` edges.

use std::collections::VecDeque;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    CallSliceSignal, ExtractedEdge, ExtractedNode, FnParamSignal, ParameterNature, ids,
};
use rustc_hash::{FxHashMap, FxHashSet};

const MAX_INTERPROCEDURAL_HOPS: u8 = 6;

pub(crate) fn propagate_semantic_arguments(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    fn_params: &mut [FnParamSignal],
    call_slices: &mut [CallSliceSignal],
) {
    if fn_params.is_empty() && call_slices.is_empty() {
        return;
    }

    // Index functions and methods-by-type from already-materialized nodes & edges.
    let mut fn_name_by_id: FxHashMap<String, String> = FxHashMap::default();
    let mut file_id_by_path: FxHashMap<String, String> = FxHashMap::default();
    let mut existing_node_ids: FxHashSet<String> = FxHashSet::default();

    for n in nodes.iter() {
        existing_node_ids.insert(n.id.clone());
        if n.kind == NodeKind::Function {
            fn_name_by_id.insert(n.id.clone(), n.name.clone());
        } else if n.kind == NodeKind::File
            && let Some(p) = n.path.as_deref().or(n.file_path.as_deref())
        {
            file_id_by_path.insert(p.to_owned(), n.id.clone());
        }
    }

    let mut methods_by_type: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut incoming_callers: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut existing_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();

    for e in edges.iter() {
        existing_edges.insert((e.from_id.clone(), e.to_id.clone(), e.kind));
        match e.kind {
            RelationshipKind::HasMethod => {
                if fn_name_by_id.contains_key(&e.to_id) {
                    methods_by_type
                        .entry(e.from_id.clone())
                        .or_default()
                        .push(e.to_id.clone());
                }
            }
            RelationshipKind::Calls
                if fn_name_by_id.contains_key(&e.from_id)
                    && fn_name_by_id.contains_key(&e.to_id) =>
            {
                let list = incoming_callers.entry(e.to_id.clone()).or_default();
                if !list.contains(&e.from_id) {
                    list.push(e.from_id.clone());
                }
            }
            _ => {}
        }
    }

    // Build bidirectional counterpart method map across `Implements` / `InheritsFrom`.
    let mut counterparts: FxHashMap<String, Vec<String>> = FxHashMap::default();
    for e in edges.iter() {
        if !matches!(
            e.kind,
            RelationshipKind::Implements | RelationshipKind::InheritsFrom
        ) {
            continue;
        }
        let (Some(sub_methods), Some(base_methods)) = (
            methods_by_type.get(&e.from_id),
            methods_by_type.get(&e.to_id),
        ) else {
            continue;
        };
        for sub_fn in sub_methods {
            let Some(sub_name) = fn_name_by_id.get(sub_fn) else {
                continue;
            };
            for base_fn in base_methods {
                let Some(base_name) = fn_name_by_id.get(base_fn) else {
                    continue;
                };
                if sub_name == base_name {
                    let a = counterparts.entry(sub_fn.clone()).or_default();
                    if !a.contains(base_fn) {
                        a.push(base_fn.clone());
                    }
                    let b = counterparts.entry(base_fn.clone()).or_default();
                    if !b.contains(sub_fn) {
                        b.push(sub_fn.clone());
                    }
                }
            }
        }
    }

    // Index `fn_params` by `(fn_id, param_idx)` and `call_slices` by `caller_id`.
    let mut param_idx_map: FxHashMap<(String, usize), usize> = FxHashMap::default();
    for (pos, p) in fn_params.iter().enumerate() {
        param_idx_map.insert((p.fn_id.clone(), p.index), pos);
    }
    let mut slices_by_caller: FxHashMap<String, Vec<usize>> = FxHashMap::default();
    for (pos, s) in call_slices.iter().enumerate() {
        slices_by_caller
            .entry(s.caller_id.clone())
            .or_default()
            .push(pos);
    }

    // Phase A: Bottom-up fixed-point worklist coloring (up to 6 hops).
    let mut worklist: VecDeque<(String, usize, ParameterNature, String, u8)> = VecDeque::new();
    let mut enqueued: FxHashSet<(String, usize)> = FxHashSet::default();

    for p in fn_params.iter() {
        if let Some(nature) = p.nature
            && enqueued.insert((p.fn_id.clone(), p.index))
        {
            let sink = p
                .sink_callee
                .clone()
                .or_else(|| fn_name_by_id.get(&p.fn_id).cloned())
                .unwrap_or_default();
            worklist.push_back((p.fn_id.clone(), p.index, nature, sink, 0));
        }
    }

    while let Some((callee_id, param_idx, nature, sink_callee, hop)) = worklist.pop_front() {
        let Some(callee_name) = fn_name_by_id.get(&callee_id) else {
            continue;
        };

        // Mirror coloring across interface / base-class counterpart methods without consuming hop budget.
        if let Some(cp_list) = counterparts.get(&callee_id) {
            for cp_id in cp_list {
                if let Some(&pos) = param_idx_map.get(&(cp_id.clone(), param_idx))
                    && fn_params[pos].nature.is_none()
                {
                    fn_params[pos].nature = Some(nature);
                    fn_params[pos].sink_callee = Some(sink_callee.clone());
                    if enqueued.insert((cp_id.clone(), param_idx)) {
                        worklist.push_back((
                            cp_id.clone(),
                            param_idx,
                            nature,
                            sink_callee.clone(),
                            hop,
                        ));
                    }
                }
            }
        }

        // Also color any default-parameter self-slice recorded on `callee_id` itself.
        if let Some(self_slices) = slices_by_caller.get(&callee_id) {
            for &s_pos in self_slices {
                let slice = &mut call_slices[s_pos];
                if slice.arg_index == param_idx
                    && method_matches_slice(callee_name, &slice.method_name)
                    && slice.nature.is_none()
                {
                    slice.nature = Some(nature);
                }
            }
        }

        let Some(caller_ids) = incoming_callers.get(&callee_id) else {
            continue;
        };
        for caller_id in caller_ids {
            let Some(slice_indices) = slices_by_caller.get(caller_id) else {
                continue;
            };
            for &s_pos in slice_indices {
                let slice = &mut call_slices[s_pos];
                if slice.arg_index != param_idx {
                    continue;
                }
                if !method_matches_slice(callee_name, &slice.method_name) {
                    continue;
                }
                if slice.nature.is_none() {
                    slice.nature = Some(nature);
                }
                if hop < MAX_INTERPROCEDURAL_HOPS
                    && let Some(caller_p_idx) = slice.referenced_param_index
                    && let Some(&p_pos) = param_idx_map.get(&(caller_id.clone(), caller_p_idx))
                    && fn_params[p_pos].nature.is_none()
                {
                    fn_params[p_pos].nature = Some(nature);
                    fn_params[p_pos].sink_callee = Some(sink_callee.clone());
                    if enqueued.insert((caller_id.clone(), caller_p_idx)) {
                        worklist.push_back((
                            caller_id.clone(),
                            caller_p_idx,
                            nature,
                            sink_callee.clone(),
                            hop + 1,
                        ));
                    }
                }
            }
        }
    }

    // Phase B: Materialize colored `Parameter` and `CallArgument` nodes + `FLOWS_TO`.
    materialize_colored_signals(
        nodes,
        edges,
        fn_params,
        call_slices,
        &file_id_by_path,
        &mut existing_node_ids,
        &mut existing_edges,
    );

    // Phase C: Ground Layer 4 semantic targets (`Table`, `Procedure`, `Endpoint`, `ExternalService`, `Topic`)
    // downward onto colored `CallArgument` nodes via `TARGETED_BY`, and resolve any newly materialized
    // internal workspace host `ExternalService` nodes into direct `ServiceCall` edges.
    let mut grounded = super::target_grounder::ground_semantic_targets(nodes, &mut existing_edges);
    edges.append(&mut grounded);
    crate::resolver::resolve_and_prune_internal_external_services(nodes, edges);
}

fn materialize_colored_signals(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    fn_params: &[FnParamSignal],
    call_slices: &[CallSliceSignal],
    file_id_by_path: &FxHashMap<String, String>,
    existing_node_ids: &mut FxHashSet<String>,
    existing_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let mut param_id_by_fn_idx: FxHashMap<(String, usize), String> = FxHashMap::default();
    let mut new_nodes: Vec<ExtractedNode> = Vec::new();
    let mut new_edges: Vec<ExtractedEdge> = Vec::new();

    for p in fn_params.iter() {
        let Some(nature) = p.nature else {
            continue;
        };
        if p.is_test {
            continue;
        }
        let p_id = ids::param_id(&p.fn_id, p.index, &p.name);
        param_id_by_fn_idx.insert((p.fn_id.clone(), p.index), p_id.clone());
        if existing_node_ids.insert(p_id.clone()) {
            new_nodes.push(build_param_node(&p_id, p, nature));
        }
        if existing_edges.insert((p.fn_id.clone(), p_id.clone(), RelationshipKind::HasParameter)) {
            new_edges.push(ExtractedEdge::new(
                &p.fn_id,
                &p_id,
                RelationshipKind::HasParameter,
            ));
        }
        if let Some(fid) = file_id_by_path.get(&p.file_path)
            && existing_edges.insert((p_id.clone(), fid.clone(), RelationshipKind::DeclaredIn))
        {
            new_edges.push(ExtractedEdge::new(&p_id, fid, RelationshipKind::DeclaredIn));
        }
    }

    for s in call_slices.iter() {
        let Some(nature) = s.nature else {
            continue;
        };
        if s.is_test {
            continue;
        }
        let arg_id = format!("ws:arg:{}:{}:{}:{}", s.file_path, s.line, s.col, s.arg_index);
        if existing_node_ids.insert(arg_id.clone()) {
            new_nodes.push(build_call_arg_node(&arg_id, s, nature));
        }
        if existing_edges.insert((
            s.caller_id.clone(),
            arg_id.clone(),
            RelationshipKind::PassesArgument,
        )) {
            new_edges.push(ExtractedEdge::new(
                &s.caller_id,
                &arg_id,
                RelationshipKind::PassesArgument,
            ));
        }
        if let Some(fid) = file_id_by_path.get(&s.file_path)
            && existing_edges.insert((arg_id.clone(), fid.clone(), RelationshipKind::DeclaredIn))
        {
            new_edges.push(ExtractedEdge::new(
                &arg_id,
                fid,
                RelationshipKind::DeclaredIn,
            ));
        }
        if let Some(p_idx) = s.referenced_param_index
            && let Some(param_id) = param_id_by_fn_idx.get(&(s.caller_id.clone(), p_idx))
            && existing_edges.insert((
                param_id.clone(),
                arg_id.clone(),
                RelationshipKind::FlowsTo,
            ))
        {
            new_edges.push(ExtractedEdge::new(
                param_id,
                &arg_id,
                RelationshipKind::FlowsTo,
            ));
        }

        // Materialize interprocedurally discovered `Topic`, `Table`, and `ExternalService` targets.
        materialize_propagated_target(
            s,
            nature,
            nodes,
            existing_node_ids,
            existing_edges,
            &mut new_nodes,
            &mut new_edges,
        );
    }

    nodes.append(&mut new_nodes);
    edges.append(&mut new_edges);
}

fn materialize_propagated_target(
    s: &CallSliceSignal,
    nature: ParameterNature,
    nodes: &mut [ExtractedNode],
    existing_node_ids: &mut FxHashSet<String>,
    existing_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let raw = s.raw_expr.trim();
    let unquoted = raw.trim_matches(|c| matches!(c, '\'' | '"' | '`')).trim();
    if unquoted.is_empty() {
        return;
    }

    match nature {
        ParameterNature::SqlQuery => {
            materialize_propagated_sql(
                s,
                unquoted,
                existing_node_ids,
                existing_edges,
                new_nodes,
                new_edges,
            );
        }
        ParameterNature::UrlOrRoute
            if s.referenced_param_index.is_none()
                && (unquoted.starts_with("http://") || unquoted.starts_with("https://")) =>
        {
            materialize_propagated_http_client_url(
                s,
                unquoted,
                nodes,
                existing_node_ids,
                existing_edges,
                new_nodes,
                new_edges,
            );
        }
        _ => {}
    }
}

fn is_http_client_wrapper_callee(callee: &str) -> bool {
    let low = callee.rsplit('.').next().unwrap_or(callee).to_ascii_lowercase();
    !low.is_empty()
        && ce_ontology::EndpointVerb::from_token_ci(&low).is_none()
        && !matches!(low.as_str(), "fetch" | "axios" | "request")
        && (low.contains("fetch")
            || low.contains("axios")
            || low.contains("http")
            || low.contains("request")
            || low.contains("beacon"))
}

fn materialize_propagated_http_client_url(
    s: &CallSliceSignal,
    unquoted: &str,
    nodes: &mut [ExtractedNode],
    existing_node_ids: &mut FxHashSet<String>,
    existing_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    if !is_http_client_wrapper_callee(&s.callee) {
        return;
    }
    let trimmed = unquoted.split("${").next().unwrap_or(unquoted);
    let Some(u) = ce_parsers_shared::uri::parse_uri(trimmed) else {
        return;
    };
    if !u.is_remote_rpc_endpoint() {
        return;
    }
    let ext_id = ids::external_service_id(u.scheme, u.host);
    if existing_node_ids.insert(ext_id.clone()) {
        new_nodes.push(
            ExtractedNode::new(&ext_id, NodeKind::ExternalService, u.host)
                .with_path(&s.file_path)
                .with_file_path(&s.file_path)
                .with_prop("scheme", u.scheme.to_ascii_lowercase())
                .with_prop("host", u.host)
                .with_prop("url", unquoted),
        );
    } else if let Some(existing) = nodes
        .iter_mut()
        .find(|n| n.id == ext_id && n.prop("from_config").and_then(|v| v.as_bool()) == Some(true))
    {
        existing.properties.retain(|(k, _)| k != "from_config");
        existing.name = u.host.to_owned();
        existing.file_path = Some(s.file_path.clone());
    }
    if existing_edges.insert((
        s.caller_id.clone(),
        ext_id.clone(),
        RelationshipKind::ServiceCall,
    )) {
        new_edges.push(
            ExtractedEdge::new(&s.caller_id, &ext_id, RelationshipKind::ServiceCall)
                .with_prop("url", unquoted),
        );
    }
}

fn materialize_propagated_sql(
    s: &CallSliceSignal,
    unquoted: &str,
    existing_node_ids: &mut FxHashSet<String>,
    existing_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    if !ce_parsers_shared::looks_like_sql(unquoted) {
        return;
    }
    for op in ce_parsers_shared::extract_sql_table_ops(unquoted) {
        let tid = ids::table_id_with_schema(op.schema.as_deref(), &op.table_name);
        if existing_node_ids.insert(tid.clone()) {
            let mut tbl_node = ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
                .with_path(&s.file_path)
                .with_file_path(&s.file_path);
            if let Some(ref sch) = op.schema {
                tbl_node = tbl_node.with_prop("schema", sch.as_str());
            }
            new_nodes.push(tbl_node);
        }
        let rel = if op.is_write {
            RelationshipKind::WritesTo
        } else {
            RelationshipKind::ReadsFrom
        };
        if existing_edges.insert((s.caller_id.clone(), tid.clone(), rel)) {
            new_edges.push(ExtractedEdge::new(&s.caller_id, &tid, rel));
        }
    }
    if !unquoted.contains("\\`")
        && !unquoted
            .split('(')
            .next()
            .unwrap_or(unquoted)
            .contains("${")
    {
        for proc_name in ce_parsers_shared::extract_sql_called_procedures(unquoted) {
            let pid = ids::procedure_id(&proc_name);
            if existing_node_ids.insert(pid.clone()) {
                new_nodes.push(
                    ExtractedNode::new(&pid, NodeKind::Procedure, &proc_name)
                        .with_path(&s.file_path)
                        .with_file_path(&s.file_path),
                );
            }
            if existing_edges.insert((s.caller_id.clone(), pid.clone(), RelationshipKind::Calls)) {
                new_edges.push(ExtractedEdge::new(&s.caller_id, &pid, RelationshipKind::Calls));
            }
        }
    }
}

fn build_param_node(p_id: &str, p: &FnParamSignal, nature: ParameterNature) -> ExtractedNode {
    let mut p_node = ExtractedNode::new(p_id, NodeKind::Parameter, &p.name)
        .with_path(&p.file_path)
        .with_file_path(&p.file_path)
        .with_language(&p.language)
        .with_prop("function_symbol", p.fn_id.as_str())
        .with_prop("index", p.index as u32)
        .with_prop("line", p.line)
        .with_prop("start_line", p.line)
        .with_prop("nature", nature.as_str())
        .with_prop("is_test", p.is_test);
    if !p.data_type.is_empty() {
        p_node = p_node.with_prop("data_type", p.data_type.as_str());
    }
    if let Some(ref sc) = p.sink_callee {
        p_node = p_node.with_prop("sink_callee", sc.as_str());
    }
    p_node
}

fn build_call_arg_node(arg_id: &str, s: &CallSliceSignal, nature: ParameterNature) -> ExtractedNode {
    let arg_name = format_call_arg_display_name(s);
    ExtractedNode::new(arg_id, NodeKind::CallArgument, &arg_name)
        .with_path(&s.file_path)
        .with_file_path(&s.file_path)
        .with_prop("callee", s.callee.as_str())
        .with_prop("arg_index", s.arg_index as u32)
        .with_prop("raw_expression", s.raw_expr.as_str())
        .with_prop("nature", nature.as_str())
        .with_prop("line", s.line)
        .with_prop("start_line", s.line)
        .with_prop("column", s.col)
        .with_prop("is_test", s.is_test)
}

fn format_call_arg_display_name(s: &CallSliceSignal) -> String {
    let callee_short = s.callee.rsplit(['.', ':']).next().unwrap_or(&s.callee);
    if !s.method_name.is_empty() && callee_short != s.method_name {
        format!("{}({})", s.callee, s.method_name)
    } else {
        format!("{}[{}]", s.callee, s.arg_index)
    }
}

#[inline]
fn method_matches_slice(callee_name: &str, slice_method: &str) -> bool {
    if callee_name == slice_method {
        return true;
    }
    let short = slice_method
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(slice_method);
    callee_name == short
}
