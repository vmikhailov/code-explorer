//! Stage 5.8: Pure graph-topological architectural layer classification for `Project` nodes.
//!
//! Zero repository-specific strings — uses strictly `is_test`, exposed endpoints, UI component
//! `Renders` edges, database links, and inbound/outbound project dependency topology.

use ce_ontology::domain_enums::ProjectRole;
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
        let mut projs_with_prod_endpoints: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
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
                let ep_is_non_prod = ctx.graph.owner_file(idx).is_some_and(|f| {
                    matches!(ctx.graph.data(f), NodeData::File(fp) if fp.is_test)
                        || ctx
                            .graph
                            .node(f)
                            .path
                            .as_deref()
                            .or(ctx.graph.node(f).file_path.as_deref())
                            .is_some_and(|fp| {
                                ce_semantics::is_generic_test_dir(fp)
                                    || ce_semantics::is_docs_or_example_dir(fp)
                            })
                });
                if !ep_is_non_prod {
                    projs_with_prod_endpoints.insert(p);
                }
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
        let mut projs_with_non_infra_code: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        let mut projs_with_infra_files: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        let mut projs_with_docs_files: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        let mut projs_with_script_files: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        for fidx in ctx.graph.nodes_of_kind(NodeKind::File) {
            if let NodeData::File(fp) = ctx.graph.data(fidx)
                && let Some(lang) = fp.language.as_deref()
                && let Some(p) = ctx.graph.owner_project(fidx)
            {
                projs_with_owned_code.insert(p);
                if ce_semantics::lexicon::is_infra_ecosystem(lang) {
                    projs_with_infra_files.insert(p);
                } else if ce_semantics::lexicon::is_docs_ecosystem(lang) {
                    projs_with_docs_files.insert(p);
                } else if ce_semantics::lexicon::is_script_ecosystem(lang) {
                    projs_with_script_files.insert(p);
                } else {
                    projs_with_non_infra_code.insert(p);
                }
            }
        }
        let mut projs_with_cloud_resources: rustc_hash::FxHashSet<crate::graph::NodeIdx> =
            rustc_hash::FxHashSet::default();
        for cidx in ctx.graph.nodes_of_kind(NodeKind::CloudResource) {
            if let Some(p) = ctx.graph.owner_project(cidx) {
                projs_with_cloud_resources.insert(p);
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
            let is_sample_or_example_proj = !proj_path.is_empty()
                && ce_semantics::is_sample_or_example_dir(&proj_path)
                && !projs_with_endpoints.contains(&pidx);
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
            let mut has_lib_packaging_entrypoint = false;
            let mut has_service_bootstrap = false;
            let mut has_worker_activity = false;
            let mut has_worker_pkg = false;
            let mut has_web_pkg = false;
            let mut has_standalone_web_pkg = false;
            let mut has_job_node = false;
            let mut has_frontend_pkg = false;
            let mut has_docs_pkg = false;
            let mut has_infra_pkg = false;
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
                                if ce_semantics::lexicon::is_library_packaging_kind(&ep.kind) {
                                    has_lib_packaging_entrypoint = true;
                                }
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
                            let pkg_nm = &ctx.graph.node(e.to).name;
                            if ce_semantics::lexicon::is_docs_package(pkg_nm) {
                                has_docs_pkg = true;
                            }
                            if ce_semantics::lexicon::is_infra_package(pkg_nm) {
                                has_infra_pkg = true;
                            }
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

            let has_cloud_resources = projs_with_cloud_resources.contains(&pidx);
            let is_sourceless_meta = is_sourceless_meta_project(
                ctx.graph,
                pidx,
                projs_with_owned_code.contains(&pidx) || has_cloud_resources,
                exposes_endpoints,
                has_entrypoint,
                uses_db,
            );
            if is_sourceless_meta
                && let NodeData::Project(p) = ctx.graph.data_mut(pidx)
            {
                p.is_aggregator = true;
            }

            let proj_snapshot = match ctx.graph.data(pidx) {
                NodeData::Project(p) => Some(p.clone()),
                _ => None,
            };
            let mut non_runtime_role: Option<ProjectRole> = None;
            if let Some(ref props) = proj_snapshot
                && !props.is_aggregator
                && !is_sourceless_meta
            {
                let lower = ctx.graph.node(pidx).name.to_ascii_lowercase();
                let manifest_role_enum = ProjectRole::from_label(props.role.as_str());
                let is_docs_eco = ce_semantics::lexicon::is_docs_ecosystem(&props.ecosystem)
                    || ce_semantics::lexicon::is_docs_ecosystem(&props.project_type);
                let is_infra_eco = ce_semantics::lexicon::is_infra_ecosystem(&props.ecosystem)
                    || ce_semantics::lexicon::is_infra_ecosystem(&props.project_type);
                let is_script_eco = ce_semantics::lexicon::is_script_ecosystem(&props.ecosystem)
                    || ce_semantics::lexicon::is_script_ecosystem(&props.project_type);
                let has_code = projs_with_non_infra_code.contains(&pidx);
                let has_infra_only =
                    (projs_with_infra_files.contains(&pidx) || has_cloud_resources) && !has_code;
                let has_docs_only = projs_with_docs_files.contains(&pidx)
                    && !has_code
                    && !projs_with_infra_files.contains(&pidx)
                    && !projs_with_script_files.contains(&pidx);
                let has_script_only = projs_with_script_files.contains(&pidx)
                    && !has_code
                    && !projs_with_infra_files.contains(&pidx);
                let is_docs_proj_name = !has_http_endpoints
                    && !has_service_bootstrap
                    && !has_worker_activity
                    && ce_semantics::lexicon::is_docs_project(&proj_path, &lower);
                let is_script_proj_name = !has_http_endpoints
                    && !has_service_bootstrap
                    && !has_worker_activity
                    && !has_ui_renders
                    && in_proj_deps == 0
                    && ce_semantics::lexicon::is_script_project(&proj_path, &lower);

                non_runtime_role = if manifest_role_enum == Some(ProjectRole::Docs)
                    || is_docs_eco
                    || (has_docs_pkg
                        && !has_http_endpoints
                        && !has_service_bootstrap
                        && !has_worker_activity)
                    || (is_docs_proj_name && !uses_db && !has_exec_entrypoint)
                    || (has_docs_only && !has_http_endpoints && !has_service_bootstrap)
                {
                    Some(ProjectRole::Docs)
                } else if manifest_role_enum == Some(ProjectRole::Infra)
                    || is_infra_eco
                    || (has_infra_pkg && !has_http_endpoints && !has_service_bootstrap)
                    || (has_infra_only
                        && !has_http_endpoints
                        && !has_service_bootstrap
                        && !has_worker_activity
                        && !has_ui_renders)
                {
                    Some(ProjectRole::Infra)
                } else if manifest_role_enum == Some(ProjectRole::Script)
                    || is_script_eco
                    || is_script_proj_name
                    || (has_script_only
                        && !has_http_endpoints
                        && !has_service_bootstrap
                        && !has_worker_activity
                        && !has_ui_renders
                        && in_proj_deps == 0)
                {
                    Some(ProjectRole::Script)
                } else {
                    None
                };
            }

            let layer = if non_runtime_role.is_some() {
                ProjectLayer::Other
            } else if has_http_endpoints || has_service_bootstrap || has_worker_activity {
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

            if let Some(nr) = non_runtime_role {
                let is_legacy_infra_svc = nr == ProjectRole::Infra
                    && proj_snapshot
                        .as_ref()
                        .is_some_and(|pr| {
                            ce_semantics::typed_bridge::is_infra_service_ecosystem(&pr.ecosystem)
                        });
                let label = nr.as_str();
                if let NodeData::Project(p) = ctx.graph.data_mut(pidx) {
                    p.role = label.to_owned();
                    p.primary_role = Some(label.to_owned());
                    p.secondary_roles.clear();
                    p.all_roles = if is_legacy_infra_svc {
                        vec![label.to_owned(), ProjectRole::Service.as_str().to_owned()]
                    } else {
                        vec![label.to_owned()]
                    };
                }
                if is_legacy_infra_svc
                    && let Some(ss) = sem_struct
                    && let Some(props) = proj_snapshot
                {
                    let orig_name = ctx.graph.node(pidx).name.clone();
                    let lower = orig_name.to_ascii_lowercase();
                    let updated_props = match ctx.graph.data(pidx) {
                        NodeData::Project(p) => p.clone(),
                        _ => props,
                    };
                    let role_id = project_role_id(
                        role_prefix(NodeKind::Service),
                        &lower,
                        ctx.graph.node(pidx).path.as_deref(),
                        name_counts.get(&lower).copied().unwrap_or(0) > 1,
                    );
                    let (ridx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                        role_id,
                        orig_name,
                        NodeData::ProjectRole {
                            role_kind: NodeKind::Service,
                            props: updated_props,
                        },
                    ));
                    if inserted {
                        stats.nodes_added += 1;
                    }
                    if ctx
                        .graph
                        .add_edge(ss, ridx, RelationshipKind::Contains, EdgeData::None)
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                    if ctx
                        .graph
                        .add_edge(ridx, pidx, RelationshipKind::BelongsTo, EdgeData::None)
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
                continue;
            }

            if let Some(ss) = sem_struct
                && let Some(props) = proj_snapshot
                && !props.is_aggregator
                && !is_sourceless_meta
            {
                let orig_name = ctx.graph.node(pidx).name.clone();
                let lower = orig_name.to_ascii_lowercase();
                let pkg_ident = props
                    .package_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&orig_name);
                let is_framework_lib_pkg =
                    ce_semantics::lexicon::is_exact_known_framework_or_db_package(pkg_ident);
                let has_lib_packaging = has_lib_packaging_entrypoint
                    || ce_semantics::lexicon::is_library_packaging_kind(&props.project_type);
                let manifest_role_enum = ProjectRole::from_label(props.role.as_str());
                let is_worker_type =
                    ce_semantics::typed_bridge::is_worker_project_type(&props.project_type);
                let is_docs_or_config_pkg = is_docs_script_or_config_project(&proj_path, &lower);
                let is_lib_without_entrypoint =
                    ce_semantics::typed_bridge::requires_exec_entrypoint_for_workload(
                        &props.ecosystem,
                    ) && !has_exec_entrypoint;
                let resolved_role = if is_docs_or_config_pkg || is_lib_without_entrypoint {
                    ProjectRole::Library
                } else {
                    match manifest_role_enum {
                        Some(ProjectRole::App) => {
                            if in_proj_deps > 0 && !has_http_endpoints && !has_service_bootstrap {
                                ProjectRole::Library
                            } else {
                                ProjectRole::App
                            }
                        }
                        Some(ProjectRole::CliTool) => {
                            if is_framework_lib_pkg && has_lib_packaging {
                                ProjectRole::Library
                            } else if has_web_pkg && has_http_endpoints {
                                ProjectRole::Service
                            } else if has_worker_pkg && !has_http_endpoints {
                                ProjectRole::Worker
                            } else if has_frontend_pkg
                                && has_frontend_entrypoint
                                && !has_http_endpoints
                            {
                                ProjectRole::App
                            } else {
                                ProjectRole::CliTool
                            }
                        }
                        Some(ProjectRole::Worker) => ProjectRole::Worker,
                        Some(ProjectRole::Library) => {
                            let has_prod_http_endpoints = projs_with_prod_endpoints.contains(&pidx);
                            let is_explicit_library = has_lib_packaging || is_framework_lib_pkg;
                            if in_proj_deps == 0
                                && !is_explicit_library
                                && (has_prod_http_endpoints
                                    || (has_standalone_web_pkg
                                        && (has_service_bootstrap || has_exec_entrypoint)))
                            {
                                ProjectRole::Service
                            } else if in_proj_deps == 0
                                && has_ui_renders
                                && !has_http_endpoints
                                && !has_service_bootstrap
                                && (has_frontend_pkg || has_frontend_entrypoint)
                            {
                                ProjectRole::App
                            } else if in_proj_deps == 0 && has_exec_entrypoint {
                                if has_http_endpoints || has_service_bootstrap {
                                    ProjectRole::Service
                                } else if has_worker_activity || has_worker_pkg {
                                    ProjectRole::Worker
                                } else if has_cli_entrypoint {
                                    ProjectRole::CliTool
                                } else {
                                    ProjectRole::Library
                                }
                            } else if in_proj_deps == 0
                                && (has_worker_activity || has_worker_pkg)
                                && !has_http_endpoints
                                && !has_service_bootstrap
                            {
                                ProjectRole::Worker
                            } else {
                                ProjectRole::Library
                            }
                        }
                        Some(ProjectRole::Service) => {
                            if is_worker_type
                                || ((has_job_node || has_worker_pkg || has_worker_activity)
                                    && !has_http_endpoints
                                    && !has_service_bootstrap
                                    && !has_web_pkg)
                            {
                                ProjectRole::Worker
                            } else if in_proj_deps > 0
                                && !has_exec_entrypoint
                                && !has_http_endpoints
                                && !has_service_bootstrap
                                && !has_web_pkg
                            {
                                ProjectRole::Library
                            } else if has_ui_renders
                                && in_proj_deps == 0
                                && !has_http_endpoints
                                && !has_service_bootstrap
                            {
                                ProjectRole::App
                            } else {
                                ProjectRole::Service
                            }
                        }
                        _ => {
                            if in_proj_deps > 0
                                && !has_exec_entrypoint
                                && !has_http_endpoints
                                && !has_service_bootstrap
                                && !has_web_pkg
                            {
                                ProjectRole::Library
                            } else if has_ui_renders
                                && in_proj_deps == 0
                                && !has_http_endpoints
                                && !has_service_bootstrap
                            {
                                ProjectRole::App
                            } else if has_http_endpoints
                                || has_service_bootstrap
                                || (has_web_pkg && has_main_entrypoint)
                            {
                                ProjectRole::Service
                            } else if has_worker_activity
                                || (has_worker_pkg && (has_exec_entrypoint || in_proj_deps == 0))
                            {
                                ProjectRole::Worker
                            } else if has_cli_entrypoint
                                || (has_main_entrypoint
                                    && in_proj_deps == 0
                                    && !has_ui_renders
                                    && ce_semantics::lexicon::is_compiled_binary_ecosystem(
                                        &props.ecosystem,
                                    ))
                            {
                                ProjectRole::CliTool
                            } else {
                                ProjectRole::Library
                            }
                        }
                    }
                };
                if let Some(role_kind) = resolved_role.to_child_node_kind() {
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

    #[test]
    fn docs_infra_script_projects_emit_no_runtime_role_child_nodes() {
        let mut graph = WorkGraph::new();
        let _ = graph.add_node_or_get(GraphNode::new(
            ids::SEMANTIC_STRUCT_ID,
            "SemanticStructure",
            NodeData::SemanticStructure,
        ));

        let (docs_p, _) = graph.add_node_or_get(
            GraphNode::new(
                "proj:docs",
                "acme-docs",
                NodeData::Project(ProjectProps {
                    ecosystem: "js".to_owned(),
                    role: "Library".to_owned(),
                    ..Default::default()
                }),
            )
            .with_path("docs"),
        );
        let (mint, _) = graph.add_node_or_get(GraphNode::new(
            "pkg:mintlify",
            "@mintlify/cli",
            NodeData::Package(PackageProps::default()),
        ));
        graph.add_edge(docs_p, mint, RelationshipKind::DependsOn, EdgeData::None);

        let (infra_p, _) = graph.add_node_or_get(
            GraphNode::new(
                "proj:infra",
                "network-ansible",
                NodeData::Project(ProjectProps {
                    ecosystem: "ansible".to_owned(),
                    ..Default::default()
                }),
            )
            .with_path("infra/network"),
        );

        let (script_p, _) = graph.add_node_or_get(
            GraphNode::new(
                "proj:scripts",
                "repo-scripts",
                NodeData::Project(ProjectProps {
                    ecosystem: "shell".to_owned(),
                    ..Default::default()
                }),
            )
            .with_path("scripts"),
        );

        let (worker_p, _) = graph.add_node_or_get(
            GraphNode::new(
                "proj:worker",
                "mail-worker",
                NodeData::Project(ProjectProps {
                    ecosystem: "python".to_owned(),
                    role: "Library".to_owned(),
                    ..Default::default()
                }),
            )
            .with_path("services/mail-worker"),
        );
        let (celery, _) = graph.add_node_or_get(GraphNode::new(
            "pkg:celery",
            "celery",
            NodeData::Package(PackageProps::default()),
        ));
        graph.add_edge(worker_p, celery, RelationshipKind::DependsOn, EdgeData::None);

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

        for (pidx, expected_role) in [
            (docs_p, "Docs"),
            (infra_p, "Infra"),
            (script_p, "Script"),
        ] {
            let NodeData::Project(p) = graph.data(pidx) else {
                panic!("expected Project node");
            };
            assert_eq!(p.role, expected_role);
            assert_eq!(p.primary_role.as_deref(), Some(expected_role));
            assert_eq!(p.all_roles, vec![expected_role]);
            assert_eq!(p.layer, Some(ProjectLayer::Other));
        }

        assert_eq!(graph.nodes_of_kind(NodeKind::Service).count(), 0);
        assert_eq!(graph.nodes_of_kind(NodeKind::Library).count(), 0);
        assert_eq!(graph.nodes_of_kind(NodeKind::App).count(), 0);
        assert_eq!(graph.nodes_of_kind(NodeKind::CliTool).count(), 0);
        assert!(
            graph
                .nodes_of_kind(NodeKind::Worker)
                .into_iter()
                .any(|idx| graph.node(idx).name == "mail-worker"),
            "standalone celery worker should be promoted to Worker"
        );
    }
}
