//! Architectural viewpoints (`c1`, `c2`, `c3`, `clusters`, `tiers`, `domain-map`,
//! `bounded-contexts`, `database-map`, `data-flow`, `project-map`) and Mermaid / C4
//! diagram exporter (`DiagramExporter.cs` + `ArchitectureViewEngine.cs`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ce_ontology::{ArchitectureViewKind, DiagramFormat, DiagramType};
use serde::Serialize;
use serde_json::Value;

use crate::clusters::{ClusterBoundaryEdgeDto, PlatformHubDto, WorkspaceClusterDto};
use crate::error::Result;
use crate::helpers::normalize_slashes;
use crate::models::{ArchitectureMapReport, ProjectArchitectureEntry, TableLineageEntry};
use crate::service::AnalysisService;

#[derive(Serialize)]
struct SystemEntryDto<'a> {
    name: &'a str,
    layer: &'a str,
    ingress_count: usize,
    databases: &'a [String],
    external_services: &'a [String],
}

#[derive(Serialize)]
struct SystemContextViewDto<'a> {
    view: &'static str,
    workspace: &'a str,
    systems: Vec<SystemEntryDto<'a>>,
    databases: &'a [String],
    external_services: &'a [String],
}

#[derive(Serialize)]
struct ContainerEntryDto<'a> {
    name: &'a str,
    language: &'a str,
    path: &'a str,
    layer: &'a str,
    depends_on: &'a [String],
    databases: &'a [String],
    egress: &'a [String],
}

#[derive(Serialize)]
struct ServiceFlowViewDto<'a> {
    view: &'static str,
    workspace: &'a str,
    containers: Vec<ContainerEntryDto<'a>>,
}

#[derive(Serialize)]
struct TiersViewDto<'a> {
    view: &'static str,
    workspace: &'a str,
    tiers: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize)]
struct ComponentItemDto {
    name: String,
    project: String,
    file_path: String,
}

#[derive(Serialize)]
struct ComponentMapViewDto<'a> {
    view: &'static str,
    scope: &'a str,
    component_count: usize,
    components: Vec<ComponentItemDto>,
}

#[derive(Serialize)]
struct CqrsMessageItemDto {
    message: String,
    role: String,
    handler: String,
    project: String,
}

#[derive(Serialize)]
struct DomainMapViewDto {
    view: &'static str,
    bounded_contexts: Vec<WorkspaceClusterDto>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    standalone_units: Vec<String>,
    shared_libraries: Option<WorkspaceClusterDto>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    platform_hubs: Vec<PlatformHubDto>,
    context_links: Vec<ClusterBoundaryEdgeDto>,
    cqrs_messages: Vec<CqrsMessageItemDto>,
}

#[derive(Serialize)]
struct ProjectMapModuleDto {
    module: String,
    file_count: usize,
    types: Vec<String>,
}

#[derive(Serialize)]
struct ProjectMapEdgeDto {
    from: String,
    to: String,
    relationship: String,
}

#[derive(Serialize)]
struct ProjectMapViewDto<'a> {
    view: &'static str,
    scope: &'a str,
    module_count: usize,
    modules: Vec<ProjectMapModuleDto>,
    entry_points: Vec<String>,
    edges: Vec<ProjectMapEdgeDto>,
    component_count: usize,
    components: Vec<ComponentItemDto>,
}

#[derive(Serialize)]
struct ClassMapItemDto {
    name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    sub_kind: String,
    project: String,
    file_path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    implements: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    inherits_from: Vec<String>,
}

#[derive(Serialize)]
struct ClassMapViewDto<'a> {
    view: &'static str,
    scope: &'a str,
    class_count: usize,
    classes: Vec<ClassMapItemDto>,
    edges: Vec<ProjectMapEdgeDto>,
}

#[derive(Serialize)]
struct DatabaseNodeDto {
    name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    engine: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    db_type: String,
}

#[derive(Serialize)]
struct DbMappingDto {
    workload: String,
    target: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    target_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    sensitivity: String,
}

#[derive(Serialize)]
struct SharedDbTargetDto {
    target: String,
    shared_by: BTreeSet<String>,
}

#[derive(Serialize)]
struct DatabaseMapViewDto {
    view: &'static str,
    databases: Vec<DatabaseNodeDto>,
    mappings: Vec<DbMappingDto>,
    shared_databases_and_tables: Vec<SharedDbTargetDto>,
}

#[derive(Serialize)]
struct DataFlowViewDto {
    view: &'static str,
    tables_matched: usize,
    tables: Vec<TableLineageEntry>,
}

impl<'a> AnalysisService<'a> {
    /// Projects the architecture into the requested [`ArchitectureViewKind`] as structured JSON/YAML.
    pub fn architecture_view(
        &self,
        view: ArchitectureViewKind,
        project_filter: Option<&str>,
        include_libraries: bool,
    ) -> Result<Value> {
        match view {
            ArchitectureViewKind::Overview
            | ArchitectureViewKind::SystemContext
            | ArchitectureViewKind::ServiceFlow
            | ArchitectureViewKind::Tiers => {
                let base = self.architecture_map(project_filter)?;
                project_base_view(view, &base, include_libraries)
            }
            ArchitectureViewKind::Component => {
                self.build_component_or_project_map_view(view, project_filter)
            }
            ArchitectureViewKind::ProjectMap => self.build_project_map_view(project_filter),
            ArchitectureViewKind::Clusters => {
                let report = self.partition_workspace_clusters(project_filter, 1.0, 0.15, None)?;
                Ok(serde_json::to_value(report)?)
            }
            ArchitectureViewKind::DomainMap | ArchitectureViewKind::BoundedContexts => {
                self.build_domain_or_context_view(view, project_filter)
            }
            ArchitectureViewKind::DatabaseMap => self.build_database_map_view(),
            ArchitectureViewKind::DataFlow => self.build_data_flow_view(project_filter),
        }
    }

    /// Exports an architectural, data-lineage, ER, CQRS, or domain diagram in Mermaid or C4 DSL.
    pub fn export_diagram(
        &self,
        format: DiagramFormat,
        diagram_type: DiagramType,
        project_filter: Option<&str>,
        include_libraries: bool,
    ) -> Result<String> {
        match diagram_type {
            DiagramType::DataLineage => self.export_lineage_mermaid(project_filter),
            DiagramType::ErSchema => self.export_er_mermaid(),
            DiagramType::CqrsPipeline => self.export_cqrs_mermaid(),
            DiagramType::BoundedContexts => self.export_clusters_mermaid(include_libraries),
            DiagramType::DomainServices => self.export_domain_mermaid(include_libraries),
            DiagramType::Architecture => match format {
                DiagramFormat::Mermaid => {
                    self.export_architecture_mermaid(project_filter, include_libraries)
                }
                DiagramFormat::C4 => {
                    self.export_architecture_c4(project_filter, include_libraries)
                }
            },
        }
    }

    fn build_component_or_project_map_view(
        &self,
        view: ArchitectureViewKind,
        scope: Option<&str>,
    ) -> Result<Value> {
        let cypher = build_component_cypher(scope);
        let res = self.store.execute_cypher(&cypher, &BTreeMap::new())?;
        let components: Vec<ComponentItemDto> = res
            .rows
            .iter()
            .map(|r| ComponentItemDto {
                name: row_str(r, 0).to_owned(),
                project: row_str(r, 1).to_owned(),
                file_path: row_str(r, 2).to_owned(),
            })
            .collect();
        let dto = ComponentMapViewDto {
            view: view.as_str(),
            scope: scope.unwrap_or("all"),
            component_count: components.len(),
            components,
        };
        Ok(serde_json::to_value(dto)?)
    }

