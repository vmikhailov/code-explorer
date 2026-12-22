//! Stage 5.8: Pure graph-topological architectural layer classification for `Project` nodes.
//!
//! Zero repository-specific strings — uses strictly `is_test`, exposed endpoints, UI component
//! `Renders` edges, database links, and inbound/outbound project dependency topology.

use ce_ontology::{EdgeData, GraphNode, NodeData, NodeKind, ProjectLayer, RelationshipKind};

use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct AttributionPass;

impl GraphPass for AttributionPass {
    fn name(&self) -> &'static str {
        "5.8_attribution"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let projects = ctx.graph.collect_kind(NodeKind::Project);
        let root_git_idx = ctx.graph.get_by_id(ids::GIT_SETTINGS_ID);
        let git_nodes: Vec<(String, crate::graph::NodeIdx)> = ctx
            .graph
            .collect_kind(NodeKind::GitSettings)
            .into_iter()
            .map(|gidx| {
                let p = ctx
                    .graph
                    .node(gidx)
                    .path
                    .clone()
                    .unwrap_or_default()
                    .trim_matches('/')
                    .to_owned();
                (p, gidx)
            })
            .collect();
        let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);

        let mut name_counts: rustc_hash::FxHashMap<String, usize> = rustc_hash::FxHashMap::default();
        for &pidx in &projects {
            if matches!(ctx.graph.data(pidx), NodeData::Project(p) if p.is_aggregator) {
                continue;
            }
            let lower = ctx.graph.node(pidx).name.to_ascii_lowercase();
            *name_counts.entry(lower).or_insert(0) += 1;
        }

        // Precompute per-project structural memberships in a single linear pass
        // instead of repeating O(N) graph scans inside the per-project loop.
        let mut projs_with_endpoints: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        for idx in ctx.graph.nodes_of_kind(NodeKind::Endpoint) {
            if matches!(
                ctx.graph.data(idx),
                NodeData::Endpoint(ep) if ep.protocol == ce_ontology::EndpointProtocol::DeepLink
            ) {
                continue;
            }
            if let Some(p) = ctx.graph.owner_project(idx) {
                projs_with_endpoints.insert(p);
            }
        }
        let mut projs_with_jobs: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        for idx in ctx.graph.nodes_of_kind(NodeKind::Job) {
            if let Some(p) = ctx.graph.owner_project(idx) {
                projs_with_jobs.insert(p);
            }
        }
        // Propagate hosted Job modules backward along internal `Project -[:DEPENDS_ON]-> Project`
        // edges so deployable Service/App hosts (e.g. ASP.NET API or Android App depending on an
        // internal Jobs/WorkManager module) also carry the `Worker` secondary role.
        let mut projs_hosting_jobs: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            projs_with_jobs.clone();
        let mut job_queue: std::collections::VecDeque<crate::graph::NodeIdx> =
            projs_with_jobs.iter().copied().collect();
        while let Some(cur) = job_queue.pop_front() {
            for e in ctx.graph.in_edges(cur) {
                if e.kind == RelationshipKind::DependsOn
                    && matches!(ctx.graph.data(e.from), NodeData::Project(pp) if !pp.is_test)
                    && projs_hosting_jobs.insert(e.from)
                {
                    job_queue.push_back(e.from);
                }
            }
        }
        let mut projs_with_topic_consumers: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Topic) {
            for e in ctx.graph.in_edges(tidx) {
                if matches!(
                    e.kind,
                    RelationshipKind::Consumes
                        | RelationshipKind::Subscribes
                        | RelationshipKind::SubscribesTo
                ) {
                    if let Some(p) = ctx.graph.owner_project(e.from) {
                        projs_with_topic_consumers.insert(p);
                    } else if ctx.graph.node(e.from).kind() == NodeKind::Project {
                        projs_with_topic_consumers.insert(e.from);
                    }
                }
            }
        }
        let mut projs_with_ui_renders: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
            if ctx
                .graph
                .out_edges(tidx)
                .any(|e| e.kind == RelationshipKind::Renders)
                && let Some(p) = ctx.graph.owner_project(tidx)
            {
                projs_with_ui_renders.insert(p);
            }
        }
        let mut projs_with_owned_code: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        for fidx in ctx.graph.nodes_of_kind(NodeKind::File) {
            if matches!(ctx.graph.data(fidx), NodeData::File(fp) if fp.language.is_some())
                && let Some(p) = ctx.graph.owner_project(fidx)
            {
                projs_with_owned_code.insert(p);
            }
        }
        let mut projs_with_test_fns: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        let mut projs_with_prod_fns: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        for fidx in ctx.graph.nodes_of_kind(NodeKind::Function) {
            if let NodeData::Function(fp) = ctx.graph.data(fidx)
                && !fp.is_module_init
                && let Some(p) = ctx.graph.owner_project(fidx)
            {
                if fp.is_test {
                    projs_with_test_fns.insert(p);
                } else {
                    projs_with_prod_fns.insert(p);
                }
            }
        }

        for pidx in projects {
            let proj_path = ctx
                .graph
                .node(pidx)
                .path
                .as_deref()
                .unwrap_or("")
                .trim_matches('/')
                .to_owned();
            let matched_git = git_nodes
                .iter()
                .filter(|(gp, _)| {
                    gp.is_empty()
                        || proj_path == gp.as_str()
                        || proj_path.starts_with(&format!("{gp}/"))
                })
                .max_by_key(|(gp, _)| gp.len())
                .map(|(_, gidx)| *gidx)
                .or(root_git_idx);
            if let Some(gidx) = matched_git
                && ctx
                    .graph
                    .add_edge(pidx, gidx, RelationshipKind::UsesGit, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            let has_non_test_dependents = ctx.graph.in_edges(pidx).any(|e| {
                e.kind == RelationshipKind::DependsOn
                    && matches!(ctx.graph.data(e.from), NodeData::Project(pp) if !pp.is_test)
            });
            let only_test_code = projs_with_test_fns.contains(&pidx)
                && !projs_with_prod_fns.contains(&pidx)
                && !projs_with_endpoints.contains(&pidx)
                && !has_non_test_dependents;
            let is_sample_or_example_proj =
                !proj_path.is_empty() && ce_semantics::is_sample_or_example_dir(&proj_path);
            let is_test = matches!(ctx.graph.data(pidx), NodeData::Project(p) if p.is_test)
                || only_test_code
                || is_sample_or_example_proj;
            if is_test {
                if let NodeData::Project(p) = ctx.graph.data_mut(pidx) {
                    p.is_test = true;
                    p.layer = Some(ProjectLayer::Tests);
                }
                if let Some(ss) = sem_struct
                    && let NodeData::Project(props) = ctx.graph.data(pidx).clone()
                    && !props.is_aggregator
                {
                    let orig_name = ctx.graph.node(pidx).name.clone();
                    let lower = orig_name.to_ascii_lowercase();
                    if let NodeData::Project(p) = ctx.graph.data_mut(pidx) {
                        p.role = "Test".to_owned();
                        let ts_label = NodeKind::TestSuite.label().to_owned();
                        p.primary_role = Some(ts_label.clone());
                        p.secondary_roles.clear();
                        p.all_roles = vec![ts_label];
                    }
                    let props = match ctx.graph.data(pidx) {
                        NodeData::Project(p) => p.clone(),
                        _ => props,
                    };
                    let role_id = project_role_id(
                        "ws:test",
                        &lower,
                        ctx.graph.node(pidx).path.as_deref(),
                        name_counts.get(&lower).copied().unwrap_or(0) > 1,
                    );
                    let (ridx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                        role_id,
                        orig_name,
                        NodeData::ProjectRole {
                            role_kind: NodeKind::TestSuite,
                            props,
                        },
                    ));
                    if inserted {
                        stats.nodes_added += 1;
                    }
                    if ctx.graph.add_edge(ss, ridx, RelationshipKind::Contains, EdgeData::None).is_some() {
                        stats.edges_added += 1;
                    }
                    if ctx.graph.add_edge(ridx, pidx, RelationshipKind::BelongsTo, EdgeData::None).is_some() {
                        stats.edges_added += 1;
                    }
                }
                continue;
            }

            let mut has_http_endpoints = false;
            let mut has_entrypoint = false;
            let mut has_exec_entrypoint = false;
            let mut has_main_entrypoint = false;
            let mut has_cli_entrypoint = false;
            let mut has_frontend_entrypoint = false;
            let mut has_service_bootstrap = false;
            let mut has_worker_activity = false;
            let mut has_worker_pkg = false;
            let mut has_web_pkg = false;
            let mut has_standalone_web_pkg = false;
            let mut has_job_node = false;
            let mut has_frontend_pkg = false;
            let mut uses_db = false;
            if let NodeData::Project(p) = ctx.graph.data(pidx)
                && ce_semantics::typed_bridge::is_worker_project_type(&p.project_type)
            {
                has_worker_activity = true;
            }
            for e in ctx.graph.out_edges(pidx) {
                match e.kind {
                    RelationshipKind::Contains | RelationshipKind::HasEntrypoint => {
                        let target_node = ctx.graph.node(e.to);
                        let k = target_node.kind();
                        if k == NodeKind::Endpoint {
                            if !matches!(
                                &target_node.data,
                                NodeData::Endpoint(ep)
                                    if ep.protocol == ce_ontology::EndpointProtocol::DeepLink
                            ) {
                                has_http_endpoints = true;
                            }
                        } else if k == NodeKind::EntryPoint {
                            let ep_is_non_prod = target_node
                                .file_path
                                .as_deref()
                                .or(target_node.path.as_deref())
                                .or_else(|| {
                                    ctx.graph.owner_file(e.to).and_then(|f| {
                                        ctx.graph
                                            .node(f)
                                            .path
                                            .as_deref()
                                            .or(ctx.graph.node(f).file_path.as_deref())
                                    })
                                })
                                .is_some_and(|p| {
                                    ce_semantics::is_generic_test_dir(p)
                                        || ce_semantics::is_docs_or_example_dir(p)
                                })
                                || ctx.graph.owner_file(e.to).is_some_and(|f| {
                                    matches!(ctx.graph.data(f), NodeData::File(fp) if fp.is_test)
                                });
                            if ep_is_non_prod {
                                continue;
                            }
                            has_entrypoint = true;
                            if let NodeData::EntryPoint(ep) = &target_node.data {
                                let ep_role =
                                    ce_semantics::typed_bridge::classify_entrypoint_role(&ep.kind);
                                if ce_semantics::typed_bridge::is_executable_entrypoint_kind(&ep.kind) {
                                    has_exec_entrypoint = true;
                                    if !matches!(
                                        ep_role,
                                        ce_semantics::typed_bridge::EntryPointRole::Cli
                                            | ce_semantics::typed_bridge::EntryPointRole::FrontendApp
                                    ) {
                                        has_main_entrypoint = true;
                                    }
                                }
                                match ep_role {
                                    ce_semantics::typed_bridge::EntryPointRole::ServiceBootstrap => {
                                        has_service_bootstrap = true;
                                    }
                                    ce_semantics::typed_bridge::EntryPointRole::FrontendApp => {
                                        has_frontend_entrypoint = true;
                                    }
                                    ce_semantics::typed_bridge::EntryPointRole::Worker => {
                                        has_worker_activity = true;
                                    }
                                    ce_semantics::typed_bridge::EntryPointRole::Cli => {
                                        has_cli_entrypoint = true;
                                    }
                                    ce_semantics::typed_bridge::EntryPointRole::Other => {}
                                }
                            }
                        } else if k == NodeKind::Job {
                            has_worker_activity = true;
                            has_job_node = true;
                        }
                    }
                    RelationshipKind::UsesDb => uses_db = true,
                    RelationshipKind::Consumes
                    | RelationshipKind::Subscribes
                    | RelationshipKind::SubscribesTo => {
                        has_worker_activity = true;
                    }
                    RelationshipKind::DependsOn => {
                        let tk = ctx.graph.node(e.to).kind();
                        if tk == NodeKind::Project {
                            if ce_semantics::typed_bridge::is_worker_package(
                                &ctx.graph.node(e.to).name,
                            ) {
                                has_worker_pkg = true;
                            }
                        } else if tk == NodeKind::Package {
                            let is_dev_or_test = matches!(
                                &e.data,
                                EdgeData::Dependency(d)
                                    if d.scope.as_deref().is_some_and(|s| {
                                        s.eq_ignore_ascii_case("dev")
                                            || s.eq_ignore_ascii_case("test")
                                            || s.eq_ignore_ascii_case("optional")
                                            || s.eq_ignore_ascii_case("peer")
                                    })
                            );
                            if !is_dev_or_test {
                                let pkg_nm = &ctx.graph.node(e.to).name;
                                if ce_semantics::typed_bridge::is_frontend_app_package(pkg_nm) {
                                    has_frontend_pkg = true;
                                }
                                if ce_semantics::typed_bridge::is_worker_package(pkg_nm) {
                                    has_worker_pkg = true;
                                }
                                if ce_semantics::typed_bridge::is_web_service_package(pkg_nm) {
                                    has_web_pkg = true;
                                }
                                if ce_semantics::typed_bridge::is_standalone_web_service_package(
                                    pkg_nm,
                                ) {
                                    has_standalone_web_pkg = true;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            if !has_http_endpoints {
                has_http_endpoints = projs_with_endpoints.contains(&pidx);
            }
            if !has_job_node {
                has_job_node = projs_with_jobs.contains(&pidx);
            }
            if !has_worker_activity {
                has_worker_activity = has_job_node || projs_with_topic_consumers.contains(&pidx);
            }
            let exposes_endpoints =
                has_http_endpoints || has_service_bootstrap || has_worker_activity || has_cli_entrypoint;
            let in_proj_deps = ctx
                .graph
                .in_edges(pidx)
                .filter(|e| {
                    e.kind == RelationshipKind::DependsOn
                        && matches!(ctx.graph.data(e.from), NodeData::Project(pp) if !pp.is_test)
                })
                .count();

            let has_ui_renders = has_frontend_pkg
                || has_frontend_entrypoint
                || projs_with_ui_renders.contains(&pidx);

            let layer = if has_http_endpoints || has_service_bootstrap || has_worker_activity {
                ProjectLayer::ServicesBackend
            } else if has_ui_renders {
                ProjectLayer::UiPresentation
            } else if has_cli_entrypoint {
                ProjectLayer::ServicesBackend
            } else if uses_db {
                ProjectLayer::InfrastructureData
            } else if in_proj_deps > 0 {
                ProjectLayer::CoreDomain
            } else {
                ProjectLayer::Other
            };

            if let NodeData::Project(p) = ctx.graph.data_mut(pidx) {
                p.layer = Some(layer);
            }

            let is_sourceless_meta = is_sourceless_meta_project(
                ctx.graph,
                pidx,
                projs_with_owned_code.contains(&pidx),
                exposes_endpoints,
                has_entrypoint,
                uses_db,
            );
            if is_sourceless_meta
                && let NodeData::Project(p) = ctx.graph.data_mut(pidx)
            {
                p.is_aggregator = true;
            }

            if let Some(ss) = sem_struct
                && let NodeData::Project(props) = ctx.graph.data(pidx).clone()
                && !props.is_aggregator
                && !is_sourceless_meta
            {
                let orig_name = ctx.graph.node(pidx).name.clone();
                let lower = orig_name.to_ascii_lowercase();
                let manifest_role = props.role.as_str();
                let is_worker_type =
                    ce_semantics::typed_bridge::is_worker_project_type(&props.project_type);
                let is_infra_svc =
                    ce_semantics::typed_bridge::is_infra_service_ecosystem(&props.ecosystem);
                let is_docs_or_config_pkg = is_docs_script_or_config_project(&proj_path, &lower);
                let is_lib_without_entrypoint =
                    ce_semantics::typed_bridge::requires_exec_entrypoint_for_workload(
                        &props.ecosystem,
                    ) && !has_exec_entrypoint;
                let role_kind = if is_docs_or_config_pkg || is_lib_without_entrypoint {
                    NodeKind::Library
                } else {
                    match manifest_role {
                        "App" => {
                            if in_proj_deps > 0 && !has_http_endpoints && !has_service_bootstrap {
                                NodeKind::Library
                            } else {
                                NodeKind::App
                            }
                        }
                        "CliTool" => {
                            if has_web_pkg && has_http_endpoints {
                                NodeKind::Service
                            } else if has_worker_pkg && !has_http_endpoints {
                                NodeKind::Worker
                            } else if has_frontend_pkg
                                && has_frontend_entrypoint
                                && !has_http_endpoints
                            {
                                NodeKind::App
                            } else {
                                NodeKind::CliTool
                            }
                        }
                        "Worker" => NodeKind::Worker,
                        "Library" => {
                            if in_proj_deps == 0
                                && has_standalone_web_pkg
                                && (has_service_bootstrap || has_exec_entrypoint)
                            {
                                NodeKind::Service
                            } else if in_proj_deps == 0 && has_exec_entrypoint {
                                if has_http_endpoints || has_service_bootstrap {
                                    NodeKind::Service
                                } else if has_worker_activity || has_worker_pkg {
                                    NodeKind::Worker
                                } else if has_cli_entrypoint {
                                    NodeKind::CliTool
                                } else {
                                    NodeKind::Library
                                }
                            } else {
                                NodeKind::Library
                            }
                        }
                        "Service" => {
                            if is_worker_type
                                || ((has_job_node || has_worker_pkg || has_worker_activity)
                                    && !has_http_endpoints
                                    && !has_service_bootstrap
                                    && !has_web_pkg)
                            {
                                NodeKind::Worker
                            } else if in_proj_deps > 0
                                && !has_exec_entrypoint
                                && !has_http_endpoints
                                && !has_service_bootstrap
                                && !has_web_pkg
                            {
                                NodeKind::Library
                            } else if has_ui_renders
                                && in_proj_deps == 0
                                && !has_http_endpoints
                                && !has_service_bootstrap
                            {
                                NodeKind::App
                            } else {
                                NodeKind::Service
                            }
                        }
                        _ => {
                            if in_proj_deps > 0
                                && !has_exec_entrypoint
                                && !has_http_endpoints
                                && !has_service_bootstrap
                                && !has_web_pkg
                            {
                                NodeKind::Library
                            } else if has_ui_renders
                                && in_proj_deps == 0
                                && !has_http_endpoints
                                && !has_service_bootstrap
                            {
                                NodeKind::App
                            } else if has_http_endpoints
                                || has_service_bootstrap
                                || (has_web_pkg && has_main_entrypoint)
                                || is_infra_svc
                            {
                                NodeKind::Service
                            } else if has_worker_activity || (has_worker_pkg && has_exec_entrypoint) {
                                NodeKind::Worker
                            } else if has_cli_entrypoint
                                || (has_main_entrypoint
                                    && in_proj_deps == 0
                                    && !has_ui_renders
                                    && ce_semantics::lexicon::is_compiled_binary_ecosystem(
                                        &props.ecosystem,
                                    ))
                            {
                                NodeKind::CliTool
                            } else {
                                NodeKind::Library
                            }
                        }
                    }
                };
                let prefix = role_prefix(role_kind);
                let has_hosted_job = projs_hosting_jobs.contains(&pidx);
                let (primary_label, secondary_roles, all_roles) = compute_project_roles(
                    role_kind,
                    has_web_pkg,
                    has_http_endpoints,
                    has_service_bootstrap,
                    has_job_node || has_hosted_job,
                    has_worker_pkg,
                    has_worker_activity,
                    has_ui_renders,
                );
                if let NodeData::Project(p) = ctx.graph.data_mut(pidx) {
                    p.role = primary_label.to_owned();
                    p.primary_role = Some(primary_label.to_owned());
                    p.secondary_roles = secondary_roles;
                    p.all_roles = all_roles;
                }
                let updated_props = match ctx.graph.data(pidx) {
                    NodeData::Project(p) => p.clone(),
                    _ => props,
                };
                let role_id = project_role_id(
                    prefix,
                    &lower,
                    ctx.graph.node(pidx).path.as_deref(),
                    name_counts.get(&lower).copied().unwrap_or(0) > 1,
                );
                let (ridx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                    role_id,
                    orig_name,
                    NodeData::ProjectRole {
                        role_kind,
                        props: updated_props,
                    },
                ));
                if inserted {
                    stats.nodes_added += 1;
                }
                if ctx.graph.add_edge(ss, ridx, RelationshipKind::Contains, EdgeData::None).is_some() {
                    stats.edges_added += 1;
                }
                if ctx.graph.add_edge(ridx, pidx, RelationshipKind::BelongsTo, EdgeData::None).is_some() {
                    stats.edges_added += 1;
                }
            }
        }

        stats
    }
}

fn is_sourceless_meta_project(
    graph: &crate::graph::WorkGraph,
    pidx: crate::graph::NodeIdx,
    has_owned_code: bool,
    exposes_endpoints: bool,
    has_entrypoint: bool,
    uses_db: bool,
) -> bool {
    if has_owned_code || exposes_endpoints || has_entrypoint || uses_db {
        return false;
    }
    graph.out_edges(pidx).any(|e| {
        e.kind == RelationshipKind::DependsOn && graph.node(e.to).kind() == NodeKind::Project
    })
}

fn role_prefix(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::App => "ws:app",
        NodeKind::CliTool => "ws:cli",
        NodeKind::Worker => "ws:w",
        NodeKind::Library => "ws:lib",
        _ => "ws:s",
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_project_roles(
    role_kind: NodeKind,
    has_web_pkg: bool,
    has_http_endpoints: bool,
    has_service_bootstrap: bool,
    has_job_node: bool,
    has_worker_pkg: bool,
    has_worker_activity: bool,
    has_ui_renders: bool,
) -> (&'static str, Vec<String>, Vec<String>) {
    let primary = role_kind.label();
    let mut secondary = Vec::new();
    match role_kind {
        NodeKind::Service => {
            if has_job_node || has_worker_pkg || has_worker_activity {
                secondary.push(NodeKind::Worker.label().to_owned());
            }
            if has_ui_renders {
                secondary.push(NodeKind::App.label().to_owned());
            }
        }
        NodeKind::App => {
            if has_web_pkg || has_http_endpoints || has_service_bootstrap {
                secondary.push(NodeKind::Service.label().to_owned());
            }
            if has_job_node || has_worker_pkg || has_worker_activity {
                secondary.push(NodeKind::Worker.label().to_owned());
            }
        }
        NodeKind::Worker
            if has_web_pkg || has_http_endpoints || has_service_bootstrap =>
        {
            secondary.push(NodeKind::Service.label().to_owned());
        }
        _ => {}
    }
    let mut all = Vec::with_capacity(1 + secondary.len());
    all.push(primary.to_owned());
    all.extend(secondary.iter().cloned());
    (primary, secondary, all)
}

#[inline]
fn is_docs_script_or_config_project(rel_path: &str, lower_name: &str) -> bool {
    ce_semantics::lexicon::is_docs_script_or_config_project(rel_path, lower_name)
}

fn project_role_id(prefix: &str, lower_name: &str, rel_path: Option<&str>, is_duplicate: bool) -> String {
    if is_duplicate
        && let Some(p) = rel_path.filter(|s| !s.is_empty())
    {
        return format!("{prefix}:{lower_name}@{}", p.to_ascii_lowercase());
    }
    format!("{prefix}:{lower_name}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::WorkGraph;
    use crate::options::IndexOptions;
    use crate::passes::AnalysisScratch;
    use crate::semantics::SemanticsRegistry;
    use ce_ontology::{FileProps, PackageProps, ProjectProps};
    use ce_parser_sdk::ParserRegistry;

    #[test]
    fn imported_ui_component_package_becomes_library_while_standalone_spa_becomes_app() {
        let mut graph = WorkGraph::new();
        let (ss, _) = graph.add_node_or_get(GraphNode::new(
            ids::SEMANTIC_STRUCT_ID,
            "SemanticStructure",
            NodeData::SemanticStructure,
        ));
        let _ = ss;

        let make_js_project = |g: &mut WorkGraph, id: &str, name: &str, role: &str| {
            let (pidx, _) = g.add_node_or_get(
                GraphNode::new(
                    id,
                    name,
                    NodeData::Project(ProjectProps {
                        ecosystem: "js".to_owned(),
                        project_type: "typescript".to_owned(),
                        role: role.to_owned(),
                        ..Default::default()
                    }),
                )
                .with_path(format!("packages/{name}")),
            );
            let (fidx, _) = g.add_node_or_get(GraphNode::new(
                format!("file:{name}/index.tsx"),
                "index.tsx",
                NodeData::File(FileProps {
                    language: Some("typescript".to_owned()),
                    ..Default::default()
                }),
            ));
            g.add_edge(pidx, fidx, RelationshipKind::Contains, EdgeData::None);
            g.add_edge(fidx, pidx, RelationshipKind::BelongsTo, EdgeData::None);
            g.set_owner(fidx, None, Some(pidx), 0);
            pidx
        };

        let mfe = make_js_project(&mut graph, "proj:mfe", "portal-mfe", "App");
        let ui_lib = make_js_project(&mut graph, "proj:ui-lib", "scaffolding-components", "App");

        let (react_dom, _) = graph.add_node_or_get(GraphNode::new(
            "pkg:react-dom",
            "react-dom",
            NodeData::Package(PackageProps::default()),
        ));
        graph.add_edge(mfe, react_dom, RelationshipKind::DependsOn, EdgeData::None);
        // `portal-mfe` imports `scaffolding-components` as a workspace package dependency
        graph.add_edge(mfe, ui_lib, RelationshipKind::DependsOn, EdgeData::None);

        let mut scratch = AnalysisScratch::default();
        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut graph,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        AttributionPass.run(&mut ctx);

        assert!(
            graph
                .nodes_of_kind(NodeKind::App)
                .into_iter()
                .any(|idx| graph.node(idx).name == "portal-mfe"),
            "standalone frontend MFE should be attributed as App"
        );
        assert!(
            graph
                .nodes_of_kind(NodeKind::Library)
                .into_iter()
                .any(|idx| graph.node(idx).name == "scaffolding-components"),
            "UI package imported by another project must be attributed as Library, not App"
        );
        assert!(
            !graph
                .nodes_of_kind(NodeKind::App)
                .into_iter()
                .any(|idx| graph.node(idx).name == "scaffolding-components"),
            "imported UI package must not also create an App node"
        );
    }

    #[test]
    fn frontend_entrypoint_promotes_hoisted_subapp_and_cli_shell_to_app() {
        let mut graph = WorkGraph::new();
        let _ = graph.add_node_or_get(GraphNode::new(
            ids::SEMANTIC_STRUCT_ID,
            "SemanticStructure",
            NodeData::SemanticStructure,
        ));

        let (sub_app, _) = graph.add_node_or_get(
            GraphNode::new(
                "proj:sub-driver",
                "sub-driver",
                NodeData::Project(ProjectProps {
                    ecosystem: "js".to_owned(),
                    project_type: "typescript".to_owned(),
                    role: "Service".to_owned(),
                    ..Default::default()
                }),
            )
            .with_path("apps/sub-driver"),
        );
        let (ep_idx, _) = graph.add_node_or_get(
            GraphNode::new(
                "ep:sub-driver:vite",
                "Config",
                NodeData::EntryPoint(ce_ontology::EntryPointProps {
                    kind: "vite_config".to_owned(),
                    ..Default::default()
                }),
            )
            .with_path("apps/sub-driver/vite.config.ts"),
        );
        graph.add_edge(sub_app, ep_idx, RelationshipKind::HasEntrypoint, EdgeData::None);

        let (shell_app, _) = graph.add_node_or_get(
            GraphNode::new(
                "proj:web-shell",
                "web-shell",
                NodeData::Project(ProjectProps {
                    ecosystem: "js".to_owned(),
                    project_type: "typescript".to_owned(),
                    role: "CliTool".to_owned(),
                    ..Default::default()
                }),
            )
            .with_path("web-shell"),
        );
        let (react_root, _) = graph.add_node_or_get(
            GraphNode::new(
                "ep:web-shell:root",
                "Root",
                NodeData::EntryPoint(ce_ontology::EntryPointProps {
                    kind: "react_root".to_owned(),
                    ..Default::default()
                }),
            )
            .with_path("web-shell/src/index.tsx"),
        );
        let (react_dom, _) = graph.add_node_or_get(GraphNode::new(
            "pkg:react-dom",
            "react-dom",
            NodeData::Package(PackageProps::default()),
        ));
        graph.add_edge(shell_app, react_root, RelationshipKind::HasEntrypoint, EdgeData::None);
        graph.add_edge(shell_app, react_dom, RelationshipKind::DependsOn, EdgeData::None);

        let mut scratch = AnalysisScratch::default();
        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut graph,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        AttributionPass.run(&mut ctx);

        assert!(
            graph
                .nodes_of_kind(NodeKind::App)
                .into_iter()
                .any(|idx| graph.node(idx).name == "sub-driver"),
            "sub-app with vite_config entrypoint must be attributed as App"
        );
        assert!(
            graph
                .nodes_of_kind(NodeKind::App)
                .into_iter()
                .any(|idx| graph.node(idx).name == "web-shell"),
            "frontend app with react-dom + react_root + helper bin must be attributed as App"
        );
    }
}
