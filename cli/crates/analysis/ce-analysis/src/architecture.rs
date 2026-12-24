//! Architecture map (`overview`) and project dependency analysis.

use std::collections::{BTreeMap, BTreeSet};

use ce_ontology::{NodeKind, RelationshipKind, PROJECT_ROLE_KINDS};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::Result;
use crate::helpers::{
    classify_project_layer, contains_ascii_ignore_case, is_build_dependency, normalize_slashes,
};
use crate::models::{
    ArchitectureMapReport, DependencyScope, GraphMetadataReport, NodeUsageEntry, NodeUsagesReport,
    ProjectArchitectureEntry, ProjectDependenciesReport, ProjectDependencyEdge,
    ProjectDependencySummary, WorkspaceStats,
};
use crate::service::{val_bool, val_i64, val_str, AnalysisService};

impl<'a> AnalysisService<'a> {
    /// `get_architecture_map`: flat `overview` inventory of projects, languages,
    /// layers, dependencies, databases, ingress, and egress.
    pub fn architecture_map(&self, project_filter: Option<&str>) -> Result<ArchitectureMapReport> {
        let (total_nodes, _) = self.store.get_graph_counts()?;

        // Workspace metadata
        let ws_res = self.store.query_workspace_meta()?;
        let (workspace, ws_path) = if let Some(row) = ws_res.rows.first() {
            (
                val_str(&row[0]).to_string(),
                normalize_slashes(val_str(&row[1])).into_owned(),
            )
        } else {
            (String::new(), String::new())
        };

        // File count
        let total_files = self.store.query_node_count_by_kind(NodeKind::File)?;

        // Query concrete workload/module kinds first (C# materialized workload nodes);
        // fall back to `NodeKind::Project` when workload nodes are absent OR when
        // project-to-project dependencies are attached to `Project` nodes (e.g. ce2 scans).
        let mut active_proj_kinds: &[NodeKind] = PROJECT_ROLE_KINDS;
        let mut proj_res = self.store.query_projects_by_kinds(active_proj_kinds)?;
        let mut dep_res = self
            .store
            .query_edges_between_kinds(RelationshipKind::DependsOn, active_proj_kinds)?;
        if proj_res.is_empty() || dep_res.is_empty() {
            let raw_proj_res = self.store.query_projects_by_kinds(&[NodeKind::Project])?;
            let raw_dep_res = self
                .store
                .query_edges_between_kinds(RelationshipKind::DependsOn, &[NodeKind::Project])?;
            if proj_res.is_empty() || !raw_dep_res.is_empty() {
                active_proj_kinds = &[NodeKind::Project];
                proj_res = raw_proj_res;
                dep_res = raw_dep_res;
            }
        }

        let filter_trimmed = project_filter.map(str::trim).filter(|s| !s.is_empty());

        struct ProjMeta {
            id: String,
            name: String,
            language: String,
            path: String,
        }

        let mut all_projects_by_nid: FxHashMap<i64, ProjMeta> =
            FxHashMap::with_capacity_and_hasher(proj_res.len(), Default::default());
        let mut selected_nids: FxHashSet<i64> =
            FxHashSet::with_capacity_and_hasher(proj_res.len(), Default::default());

        for row in &proj_res.rows {
            let nid = val_i64(&row[0]);
            let id = val_str(&row[1]).to_string();
            let name = val_str(&row[2]).to_string();
            let language = val_str(&row[3]).to_string();
            let path = normalize_slashes(val_str(&row[4])).into_owned();

            let matches = match filter_trimmed {
                Some(f) => contains_ascii_ignore_case(&name, &f.to_ascii_lowercase()),
                None => true,
            };
            if matches {
                selected_nids.insert(nid);
            }
            all_projects_by_nid.insert(
                nid,
                ProjMeta {
                    id,
                    name,
                    language,
                    path,
                },
            );
        }

        // Project-to-project DEPENDS_ON edges (already queried during kind selection)
        let total_project_dependencies = dep_res.len() as u64;

        let mut deps_by_nid: FxHashMap<i64, BTreeSet<String>> = FxHashMap::default();
        for row in &dep_res.rows {
            let from_nid = val_i64(&row[0]);
            let to_nid = val_i64(&row[1]);
            if selected_nids.contains(&from_nid)
                && let Some(target) = all_projects_by_nid.get(&to_nid)
            {
                deps_by_nid
                    .entry(from_nid)
                    .or_default()
                    .insert(target.name.clone());
            }
        }

        // Databases & external services
        let db_res = self.store.query_named_nodes_by_kind(NodeKind::Database)?;
        let mut all_databases = BTreeSet::new();
        let mut db_nodes: Vec<(String, String)> = Vec::with_capacity(db_res.len());
        for row in &db_res.rows {
            let db_id = val_str(&row[0]).to_string();
            let db_name = val_str(&row[1]).to_string();
            if !db_name.is_empty() {
                all_databases.insert(db_name.clone());
                db_nodes.push((db_id, db_name));
            }
        }

        let es_res = self
            .store
            .query_named_nodes_by_kind(NodeKind::ExternalService)?;
        let mut all_external_services = BTreeSet::new();
        for row in &es_res.rows {
            let es_name = val_str(&row[1]);
            if !es_name.is_empty()
                && es_name != "ArbitraryInternetResource"
                && !is_unresolved_external_name(es_name)
            {
                all_external_services.insert(es_name.to_string());
            }
        }

        // Ingress (Endpoint, EntryPoint, Ingress) and Egress (ExternalService) contained in projects
        let ingress_res = self.store.query_project_edge_targets(
            &[
                RelationshipKind::Contains,
                RelationshipKind::Exposes,
                RelationshipKind::ExposesEndpoint,
            ],
            active_proj_kinds,
            &[NodeKind::Endpoint, NodeKind::EntryPoint, NodeKind::Ingress],
        )?;
        let mut ingress_by_nid: FxHashMap<i64, BTreeSet<String>> = FxHashMap::default();
        for row in &ingress_res.rows {
            let from_nid = val_i64(&row[0]);
            if selected_nids.contains(&from_nid) {
                ingress_by_nid
                    .entry(from_nid)
                    .or_default()
                    .insert(val_str(&row[1]).to_string());
            }
        }

        let egress_res = self.store.query_project_edge_targets(
            &[
                RelationshipKind::Contains,
                RelationshipKind::ServiceCall,
                RelationshipKind::UsesApi,
            ],
            active_proj_kinds,
            &[NodeKind::ExternalService],
        )?;
        let mut egress_by_nid: FxHashMap<i64, BTreeSet<String>> = FxHashMap::default();
        for row in &egress_res.rows {
            let from_nid = val_i64(&row[0]);
            let target_name = val_str(&row[1]);
            if selected_nids.contains(&from_nid)
                && target_name != "ArbitraryInternetResource"
                && !is_unresolved_external_name(target_name)
            {
                egress_by_nid
                    .entry(from_nid)
                    .or_default()
                    .insert(target_name.to_string());
            }
        }

        let db_edge_res = self.store.query_project_edge_targets(
            &[
                RelationshipKind::UsesDb,
                RelationshipKind::QueriesDb,
                RelationshipKind::Contains,
            ],
            active_proj_kinds,
            &[NodeKind::Database],
        )?;
        let mut dbs_by_nid: FxHashMap<i64, BTreeSet<String>> = FxHashMap::default();
        for row in &db_edge_res.rows {
            let from_nid = val_i64(&row[0]);
            if selected_nids.contains(&from_nid) {
                dbs_by_nid
                    .entry(from_nid)
                    .or_default()
                    .insert(val_str(&row[1]).to_string());
            }
        }

        // Read persisted Project properties (`layer`, `is_test`, `role`, `primary_role`, `project_type`, `is_library`)
        // from the graph instead of guessing layers from project names/paths.
        struct PersistedProjProps {
            layer: String,
            is_test: bool,
            role: String,
            primary_role: String,
            project_type: String,
            is_library: bool,
            is_aggregator: bool,
        }
        let mut props_by_nid: FxHashMap<i64, PersistedProjProps> = FxHashMap::default();
        const ALL_MODULE_PROP_KINDS: &[NodeKind] = &[
            NodeKind::Project,
            NodeKind::Service,
            NodeKind::App,
            NodeKind::Worker,
            NodeKind::CliTool,
            NodeKind::Library,
            NodeKind::SharedLibrary,
            NodeKind::Test,
            NodeKind::TestSuite,
        ];
        if let Ok(props_res) = self
            .store
            .query_project_architecture_props(ALL_MODULE_PROP_KINDS)
        {
            for row in &props_res.rows {
                let nid = val_i64(&row[0]);
                if nid <= 0 {
                    continue;
                }
                let label = val_str(&row[7]);
                let label_kind = NodeKind::from_label(label);
                let role = val_str(&row[3]).to_string();
                let primary_role = val_str(&row[4]).to_string();
                let is_test = val_bool(&row[2])
                    || matches!(label_kind, Some(NodeKind::Test | NodeKind::TestSuite));
                let is_library = val_bool(&row[6])
                    || matches!(label_kind, Some(NodeKind::Library | NodeKind::SharedLibrary))
                    || matches!(
                        NodeKind::from_label(&role),
                        Some(NodeKind::Library | NodeKind::SharedLibrary)
                    )
                    || matches!(
                        NodeKind::from_label(&primary_role),
                        Some(NodeKind::Library | NodeKind::SharedLibrary)
                    );
                let is_aggregator = row.get(8).is_some_and(val_bool);
                props_by_nid.insert(
                    nid,
                    PersistedProjProps {
                        layer: val_str(&row[1]).to_string(),
                        is_test,
                        role,
                        primary_role,
                        project_type: val_str(&row[5]).to_string(),
                        is_library,
                        is_aggregator,
                    },
                );
            }
        }

        // Assemble sorted project entries
        let mut projects: Vec<ProjectArchitectureEntry> = Vec::with_capacity(selected_nids.len());
        for &nid in &selected_nids {
            if let Some(meta) = all_projects_by_nid.get(&nid) {
                let mut proj_dbs = dbs_by_nid.remove(&nid).unwrap_or_default();
                for (db_id, db_name) in &db_nodes {
                    if db_id.starts_with(&meta.id) {
                        proj_dbs.insert(db_name.clone());
                    }
                }
                let props = props_by_nid.get(&nid);
                if props.is_some_and(|p| {
                    p.is_aggregator || p.project_type.eq_ignore_ascii_case("workspace")
                }) {
                    continue;
                }
                let layer = match props {
                    Some(p) => classify_project_layer(
                        p.is_test,
                        &p.layer,
                        &p.role,
                        &p.primary_role,
                        &p.project_type,
                    )
                    .to_string(),
                    None => ce_ontology::ProjectLayer::Other.label().to_string(),
                };
                let is_library = props.is_some_and(|p| p.is_library)
                    || layer == ce_ontology::ProjectLayer::CoreDomain.label()
                    || meta.path.starts_with("libs/")
                    || meta.path.starts_with("packages/");
                projects.push(ProjectArchitectureEntry {
                    name: meta.name.clone(),
                    language: meta.language.clone(),
                    path: meta.path.clone(),
                    layer,
                    is_library,
                    dependencies: deps_by_nid
                        .remove(&nid)
                        .map(|s| s.into_iter().collect())
                        .unwrap_or_default(),
                    databases: proj_dbs.into_iter().collect(),
                    ingress: ingress_by_nid
                        .remove(&nid)
                        .map(|s| s.into_iter().collect())
                        .unwrap_or_default(),
                    egress: egress_by_nid
                        .remove(&nid)
                        .map(|s| s.into_iter().collect())
                        .unwrap_or_default(),
                });
            }
        }

        projects.sort_by(|a, b| a.name.cmp(&b.name));

        let (databases, external_services) = if filter_trimmed.is_some() {
            let mut scoped_dbs = BTreeSet::new();
            let mut scoped_exts = BTreeSet::new();
            for p in &projects {
                scoped_dbs.extend(p.databases.iter().cloned());
                scoped_exts.extend(p.egress.iter().cloned());
            }
            (
                scoped_dbs.into_iter().collect(),
                scoped_exts.into_iter().collect(),
            )
        } else {
            (
                all_databases.into_iter().collect(),
                all_external_services.into_iter().collect(),
            )
        };

        Ok(ArchitectureMapReport {
            workspace,
            path: ws_path,
            stats: WorkspaceStats {
                total_projects: projects.len(),
                total_files,
                total_nodes,
                total_project_dependencies,
            },
            projects,
            databases,
            external_services,
        })
    }

