//! Stage 5.8b: Workspace infrastructure & non-runtime artifact isolation.
//!
//! Suppresses leaked L4/L5 runtime nodes (`Database`, `Table`, `ExternalService`,
//! `ApiInUse`, `Endpoint`, `Topic`, `Message`, `Job`, `Cache`, `CloudResource`,
//! `Capability`) originating from `Docs`, `Script`, `TestSuite`, or unwired
//! `Library` / `SharedLibrary` projects while preserving:
//! - Declarative `CloudResource` and IaC `Database` nodes on `Infra` projects
//!   (excluding test/example files).
//! - Production runtime nodes on `Library` / `SharedLibrary` projects actively
//!   depended upon (directly or transitively) by a non-test executable project
//!   (`Service`, `App`, `Worker`, `CliTool`).

use std::collections::VecDeque;

use ce_ontology::domain_enums::ProjectRole;
use ce_ontology::{NodeData, NodeKind, RelationshipKind};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{EdgeIdx, NodeIdx, WorkGraph};
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct InfraIsolationPass;

impl GraphPass for InfraIsolationPass {
    fn name(&self) -> &'static str {
        "5.8b_infra_isolation"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        isolate_graph_leaks(ctx.graph, Some(ctx.scratch), None)
    }
}

/// Incremental-mode entrypoint: only inspects newly parsed dirty nodes
/// (`!hydrated_nodes.contains(&idx)`) and newly created edges so existing
/// hydrated workspace skeleton nodes are never unexpectedly invalidated.
pub(crate) fn prune_incremental_infra_leaks(
    graph: &mut WorkGraph,
    hydrated_nodes: &FxHashSet<NodeIdx>,
) -> PassStats {
    isolate_graph_leaks(graph, None, Some(hydrated_nodes))
}

const ISOLATED_L4_L5_KINDS: [NodeKind; 14] = [
    NodeKind::Database,
    NodeKind::Table,
    NodeKind::ExternalService,
    NodeKind::ApiInUse,
    NodeKind::Endpoint,
    NodeKind::Ingress,
    NodeKind::Topic,
    NodeKind::Message,
    NodeKind::Job,
    NodeKind::Cache,
    NodeKind::CloudResource,
    NodeKind::Capability,
    NodeKind::Query,
    NodeKind::DataSet,
];

struct ProjectPartition {
    wired_projects: FxHashSet<NodeIdx>,
    non_runtime_wired_libs: FxHashSet<NodeIdx>,
    infra_projects: FxHashSet<NodeIdx>,
    isolated_projects: FxHashSet<NodeIdx>,
    test_or_example_only_libs: FxHashSet<NodeIdx>,
}

fn is_self_framework_or_driver_project(graph: &WorkGraph, pidx: NodeIdx) -> bool {
    let pkg_ident = match graph.data(pidx) {
        NodeData::Project(p) => p
            .package_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&graph.node(pidx).name),
        _ => &graph.node(pidx).name,
    };
    ce_semantics::lexicon::is_exact_known_framework_or_db_package(pkg_ident)
}

fn has_library_packaging_signal(graph: &WorkGraph, pidx: NodeIdx, role: ProjectRole) -> bool {
    if role == ProjectRole::SharedLibrary {
        return true;
    }
    if let NodeData::Project(p) = graph.data(pidx)
        && ce_semantics::lexicon::is_library_packaging_kind(&p.project_type)
    {
        return true;
    }
    graph.out_edges(pidx).any(|e| {
        e.alive
            && matches!(
                e.kind,
                RelationshipKind::Contains | RelationshipKind::HasEntrypoint
            )
            && matches!(
                graph.data(e.to),
                NodeData::EntryPoint(ep) if ce_semantics::lexicon::is_library_packaging_kind(&ep.kind)
            )
    })
}

