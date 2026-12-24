//! Stage 5.3: Global symbol resolution (`SymbolTable`) with runtime-family isolation and
//! `var_bindings` receiver disambiguation.

use std::sync::atomic::{AtomicUsize, Ordering};

use ce_ontology::{
    ArtifactRole, CallEdgeProps, DataAccessEdgeProps, EdgeData, GraphNode, NodeData, NodeKind,
    RelationshipKind, TypeKind, TypeProps, Visibility,
};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{NodeIdx, WorkGraph};
use crate::passes::{GraphPass, PassContext, PassProgress, PassStats};

pub struct SymbolResolutionPass;

impl GraphPass for SymbolResolutionPass {
    fn name(&self) -> &'static str {
        "5.3_symbol_resolution"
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
        stats.edges_added += attach_receiver_methods(ctx.graph, &ctx.scratch.fn_hints);
        let t_attach = t0.elapsed().as_millis();

        if ctx.scratch.unresolved_refs.is_empty() {
            return stats;
        }

        progress.report(0.05, || "Building global symbol table...".to_owned());
        let t1 = std::time::Instant::now();
        let mut table = SymbolIndex::build(
            ctx.graph,
            &ctx.scratch.var_bindings,
            &ctx.scratch.type_hints,
            &ctx.scratch.fn_hints,
            &ctx.scratch.config_kv,
            &ctx.scratch.call_slices,
            &ctx.scratch.const_tables,
        );
        let t_build = t1.elapsed().as_millis();

        let mut refs = std::mem::take(&mut ctx.scratch.unresolved_refs);
        let t_p1 = std::time::Instant::now();
        let total_refs = refs.len();
        progress.report(0.20, || {
            format!("Resolving {total_refs} cross-references (imports)...")
        });

        // Pass 1: resolve file-level `DependsOn` imports first so call/type lookup can prefer imported files.
        let import_refs_total = refs
            .iter()
            .filter(|r| r.kind == RelationshipKind::DependsOn)
            .count();
        for (i, uref) in refs
            .iter()
            .filter(|r| r.kind == RelationshipKind::DependsOn)
            .enumerate()
        {
            if import_refs_total > 0 && i > 0 && (i & 0xFF) == 0 {
                let frac = 0.20 + (i as f32 / import_refs_total as f32) * 0.25;
                let pct = crate::passes::local_pct(i, import_refs_total);
                progress.tick(frac, "Resolving imports", Some(pct));
            }
            if !ctx.graph.is_alive(uref.source) {
                continue;
            }
            let src_file_for_ns = ctx.graph.owner_file(uref.source).or_else(|| {
                (ctx.graph.node(uref.source).kind() == NodeKind::File).then_some(uref.source)
            });
            if let Some(sf) = src_file_for_ns {
                table.record_namespace_import(sf, &uref.target_name);
                if is_go_file(ctx.graph, sf) {
                    if let Some(target_dir) = table.resolve_go_local_package_dir(&uref.target_name)
                        && let Some(dir_files) = table.go_files_by_dir.get(&target_dir).cloned()
                        && !dir_files.is_empty()
                    {
                        let pkg_ident = uref
                            .receiver
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .or_else(|| table.go_dir_pkg_name.get(&target_dir).cloned())
                            .unwrap_or_else(|| go_default_pkg_ident(&uref.target_name));
                        if !pkg_ident.is_empty() && pkg_ident != "_" && pkg_ident != "." {
                            table
                                .go_import_dirs
                                .insert((sf, pkg_ident.clone()), target_dir.clone());
                        }
                        for &fidx in &dir_files {
                            if fidx != sf {
                                table.record_file_import(sf, fidx);
                            }
                        }
                        let preferred_name = format!("{}.go", pkg_ident.to_ascii_lowercase());
                        let dir_base = target_dir.rsplit('/').next().unwrap_or(&target_dir);
                        let dir_name = format!("{dir_base}.go");
                        let rep = dir_files
                            .iter()
                            .copied()
                            .find(|&f| {
                                ctx.graph
                                    .node(f)
                                    .path
                                    .as_deref()
                                    .and_then(|p| {
                                        p.replace('\\', "/")
                                            .rsplit('/')
                                            .next()
                                            .map(str::to_ascii_lowercase)
                                    })
                                    .is_some_and(|n| n == dir_name || n == preferred_name)
                            })
                            .unwrap_or(dir_files[0]);
                        if rep != uref.source {
                            stats.refs_resolved += 1;
                            if ctx
                                .graph
                                .add_edge(uref.source, rep, uref.kind, EdgeData::None)
                                .is_some()
                            {
                                stats.edges_added += 1;
                            }
                        }
                        continue;
                    }
                    let ext_pkg = uref
                        .receiver
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| go_default_pkg_ident(&uref.target_name));
                    if !ext_pkg.is_empty() && ext_pkg != "_" && ext_pkg != "." {
                        table.go_external_imports.insert((sf, ext_pkg));
                    }
                }
            }
            if let Some(target_idx) = table.resolve(
                ctx.graph,
                ctx.semantics,
                uref.source,
                &uref.target_name,
                uref.receiver.as_deref(),
                uref.kind,
                uref.runtime_family,
            ) && target_idx != uref.source
            {
                stats.refs_resolved += 1;
                if ctx
                    .graph
                    .add_edge(uref.source, target_idx, uref.kind, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                let src_file = ctx.graph.owner_file(uref.source).or_else(|| {
                    (ctx.graph.node(uref.source).kind() == NodeKind::File).then_some(uref.source)
                });
                let target_kind = ctx.graph.node(target_idx).kind();
                if let Some(src_file) = src_file
                    && target_kind == NodeKind::File
                {
                    table.record_file_import(src_file, target_idx);
                } else if matches!(target_kind, NodeKind::Package | NodeKind::Project)
                    && let Some(src_proj) = ctx.graph.owner_project(uref.source)
                    && src_proj != target_idx
                {
                    let clean_spec = uref
                        .target_name
                        .trim()
                        .trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>'))
                        .replace('\\', "/");
                    let clean_spec = clean_spec.trim_start_matches("./").trim_start_matches('/');
                    if let Some((anc_proj, anc_target)) =
                        table.resolve_ancestor_dependency(src_proj, clean_spec)
                        && anc_target == target_idx
                        && !table.has_direct_dep(src_proj, target_idx)
                    {
                        let (version, mut scope) = table
                            .project_package_meta
                            .get(&(anc_proj, target_idx))
                            .cloned()
                            .unwrap_or((None, None));
                        if src_file.is_some_and(|sf| node_is_test(ctx.graph, sf)) {
                            scope = Some("test".to_owned());
                        }
                        if ctx
                            .graph
                            .add_edge(
                                src_proj,
                                target_idx,
                                RelationshipKind::DependsOn,
                                EdgeData::Dependency(ce_ontology::DependencyEdgeProps {
                                    version,
                                    scope,
                                    is_workspace_inherited: true,
                                    ..Default::default()
                                }),
                            )
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                    }
                }
            }
        }
        let p1_ms = t_p1.elapsed().as_millis();
        let p1_resolved = stats.refs_resolved;
        let t_barrel = std::time::Instant::now();
        table.expand_barrel_imports(ctx.graph);
        let barrel_ms = t_barrel.elapsed().as_millis();

        // Partition Pass 2 into:
        //   2a: structural/type/instantiation refs (non-DependsOn, non-Calls) — resolved in parallel,
        //       applied sequentially in exact ref order so `Instantiates` edges are present for Pass 2b.
        //   2b: `Calls` refs — completely read-only over `ctx.graph` + `table`, resolved in parallel
        //       and applied sequentially in exact ref order (100% deterministic).
        let mut type_ref_indices: Vec<usize> = Vec::new();
        let mut call_ref_indices: Vec<usize> = Vec::new();
        for (idx, r) in refs.iter().enumerate() {
            match r.kind {
                RelationshipKind::DependsOn => {}
                RelationshipKind::Calls => call_ref_indices.push(idx),
                _ => type_ref_indices.push(idx),
            }
        }
        let type_refs_total = type_ref_indices.len();
        let call_refs_total = call_ref_indices.len();
        let pass2_total = type_refs_total + call_refs_total;
        let done_counter = AtomicUsize::new(0);

        struct Pass2Resolution {
            ref_idx: usize,
            effective_source: NodeIdx,
            member_access: Option<NodeIdx>,
            target: Option<NodeIdx>,
        }

