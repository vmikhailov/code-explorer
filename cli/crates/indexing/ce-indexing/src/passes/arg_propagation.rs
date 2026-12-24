//! Stage 5.4: Inter-procedural call-argument propagation across resolved `Calls` edges.

use ce_ontology::{
    CallArgumentProps, CallLiteralRole, EdgeData, GraphNode, NodeData, NodeKind, ParameterNature,
    RelationshipKind, TableProps,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::passes::{GraphPass, PassContext, PassProgress, PassStats};

const MAX_PROPAGATION_ROUNDS: usize = 4;

pub struct ArgPropagationPass;

impl GraphPass for ArgPropagationPass {
    fn name(&self) -> &'static str {
        "5.4_arg_propagation"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        self.run_with_progress(ctx, &PassProgress::noop())
    }

    fn run_with_progress(
        &self,
        ctx: &mut PassContext<'_>,
        progress: &PassProgress<'_>,
    ) -> PassStats {
        let mut stats = PassStats::default();
        let prof = ctx.profile_enabled();
        let t0 = std::time::Instant::now();

        // `(fn_idx, position) -> param_name`.
        let mut param_names: FxHashMap<(NodeIdx, u16), String> = FxHashMap::default();
        for fp in &ctx.scratch.fn_params {
            param_names.insert((fp.function, fp.position), fp.name.clone());
        }

        // `(caller, callee_short_name) -> Vec<callee_idx>` from resolved `Calls` edges,
        // expanded across direct interface/base methods -> concrete implementations.
        // Skip redundant `(Derived)-[:IMPLEMENTS]->(Iface)` shortcuts already inherited via
        // `(Derived)-[:INHERITS_FROM]->+(Base)-[:IMPLEMENTS]->(Iface)` so incremental runs
        // (which hydrate `DerivedEdgesPass`'s transitive `IMPLEMENTS` edges) match full scans
        // identically without transitive fan-out explosions on large OOP hierarchies.
        let mut type_inherits: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut type_implements_set: FxHashSet<(NodeIdx, NodeIdx)> = FxHashSet::default();
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
            for e in ctx.graph.out_edges(tidx) {
                if ctx.graph.node(e.to).kind() == NodeKind::Type && e.to != tidx {
                    match e.kind {
                        RelationshipKind::InheritsFrom => {
                            type_inherits.entry(tidx).or_default().push(e.to);
                        }
                        RelationshipKind::Implements => {
                            type_implements_set.insert((tidx, e.to));
                        }
                        _ => {}
                    }
                }
            }
        }
        let is_inherited_implements = |tidx: NodeIdx, iface: NodeIdx| -> bool {
            let Some(immediate) = type_inherits.get(&tidx) else {
                return false;
            };
            let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut queue: Vec<(NodeIdx, u8)> = Vec::new();
            visited.insert(tidx);
            for &b in immediate {
                if visited.insert(b) {
                    queue.push((b, 1));
                }
            }
            let mut cursor = 0usize;
            while cursor < queue.len() {
                let (cur, depth) = queue[cursor];
                cursor += 1;
                if type_implements_set.contains(&(cur, iface)) {
                    return true;
                }
                if depth < 8
                    && let Some(parents) = type_inherits.get(&cur)
                {
                    for &p in parents {
                        if visited.insert(p) {
                            queue.push((p, depth + 1));
                        }
                    }
                }
            }
            false
        };
        let mut type_impls: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
            for e in ctx.graph.out_edges(tidx) {
                if ctx.graph.node(e.to).kind() == NodeKind::Type
                    && e.to != tidx
                    && (e.kind == RelationshipKind::InheritsFrom
                        || (e.kind == RelationshipKind::Implements
                            && !is_inherited_implements(tidx, e.to)))
                {
                    type_impls.entry(e.to).or_default().push(tidx);
                }
            }
        }
        let mut type_methods: FxHashMap<(NodeIdx, String), Vec<NodeIdx>> = FxHashMap::default();
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
            for e in ctx.graph.out_edges(tidx) {
                if e.kind == RelationshipKind::HasMethod
                    && ctx.graph.node(e.to).kind() == NodeKind::Function
                {
                    type_methods
                        .entry((tidx, ctx.graph.node(e.to).name.clone()))
                        .or_default()
                        .push(e.to);
                }
            }
        }
        let mut iface_to_impl_fns: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut impl_to_iface_fns: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        for (&iface_ty, impl_tys) in &type_impls {
            for e in ctx.graph.out_edges(iface_ty) {
                if e.kind == RelationshipKind::HasMethod
                    && ctx.graph.node(e.to).kind() == NodeKind::Function
                {
                    let mname = ctx.graph.node(e.to).name.clone();
                    for &impl_ty in impl_tys {
                        if let Some(impl_fns) = type_methods.get(&(impl_ty, mname.clone())) {
                            for &impl_fn in impl_fns {
                                iface_to_impl_fns.entry(e.to).or_default().push(impl_fn);
                                impl_to_iface_fns.entry(impl_fn).or_default().push(e.to);
                            }
                        }
                    }
                }
            }
        }

        let mut call_targets: FxHashMap<NodeIdx, FxHashMap<String, Vec<NodeIdx>>> =
            FxHashMap::default();
        for caller in ctx.graph.alive_nodes() {
            for e in ctx.graph.out_edges(caller) {
                if e.kind == RelationshipKind::Calls {
                    let cname = ctx.graph.node(e.to).name.clone();
                    let list = call_targets
                        .entry(caller)
                        .or_default()
                        .entry(cname)
                        .or_default();
                    list.push(e.to);
                    if let Some(impls) = iface_to_impl_fns.get(&e.to) {
                        for &imp in impls {
                            if !list.contains(&imp) {
                                list.push(imp);
                            }
                        }
                    }
                }
            }
        }

        progress.report(0.08, || "Propagating inter-procedural call arguments...".to_owned());

        let t_targets_ms = t0.elapsed().as_millis();
        let t1 = std::time::Instant::now();
        let mut const_rounds = 0usize;
        // `(callee_fn, param_name) -> unique constant value across call sites`.
        if !ctx.scratch.fn_params.is_empty() && !ctx.scratch.call_slices.is_empty() {
            let mut param_values: FxHashMap<(NodeIdx, String), Option<String>> =
                FxHashMap::default();
            let total_slices = ctx.scratch.call_slices.len();

            for round in 0..MAX_PROPAGATION_ROUNDS {
                const_rounds += 1;
                let mut changed = false;
                let round_base = 0.08 + (round as f32 / MAX_PROPAGATION_ROUNDS as f32) * 0.22;
                let round_span = 0.22 / MAX_PROPAGATION_ROUNDS as f32;

                for (i, cs) in ctx.scratch.call_slices.iter().enumerate() {
                    if total_slices > 0 && (round > 0 || i > 0) && (i & 0xFF) == 0 {
                        let frac = round_base + (i as f32 / total_slices as f32) * round_span;
                        let pct = crate::passes::local_pct(
                            round * total_slices + i,
                            MAX_PROPAGATION_ROUNDS * total_slices,
                        );
                        progress.tick(frac, "Propagating call arguments", Some(pct));
                    }
                    let Some(ref val) = cs.resolved_value else {
                        continue;
                    };
                    let Some(callees) = call_targets
                        .get(&cs.caller)
                        .and_then(|m| m.get(cs.callee_name.as_str()))
                    else {
                        continue;
                    };
                    for &callee in callees {
                        // Never propagate synthetic test-fixture arguments from test callers
                        // into production callee parameters.
                        if is_test_caller(ctx.graph, cs.caller)
                            && !is_test_caller(ctx.graph, callee)
                        {
                            continue;
                        }
                        let Some(pname) = param_names.get(&(callee, cs.arg_index)) else {
                            continue;
                        };
                        let key = (callee, pname.clone());
                        match param_values.get_mut(&key) {
                            None => {
                                param_values.insert(key, Some(val.clone()));
                                changed = true;
                            }
                            Some(slot) if slot.as_deref() != Some(val.as_str()) => {
                                *slot = None;
                            }
                            _ => {}
                        }
                    }
                }

                for cs in &mut ctx.scratch.call_slices {
                    if cs.resolved_value.is_some() {
                        continue;
                    }
                    let raw = cs.raw_expr.trim();
                    if let Some(Some(val)) = param_values.get(&(cs.caller, raw.to_owned())) {
                        cs.resolved_value = Some(val.clone());
                        stats.refs_resolved += 1;
                        changed = true;
                    }
                }

                if !changed {
                    break;
                }
            }
        }

        let t_const_prop_ms = t1.elapsed().as_millis();
        let const_prop_resolved = stats.refs_resolved;
        let t2 = std::time::Instant::now();
        // Lookup tables for constants, local member initializers, and existing `Table` nodes.
        let mut const_by_file: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        for (&fidx, entries) in &ctx.scratch.const_tables {
            for e in entries {
                const_by_file.insert((fidx, e.name.clone()), e.value.clone());
            }
        }
        let mut member_init_by_file: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        for midx in ctx.graph.nodes_of_kind(NodeKind::Member) {
            if let NodeData::Member(mp) = ctx.graph.data(midx)
                && let Some(ref init) = mp.initializer_preview
                && let Some(fidx) = ctx.graph.owner_file(midx)
            {
                let mname = &ctx.graph.node(midx).name;
                member_init_by_file.insert((fidx, mname.clone()), init.clone());
                if let Some((_, short)) = mname.rsplit_once('.') {
                    member_init_by_file
                        .entry((fidx, short.to_owned()))
                        .or_insert_with(|| init.clone());
                }
            }
        }
        let mut var_init_by_scope: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        for vb in &ctx.scratch.var_bindings {
            if !vb.var_name.is_empty() && !vb.type_name.is_empty() {
                var_init_by_scope
                    .entry((vb.scope, vb.var_name.clone()))
                    .or_insert_with(|| vb.type_name.clone());
            }
        }
        let mut tables_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Table) {
            tables_by_name
                .entry(ctx.graph.node(tidx).name.to_ascii_lowercase())
                .or_insert(tidx);
        }

        // Index function `Parameter` nodes.
        let mut fn_param_by_name: FxHashMap<NodeIdx, FxHashMap<String, NodeIdx>> =
            FxHashMap::default();
        let mut fn_param_by_pos: FxHashMap<(NodeIdx, u16), NodeIdx> = FxHashMap::default();
        let mut fn_has_receiver_param: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut param_natures: FxHashMap<NodeIdx, ParameterNature> = FxHashMap::default();
        for fn_idx in ctx.graph.nodes_of_kind(NodeKind::Function) {
            for e in ctx.graph.out_edges(fn_idx) {
                if e.kind == RelationshipKind::HasParameter
                    && let NodeData::Parameter(pp) = ctx.graph.data(e.to)
                {
                    let pname = ctx.graph.node(e.to).name.clone();
                    if pp.position == 0
                        && ce_semantics::typed_bridge::is_receiver_param_name(&pname)
                    {
                        fn_has_receiver_param.insert(fn_idx);
                    }
                    if let Some(n) = pp.nature.or_else(|| {
                        ce_semantics::typed_bridge::classify_param_nature_generic(
                            &pname,
                            pp.data_type.as_deref(),
                        )
                        .or_else(|| {
                            param_nature_from_label(
                                ce_semantics::ast_common::classify_call_literal_nature(
                                    "",
                                    0,
                                    &pname,
                                ),
                            )
                        })
                    }) {
                        param_natures.insert(e.to, n);
                    }
                    fn_param_by_name
                        .entry(fn_idx)
                        .or_default()
                        .insert(pname, e.to);
                    fn_param_by_pos.insert((fn_idx, pp.position), e.to);
                }
            }
        }

        let callee_param_pos = |callee: NodeIdx, arg_pos: u16, has_receiver: bool| -> u16 {
            if has_receiver && fn_has_receiver_param.contains(&callee) {
                arg_pos.saturating_add(1)
            } else {
                arg_pos
            }
        };

        let t_aux_ms = t2.elapsed().as_millis();
        let t3 = std::time::Instant::now();
        let mut nat_rounds = 0usize;
        // Backward interprocedural ParameterNature propagation from sinks & call slices.
        let total_slices_bw = ctx.scratch.call_slices.len();
        for round in 0..MAX_PROPAGATION_ROUNDS {
            nat_rounds += 1;
            let mut changed = false;
            let round_base = 0.32 + (round as f32 / MAX_PROPAGATION_ROUNDS as f32) * 0.24;
            let round_span = 0.24 / MAX_PROPAGATION_ROUNDS as f32;
            for (i, cs) in ctx.scratch.call_slices.iter().enumerate() {
                if total_slices_bw > 0 && (round > 0 || i > 0) && (i & 0xFF) == 0 {
                    let frac = round_base + (i as f32 / total_slices_bw as f32) * round_span;
                    let pct = crate::passes::local_pct(
                        round * total_slices_bw + i,
                        MAX_PROPAGATION_ROUNDS * total_slices_bw,
                    );
                    progress.tick(frac, "Inferring parameter natures", Some(pct));
                }
                let Some(caller_params) = fn_param_by_name.get(&cs.caller) else {
                    continue;
                };
                let lang = fn_language(ctx.graph, cs.caller);
                let direct = resolve_call_sink_nature(
                    ctx.semantics.profile_for_language(lang),
                    &cs.callee_name,
                    cs.arg_index,
                );
                let has_recv = cs.receiver.as_deref().is_some_and(|r| !r.is_empty());
                let via_callee = call_targets
                    .get(&cs.caller)
                    .and_then(|m| m.get(cs.callee_name.as_str()))
                    .and_then(|cals| {
                        cals.iter().find_map(|&c| {
                            let target_pos = callee_param_pos(c, cs.arg_index, has_recv);
                            fn_param_by_pos
                                .get(&(c, target_pos))
                                .and_then(|p| param_natures.get(p).copied())
                        })
                    });
                let Some(nature) = direct.or(via_callee) else {
                    continue;
                };
                for tok in ident_tokens(&cs.raw_expr) {
                    if let Some(&pidx) = caller_params.get(tok)
                        && !param_natures.contains_key(&pidx)
                    {
                        param_natures.insert(pidx, nature);
                        changed = true;
                    }
                }
            }
            let mut iface_fn_ids: Vec<NodeIdx> = iface_to_impl_fns.keys().copied().collect();
            iface_fn_ids.sort_by_key(|n| n.0);
            for iface_fn in iface_fn_ids {
                let Some(impl_fns) = iface_to_impl_fns.get(&iface_fn) else {
                    continue;
                };
                for pos in 0..8u16 {
                    let Some(&iface_p) = fn_param_by_pos.get(&(iface_fn, pos)) else {
                        continue;
                    };
                    let impl_nat = impl_fns.iter().find_map(|&imf| {
                        fn_param_by_pos
                            .get(&(imf, pos))
                            .and_then(|p| param_natures.get(p).copied())
                    });
                    if let Some(n) = impl_nat
                        && !param_natures.contains_key(&iface_p)
                    {
                        param_natures.insert(iface_p, n);
                        changed = true;
                    }
                    if let Some(&n) = param_natures.get(&iface_p) {
                        for &imf in impl_fns {
                            if let Some(&imp_p) = fn_param_by_pos.get(&(imf, pos))
                                && !param_natures.contains_key(&imp_p)
                            {
                                param_natures.insert(imp_p, n);
                                changed = true;
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut param_ids: Vec<NodeIdx> = param_natures.keys().copied().collect();
        param_ids.sort_by_key(|n| n.0);
        for pidx in param_ids {
            if let Some(&nature) = param_natures.get(&pidx)
                && let NodeData::Parameter(pp) = ctx.graph.data_mut(pidx)
                && pp.nature != Some(nature)
            {
                pp.nature = Some(nature);
            }
        }
        let t_nat_prop_ms = t3.elapsed().as_millis();
        progress.milestone(
            0.56,
            format!(
                "Inferred {} parameter natures in {t_nat_prop_ms}ms.",
                param_natures.len()
            ),
        );
        let t4 = std::time::Instant::now();
        type SliceInfoVal<'a> = (&'a str, Option<&'a str>);
        let mut slice_info: FxHashMap<(NodeIdx, u16, u32, String), SliceInfoVal<'_>> =
            FxHashMap::default();
        let mut slice_info_fallback: FxHashMap<(NodeIdx, u16, u32), SliceInfoVal<'_>> =
            FxHashMap::default();
        let has_http_sinks = ctx.graph.nodes_of_kind(NodeKind::Endpoint).next().is_some()
            || ctx
                .graph
                .nodes_of_kind(NodeKind::ExternalService)
                .next()
                .is_some();
        let mut slices_by_fn_line: FxHashMap<(NodeIdx, u32), Vec<(u16, &str)>> =
            FxHashMap::default();
        let total_slices_idx = ctx.scratch.call_slices.len();
        for (i, cs) in ctx.scratch.call_slices.iter().enumerate() {
            if total_slices_idx > 0 && i > 0 && (i & 0x3FF) == 0 {
                let frac = 0.58 + (i as f32 / total_slices_idx as f32) * 0.10;
                let pct = crate::passes::local_pct(i, total_slices_idx);
                progress.tick(frac, "Indexing call slices", Some(pct));
            }
            slice_info
                .entry((cs.caller, cs.arg_index, cs.line, cs.raw_expr.trim().to_owned()))
                .or_insert((cs.callee_name.as_str(), cs.resolved_value.as_deref()));
            slice_info_fallback
                .entry((cs.caller, cs.arg_index, cs.line))
                .or_insert((cs.callee_name.as_str(), cs.resolved_value.as_deref()));
            if has_http_sinks && cs.line != 0 && !cs.raw_expr.is_empty() {
                slices_by_fn_line
                    .entry((cs.caller, cs.line))
                    .or_default()
                    .push((cs.arg_index, cs.raw_expr.as_str()));
            }
        }
        let mut flows: Vec<(NodeIdx, NodeIdx)> = Vec::new();
        let mut targeted: Vec<(NodeIdx, NodeIdx)> = Vec::new();
        let mut new_table_links: Vec<(String, NodeIdx)> = Vec::new();
        let mut composite_suffixes: Vec<(NodeIdx, u16, u32, String, Option<String>)> = Vec::new();
        let mut sink_args_to_materialize: Vec<(NodeIdx, NodeIdx, u16, u32, String)> = Vec::new();
        let mut existing_arg_keys: rustc_hash::FxHashSet<(NodeIdx, u16, u32, String)> =
            rustc_hash::FxHashSet::default();
        let mut next_slot_by_line_pos: FxHashMap<(NodeIdx, u32, u16), u32> = FxHashMap::default();
        let fn_list = ctx.graph.collect_kind(NodeKind::Function);
        let total_fns = fn_list.len();
        for (fn_i, fn_idx) in fn_list.into_iter().enumerate() {
            if total_fns > 0 && fn_i > 0 && (fn_i & 0xFF) == 0 {
                let frac = 0.68 + (fn_i as f32 / total_fns as f32) * 0.30;
                let pct = crate::passes::local_pct(fn_i, total_fns);
                progress.tick(frac, "Grounding function argument sinks", Some(pct));
            }
            let owner_file = ctx.graph.owner_file(fn_idx);
            let fn_lang = fn_language(ctx.graph, fn_idx).to_owned();
            let fn_profile = ctx.semantics.profile_for_language(&fn_lang);
            // Collect function's direct semantic sinks for canonical `(Sink)-[:TARGETED_BY]->(CallArgument)` grounding.
            let mut fn_tables: Vec<(NodeIdx, String)> = Vec::new();
            let mut fn_endpoints: Vec<(NodeIdx, String, u32)> = Vec::new();
            let mut fn_externals: Vec<(NodeIdx, String, u32)> = Vec::new();
            let mut fn_procs: Vec<(NodeIdx, String, u32)> = Vec::new();
            let mut fn_args: Vec<(NodeIdx, u16, u32, String, Option<String>)> = Vec::new();
            for e in ctx.graph.out_edges(fn_idx) {
                match e.kind {
                    RelationshipKind::PassesArgument => {
                        if let NodeData::CallArgument(cap) = ctx.graph.data(e.to) {
                            existing_arg_keys.insert((
                                fn_idx,
                                cap.position,
                                cap.line,
                                cap.expression.trim().to_owned(),
                            ));
                            *next_slot_by_line_pos
                                .entry((fn_idx, cap.line, cap.position))
                                .or_insert(0) += 1;
                            fn_args.push((
                                e.to,
                                cap.position,
                                cap.line,
                                cap.expression.clone(),
                                cap.callee.clone(),
                            ));
                        }
                    }
                    RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                        if ctx.graph.node(e.to).kind() == NodeKind::Table =>
                    {
                        fn_tables.push((e.to, ctx.graph.node(e.to).name.to_ascii_lowercase()));
                    }
                    RelationshipKind::CallsEndpoint
                        if ctx.graph.node(e.to).kind() == NodeKind::Endpoint =>
                    {
                        let ep_line = match ctx.graph.data(e.to) {
                            NodeData::Endpoint(ep) => ep.line,
                            _ => 0,
                        };
                        fn_endpoints.push((
                            e.to,
                            ctx.graph.node(e.to).name.to_ascii_lowercase(),
                            ep_line,
                        ));
                    }
                    RelationshipKind::ServiceCall | RelationshipKind::UsesApi
                        if ctx.graph.node(e.to).kind() == NodeKind::ExternalService =>
                    {
                        let edge_line = match &e.data {
                            EdgeData::ServiceCall(sc) => sc.line.unwrap_or(0),
                            EdgeData::Semantic(se) => se.line.unwrap_or(0),
                            _ => 0,
                        };
                        let ext_line = if edge_line != 0 {
                            edge_line
                        } else {
                            match ctx.graph.data(e.to) {
                                NodeData::ExternalService(es)
                                    if ctx.graph.node(e.to).file_path
                                        == ctx.graph.node(fn_idx).file_path =>
                                {
                                    es.line
                                }
                                _ => 0,
                            }
                        };
                        fn_externals.push((
                            e.to,
                            ctx.graph.node(e.to).name.to_ascii_lowercase(),
                            ext_line,
                        ));
                    }
                    RelationshipKind::Calls
                        if ctx.graph.node(e.to).kind() == NodeKind::Procedure =>
                    {
                        let proc_line = match ctx.graph.data(e.to) {
                            NodeData::Procedure(fp) => fp.start_line,
                            _ => 0,
                        };
                        fn_procs.push((
                            e.to,
                            ctx.graph.node(e.to).name.to_ascii_lowercase(),
                            proc_line,
                        ));
                    }
                    _ => {}
                }
            }
            for e in ctx.graph.in_edges(fn_idx) {
                if matches!(e.kind, RelationshipKind::ExposedBy | RelationshipKind::Triggers)
                    && ctx.graph.node(e.from).kind() == NodeKind::Endpoint
                {
                    let ep_line = match ctx.graph.data(e.from) {
                        NodeData::Endpoint(ep) => ep.line,
                        _ => 0,
                    };
                    fn_endpoints.push((
                        e.from,
                        ctx.graph.node(e.from).name.to_ascii_lowercase(),
                        ep_line,
                    ));
                }
            }

            for (arg_idx_node, pos, line, raw_expr, callee_prop) in fn_args {
                let expr = raw_expr
                    .trim()
                    .trim_start_matches('&')
                    .trim_start_matches("mut ")
                    .trim();
                let mut linked_param_ids: Vec<NodeIdx> = Vec::new();
                if let Some(caller_params) = fn_param_by_name.get(&fn_idx) {
                    for tok in ident_tokens(expr) {
                        if let Some(&pidx) = caller_params.get(tok)
                            && !linked_param_ids.contains(&pidx)
                        {
                            linked_param_ids.push(pidx);
                            flows.push((pidx, arg_idx_node));
                        }
                    }
                }
                let src_param_opt = linked_param_ids.first().copied();
                let slice_entry = slice_info
                    .get(&(fn_idx, pos, line, raw_expr.trim().to_owned()))
                    .or_else(|| slice_info_fallback.get(&(fn_idx, pos, line)))
                    .copied();
                let callee_str = slice_entry
                    .map(|(c, _)| c)
                    .or(callee_prop.as_deref())
                    .unwrap_or("");
                let mut callee_param_nature: Option<ParameterNature> = None;
                let mut callee_param_is_table_name = false;
                if !callee_str.is_empty() {
                    let short_c = callee_str.rsplit('.').next().unwrap_or(callee_str);
                    let has_recv = callee_str.contains('.');
                    if let Some(callees) = call_targets
                        .get(&fn_idx)
                        .and_then(|m| m.get(callee_str).or_else(|| m.get(short_c)))
                    {
                        for &callee in callees {
                            let target_pos = callee_param_pos(callee, pos, has_recv);
                            if let Some(&dst_param) = fn_param_by_pos.get(&(callee, target_pos)) {
                                flows.push((arg_idx_node, dst_param));
                                if callee_param_nature.is_none() {
                                    callee_param_nature = param_natures.get(&dst_param).copied();
                                }
                                if ce_semantics::lexicon::is_table_parameter_name(
                                    &ctx.graph.node(dst_param).name,
                                ) {
                                    callee_param_is_table_name = true;
                                }
                                if let Some(src_param) = src_param_opt
                                    && src_param != dst_param
                                {
                                    flows.push((src_param, dst_param));
                                }
                            }
                        }
                    }
                }

                // Populate rich provenance & classification properties on CallArgumentProps.
                let direct_sink_nature = resolve_call_sink_nature(fn_profile, callee_str, pos);
                let sink_nature = direct_sink_nature.or(callee_param_nature);
                let mut prop_key: Option<String> = None;
                let mut expr_role: Option<String> = None;
                let mut prov: Option<String> = None;
                let mut origin_sym: Option<String> = None;
                let mut resolved_val: Option<String> = slice_entry
                    .and_then(|(_, rv)| rv.map(str::to_owned))
                    .or_else(|| unquote_simple(expr))
                    .or_else(|| {
                        owner_file.and_then(|f| {
                            const_by_file
                                .get(&(f, expr.to_owned()))
                                .cloned()
                                .or_else(|| {
                                    member_init_by_file
                                        .get(&(f, expr.to_owned()))
                                        .and_then(|m| unquote_simple(m))
                                })
                        })
                    });

                let mut final_nature = sink_nature;
                if let Some((okey, inner_val, obj_nat)) =
                    select_semantic_object_prop(expr, callee_str, owner_file, &const_by_file)
                {
                    prop_key = Some(okey);
                    if let Some(iv) = inner_val {
                        resolved_val = Some(iv);
                    }
                    final_nature = final_nature.or(obj_nat);
                } else if (sink_nature == Some(ParameterNature::UrlOrRoute)
                    || split_composite_concat(expr)
                        .and_then(|(_, s)| unquote_simple(&s))
                        .is_some_and(|s| s.starts_with('/')))
                    && let Some((base_part, suffix_part)) = split_composite_concat(expr)
                {
                    if final_nature.is_none() {
                        final_nature = Some(ParameterNature::UrlOrRoute);
                    }
                    expr_role = Some("CompositeBase".to_owned());
                    let base_init = var_init_by_scope
                        .get(&(fn_idx, base_part.clone()))
                        .or_else(|| owner_file.and_then(|f| var_init_by_scope.get(&(f, base_part.clone()))))
                        .or_else(|| owner_file.and_then(|f| const_by_file.get(&(f, base_part.clone()))))
                        .or_else(|| {
                            owner_file.and_then(|f| member_init_by_file.get(&(f, base_part.clone())))
                        })
                        .map(String::as_str)
                        .unwrap_or(base_part.as_str());
                    if let Some(env_k) = extract_env_key(base_init) {
                        prov = Some("ConfigOrEnv".to_owned());
                        origin_sym = Some(env_k);
                    } else if !base_part.is_empty() {
                        prov = Some("InternalConstant".to_owned());
                        origin_sym = Some(base_part);
                    }
                    if let Some(suf_lit) = unquote_simple(&suffix_part) {
                        composite_suffixes.push((
                            fn_idx,
                            pos,
                            line,
                            suffix_part,
                            Some(suf_lit),
                        ));
                    }
                }

                if prov.is_none() {
                    if let Some(sp) = src_param_opt {
                        prov = Some("Parameter".to_owned());
                        origin_sym = Some(ctx.graph.node(sp).name.clone());
                    } else if let Some(env_k) = extract_env_key(expr).or_else(|| {
                        owner_file
                            .and_then(|f| member_init_by_file.get(&(f, expr.to_owned())))
                            .and_then(|init| extract_env_key(init))
                    }) {
                        prov = Some("ConfigOrEnv".to_owned());
                        origin_sym = Some(env_k);
                    } else if let Some(ref rv) = resolved_val
                        && is_meaningful_constant_value(rv, expr)
                    {
                        prov = Some("InternalConstant".to_owned());
                        if is_simple_ident(expr) {
                            origin_sym = Some(expr.to_owned());
                        }
                    }
                }

                let val_kind = resolved_val
                    .as_deref()
                    .and_then(classify_value_kind)
                    .map(str::to_owned);
                if final_nature.is_none() {
                    final_nature = val_kind.as_deref().and_then(nature_from_value_kind);
                }

                // If `OpenOrdersSql` or a literal resolved from const/member tables, also propagate
                // to callee's `Parameter` if `slice_entry` didn't match exact `pos`/`line`.
                if let Some(ref cal) = callee_prop
                    && !cal.is_empty()
                    && slice_entry.is_none()
                {
                    let short_c = cal.rsplit('.').next().unwrap_or(cal);
                    let has_recv = cal.contains('.');
                    if let Some(callees) = call_targets
                        .get(&fn_idx)
                        .and_then(|m| m.get(cal.as_str()).or_else(|| m.get(short_c)))
                    {
                        for &callee in callees {
                            let target_pos = callee_param_pos(callee, pos, has_recv);
                            if let Some(&dst_param) = fn_param_by_pos.get(&(callee, target_pos)) {
                                flows.push((arg_idx_node, dst_param));
                                if final_nature.is_none() {
                                    final_nature = param_natures.get(&dst_param).copied();
                                }
                            }
                        }
                    }
                }

                if let NodeData::CallArgument(cap) = ctx.graph.data_mut(arg_idx_node) {
                    if cap.callee.is_none() && !callee_str.is_empty() {
                        cap.callee = Some(callee_str.to_owned());
                    }
                    if cap.nature.is_none() {
                        cap.nature = final_nature;
                    }
                    if cap.value_kind.is_none() {
                        cap.value_kind = val_kind.clone();
                    }
                    if cap.provenance.is_none() {
                        cap.provenance = prov;
                    }
                    if cap.origin_symbol.is_none() {
                        cap.origin_symbol = origin_sym;
                    }
                    if cap.property_key.is_none() {
                        cap.property_key = prop_key;
                    }
                    if cap.expression_role.is_none() {
                        cap.expression_role = expr_role;
                    }
                    if cap.resolved_value.is_none() {
                        cap.resolved_value = resolved_val.clone();
                    }
                }

                if final_nature == Some(ParameterNature::SqlQuery)
                    && !is_test_caller(ctx.graph, fn_idx)
                    && let Some(ref rv) = resolved_val
                {
                    if ce_semantics::looks_like_sql(rv) {
                        for op in ce_semantics::extract_sql_table_ops(rv) {
                            new_table_links.push((op.table_name, arg_idx_node));
                        }
                    } else if is_simple_sql_table_ident(rv) {
                        if let Some(&existing_tbl) = tables_by_name.get(&rv.to_ascii_lowercase()) {
                            targeted.push((existing_tbl, arg_idx_node));
                        } else if callee_param_is_table_name
                            && unquote_simple(expr).is_some()
                            && !rv.starts_with("this.")
                            && !rv.starts_with("self.")
                        {
                            new_table_links.push((rv.clone(), arg_idx_node));
                        }
                    }
                }

                let expr_low = raw_expr.to_ascii_lowercase();
                let resolved_low = resolved_val.as_deref().map(str::to_ascii_lowercase);
                let matches_needle = |needle: &str| -> bool {
                    needle.len() >= 3
                        && (expr_low.contains(needle)
                            || resolved_low
                                .as_deref()
                                .is_some_and(|rv| rv.contains(needle)))
                };
                for (tidx, tname) in &fn_tables {
                    if matches_needle(tname.as_str()) {
                        targeted.push((*tidx, arg_idx_node));
                    }
                }
                for (ep_idx, ep_name, ep_line) in &fn_endpoints {
                    let route = ep_name.split_once(':').map_or(ep_name.as_str(), |(_, r)| r);
                    if (*ep_line != 0 && *ep_line == line) || matches_needle(route) {
                        targeted.push((*ep_idx, arg_idx_node));
                    }
                }
                for (ext_idx, ext_name, ext_line) in &fn_externals {
                    if (*ext_line != 0 && *ext_line == line) || matches_needle(ext_name.as_str()) {
                        targeted.push((*ext_idx, arg_idx_node));
                    }
                }
                for (p_idx, p_name, p_line) in &fn_procs {
                    if (*p_line != 0 && *p_line == line) || matches_needle(p_name.as_str()) {
                        targeted.push((*p_idx, arg_idx_node));
                    }
                }
            }
            if has_http_sinks {
                for &(ep_idx, _, ep_line) in &fn_endpoints {
                    if ep_line != 0
                        && let Some(cands) = slices_by_fn_line.get(&(fn_idx, ep_line))
                    {
                        for &(pos, raw_expr) in cands {
                            if !existing_arg_keys.contains(&(
                                fn_idx,
                                pos,
                                ep_line,
                                raw_expr.trim().to_owned(),
                            )) {
                                sink_args_to_materialize.push((
                                    ep_idx,
                                    fn_idx,
                                    pos,
                                    ep_line,
                                    raw_expr.to_owned(),
                                ));
                            }
                        }
                    }
                }
                for &(ext_idx, _, ext_line) in &fn_externals {
                    if ext_line != 0
                        && let Some(cands) = slices_by_fn_line.get(&(fn_idx, ext_line))
                    {
                        for &(pos, raw_expr) in cands {
                            if !existing_arg_keys.contains(&(
                                fn_idx,
                                pos,
                                ext_line,
                                raw_expr.trim().to_owned(),
                            )) {
                                sink_args_to_materialize.push((
                                    ext_idx,
                                    fn_idx,
                                    pos,
                                    ext_line,
                                    raw_expr.to_owned(),
                                ));
                            }
                        }
                    }
                }
            }
        }

        let t_existing_args_ms = t4.elapsed().as_millis();
        let t5 = std::time::Instant::now();
        // Materialize semantic sink CallArguments from `call_slices` skipped by L3 (e.g. SqlQuery/UrlOrRoute
        // options objects, composite URLs, and SQL wrapper arguments) — never logger or assertion noise.
        let mut full_callee_buf = String::new();
        for cs in &ctx.scratch.call_slices {
            if cs.line == 0
                || cs.raw_expr.is_empty()
                || matches!(
                    cs.role,
                    ce_ontology::CallLiteralRole::Logging | ce_ontology::CallLiteralRole::Assertion
                )
                || is_assertion_callee(&cs.callee_name)
                || !ctx.graph.is_alive(cs.caller)
                || is_test_caller(ctx.graph, cs.caller)
            {
                continue;
            }
            let lang = fn_language(ctx.graph, cs.caller);
            let prof = ctx.semantics.profile_for_language(lang);
            let full_callee_str: &str = match cs.receiver.as_deref() {
                Some(r) if !r.is_empty() => {
                    full_callee_buf.clear();
                    full_callee_buf.push_str(r);
                    full_callee_buf.push('.');
                    full_callee_buf.push_str(&cs.callee_name);
                    full_callee_buf.as_str()
                }
                _ => cs.callee_name.as_str(),
            };
            let sink_nat = resolve_call_sink_nature(prof, full_callee_str, cs.arg_index)
                .or_else(|| resolve_call_sink_nature(prof, &cs.callee_name, cs.arg_index));
            if sink_nat.is_none()
                && is_logging_slice(cs.receiver.as_deref(), &cs.callee_name, &cs.raw_expr)
            {
                continue;
            }
            let expr = cs.raw_expr.trim();
            let short_c = cs.callee_name.rsplit('.').next().unwrap_or(&cs.callee_name);
            let callee_cands = call_targets
                .get(&cs.caller)
                .and_then(|m| m.get(cs.callee_name.as_str()).or_else(|| m.get(short_c)));
            let has_recv = cs.receiver.as_deref().is_some_and(|r| !r.is_empty());
            let callee_param_nat = callee_cands.and_then(|cals| {
                cals.iter().find_map(|&c| {
                    let target_pos = callee_param_pos(c, cs.arg_index, has_recv);
                    fn_param_by_pos
                        .get(&(c, target_pos))
                        .and_then(|p| param_natures.get(p).copied())
                })
            });
            let callee_param_is_table = callee_cands.is_some_and(|cals| {
                cals.iter().any(|&c| {
                    let target_pos = callee_param_pos(c, cs.arg_index, has_recv);
                    fn_param_by_pos.get(&(c, target_pos)).is_some_and(|&p| {
                        ce_semantics::lexicon::is_table_parameter_name(&ctx.graph.node(p).name)
                    })
                })
            });

            let owner_file = ctx.graph.owner_file(cs.caller);
            let obj_match =
                select_semantic_object_prop(expr, &cs.callee_name, owner_file, &const_by_file);
            let (obj_prop_key, obj_inner_val, obj_nat) = match obj_match {
                Some((k, v, n)) => (Some(k), v, n),
                None => (None, None, None),
            };
            let mut resolved_val = cs
                .resolved_value
                .clone()
                .or(obj_inner_val)
                .or_else(|| unquote_simple(expr))
                .or_else(|| {
                    owner_file.and_then(|f| {
                        const_by_file
                            .get(&(f, expr.to_owned()))
                            .cloned()
                            .or_else(|| {
                                member_init_by_file
                                    .get(&(f, expr.to_owned()))
                                    .and_then(|m| unquote_simple(m))
                            })
                    })
                });
            let val_kind = resolved_val
                .as_deref()
                .and_then(classify_value_kind)
                .map(str::to_owned);
            let composite_url_hint = obj_prop_key.is_none()
                && split_composite_concat(expr)
                    .and_then(|(_, s)| unquote_simple(&s))
                    .is_some_and(|s| s.starts_with('/'));
            let has_semantic_role = matches!(
                cs.role,
                ce_ontology::CallLiteralRole::Config
                    | ce_ontology::CallLiteralRole::QueryBuilder
                    | ce_ontology::CallLiteralRole::Routing
                    | ce_ontology::CallLiteralRole::Exception
                    | ce_ontology::CallLiteralRole::Reflection
            );
            let final_nat = obj_nat
                .or(sink_nat)
                .or(callee_param_nat)
                .or_else(|| {
                    has_semantic_role
                        .then(|| val_kind.as_deref().and_then(nature_from_value_kind))
                        .flatten()
                })
                .or_else(|| composite_url_hint.then_some(ParameterNature::UrlOrRoute));
            if final_nat.is_none() {
                continue;
            }
            if !existing_arg_keys.insert((cs.caller, cs.arg_index, cs.line, expr.to_owned())) {
                continue;
            }
            let full_callee = full_callee_str.to_owned();

            let mut prop_key = obj_prop_key;
            let mut expr_role: Option<String> = None;
            let mut prov: Option<String> = None;
            let mut origin_sym: Option<String> = None;
            if prop_key.is_none()
                && final_nat == Some(ParameterNature::UrlOrRoute)
                && let Some((base_part, suffix_part)) = split_composite_concat(expr)
            {
                expr_role = Some("CompositeBase".to_owned());
                let base_init = var_init_by_scope
                    .get(&(cs.caller, base_part.clone()))
                    .or_else(|| owner_file.and_then(|f| var_init_by_scope.get(&(f, base_part.clone()))))
                    .or_else(|| owner_file.and_then(|f| const_by_file.get(&(f, base_part.clone()))))
                    .or_else(|| {
                        owner_file.and_then(|f| member_init_by_file.get(&(f, base_part.clone())))
                    })
                    .map(String::as_str)
                    .unwrap_or(base_part.as_str());
                if let Some(env_k) = extract_env_key(base_init) {
                    prov = Some("ConfigOrEnv".to_owned());
                    origin_sym = Some(env_k);
                } else {
                    prov = Some("InternalConstant".to_owned());
                    origin_sym = Some(base_part);
                }
                if let Some(suf_lit) = unquote_simple(&suffix_part) {
                    composite_suffixes.push((
                        cs.caller,
                        cs.arg_index,
                        cs.line,
                        suffix_part,
                        Some(suf_lit),
                    ));
                }
            }
            if prov.is_none() {
                if let Some(env_k) = extract_env_key(expr).or_else(|| {
                    owner_file
                        .and_then(|f| member_init_by_file.get(&(f, expr.to_owned())))
                        .and_then(|init| extract_env_key(init))
                }) {
                    prov = Some("ConfigOrEnv".to_owned());
                    origin_sym = Some(env_k);
                } else if let Some(ref rv) = resolved_val
                    && is_meaningful_constant_value(rv, expr)
                {
                    prov = Some("InternalConstant".to_owned());
                    if is_simple_ident(expr) {
                        origin_sym = Some(expr.to_owned());
                    }
                }
            }
            if resolved_val.is_none() && final_nat == Some(ParameterNature::SqlQuery) {
                resolved_val = unquote_simple(expr);
            }

            let rel_path = ctx
                .graph
                .node(cs.caller)
                .file_path
                .clone()
                .unwrap_or_default();
            let owner_proj = ctx.graph.owner_project(cs.caller);
            let name = if cs.raw_expr.len() > 64 {
                cs.raw_expr.chars().take(64).collect::<String>()
            } else {
                cs.raw_expr.clone()
            };
            let slot_entry = next_slot_by_line_pos
                .entry((cs.caller, cs.line, cs.arg_index))
                .or_insert(0);
            let col_slot = (cs.arg_index as u32).saturating_add((*slot_entry).saturating_mul(1000));
            *slot_entry = slot_entry.saturating_add(1);
            let arg_id = ids::call_argument_id(&rel_path, cs.line, col_slot, cs.arg_index);
            let mut node = GraphNode::new(
                arg_id,
                name,
                NodeData::CallArgument(CallArgumentProps {
                    name: None,
                    position: cs.arg_index,
                    expression: cs.raw_expr.clone(),
                    line: cs.line,
                    callee: Some(full_callee),
                    nature: final_nat,
                    value_kind: val_kind,
                    provenance: prov,
                    origin_symbol: origin_sym,
                    property_key: prop_key.take(),
                    expression_role: expr_role,
                    resolved_value: resolved_val.clone(),
                }),
            );
            if !rel_path.is_empty() {
                node.file_path = Some(rel_path);
            }
            let (arg_idx, inserted) = ctx.graph.add_node_or_get(node);
            if inserted {
                stats.nodes_added += 1;
                ctx.graph.set_owner(
                    arg_idx,
                    owner_file,
                    owner_proj,
                    ctx.graph.runtime_family(cs.caller),
                );
            }
            if ctx
                .graph
                .add_edge(
                    cs.caller,
                    arg_idx,
                    RelationshipKind::PassesArgument,
                    EdgeData::None,
                )
                .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(fidx) = owner_file
                && ctx
                    .graph
                    .add_edge(arg_idx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(cals) = callee_cands {
                for &callee in cals {
                    let target_pos = callee_param_pos(callee, cs.arg_index, has_recv);
                    if let Some(&dst_param) = fn_param_by_pos.get(&(callee, target_pos)) {
                        flows.push((arg_idx, dst_param));
                    }
                }
            }
            if final_nat == Some(ParameterNature::SqlQuery)
                && !is_test_caller(ctx.graph, cs.caller)
                && let Some(ref rv) = resolved_val
            {
                if ce_semantics::looks_like_sql(rv) {
                    for op in ce_semantics::extract_sql_table_ops(rv) {
                        new_table_links.push((op.table_name, arg_idx));
                    }
                } else if is_simple_sql_table_ident(rv) {
                    if let Some(&existing_tbl) = tables_by_name.get(&rv.to_ascii_lowercase()) {
                        targeted.push((existing_tbl, arg_idx));
                    } else if (cs.role == CallLiteralRole::QueryBuilder || callee_param_is_table)
                        && unquote_simple(cs.raw_expr.trim()).is_some()
                        && !rv.starts_with("this.")
                        && !rv.starts_with("self.")
                    {
                        new_table_links.push((rv.clone(), arg_idx));
                    }
                }
            }
        }
        for (sink_idx, fn_idx, pos, line, raw_expr) in sink_args_to_materialize {
            let trimmed_expr = raw_expr.trim().to_owned();
            if !existing_arg_keys.insert((fn_idx, pos, line, trimmed_expr.clone())) {
                continue;
            }
            let rel_path = ctx
                .graph
                .node(fn_idx)
                .file_path
                .clone()
                .unwrap_or_default();
            let owner_file = ctx.graph.owner_file(fn_idx);
            let owner_proj = ctx.graph.owner_project(fn_idx);
            let name = if raw_expr.len() > 64 {
                raw_expr.chars().take(64).collect::<String>()
            } else {
                raw_expr.clone()
            };
            let slot_entry = next_slot_by_line_pos
                .entry((fn_idx, line, pos))
                .or_insert(0);
            let col_slot = (pos as u32).saturating_add((*slot_entry).saturating_mul(1000));
            *slot_entry = slot_entry.saturating_add(1);
            let arg_id = ids::call_argument_id(&rel_path, line, col_slot, pos);
            let slice_entry = slice_info
                .get(&(fn_idx, pos, line, trimmed_expr))
                .or_else(|| slice_info_fallback.get(&(fn_idx, pos, line)))
                .copied();
            let callee_opt = slice_entry.map(|(c, _)| c.to_owned());
            let resolved_val = slice_entry
                .and_then(|(_, rv)| rv.map(str::to_owned))
                .or_else(|| unquote_simple(&raw_expr));
            let val_kind = resolved_val
                .as_deref()
                .and_then(classify_value_kind)
                .map(str::to_owned);
            let nature = callee_opt
                .as_deref()
                .and_then(|c| {
                    resolve_call_sink_nature(
                        ctx.semantics.profile_for_language(fn_language(ctx.graph, fn_idx)),
                        c,
                        pos,
                    )
                })
                .or_else(|| val_kind.as_deref().and_then(nature_from_value_kind));
            let mut node = GraphNode::new(
                arg_id,
                name,
                NodeData::CallArgument(CallArgumentProps {
                    name: None,
                    position: pos,
                    expression: raw_expr,
                    line,
                    callee: callee_opt,
                    nature,
                    value_kind: val_kind,
                    provenance: resolved_val.as_ref().map(|_| "InternalConstant".to_owned()),
                    resolved_value: resolved_val,
                    ..Default::default()
                }),
            );
            if !rel_path.is_empty() {
                node.file_path = Some(rel_path);
            }
            let (arg_idx, inserted) = ctx.graph.add_node_or_get(node);
            if inserted {
                stats.nodes_added += 1;
                let rf = ctx.graph.runtime_family(fn_idx);
                ctx.graph.set_owner(arg_idx, owner_file, owner_proj, rf);
            }
            if ctx
                .graph
                .add_edge(fn_idx, arg_idx, RelationshipKind::PassesArgument, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(fidx) = owner_file
                && ctx
                    .graph
                    .add_edge(arg_idx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if ctx
                .graph
                .add_edge(sink_idx, arg_idx, RelationshipKind::TargetedBy, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }
        for (fn_idx, pos, line, raw_expr, resolved_opt) in composite_suffixes {
            let rel_path = ctx
                .graph
                .node(fn_idx)
                .file_path
                .clone()
                .unwrap_or_default();
            let owner_file = ctx.graph.owner_file(fn_idx);
            let owner_proj = ctx.graph.owner_project(fn_idx);
            let arg_id = ids::call_argument_id(&rel_path, line, pos.saturating_add(100) as u32, pos);
            let val_kind = resolved_opt
                .as_deref()
                .and_then(classify_value_kind)
                .map(str::to_owned);
            let mut node = GraphNode::new(
                arg_id,
                raw_expr.clone(),
                NodeData::CallArgument(CallArgumentProps {
                    name: None,
                    position: pos,
                    expression: raw_expr,
                    line,
                    nature: Some(ParameterNature::UrlOrRoute),
                    value_kind: val_kind,
                    provenance: Some("InternalConstant".to_owned()),
                    expression_role: Some("CompositeSuffix".to_owned()),
                    resolved_value: resolved_opt,
                    ..Default::default()
                }),
            );
            if !rel_path.is_empty() {
                node.file_path = Some(rel_path);
            }
            let (arg_idx, inserted) = ctx.graph.add_node_or_get(node);
            if inserted {
                stats.nodes_added += 1;
                ctx.graph
                    .set_owner(arg_idx, owner_file, owner_proj, ctx.graph.runtime_family(fn_idx));
            }
            if ctx
                .graph
                .add_edge(fn_idx, arg_idx, RelationshipKind::PassesArgument, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }
        let t_materialize_ms = t5.elapsed().as_millis();
        let t6 = std::time::Instant::now();
        let n_flows = flows.len();
        let n_targeted = targeted.len();
        let n_new_tables = new_table_links.len();
        for (tbl_name, arg_idx) in new_table_links {
            let low = tbl_name.to_ascii_lowercase();
            let tbl_idx = if let Some(&existing) = tables_by_name.get(&low) {
                existing
            } else {
                let mut tnode = GraphNode::new(
                    ids::table_id(None, &tbl_name),
                    tbl_name,
                    NodeData::Table(TableProps::default()),
                );
                tnode.file_path = ctx.graph.node(arg_idx).file_path.clone();
                let (idx, inserted) = ctx.graph.add_node_or_get(tnode);
                if inserted {
                    ctx.graph.set_owner(
                        idx,
                        ctx.graph.owner_file(arg_idx),
                        ctx.graph.owner_project(arg_idx),
                        0,
                    );
                    stats.nodes_added += 1;
                }
                tables_by_name.insert(low, idx);
                idx
            };
            targeted.push((tbl_idx, arg_idx));
        }
        for (from, to) in flows {
            if ctx
                .graph
                .add_edge(from, to, RelationshipKind::FlowsTo, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }
        for (sink, arg) in targeted {
            if ctx
                .graph
                .add_edge(sink, arg, RelationshipKind::TargetedBy, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
        }

        if prof {
            record_arg_prop_sub_timings(
                &mut stats,
                t_targets_ms as u64,
                t_const_prop_ms as u64,
                const_rounds,
                const_prop_resolved,
                t_aux_ms as u64,
                t_nat_prop_ms as u64,
                nat_rounds,
                param_natures.len(),
                t_existing_args_ms as u64,
                t_materialize_ms as u64,
                t6.elapsed().as_millis() as u64,
                n_flows,
                n_targeted,
                n_new_tables,
            );
        }
        stats.summary = Some(format!(
            "Propagated call arguments ({} nodes, {} edges)",
            stats.nodes_added,
            stats.edges_added,
        ));
        stats
    }
}

#[allow(clippy::too_many_arguments)]
fn record_arg_prop_sub_timings(
    stats: &mut PassStats,
    t_targets_ms: u64,
    t_const_prop_ms: u64,
    const_rounds: usize,
    const_prop_resolved: usize,
    t_aux_ms: u64,
    t_nat_prop_ms: u64,
    nat_rounds: usize,
    param_natures_len: usize,
    t_existing_args_ms: u64,
    t_materialize_ms: u64,
    t_finalize_ms: u64,
    n_flows: usize,
    n_targeted: usize,
    n_new_tables: usize,
) {
    stats.push_sub_timing("call_targets", t_targets_ms, None);
    stats.push_sub_timing(
        "const_prop",
        t_const_prop_ms,
        Some(format!("{const_rounds} rounds, {const_prop_resolved} resolved")),
    );
    stats.push_sub_timing("aux_maps", t_aux_ms, None);
    stats.push_sub_timing(
        "param_natures",
        t_nat_prop_ms,
        Some(format!("{nat_rounds} rounds, {param_natures_len} natures")),
    );
    stats.push_sub_timing("existing_args", t_existing_args_ms, None);
    stats.push_sub_timing("materialize_slices", t_materialize_ms, None);
    stats.push_sub_timing(
        "finalize",
        t_finalize_ms,
        Some(format!(
            "flows={n_flows} targeted={n_targeted} new_tables={n_new_tables}"
        )),
    );
}

#[inline]
fn param_nature_from_label(label: &str) -> Option<ParameterNature> {
    ce_semantics::ir::parse_parameter_nature(label)
}

fn is_logging_slice(receiver: Option<&str>, callee: &str, raw_expr: &str) -> bool {
    let full = match receiver {
        Some(r) if !r.is_empty() => format!("{r}.{callee}"),
        _ => callee.to_owned(),
    };
    if ce_semantics::ast_common::classify_call_literal_role_generic(&full, raw_expr, false)
        == ce_ontology::CallLiteralRole::Logging
    {
        return true;
    }
    let recv_low = receiver.unwrap_or("").to_ascii_lowercase();
    let cal_low = callee.to_ascii_lowercase();
    recv_low.contains("log") && (cal_low.starts_with("log") || cal_low == "exception")
}

fn fn_language(graph: &WorkGraph, fn_idx: NodeIdx) -> &str {
    match graph.data(fn_idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => fp.language.as_deref().unwrap_or(""),
        _ => "",
    }
}

fn is_assertion_callee(callee: &str) -> bool {
    let short = callee.rsplit('.').next().unwrap_or(callee).trim();
    let low = short.to_ascii_lowercase();
    low.starts_with("assert")
        || low.starts_with("expect")
        || low.starts_with("verify")
        || low == "should"
        || low == "shouldbe"
        || low == "shouldequal"
}

fn resolve_call_sink_nature(
    profile: &crate::semantics::LanguageSemanticProfile,
    callee: &str,
    arg_pos: u16,
) -> Option<ParameterNature> {
    let short = callee.rsplit('.').next().unwrap_or(callee).trim();
    if short.is_empty() {
        return None;
    }
    let short_low = short.to_ascii_lowercase();
    if ce_semantics::ast_common::is_unqualified_ambiguous_http_call(callee) {
        return None;
    }
    let nat_label = ce_semantics::ast_common::classify_call_literal_nature(callee, arg_pos as usize, "");
    if let Some(n) = param_nature_from_label(nat_label) {
        return Some(n);
    }
    if arg_pos == 0 && is_file_log_sink(&callee.to_ascii_lowercase()) {
        return Some(ParameterNature::FilePath);
    }
    if arg_pos == 0
        && profile.http_client_methods.iter().any(|m| {
            m.eq_ignore_ascii_case(callee)
                || (!is_bare_http_verb_name(m)
                    && callee
                        .split('.')
                        .next()
                        .is_some_and(|r| m.eq_ignore_ascii_case(r.trim())))
        })
    {
        return Some(ParameterNature::UrlOrRoute);
    }
    if arg_pos == 0
        && profile
            .sql_sink_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(callee) || m.eq_ignore_ascii_case(&short_low))
    {
        return Some(ParameterNature::SqlQuery);
    }
    if arg_pos == 0
        && profile
            .http_client_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(&short_low))
    {
        return Some(ParameterNature::UrlOrRoute);
    }
    None
}

#[inline]
fn is_bare_http_verb_name(name: &str) -> bool {
    ce_semantics::typed_bridge::is_bare_http_verb_name(name)
}

#[inline]
fn is_file_log_sink(callee_low: &str) -> bool {
    let (recv, method) = callee_low.rsplit_once('.').unwrap_or(("", callee_low));
    ce_semantics::lexicon::is_file_log_sink_call(recv, method)
}

fn resolve_object_prop_nature(
    callee: &str,
    prop_key: &str,
    val_opt: Option<&str>,
) -> Option<ParameterNature> {
    let key_low = prop_key.to_ascii_lowercase();
    if (key_low == "text" || key_low == "sql" || key_low == "query")
        && (callee.to_ascii_lowercase().contains("query")
            || val_opt.is_some_and(ce_semantics::looks_like_sql))
    {
        return Some(ParameterNature::SqlQuery);
    }
    if key_low == "url" || key_low == "baseurl" || key_low == "uri" {
        return Some(ParameterNature::UrlOrRoute);
    }
    if key_low == "topic" || key_low == "routingkey" {
        return Some(ParameterNature::TopicOrQueue);
    }
    None
}

fn classify_sql_value_kind(sql: &str) -> &'static str {
    let up = sql
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if matches!(up.as_str(), "CREATE" | "ALTER" | "DROP" | "TRUNCATE") {
        "SqlDdl"
    } else {
        "SqlDml"
    }
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1"
}

fn classify_url_value_kind(t: &str) -> Option<&'static str> {
    if let Some(uri) = ce_semantics::uri::parse_uri(t)
        && (uri.scheme.eq_ignore_ascii_case("http") || uri.scheme.eq_ignore_ascii_case("https"))
    {
        return Some(if is_loopback_host(uri.host) {
            "UrlLocalhost"
        } else {
            "UrlPublicDomain"
        });
    }
    t.starts_with('/').then_some("UrlRelativeRoute")
}

fn classify_value_kind(val: &str) -> Option<&'static str> {
    let t = strip_leading_sql_comments(val).trim();
    if t.is_empty() {
        return None;
    }
    if ce_semantics::looks_like_sql(t) {
        return Some(classify_sql_value_kind(t));
    }
    classify_url_value_kind(t)
}

fn nature_from_value_kind(vk: &str) -> Option<ParameterNature> {
    if vk.starts_with("Sql") {
        Some(ParameterNature::SqlQuery)
    } else if vk.starts_with("Url") {
        Some(ParameterNature::UrlOrRoute)
    } else {
        None
    }
}

fn strip_leading_sql_comments(raw: &str) -> &str {
    let mut s = raw.trim();
    loop {
        if let Some(after) = s.strip_prefix("/*")
            && let Some(end) = after.find("*/")
        {
            s = after[end + 2..].trim_start();
            continue;
        }
        if let Some(after) = s.strip_prefix("--")
            && let Some((_, rest)) = after.split_once('\n')
        {
            s = rest.trim_start();
            continue;
        }
        break;
    }
    s
}

fn ident_tokens(expr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = expr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(&expr[start..i]);
        } else {
            i += 1;
        }
    }
    out
}

fn unquote_simple(raw: &str) -> Option<String> {
    let t = raw.trim();
    let b = t.as_bytes();
    if b.len() >= 2 && b[0] == b[b.len() - 1] && matches!(b[0], b'"' | b'\'' | b'`') {
        return Some(t[1..b.len() - 1].to_owned());
    }
    None
}

fn extract_object_props(expr: &str) -> Vec<(String, String)> {
    let Some(inner) = expr
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .map(str::trim)
    else {
        return Vec::new();
    };
    if inner.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seg_start = 0usize;
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let bytes = inner.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth = (depth - 1).max(0),
            b',' if depth == 0 => {
                if let Some(pair) = parse_object_kv(&inner[seg_start..i]) {
                    out.push(pair);
                }
                seg_start = i + 1;
            }
            _ => {}
        }
    }
    if seg_start <= inner.len()
        && let Some(pair) = parse_object_kv(&inner[seg_start..])
    {
        out.push(pair);
    }
    out
}

fn parse_object_kv(seg: &str) -> Option<(String, String)> {
    let trimmed = seg.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut depth = 0i32;
    for (i, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth = (depth - 1).max(0),
            b':' if depth == 0 => {
                let key = trimmed[..i].trim().trim_matches(|c| matches!(c, '"' | '\''));
                let val = trimmed[i + 1..].trim();
                if key.is_empty() || val.is_empty() {
                    return None;
                }
                return Some((key.to_owned(), val.to_owned()));
            }
            _ => {}
        }
    }
    None
}

fn select_semantic_object_prop(
    expr: &str,
    callee: &str,
    owner_file: Option<NodeIdx>,
    const_by_file: &FxHashMap<(NodeIdx, String), String>,
) -> Option<(String, Option<String>, Option<ParameterNature>)> {
    let props = extract_object_props(expr);
    if props.is_empty() {
        return None;
    }
    let mut fallback: Option<(String, Option<String>, Option<ParameterNature>)> = None;
    for (k, v) in props {
        let inner_val = unquote_simple(&v)
            .or_else(|| owner_file.and_then(|f| const_by_file.get(&(f, v.clone())).cloned()));
        let nat = resolve_object_prop_nature(callee, &k, inner_val.as_deref());
        if nat.is_some() {
            return Some((k, inner_val, nat));
        }
        if fallback.is_none() {
            fallback = Some((k, inner_val, None));
        }
    }
    fallback
}

fn split_composite_concat(expr: &str) -> Option<(String, String)> {
    let (lhs, rhs) = expr.split_once('+')?;
    let l = lhs.trim();
    let r = rhs.trim();
    (!l.is_empty() && !r.is_empty()).then(|| (l.to_owned(), r.to_owned()))
}

fn extract_env_key(expr: &str) -> Option<String> {
    ce_semantics::typed_bridge::extract_env_access_key(expr)
}

fn is_meaningful_constant_value(resolved: &str, raw_expr: &str) -> bool {
    let r = resolved.trim();
    if r.is_empty() || ce_semantics::lexicon::is_non_value_ident_keyword(r) {
        return false;
    }
    let raw = raw_expr.trim();
    if raw.starts_with('{') && raw.ends_with('}') && !raw.contains(':') {
        return false;
    }
    !(r.starts_with('{') && r.ends_with('}') && !r.contains(':'))
}

fn is_simple_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_test_caller(graph: &crate::graph::WorkGraph, caller: NodeIdx) -> bool {
    if matches!(graph.data(caller), NodeData::Function(fp) if fp.is_test)
        || matches!(graph.data(caller), NodeData::File(fp) if fp.is_test)
    {
        return true;
    }
    if let Some(fidx) = graph.owner_file(caller)
        && matches!(graph.data(fidx), NodeData::File(fp) if fp.is_test)
    {
        return true;
    }
    if let Some(pidx) = graph.owner_project(caller)
        && matches!(graph.data(pidx), NodeData::Project(pp) if pp.is_test)
    {
        return true;
    }
    false
}

fn is_simple_sql_table_ident(s: &str) -> bool {
    !s.is_empty()
        && s.as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && !s.contains(' ')
        && !s.contains('/')
        && !s.contains(':')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
        && !ce_semantics::lexicon::is_non_value_ident_keyword(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::scratch::{AnalysisScratch, CallSliceSignal};
    use crate::passes::GraphPass;
    use crate::semantics::SemanticsRegistry;
    use ce_ontology::{
        CallLiteralRole, FileProps, FunctionKind, FunctionProps, MemberKind, MemberProps,
        Visibility,
    };
    use ce_parser_sdk::ParserRegistry;

    #[test]
    fn env_fallback_and_null_or_object_exprs_are_not_hardcoded_constants() {
        assert_eq!(
            extract_env_key("process.env.MFE_GH_TOKEN || null").as_deref(),
            Some("MFE_GH_TOKEN")
        );
        assert_eq!(
            extract_env_key("fallback ?? import.meta.env.VITE_API_TOKEN").as_deref(),
            Some("VITE_API_TOKEN")
        );
        assert!(!is_meaningful_constant_value("null", "null"));
        assert!(!is_meaningful_constant_value("{command.options}", "{command.options}"));
        assert!(!is_meaningful_constant_value(
            "{context.idTokenClaims}",
            "{context.idTokenClaims}"
        ));
        assert!(is_meaningful_constant_value("sk_live_secret_token_1234", "'sk_live_secret_token_1234'"));
    }

    #[test]
    fn composite_env_url_concat_emits_base_and_suffix_call_arguments() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:ledgerClient.ts",
            "ledgerClient.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (fn_idx, _) = g.add_node_or_get(GraphNode::new(
            "sym:ledgerClient.ts:Function:syncLedgerEntries",
            "syncLedgerEntries",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Function,
                language: Some("typescript".into()),
                start_line: 6,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_idx, Some(fidx), None, 1);

        let (m_idx, _) = g.add_node_or_get(GraphNode::new(
            "sym:ledgerClient.ts:Member:syncLedgerEntries.baseUrl:7",
            "baseUrl",
            NodeData::Member(MemberProps {
                kind: MemberKind::Constant,
                language: Some("typescript".into()),
                is_constant: true,
                visibility: Visibility::Private,
                initializer_preview: Some("process.env.PAYMENTS_API_URL".into()),
                ..Default::default()
            }),
        ));
        g.set_owner(m_idx, Some(fidx), None, 1);

        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "get".into(),
            receiver: Some("axios".into()),
            arg_index: 0,
            raw_expr: "baseUrl + '/v1/charges/settle'".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 8,
        });

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let opts = crate::IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &opts,
        };
        ArgPropagationPass.run(&mut ctx);

        let args: Vec<_> = g
            .out_edges(fn_idx)
            .filter(|e| e.kind == RelationshipKind::PassesArgument)
            .filter_map(|e| match g.data(e.to) {
                NodeData::CallArgument(cap) => Some(cap.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(args.len(), 2, "expected base + suffix args: {args:?}");
        assert!(args.iter().any(|a| {
            a.nature == Some(ParameterNature::UrlOrRoute)
                && a.expression_role.as_deref() == Some("CompositeBase")
                && a.provenance.as_deref() == Some("ConfigOrEnv")
                && a.origin_symbol.as_deref() == Some("PAYMENTS_API_URL")
        }));
        assert!(args.iter().any(|a| {
            a.nature == Some(ParameterNature::UrlOrRoute)
                && a.expression_role.as_deref() == Some("CompositeSuffix")
                && a.provenance.as_deref() == Some("InternalConstant")
                && a.value_kind.as_deref() == Some("UrlRelativeRoute")
        }));
    }

    #[test]
    fn multi_property_object_literal_and_same_line_calls_preserve_both_args() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (fidx, _) = g.add_node_or_get(
            GraphNode::new(
                "file:client.ts",
                "client.ts",
                NodeData::File(FileProps {
                    language: Some("typescript".into()),
                    ..Default::default()
                }),
            )
            .with_file_path("client.ts"),
        );
        let (fn_idx, _) = g.add_node_or_get(
            GraphNode::new(
                "sym:client.ts:Function:dispatchBoth",
                "dispatchBoth",
                NodeData::Function(FunctionProps {
                    kind: FunctionKind::Function,
                    language: Some("typescript".into()),
                    start_line: 10,
                    ..Default::default()
                }),
            )
            .with_file_path("client.ts"),
        );
        g.set_owner(fn_idx, Some(fidx), None, 1);

        // Two distinct calls on the exact same line (line 12, arg_index 0).
        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "request".into(),
            receiver: Some("axios".into()),
            arg_index: 0,
            raw_expr: "{ method: 'POST', headers: { 'X-A': '1,2' }, url: '/v1/orders' }".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 12,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "fetch".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "'/v1/payments'".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 12,
        });

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let opts = crate::IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &opts,
        };
        ArgPropagationPass.run(&mut ctx);

        let args: Vec<_> = g
            .out_edges(fn_idx)
            .filter(|e| e.kind == RelationshipKind::PassesArgument)
            .filter_map(|e| match g.data(e.to) {
                NodeData::CallArgument(cap) => Some((g.node(e.to).id.clone(), cap.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(args.len(), 2, "both same-line calls must be preserved: {args:?}");
        assert_ne!(args[0].0, args[1].0, "same-line CallArgument IDs must be distinct");
        assert!(
            args.iter().any(|(_, a)| {
                a.property_key.as_deref() == Some("url")
                    && a.resolved_value.as_deref() == Some("/v1/orders")
                    && a.nature == Some(ParameterNature::UrlOrRoute)
            }),
            "multi-property object literal must extract url: {args:?}"
        );
        assert!(
            args.iter().any(|(_, a)| {
                a.resolved_value.as_deref() == Some("/v1/payments")
                    && a.nature == Some(ParameterNature::UrlOrRoute)
            }),
            "second same-line call must not be dropped: {args:?}"
        );
    }

    #[test]
    fn mock_patch_and_logger_exception_do_not_misclassify_as_http_or_non_logging() {
        let semantics = SemanticsRegistry::with_all_platforms();
        let py_prof = semantics.profile_for_language("python");
        assert_eq!(
            resolve_call_sink_nature(py_prof, "patch.object", 0),
            None,
            "unittest.mock.patch.object must not match HTTP PATCH"
        );
        assert_eq!(
            resolve_call_sink_nature(py_prof, "mock.patch", 0),
            None,
            "mock.patch must not match HTTP PATCH"
        );
        assert_eq!(
            resolve_call_sink_nature(py_prof, "requests.patch", 0),
            Some(ParameterNature::UrlOrRoute),
            "requests.patch must still match HTTP PATCH"
        );
        assert!(
            is_logging_slice(Some("logger"), "exception", "\"boom\""),
            "logger.exception must be treated as logging"
        );
        assert!(
            is_logging_slice(Some("logging"), "exception", "\"boom\""),
            "logging.exception must be treated as logging"
        );
    }

    #[test]
    fn receiver_self_param_offsets_method_call_args_and_avoids_fake_tables() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:store.rs",
            "store.rs",
            NodeData::File(FileProps {
                language: Some("rust".into()),
                ..Default::default()
            }),
        ));
        let (caller, _) = g.add_node_or_get(GraphNode::new(
            "sym:store.rs:Function:lookup",
            "lookup",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Method,
                language: Some("rust".into()),
                start_line: 10,
                ..Default::default()
            }),
        ));
        let (callee, _) = g.add_node_or_get(GraphNode::new(
            "sym:store.rs:Function:query_with_single_param",
            "query_with_single_param",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Method,
                language: Some("rust".into()),
                start_line: 30,
                ..Default::default()
            }),
        ));
        g.set_owner(caller, Some(fidx), None, 0);
        g.set_owner(callee, Some(fidx), None, 0);
        g.add_edge(caller, callee, RelationshipKind::Calls, EdgeData::None);

        let (p_self, _) = g.add_node_or_get(GraphNode::new(
            "param:callee:0:self",
            "self",
            NodeData::Parameter(ce_ontology::ParameterProps {
                position: 0,
                ..Default::default()
            }),
        ));
        let (p_sql, _) = g.add_node_or_get(GraphNode::new(
            "param:callee:1:sql",
            "sql",
            NodeData::Parameter(ce_ontology::ParameterProps {
                position: 1,
                nature: Some(ParameterNature::SqlQuery),
                ..Default::default()
            }),
        ));
        let (p_key, _) = g.add_node_or_get(GraphNode::new(
            "param:callee:2:key",
            "key",
            NodeData::Parameter(ce_ontology::ParameterProps {
                position: 2,
                ..Default::default()
            }),
        ));
        g.add_edge(callee, p_self, RelationshipKind::HasParameter, EdgeData::None);
        g.add_edge(callee, p_sql, RelationshipKind::HasParameter, EdgeData::None);
        g.add_edge(callee, p_key, RelationshipKind::HasParameter, EdgeData::None);

        // `self.query_with_single_param(&sql, "name")` -> arg 1 ("name") maps to `key`, NOT `sql`.
        scratch.call_slices.push(CallSliceSignal {
            caller,
            callee_name: "query_with_single_param".to_owned(),
            receiver: Some("self".to_owned()),
            arg_index: 1,
            raw_expr: "\"name\"".to_owned(),
            resolved_value: Some("name".to_owned()),
            role: CallLiteralRole::Business,
            line: 12,
        });

        let parsers = ParserRegistry::default();
        let semantics = SemanticsRegistry::with_all_platforms();
        let options = crate::options::IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = crate::passes::PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        ArgPropagationPass.run(&mut ctx);

        let fake_tables: Vec<String> = g
            .nodes_of_kind(NodeKind::Table)
            .map(|idx| g.node(idx).name.clone())
            .collect();
        assert!(
            fake_tables.is_empty(),
            "receiver-shifted arg 'name' must not invent a fake Table node: {fake_tables:?}"
        );
    }
}