fn service_has_runtime_evidence(graph: &WorkGraph, pidx: NodeIdx) -> bool {
    for e in graph.out_edges(pidx) {
        if !e.alive {
            continue;
        }
        let target_kind = graph.node(e.to).kind();
        if matches!(
            target_kind,
            NodeKind::Endpoint | NodeKind::EntryPoint | NodeKind::Job
        ) {
            return true;
        }
        if e.kind == RelationshipKind::DependsOn && target_kind == NodeKind::Package {
            let pkg = &graph.node(e.to).name;
            if ce_semantics::typed_bridge::is_web_service_package(pkg)
                || ce_semantics::typed_bridge::is_worker_package(pkg)
                || ce_semantics::typed_bridge::is_frontend_app_package(pkg)
            {
                return true;
            }
        }
    }
    for tidx in graph.nodes_of_kind(NodeKind::Endpoint) {
        if graph.is_alive(tidx) && resolve_owner_project(graph, tidx) == Some(pidx) {
            return true;
        }
    }
    false
}

fn partition_projects(
    graph: &WorkGraph,
    scratch: Option<&crate::graph::scratch::AnalysisScratch>,
    file_test_cache: &[bool],
) -> ProjectPartition {
    let mut roles: FxHashMap<NodeIdx, ProjectRole> = FxHashMap::default();
    let mut ecosystems: FxHashMap<NodeIdx, String> = FxHashMap::default();
    let mut runtime_roots: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut ecosystems_with_strong_runtime_roots: FxHashSet<String> = FxHashSet::default();
    let mut infra_projects: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut has_libraries = false;

    for pidx in graph.nodes_of_kind(NodeKind::Project) {
        let NodeData::Project(p) = graph.data(pidx) else {
            continue;
        };
        if p.is_aggregator {
            continue;
        }
        let eco = p.ecosystem.trim().to_ascii_lowercase();
        ecosystems.insert(pidx, eco.clone());
        let resolved = if p.is_test {
            ProjectRole::TestSuite
        } else {
            ProjectRole::from_label(p.primary_role.as_deref().unwrap_or(p.role.as_str()))
                .unwrap_or(ProjectRole::Library)
        };
        roles.insert(pidx, resolved);
        if matches!(resolved, ProjectRole::Library | ProjectRole::SharedLibrary) {
            has_libraries = true;
        }
        if resolved.is_runtime_workload() && !p.is_test {
            runtime_roots.insert(pidx);
            if resolved != ProjectRole::Service || service_has_runtime_evidence(graph, pidx) {
                ecosystems_with_strong_runtime_roots.insert(eco);
            }
        } else if resolved == ProjectRole::Infra {
            infra_projects.insert(pidx);
        }
    }

    let mut wired_projects = runtime_roots.clone();

    if has_libraries && !runtime_roots.is_empty() {
        // Propagate wiring through BOTH explicit `Project -[:DEPENDS_ON]-> Project` edges AND
        // resolved non-test cross-project symbol/call/import edges (for Perl/PHP/Python modules),
        // plus `Package` -> `Library` project name/package_name and nested child directories
        // (e.g. `@formbricks/database` -> `packages/database/prisma`).
        let mut cross_proj_edges: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
        for e in graph.raw_edges() {
            if !e.alive {
                continue;
            }
            let is_wiring_edge = matches!(
                e.kind,
                RelationshipKind::DependsOn
                    | RelationshipKind::Calls
                    | RelationshipKind::References
                    | RelationshipKind::Instantiates
                    | RelationshipKind::Inherits
                    | RelationshipKind::InheritsFrom
                    | RelationshipKind::Implements
                    | RelationshipKind::Uses
                    | RelationshipKind::UsesType
                    | RelationshipKind::Library
            );
            if !is_wiring_edge
                || is_node_in_test_or_example_cached(graph, file_test_cache, e.from)
            {
                continue;
            }
            let src_p = if graph.node(e.from).kind() == NodeKind::Project {
                Some(e.from)
            } else {
                resolve_owner_project(graph, e.from)
            };
            let dst_p = if graph.node(e.to).kind() == NodeKind::Project {
                Some(e.to)
            } else {
                resolve_owner_project(graph, e.to)
            };
            if let (Some(sp), Some(dp)) = (src_p, dst_p)
                && sp != dp
                && matches!(
                    roles.get(&dp),
                    Some(ProjectRole::Library | ProjectRole::SharedLibrary)
                )
            {
                cross_proj_edges.entry(sp).or_default().push(dp);
            }
        }

        // Index `Library` projects by `Project.name` and `ProjectProps.package_name` (and scoped
        // unscoped leaf when path matches), plus nested directory containment (`packages/database`
        // -> `packages/database/prisma`).
        let mut lib_projects_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut lib_paths: Vec<(NodeIdx, String)> = Vec::new();
        for (&dp, &role) in &roles {
            if !matches!(role, ProjectRole::Library | ProjectRole::SharedLibrary) {
                continue;
            }
            if is_node_in_test_or_example_cached(graph, file_test_cache, dp) {
                continue;
            }
            let proj_path = graph
                .node(dp)
                .path
                .as_deref()
                .unwrap_or("")
                .replace('\\', "/")
                .trim_matches('/')
                .to_ascii_lowercase();
            if !proj_path.is_empty() {
                lib_paths.push((dp, proj_path.clone()));
            }
            let pname_low = graph.node(dp).name.trim().to_ascii_lowercase();
            if !pname_low.is_empty() {
                lib_projects_by_name.entry(pname_low).or_default().push(dp);
            }
            if let NodeData::Project(pp) = graph.data(dp)
                && let Some(pkg) = pp.package_name.as_deref()
            {
                let pkg_low = pkg.trim().to_ascii_lowercase();
                if !pkg_low.is_empty() {
                    lib_projects_by_name
                        .entry(pkg_low.clone())
                        .or_default()
                        .push(dp);
                    if let Some((_, leaf)) = pkg_low.rsplit_once('/')
                        && !leaf.is_empty()
                        && (proj_path == leaf || proj_path.ends_with(&format!("/{leaf}")))
                    {
                        lib_projects_by_name
                            .entry(leaf.to_owned())
                            .or_default()
                            .push(dp);
                    }
                }
            }
        }
        for &(parent_p, ref parent_path) in &lib_paths {
            let prefix = format!("{parent_path}/");
            for &(child_p, ref child_path) in &lib_paths {
                if parent_p != child_p && child_path.starts_with(&prefix) {
                    cross_proj_edges.entry(parent_p).or_default().push(child_p);
                }
            }
        }

        // Also index declared non-test `Type` names owned by `Library` projects so
        // manifestless module imports (Perl `use Foo::Bar;`, PHP/Python module imports) wire
        // `Library` modules to the runtime projects that import them.
        let mut lib_types_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        for tidx in graph.nodes_of_kind(NodeKind::Type) {
            if !graph.is_alive(tidx)
                || is_node_in_test_or_example_cached(graph, file_test_cache, tidx)
            {
                continue;
            }
            let Some(dp) = resolve_owner_project(graph, tidx) else {
                continue;
            };
            if !matches!(
                roles.get(&dp),
                Some(ProjectRole::Library | ProjectRole::SharedLibrary)
            ) {
                continue;
            }
            let nm = graph.node(tidx).name.trim().to_ascii_lowercase();
            if !nm.is_empty() {
                lib_types_by_name.entry(nm).or_default().push(dp);
            }
            if let NodeData::Type(tp) = graph.data(tidx) {
                let sym = tp.symbol.trim().to_ascii_lowercase();
                if !sym.is_empty() {
                    lib_types_by_name.entry(sym).or_default().push(dp);
                }
            }
        }
        if let Some(sc) = scratch {
            for (&fidx, imps) in &sc.file_imported_symbols {
                if !graph.is_alive(fidx)
                    || is_node_in_test_or_example_cached(graph, file_test_cache, fidx)
                {
                    continue;
                }
                let Some(sp) = resolve_owner_project(graph, fidx) else {
                    continue;
                };
                for (_local, orig, mod_spec) in imps {
                    for cand in [orig.as_str(), mod_spec.as_str()] {
                        let key = cand.trim().to_ascii_lowercase();
                        for map in [&lib_types_by_name, &lib_projects_by_name] {
                            if let Some(dps) = map.get(key.as_str()) {
                                for &dp in dps {
                                    if dp != sp {
                                        cross_proj_edges.entry(sp).or_default().push(dp);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            for u in &sc.unresolved_refs {
                if !graph.is_alive(u.source)
                    || is_node_in_test_or_example_cached(graph, file_test_cache, u.source)
                {
                    continue;
                }
                let Some(sp) = resolve_owner_project(graph, u.source) else {
                    continue;
                };
                let key = u.target_name.trim().to_ascii_lowercase();
                for map in [&lib_types_by_name, &lib_projects_by_name] {
                    if let Some(dps) = map.get(key.as_str()) {
                        for &dp in dps {
                            if dp != sp {
                                cross_proj_edges.entry(sp).or_default().push(dp);
                            }
                        }
                    }
                }
            }
        }
        for pidx in roles.keys().copied() {
            for e in graph.out_edges(pidx) {
                if e.alive
                    && e.kind == RelationshipKind::DependsOn
                    && graph.node(e.to).kind() == NodeKind::Package
                {
                    let key = graph.node(e.to).name.trim().to_ascii_lowercase();
                    for map in [&lib_types_by_name, &lib_projects_by_name] {
                        if let Some(dps) = map.get(key.as_str()) {
                            for &dp in dps {
                                if dp != pidx {
                                    cross_proj_edges.entry(pidx).or_default().push(dp);
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut queue: VecDeque<NodeIdx> = runtime_roots.into_iter().collect();
        while let Some(cur) = queue.pop_front() {
            if let Some(targets) = cross_proj_edges.get(&cur) {
                for &dp in targets {
                    if is_self_framework_or_driver_project(graph, dp) {
                        continue;
                    }
                    if wired_projects.insert(dp) {
                        queue.push_back(dp);
                    }
                }
            }
        }
    }

    let mut isolated_projects: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut non_runtime_wired_libs: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut test_or_example_only_libs: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut eco_project_counts: FxHashMap<&str, usize> = FxHashMap::default();
    for eco in ecosystems.values() {
        *eco_project_counts.entry(eco.as_str()).or_insert(0) += 1;
    }
    let has_test_or_docs_project = roles
        .values()
        .any(|&r| matches!(r, ProjectRole::TestSuite | ProjectRole::Docs));
    let has_test_or_docs_or_example_files = file_test_cache.iter().any(|&v| v);
    for (&pidx, &role) in &roles {
        if role == ProjectRole::Infra {
            continue;
        }
        if wired_projects.contains(&pidx) {
            if matches!(role, ProjectRole::Library | ProjectRole::SharedLibrary) {
                non_runtime_wired_libs.insert(pidx);
            }
            continue;
        }
        let is_lib = matches!(role, ProjectRole::Library | ProjectRole::SharedLibrary);
        let has_no_manifest = matches!(
            graph.data(pidx),
            NodeData::Project(p)
                if p.manifest_path.as_deref().is_none_or(|m| m.trim().is_empty())
        );
        let has_lib_packaging = has_library_packaging_signal(graph, pidx, role);
        let eco_count = ecosystems
            .get(&pidx)
            .and_then(|e| eco_project_counts.get(e.as_str()).copied())
            .unwrap_or(1);
        let is_tiny_standalone_fixture = eco_count <= 2
            && !has_test_or_docs_project
            && !has_test_or_docs_or_example_files
            && !has_lib_packaging;
        let eco_has_strong_root = ecosystems
            .get(&pidx)
            .is_some_and(|e| ecosystems_with_strong_runtime_roots.contains(e));
        if is_lib
            && (has_no_manifest || is_tiny_standalone_fixture)
            && !eco_has_strong_root
            && !is_self_framework_or_driver_project(graph, pidx)
        {
            // Manifestless snippets and tiny standalone single/paired fixtures without test suites,
            // docs/example files, or explicit library packaging preserve production ORM/SQL/HTTP
            // nodes while stripping any test/docs/example file leakage.
            test_or_example_only_libs.insert(pidx);
            continue;
        }
        isolated_projects.insert(pidx);
    }

    ProjectPartition {
        wired_projects,
        non_runtime_wired_libs,
        infra_projects,
        isolated_projects,
        test_or_example_only_libs,
    }
}

#[inline]
fn is_isolated_target_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Database
            | NodeKind::Table
            | NodeKind::ExternalService
            | NodeKind::ApiInUse
            | NodeKind::Endpoint
            | NodeKind::Ingress
            | NodeKind::Topic
            | NodeKind::Message
            | NodeKind::Job
            | NodeKind::Cache
            | NodeKind::CloudResource
            | NodeKind::Capability
            | NodeKind::Query
            | NodeKind::DataSet
    )
}

#[inline]
fn path_is_test_or_example(p: &str) -> bool {
    ce_semantics::lexicon::is_generic_test_dir(p)
        || ce_semantics::lexicon::is_non_sample_docs_or_example_path(p)
}

fn build_file_test_cache(graph: &WorkGraph) -> Vec<bool> {
    let mut cache = vec![false; graph.raw_node_count()];
    for fidx in graph.nodes_of_kind(NodeKind::File) {
        let is_t = matches!(graph.data(fidx), NodeData::File(fp) if fp.is_test)
            || graph
                .node(fidx)
                .path
                .as_deref()
                .or(graph.node(fidx).file_path.as_deref())
                .is_some_and(path_is_test_or_example);
        if let Some(slot) = cache.get_mut(fidx.index()) {
            *slot = is_t;
        }
    }
    cache
}

#[inline]
fn is_node_in_test_or_example_cached(
    graph: &WorkGraph,
    file_test_cache: &[bool],
    idx: NodeIdx,
) -> bool {
    let n = graph.node(idx);
    if n.kind() == NodeKind::File {
        return file_test_cache.get(idx.index()).copied().unwrap_or(false);
    }
    if let Some(fidx) = graph.owner_file(idx) {
        return file_test_cache.get(fidx.index()).copied().unwrap_or(false);
    }
    n.file_path.as_deref().is_some_and(path_is_test_or_example)
        || n.path.as_deref().is_some_and(path_is_test_or_example)
}

fn resolve_owner_project(graph: &WorkGraph, idx: NodeIdx) -> Option<NodeIdx> {
    if let Some(p) = graph.owner_project(idx) {
        return Some(p);
    }
    if let Some(f) = graph.owner_file(idx)
        && let Some(p) = graph.owner_project(f)
    {
        return Some(p);
    }
    for e in graph.out_edges(idx) {
        if matches!(e.kind, RelationshipKind::BelongsTo) {
            match graph.node(e.to).kind() {
                NodeKind::Project => return Some(e.to),
                NodeKind::File => {
                    if let Some(p) = graph.owner_project(e.to) {
                        return Some(p);
                    }
                }
                _ => {}
            }
        }
    }
    for e in graph.in_edges(idx) {
        if matches!(
            e.kind,
            RelationshipKind::Contains | RelationshipKind::Defines
        ) {
            match graph.node(e.from).kind() {
                NodeKind::Project => return Some(e.from),
                NodeKind::File => {
                    if let Some(p) = graph.owner_project(e.from) {
                        return Some(p);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn is_structural_containment_edge(kind: RelationshipKind) -> bool {
    matches!(
        kind,
        RelationshipKind::Contains | RelationshipKind::BelongsTo | RelationshipKind::Defines
    )
}

fn is_declarative_infra_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::CloudResource | NodeKind::Database | NodeKind::Topic
    )
}

fn is_declarative_infra_edge(kind: RelationshipKind) -> bool {
    matches!(
        kind,
        RelationshipKind::Deploys
            | RelationshipKind::ImplementedBy
            | RelationshipKind::HostedIn
            | RelationshipKind::DependsOn
    )
}

fn isolate_graph_leaks(
    graph: &mut WorkGraph,
    scratch: Option<&crate::graph::scratch::AnalysisScratch>,
    hydrated_nodes: Option<&FxHashSet<NodeIdx>>,
) -> PassStats {
    let mut stats = PassStats::default();
    let file_test_cache = build_file_test_cache(graph);
    let partition = partition_projects(graph, scratch, &file_test_cache);

    let mut edges_to_prune: Vec<EdgeIdx> = Vec::new();
    let mut nodes_with_pruned_refs: FxHashSet<NodeIdx> = FxHashSet::default();

    for (raw_idx, e) in graph.raw_edges().iter().enumerate() {
        if !e.alive || is_structural_containment_edge(e.kind) {
            continue;
        }
        let target_kind = graph.node(e.to).kind();
        if !is_isolated_target_kind(target_kind) {
            continue;
        }
        if let Some(hydrated) = hydrated_nodes
            && hydrated.contains(&e.from)
            && hydrated.contains(&e.to)
        {
            continue;
        }

        let src_in_test_or_example =
            is_node_in_test_or_example_cached(graph, &file_test_cache, e.from);
        let src_project = if graph.node(e.from).kind() == NodeKind::Project {
            Some(e.from)
        } else {
            resolve_owner_project(graph, e.from)
        };

        let should_prune_edge = match src_project {
            Some(sp) if partition.isolated_projects.contains(&sp) => {
                // Preserve non-test cross-project `CALLS_ENDPOINT` edges targeting an active
                // runtime/wired service `Endpoint` (e.g. an RPC consumer library calling a
                // sibling service's Dubbo/gRPC/HTTP endpoint).
                let targets_live_wired_endpoint = e.kind == RelationshipKind::CallsEndpoint
                    && target_kind == NodeKind::Endpoint
                    && !src_in_test_or_example
                    && resolve_owner_project(graph, e.to)
                        .is_some_and(|tp| partition.wired_projects.contains(&tp));
                !targets_live_wired_endpoint
            }
            Some(sp) if partition.infra_projects.contains(&sp) => {
                // On `Infra` projects, preserve declarative IaC edges targeting
                // `CloudResource` / `Database` / `Topic` outside test/example paths,
                // and suppress leaked code-level runtime edges (`UsesDb`, `Calls`, etc.).
                src_in_test_or_example
                    || !(is_declarative_infra_edge(e.kind)
                        && is_declarative_infra_kind(target_kind))
            }
            _ => src_in_test_or_example,
        };

        if should_prune_edge {
            edges_to_prune.push(EdgeIdx(raw_idx as u32));
            nodes_with_pruned_refs.insert(e.to);
        }
    }

    for eidx in edges_to_prune {
        if graph.tombstone_edge(eidx) {
            stats.edges_pruned += 1;
        }
    }

    let mut candidate_nodes: Vec<NodeIdx> = Vec::new();
    for kind in ISOLATED_L4_L5_KINDS {
        for idx in graph.nodes_of_kind(kind) {
            if let Some(hydrated) = hydrated_nodes
                && hydrated.contains(&idx)
            {
                continue;
            }
            candidate_nodes.push(idx);
        }
    }

    for idx in candidate_nodes {
        if !graph.is_alive(idx) {
            continue;
        }
        let kind = graph.node(idx).kind();
        let owner = resolve_owner_project(graph, idx);
        let in_test_or_example =
            is_node_in_test_or_example_cached(graph, &file_test_cache, idx);

        let is_preserved_by_active_caller = |g: &WorkGraph, node_idx: NodeIdx| -> bool {
            g.in_edges(node_idx).any(|e| {
                if !e.alive || is_structural_containment_edge(e.kind) {
                    return false;
                }
                if is_node_in_test_or_example_cached(g, &file_test_cache, e.from) {
                    return false;
                }
                let caller_proj = if g.node(e.from).kind() == NodeKind::Project {
                    Some(e.from)
                } else {
                    resolve_owner_project(g, e.from)
                };
                match caller_proj {
                    Some(cp) => {
                        partition.wired_projects.contains(&cp)
                            || partition.test_or_example_only_libs.contains(&cp)
                            || (partition.infra_projects.contains(&cp)
                                && e.kind == RelationshipKind::Deploys
                                && is_declarative_infra_kind(kind))
                    }
                    None => false,
                }
            })
        };

        let is_synthetic_lib_placeholder = kind == NodeKind::Database
            && matches!(
                graph.data(idx),
                NodeData::Database(dp)
                    if dp.engine.is_none() && graph.node(idx).name.starts_with("Database.")
            )
            && (owner.is_some_and(|op| partition.non_runtime_wired_libs.contains(&op))
                || (owner.is_none() && {
                    let mut saw_proj = false;
                    let mut any_runtime_caller = false;
                    for e in graph.in_edges(idx) {
                        if !e.alive || is_structural_containment_edge(e.kind) {
                            continue;
                        }
                        let cp = if graph.node(e.from).kind() == NodeKind::Project {
                            Some(e.from)
                        } else {
                            resolve_owner_project(graph, e.from)
                        };
                        if let Some(cp) = cp {
                            saw_proj = true;
                            if !partition.non_runtime_wired_libs.contains(&cp)
                                && !partition.isolated_projects.contains(&cp)
                                && !partition.infra_projects.contains(&cp)
                            {
                                any_runtime_caller = true;
                                break;
                            }
                        }
                    }
                    saw_proj && !any_runtime_caller
                }));

        let should_tombstone = if is_synthetic_lib_placeholder {
            true
        } else {
            match owner {
                Some(op) if partition.infra_projects.contains(&op) => {
                    in_test_or_example || !is_declarative_infra_kind(kind)
                }
                Some(op)
                    if partition.wired_projects.contains(&op)
                        || partition.test_or_example_only_libs.contains(&op) =>
                {
                    in_test_or_example
                }
                Some(op) if partition.isolated_projects.contains(&op) => {
                    !is_preserved_by_active_caller(graph, idx)
                }
                _ => {
                    (nodes_with_pruned_refs.contains(&idx) || in_test_or_example)
                        && !is_preserved_by_active_caller(graph, idx)
                }
            }
        };

        if should_tombstone && graph.tombstone_node(idx) {
            stats.nodes_pruned += 1;
        }
    }

    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::WorkGraph;
    use crate::options::IndexOptions;
    use crate::passes::AnalysisScratch;
    use crate::semantics::SemanticsRegistry;
    use ce_ontology::{
        CloudProps, DatabaseCategoryKind, DatabaseEngineKind, DatabaseProps, EdgeData,
        EndpointProps, FileProps, GraphNode, ProjectProps,
    };
    use ce_parser_sdk::ParserRegistry;

    fn run_pass(graph: &mut WorkGraph) -> PassStats {
        let mut scratch = AnalysisScratch::default();
        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        InfraIsolationPass.run(&mut ctx)
    }

    #[test]
    fn isolates_docs_scripts_and_unwired_libs_while_preserving_infra_and_wired_libs() {
        let mut g = WorkGraph::new();

        let (svc, _) = g.add_node_or_get(GraphNode::new(
            "proj:svc",
            "api-svc",
            NodeData::Project(ProjectProps {
                role: "Service".to_owned(),
                primary_role: Some("Service".to_owned()),
                ..Default::default()
            }),
        ));
        let (svc_ep, _) = g.add_node_or_get(GraphNode::new(
            "ep:svc:health",
            "GET /health",
            NodeData::Endpoint(EndpointProps::default()),
        ));
        g.set_owner(svc_ep, None, Some(svc), 1);
        g.add_edge(svc, svc_ep, RelationshipKind::Contains, EdgeData::None);
        let (wired_lib, _) = g.add_node_or_get(GraphNode::new(
            "proj:wired",
            "shared-dal",
            NodeData::Project(ProjectProps {
                role: "SharedLibrary".to_owned(),
                primary_role: Some("SharedLibrary".to_owned()),
                ..Default::default()
            }),
        ));
        g.add_edge(svc, wired_lib, RelationshipKind::DependsOn, EdgeData::None);

        let (unwired_lib, _) = g.add_node_or_get(GraphNode::new(
            "proj:unwired",
            "orphan-lib",
            NodeData::Project(ProjectProps {
                role: "Library".to_owned(),
                primary_role: Some("Library".to_owned()),
                ..Default::default()
            }),
        ));
        let (docs_proj, _) = g.add_node_or_get(GraphNode::new(
            "proj:docs",
            "acme-docs",
            NodeData::Project(ProjectProps {
                role: "Docs".to_owned(),
                primary_role: Some("Docs".to_owned()),
                ..Default::default()
            }),
        ));
        let (infra_proj, _) = g.add_node_or_get(GraphNode::new(
            "proj:infra",
            "prod-tf",
            NodeData::Project(ProjectProps {
                role: "Infra".to_owned(),
                primary_role: Some("Infra".to_owned()),
                ..Default::default()
            }),
        ));

        // 1. Wired shared lib DB & Table in prod code -> preserved
        let (wired_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:wired/repo.cs",
                "repo.cs",
                NodeData::File(FileProps::default()),
            )
            .with_path("packages/shared-dal/repo.cs"),
        );
        g.set_owner(wired_file, None, Some(wired_lib), 0);
        let (wired_db, _) = g.add_node_or_get(GraphNode::new(
            "db:pg",
            "PostgreSQL",
            NodeData::Database(DatabaseProps {
                engine: Some(DatabaseEngineKind::PostgreSql),
                category: Some(DatabaseCategoryKind::Relational),
                ..Default::default()
            }),
        ));
        g.set_owner(wired_db, Some(wired_file), Some(wired_lib), 1);

        // 2. Endpoint inside wired lib's example dir -> tombstoned
        let (wired_ex_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:wired/examples/demo.cs",
                "demo.cs",
                NodeData::File(FileProps::default()),
            )
            .with_path("packages/shared-dal/examples/demo.cs"),
        );
        g.set_owner(wired_ex_file, None, Some(wired_lib), 0);
        let (wired_ex_ep, _) = g.add_node_or_get(
            GraphNode::new(
                "ep:demo",
                "GET /demo",
                NodeData::Endpoint(EndpointProps::default()),
            )
            .with_path("packages/shared-dal/examples/demo.cs"),
        );
        g.set_owner(wired_ex_ep, Some(wired_ex_file), Some(wired_lib), 1);

        // 3. Unwired library & Docs endpoints -> tombstoned
        let (unwired_ep, _) = g.add_node_or_get(GraphNode::new(
            "ep:orphan",
            "GET /orphan",
            NodeData::Endpoint(EndpointProps::default()),
        ));
        g.set_owner(unwired_ep, None, Some(unwired_lib), 1);
        let (docs_ep, _) = g.add_node_or_get(GraphNode::new(
            "ep:docs",
            "GET /snippet",
            NodeData::Endpoint(EndpointProps::default()),
        ));
        g.set_owner(docs_ep, None, Some(docs_proj), 1);

        // 4. Infra CloudResource + IaC Database -> preserved; Infra example CloudResource & Endpoint -> tombstoned
        let (infra_cr, _) = g.add_node_or_get(
            GraphNode::new(
                "cr:rds",
                "aws_db_instance.main",
                NodeData::CloudResource(CloudProps::default()),
            )
            .with_path("infra/main.tf"),
        );
        g.set_owner(infra_cr, None, Some(infra_proj), 1);
        let (infra_db, _) = g.add_node_or_get(
            GraphNode::new(
                "db:iac",
                "orders",
                NodeData::Database(DatabaseProps::default()),
            )
            .with_path("infra/main.tf"),
        );
        g.set_owner(infra_db, None, Some(infra_proj), 1);
        g.add_edge(infra_cr, infra_db, RelationshipKind::Deploys, EdgeData::None);

        let (infra_ex_cr, _) = g.add_node_or_get(
            GraphNode::new(
                "cr:ex",
                "aws_s3_bucket.example",
                NodeData::CloudResource(CloudProps::default()),
            )
            .with_path("infra/examples/main.tf"),
        );
        g.set_owner(infra_ex_cr, None, Some(infra_proj), 1);
        let (infra_ep, _) = g.add_node_or_get(
            GraphNode::new(
                "ep:infra",
                "GET /tf",
                NodeData::Endpoint(EndpointProps::default()),
            )
            .with_path("infra/main.tf"),
        );
        g.set_owner(infra_ep, None, Some(infra_proj), 1);

        run_pass(&mut g);

        assert!(g.is_alive(wired_db), "wired SharedLibrary DB must remain alive");
        assert!(!g.is_alive(wired_ex_ep), "example endpoint on wired lib must be pruned");
        assert!(!g.is_alive(unwired_ep), "unwired library endpoint must be pruned");
        assert!(!g.is_alive(docs_ep), "docs endpoint must be pruned");
        assert!(g.is_alive(infra_cr), "prod Infra CloudResource must remain alive");
        assert!(g.is_alive(infra_db), "prod Infra DB must remain alive");
        assert!(!g.is_alive(infra_ex_cr), "Infra example CloudResource must be pruned");
        assert!(!g.is_alive(infra_ep), "leaked Endpoint on Infra project must be pruned");
    }
}