    /// `get_project_dependencies`: directed project-to-project and package edges,
    /// filtered by `project_filter` and `scope` (`All`, `Runtime`, `Build`).
    pub fn project_dependencies(
        &self,
        project_filter: Option<&str>,
        scope: DependencyScope,
        limit: usize,
    ) -> Result<ProjectDependenciesReport> {
        let effective_limit = limit.clamp(1, 500);
        let mut res = self
            .store
            .query_project_dependencies_by_kinds(&[NodeKind::Project])?;
        if res.is_empty() {
            res = self
                .store
                .query_project_dependencies_by_kinds(PROJECT_ROLE_KINDS)?;
        }

        let filter_trimmed = project_filter.map(str::trim).filter(|s| !s.is_empty());

        if let Some(filter) = filter_trimmed {
            let filter_lower = filter.to_ascii_lowercase();
            let filter_compact: String = filter_lower
                .chars()
                .filter(|&c| c != '-' && c != '_')
                .collect();

            let matches_proj = |name: &str, pkg: &str, raw: &str| -> bool {
                if contains_ascii_ignore_case(name, &filter_lower)
                    || contains_ascii_ignore_case(pkg, &filter_lower)
                    || contains_ascii_ignore_case(raw, &filter_lower)
                {
                    return true;
                }
                let compact: String = name
                    .chars()
                    .filter(|&c| c != '-' && c != '_')
                    .map(|c| c.to_ascii_lowercase())
                    .collect();
                compact.contains(&filter_compact)
            };

            let mut outgoing_by_proj: FxHashMap<String, BTreeSet<String>> = FxHashMap::default();
            let mut incoming_by_proj: FxHashMap<String, BTreeSet<String>> = FxHashMap::default();
            let mut matched_projects: BTreeSet<String> = BTreeSet::new();
            let mut matched_edges: Vec<ProjectDependencyEdge> = Vec::new();
            let mut seen_edges: FxHashSet<(String, String, String)> = FxHashSet::default();

            for row in &res.rows {
                let proj = val_str(&row[0]);
                let dep = val_str(&row[1]);
                let dep_type = val_str(&row[2]);
                let version = val_str(&row[3]);
                let dep_scope = val_str(&row[4]);
                let pkg = val_str(&row[5]);
                let raw = val_str(&row[6]);

                let out_hit = matches_proj(proj, pkg, raw);
                if out_hit {
                    matched_projects.insert(proj.to_string());
                    if matches_scope(dep, dep_type, dep_scope, scope) {
                        outgoing_by_proj
                            .entry(proj.to_string())
                            .or_default()
                            .insert(dep.to_string());
                        if seen_edges.insert((
                            proj.to_string(),
                            dep.to_string(),
                            dep_type.to_string(),
                        )) {
                            matched_edges.push(ProjectDependencyEdge {
                                project: proj.to_string(),
                                dependency: dep.to_string(),
                                dependency_type: dep_type.to_string(),
                                version: version.to_string(),
                                scope: dep_scope.to_string(),
                            });
                        }
                    }
                }

                // Inbound project-to-project dependencies where `dep` matches the filter
                if is_project_kind_label(dep_type) && matches_proj(dep, "", "") {
                    matched_projects.insert(dep.to_string());
                    incoming_by_proj
                        .entry(dep.to_string())
                        .or_default()
                        .insert(proj.to_string());
                    if !out_hit
                        && matches_scope(dep, dep_type, dep_scope, scope)
                        && seen_edges.insert((
                            proj.to_string(),
                            dep.to_string(),
                            dep_type.to_string(),
                        ))
                    {
                        matched_edges.push(ProjectDependencyEdge {
                            project: proj.to_string(),
                            dependency: dep.to_string(),
                            dependency_type: dep_type.to_string(),
                            version: version.to_string(),
                            scope: dep_scope.to_string(),
                        });
                    }
                }
            }

            matched_edges.sort_by(|a, b| {
                a.project
                    .cmp(&b.project)
                    .then_with(|| a.dependency.cmp(&b.dependency))
            });
            let edges_truncated = matched_edges.len() > effective_limit;
            matched_edges.truncate(effective_limit);

            let mut ordered_names: Vec<String> = matched_projects.into_iter().collect();
            ordered_names.sort_by(|a, b| {
                let a_exact = a.eq_ignore_ascii_case(filter);
                let b_exact = b.eq_ignore_ascii_case(filter);
                b_exact.cmp(&a_exact).then_with(|| a.cmp(b))
            });

            let mut total_edges = 0usize;
            let mut projects = Vec::with_capacity(ordered_names.len());
            for proj in ordered_names {
                let out_all: Vec<String> = outgoing_by_proj
                    .remove(&proj)
                    .map(|s| s.into_iter().collect())
                    .unwrap_or_default();
                let in_all: Vec<String> = incoming_by_proj
                    .remove(&proj)
                    .map(|s| s.into_iter().collect())
                    .unwrap_or_default();
                let total_out = out_all.len();
                total_edges += total_out + in_all.len();
                let shown_out: Vec<String> = out_all.into_iter().take(effective_limit).collect();
                let more_out = total_out.saturating_sub(shown_out.len());
                projects.push(ProjectDependencySummary {
                    project: proj,
                    total_outgoing: total_out,
                    more_outgoing: more_out,
                    outgoing_dependencies: shown_out,
                    incoming_dependencies: in_all,
                });
            }

            return Ok(ProjectDependenciesReport {
                total_edges,
                truncated: edges_truncated || projects.iter().any(|p| p.more_outgoing > 0),
                edges: matched_edges,
                projects,
            });
        }

        // Unfiltered flat edge list
        let mut all_edges: Vec<ProjectDependencyEdge> = Vec::new();
        let mut seen: FxHashSet<(String, String, String)> = FxHashSet::default();
        for row in &res.rows {
            let proj = val_str(&row[0]);
            let dep = val_str(&row[1]);
            let dep_type = val_str(&row[2]);
            let version = val_str(&row[3]);
            let dep_scope = val_str(&row[4]);

            if !matches_scope(dep, dep_type, dep_scope, scope) {
                continue;
            }
            if seen.insert((proj.to_string(), dep.to_string(), dep_type.to_string())) {
                all_edges.push(ProjectDependencyEdge {
                    project: proj.to_string(),
                    dependency: dep.to_string(),
                    dependency_type: dep_type.to_string(),
                    version: version.to_string(),
                    scope: dep_scope.to_string(),
                });
            }
        }

        all_edges.sort_by(|a, b| {
            a.project
                .cmp(&b.project)
                .then_with(|| a.dependency.cmp(&b.dependency))
        });

        let total_edges = all_edges.len();
        let truncated = total_edges > effective_limit;
        all_edges.truncate(effective_limit);

        Ok(ProjectDependenciesReport {
            total_edges,
            truncated,
            edges: all_edges,
            projects: Vec::new(),
        })
    }