    fn build_domain_or_context_view(
        &self,
        view: ArchitectureViewKind,
        scope: Option<&str>,
    ) -> Result<Value> {
        let clusters = self.partition_workspace_clusters(scope, 1.0, 0.15, None)?;
        let q = "MATCH (fn:Function)-[r:HANDLES_COMMAND|HANDLES_QUERY|HANDLES_EVENT]->(m:Message) \
                 RETURN m.name, m.role, fn.name, coalesce(fn.project_name, '') LIMIT 200";
        let cqrs_messages: Vec<CqrsMessageItemDto> = self
            .store
            .execute_cypher(q, &BTreeMap::new())
            .map(|r| {
                r.rows
                    .into_iter()
                    .map(|row| CqrsMessageItemDto {
                        message: row_str(&row, 0).to_owned(),
                        role: row_str(&row, 1).to_owned(),
                        handler: row_str(&row, 2).to_owned(),
                        project: row_str(&row, 3).to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let dto = DomainMapViewDto {
            view: view.as_str(),
            bounded_contexts: clusters.clusters,
            standalone_units: clusters.standalone_units,
            shared_libraries: clusters.shared_libraries,
            platform_hubs: clusters.platform_hubs,
            context_links: clusters.boundary_edges,
            cqrs_messages,
        };
        Ok(serde_json::to_value(dto)?)
    }

    fn build_project_map_view(&self, scope: Option<&str>) -> Result<Value> {
        let components = self.load_scoped_components(scope)?;
        let (modules, type_names) = group_components_into_modules(&components);
        let entry_points = self.load_scoped_entry_points(scope);
        let edges = self.load_type_edges(&type_names);
        let dto = ProjectMapViewDto {
            view: ArchitectureViewKind::ProjectMap.as_str(),
            scope: scope.unwrap_or("all"),
            module_count: modules.len(),
            modules,
            entry_points,
            edges,
            component_count: components.len(),
            components,
        };
        Ok(serde_json::to_value(dto)?)
    }

    /// Projects non-test classes/types and their inheritance, implementation, and call edges.
    pub fn build_class_map_view(&self, scope: Option<&str>) -> Result<Value> {
        let (classes, edges) = self.collect_class_map_data(scope)?;
        let dto = ClassMapViewDto {
            view: "class-map",
            scope: scope.unwrap_or("all"),
            class_count: classes.len(),
            classes,
            edges,
        };
        Ok(serde_json::to_value(dto)?)
    }

    /// Exports a Mermaid `classDiagram` for the class-map viewpoint.
    pub fn export_class_map_mermaid(&self, scope: Option<&str>) -> Result<String> {
        let (classes, edges) = self.collect_class_map_data(scope)?;
        let mut sb = String::from("classDiagram\n");
        let mut known = BTreeSet::new();
        for cls in classes.iter().take(120) {
            let id = sanitize_id(&cls.name);
            if known.insert(id.clone()) {
                let _ = writeln!(sb, "  class {id}");
            }
        }
        for edge in edges.iter().take(200) {
            let from = sanitize_id(&edge.from);
            let to = sanitize_id(&edge.to);
            if known.contains(&from) && known.contains(&to) && from != to {
                let arrow = class_diagram_arrow(&edge.relationship);
                let _ = writeln!(sb, "  {from} {arrow} {to} : {}", edge.relationship);
            }
        }
        Ok(sb)
    }

    /// Exports a Mermaid flowchart for the project-map viewpoint (modules, entry points, edges).
    pub fn export_project_map_mermaid(&self, scope: Option<&str>) -> Result<String> {
        let components = self.load_scoped_components(scope)?;
        let (modules, type_names) = group_components_into_modules(&components);
        let edges = self.load_type_edges(&type_names);
        let mut sb = String::from("flowchart TD\n");
        let mut known = BTreeSet::new();
        for m in modules.iter().take(30) {
            let mid = prefixed_id("mod_", &m.module);
            let _ = writeln!(sb, "  subgraph {mid} [\"{}\"]", m.module);
            for ty in m.types.iter().take(20) {
                let tid = prefixed_id("ty_", ty);
                if known.insert(tid.clone()) {
                    let _ = writeln!(sb, "    {tid}[\"{ty}\"]");
                }
            }
            sb.push_str("  end\n");
        }
        for edge in edges.iter().take(150) {
            let from = prefixed_id("ty_", &edge.from);
            let to = prefixed_id("ty_", &edge.to);
            if known.contains(&from) && known.contains(&to) && from != to {
                let _ = writeln!(sb, "  {from} -->|{}| {to}", edge.relationship);
            }
        }
        Ok(sb)
    }

    /// Exports a Mermaid flowchart grouped by architectural layer (`layers` / `tiers`).
    pub fn export_layers_mermaid(
        &self,
        project_filter: Option<&str>,
        include_libraries: bool,
    ) -> Result<String> {
        let base = self.architecture_map(project_filter)?;
        let mut projs: Vec<&ProjectArchitectureEntry> = base
            .projects
            .iter()
            .filter(|p| include_libraries || !is_library_layer_or_path(p))
            .collect();
        if projs.is_empty() && !base.projects.is_empty() {
            projs = base.projects.iter().collect();
        }
        let mut by_layer: BTreeMap<&str, Vec<&ProjectArchitectureEntry>> = BTreeMap::new();
        for p in &projs {
            by_layer.entry(p.layer.as_str()).or_default().push(p);
        }
        let mut sb = String::from("flowchart TD\n");
        let mut known = BTreeSet::new();
        for (layer, items) in by_layer {
            let lid = prefixed_id("layer_", layer);
            let _ = writeln!(sb, "  subgraph {lid} [\"{layer}\"]");
            for p in items {
                let pid = prefixed_id("proj_", &p.name);
                known.insert(pid.clone());
                let _ = writeln!(sb, "    {pid}[\"{} ({})\"]", p.name, p.language);
            }
            sb.push_str("  end\n");
        }
        append_mermaid_edges(&mut sb, &known, &projs);
        Ok(sb)
    }

    /// Exports a Mermaid flowchart of workloads mapped to databases and owned tables.
    pub fn export_database_map_mermaid(&self) -> Result<String> {
        let (dbs, mappings, _) = self.collect_database_map_data();
        let mut sb = String::from("flowchart LR\n");
        let mut emitted = BTreeSet::new();
        for db in &dbs {
            let did = prefixed_id("db_", &db.name);
            if emitted.insert(did.clone()) {
                let _ = writeln!(sb, "  {did}[(\"{}\")]", db.name);
            }
        }
        for m in &mappings {
            let wid = prefixed_id("wk_", &m.workload);
            let tid = prefixed_id("db_", &m.target);
            if emitted.insert(wid.clone()) {
                let _ = writeln!(sb, "  {wid}[\"{}\"]", m.workload);
            }
            if emitted.insert(tid.clone()) {
                let _ = writeln!(sb, "  {tid}[(\"{}\")]", m.target);
            }
            let _ = writeln!(sb, "  {wid} --> {tid}");
        }
        Ok(sb)
    }

    fn load_scoped_components(&self, scope: Option<&str>) -> Result<Vec<ComponentItemDto>> {
        let cypher = build_component_cypher(scope);
        let res = self.store.execute_cypher(&cypher, &BTreeMap::new())?;
        Ok(res
            .rows
            .iter()
            .map(|r| ComponentItemDto {
                name: row_str(r, 0).to_owned(),
                project: row_str(r, 1).to_owned(),
                file_path: normalize_slashes(row_str(r, 2)).into_owned(),
            })
            .collect())
    }

    fn load_scoped_entry_points(&self, scope: Option<&str>) -> Vec<String> {
        let q = "MATCH (e) WHERE (e:Endpoint OR e:EntryPoint) \
                 RETURN e.name, coalesce(e.file_path, e.path, '') LIMIT 200";
        let needle = scope.map(|s| s.trim().to_ascii_lowercase());
        let Ok(res) = self.store.execute_cypher(q, &BTreeMap::new()) else {
            return Vec::new();
        };
        let mut out = BTreeSet::new();
        for row in &res.rows {
            let name = row_str(row, 0);
            let path = row_str(row, 1);
            if name.is_empty() {
                continue;
            }
            if let Some(ref f) = needle
                && !f.is_empty()
                && !path.to_ascii_lowercase().contains(f)
                && !name.to_ascii_lowercase().contains(f)
            {
                continue;
            }
            out.insert(name.to_owned());
        }
        out.into_iter().collect()
    }

    fn load_type_edges(&self, allowed_types: &BTreeSet<String>) -> Vec<ProjectMapEdgeDto> {
        let mut seen = BTreeSet::new();
        let mut edges = Vec::new();
        let q_rel = "MATCH (a:Type)-[r:IMPLEMENTS|INHERITS_FROM|USES_TYPE]->(b:Type) \
                     RETURN a.name, b.name, type(r) LIMIT 400";
        if let Ok(res) = self.store.execute_cypher(q_rel, &BTreeMap::new()) {
            append_filtered_type_edges(&res.rows, None, allowed_types, &mut seen, &mut edges);
        }
        let q_calls = "MATCH (a:Type)-[:HAS_METHOD]->(:Function)-[:CALLS]->(:Function)<-[:HAS_METHOD]-(b:Type) \
                       WHERE a.id <> b.id RETURN DISTINCT a.name, b.name LIMIT 400";
        if let Ok(res) = self.store.execute_cypher(q_calls, &BTreeMap::new()) {
            append_filtered_type_edges(&res.rows, Some("CALLS"), allowed_types, &mut seen, &mut edges);
        }
        edges
    }

    fn collect_class_map_data(
        &self,
        scope: Option<&str>,
    ) -> Result<(Vec<ClassMapItemDto>, Vec<ProjectMapEdgeDto>)> {
        let cypher = build_class_cypher(scope);
        let res = self.store.execute_cypher(&cypher, &BTreeMap::new())?;
        let mut type_names = BTreeSet::new();
        let mut raw_classes = Vec::with_capacity(res.rows.len());
        for row in &res.rows {
            let name = row_str(row, 0);
            if name.is_empty() {
                continue;
            }
            type_names.insert(name.to_owned());
            raw_classes.push((
                name.to_owned(),
                row_str(row, 1).to_owned(),
                row_str(row, 2).to_owned(),
                normalize_slashes(row_str(row, 3)).into_owned(),
            ));
        }
        let edges = self.load_type_edges(&type_names);
        let mut impls_by: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut inherits_by: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for e in &edges {
            if e.relationship == "IMPLEMENTS" {
                impls_by.entry(e.from.clone()).or_default().insert(e.to.clone());
            } else if e.relationship == "INHERITS_FROM" {
                inherits_by.entry(e.from.clone()).or_default().insert(e.to.clone());
            }
        }
        let classes = raw_classes
            .into_iter()
            .map(|(name, sub_kind, project, file_path)| ClassMapItemDto {
                implements: impls_by
                    .remove(&name)
                    .map(|s| s.into_iter().collect())
                    .unwrap_or_default(),
                inherits_from: inherits_by
                    .remove(&name)
                    .map(|s| s.into_iter().collect())
                    .unwrap_or_default(),
                name,
                sub_kind,
                project,
                file_path,
            })
            .collect();
        Ok((classes, edges))
    }

    fn collect_database_map_data(
        &self,
    ) -> (Vec<DatabaseNodeDto>, Vec<DbMappingDto>, Vec<SharedDbTargetDto>) {
        let db_q = "MATCH (d:Database) RETURN d.name, coalesce(d.engine, ''), coalesce(d.db_type, '') LIMIT 200";
        let databases: Vec<DatabaseNodeDto> = self
            .store
            .execute_cypher(db_q, &BTreeMap::new())
            .map(|r| {
                r.rows
                    .into_iter()
                    .filter_map(|row| {
                        let name = row_str(&row, 0);
                        if name.is_empty() {
                            return None;
                        }
                        Some(DatabaseNodeDto {
                            name: name.to_owned(),
                            engine: row_str(&row, 1).to_owned(),
                            db_type: row_str(&row, 2).to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let q = "MATCH (w)-[:USES_DB|OWNS|QUERIES_DB|READS_FROM|WRITES_TO]->(d) WHERE (d:Database OR d:Table) \
                 RETURN w.name, labels(w), d.name, labels(d), coalesce(d.sensitivity, '') LIMIT 500";
        let rows = self
            .store
            .execute_cypher(q, &BTreeMap::new())
            .map(|r| r.rows)
            .unwrap_or_default();
        let mut by_target: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut mappings = Vec::new();
        for row in rows {
            let workload = row_str(&row, 0);
            let target = row_str(&row, 2);
            let target_kind = first_label_str(row.get(3));
            let sens = row_str(&row, 4);
            if !workload.is_empty()
                && !target.is_empty()
                && seen.insert((workload.to_owned(), target.to_owned()))
            {
                by_target
                    .entry(target.to_owned())
                    .or_default()
                    .insert(workload.to_owned());
                mappings.push(DbMappingDto {
                    workload: workload.to_owned(),
                    target: target.to_owned(),
                    target_kind: target_kind.to_owned(),
                    sensitivity: sens.to_owned(),
                });
            }
        }
        let shared_databases_and_tables: Vec<SharedDbTargetDto> = by_target
            .into_iter()
            .filter(|(_, owners)| owners.len() > 1)
            .map(|(target, shared_by)| SharedDbTargetDto { target, shared_by })
            .collect();
        (databases, mappings, shared_databases_and_tables)
    }

    fn build_database_map_view(&self) -> Result<Value> {
        let (databases, mappings, shared_databases_and_tables) = self.collect_database_map_data();
        let dto = DatabaseMapViewDto {
            view: ArchitectureViewKind::DatabaseMap.as_str(),
            databases,
            mappings,
            shared_databases_and_tables,
        };
        Ok(serde_json::to_value(dto)?)
    }

    fn build_data_flow_view(&self, scope: Option<&str>) -> Result<Value> {
        let lineage = self.inspect_data_lineage(scope.unwrap_or("*"))?;
        let dto = DataFlowViewDto {
            view: ArchitectureViewKind::DataFlow.as_str(),
            tables_matched: lineage.tables_matched,
            tables: lineage.tables,
        };
        Ok(serde_json::to_value(dto)?)
    }

    fn export_architecture_mermaid(
        &self,
        project_filter: Option<&str>,
        include_libraries: bool,
    ) -> Result<String> {
        let base = self.architecture_map(project_filter)?;
        let mut projs: Vec<&ProjectArchitectureEntry> = base
            .projects
            .iter()
            .filter(|p| include_libraries || !is_library_layer_or_path(p))
            .collect();
        if projs.is_empty() && !base.projects.is_empty() {
            projs = base.projects.iter().collect();
        }
        let mut sb = String::from("flowchart TD\n");
        let mut known_ids = BTreeSet::new();
        append_mermaid_nodes(&mut sb, &mut known_ids, &projs, &base);
        append_mermaid_edges(&mut sb, &known_ids, &projs);
        Ok(sb)
    }

    fn export_architecture_c4(
        &self,
        project_filter: Option<&str>,
        include_libraries: bool,
    ) -> Result<String> {
        let base = self.architecture_map(project_filter)?;
        let mut projs: Vec<&ProjectArchitectureEntry> = base
            .projects
            .iter()
            .filter(|p| include_libraries || !is_library_layer_or_path(p))
            .collect();
        if projs.is_empty() && !base.projects.is_empty() {
            projs = base.projects.iter().collect();
        }
        let mut sb = String::from("C4Container\n");
        let _ = writeln!(sb, "  title Container Diagram for {}", base.workspace);
        let mut known_ids = BTreeSet::new();
        append_c4_containers(&mut sb, &mut known_ids, &projs, &base);
        append_c4_rels(&mut sb, &known_ids, &projs);
        Ok(sb)
    }

    fn export_lineage_mermaid(&self, filter: Option<&str>) -> Result<String> {
        let mut sb = String::from("flowchart LR\n");
        let filter_low = filter
            .map(str::trim)
            .filter(|f| !f.is_empty() && *f != "*")
            .map(str::to_ascii_lowercase);

        let mut entities: BTreeMap<String, String> = BTreeMap::new();
        let mut tables: BTreeMap<String, String> = BTreeMap::new();
        let mut edges: BTreeSet<String> = BTreeSet::new();

        // 1. ORM entity mappings: (Type)-[:PERSISTED_IN]->(Table) and (Table)-[:IMPLEMENTED_BY]->(Type)
        let orm_res = self.store.execute_cypher(
            "MATCH (e:Type)-[:PERSISTED_IN]->(t:Table) \
             RETURN e.id, e.name, t.id, t.name LIMIT 1500",
            &BTreeMap::new(),
        )?;
        let impl_res = self.store.execute_cypher(
            "MATCH (t:Table)-[:IMPLEMENTED_BY]->(e:Type) \
             RETURN e.id, e.name, t.id, t.name LIMIT 1500",
            &BTreeMap::new(),
        )?;
        for row in orm_res.rows.iter().chain(impl_res.rows.iter()) {
            let eid = row_str(row, 0);
            let ename = row_str(row, 1);
            let tid = row_str(row, 2);
            let tname = row_str(row, 3);
            if ename.is_empty() || tname.is_empty() {
                continue;
            }
            if let Some(ref fl) = filter_low
                && !tname.to_ascii_lowercase().contains(fl)
                && !ename.to_ascii_lowercase().contains(fl)
            {
                continue;
            }
            let e_mid = sanitize_id(eid);
            let t_mid = sanitize_id(tid);
            entities.entry(e_mid.clone()).or_insert_with(|| ename.to_owned());
            tables.entry(t_mid.clone()).or_insert_with(|| tname.to_owned());
            edges.insert(format!("  {e_mid} -->|PERSISTED_IN| {t_mid}"));
        }

        // 2. Direct function reads/writes: (fn:Function)-[r:READS_FROM|WRITES_TO]->(t:Table)
        let rw_res = self.store.execute_cypher(
            "MATCH (fn:Function)-[r:READS_FROM|WRITES_TO]->(t:Table) \
             RETURN fn.id, fn.name, type(r), t.id, t.name LIMIT 2000",
            &BTreeMap::new(),
        )?;
        for row in &rw_res.rows {
            let fid = row_str(row, 0);
            let fname = row_str(row, 1);
            let rtype = row_str(row, 2);
            let tid = row_str(row, 3);
            let tname = row_str(row, 4);
            if fname.is_empty() || tname.is_empty() {
                continue;
            }
            if let Some(ref fl) = filter_low
                && !tname.to_ascii_lowercase().contains(fl)
                && !fname.to_ascii_lowercase().contains(fl)
            {
                continue;
            }
            let f_mid = sanitize_id(fid);
            let t_mid = sanitize_id(tid);
            entities.entry(f_mid.clone()).or_insert_with(|| fname.to_owned());
            tables.entry(t_mid.clone()).or_insert_with(|| tname.to_owned());
            edges.insert(format!("  {f_mid} -->|{rtype}| {t_mid}"));
        }

        if !entities.is_empty() {
            sb.push_str("  subgraph Entities [Entities & Data Accessors]\n");
            for (id, label) in &entities {
                let _ = writeln!(sb, "    {id}[\"{}\"]", escape_mermaid(label));
            }
            sb.push_str("  end\n");
        }
        if !tables.is_empty() {
            sb.push_str("  subgraph Tables [Database Tables]\n");
            for (id, label) in &tables {
                let _ = writeln!(sb, "    {id}[(\"{}\")]", escape_mermaid(label));
            }
            sb.push_str("  end\n");
        }
        for edge in &edges {
            sb.push_str(edge);
            sb.push('\n');
        }
        Ok(sb)
    }

    fn export_er_mermaid(&self) -> Result<String> {
        let mut sb = String::from("erDiagram\n");
        let mut columns_by_table: BTreeMap<String, Vec<ErColumn>> = BTreeMap::new();

        // 1. Explicit `t.columns` metadata on `Table` nodes (if populated).
        let tbl_res = self.store.execute_cypher(
            "MATCH (t:Table) RETURN t.name, t.columns LIMIT 300",
            &BTreeMap::new(),
        )?;
        for row in &tbl_res.rows {
            let tname = row_str(row, 0);
            if tname.is_empty() {
                continue;
            }
            let tid = sanitize_id(tname);
            if let Some(Value::Array(arr)) = row.get(1) {
                let entry = columns_by_table.entry(tid).or_default();
                for item in arr {
                    if let Some(col) = parse_er_column_json(item)
                        && !entry.iter().any(|c| c.name == col.name)
                    {
                        entry.push(col);
                    }
                }
            }
        }

        // 2. ORM entity fallback: derive columns from `(Type)-[:PERSISTED_IN]->(Table)` /
        //    `(Table)-[:IMPLEMENTED_BY]->(Type)` and `(Type)-[:HAS_MEMBER]->(Member)`.
        let mut entity_rows = Vec::new();
        let persisted_res = self.store.execute_cypher(
            "MATCH (e:Type)-[:PERSISTED_IN]->(t:Table) \
             OPTIONAL MATCH (e)-[:HAS_MEMBER]->(m:Member) \
             RETURN t.name, e.name, m.name, coalesce(m.data_type, ''), m.attributes LIMIT 2000",
            &BTreeMap::new(),
        )?;
        entity_rows.extend(persisted_res.rows);
        let impl_res = self.store.execute_cypher(
            "MATCH (t:Table)-[:IMPLEMENTED_BY]->(e:Type) \
             OPTIONAL MATCH (e)-[:HAS_MEMBER]->(m:Member) \
             RETURN t.name, e.name, m.name, coalesce(m.data_type, ''), m.attributes LIMIT 2000",
            &BTreeMap::new(),
        )?;
        entity_rows.extend(impl_res.rows);

        let entity_names: BTreeSet<String> = entity_rows
            .iter()
            .filter_map(|r| {
                let en = row_str(r, 1).trim();
                (!en.is_empty()).then(|| en.to_ascii_lowercase())
            })
            .collect();

        for row in &entity_rows {
            let tname = row_str(row, 0);
            let ename = row_str(row, 1);
            let mname = row_str(row, 2);
            if tname.is_empty() || mname.is_empty() {
                continue;
            }
            let raw_ty = row_str(row, 3);
            if is_entity_navigation_type(raw_ty, &entity_names) {
                continue;
            }
            let attrs = extract_string_array(row.get(4));
            let is_pk = is_pk_member(mname, ename, &attrs);
            let is_fk = !is_pk && is_fk_member(mname, &attrs);
            let tid = sanitize_id(tname);
            let entry = columns_by_table.entry(tid).or_default();
            let col_name = sanitize_id(mname);
            if !entry.iter().any(|c| c.name == col_name) {
                entry.push(ErColumn {
                    data_type: sanitize_er_type(raw_ty),
                    name: col_name,
                    is_pk,
                    is_fk,
                });
            }
        }

        for (table_id, cols) in &columns_by_table {
            if cols.is_empty() {
                continue;
            }
            let _ = writeln!(sb, "  {table_id} {{");
            for col in cols {
                let tag = match (col.is_pk, col.is_fk) {
                    (true, true) => " PK,FK",
                    (true, false) => " PK",
                    (false, true) => " FK",
                    (false, false) => "",
                };
                let _ = writeln!(sb, "    {} {}{}", col.data_type, col.name, tag);
            }
            sb.push_str("  }\n");
        }

        // 3. Foreign-key `REFERENCES` relationships.
        let fk_res = self.store.execute_cypher(
            "MATCH (a:Table)-[r:REFERENCES]->(b:Table) \
             RETURN a.name, b.name, coalesce(r.operation, 'references') LIMIT 300",
            &BTreeMap::new(),
        )?;
        let mut fk_lines = BTreeSet::new();
        for row in &fk_res.rows {
            let a = sanitize_id(row_str_or(row, 0, "T1"));
            let b = sanitize_id(row_str_or(row, 1, "T2"));
            let op = row_str_or(row, 2, "references");
            let label = if op
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                op.to_owned()
            } else {
                format!("\"{}\"", escape_mermaid(op))
            };
            fk_lines.insert(format!("{b} ||--o{{ {a} : {label}"));
        }
        for line in fk_lines {
            let _ = writeln!(sb, "  {line}");
        }
        Ok(sb)
    }

    fn export_cqrs_mermaid(&self) -> Result<String> {
        let mut graph = CqrsMermaidGraph::default();
        self.collect_cqrs_topic_flows(&mut graph)?;
        self.collect_cqrs_message_flows(&mut graph)?;
        Ok(graph.render())
    }

    fn collect_cqrs_topic_flows(&self, g: &mut CqrsMermaidGraph) -> Result<()> {
        let pub_res = self.store.execute_cypher(
            "MATCH (p)-[:PUBLISHES]->(t:Topic) \
             WHERE p:Function OR p:File OR p:Project \
             RETURN p.id, p.name, t.id, t.name, coalesce(t.broker, '') LIMIT 500",
            &BTreeMap::new(),
        )?;
        for row in &pub_res.rows {
            let pid = sanitize_id(row_str(row, 0));
            let pname = row_str(row, 1);
            let tid = sanitize_id(row_str(row, 2));
            let tname = row_str(row, 3);
            let broker = row_str(row, 4);
            if pname.is_empty() || tname.is_empty() {
                continue;
            }
            g.producers.entry(pid.clone()).or_insert_with(|| pname.to_owned());
            g.messages.entry(tid.clone()).or_insert_with(|| format_topic_label(tname, broker));
            g.edges.insert(format!("  {pid} -->|PUBLISHES| {tid}"));
        }

        let sub_res = self.store.execute_cypher(
            "MATCH (c)-[r:CONSUMES|SUBSCRIBES]->(t:Topic) \
             WHERE c:Function OR c:File OR c:Project \
             RETURN c.id, c.name, type(r), t.id, t.name, coalesce(t.broker, '') LIMIT 500",
            &BTreeMap::new(),
        )?;
        for row in &sub_res.rows {
            let cid = sanitize_id(row_str(row, 0));
            let cname = row_str(row, 1);
            let rtype = row_str(row, 2);
            let tid = sanitize_id(row_str(row, 3));
            let tname = row_str(row, 4);
            let broker = row_str(row, 5);
            if cname.is_empty() || tname.is_empty() {
                continue;
            }
            g.messages.entry(tid.clone()).or_insert_with(|| format_topic_label(tname, broker));
            g.consumers.entry(cid.clone()).or_insert_with(|| cname.to_owned());
            g.edges.insert(format!("  {tid} -->|{rtype}| {cid}"));
        }
        Ok(())
    }

    fn collect_cqrs_message_flows(&self, g: &mut CqrsMermaidGraph) -> Result<()> {
        let send_res = self.store.execute_cypher(
            "MATCH (fn:Function)-[r:SENDS_COMMAND|PUBLISHES_EVENT]->(m:Message) \
             RETURN fn.id, fn.name, type(r), m.id, m.name LIMIT 300",
            &BTreeMap::new(),
        )?;
        for row in &send_res.rows {
            let fid = sanitize_id(row_str(row, 0));
            let fname = row_str(row, 1);
            let rtype = row_str(row, 2);
            let mid = sanitize_id(row_str(row, 3));
            let mname = row_str(row, 4);
            if fname.is_empty() || mname.is_empty() {
                continue;
            }
            g.producers.entry(fid.clone()).or_insert_with(|| fname.to_owned());
            g.messages.entry(mid.clone()).or_insert_with(|| mname.to_owned());
            g.edges.insert(format!("  {fid} -->|{rtype}| {mid}"));
        }

        let handle_res = self.store.execute_cypher(
            "MATCH (fn:Function)-[r:HANDLES_COMMAND|HANDLES_QUERY|HANDLES_EVENT]->(m:Message) \
             RETURN m.id, m.name, type(r), fn.id, fn.name LIMIT 300",
            &BTreeMap::new(),
        )?;
        for row in &handle_res.rows {
            let mid = sanitize_id(row_str(row, 0));
            let mname = row_str(row, 1);
            let rtype = row_str(row, 2);
            let fid = sanitize_id(row_str(row, 3));
            let fname = row_str(row, 4);
            if fname.is_empty() || mname.is_empty() {
                continue;
            }
            g.messages.entry(mid.clone()).or_insert_with(|| mname.to_owned());
            g.consumers.entry(fid.clone()).or_insert_with(|| fname.to_owned());
            g.edges.insert(format!("  {mid} -->|{rtype}| {fid}"));
        }
        Ok(())
    }

    fn export_clusters_mermaid(&self, include_libraries: bool) -> Result<String> {
        let report = self.partition_workspace_clusters(None, 1.0, 0.15, None)?;
        let mut sb = String::from("flowchart TD\n");
        let mut known = BTreeSet::new();
        for c in &report.clusters {
            known.insert(c.id.clone());
            append_cluster_mermaid_node(&mut sb, c);
        }
        if include_libraries
            && let Some(ref sl) = report.shared_libraries
        {
            known.insert(sl.id.clone());
            append_cluster_mermaid_node(&mut sb, sl);
        }
        let has_hub_edge = report
            .boundary_edges
            .iter()
            .any(|e| e.from_cluster == "platform-hubs" || e.to_cluster == "platform-hubs");
        if include_libraries && has_hub_edge {
            known.insert("platform-hubs".to_owned());
            let _ = writeln!(
                sb,
                "  cl_platform_hubs[\"Platform Hubs ({} units)\"]",
                report.platform_hubs.len()
            );
        }
        if !report.standalone_units.is_empty() {
            sb.push_str("  subgraph cl_standalone [Standalone Services]\n");
            for unit in report.standalone_units.iter().take(60) {
                let uid = prefixed_id("unit_", unit);
                let _ = writeln!(sb, "    {uid}[\"{}\"]", escape_mermaid(unit));
            }
            sb.push_str("  end\n");
        }
        append_cluster_mermaid_edges(&mut sb, &report.boundary_edges, &known);
        Ok(sb)
    }

    fn export_domain_mermaid(&self, include_libraries: bool) -> Result<String> {
        let base = self.architecture_map(None)?;
        let projs: Vec<&ProjectArchitectureEntry> = base
            .projects
            .iter()
            .filter(|p| include_libraries || !is_library_layer_or_path(p))
            .collect();
        let mut sb = String::from("flowchart TD\n");
        let mut known_ids = BTreeSet::new();
        let services: Vec<&ProjectArchitectureEntry> = projs
            .iter()
            .copied()
            .filter(|p| !is_library_layer_or_path(p))
            .collect();
        let libs: Vec<&ProjectArchitectureEntry> = projs
            .iter()
            .copied()
            .filter(|p| is_library_layer_or_path(p))
            .collect();
        if !services.is_empty() {
            sb.push_str("  subgraph Services [\"Core Services\"]\n");
            for p in &services {
                let id = prefixed_id("proj_", &p.name);
                known_ids.insert(id.clone());
                let _ = writeln!(sb, "    {id}[\"{}\"]", escape_mermaid(&p.name));
            }
            sb.push_str("  end\n");
        }
        if !base.databases.is_empty() {
            sb.push_str("  subgraph Databases [\"Databases\"]\n");
            for db in &base.databases {
                let id = prefixed_id("db_", db);
                known_ids.insert(id.clone());
                let _ = writeln!(sb, "    {id}[(\"{}\")]", escape_mermaid(db));
            }
            sb.push_str("  end\n");
        }
        if !base.external_services.is_empty() {
            sb.push_str("  subgraph External [\"External Systems\"]\n");
            for ext in &base.external_services {
                let id = prefixed_id("ext_", ext);
                known_ids.insert(id.clone());
                let _ = writeln!(sb, "    {id}[\"{}\"]", escape_mermaid(ext));
            }
            sb.push_str("  end\n");
        }
        if include_libraries && !libs.is_empty() {
            sb.push_str("  subgraph Libraries [\"Shared Libraries\"]\n");
            for p in &libs {
                let id = prefixed_id("proj_", &p.name);
                known_ids.insert(id.clone());
                let _ = writeln!(sb, "    {id}[\"{}\"]", escape_mermaid(&p.name));
            }
            sb.push_str("  end\n");
        }
        append_mermaid_edges(&mut sb, &known_ids, &projs);
        Ok(sb)
    }
}

fn project_base_view(
    view: ArchitectureViewKind,
    base: &ArchitectureMapReport,
    include_libraries: bool,
) -> Result<Value> {
    let filtered: Vec<&ProjectArchitectureEntry> = base
        .projects
        .iter()
        .filter(|p| include_libraries || !is_library_layer_or_path(p))
        .collect();
    match view {
        ArchitectureViewKind::SystemContext => {
            let dto = SystemContextViewDto {
                view: view.as_str(),
                workspace: &base.workspace,
                systems: filtered
                    .iter()
                    .map(|p| SystemEntryDto {
                        name: &p.name,
                        layer: &p.layer,
                        ingress_count: p.ingress.len(),
                        databases: &p.databases,
                        external_services: &p.egress,
                    })
                    .collect(),
                databases: &base.databases,
                external_services: &base.external_services,
            };
            Ok(serde_json::to_value(dto)?)
        }
        ArchitectureViewKind::ServiceFlow => {
            let dto = ServiceFlowViewDto {
                view: view.as_str(),
                workspace: &base.workspace,
                containers: filtered
                    .iter()
                    .map(|p| ContainerEntryDto {
                        name: &p.name,
                        language: &p.language,
                        path: &p.path,
                        layer: &p.layer,
                        depends_on: &p.dependencies,
                        databases: &p.databases,
                        egress: &p.egress,
                    })
                    .collect(),
            };
            Ok(serde_json::to_value(dto)?)
        }
        ArchitectureViewKind::Tiers => {
            let mut tiers: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for p in &base.projects {
                tiers.entry(p.layer.clone()).or_default().push(p.name.clone());
            }
            let dto = TiersViewDto {
                view: view.as_str(),
                workspace: &base.workspace,
                tiers,
            };
            Ok(serde_json::to_value(dto)?)
        }
        _ => Ok(serde_json::to_value(base)?),
    }
}

fn build_component_cypher(scope: Option<&str>) -> String {
    let mut cypher = String::from("MATCH (t:Type) WHERE NOT coalesce(t.is_test, false) ");
    append_scope_filter(&mut cypher, scope);
    cypher.push_str(
        "RETURN t.name AS name, coalesce(t.project_name, '') AS project, coalesce(t.file_path, '') AS file LIMIT 300",
    );
    cypher
}

fn build_class_cypher(scope: Option<&str>) -> String {
    let mut cypher = String::from("MATCH (t:Type) WHERE NOT coalesce(t.is_test, false) ");
    append_scope_filter(&mut cypher, scope);
    cypher.push_str(
        "RETURN t.name AS name, coalesce(t.sub_kind, t.kind, '') AS sub_kind, \
         coalesce(t.project_name, '') AS project, coalesce(t.file_path, '') AS file LIMIT 300",
    );
    cypher
}

fn append_scope_filter(cypher: &mut String, scope: Option<&str>) {
    if let Some(sc) = scope.map(str::trim).filter(|s| !s.is_empty()) {
        let esc = sc.replace('\'', "''").to_ascii_lowercase();
        let _ = write!(
            cypher,
            "AND (toLower(coalesce(t.project_name, '')) CONTAINS '{esc}' OR toLower(coalesce(t.file_path, '')) CONTAINS '{esc}') "
        );
    }
}

fn group_components_into_modules(
    components: &[ComponentItemDto],
) -> (Vec<ProjectMapModuleDto>, BTreeSet<String>) {
    let mut files_by_mod: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut types_by_mod: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut all_types = BTreeSet::new();
    for comp in components {
        all_types.insert(comp.name.clone());
        let folder = comp
            .file_path
            .rsplit_once('/')
            .map(|(dir, _)| dir)
            .filter(|d| !d.is_empty())
            .unwrap_or(".");
        files_by_mod
            .entry(folder.to_owned())
            .or_default()
            .insert(comp.file_path.clone());
        types_by_mod
            .entry(folder.to_owned())
            .or_default()
            .insert(comp.name.clone());
    }
    let modules = types_by_mod
        .into_iter()
        .map(|(module, types)| ProjectMapModuleDto {
            file_count: files_by_mod.get(&module).map_or(0, BTreeSet::len),
            module,
            types: types.into_iter().collect(),
        })
        .collect();
    (modules, all_types)
}

fn append_filtered_type_edges(
    rows: &[Vec<Value>],
    fixed_rel: Option<&str>,
    allowed_types: &BTreeSet<String>,
    seen: &mut BTreeSet<(String, String, String)>,
    out: &mut Vec<ProjectMapEdgeDto>,
) {
    for row in rows {
        let from = row_str(row, 0);
        let to = row_str(row, 1);
        let rel = fixed_rel.unwrap_or_else(|| row_str(row, 2));
        if from.is_empty()
            || to.is_empty()
            || from == to
            || !allowed_types.contains(from)
            || !allowed_types.contains(to)
        {
            continue;
        }
        if seen.insert((from.to_owned(), to.to_owned(), rel.to_owned())) {
            out.push(ProjectMapEdgeDto {
                from: from.to_owned(),
                to: to.to_owned(),
                relationship: rel.to_owned(),
            });
        }
    }
}

fn class_diagram_arrow(rel: &str) -> &'static str {
    if rel == "IMPLEMENTS" {
        "..|>"
    } else if rel == "INHERITS_FROM" {
        "--|>"
    } else {
        "-->"
    }
}

fn first_label_str(val: Option<&Value>) -> &str {
    match val {
        Some(Value::Array(arr)) => arr.first().and_then(Value::as_str).unwrap_or(""),
        Some(Value::String(s)) => s.as_str(),
        _ => "",
    }
}

fn append_mermaid_nodes(
    sb: &mut String,
    known_ids: &mut BTreeSet<String>,
    projs: &[&ProjectArchitectureEntry],
    base: &ArchitectureMapReport,
) {
    let services: Vec<&ProjectArchitectureEntry> = projs
        .iter()
        .copied()
        .filter(|p| !is_library_layer_or_path(p))
        .collect();
    let libs: Vec<&ProjectArchitectureEntry> = projs
        .iter()
        .copied()
        .filter(|p| is_library_layer_or_path(p))
        .collect();

    if !services.is_empty() {
        sb.push_str("  subgraph Projects [\"Applications & Services\"]\n");
        for p in services {
            let id = prefixed_id("proj_", &p.name);
            known_ids.insert(id.clone());
            let _ = writeln!(sb, "    {id}[\"{} ({})\"]", p.name, p.language);
        }
        sb.push_str("  end\n");
    }
    if !libs.is_empty() {
        sb.push_str("  subgraph Libraries [Shared Libraries & SDKs]\n");
        for p in libs {
            let id = prefixed_id("proj_", &p.name);
            known_ids.insert(id.clone());
            let _ = writeln!(sb, "    {id}[\"{} ({})\"]", p.name, p.language);
        }
        sb.push_str("  end\n");
    }
    append_mermaid_storage_and_ext(sb, known_ids, base);
}

fn append_mermaid_storage_and_ext(
    sb: &mut String,
    known_ids: &mut BTreeSet<String>,
    base: &ArchitectureMapReport,
) {
    if !base.databases.is_empty() {
        sb.push_str("  subgraph Databases [\"Data Storage\"]\n");
        for db in &base.databases {
            let id = prefixed_id("db_", db);
            known_ids.insert(id.clone());
            let _ = writeln!(sb, "    {id}[(\"{db}\")]");
        }
        sb.push_str("  end\n");
    }
    if !base.external_services.is_empty() {
        sb.push_str("  subgraph ExternalServices [\"External Services\"]\n");
        for ext in &base.external_services {
            let id = prefixed_id("ext_", ext);
            known_ids.insert(id.clone());
            let _ = writeln!(sb, "    {id}[\"{ext}\"]");
        }
        sb.push_str("  end\n");
    }
}

fn append_mermaid_edges(
    sb: &mut String,
    known_ids: &BTreeSet<String>,
    projs: &[&ProjectArchitectureEntry],
) {
    for p in projs {
        let from = prefixed_id("proj_", &p.name);
        emit_mermaid_edge_list(sb, known_ids, &from, "proj_", "DEPENDS_ON", &p.dependencies);
        emit_mermaid_edge_list(sb, known_ids, &from, "db_", "USES_DB", &p.databases);
        emit_mermaid_edge_list(sb, known_ids, &from, "ext_", "SERVICE_CALL", &p.egress);
    }
}

fn emit_mermaid_edge_list(
    sb: &mut String,
    known_ids: &BTreeSet<String>,
    from: &str,
    prefix: &str,
    label: &str,
    targets: &[String],
) {
    for target in targets {
        let to = prefixed_id(prefix, target);
        if known_ids.contains(&to) {
            let _ = writeln!(sb, "  {from} -->|{label}| {to}");
        }
    }
}

fn append_c4_containers(
    sb: &mut String,
    known_ids: &mut BTreeSet<String>,
    projs: &[&ProjectArchitectureEntry],
    base: &ArchitectureMapReport,
) {
    for p in projs {
        let id = prefixed_id("proj_", &p.name);
        known_ids.insert(id.clone());
        let desc = if is_library_layer_or_path(p) {
            "Shared Library"
        } else {
            p.layer.as_str()
        };
        let _ = writeln!(
            sb,
            "  Container({id}, \"{}\", \"{}\", \"{}\")",
            p.name, p.language, desc
        );
    }
    for db in &base.databases {
        let id = prefixed_id("db_", db);
        known_ids.insert(id.clone());
        let _ = writeln!(sb, "  ContainerDb({id}, \"{db}\", \"Database\", \"Storage\")");
    }
    for ext in &base.external_services {
        let id = prefixed_id("ext_", ext);
        known_ids.insert(id.clone());
        let _ = writeln!(sb, "  System_Ext({id}, \"{ext}\", \"External Service\")");
    }
}

fn append_c4_rels(
    sb: &mut String,
    known_ids: &BTreeSet<String>,
    projs: &[&ProjectArchitectureEntry],
) {
    for p in projs {
        let from = prefixed_id("proj_", &p.name);
        for dep in &p.dependencies {
            let to = prefixed_id("proj_", dep);
            if known_ids.contains(&to) {
                let _ = writeln!(sb, "  Rel({from}, {to}, \"Depends on\")");
            }
        }
        for db in &p.databases {
            let to = prefixed_id("db_", db);
            if known_ids.contains(&to) {
                let _ = writeln!(sb, "  Rel({from}, {to}, \"Reads/Writes\")");
            }
        }
    }
}

fn append_cluster_mermaid_node(sb: &mut String, cluster: &WorkspaceClusterDto) {
    let cid = prefixed_id("cl_", &cluster.id);
    let _ = writeln!(sb, "  {cid}[\"{} ({} units)\"]", cluster.name, cluster.unit_count);
}

fn append_cluster_mermaid_edges(
    sb: &mut String,
    edges: &[ClusterBoundaryEdgeDto],
    known_clusters: &BTreeSet<String>,
) {
    for edge in edges {
        if !known_clusters.contains(&edge.from_cluster) || !known_clusters.contains(&edge.to_cluster)
        {
            continue;
        }
        let from = prefixed_id("cl_", &edge.from_cluster);
        let to = prefixed_id("cl_", &edge.to_cluster);
        let _ = writeln!(sb, "  {from} -->|{} edges| {to}", edge.edge_count);
    }
}

#[derive(Default)]
struct CqrsMermaidGraph {
    producers: BTreeMap<String, String>,
    messages: BTreeMap<String, String>,
    consumers: BTreeMap<String, String>,
    edges: BTreeSet<String>,
}

impl CqrsMermaidGraph {
    fn render(&self) -> String {
        let mut sb = String::from("flowchart LR\n");
        if !self.producers.is_empty() {
            sb.push_str("  subgraph Producers [Command / Event Emitters]\n");
            for (id, label) in &self.producers {
                let _ = writeln!(sb, "    {id}[\"{}\"]", escape_mermaid(label));
            }
            sb.push_str("  end\n");
        }
        if !self.messages.is_empty() {
            sb.push_str("  subgraph Messages [Commands & Events]\n");
            for (id, label) in &self.messages {
                let _ = writeln!(sb, "    {id}{{\"{}\"}}", escape_mermaid(label));
            }
            sb.push_str("  end\n");
        }
        if !self.consumers.is_empty() {
            sb.push_str("  subgraph Consumers [Handlers & Consumers]\n");
            for (id, label) in &self.consumers {
                let _ = writeln!(sb, "    {id}[\"{}\"]", escape_mermaid(label));
            }
            sb.push_str("  end\n");
        }
        for edge in &self.edges {
            sb.push_str(edge);
            sb.push('\n');
        }
        sb
    }
}

fn format_topic_label(name: &str, broker: &str) -> String {
    if broker.is_empty() {
        name.to_owned()
    } else {
        format!("{name}\\n[{broker}]")
    }
}

fn escape_mermaid(s: &str) -> String {
    s.replace('"', "'")
}

#[inline]
fn row_str(row: &[Value], idx: usize) -> &str {
    row.get(idx).and_then(Value::as_str).unwrap_or("")
}

#[inline]
fn row_str_or<'a>(row: &'a [Value], idx: usize, default: &'a str) -> &'a str {
    row.get(idx)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
}

fn prefixed_id(prefix: &str, raw: &str) -> String {
    let mut s = String::with_capacity(prefix.len() + raw.len());
    s.push_str(prefix);
    s.push_str(raw);
    sanitize_id(&s)
}

fn is_library_layer_or_path(p: &ProjectArchitectureEntry) -> bool {
    p.is_library
        || p.layer == ce_ontology::ProjectLayer::CoreDomain.label()
        || p.path.starts_with("libs/")
        || p.path.starts_with("packages/")
        || p.name.to_ascii_lowercase().ends_with(".common")
}

fn sanitize_id(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if s.is_empty() { "node".to_owned() } else { s }
}

struct ErColumn {
    data_type: String,
    name: String,
    is_pk: bool,
    is_fk: bool,
}

fn parse_er_column_json(val: &Value) -> Option<ErColumn> {
    let obj = val.as_object()?;
    let raw_name = obj.get("name").and_then(Value::as_str)?.trim();
    if raw_name.is_empty() {
        return None;
    }
    let raw_ty = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let is_pk = obj.get("is_pk").and_then(Value::as_bool).unwrap_or(false);
    let is_fk = obj.get("is_fk").and_then(Value::as_bool).unwrap_or(false);
    Some(ErColumn {
        data_type: sanitize_er_type(raw_ty),
        name: sanitize_id(raw_name),
        is_pk,
        is_fk,
    })
}

fn sanitize_er_type(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('?').trim();
    if trimmed.is_empty() {
        return "string".to_owned();
    }
    let base = trimmed
        .split('<')
        .next()
        .unwrap_or(trimmed)
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(trimmed)
        .trim();
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    let trimmed_clean = cleaned.trim_matches('_');
    if trimmed_clean.is_empty() {
        "string".to_owned()
    } else {
        trimmed_clean.to_owned()
    }
}

fn extract_string_array(val: Option<&Value>) -> Vec<String> {
    match val {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn is_entity_navigation_type(raw_ty: &str, entity_names: &BTreeSet<String>) -> bool {
    if raw_ty.trim().is_empty() || entity_names.is_empty() {
        return false;
    }
    let stripped = raw_ty.trim().trim_end_matches('?').trim_end_matches("[]").trim();
    let candidate = if let Some((_, inner)) = stripped.split_once('<') {
        inner.trim_end_matches('>').trim()
    } else {
        stripped
    };
    let simple = candidate
        .trim_end_matches('?')
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(candidate)
        .trim();
    !simple.is_empty() && entity_names.contains(&simple.to_ascii_lowercase())
}

fn is_pk_member(member_name: &str, entity_name: &str, attrs: &[String]) -> bool {
    if member_name.eq_ignore_ascii_case("id")
        || (!entity_name.is_empty()
            && member_name.eq_ignore_ascii_case(&format!("{entity_name}id")))
    {
        return true;
    }
    attrs.iter().any(|a| {
        let short = a.rsplit(['.', ':']).next().unwrap_or(a).trim();
        let low = short.to_ascii_lowercase();
        let stem = low.strip_suffix("attribute").unwrap_or(&low);
        stem == "key"
            || stem == "id"
            || (stem.starts_with("primary")
                && (stem.ends_with("key") || stem.ends_with("column")))
    })
}

fn is_fk_member(member_name: &str, attrs: &[String]) -> bool {
    if attrs.iter().any(|a| {
        let short = a.rsplit(['.', ':']).next().unwrap_or(a).trim();
        matches!(
            short.to_ascii_lowercase().as_str(),
            "foreignkey" | "foreignkeyattribute" | "joincolumn"
        )
    }) {
        return true;
    }
    member_name.len() > 2 && (member_name.ends_with("Id") || member_name.ends_with("_id"))
}

#[cfg(test)]
mod er_tests {
    use super::*;
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::GraphStore;

    #[test]
    fn export_er_mermaid_emits_orm_entity_columns_and_unquoted_references() {
        let store = GraphStore::open_in_memory().expect("in-memory store");
        let typ = NodeKind::Type.id();
        let mem = NodeKind::Member.id();
        let tbl = NodeKind::Table.id();
        let persisted_in = RelationshipKind::PersistedIn.id();
        let has_member = RelationshipKind::HasMember.id();
        let references = RelationshipKind::References.id();

        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                   (1, 't:cust', {typ}, 'Customer', 'Models.cs', 'Models.cs', jsonb('{{}}')),
                   (2, 't:ord', {typ}, 'Order', 'Models.cs', 'Models.cs', jsonb('{{}}')),
                   (3, 'tbl:cust', {tbl}, 'customers', 'Models.cs', 'Models.cs', jsonb('{{}}')),
                   (4, 'tbl:ord', {tbl}, 'orders', 'Models.cs', 'Models.cs', jsonb('{{}}')),
                   (5, 'm:c:id', {mem}, 'Id', 'Models.cs', 'Models.cs', jsonb('{{\"data_type\":\"int\",\"attributes\":[\"Key\"]}}')),
                   (6, 'm:c:email', {mem}, 'Email', 'Models.cs', 'Models.cs', jsonb('{{\"data_type\":\"string\",\"attributes\":[\"Required\"]}}')),
                   (7, 'm:o:id', {mem}, 'Id', 'Models.cs', 'Models.cs', jsonb('{{\"data_type\":\"int\",\"attributes\":[\"Key\"]}}')),
                   (8, 'm:o:cid', {mem}, 'CustomerId', 'Models.cs', 'Models.cs', jsonb('{{\"data_type\":\"int\"}}')),
                   (9, 'm:o:cust', {mem}, 'Customer', 'Models.cs', 'Models.cs', jsonb('{{\"data_type\":\"Customer?\"}}')),
                   (10, 'm:o:tot', {mem}, 'Total', 'Models.cs', 'Models.cs', jsonb('{{\"data_type\":\"decimal\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                   (1, 3, {persisted_in}, jsonb('{{}}')),
                   (2, 4, {persisted_in}, jsonb('{{}}')),
                   (1, 5, {has_member}, jsonb('{{}}')),
                   (1, 6, {has_member}, jsonb('{{}}')),
                   (2, 7, {has_member}, jsonb('{{}}')),
                   (2, 8, {has_member}, jsonb('{{}}')),
                   (2, 9, {has_member}, jsonb('{{}}')),
                   (2, 10, {has_member}, jsonb('{{}}')),
                   (4, 3, {references}, jsonb('{{\"operation\":\"references\"}}'));"
            ))
            .expect("seed er store");

        let er = AnalysisService::new(&store)
            .export_diagram(DiagramFormat::Mermaid, DiagramType::ErSchema, None, true)
            .expect("export erDiagram");

        assert!(er.starts_with("erDiagram"), "got:\n{er}");
        assert!(er.contains("customers ||--o{ orders : references"), "got:\n{er}");
        assert!(er.contains("int Id PK"), "got:\n{er}");
        assert!(er.contains("int CustomerId FK"), "got:\n{er}");
        assert!(er.contains("string Email"), "got:\n{er}");
        assert!(er.contains("decimal Total"), "got:\n{er}");
        assert!(!er.contains("Customer?"), "navigation prop leaked:\n{er}");
    }
}