        let t_p2a = std::time::Instant::now();
        progress.begin_block(0.48, "Resolving types and calls");
        let p2a_hits: Vec<Pass2Resolution> = {
            let graph_ref: &WorkGraph = &*ctx.graph;
            let semantics_ref = ctx.semantics;
            let table_ref = &table;
            type_ref_indices
                .par_iter()
                .filter_map(|&ref_idx| {
                    let done = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                    if pass2_total > 0 && (done & 0xFFF) == 0 {
                        let frac = 0.48 + (done as f32 / pass2_total as f32) * 0.50;
                        let pct = crate::passes::local_pct(done, pass2_total);
                        progress.tick(frac, "Resolving types and calls", Some(pct));
                    }
                    let uref = &refs[ref_idx];
                    if !graph_ref.is_alive(uref.source) {
                        return None;
                    }
                    let effective_source = if uref.kind == RelationshipKind::Implements
                        && graph_ref.node(uref.source).kind() == NodeKind::File
                        && let Some(ref recv_ty) = uref.receiver
                    {
                        table_ref.resolve(
                            graph_ref,
                            semantics_ref,
                            uref.source,
                            recv_ty,
                            None,
                            RelationshipKind::UsesType,
                            uref.runtime_family,
                        )?
                    } else {
                        uref.source
                    };
                    let target = table_ref
                        .resolve(
                            graph_ref,
                            semantics_ref,
                            effective_source,
                            &uref.target_name,
                            uref.receiver.as_deref(),
                            uref.kind,
                            uref.runtime_family,
                        )
                        .filter(|&t| t != effective_source);
                    if let Some(t) = target {
                        Some(Pass2Resolution {
                            ref_idx,
                            effective_source,
                            member_access: None,
                            target: Some(t),
                        })
                    } else if matches!(
                        uref.kind,
                        RelationshipKind::InheritsFrom | RelationshipKind::Implements
                    ) && graph_ref.node(effective_source).kind() == NodeKind::Type
                    {
                        Some(Pass2Resolution {
                            ref_idx,
                            effective_source,
                            member_access: None,
                            target: None,
                        })
                    } else {
                        None
                    }
                })
                .collect()
        };
        let p2a_resolved_before = stats.refs_resolved;
        for hit in p2a_hits {
            let uref = &refs[hit.ref_idx];
            let effective_source = hit.effective_source;
            let Some(target_idx) = hit.target else {
                resolve_or_create_external_imported_type(
                    ctx,
                    &table,
                    effective_source,
                    uref,
                    &mut stats,
                );
                continue;
            };
            let data = if uref.kind == RelationshipKind::Instantiates {
                if let Some(props) = ctx
                    .scratch
                    .call_site_props
                    .get(&(uref.source, uref.line, uref.col, uref.target_name.clone()))
                    .or_else(|| {
                        ctx.scratch.call_site_props.get(&(
                            effective_source,
                            uref.line,
                            uref.col,
                            uref.target_name.clone(),
                        ))
                    })
                {
                    let mut cp = props.clone();
                    if cp.line.is_none() {
                        cp.line = uref.line;
                    }
                    if cp.col.is_none() {
                        cp.col = uref.col;
                    }
                    EdgeData::Call(cp)
                } else if uref.line.is_some() || uref.col.is_some() {
                    EdgeData::Call(CallEdgeProps {
                        line: uref.line,
                        col: uref.col,
                        is_dynamic: false,
                        ..Default::default()
                    })
                } else {
                    EdgeData::None
                }
            } else {
                EdgeData::None
            };
            stats.refs_resolved += 1;
            let (edge_from, edge_to) = if uref.kind == RelationshipKind::Declares
                && ctx.graph.node(effective_source).kind() == NodeKind::Type
                && ctx.graph.node(target_idx).kind() == NodeKind::Type
            {
                (target_idx, effective_source)
            } else {
                (effective_source, target_idx)
            };
            if ctx
                .graph
                .add_edge(edge_from, edge_to, uref.kind, data)
                .is_some()
            {
                stats.edges_added += 1;
            }
            // MyBatis XML `Query -[:CALLED_BY]-> DAO.method` also projects `Function -[:QUERIES_DB]-> Query`
            // so Stage 5.6f `DatabasesPass` materializes `Function -[:READS_FROM|WRITES_TO]-> Table`.
            if uref.kind == RelationshipKind::CalledBy
                && ctx.graph.node(effective_source).kind() == NodeKind::Query
                && ctx.graph.node(target_idx).kind() == NodeKind::Function
                && ctx
                    .graph
                    .add_edge(
                        target_idx,
                        effective_source,
                        RelationshipKind::QueriesDb,
                        EdgeData::None,
                    )
                    .is_some()
            {
                stats.edges_added += 1;
            }
            // Canonical v1 C#/unified base-list projection: when a non-interface `Type`
            // inherits from an `Interface`/`Trait` `Type`, also emit `Implements`.
            if uref.kind == RelationshipKind::InheritsFrom
                && matches!(
                    ctx.graph.data(effective_source),
                    NodeData::Type(sp)
                        if !matches!(
                            sp.kind,
                            ce_ontology::TypeKind::Interface | ce_ontology::TypeKind::Trait
                        )
                )
                && matches!(
                    ctx.graph.data(target_idx),
                    NodeData::Type(tp)
                        if matches!(
                            tp.kind,
                            ce_ontology::TypeKind::Interface | ce_ontology::TypeKind::Trait
                        )
                )
                && ctx
                    .graph
                    .add_edge(
                        effective_source,
                        target_idx,
                        RelationshipKind::Implements,
                        EdgeData::None,
                    )
                    .is_some()
            {
                stats.edges_added += 1;
            }
            // Canonical v1 instantiation projections:
            // `(Function)-[:INSTANTIATES]->(Type)` also emits `(Function)-[:CALLS]->(Type)`
            // and `(Function)-[:INSTANTIATES]->(ConstructorFunction)` when a constructor exists.
            if uref.kind == RelationshipKind::Instantiates
                && ctx.graph.node(effective_source).kind() == NodeKind::Function
                && ctx.graph.node(target_idx).kind() == NodeKind::Type
            {
                if ctx
                    .graph
                    .add_edge(effective_source, target_idx, RelationshipKind::Calls, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                if let Some(&ctor_idx) = table.ctors_by_type.get(&target_idx)
                    && ctor_idx != effective_source
                {
                    if ctx
                        .graph
                        .add_edge(
                            effective_source,
                            ctor_idx,
                            RelationshipKind::Instantiates,
                            EdgeData::None,
                        )
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                    if ctx.graph.node(ctor_idx).name == "__init__"
                        && ctx
                            .graph
                            .add_edge(
                                effective_source,
                                ctor_idx,
                                RelationshipKind::Calls,
                                EdgeData::None,
                            )
                            .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
            }
        }
        let p2a_ms = t_p2a.elapsed().as_millis();
        let p2a_resolved = stats.refs_resolved.saturating_sub(p2a_resolved_before);

        let t_p2b = std::time::Instant::now();
        let p2b_hits: Vec<Pass2Resolution> = {
            let graph_ref: &WorkGraph = &*ctx.graph;
            let semantics_ref = ctx.semantics;
            let table_ref = &table;
            call_ref_indices
                .par_iter()
                .filter_map(|&ref_idx| {
                    let done = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                    if pass2_total > 0 && (done & 0xFFF) == 0 {
                        let frac = 0.48 + (done as f32 / pass2_total as f32) * 0.50;
                        let pct = crate::passes::local_pct(done, pass2_total);
                        progress.tick(frac, "Resolving types and calls", Some(pct));
                    }
                    let uref = &refs[ref_idx];
                    if !graph_ref.is_alive(uref.source) {
                        return None;
                    }
                    let effective_source = uref.source;
                    // Canonical v1 `(Member)-[:ACCESSED_BY]->(Function)`: emitted when a method/operation
                    // is invoked on a receiver matching a `Member` of the caller's enclosing `Type`.
                    let member_access = if graph_ref.node(effective_source).kind() == NodeKind::Function
                        && let Some(ref raw_recv) = uref.receiver
                        && let Some(&owner_ty) = table_ref.fn_owner_type.get(&effective_source)
                    {
                        let stripped = raw_recv
                            .strip_prefix("self.")
                            .or_else(|| raw_recv.strip_prefix("this."))
                            .unwrap_or(raw_recv);
                        let field_name = stripped.split('.').next().unwrap_or(stripped).trim();
                        if !field_name.is_empty() {
                            table_ref
                                .members_by_type
                                .get(&(owner_ty, field_name.to_owned()))
                                .copied()
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let target = table_ref
                        .resolve(
                            graph_ref,
                            semantics_ref,
                            effective_source,
                            &uref.target_name,
                            uref.receiver.as_deref(),
                            uref.kind,
                            uref.runtime_family,
                        )
                        .filter(|&t| t != effective_source);
                    if member_access.is_some() || target.is_some() {
                        Some(Pass2Resolution {
                            ref_idx,
                            effective_source,
                            member_access,
                            target,
                        })
                    } else {
                        None
                    }
                })
                .collect()
        };
        let p2b_resolved_before = stats.refs_resolved;
        for hit in p2b_hits {
            let uref = &refs[hit.ref_idx];
            let effective_source = hit.effective_source;
            if let Some(member_idx) = hit.member_access {
                let access_data = EdgeData::DataAccess(DataAccessEdgeProps {
                    operation: Some(uref.target_name.clone()),
                    line: uref.line,
                    ..Default::default()
                });
                if ctx
                    .graph
                    .add_edge(
                        member_idx,
                        effective_source,
                        RelationshipKind::AccessedBy,
                        access_data,
                    )
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
            if let Some(target_idx) = hit.target {
                let data = if let Some(props) = ctx
                    .scratch
                    .call_site_props
                    .get(&(uref.source, uref.line, uref.col, uref.target_name.clone()))
                {
                    let mut cp = props.clone();
                    if cp.line.is_none() {
                        cp.line = uref.line;
                    }
                    if cp.col.is_none() {
                        cp.col = uref.col;
                    }
                    EdgeData::Call(cp)
                } else if uref.line.is_some() || uref.col.is_some() {
                    EdgeData::Call(CallEdgeProps {
                        line: uref.line,
                        col: uref.col,
                        is_dynamic: false,
                        ..Default::default()
                    })
                } else {
                    EdgeData::None
                };
                stats.refs_resolved += 1;
                if ctx
                    .graph
                    .add_edge(effective_source, target_idx, uref.kind, data.clone())
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                if uref.kind == RelationshipKind::Calls
                    && ctx.graph.node(effective_source).kind() == NodeKind::Function
                    && ctx.graph.node(target_idx).kind() == NodeKind::Type
                    && let Some(&ctor_idx) = table.ctors_by_type.get(&target_idx)
                    && ctor_idx != effective_source
                    && ctx.graph.node(ctor_idx).name == "__init__"
                    && ctx
                        .graph
                        .add_edge(effective_source, ctor_idx, RelationshipKind::Calls, data)
                        .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }
        let p2b_ms = t_p2b.elapsed().as_millis();
        let p2b_resolved = stats.refs_resolved.saturating_sub(p2b_resolved_before);
        // Restore unresolved_refs (zero-cost move) for downstream passes (late_binding, caches).
        std::mem::swap(&mut ctx.scratch.unresolved_refs, &mut refs);
        // Pass 3: Connect top-level `<module_init>` registration sites to file-owned `Endpoint`
        // handler/middleware functions (`Endpoint -[:TRIGGERS]-> Function`).
        let mut init_by_file: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        for fidx in ctx.graph.nodes_of_kind(NodeKind::Function) {
            if ctx.graph.node(fidx).name == "<module_init>"
                && let Some(owner_f) = ctx.graph.owner_file(fidx)
            {
                init_by_file.insert(owner_f, fidx);
            }
        }
        if !init_by_file.is_empty() {
            let mut mod_calls: Vec<(NodeIdx, NodeIdx)> = Vec::new();
            for ep_idx in ctx.graph.nodes_of_kind(NodeKind::Endpoint) {
                let Some(ep_file) = ctx.graph.owner_file(ep_idx) else {
                    continue;
                };
                let Some(&init_fn) = init_by_file.get(&ep_file) else {
                    continue;
                };
                for e in ctx.graph.out_edges(ep_idx) {
                    if e.kind == RelationshipKind::Triggers
                        && ctx.graph.node(e.to).kind() == NodeKind::Function
                        && e.to != init_fn
                    {
                        mod_calls.push((init_fn, e.to));
                    }
                }
            }
            for (init_fn, handler_fn) in mod_calls {
                if ctx
                    .graph
                    .add_edge(init_fn, handler_fn, RelationshipKind::Calls, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }
        if prof {
            stats.push_sub_timing("attach_receivers", t_attach as u64, None);
            stats.push_sub_timing("build_index", t_build as u64, None);
            stats.push_sub_timing(
                "pass1_imports",
                p1_ms as u64,
                Some(format!("{p1_resolved}/{import_refs_total}")),
            );
            stats.push_sub_timing("barrel_expand", barrel_ms as u64, None);
            stats.push_sub_timing(
                "pass2a_types",
                p2a_ms as u64,
                Some(format!("{p2a_resolved}/{type_refs_total}")),
            );
            stats.push_sub_timing(
                "pass2b_calls",
                p2b_ms as u64,
                Some(format!("{p2b_resolved}/{call_refs_total}")),
            );
        }
        stats
    }
}

fn is_external_module_specifier(
    raw_mod: &str,
    parsers: &ce_parser_sdk::ParserRegistry,
) -> bool {
    let m = raw_mod.trim();
    if m.is_empty()
        || matches!(m.as_bytes()[0], b'.' | b'/' | b'~')
        || m.starts_with("@/")
        || m.starts_with("src/")
        || m.starts_with("src\\")
    {
        return false;
    }
    if let Some(dot) = m.rfind('.')
        && parsers.get_by_extension(&m[dot..]).is_some()
    {
        return false;
    }
    true
}

/// Materializes a deduplicated external `Type` (`kind = TypeKind::Imported`, `is_external = true`)
/// for an unresolved `INHERITS_FROM` / `IMPLEMENTS` reference whose symbol was explicitly imported
/// from an external dependency package or standard library module.
fn resolve_or_create_external_imported_type(
    ctx: &mut PassContext<'_>,
    table: &SymbolIndex,
    effective_source: NodeIdx,
    uref: &crate::graph::scratch::ScratchUnresolvedRef,
    stats: &mut PassStats,
) {
    let Some(src_file) = ctx.graph.owner_file(effective_source) else {
        return;
    };
    let Some(imports) = ctx.scratch.file_imported_symbols.get(&src_file) else {
        return;
    };
    let clean = clean_type_name(&uref.target_name);
    if clean.is_empty() {
        return;
    }

    let matched = if let Some(recv) = uref.receiver.as_deref() {
        imports
            .iter()
            .find(|(local, _, _)| local == recv)
            .map(|(_, _, raw_mod)| (clean.to_owned(), raw_mod.as_str()))
    } else {
        imports
            .iter()
            .find(|(local, orig, _)| local == clean || orig == clean)
            .map(|(_, orig, raw_mod)| (orig.clone(), raw_mod.as_str()))
    };
    let Some((orig_name, raw_mod)) = matched else {
        return;
    };
    if !is_external_module_specifier(raw_mod, ctx.parsers) {
        return;
    }

    let src_proj = ctx.graph.owner_project(effective_source);
    if let Some(resolved_mod) = table.resolve_import_target(
        ctx.graph,
        src_file,
        raw_mod,
        Some(src_file),
        src_proj,
        uref.runtime_family,
    ) && ctx.graph.node(resolved_mod).kind() != NodeKind::Package
    {
        // Resolved to an internal workspace File or Project, not an external package.
        return;
    }

    let pkg_idx = src_proj
        .and_then(|p| table.resolve_external_package(p, raw_mod))
        .or_else(|| table.resolve_external_package_any(raw_mod));

    let pkg_key = match pkg_idx {
        Some(p) => ctx.graph.node(p).name.clone(),
        None => raw_mod.trim().to_owned(),
    };
    if pkg_key.is_empty() {
        return;
    }

    let language = match ctx.graph.data(src_file) {
        NodeData::File(fp) => fp.language.clone(),
        _ => None,
    };
    let ext_id = format!("ws:exttype:{}:{}", pkg_key.to_ascii_lowercase(), orig_name);
    let (ext_idx, created) = ctx.graph.add_node_or_get(GraphNode::new(
        ext_id,
        orig_name.clone(),
        NodeData::Type(TypeProps {
            kind: TypeKind::Imported,
            symbol: format!("{pkg_key}.{orig_name}"),
            language,
            namespace: Some(pkg_key),
            is_external: true,
            ..Default::default()
        }),
    ));
    if created
        && let Some(pkg) = pkg_idx
        && ctx
            .graph
            .add_edge(ext_idx, pkg, RelationshipKind::DeclaredIn, EdgeData::None)
            .is_some()
    {
        stats.edges_added += 1;
    }
    if ctx
        .graph
        .add_edge(effective_source, ext_idx, uref.kind, EdgeData::None)
        .is_some()
    {
        stats.refs_resolved += 1;
        stats.edges_added += 1;
    }
}

/// Resolves detached receiver methods (`impl Type { fn ... }` in Rust, `func (r *Type) ...` in Go)
/// recorded in `fn_hints` into canonical `Type -[:HAS_METHOD]-> Function` edges.
fn attach_receiver_methods(
    graph: &mut WorkGraph,
    fn_hints: &FxHashMap<NodeIdx, crate::graph::scratch::FunctionScratchHints>,
) -> usize {
    if fn_hints.is_empty() {
        return 0;
    }
    let mut types_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
    for tidx in graph.nodes_of_kind(NodeKind::Type) {
        let name = graph.node(tidx).name.clone();
        let clean = clean_type_name(&name).to_owned();
        if !clean.is_empty() {
            types_by_name.entry(clean).or_default().push(tidx);
        }
    }
    if types_by_name.is_empty() {
        return 0;
    }

    let mut to_link: Vec<(NodeIdx, NodeIdx)> = Vec::new();
    let mut fn_hint_ids: Vec<NodeIdx> = fn_hints.keys().copied().collect();
    fn_hint_ids.sort_by_key(|n| n.0);
    for fn_idx in fn_hint_ids {
        let Some(hints) = fn_hints.get(&fn_idx) else {
            continue;
        };
        if hints.is_extension {
            continue;
        }
        let Some(ref raw_recv) = hints.receiver_type else {
            continue;
        };
        if !graph.is_alive(fn_idx) {
            continue;
        }
        let clean = clean_type_name(raw_recv);
        if clean.is_empty() {
            continue;
        }
        let Some(cands) = types_by_name.get(clean) else {
            continue;
        };
        let fn_file = graph.owner_file(fn_idx);
        let fn_proj = graph.owner_project(fn_idx);
        let fn_family = graph.runtime_family(fn_idx);
        let best = cands
            .iter()
            .copied()
            .filter(|&tidx| {
                let tf = graph.runtime_family(tidx);
                let fam_ok = fn_family == 0 || tf == 0 || tf == fn_family;
                let tp = graph.owner_project(tidx);
                let proj_ok = fn_proj.is_none() || tp.is_none() || fn_proj == tp;
                fam_ok && proj_ok
            })
            .max_by_key(|&tidx| {
                let same_file = usize::from(fn_file.is_some() && graph.owner_file(tidx) == fn_file);
                let same_proj =
                    usize::from(fn_proj.is_some() && graph.owner_project(tidx) == fn_proj);
                (same_file, same_proj, std::cmp::Reverse(graph.node(tidx).id.as_str()))
            });
        if let Some(ty_idx) = best {
            to_link.push((ty_idx, fn_idx));
        }
    }

    let mut added = 0usize;
    for (ty_idx, fn_idx) in to_link {
        if graph
            .add_edge(ty_idx, fn_idx, RelationshipKind::HasMethod, EdgeData::None)
            .is_some()
        {
            added += 1;
        }
    }
    added
}

const HOT_CANDIDATE_THRESHOLD: usize = 64;
const MAX_BARREL_REEXPORTS: usize = 256;
const MAX_IMPORTED_FILES_PER_FILE: usize = 512;

/// Pre-partitioned file & project buckets for high-frequency symbol names (`len > 64`),
/// turning `pick_best` from O(|candidates|) per call into O(1) for Tiers 4/3/2/1 and
/// early-exit O(1) for Tier 0.
struct ScopedCandidates {
    by_file: FxHashMap<NodeIdx, Vec<NodeIdx>>,
    by_proj: FxHashMap<NodeIdx, Vec<NodeIdx>>,
    unowned: Vec<NodeIdx>,
    is_sorted_by_node_id: bool,
}

impl ScopedCandidates {
    fn build(graph: &WorkGraph, candidates: &[NodeIdx]) -> Self {
        let mut by_file: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut by_proj: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut unowned: Vec<NodeIdx> = Vec::new();
        let mut is_sorted_by_node_id = true;
        let mut prev_id: Option<&str> = None;
        for &cand in candidates {
            let cid = graph.node(cand).id.as_str();
            if let Some(p) = prev_id
                && cid < p
            {
                is_sorted_by_node_id = false;
            }
            prev_id = Some(cid);
            if let Some(f) = graph.owner_file(cand) {
                by_file.entry(f).or_default().push(cand);
            }
            if let Some(p) = graph.owner_project(cand) {
                by_proj.entry(p).or_default().push(cand);
            } else {
                unowned.push(cand);
            }
        }
        for v in by_file.values_mut() {
            if v.len() > 1 {
                v.sort_unstable_by(|&a, &b| graph.node(a).id.cmp(&graph.node(b).id));
            }
        }
        for v in by_proj.values_mut() {
            if v.len() > 1 {
                v.sort_unstable_by(|&a, &b| graph.node(a).id.cmp(&graph.node(b).id));
            }
        }
        if unowned.len() > 1 {
            unowned.sort_unstable_by(|&a, &b| graph.node(a).id.cmp(&graph.node(b).id));
        }
        Self {
            by_file,
            by_proj,
            unowned,
            is_sorted_by_node_id,
        }
    }
}

struct SymbolIndex {
    types_by_name: FxHashMap<String, Vec<NodeIdx>>,
    fns_by_name: FxHashMap<String, Vec<NodeIdx>>,
    /// Keyed by `(slice.as_ptr() as usize, slice.len())` for immutable hot candidate lists
    /// owned by `types_by_name`, `fns_by_name`, and `files_by_stem`.
    hot_scoped: FxHashMap<(usize, usize), ScopedCandidates>,
    methods_by_type: FxHashMap<(String, String), Vec<NodeIdx>>,
    /// `type_name -> direct base class / interface simple names`.
    type_bases: FxHashMap<String, Vec<String>>,
    /// `type_name -> direct superclass (`InheritsFrom` / `type_hints`) simple names`, walked
    /// before `Implements` interfaces so concrete superclass methods win over transitive interfaces.
    type_superclasses: FxHashMap<String, Vec<String>>,
    /// `interface_or_base_name -> implementing / derived type simple names` (workspace types only).
    type_impls: FxHashMap<String, Vec<String>>,
    files_by_stem: FxHashMap<String, Vec<NodeIdx>>,
    /// Normalized lowercase relative path -> `File` node.
    files_by_path: FxHashMap<String, NodeIdx>,
    /// Exact lowercase filename (`foo.h`, `utils.ts`) -> candidate `File` nodes for `#include` suffix matching.
    files_by_filename: FxHashMap<String, Vec<NodeIdx>>,
    /// Directory path -> index/module entry files (`index`, `mod`, `__init__`).
    files_by_dir_index: FxHashMap<String, Vec<NodeIdx>>,
    /// `(project_idx, normalized_pkg_name)` -> `Package` node for external `use`/`import` resolution.
    project_packages: FxHashMap<(NodeIdx, String), NodeIdx>,
    /// `child_project_idx -> parent_project_idx` from Layer 2 `Project -[:CONTAINS]-> Project`.
    parent_project: FxHashMap<NodeIdx, NodeIdx>,
    /// `(project_idx, normalized_dep_pkg_or_name)` -> local `Project` node from `Project -[:DEPENDS_ON]-> Project`.
    project_dep_by_pkg: FxHashMap<(NodeIdx, String), NodeIdx>,
    /// `(project_idx, target_pkg_or_proj_idx)` -> `(version, scope)` for preserving metadata on inherited edges.
    project_package_meta: FxHashMap<(NodeIdx, NodeIdx), (Option<String>, Option<String>)>,
    /// Workspace-wide `normalized_pkg_name -> Package` fallback for hoisted monorepo packages.
    global_packages: FxHashMap<String, NodeIdx>,
    /// `src_file -> explicitly imported target files` populated during Pass 1.
    imported_files: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// `src_file -> explicitly imported namespace names (lowercase)` populated during Pass 1.
    imported_namespaces: FxHashMap<NodeIdx, FxHashSet<String>>,
    /// `(scope_node_idx, var_name) -> type_name`.
    var_types: FxHashMap<(NodeIdx, String), String>,
    /// `fn_idx -> owner_type_idx` (including nested lambdas/local functions inside methods).
    fn_owner_type: FxHashMap<NodeIdx, NodeIdx>,
    /// `nested_type_idx -> enclosing_type_idx`.
    type_owner_type: FxHashMap<NodeIdx, NodeIdx>,
    /// `(owner_type_idx, member_name) -> Member node` for canonical `(Member)-[:ACCESSED_BY]->(Function)`.
    members_by_type: FxHashMap<(NodeIdx, String), NodeIdx>,
    /// `member_name -> Vec<Member>` for cross-file infra variable references (e.g. Terraform `var.*`, `local.*`).
    members_by_name: FxHashMap<String, Vec<NodeIdx>>,
    /// `type_idx -> constructor Function` for canonical `(Function)-[:INSTANTIATES]->(Function)`.
    ctors_by_type: FxHashMap<NodeIdx, NodeIdx>,
    /// `table_name -> Vec<Table>` for fallback entity/table lookups.
    tables_by_name: FxHashMap<String, Vec<NodeIdx>>,
    /// `type_idx -> Vec<Table>` via `PERSISTED_IN` edges (JPA/Mongo entity mapping).
    type_persisted_tables: FxHashMap<NodeIdx, Vec<NodeIdx>>,
    /// `(file_idx, alias) -> target_symbol` & global identifier alias map for CJS re-exports/destructuring.
    local_aliases: FxHashMap<(NodeIdx, String), String>,
    global_aliases: FxHashMap<String, Vec<String>>,
    /// Sibling partial type `(type_name, var_name) -> type_name` unification map.
    partial_var_types: FxHashMap<(String, String), String>,
    /// Files that act as re-export barrels (`index.*`, `mod.*`, `__init__.*`, or pure re-export files).
    barrel_files: FxHashSet<NodeIdx>,
    /// Direct Layer 2 `Project -[:DEPENDS_ON]-> Project` edges.
    direct_proj_deps: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// Transitive closure of declared Layer 2 `Project -[:DEPENDS_ON]-> Project` edges.
    reachable_projects: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// `target_proj -> friend_projects` granted access to `Visibility::Internal` (`InternalsVisibleTo`).
    friend_projects: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// Ecosystems that declare explicit local `Project -[:DEPENDS_ON]-> Project` edges in this workspace.
    strict_ecosystems: FxHashSet<String>,
    /// Lowercase normalized project/package name -> matching `Project` nodes for O(1) qualified calls.
    projects_by_norm_name: FxHashMap<String, Vec<NodeIdx>>,
    /// Go workspace modules sorted by module path length descending: `(module_path_low, proj_dir_low)`.
    go_module_roots: Vec<(String, String)>,
    /// Lowercase directory path -> non-test `.go` `File` nodes in that Go package directory.
    go_files_by_dir: FxHashMap<String, Vec<NodeIdx>>,
    /// Every `.go` `File` node (prod and test) -> lowercase directory path.
    go_file_dir: FxHashMap<NodeIdx, String>,
    /// Lowercase directory path -> declared Go `package <name>` identifier from non-test `.go` files.
    go_dir_pkg_name: FxHashMap<String, String>,
    /// `(src_file, local_pkg_ident)` -> lowercase target Go package directory path, populated in Pass 1.
    go_import_dirs: FxHashMap<(NodeIdx, String), String>,
    /// `(src_file, ext_pkg_ident)` for non-local / stdlib Go imports, populated in Pass 1.
    go_external_imports: FxHashSet<(NodeIdx, String)>,
    /// Extension methods (`C#` `this T` and `Kotlin` `fun T.ext`) indexed by method name -> `(receiver_type_opt, fn_idx)`.
    ext_methods_by_name: FxHashMap<String, Vec<(Option<String>, NodeIdx)>>,
}

impl SymbolIndex {
    fn build(
        graph: &WorkGraph,
        bindings: &[crate::graph::scratch::VarBinding],
        type_hints: &FxHashMap<NodeIdx, crate::graph::scratch::TypeScratchHints>,
        fn_hints: &FxHashMap<NodeIdx, crate::graph::scratch::FunctionScratchHints>,
        config_kv: &FxHashMap<NodeIdx, Vec<crate::graph::scratch::ConfigEntry>>,
        call_slices: &[crate::graph::scratch::CallSliceSignal],
        const_tables: &FxHashMap<NodeIdx, Vec<crate::graph::scratch::ConstEntry>>,
    ) -> Self {
        let mut types_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut fns_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut methods_by_type: FxHashMap<(String, String), Vec<NodeIdx>> = FxHashMap::default();
        let mut type_bases: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut type_superclasses: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut type_impls: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut files_by_stem: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut files_by_path: FxHashMap<String, NodeIdx> = FxHashMap::default();
        let mut files_by_filename: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut files_by_dir_index: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut fn_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        let mut type_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        let mut members_by_type: FxHashMap<(NodeIdx, String), NodeIdx> = FxHashMap::default();
        let mut members_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut ctors_by_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        let mut tables_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut type_persisted_tables: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        let mut barrel_files: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut files_with_fns: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut go_module_roots: Vec<(String, String)> = Vec::new();
        let mut go_files_by_dir: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut go_file_dir: FxHashMap<NodeIdx, String> = FxHashMap::default();
        let mut go_dir_pkg_name: FxHashMap<String, String> = FxHashMap::default();

        for tidx in graph.nodes_of_kind(NodeKind::Type) {
            let n = graph.node(tidx);
            types_by_name.entry(n.name.clone()).or_default().push(tidx);
            if let Some((_, leaf)) = n.name.rsplit_once("::")
                && !leaf.is_empty()
            {
                types_by_name.entry(leaf.to_owned()).or_default().push(tidx);
            }
            if let NodeData::Type(tp) = graph.data(tidx) {
                for attr in &tp.attributes {
                    if let Some(bean) = extract_named_bean_attr(attr) {
                        types_by_name.entry(bean).or_default().push(tidx);
                    }
                }
            }
            if let Some(hints) = type_hints.get(&tidx) {
                for bean in &hints.bean_names {
                    types_by_name.entry(bean.clone()).or_default().push(tidx);
                }
                for raw_base in &hints.base_types {
                    let base = clean_type_name(raw_base);
                    if !base.is_empty() && base != n.name {
                        let bases = type_bases.entry(n.name.clone()).or_default();
                        if !bases.iter().any(|b| b == base) {
                            bases.push(base.to_owned());
                        }
                        let supers = type_superclasses.entry(n.name.clone()).or_default();
                        if !supers.iter().any(|b| b == base) {
                            supers.push(base.to_owned());
                        }
                        let impls = type_impls.entry(base.to_owned()).or_default();
                        if !impls.iter().any(|t| t == &n.name) {
                            impls.push(n.name.clone());
                        }
                    }
                }
            }
            for e in graph.out_edges(tidx) {
                if e.kind == RelationshipKind::HasMethod && graph.node(e.to).kind() == NodeKind::Function {
                    fn_owner_type.insert(e.to, tidx);
                    if matches!(
                        graph.data(e.to),
                        NodeData::Function(fp) if fp.kind == ce_ontology::FunctionKind::Constructor
                    ) {
                        ctors_by_type
                            .entry(tidx)
                            .and_modify(|cur| {
                                if graph.node(e.to).id < graph.node(*cur).id {
                                    *cur = e.to;
                                }
                            })
                            .or_insert(e.to);
                    }
                    methods_by_type
                        .entry((n.name.clone(), graph.node(e.to).name.clone()))
                        .or_default()
                        .push(e.to);
                } else if matches!(
                    e.kind,
                    RelationshipKind::Declares | RelationshipKind::Contains
                ) && graph.node(e.to).kind() == NodeKind::Type
                {
                    type_owner_type.insert(e.to, tidx);
                } else if e.kind == RelationshipKind::HasMember
                    && graph.node(e.to).kind() == NodeKind::Member
                {
                    members_by_type
                        .entry((tidx, graph.node(e.to).name.clone()))
                        .and_modify(|cur| {
                            if graph.node(e.to).id < graph.node(*cur).id {
                                *cur = e.to;
                            }
                        })
                        .or_insert(e.to);
                } else if e.kind == RelationshipKind::PersistedIn
                    && graph.node(e.to).kind() == NodeKind::Table
                {
                    type_persisted_tables.entry(tidx).or_default().push(e.to);
                } else if matches!(
                    e.kind,
                    RelationshipKind::InheritsFrom | RelationshipKind::Implements
                ) && graph.node(e.to).kind() == NodeKind::Type
                {
                    let base = graph.node(e.to).name.as_str();
                    if !base.is_empty() && base != n.name {
                        let bases = type_bases.entry(n.name.clone()).or_default();
                        if !bases.iter().any(|b| b == base) {
                            bases.push(base.to_owned());
                        }
                        if e.kind == RelationshipKind::InheritsFrom {
                            let supers = type_superclasses.entry(n.name.clone()).or_default();
                            if !supers.iter().any(|b| b == base) {
                                supers.push(base.to_owned());
                            }
                        }
                        let impls = type_impls.entry(base.to_owned()).or_default();
                        if !impls.iter().any(|t| t == &n.name) {
                            impls.push(n.name.clone());
                        }
                    }
                }
            }
        }

        // Project Kotlin `companion object` methods onto their enclosing class name
        // so `CodeBlock.of(...)` and `AnnotationSpec.builder(...)` resolve directly.
        for (&nested_ty, &owner_ty) in &type_owner_type {
            let is_companion = graph.node(nested_ty).name == "Companion"
                || matches!(
                    graph.data(nested_ty),
                    NodeData::Type(tp)
                        if ce_semantics::typed_bridge::has_companion_object_projection(tp.language.as_deref())
                            && tp.kind == ce_ontology::TypeKind::Other
                );
            if !is_companion {
                continue;
            }
            let owner_name = graph.node(owner_ty).name.clone();
            for e in graph.out_edges(nested_ty) {
                if e.kind == RelationshipKind::HasMethod
                    && graph.node(e.to).kind() == NodeKind::Function
                {
                    methods_by_type
                        .entry((owner_name.clone(), graph.node(e.to).name.clone()))
                        .or_default()
                        .push(e.to);
                }
            }
        }

        // Index C# and Kotlin extension methods from `fn_hints`.
        let mut ext_methods_by_name: FxHashMap<String, Vec<(Option<String>, NodeIdx)>> =
            FxHashMap::default();
        for (&fn_idx, hints) in fn_hints {
            if hints.is_extension && graph.is_alive(fn_idx) {
                let mname = graph.node(fn_idx).name.clone();
                let recv = hints
                    .receiver_type
                    .as_deref()
                    .map(clean_type_name)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                ext_methods_by_name
                    .entry(mname)
                    .or_default()
                    .push((recv, fn_idx));
            }
        }
        for list in ext_methods_by_name.values_mut() {
            if list.len() > 1 {
                list.sort_unstable_by(|a, b| graph.node(a.1).id.cmp(&graph.node(b.1).id));
            }
        }

        // Propagate `fn_owner_type` to nested local functions / named lambdas inside methods.
        for fidx in graph.nodes_of_kind(NodeKind::Function) {
            if fn_owner_type.contains_key(&fidx) {
                continue;
            }
            let mut cur = fidx;
            for _ in 0..4 {
                let parent = graph
                    .in_edges(cur)
                    .find(|e| {
                        matches!(
                            e.kind,
                            RelationshipKind::HasMethod | RelationshipKind::Declares
                        )
                    })
                    .map(|e| e.from);
                let Some(p) = parent else {
                    break;
                };
                if graph.node(p).kind() == NodeKind::Type {
                    fn_owner_type.insert(fidx, p);
                    break;
                }
                if let Some(&ty) = fn_owner_type.get(&p) {
                    fn_owner_type.insert(fidx, ty);
                    break;
                }
                cur = p;
            }
        }

        for fidx in graph.nodes_of_kind(NodeKind::Function) {
            let name = graph.node(fidx).name.clone();
            fns_by_name.entry(name).or_default().push(fidx);
            if let Some(owner_f) = graph.owner_file(fidx) {
                files_with_fns.insert(owner_f);
                if let NodeData::Function(fp) = graph.data(fidx)
                    && let Some(ref ns) = fp.namespace
                    && !ns.is_empty()
                    && is_non_test_go_file(graph, owner_f)
                    && let Some(fpath) = graph.node(owner_f).path.as_deref()
                {
                    let dir = file_dir_low(fpath);
                    go_dir_pkg_name
                        .entry(dir)
                        .or_insert_with(|| ns.clone());
                }
            }
        }
        for tbl_idx in graph.nodes_of_kind(NodeKind::Table) {
            let name = graph.node(tbl_idx).name.clone();
            tables_by_name.entry(name).or_default().push(tbl_idx);
        }
        if graph.nodes_of_kind(NodeKind::CloudResource).next().is_some() {
            for midx in graph.nodes_of_kind(NodeKind::Member) {
                let name = graph.node(midx).name.clone();
                members_by_name.entry(name).or_default().push(midx);
            }
        }

        for file_idx in graph.nodes_of_kind(NodeKind::File) {
            if let Some(p) = graph.node(file_idx).path.as_deref() {
                let norm = p.replace('\\', "/");
                let lower = norm.to_ascii_lowercase();
                files_by_path.insert(lower.clone(), file_idx);
                if is_go_file(graph, file_idx) {
                    let dir = lower.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                    go_file_dir.insert(file_idx, dir.to_owned());
                    if is_non_test_go_file(graph, file_idx) {
                        go_files_by_dir.entry(dir.to_owned()).or_default().push(file_idx);
                        if let NodeData::File(fp) = graph.data(file_idx)
                            && let Some(ref ns) = fp.namespace
                            && !ns.is_empty()
                        {
                            go_dir_pkg_name
                                .entry(dir.to_owned())
                                .or_insert_with(|| ns.clone());
                        }
                    }
                }
                if let Some(fname) = lower.rsplit('/').next() {
                    files_by_filename.entry(fname.to_owned()).or_default().push(file_idx);
                }
                let no_ext = norm.rsplit_once('.').map(|(s, _)| s).unwrap_or(&norm);
                files_by_stem.entry(no_ext.to_owned()).or_default().push(file_idx);
                let no_ext_low = no_ext.to_ascii_lowercase();
                if no_ext_low != no_ext {
                    files_by_stem.entry(no_ext_low.clone()).or_default().push(file_idx);
                }
                let stem = no_ext.rsplit('/').next().unwrap_or(no_ext);
                files_by_stem.entry(stem.to_owned()).or_default().push(file_idx);
                if matches!(stem, "index" | "mod" | "__init__")
                    && let Some((dir, _)) = no_ext_low.rsplit_once('/')
                {
                    files_by_dir_index.entry(dir.to_owned()).or_default().push(file_idx);
                    barrel_files.insert(file_idx);
                } else if !files_with_fns.contains(&file_idx) {
                    barrel_files.insert(file_idx);
                }
            }
        }
        for files in go_files_by_dir.values_mut() {
            if files.len() > 1 {
                files.sort_unstable_by(|&a, &b| {
                    let pa = graph.node(a).path.as_deref().unwrap_or("");
                    let pb = graph.node(b).path.as_deref().unwrap_or("");
                    pa.cmp(pb).then_with(|| graph.node(a).id.cmp(&graph.node(b).id))
                });
            }
        }
        for bases in type_bases.values_mut() {
            if bases.len() > 1 {
                bases.sort_unstable();
                bases.dedup();
            }
        }
        for supers in type_superclasses.values_mut() {
            if supers.len() > 1 {
                supers.sort_unstable();
                supers.dedup();
            }
        }
        // Only dispatch interface -> implementor for workspace-defined types; never dispatch
        // external language stdlib interfaces (`Map`, `Runnable`, `IEnumerable`, `str`, `Function`)
        // to arbitrary unrelated workspace classes that happen to implement them.
        type_impls.retain(|base, _| types_by_name.contains_key(base));
        for impls in type_impls.values_mut() {
            if impls.len() > 1 {
                impls.sort_unstable();
                impls.dedup();
            }
        }

        let mut var_types: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        let mut partial_var_types: FxHashMap<(String, String), String> = FxHashMap::default();
        for vb in bindings {
            var_types.insert((vb.scope, vb.var_name.clone()), vb.type_name.clone());
            if matches!(
                graph.data(vb.scope),
                NodeData::Function(fp) if fp.kind == ce_ontology::FunctionKind::Constructor
            ) && let Some(&owner_ty) = fn_owner_type.get(&vb.scope)
            {
                var_types
                    .entry((owner_ty, vb.var_name.clone()))
                    .or_insert_with(|| vb.type_name.clone());
            }
            if matches!(
                graph.data(vb.scope),
                NodeData::Type(tp) if tp.is_partial
            ) {
                let tname = graph.node(vb.scope).name.clone();
                partial_var_types.insert((tname, vb.var_name.clone()), vb.type_name.clone());
            }
        }

        let mut local_aliases: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        let mut global_aliases: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut record_alias =
            |fidx_opt: Option<NodeIdx>, key: &str, target: &str, allow_global: bool| {
                let t = target.trim();
                let tail = t.rsplit('.').next().unwrap_or(t).trim();
                let resolved = if is_simple_symbol_ident(t) {
                    t
                } else if t.contains('.') && is_simple_symbol_ident(tail) {
                    tail
                } else {
                    return;
                };
                if resolved == key {
                    return;
                }
                if let Some(fidx) = fidx_opt {
                    local_aliases.insert((fidx, key.to_owned()), resolved.to_owned());
                    let short_key = key.rsplit('.').next().unwrap_or(key);
                    if short_key != key {
                        local_aliases.insert((fidx, short_key.to_owned()), resolved.to_owned());
                    }
                }
                if allow_global {
                    let short_key = key.rsplit('.').next().unwrap_or(key);
                    if short_key.len() >= 2 && resolved.len() >= 2 {
                        let list = global_aliases.entry(short_key.to_owned()).or_default();
                        if !list.iter().any(|x| x == resolved) {
                            list.push(resolved.to_owned());
                        }
                    }
                }
            };
        let mut ct_files: Vec<NodeIdx> = const_tables.keys().copied().collect();
        ct_files.sort_by_key(|n| graph.node(*n).id.as_str());
        for fidx in ct_files {
            let Some(entries) = const_tables.get(&fidx) else {
                continue;
            };
            for e in entries {
                record_alias(Some(fidx), &e.name, &e.value, true);
            }
        }
        for vb in bindings {
            let fidx_opt = graph
                .owner_file(vb.scope)
                .or_else(|| (graph.node(vb.scope).kind() == NodeKind::File).then_some(vb.scope));
            let is_file_scope = graph.node(vb.scope).kind() == NodeKind::File;
            record_alias(fidx_opt, &vb.var_name, &vb.type_name, is_file_scope);
        }
        for midx in graph.nodes_of_kind(NodeKind::Member) {
            if let NodeData::Member(mp) = graph.data(midx)
                && let Some(ref prev) = mp.initializer_preview
            {
                record_alias(graph.owner_file(midx), &graph.node(midx).name, prev, false);
            }
        }

        let mut direct_proj_deps: FxHashMap<NodeIdx, FxHashSet<NodeIdx>> = FxHashMap::default();
        let mut project_packages: FxHashMap<(NodeIdx, String), NodeIdx> = FxHashMap::default();
        let mut parent_project: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        let mut project_dep_by_pkg: FxHashMap<(NodeIdx, String), NodeIdx> = FxHashMap::default();
        let mut project_package_meta: FxHashMap<(NodeIdx, NodeIdx), (Option<String>, Option<String>)> =
            FxHashMap::default();
        let mut global_packages: FxHashMap<String, NodeIdx> = FxHashMap::default();
        let mut strict_ecosystems: FxHashSet<String> = FxHashSet::default();
        for pidx in graph.nodes_of_kind(NodeKind::Project) {
            let src_eco = project_ecosystem(graph, pidx);
            if src_eco.is_some_and(ce_semantics::typed_bridge::uses_module_path_import_roots)
                && let NodeData::Project(pp) = graph.data(pidx)
                && let Some(ref mod_path) = pp.package_name
            {
                let mp = mod_path.trim().trim_matches('/').to_ascii_lowercase();
                if !mp.is_empty() {
                    let pdir = graph
                        .node(pidx)
                        .path
                        .as_deref()
                        .unwrap_or("")
                        .replace('\\', "/")
                        .trim_matches('/')
                        .to_ascii_lowercase();
                    go_module_roots.push((mp, pdir));
                }
            }
            for e in graph.out_edges(pidx) {
                if !matches!(
                    e.kind,
                    RelationshipKind::DependsOn | RelationshipKind::Contains
                ) || e.to == pidx
                {
                    continue;
                }
                match graph.node(e.to).kind() {
                    NodeKind::Project => {
                        direct_proj_deps.entry(pidx).or_default().insert(e.to);
                        if e.kind == RelationshipKind::Contains {
                            let new_len = graph
                                .node(pidx)
                                .path
                                .as_deref()
                                .map_or(0, str::len);
                            parent_project
                                .entry(e.to)
                                .and_modify(|cur| {
                                    let cur_len = graph
                                        .node(*cur)
                                        .path
                                        .as_deref()
                                        .map_or(0, str::len);
                                    if new_len > cur_len {
                                        *cur = pidx;
                                    }
                                })
                                .or_insert(pidx);
                        }
                        if e.kind == RelationshipKind::DependsOn {
                            if let Some(eco) = src_eco {
                                strict_ecosystems.insert(eco.to_ascii_lowercase());
                            }
                            if let EdgeData::Dependency(d) = &e.data {
                                project_package_meta
                                    .entry((pidx, e.to))
                                    .or_insert_with(|| (d.version.clone(), d.scope.clone()));
                            }
                            let dep_name = graph.node(e.to).name.to_ascii_lowercase();
                            if !dep_name.is_empty() {
                                project_dep_by_pkg.insert((pidx, dep_name.clone()), e.to);
                                let under = dep_name.replace('-', "_");
                                if under != dep_name {
                                    project_dep_by_pkg.insert((pidx, under), e.to);
                                }
                            }
                            if let NodeData::Project(dp) = graph.data(e.to)
                                && let Some(ref dpkg) = dp.package_name
                            {
                                let dpkg_low = dpkg.to_ascii_lowercase();
                                if !dpkg_low.is_empty() {
                                    project_dep_by_pkg.insert((pidx, dpkg_low.clone()), e.to);
                                    let under = dpkg_low.replace('-', "_");
                                    if under != dpkg_low {
                                        project_dep_by_pkg.insert((pidx, under), e.to);
                                    }
                                }
                            }
                        }
                    }
                    NodeKind::Package => {
                        if let EdgeData::Dependency(d) = &e.data {
                            project_package_meta
                                .entry((pidx, e.to))
                                .or_insert_with(|| (d.version.clone(), d.scope.clone()));
                        }
                        let pkg_low = graph.node(e.to).name.to_ascii_lowercase();
                        project_packages.insert((pidx, pkg_low.clone()), e.to);
                        global_packages
                            .entry(pkg_low.clone())
                            .and_modify(|cur| {
                                if graph.node(e.to).id < graph.node(*cur).id {
                                    *cur = e.to;
                                }
                            })
                            .or_insert(e.to);
                        let underscored = pkg_low.replace('-', "_");
                        if underscored != pkg_low {
                            project_packages.insert((pidx, underscored.clone()), e.to);
                            global_packages
                                .entry(underscored)
                                .and_modify(|cur| {
                                    if graph.node(e.to).id < graph.node(*cur).id {
                                        *cur = e.to;
                                    }
                                })
                                .or_insert(e.to);
                        }
                    }
                    _ => {}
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

        let friend_projects = build_friend_projects(graph, config_kv, call_slices);

        let mut hot_scoped: FxHashMap<(usize, usize), ScopedCandidates> = FxHashMap::default();
        for cands in types_by_name
            .values()
            .chain(fns_by_name.values())
            .chain(files_by_stem.values())
        {
            if cands.len() > HOT_CANDIDATE_THRESHOLD {
                hot_scoped.insert(
                    (cands.as_ptr() as usize, cands.len()),
                    ScopedCandidates::build(graph, cands),
                );
            }
        }

        let mut projects_by_norm_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        for pidx in graph.nodes_of_kind(NodeKind::Project) {
            let norm_name = graph.node(pidx).name.to_ascii_lowercase().replace('-', "_");
            if !norm_name.is_empty() {
                projects_by_norm_name.entry(norm_name).or_default().push(pidx);
            }
            if let NodeData::Project(p) = graph.data(pidx)
                && let Some(ref pkg) = p.package_name
            {
                let norm_pkg = pkg.to_ascii_lowercase().replace('-', "_");
                if !norm_pkg.is_empty() {
                    let entry = projects_by_norm_name.entry(norm_pkg).or_default();
                    if !entry.contains(&pidx) {
                        entry.push(pidx);
                    }
                }
            }
        }

        go_module_roots.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

        Self {
            types_by_name,
            fns_by_name,
            hot_scoped,
            methods_by_type,
            type_bases,
            type_superclasses,
            type_impls,
            files_by_stem,
            files_by_path,
            files_by_filename,
            files_by_dir_index,
            project_packages,
            parent_project,
            project_dep_by_pkg,
            project_package_meta,
            global_packages,
            imported_files: FxHashMap::default(),
            imported_namespaces: FxHashMap::default(),
            var_types,
            fn_owner_type,
            type_owner_type,
            members_by_type,
            members_by_name,
            ctors_by_type,
            tables_by_name,
            type_persisted_tables,
            local_aliases,
            global_aliases,
            partial_var_types,
            barrel_files,
            direct_proj_deps,
            reachable_projects,
            friend_projects,
            strict_ecosystems,
            projects_by_norm_name,
            go_module_roots,
            go_files_by_dir,
            go_file_dir,
            go_dir_pkg_name,
            go_import_dirs: FxHashMap::default(),
            go_external_imports: FxHashSet::default(),
            ext_methods_by_name,
        }
    }

    fn record_file_import(&mut self, src_file: NodeIdx, dst_file: NodeIdx) {
        self.imported_files.entry(src_file).or_default().insert(dst_file);
    }

    fn resolve_go_local_package_dir(&self, raw_spec: &str) -> Option<String> {
        let spec_low = raw_spec
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '`'))
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_lowercase();
        if spec_low.is_empty() {
            return None;
        }
        for (mod_path, proj_dir) in &self.go_module_roots {
            if spec_low == *mod_path {
                if self.go_files_by_dir.contains_key(proj_dir) {
                    return Some(proj_dir.clone());
                }
            } else if let Some(rest) = spec_low
                .strip_prefix(mod_path.as_str())
                .and_then(|s| s.strip_prefix('/'))
            {
                let dir = if proj_dir.is_empty() {
                    rest.to_owned()
                } else {
                    format!("{proj_dir}/{rest}")
                };
                if self.go_files_by_dir.contains_key(&dir) {
                    return Some(dir);
                }
            }
        }
        if spec_low.contains('/') && self.go_files_by_dir.contains_key(&spec_low) {
            return Some(spec_low);
        }
        None
    }

    fn record_namespace_import(&mut self, src_file: NodeIdx, raw_spec: &str) {
        let trimmed = raw_spec
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>' | ';'));
        if trimmed.is_empty() || matches!(trimmed.as_bytes().first(), Some(b'.' | b'/')) {
            return;
        }
        let clean = trimmed
            .strip_suffix(".*")
            .or_else(|| trimmed.strip_suffix("::*"))
            .unwrap_or(trimmed);
        if !clean.is_empty() {
            self.imported_namespaces
                .entry(src_file)
                .or_default()
                .insert(clean.to_ascii_lowercase());
        }
    }

    fn matches_imported_namespace(
        &self,
        graph: &WorkGraph,
        src_file: Option<NodeIdx>,
        cand: NodeIdx,
    ) -> bool {
        let Some(sf) = src_file else {
            return false;
        };
        let Some(ns_set) = self.imported_namespaces.get(&sf) else {
            return false;
        };
        let cand_ns = match graph.data(cand) {
            NodeData::Type(tp) => tp.namespace.as_deref(),
            NodeData::Function(fp) => fp.namespace.as_deref().or_else(|| {
                self.fn_owner_type.get(&cand).and_then(|&owner_ty| {
                    if let NodeData::Type(tp) = graph.data(owner_ty) {
                        tp.namespace.as_deref()
                    } else {
                        None
                    }
                })
            }),
            _ => None,
        };
        let Some(ns) = cand_ns.filter(|s| !s.is_empty()) else {
            return false;
        };
        ns_set.contains(&ns.to_ascii_lowercase())
    }

    fn expand_barrel_imports(&mut self, graph: &WorkGraph) {
        for _ in 0..4 {
            let mut additions: Vec<(NodeIdx, NodeIdx)> = Vec::new();
            for (&src, targets) in &self.imported_files {
                if targets.len() >= MAX_IMPORTED_FILES_PER_FILE {
                    continue;
                }
                let mut added_for_src = 0usize;
                for &mid in targets {
                    if !self.barrel_files.contains(&mid) && !is_index_stem_file(graph, mid) {
                        continue;
                    }
                    if let Some(reexports) = self.imported_files.get(&mid) {
                        if reexports.len() > MAX_BARREL_REEXPORTS {
                            continue;
                        }
                        for &dst in reexports {
                            if dst != src && !targets.contains(&dst) {
                                additions.push((src, dst));
                                added_for_src += 1;
                                if targets.len() + added_for_src >= MAX_IMPORTED_FILES_PER_FILE {
                                    break;
                                }
                            }
                        }
                    }
                    if targets.len() + added_for_src >= MAX_IMPORTED_FILES_PER_FILE {
                        break;
                    }
                }
            }
            if additions.is_empty() {
                break;
            }
            for (src, dst) in additions {
                self.imported_files.entry(src).or_default().insert(dst);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn lookup_method_with_hierarchy(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        start_type: &str,
        method_name: &str,
        skip_self: bool,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        self.lookup_method_with_hierarchy_scoped(
            graph,
            source,
            start_type,
            None,
            None,
            method_name,
            skip_self,
            src_file,
            src_proj,
            src_family,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn lookup_method_with_hierarchy_scoped(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        start_type: &str,
        start_go_dir: Option<&str>,
        origin_file: Option<NodeIdx>,
        method_name: &str,
        skip_self: bool,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        if !skip_self
            && let Some(cands) =
                self.methods_by_type.get(&(start_type.to_owned(), method_name.to_owned()))
        {
            let hit = if let Some(dir) = start_go_dir {
                self.pick_best_filtered(
                    graph,
                    source,
                    cands,
                    src_file,
                    src_proj,
                    src_family,
                    true,
                    |c| {
                        graph
                            .owner_file(c)
                            .and_then(|f| self.go_file_dir.get(&f))
                            .map(String::as_str)
                            == Some(dir)
                    },
                )
            } else if let Some(of) = origin_file {
                self.pick_best_filtered(
                    graph,
                    source,
                    cands,
                    src_file,
                    src_proj,
                    src_family,
                    true,
                    |c| graph.owner_file(c) == Some(of),
                )
                .or_else(|| {
                    self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
                })
            } else {
                self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
            };
            if hit.is_some() {
                return hit;
            }
        }

        // Walk concrete superclasses (`InheritsFrom`) first (bounded depth 4) so superclass
        // implementations win over materialized transitive `Implements` interface shortcuts.
        for base_map in [&self.type_superclasses, &self.type_bases] {
            let mut visited: FxHashSet<&str> = FxHashSet::default();
            visited.insert(start_type);
            let mut frontier: Vec<&str> = vec![start_type];
            for _ in 0..4 {
                let mut next = Vec::new();
                for ty in frontier {
                    if let Some(bases) = base_map.get(ty) {
                        for b in bases {
                            if visited.insert(b.as_str()) {
                                if let Some(cands) =
                                    self.methods_by_type.get(&(b.clone(), method_name.to_owned()))
                                    && let Some(hit) = self.pick_best(
                                        graph, source, cands, src_file, src_proj, src_family, true,
                                    )
                                {
                                    return Some(hit);
                                }
                                next.push(b.as_str());
                            }
                        }
                    }
                }
                if next.is_empty() {
                    break;
                }
                frontier = next;
            }
        }

        // If receiver is an interface without a matching method body, check concrete implementors.
        if !skip_self
            && let Some(impls) = self.type_impls.get(start_type)
        {
            let mut impl_cands = Vec::new();
            for imp in impls {
                if let Some(cands) =
                    self.methods_by_type.get(&(imp.clone(), method_name.to_owned()))
                {
                    impl_cands.extend_from_slice(cands);
                }
            }
            if !impl_cands.is_empty()
                && let Some(hit) =
                    self.pick_best(graph, source, &impl_cands, src_file, src_proj, src_family, true)
            {
                return Some(hit);
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn lookup_extension_method(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        short_ty: &str,
        resolved_local: bool,
        method_name: &str,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let entries = self.ext_methods_by_name.get(method_name)?;
        // Pass 1: receiver type matches extension receiver (exact, case-insensitive, or inherited/implemented).
        if !short_ty.is_empty() {
            let mut typed_cands: Vec<NodeIdx> = Vec::new();
            for (recv_opt, fn_idx) in entries {
                if let Some(ext_recv) = recv_opt
                    && (ext_recv.eq_ignore_ascii_case(short_ty)
                        || self.type_inherits_from(short_ty, ext_recv))
                {
                    typed_cands.push(*fn_idx);
                }
            }
            if !typed_cands.is_empty()
                && let Some(hit) = self.pick_best(
                    graph, source, &typed_cands, src_file, src_proj, src_family, true,
                )
            {
                return Some(hit);
            }
        }
        // Pass 2: untyped, generic, or external/stdlib receiver — require unambiguous resolution
        // (`allow_overloads = false`, which still permits overloads on a single C# static class)
        // and refuse to hijack names that also exist as regular class methods on workspace types.
        let is_untyped_or_external = !resolved_local
            || short_ty.is_empty()
            || !self.types_by_name.contains_key(short_ty);
        let has_competing_class_method = self.fns_by_name.get(method_name).is_some_and(|cands| {
            cands.iter().any(|&c| {
                self.fn_owner_type.contains_key(&c)
                    && !entries.iter().any(|(_, ext_fn)| *ext_fn == c)
            })
        });
        if is_untyped_or_external && !has_competing_class_method {
            let all_fns: Vec<NodeIdx> = entries.iter().map(|(_, idx)| *idx).collect();
            if let Some(hit) = self.pick_best(
                graph, source, &all_fns, src_file, src_proj, src_family, false,
            ) {
                return Some(hit);
            }
        }
        None
    }

    fn allows_cross_project(
        &self,
        graph: &WorkGraph,
        src_proj: Option<NodeIdx>,
        dst_proj: Option<NodeIdx>,
        explicitly_imported_file: bool,
        explicitly_imported_ns: bool,
    ) -> bool {
        if explicitly_imported_file {
            return true;
        }
        let (Some(sp), Some(dp)) = (src_proj, dst_proj) else {
            return true;
        };
        if sp == dp {
            return true;
        }
        if self
            .reachable_projects
            .get(&sp)
            .is_some_and(|set| set.contains(&dp))
        {
            return true;
        }
        let Some(eco) = project_ecosystem(graph, sp) else {
            return true;
        };
        let eco_low = eco.to_ascii_lowercase();
        if self.strict_ecosystems.contains(&eco_low) {
            return false;
        }
        if explicitly_imported_ns {
            return true;
        }
        // Manifest-backed projects define their compile-time dependency boundary explicitly;
        // independent microservices with 0 inter-project `DEPENDS_ON` edges must never resolve
        // each other's symbols across project boundaries without an explicit import.
        matches!(
            eco_low.as_str(),
            "directory" | "workspace" | "unknown" | "generic"
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve(
        &self,
        graph: &WorkGraph,
        semantics: &crate::semantics::SemanticsRegistry,
        source: NodeIdx,
        target_name: &str,
        receiver: Option<&str>,
        kind: RelationshipKind,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let src_file = graph
            .owner_file(source)
            .or_else(|| (graph.node(source).kind() == NodeKind::File).then_some(source));
        let src_proj = graph.owner_project(source);

        match kind {
            RelationshipKind::UsesType
            | RelationshipKind::OfType
            | RelationshipKind::Implements
            | RelationshipKind::ImplementedBy
            | RelationshipKind::Declares
            | RelationshipKind::Renders => {
                let clean = clean_type_name(target_name);
                let cands = self
                    .types_by_name
                    .get(clean)
                    .or_else(|| self.types_by_name.get(target_name))?;
                self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
            }
            RelationshipKind::InheritsFrom => {
                if let Some(sf) = src_file
                    && let Some(recv_pkg) = receiver
                    && self.go_external_imports.contains(&(sf, recv_pkg.to_owned()))
                {
                    return None;
                }
                let clean = clean_type_name(target_name);
                if let Some(cands) = self
                    .types_by_name
                    .get(clean)
                    .or_else(|| self.types_by_name.get(target_name))
                    && let Some(hit) =
                        self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
                {
                    return Some(hit);
                }
                // Class mixin factory pattern (`class X extends MixinFactory(...)` in JS/TS/Python):
                // the base expression lowers to the factory function name.
                let fn_cands = self
                    .fns_by_name
                    .get(clean)
                    .or_else(|| self.fns_by_name.get(target_name))?;
                self.pick_best(graph, source, fn_cands, src_file, src_proj, src_family, false)
            }
            RelationshipKind::Instantiates => {
                let clean = clean_type_name(target_name);
                if let Some(cands) = self
                    .types_by_name
                    .get(clean)
                    .or_else(|| self.types_by_name.get(target_name))
                    && let Some(hit) =
                        self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
                {
                    return Some(hit);
                }
                self.resolve_import_target(graph, source, target_name, src_file, src_proj, src_family)
            }
            RelationshipKind::Handles => {
                let clean = clean_type_name(target_name);
                if let Some(cands) = self
                    .types_by_name
                    .get(clean)
                    .or_else(|| self.types_by_name.get(target_name))
                    && let Some(hit) =
                        self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
                {
                    return Some(hit);
                }
                self.fns_by_name
                    .get(target_name)
                    .and_then(|c| self.pick_best(graph, source, c, src_file, src_proj, src_family, false))
            }
            RelationshipKind::Triggers => {
                if let Some(recv) = receiver {
                    let short_ty = clean_type_name(recv);
                    if !short_ty.is_empty()
                        && let Some(hit) = self.lookup_method_with_hierarchy(
                            graph,
                            source,
                            short_ty,
                            target_name,
                            false,
                            src_file,
                            src_proj,
                            src_family,
                        )
                    {
                        return Some(hit);
                    }
                }
                let leaf = target_name.rsplit(['.', ':']).next().unwrap_or(target_name);
                let cands = self
                    .fns_by_name
                    .get(target_name)
                    .or_else(|| self.fns_by_name.get(leaf))?;
                let hit = self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)?;
                if src_proj.is_some()
                    && graph.owner_project(hit).is_some()
                    && graph.owner_project(hit) != src_proj
                {
                    return None;
                }
                Some(hit)
            }
            RelationshipKind::CalledBy | RelationshipKind::EnforcedBy => {
                if let Some(recv) = receiver {
                    let short_ty = clean_type_name(recv);
                    if !short_ty.is_empty()
                        && let Some(hit) = self.lookup_method_with_hierarchy(
                            graph,
                            source,
                            short_ty,
                            target_name,
                            false,
                            src_file,
                            src_proj,
                            src_family,
                        )
                    {
                        return Some(hit);
                    }
                }
                self.fns_by_name
                    .get(target_name)
                    .and_then(|c| self.pick_best(graph, source, c, src_file, src_proj, src_family, true))
            }
            RelationshipKind::ReadsFrom | RelationshipKind::WritesTo => {
                let clean = clean_type_name(target_name);
                if let Some(cands) = self
                    .types_by_name
                    .get(clean)
                    .or_else(|| self.types_by_name.get(target_name))
                    && let Some(ty_idx) =
                        self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
                    && let Some(tbls) = self.type_persisted_tables.get(&ty_idx)
                    && let Some(&tbl_idx) = tbls.first()
                {
                    return Some(tbl_idx);
                }
                self.tables_by_name
                    .get(target_name)
                    .and_then(|c| self.pick_best(graph, source, c, src_file, src_proj, src_family, true))
            }
            RelationshipKind::DependsOn => {
                if graph.node(source).kind() == NodeKind::CloudResource {
                    let member_cands = self.members_by_name.get(target_name).or_else(|| {
                        let stripped = target_name
                            .strip_prefix("var.")
                            .or_else(|| target_name.strip_prefix("local."))?;
                        let leaf = stripped.split('.').next().unwrap_or(stripped);
                        self.members_by_name.get(leaf)
                    });
                    if let Some(cands) = member_cands
                        && let Some(hit) = self.pick_best(
                            graph, source, cands, src_file, src_proj, src_family, false,
                        )
                    {
                        return Some(hit);
                    }
                }
                if let Some(hit) =
                    self.resolve_import_target(graph, source, target_name, src_file, src_proj, src_family)
                {
                    return Some(hit);
                }
                if graph.node(source).kind() == NodeKind::Type
                    && let Some(cands) = self.types_by_name.get(clean_type_name(target_name))
                {
                    return self.pick_best(
                        graph, source, cands, src_file, src_proj, src_family, true,
                    );
                }
                None
            }
            RelationshipKind::Calls => {
                if let Some(recv) = receiver {
                    if let Some(req_spec) = extract_require_spec(recv)
                        && let Some(req_file) = self.resolve_import_target(
                            graph, source, req_spec, src_file, src_proj, src_family,
                        )
                        && let Some(cands) = self.fns_by_name.get(target_name)
                        && let Some(&hit) = cands
                            .iter()
                            .find(|&&c| graph.is_alive(c) && graph.owner_file(c) == Some(req_file))
                    {
                        return Some(hit);
                    }

                    let clean_recv = recv
                        .strip_prefix("this.")
                        .or_else(|| recv.strip_prefix("self."))
                        .unwrap_or(recv)
                        .trim();

                    // Direct `this` / `self` / `base` / `super` / `super()` call inside an enclosing type.
                    let recv_self_check = recv.trim().strip_suffix("()").unwrap_or(recv.trim());
                    if ce_semantics::lexicon::is_self_or_base_receiver(recv_self_check)
                        && let Some(&owner_ty) = self.fn_owner_type.get(&source)
                    {
                        let tname = &graph.node(owner_ty).name;
                        let skip_self = recv_self_check == "base" || recv_self_check == "super";
                        // Walk concrete `InheritsFrom` node edges directly when resolving `super`/`base`
                        // so same-name subclasses (`flask.Blueprint(sansio.Blueprint)`) hit their exact parent.
                        if skip_self {
                            let mut visited_ty: FxHashSet<NodeIdx> = FxHashSet::default();
                            visited_ty.insert(owner_ty);
                            let mut frontier: Vec<NodeIdx> = vec![owner_ty];
                            for _ in 0..4 {
                                let mut next = Vec::new();
                                for cur_ty in frontier {
                                    for e in graph.out_edges(cur_ty) {
                                        if e.kind == RelationshipKind::InheritsFrom
                                            && graph.node(e.to).kind() == NodeKind::Type
                                            && visited_ty.insert(e.to)
                                        {
                                            for me in graph.out_edges(e.to) {
                                                if me.kind == RelationshipKind::HasMethod
                                                    && graph.node(me.to).kind() == NodeKind::Function
                                                    && graph.node(me.to).name == target_name
                                                    && me.to != source
                                                {
                                                    return Some(me.to);
                                                }
                                            }
                                            next.push(e.to);
                                        }
                                    }
                                }
                                if next.is_empty() {
                                    break;
                                }
                                frontier = next;
                            }
                        }
                        if let Some(hit) = self.lookup_method_with_hierarchy(
                            graph,
                            source,
                            tname,
                            target_name,
                            skip_self,
                            src_file,
                            src_proj,
                            src_family,
                        ) {
                            return Some(hit);
                        }
                    }

                    // Resolve receiver via function-local, enclosing-type, partial-type,
                    // inherited base-type, file-level `var_bindings`, dotted field chains,
                    // or call-return types.
                    let is_go_src = src_file.is_some_and(|sf| self.go_file_dir.contains_key(&sf));
                    let owner_ty_opt = self.fn_owner_type.get(&source).copied();
                    let resolved_recv = self.resolve_receiver_expr_type(
                        graph,
                        source,
                        recv,
                        owner_ty_opt,
                        src_file,
                        src_proj,
                        src_family,
                        0,
                    );
                    if matches!(resolved_recv, Some(ResolvedRecvType::External)) {
                        return None;
                    }
                    let bound_opt = self.lookup_var_binding(
                        graph,
                        source,
                        owner_ty_opt,
                        src_file,
                        clean_recv,
                    );
                    let (short_ty, pinned_go_dir, origin_file): (String, Option<String>, Option<NodeIdx>) =
                        match resolved_recv {
                            Some(ResolvedRecvType::Local {
                                type_name,
                                go_dir,
                                origin_file,
                            }) => (type_name, go_dir, origin_file),
                            _ => {
                                let bt = bound_opt.unwrap_or(clean_recv);
                                (clean_type_name(bt).to_owned(), None, None)
                            }
                        };
                    let resolved_local = bound_opt.is_some_and(|b| !b.ends_with(')'))
                        || (!short_ty.is_empty() && short_ty != clean_type_name(clean_recv));

                    if !short_ty.is_empty()
                        && let Some(hit) = self.lookup_method_with_hierarchy_scoped(
                            graph,
                            source,
                            &short_ty,
                            pinned_go_dir.as_deref(),
                            origin_file,
                            target_name,
                            false,
                            src_file,
                            src_proj,
                            src_family,
                        )
                    {
                        return Some(hit);
                    }
                    if !is_go_src
                        && let Some(hit) = self.lookup_extension_method(
                            graph,
                            source,
                            &short_ty,
                            resolved_local,
                            target_name,
                            src_file,
                            src_proj,
                            src_family,
                        )
                    {
                        return Some(hit);
                    }
                    if matches!(graph.node(source).kind(), NodeKind::Type | NodeKind::File) {
                        let mut chars = target_name.chars();
                        if let Some(first) = chars.next() {
                            let cap: String = first.to_uppercase().chain(chars).collect();
                            for prefix in ["get", "is"] {
                                let getter = format!("{prefix}{cap}");
                                if !short_ty.is_empty()
                                    && let Some(hit) = self.lookup_method_with_hierarchy_scoped(
                                        graph,
                                        source,
                                        &short_ty,
                                        pinned_go_dir.as_deref(),
                                        origin_file,
                                        &getter,
                                        false,
                                        src_file,
                                        src_proj,
                                        src_family,
                                    )
                                {
                                    return Some(hit);
                                }
                            }
                        }
                        if let Some(hit) = self.resolve_javabean_getter(
                            graph,
                            source,
                            target_name,
                            src_file,
                            src_proj,
                            src_family,
                        ) {
                            return Some(hit);
                        }
                    }

                    // Fallback for factory/call receivers (`$this->datasource('orders')->markPaidByIds`):
                    // match quoted class hint or (for dynamic non-Go languages) unique project method,
                    // or caller's `Instantiates` targets.
                    if !resolved_local && recv.contains('(') {
                        if let Some(hint_ty) = extract_quoted_arg(recv)
                            && let Some(hit) = self.lookup_method_with_hierarchy(
                                graph, source, hint_ty, target_name, false, src_file, src_proj, src_family,
                            )
                        {
                            return Some(hit);
                        }
                        if !is_go_src
                            && let Some(sp) = src_proj
                            && let Some(cands) = self.fns_by_name.get(target_name)
                        {
                            let mut unique_hit: Option<NodeIdx> = None;
                            let mut hit_count = 0usize;
                            if let Some(scoped) = self.scoped_for(cands) {
                                if let Some(proj_slice) = scoped.by_proj.get(&sp) {
                                    for &c in proj_slice {
                                        if graph.is_alive(c) {
                                            unique_hit = Some(c);
                                            hit_count += 1;
                                            if hit_count > 1 {
                                                break;
                                            }
                                        }
                                    }
                                }
                            } else {
                                for &c in cands {
                                    if graph.is_alive(c) && graph.owner_project(c) == Some(sp) {
                                        unique_hit = Some(c);
                                        hit_count += 1;
                                        if hit_count > 1 {
                                            break;
                                        }
                                    }
                                }
                            }
                            if hit_count == 1
                                && let Some(hit) = unique_hit
                            {
                                return Some(hit);
                            }
                        }
                    } else if !resolved_local
                        && !is_go_src
                        && !recv.starts_with("this.")
                        && !recv.starts_with("self.")
                    {
                        for e in graph.out_edges(source) {
                            if e.kind == RelationshipKind::Instantiates
                                && graph.node(e.to).kind() == NodeKind::Type
                            {
                                let inst_tname = &graph.node(e.to).name;
                                if let Some(hit) = self.lookup_method_with_hierarchy(
                                    graph, source, inst_tname, target_name, false, src_file, src_proj, src_family,
                                ) {
                                    return Some(hit);
                                }
                            }
                        }
                    }

                    // Never strip instance/field receivers (`this.*`, `self.*`), explicitly typed
                    // receivers (`HttpClient`, `__builtin_map__`), or local function parameters
                    // (`d.get()`) down to unrelated bare workspace functions or class methods.
                    let is_explicit_field_or_bound =
                        recv.starts_with("this.") || recv.starts_with("self.") || resolved_local;
                    let is_local_param = is_fn_parameter(graph, source, clean_recv);
                    if !is_explicit_field_or_bound
                        && !is_local_param
                        && let Some(cands) = self.fns_by_name.get(target_name)
                    {
                        if let Some(hit) = self.resolve_module_or_crate_call(
                            graph, source, recv, cands, src_file, src_proj, src_family,
                        ) {
                            return Some(hit);
                        }
                        if let Some(hit) = self.pick_imported_standalone_for_recv(
                            graph, source, recv, cands, src_file, src_proj, src_family,
                        ) {
                            return Some(hit);
                        }
                    }
                    return None;
                } else if let Some(&owner_ty) = self.fn_owner_type.get(&source) {
                    // Unqualified call inside a class — check sibling or inherited method first.
                    let tname = &graph.node(owner_ty).name;
                    if let Some(hit) = self.lookup_method_with_hierarchy(
                        graph,
                        source,
                        tname,
                        target_name,
                        false,
                        src_file,
                        src_proj,
                        src_family,
                    ) {
                        return Some(hit);
                    }
                }

                // Unqualified call: check if `target_name` is a language built-in callable
                // (e.g. Python `open`, `type`, `len`). Built-ins only resolve if shadowed by a
                // standalone function in the same file or an explicitly imported file — never to
                // unrelated workspace methods/functions or types.
                let is_builtin = is_builtin_callable(graph, semantics, source, src_file, target_name);
                let caller_owner_ty = self.fn_owner_type.get(&source).copied();
                if is_builtin {
                    if let Some(cands) = self.fns_by_name.get(target_name)
                        && let Some(hit) = self.pick_imported_only_filtered(
                            graph,
                            source,
                            cands,
                            src_file,
                            src_proj,
                            src_family,
                            |c| !self.fn_owner_type.contains_key(&c),
                        )
                    {
                        return Some(hit);
                    }
                    return None;
                }

                // Unqualified call: exclude instance methods owned by unrelated classes (an
                // unqualified call cannot invoke another class's instance method without a
                // receiver), then check direct name, export alias chains, JavaBean getters, and
                // callable `Type` constructor invocation.
                if let Some(cands) = self.fns_by_name.get(target_name) {
                    let is_callable = |c: NodeIdx| match self.fn_owner_type.get(&c) {
                        None => true,
                        Some(&ty) => Some(ty) == caller_owner_ty || is_static_fn(graph, c),
                    };
                    if let Some(hit) = self.pick_best_filtered(
                        graph,
                        source,
                        cands,
                        src_file,
                        src_proj,
                        src_family,
                        false,
                        is_callable,
                    ) {
                        return Some(hit);
                    }
                    // Cross-service GraphQL resolver hooks (`publishedItems.resolve`, `auditLogs.resolve`)
                    // cross project boundaries over HTTP without a manifest package dependency.
                    if target_name.ends_with(".resolve")
                        && let Some(hit) = self.pick_best_filtered(
                            graph,
                            source,
                            cands,
                            src_file,
                            None,
                            0,
                            false,
                            is_callable,
                        )
                    {
                        return Some(hit);
                    }
                }
                if let Some(hit) =
                    self.resolve_aliased_fn(graph, source, target_name, src_file, src_proj, src_family)
                {
                    return Some(hit);
                }
                if matches!(graph.node(source).kind(), NodeKind::Type | NodeKind::File)
                    && let Some(hit) =
                        self.resolve_javabean_getter(graph, source, target_name, src_file, src_proj, src_family)
                {
                    return Some(hit);
                }
                if graph.node(source).kind() == NodeKind::Function {
                    let clean = clean_type_name(target_name);
                    if let Some(tcands) = self
                        .types_by_name
                        .get(clean)
                        .or_else(|| self.types_by_name.get(target_name))
                    {
                        return self.pick_best(
                            graph, source, tcands, src_file, src_proj, src_family, true,
                        );
                    }
                }
                None
            }
            RelationshipKind::Configures => {
                let cands = self.members_by_name.get(target_name)?;
                // Deduplicate same-file L3/L4 member pairs so a single variable declaration
                // does not self-collide as ambiguous, preferring the enriched `Member` node.
                let mut by_file: FxHashMap<Option<NodeIdx>, NodeIdx> = FxHashMap::default();
                for &c in cands {
                    let cand_proj = graph.owner_project(c);
                    let in_scope = match (src_proj, cand_proj) {
                        (Some(sp), Some(cp)) => {
                            sp == cp
                                || self
                                    .direct_proj_deps
                                    .get(&sp)
                                    .is_some_and(|deps| deps.contains(&cp))
                        }
                        (None, None) => true,
                        _ => false,
                    };
                    if !in_scope {
                        continue;
                    }
                    let cf = graph.owner_file(c);
                    let cand_rank = |idx: NodeIdx| {
                        let has_type = matches!(
                            graph.data(idx),
                            NodeData::Member(mp) if mp.data_type.is_some()
                        );
                        (has_type, std::cmp::Reverse(graph.node(idx).id.as_str()))
                    };
                    by_file
                        .entry(cf)
                        .and_modify(|cur| {
                            if cand_rank(c) > cand_rank(*cur) {
                                *cur = c;
                            }
                        })
                        .or_insert(c);
                }
                if by_file.is_empty() {
                    return None;
                }
                let mut scoped: Vec<NodeIdx> = by_file.into_values().collect();
                scoped.sort_unstable_by(|&a, &b| graph.node(a).id.cmp(&graph.node(b).id));
                self.pick_best(graph, source, &scoped, src_file, src_proj, src_family, false)
            }
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn lookup_var_binding<'a>(
        &'a self,
        graph: &WorkGraph,
        source: NodeIdx,
        owner_ty_opt: Option<NodeIdx>,
        src_file: Option<NodeIdx>,
        name: &str,
    ) -> Option<&'a str> {
        self.var_types
            .get(&(source, name.to_owned()))
            .map(String::as_str)
            .or_else(|| {
                owner_ty_opt.and_then(|t| {
                    self.var_types
                        .get(&(t, name.to_owned()))
                        .map(String::as_str)
                })
            })
            .or_else(|| {
                owner_ty_opt.and_then(|t| {
                    self.partial_var_types
                        .get(&(graph.node(t).name.clone(), name.to_owned()))
                        .map(String::as_str)
                })
            })
            .or_else(|| {
                owner_ty_opt.and_then(|t| self.lookup_inherited_var_type(graph, t, name))
            })
            .or_else(|| {
                src_file.and_then(|f| {
                    self.var_types
                        .get(&(f, name.to_owned()))
                        .map(String::as_str)
                })
            })
            .or_else(|| {
                let sf = src_file?;
                let dir = self.go_file_dir.get(&sf)?;
                let pkg_files = self.go_files_by_dir.get(dir)?;
                for &pf in pkg_files {
                    if pf != sf
                        && let Some(ty) = self.var_types.get(&(pf, name.to_owned()))
                    {
                        return Some(ty.as_str());
                    }
                }
                None
            })
    }

    fn classify_type_name(
        &self,
        raw: &str,
        eval_file: Option<NodeIdx>,
    ) -> Option<ResolvedRecvType> {
        let cleaned = strip_type_expr_wrappers(raw);
        if cleaned.is_empty() {
            return None;
        }
        if let Some(sf) = eval_file
            && let Some(sf_dir) = self.go_file_dir.get(&sf)
        {
            if let Some((pkg, ty)) = cleaned.split_once('.')
                && !pkg.is_empty()
                && !ty.is_empty()
                && !ty.contains('.')
            {
                if let Some(target_dir) = self.go_import_dirs.get(&(sf, pkg.to_owned())) {
                    return Some(ResolvedRecvType::Local {
                        type_name: ty.to_owned(),
                        go_dir: Some(target_dir.clone()),
                        origin_file: None,
                    });
                }
                return Some(ResolvedRecvType::External);
            }
            let short = clean_type_name(cleaned);
            if short.is_empty() {
                return None;
            }
            return Some(ResolvedRecvType::Local {
                type_name: short.to_owned(),
                go_dir: Some(sf_dir.clone()),
                origin_file: eval_file,
            });
        }
        let short = clean_type_name(cleaned);
        (!short.is_empty()).then(|| ResolvedRecvType::Local {
            type_name: short.to_owned(),
            go_dir: None,
            origin_file: eval_file,
        })
    }

    fn resolve_fn_return_type(
        &self,
        graph: &WorkGraph,
        fn_idx: NodeIdx,
    ) -> Option<ResolvedRecvType> {
        let NodeData::Function(fp) = graph.data(fn_idx) else {
            return None;
        };
        let rt = fp.return_type.as_deref()?;
        let callee_file = graph.owner_file(fn_idx);
        let is_go_fn = callee_file.is_some_and(|f| self.go_file_dir.contains_key(&f));
        let primary = extract_primary_return_type(rt, is_go_fn)?;
        self.classify_type_name(primary, callee_file)
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_receiver_expr_type(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        raw_expr: &str,
        owner_ty_opt: Option<NodeIdx>,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
        depth: u8,
    ) -> Option<ResolvedRecvType> {
        if depth > 5 {
            return None;
        }
        let mut expr = raw_expr.trim();
        while let Some(inner) = strip_balanced_outer_parens(expr) {
            expr = inner.trim();
        }
        expr = expr.trim_start_matches(['*', '&']).trim();
        while let Some(inner) = strip_balanced_outer_parens(expr) {
            expr = inner.trim();
        }
        if expr.is_empty() {
            return None;
        }
        let is_go_src = src_file.is_some_and(|sf| self.go_file_dir.contains_key(&sf));
        let direct_key = expr
            .strip_prefix("this.")
            .or_else(|| expr.strip_prefix("self."))
            .unwrap_or(expr)
            .trim();

        if let Some(bound) =
            self.lookup_var_binding(graph, source, owner_ty_opt, src_file, direct_key)
        {
            if bound.ends_with(')') && bound != expr {
                return self.resolve_receiver_expr_type(
                    graph,
                    source,
                    bound,
                    owner_ty_opt,
                    src_file,
                    src_proj,
                    src_family,
                    depth + 1,
                );
            }
            if let Some(base) = strip_trailing_index(bound)
                && base != expr
            {
                let base_res = self.resolve_receiver_expr_type(
                    graph,
                    source,
                    base,
                    owner_ty_opt,
                    src_file,
                    src_proj,
                    src_family,
                    depth + 1,
                )?;
                return Some(self.resolve_indexed_element_type(
                    graph, source, base_res, src_file, src_proj, src_family,
                ));
            }
            if bound.contains('.') && bound != expr {
                let first_seg = bound.split('.').next().unwrap_or("");
                let is_go_pkg_qual = is_go_src
                    && src_file.is_some_and(|sf| {
                        self.go_import_dirs.contains_key(&(sf, first_seg.to_owned()))
                            || self.go_external_imports.contains(&(sf, first_seg.to_owned()))
                    });
                if !is_go_pkg_qual
                    && (first_seg == "this"
                        || first_seg == "self"
                        || self
                            .lookup_var_binding(graph, source, owner_ty_opt, src_file, first_seg)
                            .is_some())
                {
                    return self.resolve_receiver_expr_type(
                        graph,
                        source,
                        bound,
                        owner_ty_opt,
                        src_file,
                        src_proj,
                        src_family,
                        depth + 1,
                    );
                }
            }
            return self.classify_type_name(bound, src_file);
        }

        let segments = split_receiver_chain(expr);
        if segments.is_empty() {
            return None;
        }
        if segments.len() == 1 {
            let seg = segments[0];
            if seg == "this" || seg == "self" {
                let ot = owner_ty_opt?;
                let owner_file = graph.owner_file(ot);
                let owner_dir = owner_file
                    .and_then(|f| self.go_file_dir.get(&f))
                    .cloned();
                return Some(ResolvedRecvType::Local {
                    type_name: graph.node(ot).name.clone(),
                    go_dir: owner_dir,
                    origin_file: owner_file,
                });
            }
            if let Some(base) = strip_trailing_index(seg)
                && base != expr
            {
                let base_res = self.resolve_receiver_expr_type(
                    graph,
                    source,
                    base,
                    owner_ty_opt,
                    src_file,
                    src_proj,
                    src_family,
                    depth + 1,
                )?;
                return Some(self.resolve_indexed_element_type(
                    graph, source, base_res, src_file, src_proj, src_family,
                ));
            }
            if seg.ends_with(')')
                && let Some((callee_raw, _)) = seg.split_once('(')
            {
                let callee = callee_raw.trim();
                if !callee.is_empty() {
                    let call_key = format!("{callee}()");
                    if let Some(bound) =
                        self.lookup_var_binding(graph, source, owner_ty_opt, src_file, &call_key)
                    {
                        return self.classify_type_name(bound, src_file);
                    }
                    if let Some(cands) = self.fns_by_name.get(callee) {
                        let is_callable = |c: NodeIdx| match self.fn_owner_type.get(&c) {
                            None => true,
                            Some(&ty) => Some(ty) == owner_ty_opt || is_static_fn(graph, c),
                        };
                        if let Some(fn_idx) = self.pick_best_filtered(
                            graph,
                            source,
                            cands,
                            src_file,
                            src_proj,
                            src_family,
                            false,
                            is_callable,
                        ) {
                            return self.resolve_fn_return_type(graph, fn_idx);
                        }
                    }
                }
            } else if is_go_src
                && src_file.is_some_and(|sf| self.go_external_imports.contains(&(sf, seg.to_owned())))
            {
                return Some(ResolvedRecvType::External);
            }
            return None;
        }

        // Multi-segment chain: `seg0.seg1.seg2...`
        let seg0 = segments[0];
        let mut start_idx = 1usize;
        let mut cur = if is_go_src
            && src_file.is_some_and(|sf| self.go_external_imports.contains(&(sf, seg0.to_owned())))
        {
            return Some(ResolvedRecvType::External);
        } else if is_go_src
            && let Some(target_dir) =
                src_file.and_then(|sf| self.go_import_dirs.get(&(sf, seg0.to_owned())).cloned())
        {
            start_idx = 2;
            let seg1 = strip_trailing_index(segments[1]).unwrap_or(segments[1]);
            if seg1.ends_with(')')
                && let Some((fn_name_raw, _)) = seg1.split_once('(')
            {
                let fn_name = fn_name_raw.trim();
                let cands = self.fns_by_name.get(fn_name)?;
                let fn_idx = self.pick_best_filtered(
                    graph,
                    source,
                    cands,
                    src_file,
                    src_proj,
                    src_family,
                    false,
                    |c| {
                        !self.fn_owner_type.contains_key(&c)
                            && graph
                                .owner_file(c)
                                .and_then(|f| self.go_file_dir.get(&f))
                                .map(String::as_str)
                                == Some(target_dir.as_str())
                    },
                )?;
                self.resolve_fn_return_type(graph, fn_idx)?
            } else {
                // Package-level variable or type in `target_dir`
                let mut pkg_var_ty = None;
                if let Some(pkg_files) = self.go_files_by_dir.get(&target_dir) {
                    for &pf in pkg_files {
                        if let Some(bt) = self.var_types.get(&(pf, seg1.to_owned())) {
                            pkg_var_ty = self.classify_type_name(bt, Some(pf));
                            break;
                        }
                    }
                }
                if let Some(res) = pkg_var_ty {
                    res
                } else if self.types_by_name.contains_key(seg1) {
                    ResolvedRecvType::Local {
                        type_name: seg1.to_owned(),
                        go_dir: Some(target_dir),
                        origin_file: None,
                    }
                } else {
                    return None;
                }
            }
        } else if seg0 == "this" || seg0 == "self" {
            let ot = owner_ty_opt?;
            let owner_file = graph.owner_file(ot);
            let owner_dir = owner_file
                .and_then(|f| self.go_file_dir.get(&f))
                .cloned();
            ResolvedRecvType::Local {
                type_name: graph.node(ot).name.clone(),
                go_dir: owner_dir,
                origin_file: owner_file,
            }
        } else if let Some(res) = self.resolve_receiver_expr_type(
            graph,
            source,
            seg0,
            owner_ty_opt,
            src_file,
            src_proj,
            src_family,
            depth + 1,
        ) {
            res
        } else {
            let clean0 = clean_type_name(seg0);
            if !clean0.is_empty()
                && let Some(tcands) = self.types_by_name.get(clean0)
            {
                let ty_file = self
                    .pick_best(graph, source, tcands, src_file, src_proj, src_family, true)
                    .and_then(|ti| graph.owner_file(ti));
                ResolvedRecvType::Local {
                    type_name: clean0.to_owned(),
                    go_dir: None,
                    origin_file: ty_file,
                }
            } else {
                return None;
            }
        };

        for &raw_seg in &segments[start_idx..] {
            let (cur_ty, cur_dir, cur_origin_file) = match cur {
                ResolvedRecvType::External => return Some(ResolvedRecvType::External),
                ResolvedRecvType::Local {
                    type_name,
                    go_dir,
                    origin_file,
                } => (type_name, go_dir, origin_file),
            };
            let (seg, had_index) = match strip_trailing_index(raw_seg) {
                Some(base) => (base, true),
                None => (raw_seg, false),
            };
            if seg.ends_with(')')
                && let Some((meth_raw, _)) = seg.split_once('(')
            {
                let meth = meth_raw.trim();
                if meth.is_empty() {
                    return None;
                }
                if let Some(fn_idx) = self.lookup_method_with_hierarchy_scoped(
                    graph,
                    source,
                    &cur_ty,
                    cur_dir.as_deref(),
                    cur_origin_file,
                    meth,
                    false,
                    src_file,
                    src_proj,
                    src_family,
                ) {
                    cur = self.resolve_fn_return_type(graph, fn_idx)?;
                    if had_index {
                        cur = self.resolve_indexed_element_type(
                            graph, source, cur, src_file, src_proj, src_family,
                        );
                    }
                } else if is_go_src {
                    return Some(ResolvedRecvType::External);
                } else {
                    return None;
                }
            } else {
                let tcands = self.types_by_name.get(&cur_ty)?;
                let ty_idx = if let Some(ref d) = cur_dir {
                    self.pick_best_filtered(
                        graph,
                        source,
                        tcands,
                        src_file,
                        src_proj,
                        src_family,
                        true,
                        |t| {
                            graph
                                .owner_file(t)
                                .and_then(|f| self.go_file_dir.get(&f))
                                .map(String::as_str)
                                == Some(d.as_str())
                        },
                    )
                    .or_else(|| {
                        self.pick_best(graph, source, tcands, src_file, src_proj, src_family, true)
                    })?
                } else {
                    self.pick_best(graph, source, tcands, src_file, src_proj, src_family, true)?
                };
                let field_raw = self
                    .var_types
                    .get(&(ty_idx, seg.to_owned()))
                    .map(String::as_str)
                    .or_else(|| {
                        self.partial_var_types
                            .get(&(cur_ty.clone(), seg.to_owned()))
                            .map(String::as_str)
                    })
                    .or_else(|| self.lookup_inherited_var_type(graph, ty_idx, seg))?;
                let field_owner_file = graph.owner_file(ty_idx);
                cur = self.classify_type_name(field_raw, field_owner_file)?;
                if had_index {
                    cur = self.resolve_indexed_element_type(
                        graph, source, cur, src_file, src_proj, src_family,
                    );
                }
            }
        }

        Some(cur)
    }

    fn resolve_indexed_element_type(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        base_res: ResolvedRecvType,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> ResolvedRecvType {
        let ResolvedRecvType::Local {
            ref type_name,
            ref go_dir,
            ..
        } = base_res
        else {
            return base_res;
        };
        if let Some(tcands) = self.types_by_name.get(type_name) {
            let ty_idx = if let Some(d) = go_dir.as_deref() {
                self.pick_best_filtered(
                    graph,
                    source,
                    tcands,
                    src_file,
                    src_proj,
                    src_family,
                    true,
                    |t| {
                        graph
                            .owner_file(t)
                            .and_then(|f| self.go_file_dir.get(&f))
                            .map(String::as_str)
                            == Some(d)
                    },
                )
                .or_else(|| {
                    self.pick_best(graph, source, tcands, src_file, src_proj, src_family, true)
                })
            } else {
                self.pick_best(graph, source, tcands, src_file, src_proj, src_family, true)
            };
            if let Some(ti) = ty_idx
                && let Some(elem_raw) = self.var_types.get(&(ti, "[]".to_owned()))
                && let Some(elem_res) = self.classify_type_name(elem_raw, graph.owner_file(ti))
            {
                return elem_res;
            }
        }
        base_res
    }

    fn lookup_inherited_var_type(
        &self,
        graph: &WorkGraph,
        start_ty: NodeIdx,
        field: &str,
    ) -> Option<&str> {
        let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut frontier: Vec<NodeIdx> = vec![start_ty];
        visited.insert(start_ty);
        for _ in 0..8 {
            let mut next = Vec::new();
            for ty in frontier {
                for e in graph.out_edges(ty) {
                    if matches!(
                        e.kind,
                        RelationshipKind::InheritsFrom | RelationshipKind::Implements
                    ) && graph.node(e.to).kind() == NodeKind::Type
                        && visited.insert(e.to)
                    {
                        if let Some(t) = self.var_types.get(&(e.to, field.to_owned())) {
                            return Some(t.as_str());
                        }
                        if let Some(t) = self
                            .partial_var_types
                            .get(&(graph.node(e.to).name.clone(), field.to_owned()))
                        {
                            return Some(t.as_str());
                        }
                        next.push(e.to);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        None
    }

    fn owner_type_of(&self, idx: NodeIdx) -> Option<NodeIdx> {
        self.fn_owner_type
            .get(&idx)
            .copied()
            .or_else(|| self.type_owner_type.get(&idx).copied())
    }

    fn type_inherits_from(&self, derived_name: &str, ancestor_name: &str) -> bool {
        if derived_name == ancestor_name {
            return true;
        }
        let mut visited: FxHashSet<&str> = FxHashSet::default();
        visited.insert(derived_name);
        let mut frontier: Vec<&str> = vec![derived_name];
        for _ in 0..6 {
            let mut next = Vec::new();
            for ty in frontier {
                if let Some(bases) = self.type_bases.get(ty) {
                    for b in bases {
                        if b == ancestor_name {
                            return true;
                        }
                        if visited.insert(b.as_str()) {
                            next.push(b.as_str());
                        }
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        false
    }

    /// Enforces production-to-test isolation, `Private` / `Protected` / `Internal` visibility,
    /// and `InternalsVisibleTo` friend-project grants.
    #[allow(clippy::too_many_arguments)]
    fn is_symbol_visible(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        cand: NodeIdx,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        cand_file: Option<NodeIdx>,
        cand_proj: Option<NodeIdx>,
    ) -> bool {
        let src_is_test = node_is_test(graph, source);
        let cand_is_test = node_is_test(graph, cand);
        if !src_is_test && cand_is_test {
            return false;
        }

        let Some(vis) = node_visibility(graph, cand) else {
            return true;
        };
        let same_file = src_file.is_some() && cand_file == src_file;
        let same_proj = same_file || (src_proj.is_some() && cand_proj == src_proj);

        match vis {
            Visibility::Public => true,
            Visibility::Unknown => {
                // Top-level unexported functions in module-scoped languages (JS/TS = 1, Python = 2)
                // must never leak across files unless the defining file is imported (including barrels).
                if let NodeData::Function(fp) = graph.data(cand)
                    && !fp.is_exported
                    && self.owner_type_of(cand).is_none()
                    && !same_file
                    && matches!(graph.runtime_family(cand), 1 | 2)
                {
                    let is_imported = src_file
                        .and_then(|sf| self.imported_files.get(&sf))
                        .is_some_and(|set| cand_file.is_some_and(|cf| set.contains(&cf)));
                    return is_imported;
                }
                true
            }
            Visibility::Private => {
                if let Some(cand_owner) = self.owner_type_of(cand) {
                    let src_owner = if graph.node(source).kind() == NodeKind::Type {
                        Some(source)
                    } else {
                        self.owner_type_of(source)
                    };
                    if let Some(so) = src_owner
                        && same_or_partial_type(graph, so, cand_owner)
                    {
                        return true;
                    }
                    if graph.node(source).kind() == NodeKind::Type
                        && let Some(outer) = self.owner_type_of(source)
                        && same_or_partial_type(graph, outer, cand_owner)
                    {
                        return true;
                    }
                    return same_file && src_owner.is_none();
                }
                same_file
            }
            Visibility::Protected => {
                if let Some(cand_owner) = self.owner_type_of(cand) {
                    let src_owner = if graph.node(source).kind() == NodeKind::Type {
                        Some(source)
                    } else {
                        self.owner_type_of(source)
                    };
                    if graph.node(source).kind() == NodeKind::Type
                        && let Some(outer) = self.owner_type_of(source)
                        && (same_or_partial_type(graph, outer, cand_owner)
                            || self.type_inherits_from(
                                &graph.node(outer).name,
                                &graph.node(cand_owner).name,
                            ))
                    {
                        return true;
                    }
                    if let Some(so) = src_owner {
                        if same_or_partial_type(graph, so, cand_owner) {
                            return true;
                        }
                        return self.type_inherits_from(
                            &graph.node(so).name,
                            &graph.node(cand_owner).name,
                        );
                    }
                    return same_file;
                }
                same_proj
            }
            Visibility::Internal => {
                if let (Some(sf), Some(cf)) = (src_file, cand_file)
                    && let (Some(sdir), Some(cdir)) =
                        (self.go_file_dir.get(&sf), self.go_file_dir.get(&cf))
                {
                    return sdir == cdir;
                }
                if same_proj || src_is_test {
                    return true;
                }
                if let (Some(cp), Some(sp)) = (cand_proj, src_proj)
                    && self
                        .friend_projects
                        .get(&cp)
                        .is_some_and(|friends| friends.contains(&sp))
                {
                    return true;
                }
                false
            }
        }
    }

    /// Ranks candidates deterministically while strictly enforcing `runtime_family` isolation,
    /// declared Layer 2 project dependency reachability, and symbol visibility rules.
    ///
    /// Score tiers:
    /// - `4`: same source file
    /// - `3`: explicitly imported file (`DependsOn`)
    /// - `2`: same project
    /// - `1`: direct Layer 2 project dependency (`direct_proj_deps`)
    /// - `0`: transitive dependency or unowned workspace symbol
    #[inline]
    fn scoped_for(&self, candidates: &[NodeIdx]) -> Option<&ScopedCandidates> {
        if candidates.len() > HOT_CANDIDATE_THRESHOLD {
            self.hot_scoped
                .get(&(candidates.as_ptr() as usize, candidates.len()))
        } else {
            None
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pick_best(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        candidates: &[NodeIdx],
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
        allow_overloads: bool,
    ) -> Option<NodeIdx> {
        self.pick_best_filtered(
            graph,
            source,
            candidates,
            src_file,
            src_proj,
            src_family,
            allow_overloads,
            |_| true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn pick_best_filtered(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        candidates: &[NodeIdx],
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
        allow_overloads: bool,
        extra_filter: impl Fn(NodeIdx) -> bool,
    ) -> Option<NodeIdx> {
        if let Some(scoped) = self.scoped_for(candidates) {
            return self.pick_best_scoped(
                graph,
                source,
                candidates,
                scoped,
                src_file,
                src_proj,
                src_family,
                allow_overloads,
                extra_filter,
            );
        }

        let imported = src_file.and_then(|f| self.imported_files.get(&f));
        let direct_deps = src_proj.and_then(|p| self.direct_proj_deps.get(&p));
        let src_go_dir = src_file.and_then(|f| self.go_file_dir.get(&f).map(String::as_str));

        let mut best_score: Option<u8> = None;
        let mut best_idx: Option<NodeIdx> = None;
        let mut top_tier_count = 0usize;
        let mut top_tier_same_owner = true;
        let mut top_tier_owner: Option<Option<NodeIdx>> = None;

        for &cand in candidates {
            if !graph.is_alive(cand) || !extra_filter(cand) {
                continue;
            }
            let cfam = graph.runtime_family(cand);
            if src_family != 0 && cfam != 0 && src_family != cfam {
                continue;
            }
            let cand_proj = graph.owner_project(cand);
            let cand_file = graph.owner_file(cand);
            let explicitly_imported_file = imported
                .zip(cand_file)
                .is_some_and(|(imp_set, cf)| imp_set.contains(&cf));
            let explicitly_imported_ns =
                !explicitly_imported_file && self.matches_imported_namespace(graph, src_file, cand);
            if !self.allows_cross_project(
                graph,
                src_proj,
                cand_proj,
                explicitly_imported_file,
                explicitly_imported_ns,
            ) {
                continue;
            }
            if !self.is_symbol_visible(graph, source, cand, src_file, src_proj, cand_file, cand_proj) {
                continue;
            }

            let score = if src_file.is_some() && cand_file == src_file {
                5
            } else if let (Some(sdir), Some(cf)) = (src_go_dir, cand_file)
                && is_non_test_go_file(graph, cf)
                && self.go_file_dir.get(&cf).map(String::as_str) == Some(sdir)
            {
                4
            } else if let (Some(imp_set), Some(cf)) = (imported, cand_file)
                && imp_set.contains(&cf)
            {
                3
            } else if src_proj.is_some() && cand_proj == src_proj {
                2
            } else if let (Some(deps), Some(cp)) = (direct_deps, cand_proj)
                && deps.contains(&cp)
            {
                1
            } else {
                0
            };

            let owner_ty = self.fn_owner_type.get(&cand).copied();
            match best_score {
                None => {
                    best_score = Some(score);
                    best_idx = Some(cand);
                    top_tier_count = 1;
                    top_tier_owner = Some(owner_ty);
                    top_tier_same_owner = true;
                }
                Some(bs) if score > bs => {
                    best_score = Some(score);
                    best_idx = Some(cand);
                    top_tier_count = 1;
                    top_tier_owner = Some(owner_ty);
                    top_tier_same_owner = true;
                }
                Some(bs) if score == bs => {
                    top_tier_count += 1;
                    if top_tier_owner != Some(owner_ty) {
                        top_tier_same_owner = false;
                    }
                    if best_idx.is_none_or(|cur| graph.node(cand).id < graph.node(cur).id) {
                        best_idx = Some(cand);
                    }
                }
                _ => {}
            }
        }

        match (best_score, best_idx) {
            (Some(score), Some(idx)) if score >= 3 => Some(idx),
            (Some(_), Some(idx)) if top_tier_count == 1 => Some(idx),
            (Some(_), Some(idx)) if allow_overloads => Some(idx),
            // Multiple overloads of the same method on the exact same owning type in same project or direct dep.
            (Some(score), Some(idx))
                if (score == 1 || score == 2)
                    && top_tier_same_owner
                    && top_tier_owner.flatten().is_some() =>
            {
                Some(idx)
            }
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pick_best_scoped(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        candidates: &[NodeIdx],
        scoped: &ScopedCandidates,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
        allow_overloads: bool,
        extra_filter: impl Fn(NodeIdx) -> bool,
    ) -> Option<NodeIdx> {
        let imported = src_file.and_then(|f| self.imported_files.get(&f));
        let is_eligible = |cand: NodeIdx| -> bool {
            if !graph.is_alive(cand) || !extra_filter(cand) {
                return false;
            }
            let cfam = graph.runtime_family(cand);
            if src_family != 0 && cfam != 0 && src_family != cfam {
                return false;
            }
            let cand_proj = graph.owner_project(cand);
            let cand_file = graph.owner_file(cand);
            let explicitly_imported_file = imported
                .zip(cand_file)
                .is_some_and(|(imp_set, cf)| imp_set.contains(&cf));
            let explicitly_imported_ns =
                !explicitly_imported_file && self.matches_imported_namespace(graph, src_file, cand);
            if !self.allows_cross_project(
                graph,
                src_proj,
                cand_proj,
                explicitly_imported_file,
                explicitly_imported_ns,
            ) {
                return false;
            }
            self.is_symbol_visible(graph, source, cand, src_file, src_proj, cand_file, cand_proj)
        };

        // Tier 5: same source file (`by_file` is pre-sorted by canonical `node.id` ascending).
        if let Some(sf) = src_file
            && let Some(cands) = scoped.by_file.get(&sf)
        {
            for &cand in cands {
                if is_eligible(cand) {
                    return Some(cand);
                }
            }
        }

        // Tier 4: same Go package directory (sibling non-test `.go` files share one package scope).
        if let Some(sdir) = src_file.and_then(|f| self.go_file_dir.get(&f))
            && let Some(pkg_files) = self.go_files_by_dir.get(sdir)
        {
            let mut best: Option<NodeIdx> = None;
            for &pkg_f in pkg_files {
                if Some(pkg_f) == src_file {
                    continue;
                }
                if let Some(cands) = scoped.by_file.get(&pkg_f) {
                    for &cand in cands {
                        if is_eligible(cand) {
                            if best.is_none_or(|cur| graph.node(cand).id < graph.node(cur).id) {
                                best = Some(cand);
                            }
                            break;
                        }
                    }
                }
            }
            if best.is_some() {
                return best;
            }
        }

        // Tier 3: explicitly imported file (`by_file` buckets are pre-sorted by `node.id`).
        if let Some(imp_set) = src_file.and_then(|f| self.imported_files.get(&f)) {
            let mut best: Option<NodeIdx> = None;
            for &imp_f in imp_set {
                if Some(imp_f) == src_file {
                    continue;
                }
                if let Some(cands) = scoped.by_file.get(&imp_f) {
                    for &cand in cands {
                        if is_eligible(cand) {
                            if best.is_none_or(|cur| graph.node(cand).id < graph.node(cur).id) {
                                best = Some(cand);
                            }
                            break;
                        }
                    }
                }
            }
            if best.is_some() {
                return best;
            }
        }

        // Tier 2: same project — unambiguous single hit, overload-allowed, or same owning type.
        // `by_proj` buckets are pre-sorted by canonical `node.id` ascending.
        if let Some(sp) = src_proj
            && let Some(cands) = scoped.by_proj.get(&sp)
        {
            let mut best: Option<NodeIdx> = None;
            let mut count = 0usize;
            let mut same_owner = true;
            let mut owner_ty: Option<Option<NodeIdx>> = None;
            for &cand in cands {
                if !is_eligible(cand) {
                    continue;
                }
                if allow_overloads {
                    return Some(cand);
                }
                let ot = self.fn_owner_type.get(&cand).copied();
                if count == 0 {
                    owner_ty = Some(ot);
                    best = Some(cand);
                } else if owner_ty != Some(ot) {
                    same_owner = false;
                }
                count += 1;
                if count >= 2 && (!same_owner || owner_ty.flatten().is_none()) {
                    return None;
                }
            }
            if let Some(idx) = best {
                if count == 1 || (same_owner && owner_ty.flatten().is_some()) {
                    return Some(idx);
                }
                return None;
            }
        }

        // Tier 1: direct Layer 2 project dependencies.
        // Each `by_proj` bucket is pre-sorted by canonical `node.id` ascending.
        if let Some(deps) = src_proj.and_then(|p| self.direct_proj_deps.get(&p)) {
            let mut best: Option<NodeIdx> = None;
            let mut count = 0usize;
            let mut same_owner = true;
            let mut owner_ty: Option<Option<NodeIdx>> = None;
            for &dep_p in deps {
                if Some(dep_p) == src_proj {
                    continue;
                }
                if let Some(cands) = scoped.by_proj.get(&dep_p) {
                    for &cand in cands {
                        if !is_eligible(cand) {
                            continue;
                        }
                        if best.is_none_or(|cur| graph.node(cand).id < graph.node(cur).id) {
                            best = Some(cand);
                        }
                        if allow_overloads {
                            break;
                        }
                        let ot = self.fn_owner_type.get(&cand).copied();
                        if count == 0 {
                            owner_ty = Some(ot);
                        } else if owner_ty != Some(ot) {
                            same_owner = false;
                        }
                        count += 1;
                        if count >= 2 && (!same_owner || owner_ty.flatten().is_none()) {
                            return None;
                        }
                    }
                }
            }
            if let Some(idx) = best {
                if count == 1
                    || allow_overloads
                    || (same_owner && owner_ty.flatten().is_some())
                {
                    return Some(idx);
                }
                return None;
            }
        }

        // Tier 0: transitive dependency or unowned workspace symbol.
        // Tiers 4/3/2/1 had 0 eligible candidates, so any eligible candidate here is Tier 0.
        // When `src_proj` is bound by strict project reachability (or a manifest-backed
        // ecosystem with no namespace imports on `src_file`), probe `scoped.by_proj` only
        // for `reachable_projects[sp]` plus `scoped.unowned` instead of scanning every
        // unreachable candidate across the entire workspace.
        let use_reachable_buckets = if let Some(sp) = src_proj
            && let Some(eco) = project_ecosystem(graph, sp)
        {
            let eco_low = eco.to_ascii_lowercase();
            let is_strict = self.strict_ecosystems.contains(&eco_low);
            let is_open_dir = matches!(
                eco_low.as_str(),
                "directory" | "workspace" | "unknown" | "generic"
            );
            let has_ns_imports = src_file
                .and_then(|sf| self.imported_namespaces.get(&sf))
                .is_some_and(|s| !s.is_empty());
            is_strict || (!is_open_dir && !has_ns_imports)
        } else {
            false
        };

        if use_reachable_buckets && let Some(sp) = src_proj {
            let direct_deps = self.direct_proj_deps.get(&sp);
            let mut best: Option<NodeIdx> = None;
            let mut count = 0usize;
            if let Some(reach) = self.reachable_projects.get(&sp) {
                for &rp in reach {
                    if rp == sp || direct_deps.is_some_and(|d| d.contains(&rp)) {
                        continue;
                    }
                    if let Some(cands) = scoped.by_proj.get(&rp) {
                        for &cand in cands {
                            if !is_eligible(cand) {
                                continue;
                            }
                            count += 1;
                            if best.is_none_or(|cur| graph.node(cand).id < graph.node(cur).id) {
                                best = Some(cand);
                            }
                            if allow_overloads {
                                break;
                            } else if count >= 2 {
                                return None;
                            }
                        }
                    }
                }
            }
            for &cand in &scoped.unowned {
                if !is_eligible(cand) {
                    continue;
                }
                count += 1;
                if best.is_none_or(|cur| graph.node(cand).id < graph.node(cur).id) {
                    best = Some(cand);
                }
                if allow_overloads {
                    break;
                } else if count >= 2 {
                    return None;
                }
            }
            return if count == 1 || (count > 0 && allow_overloads) {
                best
            } else {
                None
            };
        }

        let mut best: Option<NodeIdx> = None;
        let mut count = 0usize;
        for &cand in candidates {
            if !is_eligible(cand) {
                continue;
            }
            count += 1;
            if best.is_none_or(|cur| graph.node(cand).id < graph.node(cur).id) {
                best = Some(cand);
            }
            if allow_overloads {
                if scoped.is_sorted_by_node_id {
                    return best;
                }
            } else if count >= 2 {
                // Tier 0 with >= 2 eligible candidates and !allow_overloads always returns None.
                return None;
            }
        }
        if count == 1 || (count > 0 && allow_overloads) {
            best
        } else {
            None
        }
    }

    fn resolve_import_target(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        raw_spec: &str,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let trimmed_raw = raw_spec.trim();
        let is_angle_include = trimmed_raw.starts_with('<') && trimmed_raw.ends_with('>');
        let spec = trimmed_raw.trim_matches(|c| c == '"' || c == '\'' || c == '<' || c == '>');
        if spec.is_empty() {
            return None;
        }
        let spec_slash = spec.replace('\\', "/");
        // Bare angle-bracket C/C++ includes (`#include <inttypes.h>`, `<windows.h>`,
        // `<dlfcn.h>`, `<vector>`) refer to toolchain/OS headers rather than arbitrary
        // identically named files in sibling monorepo subprojects. Namespaced angle
        // includes with `/` (e.g. `#include <llvm/IR/Module.h>`, `#include <gst/gst.h>`)
        // still resolve normally via path suffix matching below.
        if is_angle_include && !spec_slash.contains('/') {
            return src_proj.and_then(|proj| self.resolve_external_package(proj, &spec_slash));
        }
        let src_path = src_file.and_then(|f| graph.node(f).path.as_deref()).unwrap_or("");

        // 1. Relative file imports (`./foo`, `../bar/baz`) resolved against importer's directory.
        //    Relative paths explicitly name a file on disk, so they must resolve across sibling
        //    project boundaries (e.g. monorepo workers sharing relative helper files).
        let pick_relative_file = |cands: &[NodeIdx]| -> Option<NodeIdx> {
            cands
                .iter()
                .copied()
                .filter(|&c| {
                    graph.is_alive(c) && {
                        let cf = graph.runtime_family(c);
                        src_family == 0 || cf == 0 || cf == src_family
                    }
                })
                .min_by_key(|&c| {
                    (
                        graph.node(c).path.as_deref().unwrap_or(""),
                        graph.node(c).id.as_str(),
                    )
                })
                .or_else(|| {
                    cands.iter().copied().filter(|&c| graph.is_alive(c)).min_by_key(|&c| {
                        (
                            graph.node(c).path.as_deref().unwrap_or(""),
                            graph.node(c).id.as_str(),
                        )
                    })
                })
        };
        let is_js_ts = src_file.is_some_and(|f| is_js_ts_file(graph, f));
        let is_relative_spec = spec_slash.starts_with("./")
            || spec_slash.starts_with("../")
            || spec_slash == "."
            || spec_slash == "..";
        if is_relative_spec
            && let Some(rel_path) = resolve_relative_import_path(src_path, &spec_slash)
        {
            let low = rel_path.to_ascii_lowercase();
            if let Some(&hit) = self.files_by_path.get(&low) {
                return Some(hit);
            }
            // TypeScript ESM (`moduleResolution: "nodenext" | "bundler"`) uses `.js`/`.jsx`/
            // `.mjs`/`.cjs` extensions to import `.ts`/`.tsx`/`.mts`/`.cts` source files.
            if is_js_ts
                && let Some((base, exts)) = ce_semantics::js::profiles::ts_source_extensions_for_js_spec(&low)
            {
                for ext in exts {
                    let cand_path = format!("{base}{ext}");
                    if let Some(&hit) = self.files_by_path.get(&cand_path) {
                        return Some(hit);
                    }
                }
            }
            if let Some(cands) = self.files_by_stem.get(&low)
                && let Some(hit) = pick_relative_file(cands)
            {
                return Some(hit);
            }
            let dir_key = low.trim_end_matches('/');
            if let Some(cands) = self.files_by_dir_index.get(dir_key)
                && let Some(hit) = pick_relative_file(cands)
            {
                return Some(hit);
            }
            // A JS/TS relative path explicitly names a file/folder on disk; if it is missing
            // (e.g. a non-code asset or generated file), never fall through to fuzzy tail matching.
            if is_js_ts {
                return None;
            }
        } else if is_relative_spec && is_js_ts {
            return None;
        }

        // 2. Exact path or C/C++/PHP `#include "sub/header.h"` suffix match.
        let clean = spec_slash.trim_start_matches("./").trim_start_matches('/');
        let clean_low = clean.to_ascii_lowercase();
        if let Some(&hit) = self.files_by_path.get(&clean_low) {
            return Some(hit);
        }
        let match_path_suffix = |target_low: &str| -> Option<NodeIdx> {
            let fname = target_low.rsplit('/').next()?;
            if !fname.contains('.') {
                return None;
            }
            let cands = self.files_by_filename.get(fname)?;
            let suffix = format!("/{target_low}");
            let mut best: Option<(usize, NodeIdx)> = None;
            for &cand in cands {
                let cpath = graph
                    .node(cand)
                    .path
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if cpath == target_low || cpath.ends_with(&suffix) {
                    let prefix_score = common_path_prefix_len(src_path, &cpath);
                    if best.is_none_or(|(bs, bi)| {
                        prefix_score > bs
                            || (prefix_score == bs
                                && (graph.node(cand).path.as_deref().unwrap_or(""), graph.node(cand).id.as_str())
                                    < (graph.node(bi).path.as_deref().unwrap_or(""), graph.node(bi).id.as_str()))
                    }) {
                        best = Some((prefix_score, cand));
                    }
                }
            }
            best.map(|(_, hit)| hit)
        };
        if let Some(hit) = match_path_suffix(&clean_low) {
            return Some(hit);
        }
        // Non-relative TypeScript ESM / `baseUrl` specifiers with `.js` suffix (e.g. `vs/base/common/lifecycle.js`).
        if is_js_ts
            && let Some((base, exts)) = ce_semantics::js::profiles::ts_source_extensions_for_js_spec(&clean_low)
        {
            for ext in exts {
                let cand_low = format!("{base}{ext}");
                if let Some(&hit) = self.files_by_path.get(&cand_low) {
                    return Some(hit);
                }
                if clean_low.contains('/')
                    && let Some(hit) = match_path_suffix(&cand_low)
                {
                    return Some(hit);
                }
            }
        }

        // 3. External package & ancestor-hoisted dependency resolution (`File -[:DEPENDS_ON]-> Package | Project`)
        // BEFORE fuzzy stem/tail fallback so `use serde_json::json;` resolves to external `serde_json`
        // rather than colliding with an unrelated crate's `json.rs`, and nested sub-projects importing
        // hoisted parent dependencies inherit only the packages/projects their source files import.
        if let Some(proj) = src_proj {
            if let Some(hit) = self.resolve_external_package(proj, clean) {
                return Some(hit);
            }
            if let Some((_, hit)) = self.resolve_ancestor_dependency(proj, clean) {
                return Some(hit);
            }
        }

        // 3b. Multi-segment backslash namespace imports (e.g. PHP PSR-4 `use Illuminate\Database\Eloquent\Model;`)
        // map deterministically to workspace file path stems (`.../illuminate/database/eloquent/model.php`),
        // including undeclared cross-package imports across sibling monorepo manifests.
        if trimmed_raw.contains('\\') && clean_low.contains('/') {
            let tail = clean.rsplit('/').next().unwrap_or(clean);
            if !tail.is_empty()
                && let Some(cands) = self.files_by_stem.get(tail)
                    .or_else(|| self.files_by_stem.get(&clean_low))
            {
                let suffix_slash = format!("/{clean_low}");
                let src_is_test = node_is_test(graph, source);
                let src_path_low = src_path.replace('\\', "/").to_ascii_lowercase();
                let reach = src_proj.and_then(|sp| self.reachable_projects.get(&sp));
                let mut best: Option<((u8, usize), NodeIdx)> = None;
                let mut match_count = 0usize;
                for &cand in cands {
                    if !graph.is_alive(cand) || (!src_is_test && node_is_test(graph, cand)) {
                        continue;
                    }
                    let cf = graph.runtime_family(cand);
                    if src_family != 0 && cf != 0 && cf != src_family {
                        continue;
                    }
                    let cpath = graph
                        .node(cand)
                        .path
                        .as_deref()
                        .unwrap_or("")
                        .replace('\\', "/")
                        .to_ascii_lowercase();
                    let cstem = cpath.rsplit_once('.').map(|(s, _)| s).unwrap_or(&cpath);
                    if cstem == clean_low || cstem.ends_with(&suffix_slash) {
                        match_count += 1;
                        let cand_proj = graph.owner_project(cand);
                        let proj_tier = if src_proj.is_some() && cand_proj == src_proj {
                            2u8
                        } else if reach
                            .zip(cand_proj)
                            .is_some_and(|(r, cp)| r.contains(&cp))
                        {
                            1u8
                        } else {
                            0u8
                        };
                        let prefix_len = common_path_prefix_len(&src_path_low, &cpath);
                        let key = (proj_tier, prefix_len);
                        if best.is_none_or(|(bk, bi)| {
                            key > bk
                                || (key == bk
                                    && (
                                        graph.node(cand).path.as_deref().unwrap_or(""),
                                        graph.node(cand).id.as_str(),
                                    ) < (
                                        graph.node(bi).path.as_deref().unwrap_or(""),
                                        graph.node(bi).id.as_str(),
                                    ))
                        }) {
                            best = Some((key, cand));
                        }
                    }
                }
                if let Some(((proj_tier, prefix_len), hit)) = best
                    && (proj_tier > 0 || prefix_len > 0 || match_count == 1)
                {
                    return Some(hit);
                }
            }
        }

        // Go non-relative imports are either local module packages (resolved in Pass 1 via
        // `go_module_roots`), external `go.mod` modules (resolved above), or Go stdlib — never
        // fuzzy-match Go stdlib names like `"context"` or `"sync"` to unrelated local files.
        if src_file.is_some_and(|f| is_go_file(graph, f)) && !self.go_module_roots.is_empty() {
            return None;
        }

        // JS/TS non-relative bare imports (`path`, `node:fs`, `inspector`, `vscode`, `react`)
        // are Node built-ins, ambient host modules, or npm packages (resolved in step 3 above)
        // — never fuzzy-match them to unrelated local files like `src/vs/base/common/path.ts`.
        // Subpath/alias imports (`vs/base/common/lifecycle`, `@/utils/foo`) resolve only by
        // full stem or strict path-suffix match, never unconstrained single-segment tail match.
        if is_js_ts {
            if ce_semantics::js::profiles::is_node_builtin_module(&clean_low)
                || !clean_low.contains('/')
            {
                return None;
            }
            let trimmed_js = clean_low.trim_start_matches("../");
            if let Some(cands) = self.files_by_stem.get(trimmed_js) {
                let filtered = filter_import_candidates(graph, cands, src_file, src_proj, None);
                if !filtered.is_empty()
                    && let Some(hit) = self.pick_best(graph, source, &filtered, src_file, src_proj, src_family, false)
                {
                    return Some(hit);
                }
            }
            if let Some(cands) = self.files_by_dir_index.get(trimmed_js) {
                let filtered = filter_import_candidates(graph, cands, src_file, src_proj, None);
                if !filtered.is_empty()
                    && let Some(hit) = self.pick_best(graph, source, &filtered, src_file, src_proj, src_family, false)
                {
                    return Some(hit);
                }
            }
            let alias_stripped = ce_semantics::js::profiles::strip_ts_alias_prefix(trimmed_js);
            let stem_suffix = ce_semantics::js::profiles::ts_source_extensions_for_js_spec(alias_stripped)
                .map(|(base, _)| base)
                .unwrap_or(alias_stripped)
                .trim_end_matches('/');
            if let Some(cands) = self.files_by_dir_index.get(stem_suffix) {
                let filtered = filter_import_candidates(graph, cands, src_file, src_proj, None);
                if !filtered.is_empty()
                    && let Some(hit) = self.pick_best(graph, source, &filtered, src_file, src_proj, src_family, false)
                {
                    return Some(hit);
                }
            }
            let tail = stem_suffix.rsplit('/').next().unwrap_or(stem_suffix);
            if !tail.is_empty()
                && let Some(cands) = self.files_by_stem.get(tail)
            {
                let suffix_slash = format!("/{stem_suffix}");
                let suffix_matched: Vec<NodeIdx> = cands
                    .iter()
                    .copied()
                    .filter(|&cand| {
                        let cpath = graph
                            .node(cand)
                            .path
                            .as_deref()
                            .unwrap_or("")
                            .replace('\\', "/")
                            .to_ascii_lowercase();
                        let cstem = cpath.rsplit_once('.').map(|(s, _)| s).unwrap_or(&cpath);
                        cstem == stem_suffix || cstem.ends_with(&suffix_slash)
                    })
                    .collect();
                if !suffix_matched.is_empty() {
                    let filtered = filter_import_candidates(graph, &suffix_matched, src_file, src_proj, None);
                    if !filtered.is_empty()
                        && let Some(hit) =
                            self.pick_best(graph, source, &filtered, src_file, src_proj, src_family, false)
                    {
                        return Some(hit);
                    }
                }
            }
            return None;
        }

        // 4. Stem / directory-index match for language module paths (`foo::bar`, `pkg.mod`).
        let trimmed = clean.trim_start_matches("../");
        let colon_root = if trimmed.contains("::") {
            let root = trimmed.split("::").next().unwrap_or("");
            let norm = root.to_ascii_lowercase().replace('-', "_");
            if matches!(
                norm.as_str(),
                "std" | "core" | "alloc" | "proc_macro" | "test"
            ) {
                return None;
            }
            (!norm.is_empty()).then_some(norm)
        } else {
            None
        };

        let pick_filtered = |cands: &[NodeIdx]| -> Option<NodeIdx> {
            let filtered = filter_import_candidates(
                graph,
                cands,
                src_file,
                src_proj,
                colon_root.as_deref(),
            );
            if filtered.is_empty() {
                return None;
            }
            self.pick_best(graph, source, &filtered, src_file, src_proj, src_family, false)
        };

        if let Some(cands) = self.files_by_stem.get(trimmed)
            && let Some(hit) = pick_filtered(cands)
        {
            return Some(hit);
        }
        if let Some(cands) = self.files_by_dir_index.get(&clean_low)
            && let Some(hit) = pick_filtered(cands)
        {
            return Some(hit);
        }
        let tail = trimmed.rsplit(['.', '/', ':']).next().unwrap_or(trimmed);
        if let Some(cands) = self.files_by_stem.get(tail)
            && let Some(hit) = pick_filtered(cands)
        {
            return Some(hit);
        }
        None
    }

    fn resolve_external_package(&self, proj: NodeIdx, spec: &str) -> Option<NodeIdx> {
        Self::lookup_scoped_dep(&self.project_packages, proj, spec)
    }

    fn resolve_project_dep_by_spec(&self, proj: NodeIdx, spec: &str) -> Option<NodeIdx> {
        Self::lookup_scoped_dep(&self.project_dep_by_pkg, proj, spec)
    }

    fn lookup_scoped_dep(
        map: &FxHashMap<(NodeIdx, String), NodeIdx>,
        proj: NodeIdx,
        spec: &str,
    ) -> Option<NodeIdx> {
        let low = spec.to_ascii_lowercase();
        if let Some(&hit) = map.get(&(proj, low.clone())) {
            return Some(hit);
        }
        // Scoped packages (`@scope/pkg/subpath` -> `@scope/pkg`).
        if low.starts_with('@') {
            let mut parts = low.split('/');
            if let (Some(scope), Some(name)) = (parts.next(), parts.next()) {
                let scoped = format!("{scope}/{name}");
                if let Some(&hit) = map.get(&(proj, scoped)) {
                    return Some(hit);
                }
            }
        }
        // Subpath module prefix walk (`k8s.io/apimachinery/pkg/labels` -> `k8s.io/apimachinery`).
        let mut prefix = low.as_str();
        while let Some((head, _)) = prefix.rsplit_once('/') {
            if head.is_empty() {
                break;
            }
            if let Some(&hit) = map.get(&(proj, head.to_owned())) {
                return Some(hit);
            }
            prefix = head;
        }
        // Root crate / module / package segment (`tree_sitter::Node` -> `tree_sitter`, `lodash/fp` -> `lodash`).
        let root = low
            .split("::")
            .next()
            .unwrap_or(&low)
            .split('/')
            .next()
            .unwrap_or(&low);
        if !root.is_empty()
            && let Some(&hit) = map.get(&(proj, root.to_owned()))
        {
            return Some(hit);
        }
        None
    }

    fn resolve_ancestor_dependency(
        &self,
        proj: NodeIdx,
        spec: &str,
    ) -> Option<(NodeIdx, NodeIdx)> {
        let mut cur = proj;
        let mut depth = 0u8;
        while depth < 8
            && let Some(&anc) = self.parent_project.get(&cur)
        {
            if anc == proj || anc == cur {
                break;
            }
            if let Some(dep_proj) = self.resolve_project_dep_by_spec(anc, spec)
                && dep_proj != proj
            {
                return Some((anc, dep_proj));
            }
            if let Some(pkg) = self.resolve_external_package(anc, spec) {
                return Some((anc, pkg));
            }
            cur = anc;
            depth += 1;
        }
        None
    }

    fn has_direct_dep(&self, proj: NodeIdx, target: NodeIdx) -> bool {
        self.project_package_meta.contains_key(&(proj, target))
            || self
                .direct_proj_deps
                .get(&proj)
                .is_some_and(|deps| deps.contains(&target))
    }

    fn resolve_external_package_any(&self, spec: &str) -> Option<NodeIdx> {
        let low = spec.to_ascii_lowercase();
        if let Some(&pkg) = self.global_packages.get(&low) {
            return Some(pkg);
        }
        if low.starts_with('@') {
            let mut parts = low.split('/');
            if let (Some(scope), Some(name)) = (parts.next(), parts.next()) {
                let scoped = format!("{scope}/{name}");
                if let Some(&pkg) = self.global_packages.get(&scoped) {
                    return Some(pkg);
                }
            }
        }
        let mut prefix = low.as_str();
        while let Some((head, _)) = prefix.rsplit_once('/') {
            if head.is_empty() {
                break;
            }
            if let Some(&pkg) = self.global_packages.get(head) {
                return Some(pkg);
            }
            prefix = head;
        }
        let root = low
            .split("::")
            .next()
            .unwrap_or(&low)
            .split('/')
            .next()
            .unwrap_or(&low);
        if !root.is_empty()
            && let Some(&pkg) = self.global_packages.get(root)
        {
            return Some(pkg);
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_module_or_crate_call(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        recv: &str,
        candidates: &[NodeIdx],
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let trimmed = recv.trim().trim_start_matches("::");
        if trimmed.is_empty()
            || trimmed.contains('(')
            || trimmed.contains('[')
            || trimmed.contains(' ')
        {
            return None;
        }
        let segments: Vec<&str> = if trimmed.contains("::") {
            trimmed.split("::").filter(|s| !s.is_empty()).collect()
        } else {
            trimmed.split('.').filter(|s| !s.is_empty()).collect()
        };
        if segments.len() == 1
            && let Some(sf) = src_file
            && let Some(target_dir) = self.go_import_dirs.get(&(sf, trimmed.to_owned()))
        {
            let dir_fns: Vec<NodeIdx> = candidates
                .iter()
                .copied()
                .filter(|&c| {
                    graph.is_alive(c)
                        && !self.fn_owner_type.contains_key(&c)
                        && graph
                            .owner_file(c)
                            .and_then(|f| graph.node(f).path.as_deref())
                            .is_some_and(|p| file_dir_low(p) == *target_dir)
                })
                .collect();
            if !dir_fns.is_empty() {
                return self.pick_best(
                    graph, source, &dir_fns, src_file, src_proj, src_family, false,
                );
            }
        }
        let root_norm = segments.first()?.to_ascii_lowercase().replace('-', "_");
        if ce_semantics::lexicon::is_rust_stdlib_crate_root(&root_norm) {
            return None;
        }
        let sub_tail_norm = (segments.len() >= 2)
            .then(|| segments.last().map(|s| s.to_ascii_lowercase().replace('-', "_")))
            .flatten();

        // Intra-project module path (`crate::mod::fn`, `self::mod::fn`, `super::mod::fn`).
        if ce_semantics::lexicon::is_rust_intra_crate_root(&root_norm) {
            let sp = src_proj?;
            let proj_fns: Vec<NodeIdx> = if let Some(scoped) = self.scoped_for(candidates) {
                scoped
                    .by_proj
                    .get(&sp)
                    .map(|slice| {
                        slice
                            .iter()
                            .copied()
                            .filter(|&c| graph.is_alive(c) && !self.fn_owner_type.contains_key(&c))
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                candidates
                    .iter()
                    .copied()
                    .filter(|&c| {
                        graph.is_alive(c)
                            && !self.fn_owner_type.contains_key(&c)
                            && graph.owner_project(c) == Some(sp)
                    })
                    .collect()
            };
            if proj_fns.is_empty() {
                return None;
            }
            if let Some(ref tail) = sub_tail_norm {
                let mod_fns: Vec<NodeIdx> = proj_fns
                    .iter()
                    .copied()
                    .filter(|&c| candidate_file_matches_module(graph, c, tail))
                    .collect();
                if !mod_fns.is_empty()
                    && let Some(hit) = self.pick_best(
                        graph, source, &mod_fns, src_file, src_proj, src_family, false,
                    )
                {
                    return Some(hit);
                }
            }
            return self.pick_best(
                graph, source, &proj_fns, src_file, src_proj, src_family, false,
            );
        }

        // Workspace project/crate-qualified call (`dep_crate::fn`, `dep_crate::mod::fn`).
        if let Some(matching_projs) = self.projects_by_norm_name.get(&root_norm) {
            let mut proj_fns: Vec<NodeIdx> = Vec::new();
            if let Some(scoped) = self.scoped_for(candidates) {
                for &cp in matching_projs {
                    if let Some(slice) = scoped.by_proj.get(&cp) {
                        for &c in slice {
                            if graph.is_alive(c) && !self.fn_owner_type.contains_key(&c) {
                                proj_fns.push(c);
                            }
                        }
                    }
                }
            } else {
                for &c in candidates {
                    if graph.is_alive(c)
                        && !self.fn_owner_type.contains_key(&c)
                        && graph
                            .owner_project(c)
                            .is_some_and(|cp| matching_projs.contains(&cp))
                    {
                        proj_fns.push(c);
                    }
                }
            }
            if !proj_fns.is_empty() {
                if let Some(ref tail) = sub_tail_norm {
                    let mod_fns: Vec<NodeIdx> = proj_fns
                        .iter()
                        .copied()
                        .filter(|&c| candidate_file_matches_module(graph, c, tail))
                        .collect();
                    if !mod_fns.is_empty()
                        && let Some(hit) = self.pick_best(
                            graph, source, &mod_fns, src_file, src_proj, src_family, false,
                        )
                    {
                        return Some(hit);
                    }
                }
                return self.pick_best(
                    graph, source, &proj_fns, src_file, src_proj, src_family, false,
                );
            }
        }

        // Imported file/module-qualified call (`import utils; utils.helper()`, `import utils as u; u.helper()`).
        let imported = src_file.and_then(|f| self.imported_files.get(&f))?;
        let leaf_raw = segments.last().copied().unwrap_or(trimmed);
        let resolved_alias = src_file
            .and_then(|sf| self.local_aliases.get(&(sf, leaf_raw.to_owned())))
            .map(|a| a.to_ascii_lowercase().replace('-', "_"));
        let mod_needle = resolved_alias
            .as_deref()
            .or(sub_tail_norm.as_deref())
            .unwrap_or(root_norm.as_str());
        let imported_mod_fns: Vec<NodeIdx> = if let Some(scoped) = self.scoped_for(candidates) {
            let mut hits = Vec::new();
            for &imp_f in imported {
                if let Some(slice) = scoped.by_file.get(&imp_f) {
                    for &c in slice {
                        if graph.is_alive(c)
                            && !self.fn_owner_type.contains_key(&c)
                            && candidate_file_matches_module(graph, c, mod_needle)
                        {
                            hits.push(c);
                        }
                    }
                }
            }
            hits
        } else {
            candidates
                .iter()
                .copied()
                .filter(|&c| {
                    graph.is_alive(c)
                        && !self.fn_owner_type.contains_key(&c)
                        && graph.owner_file(c).is_some_and(|cf| imported.contains(&cf))
                        && candidate_file_matches_module(graph, c, mod_needle)
                })
                .collect()
        };
        if imported_mod_fns.is_empty() {
            return None;
        }
        self.pick_best(
            graph,
            source,
            &imported_mod_fns,
            src_file,
            src_proj,
            src_family,
            false,
        )
    }

    /// Receiver-qualified fallback for imported namespace/module-alias calls (`ns.fn()`):
    /// strictly excludes same-file standalone functions and unrelated class instance methods so
    /// untyped container calls (`d.get()`) never bind to arbitrary methods in imported files.
    #[allow(clippy::too_many_arguments)]
    fn pick_imported_standalone_for_recv(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        recv: &str,
        candidates: &[NodeIdx],
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let imported = src_file.and_then(|f| self.imported_files.get(&f))?;
        let clean_recv = recv.trim();
        let recv_is_imported_alias = src_file.is_some_and(|sf| {
            self.local_aliases.contains_key(&(sf, clean_recv.to_owned()))
                || self
                    .imported_namespaces
                    .get(&sf)
                    .is_some_and(|ns| ns.contains(&clean_recv.to_ascii_lowercase()))
        });
        if !recv_is_imported_alias {
            return None;
        }
        let filtered: Vec<NodeIdx> = if let Some(scoped) = self.scoped_for(candidates) {
            let mut hits = Vec::new();
            for &imp_f in imported {
                if let Some(slice) = scoped.by_file.get(&imp_f) {
                    for &cand in slice {
                        if !self.fn_owner_type.contains_key(&cand) {
                            hits.push(cand);
                        }
                    }
                }
            }
            hits
        } else {
            candidates
                .iter()
                .copied()
                .filter(|&cand| {
                    !self.fn_owner_type.contains_key(&cand)
                        && graph.owner_file(cand).is_some_and(|cf| imported.contains(&cf))
                })
                .collect()
        };
        if filtered.is_empty() {
            return None;
        }
        self.pick_best(graph, source, &filtered, src_file, src_proj, src_family, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn pick_imported_only(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        candidates: &[NodeIdx],
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        self.pick_imported_only_filtered(
            graph,
            source,
            candidates,
            src_file,
            src_proj,
            src_family,
            |_| true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn pick_imported_only_filtered(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        candidates: &[NodeIdx],
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
        extra_filter: impl Fn(NodeIdx) -> bool,
    ) -> Option<NodeIdx> {
        let imported = src_file.and_then(|f| self.imported_files.get(&f));
        let filtered: Vec<NodeIdx> = if let Some(scoped) = self.scoped_for(candidates) {
            let mut hits = Vec::new();
            if let Some(sf) = src_file
                && let Some(slice) = scoped.by_file.get(&sf)
            {
                for &cand in slice {
                    if extra_filter(cand) {
                        hits.push(cand);
                    }
                }
            }
            if let Some(imp_set) = imported {
                for &imp_f in imp_set {
                    if Some(imp_f) == src_file {
                        continue;
                    }
                    if let Some(slice) = scoped.by_file.get(&imp_f) {
                        for &cand in slice {
                            if extra_filter(cand) {
                                hits.push(cand);
                            }
                        }
                    }
                }
            }
            hits
        } else {
            candidates
                .iter()
                .copied()
                .filter(|&cand| {
                    if !extra_filter(cand) {
                        return false;
                    }
                    let cf = graph.owner_file(cand);
                    (src_file.is_some() && cf == src_file)
                        || (imported.is_some()
                            && cf.is_some_and(|f| imported.is_some_and(|set| set.contains(&f))))
                })
                .collect()
        };
        if filtered.is_empty() {
            return None;
        }
        self.pick_best(graph, source, &filtered, src_file, src_proj, src_family, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_aliased_fn(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        target_name: &str,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let mut cur = target_name.to_owned();
        for _ in 0..3 {
            let next = src_file
                .and_then(|f| self.local_aliases.get(&(f, cur.clone())).cloned())
                .or_else(|| {
                    self.global_aliases
                        .get(&cur)
                        .and_then(|list| (list.len() == 1).then(|| list[0].clone()))
                });
            let Some(n) = next else {
                break;
            };
            cur = n;
            if let Some(cands) = self.fns_by_name.get(&cur)
                && let Some(hit) =
                    self.pick_best(graph, source, cands, src_file, src_proj, src_family, false)
            {
                return Some(hit);
            }
        }
        if let Some(list) = self.global_aliases.get(target_name) {
            for alias_target in list {
                if let Some(cands) = self.fns_by_name.get(alias_target)
                    && let Some(hit) = self.pick_imported_only(
                        graph, source, cands, src_file, src_proj, src_family,
                    )
                {
                    return Some(hit);
                }
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_javabean_getter(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        prop: &str,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let mut chars = prop.chars();
        let first = chars.next()?;
        let cap: String = first.to_uppercase().chain(chars).collect();
        for prefix in ["get", "is"] {
            let getter = format!("{prefix}{cap}");
            if let Some(cands) = self.fns_by_name.get(&getter)
                && let Some(hit) =
                    self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
            {
                return Some(hit);
            }
        }
        None
    }
}

fn same_or_partial_type(graph: &WorkGraph, a: NodeIdx, b: NodeIdx) -> bool {
    if a == b {
        return true;
    }
    if graph.owner_project(a) != graph.owner_project(b) {
        return false;
    }
    let na = graph.node(a);
    let nb = graph.node(b);
    if na.name != nb.name {
        return false;
    }
    match (graph.data(a), graph.data(b)) {
        (NodeData::Type(ta), NodeData::Type(tb)) => {
            (ta.is_partial || tb.is_partial) && ta.namespace == tb.namespace
        }
        _ => false,
    }
}

fn is_go_file(graph: &WorkGraph, fidx: NodeIdx) -> bool {
    matches!(
        graph.data(fidx),
        NodeData::File(fp)
            if ce_semantics::typed_bridge::has_package_dir_shared_scope(fp.language.as_deref())
    )
}

fn is_js_ts_file(graph: &WorkGraph, fidx: NodeIdx) -> bool {
    let language = match graph.data(fidx) {
        NodeData::File(fp) => fp.language.as_deref(),
        _ => None,
    };
    ce_semantics::js::profiles::is_js_ts_language(language, graph.node(fidx).path.as_deref())
}

fn is_non_test_go_file(graph: &WorkGraph, fidx: NodeIdx) -> bool {
    matches!(
        graph.data(fidx),
        NodeData::File(fp)
            if ce_semantics::typed_bridge::has_package_dir_shared_scope(fp.language.as_deref())
                && !fp.is_test
    )
}

fn file_dir_low(path: &str) -> String {
    let norm = path.replace('\\', "/").to_ascii_lowercase();
    norm.rsplit_once('/').map(|(d, _)| d).unwrap_or("").to_owned()
}

fn go_default_pkg_ident(spec: &str) -> String {
    let clean = spec
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`'))
        .trim_end_matches('/');
    let mut parts = clean.rsplit('/');
    let last = parts.next().unwrap_or("");
    let is_major_ver = last.len() >= 2
        && last.starts_with('v')
        && last[1..].bytes().all(|b| b.is_ascii_digit());
    if is_major_ver {
        parts.next().unwrap_or(last).to_owned()
    } else {
        last.to_owned()
    }
}

fn is_index_stem_file(graph: &WorkGraph, fidx: NodeIdx) -> bool {
    let Some(p) = graph.node(fidx).path.as_deref() else {
        return false;
    };
    let fname = p.replace('\\', "/");
    let leaf = fname.rsplit('/').next().unwrap_or(&fname);
    let stem = leaf.rsplit_once('.').map(|(s, _)| s).unwrap_or(leaf);
    matches!(stem.to_ascii_lowercase().as_str(), "index" | "mod" | "__init__")
}

fn is_simple_symbol_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn extract_quoted_arg(raw: &str) -> Option<&str> {
    let (_, after) = raw.split_once('(')?;
    let end = after.find(')')?;
    let inner = after[..end].trim().trim_matches(|c| matches!(c, '\'' | '"'));
    (!inner.is_empty()).then_some(inner)
}

fn extract_require_spec(recv: &str) -> Option<&str> {
    let idx = recv.find("require(")?;
    let after = &recv[idx + "require(".len()..];
    let end = after.find(')')?;
    let inner = after[..end].trim().trim_matches(|c| matches!(c, '\'' | '"'));
    (!inner.is_empty()).then_some(inner)
}

fn extract_named_bean_attr(attr: &str) -> Option<String> {
    let trimmed = attr.trim();
    let after_name = trimmed
        .strip_prefix("@Name(")
        .or_else(|| trimmed.strip_prefix("Name("))?;
    let inner = after_name.strip_suffix(')')?.trim();
    let unquoted = inner.trim_matches(|c| matches!(c, '"' | '\''));
    (!unquoted.is_empty()).then(|| unquoted.to_owned())
}

fn resolve_relative_import_path(importer_path: &str, spec: &str) -> Option<String> {
    let base_dir = importer_path
        .replace('\\', "/")
        .rsplit_once('/')
        .map(|(d, _)| d.to_owned())
        .unwrap_or_default();
    let combined = if base_dir.is_empty() {
        spec.to_owned()
    } else {
        format!("{base_dir}/{spec}")
    };
    let mut stack: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            stack.pop();
        } else {
            stack.push(seg);
        }
    }
    if stack.is_empty() {
        None
    } else {
        Some(stack.join("/"))
    }
}

fn project_matches_identifier(graph: &WorkGraph, proj_idx: NodeIdx, norm: &str) -> bool {
    if graph
        .node(proj_idx)
        .name
        .to_ascii_lowercase()
        .replace('-', "_")
        == norm
    {
        return true;
    }
    if let NodeData::Project(p) = graph.data(proj_idx)
        && let Some(ref pkg) = p.package_name
        && pkg.to_ascii_lowercase().replace('-', "_") == norm
    {
        return true;
    }
    false
}

fn candidate_file_matches_module(graph: &WorkGraph, cand: NodeIdx, mod_norm: &str) -> bool {
    let Some(fidx) = graph.owner_file(cand) else {
        return false;
    };
    let Some(path) = graph.node(fidx).path.as_deref() else {
        return false;
    };
    let norm = path.replace('\\', "/");
    let fname = norm.rsplit('/').next().unwrap_or(&norm);
    let stem = fname.split('.').next().unwrap_or(fname);
    if stem.to_ascii_lowercase().replace('-', "_") == mod_norm {
        return true;
    }
    if let Some((dir, _)) = norm.rsplit_once('/') {
        let parent = dir.rsplit('/').next().unwrap_or(dir);
        if parent.to_ascii_lowercase().replace('-', "_") == mod_norm {
            return true;
        }
    }
    false
}

fn candidate_matches_colon_root(
    graph: &WorkGraph,
    cand: NodeIdx,
    cand_proj: Option<NodeIdx>,
    root_norm: &str,
) -> bool {
    if let Some(proj_idx) = cand_proj
        && project_matches_identifier(graph, proj_idx, root_norm)
    {
        return true;
    }
    // Also allow namespace directory segments (e.g. `App::Services::Order` -> `.../App/Services/...`),
    // checking parent directory components only so the leaf filename stem itself cannot spoof a crate root.
    if let Some(path) = graph.node(cand).path.as_deref() {
        let norm_path = path.replace('\\', "/");
        if let Some((dir, _)) = norm_path.rsplit_once('/') {
            return dir
                .split('/')
                .any(|seg| seg.to_ascii_lowercase().replace('-', "_") == root_norm);
        }
    }
    false
}

fn is_doc_or_config_file(graph: &WorkGraph, fidx: NodeIdx) -> bool {
    if let NodeData::File(fp) = graph.data(fidx) {
        if matches!(
            fp.artifact_role,
            ArtifactRole::Config | ArtifactRole::Documentation | ArtifactRole::Asset
        ) {
            return true;
        }
        if let Some(ext) = fp.extension.as_deref().or_else(|| {
            graph
                .node(fidx)
                .path
                .as_deref()
                .and_then(|p| p.rsplit_once('.').map(|(_, e)| e))
        }) && (ce_semantics::KnownUnparsedExtensions::is_known(ext)
            || ce_semantics::KnownUnparsedExtensions::is_config_ext(ext))
        {
            return true;
        }
    }
    false
}

/// Filters fuzzy module/stem import candidates so external packages, `::`-qualified
/// crate/namespace roots, doc/config files, and cross-project test files cannot collide
/// with unrelated workspace files.
fn filter_import_candidates(
    graph: &WorkGraph,
    candidates: &[NodeIdx],
    src_file: Option<NodeIdx>,
    src_proj: Option<NodeIdx>,
    colon_root: Option<&str>,
) -> Vec<NodeIdx> {
    let src_is_code = src_file.is_some_and(|sf| !is_doc_or_config_file(graph, sf));
    candidates
        .iter()
        .copied()
        .filter(|&cand| {
            if src_is_code && is_doc_or_config_file(graph, cand) {
                return false;
            }
            let cand_proj = graph.owner_project(cand);
            let same_proj = src_proj.is_some() && cand_proj == src_proj;
            if !same_proj && node_is_test(graph, cand) {
                return false;
            }
            if let Some(root) = colon_root {
                if matches!(root, "crate" | "self" | "super") {
                    return same_proj;
                }
                if !same_proj {
                    return candidate_matches_colon_root(graph, cand, cand_proj, root);
                }
            }
            true
        })
        .collect()
}

fn common_path_prefix_len(a: &str, b: &str) -> usize {
    a.bytes()
        .zip(b.bytes())
        .take_while(|(x, y)| x.eq_ignore_ascii_case(y))
        .count()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ResolvedRecvType {
    Local {
        type_name: String,
        go_dir: Option<String>,
        origin_file: Option<NodeIdx>,
    },
    External,
}

fn strip_balanced_outer_parens(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'(' || bytes[bytes.len() - 1] != b')' {
        return None;
    }
    let mut depth = 0i32;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 && i + 1 < bytes.len() {
                    return None;
                }
            }
            _ => {}
        }
    }
    (depth == 0).then(|| &s[1..s.len() - 1])
}

fn strip_trailing_index(s: &str) -> Option<&str> {
    let trimmed = s.trim();
    if !trimmed.ends_with(']') {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut depth = 0i32;
    for i in (0..bytes.len()).rev() {
        match bytes[i] {
            b']' => depth += 1,
            b'[' => {
                depth -= 1;
                if depth == 0 {
                    let base = trimmed[..i].trim();
                    return (!base.is_empty()).then_some(base);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_type_expr_wrappers(raw: &str) -> &str {
    let mut s = raw.trim();
    loop {
        let prev = s;
        s = s.trim();
        if let Some(rest) = s.strip_prefix("...") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("[]") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("<-chan ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("chan<- ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("chan ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("mut ") {
            s = rest;
        } else {
            s = s.trim_start_matches(['*', '&']);
        }
        if s == prev {
            break;
        }
    }
    let before = s.split(['<', '(']).next().unwrap_or(s).trim();
    let before_bracket = match before.find('[') {
        Some(idx) if idx > 0 => before[..idx].trim(),
        _ => before,
    };
    before_bracket.trim_end_matches(['?', '!', '[', ']', '&', '*']).trim()
}

fn extract_primary_return_type(raw: &str, is_go: bool) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let inner = if is_go {
        strip_balanced_outer_parens(trimmed).unwrap_or(trimmed).trim()
    } else {
        trimmed
    };
    // Take first top-level comma-separated return element (e.g. Go `(*Engine, error)` -> `*Engine`).
    let mut depth = 0i32;
    let mut first = inner;
    for (i, ch) in inner.char_indices() {
        match ch {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth = (depth - 1).max(0),
            ',' if depth == 0 => {
                first = inner[..i].trim();
                break;
            }
            _ => {}
        }
    }
    let first = first.trim();
    if first.is_empty() {
        return None;
    }
    // Named Go return value: `(res *Engine, err error)` -> take type after whitespace.
    let ty = if is_go && !first.starts_with("func(") && !first.starts_with("map[") {
        first.split_whitespace().last().unwrap_or(first).trim()
    } else {
        first
    };
    (!ty.is_empty()).then_some(ty)
}

fn split_receiver_chain(expr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut paren_depth = 0i32;
    let mut bracket_depth = 0i32;
    let mut start = 0usize;
    let bytes = expr.as_bytes();
    let mut i = 0usize;
    let mut in_quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => in_quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = (paren_depth - 1).max(0),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = (bracket_depth - 1).max(0),
            b'.' if paren_depth == 0 && bracket_depth == 0 => {
                let seg = expr[start..i].trim();
                if !seg.is_empty() {
                    out.push(seg);
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = expr[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

/// Strips generic type arguments (`<T>`), nullable/slice/pointer decorators (`?`, `[]`, `&`, `*`),
/// and leading namespace/module qualifiers to yield the bare type identifier.
fn clean_type_name(raw: &str) -> &str {
    let trimmed = raw
        .trim()
        .trim_start_matches(['&', '*'])
        .trim_start_matches("mut ")
        .trim();
    let without_generic = trimmed.split(['<', '(']).next().unwrap_or(trimmed).trim();
    let leaf = without_generic
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(without_generic)
        .trim();
    leaf.trim_end_matches(['?', '!', '[', ']']).trim()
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

#[inline]
fn node_is_test(graph: &WorkGraph, idx: NodeIdx) -> bool {
    match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => fp.is_test,
        NodeData::Type(tp) => tp.is_test,
        NodeData::Member(mp) => mp.is_test,
        NodeData::File(f) => f.is_test,
        NodeData::Project(p) => p.is_test,
        _ => false,
    }
}

#[inline]
fn node_visibility(graph: &WorkGraph, idx: NodeIdx) -> Option<Visibility> {
    match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => Some(fp.visibility),
        NodeData::Type(tp) => Some(tp.visibility),
        NodeData::Member(mp) => Some(mp.visibility),
        _ => None,
    }
}

/// Builds `target_project -> friend_projects` from UAST `config_kv` / `call_slices`
/// carrying `InternalsVisibleTo` grants (language-agnostic, zero regex/filesystem I/O).
fn build_friend_projects(
    graph: &WorkGraph,
    config_kv: &FxHashMap<NodeIdx, Vec<crate::graph::scratch::ConfigEntry>>,
    call_slices: &[crate::graph::scratch::CallSliceSignal],
) -> FxHashMap<NodeIdx, FxHashSet<NodeIdx>> {
    let mut proj_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for pidx in graph.nodes_of_kind(NodeKind::Project) {
        proj_by_name.insert(graph.node(pidx).name.to_ascii_lowercase(), pidx);
        if let NodeData::Project(p) = graph.data(pidx)
            && let Some(ref pkg) = p.package_name
        {
            proj_by_name.insert(pkg.to_ascii_lowercase(), pidx);
        }
    }
    let mut friends: FxHashMap<NodeIdx, FxHashSet<NodeIdx>> = FxHashMap::default();
    if proj_by_name.is_empty() {
        return friends;
    }

    let mut register = |owner_proj: Option<NodeIdx>, raw_friend: &str| {
        let Some(owner) = owner_proj else {
            return;
        };
        let friend_name = raw_friend
            .trim()
            .trim_matches(|c| c == '"' || c == '\'' || c == '@')
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if let Some(&friend_idx) = proj_by_name.get(&friend_name)
            && friend_idx != owner
        {
            friends.entry(owner).or_default().insert(friend_idx);
        }
    };

    for (&file_idx, entries) in config_kv {
        let owner_proj = graph.owner_project(file_idx);
        for e in entries {
            if tail_eq_internals_visible_to(&e.key) {
                register(owner_proj, &e.value);
            }
        }
    }

    for cs in call_slices {
        if cs.arg_index != 0 {
            continue;
        }
        if tail_eq_internals_visible_to(&cs.callee_name) {
            let val = cs.resolved_value.as_deref().unwrap_or(&cs.raw_expr);
            register(graph.owner_project(cs.caller), val);
        }
    }

    friends
}

#[inline]
fn tail_eq_internals_visible_to(s: &str) -> bool {
    const NEEDLE: &[u8] = b"internalsvisibleto";
    let b = s.as_bytes();
    if b.len() < NEEDLE.len() {
        return false;
    }
    let start = b.len() - NEEDLE.len();
    (start == 0 || matches!(b[start - 1], b'.' | b':'))
        && b[start..].eq_ignore_ascii_case(NEEDLE)
}

#[inline]
fn is_builtin_callable(
    graph: &WorkGraph,
    semantics: &crate::semantics::SemanticsRegistry,
    source: NodeIdx,
    src_file: Option<NodeIdx>,
    target_name: &str,
) -> bool {
    let lang = match graph.data(source) {
        NodeData::Function(fp) => fp.language.as_deref(),
        NodeData::File(fp) => fp.language.as_deref(),
        NodeData::Type(tp) => tp.language.as_deref(),
        _ => None,
    }
    .or_else(|| {
        src_file.and_then(|f| match graph.data(f) {
            NodeData::File(fp) => fp.language.as_deref(),
            _ => None,
        })
    })
    .unwrap_or("");
    if lang.is_empty() {
        return false;
    }
    semantics
        .profile_for_language(lang)
        .builtin_callables
        .contains(&target_name)
}

#[inline]
fn is_static_fn(graph: &WorkGraph, fn_idx: NodeIdx) -> bool {
    matches!(graph.data(fn_idx), NodeData::Function(fp) if fp.is_static)
}

#[inline]
fn is_fn_parameter(graph: &WorkGraph, source: NodeIdx, ident: &str) -> bool {
    if ident.is_empty() || ident.contains('.') || graph.node(source).kind() != NodeKind::Function {
        return false;
    }
    graph.out_edges(source).any(|e| {
        e.kind == RelationshipKind::HasParameter
            && graph.node(e.to).kind() == NodeKind::Parameter
            && graph.node(e.to).name == ident
    })
}

#[cfg(test)]
mod tests {
    use ce_ontology::{
        CallLiteralRole, EdgeData, FileProps, FunctionProps, GraphNode, NodeData, ProjectProps,
        RelationshipKind, TypeKind, TypeProps, Visibility,
    };
    use ce_parser_sdk::ParserRegistry;

    use super::*;
    use crate::graph::scratch::{
        AnalysisScratch, CallSliceSignal, ConfigEntry, ScratchUnresolvedRef, TypeScratchHints,
    };
    use crate::graph::WorkGraph;
    use crate::options::IndexOptions;
    use crate::semantics::SemanticsRegistry;

    fn run_pass(graph: &mut WorkGraph, scratch: &mut AnalysisScratch) -> PassStats {
        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", "test.db");
        let mut ctx = PassContext {
            graph,
            scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        SymbolResolutionPass.run(&mut ctx)
    }

    #[test]
    fn enforces_private_protected_internal_friend_and_test_visibility() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (proj_core, _) = g.add_node_or_get(GraphNode::new(
            "proj:core",
            "Core",
            NodeData::Project(ProjectProps {
                ecosystem: "dotnet".into(),
                ..Default::default()
            }),
        ));
        let (proj_friend, _) = g.add_node_or_get(GraphNode::new(
            "proj:friend",
            "FriendApp",
            NodeData::Project(ProjectProps {
                ecosystem: "dotnet".into(),
                ..Default::default()
            }),
        ));
        let (proj_other, _) = g.add_node_or_get(GraphNode::new(
            "proj:other",
            "OtherApp",
            NodeData::Project(ProjectProps {
                ecosystem: "dotnet".into(),
                ..Default::default()
            }),
        ));
        g.add_edge(proj_friend, proj_core, RelationshipKind::DependsOn, EdgeData::None);
        g.add_edge(proj_other, proj_core, RelationshipKind::DependsOn, EdgeData::None);

        let (f_core, _) = g.add_node_or_get(GraphNode::new(
            "file:core.cs",
            "core.cs",
            NodeData::File(FileProps::default()),
        ));
        g.set_owner(f_core, Some(f_core), Some(proj_core), 1);

        let (f_friend, _) = g.add_node_or_get(GraphNode::new(
            "file:friend.cs",
            "friend.cs",
            NodeData::File(FileProps::default()),
        ));
        g.set_owner(f_friend, Some(f_friend), Some(proj_friend), 1);

        let (f_other, _) = g.add_node_or_get(GraphNode::new(
            "file:other.cs",
            "other.cs",
            NodeData::File(FileProps::default()),
        ));
        g.set_owner(f_other, Some(f_other), Some(proj_other), 1);

        // Internal type in Core + InternalsVisibleTo("FriendApp")
        let (internal_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:core.cs:Type:InternalHelper",
            "InternalHelper",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                visibility: Visibility::Internal,
                ..Default::default()
            }),
        ));
        g.set_owner(internal_ty, Some(f_core), Some(proj_core), 1);
        scratch.config_kv.insert(
            f_core,
            vec![ConfigEntry {
                key: "ItemGroup.InternalsVisibleTo".into(),
                value: "FriendApp".into(),
                line: 1,
            }],
        );

        // Base class with private + protected methods
        let (base_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:core.cs:Type:BaseSvc",
            "BaseSvc",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(base_ty, Some(f_core), Some(proj_core), 1);
        let (priv_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:core.cs:Function:SecretStep",
            "SecretStep",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Private,
                ..Default::default()
            }),
        ));
        g.set_owner(priv_fn, Some(f_core), Some(proj_core), 1);
        g.add_edge(base_ty, priv_fn, RelationshipKind::HasMethod, EdgeData::None);

        let (prot_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:core.cs:Function:ProtectedHook",
            "ProtectedHook",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Protected,
                ..Default::default()
            }),
        ));
        g.set_owner(prot_fn, Some(f_core), Some(proj_core), 1);
        g.add_edge(base_ty, prot_fn, RelationshipKind::HasMethod, EdgeData::None);

        // Derived class in FriendApp inherits BaseSvc
        let (derived_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:friend.cs:Type:DerivedSvc",
            "DerivedSvc",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(derived_ty, Some(f_friend), Some(proj_friend), 1);
        scratch.type_hints.insert(
            derived_ty,
            TypeScratchHints {
                base_types: vec!["BaseSvc".into()],
                ..Default::default()
            },
        );
        let (derived_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:friend.cs:Function:Run",
            "Run",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(derived_fn, Some(f_friend), Some(proj_friend), 1);
        g.add_edge(derived_ty, derived_fn, RelationshipKind::HasMethod, EdgeData::None);

        // Unrelated caller in OtherApp
        let (other_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:other.cs:Function:Invoke",
            "Invoke",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(other_fn, Some(f_other), Some(proj_other), 1);

        // Test helper function (must not be resolved by non-test callers)
        let (test_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:other.cs:Function:TestOnlyHelper",
            "TestOnlyHelper",
            NodeData::Function(FunctionProps {
                is_test: true,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(test_fn, Some(f_other), Some(proj_other), 1);

        // FriendApp -> InternalHelper (ALLOWED via InternalsVisibleTo)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: derived_fn,
            target_name: "InternalHelper".into(),
            receiver: None,
            kind: RelationshipKind::UsesType,
            line: Some(10),
            col: None,
            runtime_family: 1,
        });
        // OtherApp -> InternalHelper (BLOCKED: not a friend project)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: other_fn,
            target_name: "InternalHelper".into(),
            receiver: None,
            kind: RelationshipKind::UsesType,
            line: Some(11),
            col: None,
            runtime_family: 1,
        });
        // DerivedSvc -> ProtectedHook (ALLOWED via inheritance)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: derived_fn,
            target_name: "ProtectedHook".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(12),
            col: None,
            runtime_family: 1,
        });
        // DerivedSvc -> SecretStep (BLOCKED: private on BaseSvc)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: derived_fn,
            target_name: "SecretStep".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(13),
            col: None,
            runtime_family: 1,
        });
        // OtherApp -> ProtectedHook (BLOCKED: unrelated class)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: other_fn,
            target_name: "ProtectedHook".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(14),
            col: None,
            runtime_family: 1,
        });
        // OtherApp (non-test) -> TestOnlyHelper (BLOCKED: test isolation)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: other_fn,
            target_name: "TestOnlyHelper".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(15),
            col: None,
            runtime_family: 1,
        });
        // Exercise `call_slices` InternalsVisibleTo path too (no-op duplicate).
        scratch.call_slices.push(CallSliceSignal {
            caller: f_core,
            callee_name: "InternalsVisibleTo".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "\"FriendApp\"".into(),
            resolved_value: Some("FriendApp".into()),
            role: CallLiteralRole::Business,
            line: 1,
        });

        run_pass(&mut g, &mut scratch);

        assert!(g.out_edges(derived_fn).any(|e| e.to == internal_ty && e.kind == RelationshipKind::UsesType));
        assert!(!g.out_edges(other_fn).any(|e| e.to == internal_ty));
        assert!(g.out_edges(derived_fn).any(|e| e.to == prot_fn && e.kind == RelationshipKind::Calls));
        assert!(!g.out_edges(derived_fn).any(|e| e.to == priv_fn));
        assert!(!g.out_edges(other_fn).any(|e| e.to == prot_fn));
        assert!(!g.out_edges(other_fn).any(|e| e.to == test_fn));
    }

    #[test]
    fn inherited_field_receiver_call_resolves_via_base_class() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (f_repo, _) = g.add_node_or_get(GraphNode::new(
            "file:src/job.repository.ts",
            "job.repository.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (f_base, _) = g.add_node_or_get(GraphNode::new(
            "file:src/base.service.ts",
            "base.service.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (f_child, _) = g.add_node_or_get(GraphNode::new(
            "file:src/asset.service.ts",
            "asset.service.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));

        let (repo_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:JobRepository",
            "JobRepository",
            NodeData::Type(TypeProps::default()),
        ));
        let (repo_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:JobRepository.queue",
            "queue",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(repo_ty, Some(f_repo), None, 0);
        g.set_owner(repo_fn, Some(f_repo), None, 0);
        g.add_edge(repo_ty, repo_fn, RelationshipKind::HasMethod, EdgeData::None);

        let (base_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:BaseService",
            "BaseService",
            NodeData::Type(TypeProps::default()),
        ));
        let (base_ctor, _) = g.add_node_or_get(GraphNode::new(
            "fn:BaseService.constructor",
            "constructor",
            NodeData::Function(FunctionProps {
                kind: ce_ontology::FunctionKind::Constructor,
                ..Default::default()
            }),
        ));
        g.set_owner(base_ty, Some(f_base), None, 0);
        g.set_owner(base_ctor, Some(f_base), None, 0);
        g.add_edge(base_ty, base_ctor, RelationshipKind::HasMethod, EdgeData::None);
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: base_ctor,
            var_name: "jobRepository".into(),
            type_name: "JobRepository".into(),
        });

        let (child_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:AssetService",
            "AssetService",
            NodeData::Type(TypeProps::default()),
        ));
        let (child_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:AssetService.delete",
            "delete",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(child_ty, Some(f_child), None, 0);
        g.set_owner(child_fn, Some(f_child), None, 0);
        g.add_edge(child_ty, child_fn, RelationshipKind::HasMethod, EdgeData::None);

        // Inheritance resolved in Pass 2A; call on inherited `this.jobRepository.queue()` in Pass 2B.
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: child_ty,
            target_name: "BaseService".into(),
            receiver: None,
            kind: RelationshipKind::InheritsFrom,
            line: Some(1),
            col: None,
            runtime_family: 2,
        });
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: child_fn,
            target_name: "queue".into(),
            receiver: Some("this.jobRepository".into()),
            kind: RelationshipKind::Calls,
            line: Some(10),
            col: None,
            runtime_family: 2,
        });

        run_pass(&mut g, &mut scratch);

        assert!(
            g.out_edges(child_fn)
                .any(|e| e.to == repo_fn && e.kind == RelationshipKind::Calls),
            "this.jobRepository.queue() in subclass must resolve via BaseService field"
        );
    }

    #[test]
    fn inherits_from_resolves_mixin_factory_function_when_not_a_type() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();
        let (pidx, _) = g.add_node_or_get(GraphNode::new(
            "proj:app",
            "app",
            NodeData::Project(ProjectProps::default()),
        ));
        let (f_mixin, _) = g.add_node_or_get(GraphNode::new(
            "file:mixin.ts",
            "mixin.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (f_child, _) = g.add_node_or_get(GraphNode::new(
            "file:handler.ts",
            "handler.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        g.set_owner(f_mixin, None, Some(pidx), 2);
        g.set_owner(f_child, None, Some(pidx), 2);

        let (mixin_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:ActionHandlerMixin",
            "ActionHandlerMixin",
            NodeData::Function(FunctionProps {
                visibility: ce_ontology::Visibility::Public,
                ..Default::default()
            }),
        ));
        let (child_ty, _) = g.add_node_or_get(GraphNode::new(
            "ty:DeleteHandler",
            "DeleteHandler",
            NodeData::Type(TypeProps::default()),
        ));
        g.set_owner(mixin_fn, Some(f_mixin), Some(pidx), 2);
        g.set_owner(child_ty, Some(f_child), Some(pidx), 2);

        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: child_ty,
            target_name: "ActionHandlerMixin".into(),
            receiver: None,
            kind: RelationshipKind::InheritsFrom,
            line: Some(5),
            col: None,
            runtime_family: 2,
        });

        run_pass(&mut g, &mut scratch);

        assert!(
            g.out_edges(child_ty)
                .any(|e| e.to == mixin_fn && e.kind == RelationshipKind::InheritsFrom),
            "class extending a mixin factory function must resolve InheritsFrom edge"
        );
    }

    #[test]
    fn external_imported_base_types_and_mixins_create_deduplicated_imported_type_nodes() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (pidx, _) = g.add_node_or_get(GraphNode::new(
            "proj:server",
            "server",
            NodeData::Project(ProjectProps {
                ecosystem: "npm".into(),
                ..Default::default()
            }),
        ));
        let (pkg_typeorm, _) = g.add_node_or_get(GraphNode::new(
            "ws:pkg:npm:typeorm",
            "typeorm",
            NodeData::Package(ce_ontology::PackageProps {
                ecosystem: "npm".into(),
                ..Default::default()
            }),
        ));
        let (pkg_zod, _) = g.add_node_or_get(GraphNode::new(
            "ws:pkg:npm:nestjs-zod",
            "nestjs-zod",
            NodeData::Package(ce_ontology::PackageProps {
                ecosystem: "npm".into(),
                ..Default::default()
            }),
        ));
        g.add_edge(pidx, pkg_typeorm, RelationshipKind::DependsOn, EdgeData::None);
        g.add_edge(pidx, pkg_zod, RelationshipKind::DependsOn, EdgeData::None);

        let (f1, _) = g.add_node_or_get(GraphNode::new(
            "file:mig1.ts",
            "mig1.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (f2, _) = g.add_node_or_get(GraphNode::new(
            "file:mig2.ts",
            "mig2.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (f_dto, _) = g.add_node_or_get(GraphNode::new(
            "file:dto.ts",
            "dto.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        g.set_owner(f1, None, Some(pidx), 2);
        g.set_owner(f2, None, Some(pidx), 2);
        g.set_owner(f_dto, None, Some(pidx), 2);

        scratch.file_imported_symbols.insert(
            f1,
            vec![
                ("MigrationInterface".into(), "MigrationInterface".into(), "typeorm".into()),
                ("QueryRunner".into(), "QueryRunner".into(), "typeorm".into()),
            ],
        );
        scratch.file_imported_symbols.insert(
            f2,
            vec![("MigrationInterface".into(), "MigrationInterface".into(), "typeorm".into())],
        );
        scratch.file_imported_symbols.insert(
            f_dto,
            vec![
                ("createZodDto".into(), "createZodDto".into(), "nestjs-zod".into()),
                ("EventEmitter".into(), "EventEmitter".into(), "node:events".into()),
                ("MissingLocal".into(), "MissingLocal".into(), "./missing-local".into()),
            ],
        );

        let (m1, _) = g.add_node_or_get(GraphNode::new("ty:Mig1", "Mig1", NodeData::Type(TypeProps::default())));
        let (m2, _) = g.add_node_or_get(GraphNode::new("ty:Mig2", "Mig2", NodeData::Type(TypeProps::default())));
        let (dto, _) = g.add_node_or_get(GraphNode::new("ty:AlbumDto", "AlbumDto", NodeData::Type(TypeProps::default())));
        let (bus, _) = g.add_node_or_get(GraphNode::new("ty:Bus", "Bus", NodeData::Type(TypeProps::default())));
        let (loc, _) = g.add_node_or_get(GraphNode::new("ty:LocChild", "LocChild", NodeData::Type(TypeProps::default())));
        g.set_owner(m1, Some(f1), Some(pidx), 2);
        g.set_owner(m2, Some(f2), Some(pidx), 2);
        g.set_owner(dto, Some(f_dto), Some(pidx), 2);
        g.set_owner(bus, Some(f_dto), Some(pidx), 2);
        g.set_owner(loc, Some(f_dto), Some(pidx), 2);

        for (src, name, kind) in [
            (m1, "MigrationInterface", RelationshipKind::Implements),
            (m2, "MigrationInterface", RelationshipKind::Implements),
            (m1, "QueryRunner", RelationshipKind::UsesType),
            (dto, "createZodDto", RelationshipKind::InheritsFrom),
            (bus, "EventEmitter", RelationshipKind::InheritsFrom),
            (loc, "MissingLocal", RelationshipKind::InheritsFrom),
        ] {
            scratch.unresolved_refs.push(ScratchUnresolvedRef {
                source: src,
                target_name: name.into(),
                receiver: None,
                kind,
                line: Some(1),
                col: None,
                runtime_family: 2,
            });
        }

        run_pass(&mut g, &mut scratch);

        // Both migrations share ONE deduplicated ImportedType declared in Package(typeorm).
        let m1_impl: Vec<NodeIdx> = g
            .out_edges(m1)
            .filter(|e| e.kind == RelationshipKind::Implements)
            .map(|e| e.to)
            .collect();
        let m2_impl: Vec<NodeIdx> = g
            .out_edges(m2)
            .filter(|e| e.kind == RelationshipKind::Implements)
            .map(|e| e.to)
            .collect();
        assert_eq!(m1_impl.len(), 1);
        assert_eq!(m1_impl, m2_impl, "MigrationInterface must be deduplicated across files");
        let ext_mig = m1_impl[0];
        assert!(matches!(
            g.data(ext_mig),
            NodeData::Type(tp) if tp.is_external && tp.kind == TypeKind::Imported
        ));
        assert!(g
            .out_edges(ext_mig)
            .any(|e| e.to == pkg_typeorm && e.kind == RelationshipKind::DeclaredIn));

        // External mixin factory (`extends createZodDto`) resolves to ImportedType in Package(nestjs-zod).
        let dto_base: Vec<NodeIdx> = g
            .out_edges(dto)
            .filter(|e| e.kind == RelationshipKind::InheritsFrom)
            .map(|e| e.to)
            .collect();
        assert_eq!(dto_base.len(), 1);
        assert_eq!(g.node(dto_base[0]).name, "createZodDto");
        assert!(g
            .out_edges(dto_base[0])
            .any(|e| e.to == pkg_zod && e.kind == RelationshipKind::DeclaredIn));

        // Stdlib external base (`node:events`) works without Package node.
        assert!(g
            .out_edges(bus)
            .any(|e| e.kind == RelationshipKind::InheritsFrom && g.node(e.to).name == "EventEmitter"));

        // Relative workspace import and USES_TYPE do NOT materialize external ImportedType nodes.
        assert!(g.out_edges(loc).all(|e| e.kind != RelationshipKind::InheritsFrom));
        assert!(g.out_edges(m1).all(|e| e.kind != RelationshipKind::UsesType));
    }

    #[test]
    fn test_ts_esm_js_extension_imports_and_node_builtin_hygiene() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();
        let make_ts = |g: &mut WorkGraph, path: &str, name: &str| {
            let (idx, _) = g.add_node_or_get(
                GraphNode::new(
                    format!("file:{path}"),
                    name,
                    NodeData::File(FileProps {
                        language: Some("typescript".into()),
                        ..Default::default()
                    }),
                )
                .with_path(path),
            );
            g.set_owner(idx, Some(idx), None, 2);
            idx
        };

        let f_src = make_ts(&mut g, "src/vs/workbench/contrib/chat/browser/widget.ts", "widget.ts");
        let f_lifecycle = make_ts(&mut g, "src/vs/base/common/lifecycle.ts", "lifecycle.ts");
        let f_path = make_ts(&mut g, "src/vs/base/common/path.ts", "path.ts");
        let f_vscode_tsx = make_ts(&mut g, "extensions/copilot/src/prompts/vscode.tsx", "vscode.tsx");
        let f_inspector = make_ts(&mut g, "extensions/copilot/src/inspector.ts", "inspector.ts");
        let f_mts = make_ts(&mut g, "src/vs/workbench/contrib/chat/browser/helper.mts", "helper.mts");
        let f_alias = make_ts(&mut g, "src/utils/format.ts", "format.ts");

        for (idx, spec) in [
            "../../../../base/common/lifecycle.js",
            "./helper.mjs",
            "@/utils/format",
            "path",
            "node:path",
            "inspector",
            "fs/promises",
            "vscode",
            "./missing_path.js",
        ]
        .iter()
        .enumerate()
        {
            scratch.unresolved_refs.push(ScratchUnresolvedRef {
                source: f_src,
                target_name: (*spec).into(),
                receiver: None,
                kind: RelationshipKind::DependsOn,
                line: Some(1 + idx as u32),
                col: None,
                runtime_family: 2,
            });
        }

        run_pass(&mut g, &mut scratch);

        let deps: Vec<NodeIdx> = g
            .out_edges(f_src)
            .filter(|e| e.kind == RelationshipKind::DependsOn)
            .map(|e| e.to)
            .collect();
        assert!(deps.contains(&f_lifecycle), "expected .js relative import to resolve to lifecycle.ts");
        assert!(deps.contains(&f_mts), "expected .mjs relative import to resolve to helper.mts");
        assert!(deps.contains(&f_alias), "expected @/utils/format alias import to resolve to src/utils/format.ts");
        assert!(!deps.contains(&f_path), "Node builtin 'path' must not match src/vs/base/common/path.ts");
        assert!(!deps.contains(&f_vscode_tsx), "ambient 'vscode' must not match copilot vscode.tsx");
        assert!(!deps.contains(&f_inspector), "Node builtin 'inspector' must not match copilot inspector.ts");
    }

    #[test]
    fn test_php_psr4_cross_package_namespace_imports() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (p_contracts, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:contracts",
                "contracts",
                NodeData::Project(ProjectProps {
                    language: Some("php".into()),
                    ecosystem: "composer".into(),
                    package_name: Some("illuminate/contracts".into()),
                    ..Default::default()
                }),
            )
            .with_path("src/Illuminate/Contracts"),
        );
        let (p_database, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:database",
                "database",
                NodeData::Project(ProjectProps {
                    language: Some("php".into()),
                    ecosystem: "composer".into(),
                    package_name: Some("illuminate/database".into()),
                    ..Default::default()
                }),
            )
            .with_path("src/Illuminate/Database"),
        );
        // `database` depends on `contracts` (making `composer` a strict ecosystem), while `contracts`
        // declares zero dependency on `database`.
        g.add_edge(p_database, p_contracts, RelationshipKind::DependsOn, EdgeData::None);

        let (f_contract, _) = g.add_node_or_get(
            GraphNode::new(
                "file:contract",
                "ModelIdentifier.php",
                NodeData::File(FileProps {
                    language: Some("php".into()),
                    ..Default::default()
                }),
            )
            .with_path("src/Illuminate/Contracts/Database/ModelIdentifier.php"),
        );
        g.set_owner(f_contract, Some(f_contract), Some(p_contracts), 5);

        let (f_relation, _) = g.add_node_or_get(
            GraphNode::new(
                "file:relation",
                "Relation.php",
                NodeData::File(FileProps {
                    language: Some("php".into()),
                    ..Default::default()
                }),
            )
            .with_path("src/Illuminate/Database/Eloquent/Relations/Relation.php"),
        );
        g.set_owner(f_relation, Some(f_relation), Some(p_database), 5);

        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: f_contract,
            target_name: r"Illuminate\Database\Eloquent\Relations\Relation".into(),
            receiver: None,
            kind: RelationshipKind::DependsOn,
            line: Some(5),
            col: None,
            runtime_family: 5,
        });

        run_pass(&mut g, &mut scratch);

        let deps: Vec<NodeIdx> = g
            .out_edges(f_contract)
            .filter(|e| e.kind == RelationshipKind::DependsOn)
            .map(|e| e.to)
            .collect();
        assert!(
            deps.contains(&f_relation),
            "expected PSR-4 backslash import to resolve across undeclared sibling composer manifest"
        );
    }

    #[test]
    fn nested_subproject_inherits_only_imported_ancestor_packages_and_workspace_projects() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (p_parent, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:root-app",
                "root-shell",
                NodeData::Project(ProjectProps {
                    language: Some("typescript".into()),
                    ecosystem: "js".into(),
                    ..Default::default()
                }),
            )
            .with_path("root-app"),
        );
        let (p_child, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:driver",
                "sub-driver",
                NodeData::Project(ProjectProps {
                    language: Some("typescript".into()),
                    ecosystem: "js".into(),
                    ..Default::default()
                }),
            )
            .with_path("root-app/apps/sub-driver"),
        );
        let (p_utils, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:utils",
                "shared-utilities",
                NodeData::Project(ProjectProps {
                    language: Some("typescript".into()),
                    ecosystem: "js".into(),
                    package_name: Some("@acme/shared-utilities".into()),
                    ..Default::default()
                }),
            )
            .with_path("shared-utils"),
        );
        let (pkg_vite, _) = g.add_node_or_get(GraphNode::new(
            "pkg:vite",
            "vite",
            NodeData::Package(ce_ontology::PackageProps::default()),
        ));
        let (pkg_unused, _) = g.add_node_or_get(GraphNode::new(
            "pkg:chartlib",
            "chartlib",
            NodeData::Package(ce_ontology::PackageProps::default()),
        ));

        // Parent contains child and declares dependencies on `vite`, `chartlib`, and workspace `shared-utilities`.
        g.add_edge(p_parent, p_child, RelationshipKind::Contains, EdgeData::None);
        g.add_edge(
            p_parent,
            pkg_vite,
            RelationshipKind::DependsOn,
            EdgeData::Dependency(ce_ontology::DependencyEdgeProps {
                version: Some("^7.0.0".into()),
                scope: Some("dev".into()),
                ..Default::default()
            }),
        );
        g.add_edge(
            p_parent,
            pkg_unused,
            RelationshipKind::DependsOn,
            EdgeData::Dependency(ce_ontology::DependencyEdgeProps {
                version: Some("^11.0.0".into()),
                scope: Some("runtime".into()),
                ..Default::default()
            }),
        );
        g.add_edge(p_parent, p_utils, RelationshipKind::DependsOn, EdgeData::None);

        let (f_cfg, _) = g.add_node_or_get(
            GraphNode::new(
                "file:driver/vite.config.ts",
                "vite.config.ts",
                NodeData::File(FileProps {
                    language: Some("typescript".into()),
                    ..Default::default()
                }),
            )
            .with_path("root-app/apps/sub-driver/vite.config.ts"),
        );
        g.set_owner(f_cfg, Some(f_cfg), Some(p_child), 2);
        let (f_app, _) = g.add_node_or_get(
            GraphNode::new(
                "file:driver/src/App.tsx",
                "App.tsx",
                NodeData::File(FileProps {
                    language: Some("typescript".into()),
                    ..Default::default()
                }),
            )
            .with_path("root-app/apps/sub-driver/src/App.tsx"),
        );
        g.set_owner(f_app, Some(f_app), Some(p_child), 2);

        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: f_cfg,
            target_name: "vite".into(),
            receiver: None,
            kind: RelationshipKind::DependsOn,
            line: Some(1),
            col: None,
            runtime_family: 2,
        });
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: f_app,
            target_name: "@acme/shared-utilities/pubsub".into(),
            receiver: None,
            kind: RelationshipKind::DependsOn,
            line: Some(1),
            col: None,
            runtime_family: 2,
        });

        run_pass(&mut g, &mut scratch);

        let child_proj_deps: Vec<(NodeIdx, bool, Option<String>)> = g
            .out_edges(p_child)
            .filter(|e| e.kind == RelationshipKind::DependsOn)
            .map(|e| match &e.data {
                EdgeData::Dependency(d) => (e.to, d.is_workspace_inherited, d.scope.clone()),
                _ => (e.to, false, None),
            })
            .collect();

        assert!(
            child_proj_deps.contains(&(pkg_vite, true, Some("dev".into()))),
            "child project must inherit imported ancestor package `vite` with preserved scope"
        );
        assert!(
            child_proj_deps.iter().any(|(to, inh, _)| *to == p_utils && *inh),
            "child project must inherit imported ancestor workspace project `@acme/shared-utilities`"
        );
        assert!(
            !child_proj_deps.iter().any(|(to, _, _)| *to == pkg_unused),
            "unimported ancestor package `chartlib` must NOT be inherited"
        );
    }

    #[test]
    fn go_receivers_chains_slice_elements_same_pkg_and_external_isolation() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (proj, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:app",
                "app",
                NodeData::Project(ProjectProps {
                    ecosystem: "go".into(),
                    package_name: Some("example.com/app".into()),
                    ..Default::default()
                }),
            )
            .with_path(""),
        );

        let (f_ctx, _) = g.add_node_or_get(
            GraphNode::new(
                "file:ctx.go",
                "ctx.go",
                NodeData::File(FileProps {
                    language: Some("go".into()),
                    namespace: Some("app".into()),
                    ..Default::default()
                }),
            )
            .with_path("ctx.go"),
        );
        g.set_owner(f_ctx, Some(f_ctx), Some(proj), 5);

        let (f_eng, _) = g.add_node_or_get(
            GraphNode::new(
                "file:engine.go",
                "engine.go",
                NodeData::File(FileProps {
                    language: Some("go".into()),
                    namespace: Some("app".into()),
                    ..Default::default()
                }),
            )
            .with_path("engine.go"),
        );
        g.set_owner(f_eng, Some(f_eng), Some(proj), 5);

        let (f_sub, _) = g.add_node_or_get(
            GraphNode::new(
                "file:sub/sub.go",
                "sub.go",
                NodeData::File(FileProps {
                    language: Some("go".into()),
                    namespace: Some("sub".into()),
                    ..Default::default()
                }),
            )
            .with_path("sub/sub.go"),
        );
        g.set_owner(f_sub, Some(f_sub), Some(proj), 5);

        let (t_ctx, _) = g.add_node_or_get(GraphNode::new(
            "type:Context",
            "Context",
            NodeData::Type(TypeProps {
                kind: TypeKind::Struct,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(t_ctx, Some(f_ctx), Some(proj), 5);

        let (t_eng, _) = g.add_node_or_get(GraphNode::new(
            "type:Engine",
            "Engine",
            NodeData::Type(TypeProps {
                kind: TypeKind::Struct,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(t_eng, Some(f_eng), Some(proj), 5);

        let (t_rw, _) = g.add_node_or_get(GraphNode::new(
            "type:ResponseWriter",
            "ResponseWriter",
            NodeData::Type(TypeProps {
                kind: TypeKind::Interface,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(t_rw, Some(f_eng), Some(proj), 5);

        let (t_errs, _) = g.add_node_or_get(GraphNode::new(
            "type:errorMsgs",
            "errorMsgs",
            NodeData::Type(TypeProps {
                kind: TypeKind::TypeAlias,
                visibility: Visibility::Internal,
                ..Default::default()
            }),
        ));
        g.set_owner(t_errs, Some(f_ctx), Some(proj), 5);

        let (t_err, _) = g.add_node_or_get(GraphNode::new(
            "type:Error",
            "Error",
            NodeData::Type(TypeProps {
                kind: TypeKind::Struct,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(t_err, Some(f_ctx), Some(proj), 5);

        let (fn_caller, _) = g.add_node_or_get(GraphNode::new(
            "fn:Context.Handle",
            "Handle",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_caller, Some(f_ctx), Some(proj), 5);
        g.add_edge(t_ctx, fn_caller, RelationshipKind::HasMethod, EdgeData::None);

        let (fn_trusted, _) = g.add_node_or_get(GraphNode::new(
            "fn:Engine.isTrusted",
            "isTrusted",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Internal,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_trusted, Some(f_eng), Some(proj), 5);
        g.add_edge(t_eng, fn_trusted, RelationshipKind::HasMethod, EdgeData::None);

        let (fn_delims, _) = g.add_node_or_get(GraphNode::new(
            "fn:Engine.Delims",
            "Delims",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_delims, Some(f_eng), Some(proj), 5);
        g.add_edge(t_eng, fn_delims, RelationshipKind::HasMethod, EdgeData::None);

        let (fn_rw_write, _) = g.add_node_or_get(GraphNode::new(
            "fn:ResponseWriter.Write",
            "Write",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_rw_write, Some(f_eng), Some(proj), 5);
        g.add_edge(t_rw, fn_rw_write, RelationshipKind::HasMethod, EdgeData::None);

        let (fn_istype, _) = g.add_node_or_get(GraphNode::new(
            "fn:Error.IsType",
            "IsType",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_istype, Some(f_ctx), Some(proj), 5);
        g.add_edge(t_err, fn_istype, RelationshipKind::HasMethod, EdgeData::None);

        let (fn_helper_root, _) = g.add_node_or_get(GraphNode::new(
            "fn:engine.validate",
            "validate",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Internal,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_helper_root, Some(f_eng), Some(proj), 5);

        let (fn_helper_sub, _) = g.add_node_or_get(GraphNode::new(
            "fn:sub.validate",
            "validate",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Internal,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_helper_sub, Some(f_sub), Some(proj), 5);

        let (fn_sub_render, _) = g.add_node_or_get(GraphNode::new(
            "fn:sub.Render",
            "Render",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(fn_sub_render, Some(f_sub), Some(proj), 5);

        // External stdlib imports on `f_ctx` and `f_sub`
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: f_ctx,
            target_name: "html/template".into(),
            receiver: None,
            kind: RelationshipKind::DependsOn,
            line: Some(1),
            col: None,
            runtime_family: 5,
        });
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: f_sub,
            target_name: "net/http".into(),
            receiver: None,
            kind: RelationshipKind::DependsOn,
            line: Some(1),
            col: None,
            runtime_family: 5,
        });

        // Bindings: `c -> Context`, `Context.engine -> Engine`, `errorMsgs[] -> Error`,
        // `errs -> errorMsgs`, `msg -> errs[]`, `w -> http.ResponseWriter`
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: fn_caller,
            var_name: "c".into(),
            type_name: "Context".into(),
        });
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: t_ctx,
            var_name: "engine".into(),
            type_name: "Engine".into(),
        });
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: t_errs,
            var_name: "[]".into(),
            type_name: "Error".into(),
        });
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: fn_caller,
            var_name: "errs".into(),
            type_name: "errorMsgs".into(),
        });
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: fn_caller,
            var_name: "msg".into(),
            type_name: "errs[]".into(),
        });
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: fn_sub_render,
            var_name: "w".into(),
            type_name: "http.ResponseWriter".into(),
        });

        // 1. Dotted chain `c.engine.isTrusted()` -> Engine.isTrusted
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_caller,
            target_name: "isTrusted".into(),
            receiver: Some("c.engine".into()),
            kind: RelationshipKind::Calls,
            line: Some(10),
            col: None,
            runtime_family: 5,
        });
        // 2. Indexed slice element `msg.IsType()` -> Error.IsType
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_caller,
            target_name: "IsType".into(),
            receiver: Some("msg".into()),
            kind: RelationshipKind::Calls,
            line: Some(11),
            col: None,
            runtime_family: 5,
        });
        // 3. Same-package unexported bare call `validate()` -> engine.validate (NOT sub.validate)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_caller,
            target_name: "validate".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(12),
            col: None,
            runtime_family: 5,
        });
        // 4. External stdlib chain `template.New("").Delims()` must NOT resolve to Engine.Delims
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_caller,
            target_name: "Delims".into(),
            receiver: Some("template.New(\"\")".into()),
            kind: RelationshipKind::Calls,
            line: Some(13),
            col: None,
            runtime_family: 5,
        });
        // 5. External stdlib param `w.Write()` (`http.ResponseWriter`) must NOT resolve to local ResponseWriter.Write
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_sub_render,
            target_name: "Write".into(),
            receiver: Some("w".into()),
            kind: RelationshipKind::Calls,
            line: Some(20),
            col: None,
            runtime_family: 5,
        });

        run_pass(&mut g, &mut scratch);

        let caller_calls: Vec<NodeIdx> = g
            .out_edges(fn_caller)
            .filter(|e| e.kind == RelationshipKind::Calls)
            .map(|e| e.to)
            .collect();
        assert!(caller_calls.contains(&fn_trusted), "c.engine.isTrusted() must resolve");
        assert!(caller_calls.contains(&fn_istype), "slice element msg.IsType() must resolve");
        assert!(
            caller_calls.contains(&fn_helper_root) && !caller_calls.contains(&fn_helper_sub),
            "same-package unexported bare call validate() must resolve only within same Go dir"
        );
        assert!(
            !caller_calls.contains(&fn_delims),
            "external stdlib chain template.New().Delims() must NOT match local Engine.Delims"
        );

        let sub_calls: Vec<NodeIdx> = g
            .out_edges(fn_sub_render)
            .filter(|e| e.kind == RelationshipKind::Calls)
            .map(|e| e.to)
            .collect();
        assert!(
            !sub_calls.contains(&fn_rw_write),
            "http.ResponseWriter.Write() must NOT collide with local ResponseWriter.Write"
        );
    }

    #[test]
    fn extension_methods_companion_projection_and_python_init_super() {
        let mut g = WorkGraph::new();
        let (proj, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:app",
                "app",
                NodeData::Project(ProjectProps {
                    ecosystem: "gradle".into(),
                    ..Default::default()
                }),
            )
            .with_path(""),
        );
        let mk_file = |g: &mut WorkGraph, id: &str, path: &str, lang: &str, fam: u8| {
            let (f, _) = g.add_node_or_get(
                GraphNode::new(
                    id,
                    path,
                    NodeData::File(FileProps {
                        language: Some(lang.into()),
                        ..Default::default()
                    }),
                )
                .with_path(path),
            );
            g.set_owner(f, Some(f), Some(proj), fam);
            f
        };
        let mk_type = |g: &mut WorkGraph, f: NodeIdx, id: &str, name: &str, lang: &str, kind: TypeKind, fam: u8| {
            let (t, _) = g.add_node_or_get(GraphNode::new(
                id,
                name,
                NodeData::Type(TypeProps {
                    kind,
                    language: Some(lang.into()),
                    visibility: Visibility::Public,
                    ..Default::default()
                }),
            ));
            g.set_owner(t, Some(f), Some(proj), fam);
            t
        };
        let mk_fn = |g: &mut WorkGraph, f: NodeIdx, owner: Option<NodeIdx>, id: &str, name: &str, fam: u8| {
            let (n, _) = g.add_node_or_get(GraphNode::new(
                id,
                name,
                NodeData::Function(FunctionProps {
                    kind: if name == "__init__" {
                        ce_ontology::FunctionKind::Constructor
                    } else {
                        ce_ontology::FunctionKind::Function
                    },
                    visibility: Visibility::Public,
                    ..Default::default()
                }),
            ));
            g.set_owner(n, Some(f), Some(proj), fam);
            if let Some(ot) = owner {
                g.add_edge(ot, n, RelationshipKind::HasMethod, EdgeData::None);
            }
            n
        };

        let f_spec = mk_file(&mut g, "f:spec", "src/Spec.kt", "kotlin", 3);
        let f_util = mk_file(&mut g, "f:util", "src/Util.kt", "kotlin", 3);
        let f_py1 = mk_file(&mut g, "f:bp", "src/bp.py", "python", 2);
        let f_py2 = mk_file(&mut g, "f:base_bp", "src/sansio/bp.py", "python", 2);

        // Kotlin companion object projection + extension method + competing class method guard.
        let ty_spec = mk_type(&mut g, f_spec, "t:Spec", "Spec", "kotlin", TypeKind::Class, 3);
        let ty_comp = mk_type(&mut g, f_spec, "t:Spec.Companion", "Companion", "kotlin", TypeKind::Other, 3);
        g.add_edge(ty_spec, ty_comp, RelationshipKind::Declares, EdgeData::None);
        let fn_builder = mk_fn(&mut g, f_spec, Some(ty_comp), "fn:builder", "builder", 3);
        let fn_spec_emit = mk_fn(&mut g, f_spec, Some(ty_spec), "fn:spec_emit", "emit", 3);
        let fn_ext_hex = mk_fn(&mut g, f_util, None, "fn:toHexStr", "toHexStr", 3);
        let fn_ext_emit = mk_fn(&mut g, f_util, None, "fn:list_emit", "emit", 3);
        let fn_kt_caller = mk_fn(&mut g, f_util, None, "fn:kt_caller", "run", 3);

        // Python `__init__` constructor projection + same-name `super().__init__` inheritance.
        let ty_base_bp = mk_type(&mut g, f_py2, "t:BaseBp", "Blueprint", "python", TypeKind::Class, 2);
        let fn_base_init = mk_fn(&mut g, f_py2, Some(ty_base_bp), "fn:base_init", "__init__", 2);
        let ty_sub_bp = mk_type(&mut g, f_py1, "t:SubBp", "Blueprint", "python", TypeKind::Class, 2);
        let fn_sub_init = mk_fn(&mut g, f_py1, Some(ty_sub_bp), "fn:sub_init", "__init__", 2);
        let fn_py_caller = mk_fn(&mut g, f_py1, None, "fn:make_bp", "make_bp", 2);
        g.add_edge(ty_sub_bp, ty_base_bp, RelationshipKind::InheritsFrom, EdgeData::None);

        let mut scratch = AnalysisScratch::default();
        scratch.fn_hints.insert(
            fn_ext_hex,
            crate::graph::scratch::FunctionScratchHints {
                is_extension: true,
                receiver_type: Some("Int".into()),
                ..Default::default()
            },
        );
        scratch.fn_hints.insert(
            fn_ext_emit,
            crate::graph::scratch::FunctionScratchHints {
                is_extension: true,
                receiver_type: Some("List".into()),
                ..Default::default()
            },
        );

        // Spec.builder() -> companion object method
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_kt_caller,
            target_name: "builder".into(),
            receiver: Some("Spec".into()),
            kind: RelationshipKind::Calls,
            line: Some(1),
            col: None,
            runtime_family: 3,
        });
        // x.toHexStr() -> Kotlin extension method (no competing class method)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_kt_caller,
            target_name: "toHexStr".into(),
            receiver: Some("x".into()),
            kind: RelationshipKind::Calls,
            line: Some(2),
            col: None,
            runtime_family: 3,
        });
        // unknownObj.emit() -> MUST NOT jump to List.emit() because Spec.emit() is a competing class method
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_kt_caller,
            target_name: "emit".into(),
            receiver: Some("unknownObj".into()),
            kind: RelationshipKind::Calls,
            line: Some(3),
            col: None,
            runtime_family: 3,
        });
        // super().__init__() in Blueprint(Blueprint) -> hits parent sansio Blueprint.__init__
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_sub_init,
            target_name: "__init__".into(),
            receiver: Some("super()".into()),
            kind: RelationshipKind::Calls,
            line: Some(4),
            col: None,
            runtime_family: 2,
        });
        // Blueprint() instantiation -> also emits Calls -> __init__
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: fn_py_caller,
            target_name: "Blueprint".into(),
            receiver: None,
            kind: RelationshipKind::Instantiates,
            line: Some(5),
            col: None,
            runtime_family: 2,
        });

        run_pass(&mut g, &mut scratch);

        let kt_calls: Vec<NodeIdx> = g
            .out_edges(fn_kt_caller)
            .filter(|e| e.kind == RelationshipKind::Calls)
            .map(|e| e.to)
            .collect();
        assert!(kt_calls.contains(&fn_builder), "Spec.builder() must resolve via companion projection");
        assert!(kt_calls.contains(&fn_ext_hex), "x.toHexStr() must resolve via Kotlin extension method");
        assert!(
            !kt_calls.contains(&fn_ext_emit) && !kt_calls.contains(&fn_spec_emit),
            "untyped unknownObj.emit() must not hijack List.emit() when class methods named emit exist"
        );

        let sub_init_calls: Vec<NodeIdx> = g
            .out_edges(fn_sub_init)
            .filter(|e| e.kind == RelationshipKind::Calls)
            .map(|e| e.to)
            .collect();
        assert!(
            sub_init_calls.contains(&fn_base_init),
            "super().__init__() on same-name subclass must resolve to parent __init__"
        );

        let py_caller_calls: Vec<NodeIdx> = g
            .out_edges(fn_py_caller)
            .filter(|e| e.kind == RelationshipKind::Calls)
            .map(|e| e.to)
            .collect();
        assert!(
            py_caller_calls.contains(&fn_sub_init),
            "Python class instantiation must emit Calls -> __init__"
        );
    }
}