    /// Returns sorted distinct project/workload names present in the graph.
    pub fn all_projects(&self) -> Result<Vec<String>> {
        let map = self.architecture_map(None)?;
        Ok(map.projects.into_iter().map(|p| p.name).collect())
    }

    /// Returns aggregate node/edge counts for the graph (`get_metadata`).
    pub fn graph_metadata(&self) -> Result<GraphMetadataReport> {
        let (total_nodes, total_edges) = self.store.get_graph_counts()?;
        Ok(GraphMetadataReport {
            total_nodes,
            total_edges,
        })
    }

    /// Lists all inbound/outbound usages targeting `node_id` (`get_node_usages`).
    pub fn node_usages(&self, node_id: &str) -> Result<NodeUsagesReport> {
        let trimmed = node_id.trim();
        if trimmed.is_empty() {
            return Ok(NodeUsagesReport::default());
        }
        let mut params = BTreeMap::new();
        params.insert(
            "raw".to_string(),
            serde_json::Value::String(trimmed.to_ascii_lowercase()),
        );
        let t_res = self.store.execute_cypher(
            "MATCH (t) WHERE toLower(t.id) = $raw OR toLower(coalesce(t.name, '')) = $raw \
             RETURN t.id, coalesce(t.name, t.id), labels(t)[0] LIMIT 1",
            &params,
        )?;
        let Some(trow) = t_res.rows.first() else {
            return Ok(NodeUsagesReport {
                target_id: trimmed.to_string(),
                target_name: trimmed.to_string(),
                target_kind: "Node".to_string(),
                total: 0,
                usages: Vec::new(),
            });
        };
        let target_id = val_str(&trow[0]).to_string();
        let target_name = val_str(&trow[1]).to_string();
        let target_kind = val_str(&trow[2]).to_string();

        let mut eparams = BTreeMap::new();
        eparams.insert("tid".to_string(), serde_json::Value::String(target_id.clone()));
        let in_res = self.store.execute_cypher(
            "MATCH (src)-[r]->(t) WHERE t.id = $tid AND src.id <> $tid \
             RETURN src.id, coalesce(src.name, src.id), labels(src)[0], type(r), \
                    coalesce(src.file_path, src.path, '') LIMIT 150",
            &eparams,
        )?;
        let out_res = self.store.execute_cypher(
            "MATCH (t)-[r]->(dst) WHERE t.id = $tid AND dst.id <> $tid \
             RETURN dst.id, coalesce(dst.name, dst.id), labels(dst)[0], type(r), \
                    coalesce(dst.file_path, dst.path, '') LIMIT 150",
            &eparams,
        )?;

        let mut usages = Vec::new();
        let mut seen = FxHashSet::default();
        for row in in_res.rows.iter().chain(out_res.rows.iter()) {
            let sid = val_str(&row[0]).to_string();
            let sname = val_str(&row[1]).to_string();
            let skind = val_str(&row[2]).to_string();
            let rel = val_str(&row[3]).to_string();
            let fp = normalize_slashes(val_str(&row[4])).into_owned();
            if seen.insert((sid.clone(), rel.clone())) {
                usages.push(NodeUsageEntry {
                    source_id: sid,
                    source_name: sname,
                    source_kind: skind,
                    relationship: rel,
                    file_path: fp,
                });
            }
        }
        let total = usages.len();
        Ok(NodeUsagesReport {
            target_id,
            target_name,
            target_kind,
            total,
            usages,
        })
    }
}

#[inline]
fn matches_scope(dep_name: &str, dep_kind: &str, dep_scope: &str, scope: DependencyScope) -> bool {
    match scope {
        DependencyScope::All => true,
        DependencyScope::Build => is_build_dependency(dep_name, dep_kind, dep_scope),
        DependencyScope::Runtime => !is_build_dependency(dep_name, dep_kind, dep_scope),
    }
}

#[inline]
fn is_project_kind_label(label: &str) -> bool {
    NodeKind::from_label(label)
        .map(|k| k == NodeKind::Project || PROJECT_ROLE_KINDS.contains(&k))
        .unwrap_or(false)
}

#[inline]
fn is_unresolved_external_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed.contains('{')
        || trimmed.contains('}')
        || trimmed.contains("${")
        || trimmed.eq_ignore_ascii_case("unknown-service")
}
